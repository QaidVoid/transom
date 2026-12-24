//! Runs a compositor from its start to its end.

use std::{
    env, io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use calloop::{
    EventLoop, Interest, LoopHandle, LoopSignal, Mode, PostAction,
    channel::{self, Event},
    generic::Generic,
    signals::{Signal, Signals},
    timer::{TimeoutAction, Timer},
};
use smithay::{
    backend::{
        SwapBuffersError,
        winit::{self, WinitEvent},
    },
    reexports::wayland_server::BindError,
};
use tracing::{error, info, warn};
use transom_config::Config;

use crate::{
    backend::Backend,
    compositor::Compositor,
    gl::{self, CreateError, Device},
    headless::VirtualOutput,
    log,
    nested::Nested,
    programs::Programs,
    render::DrawError,
    socket,
};

/// The output of a session without a display.
const VIRTUAL_OUTPUT: VirtualOutput = VirtualOutput {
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
            let backend = Backend::Headless(Box::new(gl::renderer(&Device::software()?)?));
            Compositor::new(VIRTUAL_OUTPUT.create(), backend, handle.clone())?
        }
    };

    let connections = Generic::new(socket, Interest::READ, Mode::Level);
    insert(&handle, connections, |_, socket, compositor| {
        while let Some(stream) = socket.accept()? {
            if let Err(error) = compositor.connect(stream) {
                warn!(%error, "a client could not connect");
            }
        }
        Ok(PostAction::Continue)
    })?;
    let requests = Generic::new(compositor.requests()?, Interest::READ, Mode::Level);
    insert(&handle, requests, |_, _, compositor| {
        compositor.dispatch()?;
        Ok(PostAction::Continue)
    })?;
    load_config(&handle, options.config, name, options.command)?;

    let start = Instant::now();
    let mut result = Ok(());
    event_loop.run(None, &mut compositor, |compositor| {
        if options.show == Show::Nowhere {
            pace(compositor, &handle, start);
        }
        if let Err(error) = compositor.flush() {
            result = Err(Error::Io(error));
            stop.stop();
        }
    })?;
    info!("ended");
    result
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
    let compositor = Compositor::new(output, Backend::Nested(Box::new(nested)), handle.clone())?;
    let start = Instant::now();
    insert(handle, events, move |event, (), compositor| match event {
        WinitEvent::Resized { size, scale_factor } => compositor.resize(size, scale_factor),
        WinitEvent::Redraw => match compositor.draw_frame(start.elapsed()) {
            Ok(()) => {}
            Err(DrawError::Show(SwapBuffersError::ContextLost(error))) => {
                error!(%error, "the window cannot be drawn any more");
                stop.stop();
            }
            Err(error) => warn!(%error, "a frame was lost"),
        },
        WinitEvent::CloseRequested => stop.stop(),
        WinitEvent::Focus(_) | WinitEvent::Input(_) => {}
    })?;
    Ok(compositor)
}

/// Lets time pass for an output that nobody sees. When something changed, it
/// counts as shown one refresh later.
fn pace(compositor: &mut Compositor, handle: &LoopHandle<'static, Compositor>, start: Instant) {
    if !compositor.start_waiting() {
        return;
    }
    let refresh = Duration::from_secs(1000) / VIRTUAL_OUTPUT.refresh;
    let timer = insert(
        handle,
        Timer::from_duration(refresh),
        move |_, (), compositor| {
            if let Err(error) = compositor.draw_frame(start.elapsed()) {
                warn!(%error, "a frame was lost");
            }
            TimeoutAction::Drop
        },
    );
    if let Err(error) = timer {
        error!(%error, "no timer could be created");
    }
}

/// Loads the configuration on another thread, and starts the programs once it
/// is there.
fn load_config(
    handle: &LoopHandle<'static, Compositor>,
    path: Option<PathBuf>,
    socket: String,
    command: Vec<String>,
) -> Result<(), Error> {
    let (sender, receiver) = channel::channel();
    let event_loop = handle.clone();
    let mut socket = Some(socket);
    insert(handle, receiver, move |event, (), _| {
        let (Event::Msg(config), Some(socket)) = (event, socket.take()) else {
            return;
        };
        start_programs(config, socket, &command, event_loop.clone());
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

fn start_programs(
    config: Config,
    socket: String,
    command: &[String],
    event_loop: LoopHandle<'static, Compositor>,
) {
    let programs = Programs::new(socket, config.env, event_loop);
    for name in &config.startup {
        if let Some(program) = config.programs.get(name) {
            programs.start(&program.command);
        }
    }
    programs.start(command);
}
