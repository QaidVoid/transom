//! Runs a compositor from its start to its end.

use std::{
    cell::RefCell,
    env, io,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use calloop::{
    EventLoop, Interest, LoopHandle, LoopSignal, Mode, PostAction, RegistrationToken,
    channel::{self, Event},
    generic::Generic,
    signals::{Signal, Signals},
    timer::{TimeoutAction, Timer},
};
use smithay::{
    backend::{
        input::{
            AbsolutePositionEvent, ButtonState, InputEvent, KeyState, KeyboardKeyEvent,
            PointerButtonEvent,
        },
        winit::{self, WinitEvent},
    },
    reexports::wayland_server::BindError,
    utils::{Clock, Monotonic},
};
use tracing::{error, info, warn};
use transom_config::Config;

use crate::{
    backend::Backend,
    compositor::Compositor,
    gl::{self, CreateError, Device},
    headless::VirtualOutput,
    log,
    memory::Memory,
    nested::Nested,
    pointer::Scroll,
    programs::{self, Programs},
    render::DrawError,
    socket,
    trust::Source,
};

/// The output of a session without a display.
const VIRTUAL_OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 1920,
    height: 1080,
    scale: 1.0,
    refresh: 60_000,
};

/// How a session starts.
#[derive(Debug)]
pub struct Options {
    /// Where the output is shown.
    pub show: Show,
    /// The directory for the socket, which only the user can enter.
    pub runtime: PathBuf,
    /// The directory for the log.
    pub state: PathBuf,
    /// The main file of the configuration. Without one, or when it does not
    /// exist, the built-in settings apply.
    pub config: Option<PathBuf>,
    /// A program with its arguments that starts after those of the
    /// configuration. Nothing starts when it is empty.
    pub command: Vec<String>,
}

/// Where the output is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Show {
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

    let (socket, name) = socket::listen(&options.runtime)
        .map_err(|error| Error::Socket(options.runtime.clone(), error))?;
    let path = options.state.join(format!("{name}.log"));
    log::start(path, env::var("TRANSOM_LOG").ok().as_deref())
        .map_err(|error| Error::Log(options.state.clone(), error))?;
    info!(
        version = env!("CARGO_PKG_VERSION"),
        socket = name,
        "started"
    );

    let mut compositor = match options.show {
        Show::InWindow => open_window(&handle, stop.clone())?,
        Show::Nowhere => {
            let memory = Memory::new(gl::renderer(&Device::software()?)?);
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
    let programs = Rc::new(RefCell::new(Programs::new(name, files, handle.clone())));
    load_config(&handle, options.config, programs.clone(), options.command)?;

    let mut alarm = Alarm { handle, set: None };
    let mut result = Ok(());
    event_loop.run(None, &mut compositor, |compositor| {
        if let Err(error) = turn(compositor, &programs.borrow(), &mut alarm) {
            result = Err(error);
            stop.stop();
        }
    })?;
    info!("ended");
    result
}

/// Does what is left to do after the events of one turn of the event loop.
fn turn(compositor: &mut Compositor, programs: &Programs, alarm: &mut Alarm) -> Result<(), Error> {
    compositor.run(now())?;
    for start in compositor.take_starts() {
        programs.run(compositor, &start);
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
    let signals = Signals::new(&[Signal::SIGINT, Signal::SIGTERM, Signal::SIGHUP])?;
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
        WinitEvent::Input(InputEvent::PointerMotionAbsolute { event }) => {
            let place = (event.x_transformed(1), event.y_transformed(1));
            compositor.move_pointer_within(place, now());
        }
        WinitEvent::Input(InputEvent::PointerButton { event }) => {
            let is_pressed = event.state() == ButtonState::Pressed;
            compositor.button(event.button_code(), is_pressed, now());
        }
        WinitEvent::Input(InputEvent::PointerAxis { event }) => {
            compositor.scroll(Scroll::from_event(&event), now());
        }
        WinitEvent::Resized { size, scale_factor } => compositor.resize(size, scale_factor),
        WinitEvent::Redraw => compositor.refreshed(now()),
        WinitEvent::CloseRequested => stop.stop(),
        WinitEvent::Focus(false) => compositor.release_keys(now()),
        WinitEvent::Input(InputEvent::Keyboard { event }) => {
            let is_pressed = event.state() == KeyState::Pressed;
            compositor.key(event.key_code(), is_pressed, now());
        }
        WinitEvent::Focus(true) | WinitEvent::Input(_) => {}
    })?;
    Ok(compositor)
}

/// The time since the machine started. Clients use the same clock.
fn now() -> Duration {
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

/// Loads the configuration on another thread, and starts the programs once it
/// is there.
fn load_config(
    handle: &LoopHandle<'static, Compositor>,
    path: Option<PathBuf>,
    programs: Rc<RefCell<Programs>>,
    command: Vec<String>,
) -> Result<(), Error> {
    let (sender, receiver) = channel::channel();
    insert(handle, receiver, move |event, (), compositor| {
        let Event::Msg(config) = event else {
            return;
        };
        compositor.configure(&config, now());
        let theme = compositor.cursor_theme();
        programs.borrow_mut().configure(&config, theme);
        let programs = programs.borrow();
        for name in &config.startup {
            programs.start_named(compositor, name);
        }
        programs.start(compositor, &command);
    })?;
    match path.filter(|path| exists(path)) {
        Some(path) => {
            transom_config::load_in_background(path, move |config| {
                let config = config.unwrap_or_else(|error| {
                    error!("the configuration has mistakes, so the built-in one is used\n{error}");
                    Config::default()
                });
                if sender.send(config).is_err() {
                    warn!("the session ended before its configuration was loaded");
                }
            })?;
        }
        None => {
            info!("there is no configuration, so the built-in one is used");
            if sender.send(Config::default()).is_err() {
                warn!("the configuration was not used");
            }
        }
    }
    Ok(())
}

fn exists(path: &Path) -> bool {
    path.try_exists().unwrap_or(true)
}
