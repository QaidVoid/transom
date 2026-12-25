//! Runs a compositor from its start to its end.

use std::{
    cell::RefCell,
    env, io,
    path::PathBuf,
    rc::{Rc, Weak},
    thread,
    time::Duration,
};

use calloop::{
    EventLoop, Interest, LoopHandle, LoopSignal, Mode, PostAction, RegistrationToken,
    channel::{self, Event},
    generic::Generic,
    signals::{Signal as Asked, Signals},
    timer::{TimeoutAction, Timer},
};
use rustix::process::{Signal, getpid, kill_process};
use smithay::{
    backend::{
        session::{Session as _, libseat::LibSeatSession},
        winit::{self, WinitEvent},
    },
    reexports::wayland_server::BindError,
    utils::{Clock, Monotonic},
};
use tracing::{error, info, warn};
use transom_config::Config;

use crate::{
    backend::Backend,
    bell::Bell,
    compositor::Compositor,
    gl::{CreateError, Device},
    headless::VirtualOutput,
    input, log,
    memory::Memory,
    nested::Nested,
    office::Office,
    programs::{self, Programs},
    render::DrawError,
    report,
    server::Server,
    socket, starter,
    terminal::{self, OpenError},
    trust::Source,
    watch::{self, Reading},
};

/// The output of a session without a display.
const VIRTUAL_OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 1920,
    height: 1080,
    scale: 1.0,
    refresh: 60_000,
};

/// How long a session may take to end when its time is over.
const GRACE: Duration = Duration::from_secs(5);

/// How a session starts.
#[derive(Debug)]
pub struct Options {
    /// Where the output is shown.
    pub show: Show,
    /// How long the session lasts at most.
    pub limit: Option<Duration>,
    /// When the compositor breaks on purpose, to see what that leaves behind.
    pub panic: Option<Duration>,
    /// The directory for the socket, which only the user can enter.
    pub runtime: PathBuf,
    /// The directory for the log.
    pub state: PathBuf,
    /// The main file of the configuration.
    pub config: PathBuf,
    /// Whether a configuration to begin with is written there when there is
    /// none.
    pub create_config: bool,
    /// A program with its arguments that starts after those of the
    /// configuration. Nothing starts when it is empty.
    pub command: Vec<String>,
}

/// Where the output is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Show {
    /// On the monitors of this machine.
    OnMonitors,
    /// In a window of the session that runs already.
    InWindow,
    /// Nowhere.
    Nowhere,
}

/// The reasons why a session cannot start or go on.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The socket could not be created.
    #[error("no socket could be created in {}", .0.display())]
    Socket(PathBuf, #[source] BindError),
    /// The log could not be written.
    #[error("no log could be created in {}", .0.display())]
    Log(PathBuf, #[source] io::Error),
    /// The window could not be opened.
    #[error("no window could be opened")]
    Window(#[from] winit::Error),
    /// The monitors could not be used.
    #[error(transparent)]
    Monitors(#[from] OpenError),
    /// There is no renderer.
    #[error(transparent)]
    Renderer(#[from] CreateError),
    /// The event loop does not work.
    #[error("the event loop failed")]
    Loop(#[from] calloop::Error),
    /// Nothing can be drawn any more.
    #[error(transparent)]
    Draw(#[from] DrawError),
    /// The compositor could not talk to its clients.
    #[error("the connection to the clients broke")]
    Io(#[from] io::Error),
}

/// Runs a session until the user or a signal ends it.
///
/// It blocks some signals for the calling thread, so call it before any other
/// thread exists.
///
/// # Errors
///
/// Fails when something is missing that a session cannot do without.
pub fn run(options: Options) -> Result<(), Error> {
    programs::wake_on_time(true)?;
    let files = programs::allow_many_files()?;
    let mut event_loop: EventLoop<'static, Compositor> = EventLoop::try_new()?;
    let handle = event_loop.handle();
    let stop = event_loop.get_signal();
    stop_on_signals(&handle, stop.clone())?;
    if let Some(limit) = options.limit {
        stop_after(limit, stop.clone())?;
    }
    if let Some(delay) = options.panic {
        insert(&handle, Timer::from_duration(delay), |_, (), _| {
            panic!("this was asked for");
        })?;
    }

    let (socket, name) = socket::listen(&options.runtime)
        .map_err(|error| Error::Socket(options.runtime.clone(), error))?;
    let path = options.state.join(format!("{name}.log"));
    log::start(path, env::var("TRANSOM_LOG").ok().as_deref())
        .map_err(|error| Error::Log(options.state.clone(), error))?;
    report::on_panic(options.state.join(format!("{name}.panic")));
    info!(
        version = env!("CARGO_PKG_VERSION"),
        socket = name,
        "started"
    );

    let (sender, readings) = channel::channel();
    let path = options.config;
    let is_new = options.create_config && starter::write(&path);
    let bell = Bell::new().map_err(io::Error::from)?;
    let reader = thread::Builder::new().name("config".into()).spawn({
        let bell = bell.clone();
        move || watch::follow(&path, bell, |reading| sender.send(reading).is_ok())
    })?;
    let path = options.runtime.join(format!("transom-{name}.sock"));
    let (server, calls) = Server::start(path)
        .inspect_err(|error| error!(%error, "programs cannot ask for anything"))
        .ok()
        .unzip();
    let control = server.as_ref().map(|server| server.path().to_owned());
    let mut first = None;
    let mut seat = None;
    let mut compositor = match options.show {
        Show::OnMonitors => {
            let reading = readings.recv().unwrap_or(Reading::Missing);
            let config = match first.insert(reading) {
                Reading::Good(config) => config.clone(),
                Reading::Bad(_) | Reading::Missing => Box::default(),
            };
            let (compositor, session) = terminal::open(&handle, &config)?;
            seat = Some(session);
            compositor
        }
        Show::InWindow => open_window(&handle, stop.clone())?,
        Show::Nowhere => {
            let memory = Memory::new(&Device::software()?)?;
            let backend = Backend::Headless(Box::new(memory));
            let mut compositor = Compositor::new(backend, handle.clone(), now())?;
            compositor.add_output(VIRTUAL_OUTPUT.create(1));
            compositor
        }
    };

    let connections = Generic::new(socket, Interest::READ, Mode::Level);
    insert(&handle, connections, |_, socket, compositor| {
        while let Some(stream) = socket.accept()? {
            if let Err(error) = compositor.connect(stream, Source::Ordinary) {
                warn!(%error, "a client could not connect");
            }
        }
        Ok(PostAction::Continue)
    })?;
    let requests = Generic::new(compositor.requests()?, Interest::READ, Mode::Level);
    insert(&handle, requests, |_, _, compositor| {
        compositor.dispatch(now())?;
        Ok(PostAction::Continue)
    })?;
    let programs = Rc::new(RefCell::new(Programs::new(
        name,
        control,
        files,
        handle.clone(),
    )));
    let mut settings = Settings {
        programs: Rc::downgrade(&programs),
        command: Some(options.command),
        is_started: false,
        is_new,
    };
    if let Some(reading) = first {
        let _ = settings.apply(&mut compositor, reading);
    }
    let (office, drafts) = Office::new(server, bell, reader)?;
    let office = Rc::new(RefCell::new(office));
    insert(&handle, drafts, {
        let office = office.clone();
        move |event, (), compositor| {
            if let Event::Msg(draft) = event {
                office.borrow_mut().compare(draft, compositor);
            }
        }
    })?;
    insert(&handle, readings, {
        let office = office.clone();
        move |event, (), compositor| {
            if let Event::Msg(reading) = event {
                let result = settings.apply(compositor, reading);
                office.borrow_mut().has_read(&result);
            }
        }
    })?;
    if let Some(calls) = calls {
        let office = office.clone();
        insert(&handle, calls, move |event, (), compositor| {
            if let Event::Msg(call) = event {
                office.borrow_mut().take(call, compositor, now());
            }
        })?;
    }

    let mut alarm = Alarm { handle, set: None };
    let mut result = Ok(());
    event_loop.run(None, &mut compositor, |compositor| {
        if compositor.is_over() {
            info!("the user ends the session");
            stop.stop();
        }
        if let Err(error) = turn(compositor, &programs.borrow(), &mut alarm, seat.as_mut()) {
            result = Err(error);
            stop.stop();
        }
        office.borrow_mut().publish(compositor);
    })?;
    info!("ended");
    result
}

/// Does what is left to do after the events of one turn of the event loop.
fn turn(
    compositor: &mut Compositor,
    programs: &Programs,
    alarm: &mut Alarm,
    seat: Option<&mut LibSeatSession>,
) -> Result<(), Error> {
    if let Some((number, seat)) = compositor.take_terminal().zip(seat)
        && let Err(error) = seat.change_vt(number)
    {
        warn!(%error, number, "the terminal could not be shown");
    }
    compositor.run(now())?;
    for (start, workspace) in compositor.take_starts() {
        programs.run(compositor, &start, workspace);
    }
    alarm.set(compositor.deadline())?;
    Ok(compositor.flush()?)
}

fn insert<S>(
    handle: &LoopHandle<'static, Compositor>,
    source: S,
    callback: impl FnMut(S::Event, &mut S::Metadata, &mut Compositor) -> S::Ret + 'static,
) -> calloop::Result<()>
where
    S: calloop::EventSource + 'static,
{
    handle.insert_source(source, callback)?;
    Ok(())
}

fn stop_on_signals(
    handle: &LoopHandle<'static, Compositor>,
    stop: LoopSignal,
) -> calloop::Result<()> {
    let signals = Signals::new(&[Asked::SIGINT, Asked::SIGTERM, Asked::SIGHUP])?;
    insert(handle, signals, move |event, (), _| {
        info!(signal = ?event.signal(), "asked to stop");
        stop.stop();
    })
}

fn open_window(
    handle: &LoopHandle<'static, Compositor>,
    stop: LoopSignal,
) -> Result<Compositor, Error> {
    let (nested, events) = Nested::open()?;
    let output = nested.output();
    let mut compositor = Compositor::new(Backend::Nested(Box::new(nested)), handle.clone(), now())?;
    compositor.add_output(output);
    insert(handle, events, move |event, (), compositor| match event {
        WinitEvent::Input(event) => input::handle(event, None, compositor, now()),
        WinitEvent::Resized { size, scale_factor } => compositor.resize(size, scale_factor),
        WinitEvent::Redraw => compositor.refreshed(now()),
        WinitEvent::CloseRequested => stop.stop(),
        WinitEvent::Focus(false) => compositor.release_keys(now()),
        WinitEvent::Focus(true) => {}
    })?;
    Ok(compositor)
}

/// The time since the machine started. Clients use the same clock.
pub(crate) fn now() -> Duration {
    Clock::<Monotonic>::new().now().into()
}

/// Wakes the event loop when the compositor has something to do.
#[derive(Debug)]
struct Alarm {
    handle: LoopHandle<'static, Compositor>,
    set: Option<(Duration, RegistrationToken)>,
}

impl Alarm {
    fn set(&mut self, deadline: Option<Duration>) -> calloop::Result<()> {
        if self.set.map(|(at, _)| at) == deadline {
            return Ok(());
        }
        if let Some((_, token)) = self.set.take() {
            self.handle.remove(token);
        }
        if let Some(at) = deadline {
            let timer = Timer::from_duration(at.saturating_sub(now()));
            let token = self
                .handle
                .insert_source(timer, |_, (), _| TimeoutAction::Drop)?;
            self.set = Some((at, token));
        }
        Ok(())
    }
}

/// Ends the session when its time is over. A session that does not react to
/// that is killed, so that the machine can be used again.
fn stop_after(limit: Duration, stop: LoopSignal) -> io::Result<()> {
    thread::Builder::new().name("limit".into()).spawn(move || {
        thread::sleep(limit);
        info!("the time of the session is over");
        stop.stop();
        stop.wakeup();
        thread::sleep(GRACE);
        error!("the session did not end, so it is killed");
        let _ = kill_process(getpid(), Signal::KILL);
    })?;
    Ok(())
}

/// Uses the configurations that arrive.
///
/// This belongs to the event loop, which the programs hold on to. They cannot
/// belong to it, because nothing would end with the session then.
#[derive(Debug)]
struct Settings {
    programs: Weak<RefCell<Programs>>,
    /// The program that starts after those of the configuration, until it is
    /// started.
    command: Option<Vec<String>>,
    /// Whether the programs of the configuration were started.
    is_started: bool,
    /// Whether the configuration was written just now, for somebody who does not
    /// know the binds.
    is_new: bool,
}

impl Settings {
    /// Uses what was read, as far as it can be used. A mistake changes nothing.
    /// At the start, the one to begin with takes the place of a configuration
    /// that is missing or has mistakes, so that there are binds.
    ///
    /// The programs of the configuration start with the first one that has no
    /// mistakes.
    ///
    /// # Errors
    ///
    /// Fails with the reason when there is nothing new that can be used.
    fn apply(&mut self, compositor: &mut Compositor, reading: Reading) -> Result<(), String> {
        let Some(programs) = self.programs.upgrade() else {
            return Ok(());
        };
        let result = match &reading {
            Reading::Good(_) => Ok(()),
            Reading::Bad(error) => Err(error.to_string()),
            Reading::Missing => Err("there is no configuration".into()),
        };
        let is_first = self.command.is_some();
        let set = |compositor: &mut Compositor, config: &Config| {
            compositor.configure(config, now());
            let theme = compositor.cursor_theme();
            programs.borrow_mut().configure(config, theme);
        };
        match reading {
            Reading::Good(config) => {
                info!("the configuration is used");
                set(compositor, &config);
                compositor.show_mistakes(None, now());
                if !std::mem::replace(&mut self.is_started, true) {
                    let programs = programs.borrow();
                    for name in &config.startup {
                        programs.start_named(compositor, name, None);
                    }
                }
                if std::mem::take(&mut self.is_new) {
                    compositor.show_binds(now());
                }
            }
            Reading::Bad(error) if is_first => {
                error!("the configuration has mistakes, so the first one is used\n{error}");
                compositor.show_mistakes(Some(&error), now());
                set(compositor, &cautious(starter::config()));
            }
            Reading::Bad(error) => {
                error!("the configuration has mistakes, so nothing changes\n{error}");
                compositor.show_mistakes(Some(&error), now());
            }
            Reading::Missing if is_first => {
                info!("there is no configuration, so the first one is used");
                set(compositor, &starter::config());
            }
            Reading::Missing => warn!("the configuration is gone, so nothing changes"),
        }
        if let Some(command) = self.command.take() {
            programs.borrow().start(compositor, &command);
        }
        result
    }
}

/// Settings for somebody whose own ones cannot be read. Nobody knows whether
/// those protect the privileged protocols, so these do.
fn cautious(config: Config) -> Config {
    Config {
        strict_protocols: true,
        ..config
    }
}
