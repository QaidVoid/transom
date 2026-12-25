//! Starts programs and notices when they end.

use std::{
    collections::BTreeMap,
    io,
    num::NonZeroU64,
    os::{
        fd::AsRawFd,
        unix::{net::UnixStream, process::CommandExt},
    },
    path::PathBuf,
    process::{Child, Command, Stdio},
};

use calloop::{Interest, LoopHandle, Mode, PostAction, generic::Generic};
use rustix::{
    io::{Errno, FdFlags, fcntl_setfd},
    process::{Pid, PidfdFlags, Resource, Rlimit, getrlimit, pidfd_open, prlimit, setrlimit},
    thread::set_current_timer_slack,
};
use tracing::{info, warn};
use transom_config::{Config, Program, Start};
use transom_ipc::SOCKET_VARIABLE;

use crate::{compositor::Compositor, presses::Purpose, trust::Source};

/// What every program that the compositor starts has in common.
#[derive(Debug)]
pub(crate) struct Programs {
    socket: String,
    /// The path of the socket for requests, if there is one.
    control: Option<PathBuf>,
    environment: BTreeMap<String, String>,
    /// The programs of the configuration, by name.
    named: BTreeMap<String, Program>,
    /// How many files each may have open.
    files: Rlimit,
    event_loop: LoopHandle<'static, Compositor>,
}

impl Programs {
    /// `socket` is the name of the compositor's socket, `control` is the path of
    /// the one for requests, and `files` says how many files each program may
    /// have open. There are no programs with a name yet.
    pub(crate) fn new(
        socket: String,
        control: Option<PathBuf>,
        files: Rlimit,
        event_loop: LoopHandle<'static, Compositor>,
    ) -> Self {
        Self {
            socket,
            control,
            environment: BTreeMap::new(),
            named: BTreeMap::new(),
            files,
            event_loop,
        }
    }

    /// Uses the programs of a configuration. Its environment is added to the
    /// variables that the compositor itself was started with, and to the name
    /// and the size of the cursor theme.
    pub(crate) fn configure(&mut self, config: &Config, (theme, size): (&str, u16)) {
        self.environment.clear();
        let theme = [
            ("XCURSOR_THEME", theme.to_owned()),
            ("XCURSOR_SIZE", size.to_string()),
        ];
        let theme = theme.map(|(name, value)| (name.to_owned(), value));
        self.environment.extend(theme);
        self.environment.extend(config.env.clone());
        self.named.clone_from(&config.programs);
    }

    /// Starts what a bind, a workspace or a scratchpad asked for.
    pub(crate) fn run(&self, compositor: &mut Compositor, start: &Start, purpose: Option<Purpose>) {
        match start {
            Start::Command(command) => self.start(compositor, command),
            Start::Line(line) => {
                let arguments = ["-c".to_owned(), line.clone()];
                self.report(
                    line,
                    self.spawn(compositor, "sh", &arguments, (None, purpose)),
                );
            }
            Start::Program(name) => self.start_named(compositor, name, purpose),
        }
    }

    /// Starts a program. When that fails, the log says why.
    pub(crate) fn start(&self, compositor: &mut Compositor, command: &[String]) {
        let [program, arguments @ ..] = command else {
            return;
        };
        let pid = self.spawn(compositor, program, arguments, (None, None));
        self.report(program, pid);
    }

    /// Starts a program of the configuration. When it lists the protocols that
    /// it may use, it gets a connection of its own, so that nobody else can
    /// pretend to be it.
    pub(crate) fn start_named(
        &self,
        compositor: &mut Compositor,
        name: &str,
        purpose: Option<Purpose>,
    ) {
        let Some(program) = self.named.get(name) else {
            return;
        };
        let [command, arguments @ ..] = program.command.as_slice() else {
            return;
        };
        let trusted = program.protocols.is_some().then_some(name);
        let pid = self.spawn(compositor, command, arguments, (trusted, purpose));
        if pid.is_err() {
            compositor.program_ended(purpose, false);
        }
        self.report(command, pid);
    }

    fn report(&self, program: &str, pid: io::Result<u32>) {
        match pid {
            Ok(pid) => info!(program, pid, "started a program"),
            Err(error) => warn!(program, %error, "a program could not be started"),
        }
    }

    /// A `trusted` program gets a connection of its own under this name, which it
    /// uses instead of the socket.
    ///
    /// The token comes before the connection. Otherwise the program would seem to
    /// be used since its start as soon as it hands the token in.
    fn spawn(
        &self,
        compositor: &mut Compositor,
        program: &str,
        arguments: &[String],
        (trusted, purpose): (Option<&str>, Option<Purpose>),
    ) -> io::Result<u32> {
        let token = compositor.make_token(purpose);
        let connection = trusted.map(|name| connection(compositor, name, purpose));
        let connection = connection.transpose()?;
        let mut command = Command::new(program);
        command
            .args(arguments)
            .env_remove("DISPLAY")
            .envs(&self.environment)
            .env("WAYLAND_DISPLAY", &self.socket)
            .env("XDG_ACTIVATION_TOKEN", &token)
            .env("DESKTOP_STARTUP_ID", &token)
            .env_remove("WAYLAND_SOCKET")
            .env_remove(SOCKET_VARIABLE)
            .envs(self.control.iter().map(|path| (SOCKET_VARIABLE, path)))
            .stdin(Stdio::null())
            .process_group(0);
        if let Some(connection) = &connection {
            fcntl_setfd(connection, FdFlags::empty())?;
            command.env("WAYLAND_SOCKET", connection.as_raw_fd().to_string());
        }
        let mut child = self.start_as_usual(&mut command)?;
        let pid = child.id();
        let process = Pid::from_child(&child);
        compositor.started(process, purpose);
        let end = pidfd_open(process, PidfdFlags::empty())?;
        let end = Generic::new(end, Interest::READ, Mode::OneShot);
        let name = program.to_owned();
        self.event_loop
            .insert_source(end, move |_, _, compositor| {
                let status = child.wait()?;
                compositor.program_ended(purpose, status.success());
                info!(program = name, pid, %status, "a program ended");
                Ok(PostAction::Remove)
            })
            .map_err(io::Error::other)?;
        Ok(pid)
    }

    /// Starts a program without what the compositor has beyond the usual. When
    /// the compositor itself has more files open than that, it cannot start
    /// anything in this way, so the limit of the program changes just after.
    fn start_as_usual(&self, command: &mut Command) -> io::Result<Child> {
        wake_on_time(false)?;
        setrlimit(Resource::Nofile, self.files)?;
        let mut child = command.spawn();
        allow_many_files()?;
        let is_full = |error: &io::Error| error.raw_os_error() == Some(Errno::MFILE.raw_os_error());
        if child.as_ref().is_err_and(is_full) {
            child = command.spawn().and_then(|child| {
                prlimit(Some(Pid::from_child(&child)), Resource::Nofile, self.files)?;
                Ok(child)
            });
        }
        wake_on_time(true)?;
        child
    }
}

/// Makes a connection that only the program with this name uses, and returns the
/// end of the program.
fn connection(
    compositor: &mut Compositor,
    name: &str,
    purpose: Option<Purpose>,
) -> io::Result<UnixStream> {
    let (ours, theirs) = UnixStream::pair()?;
    compositor.connect_for(ours, Source::Program(name.to_owned()), purpose)?;
    Ok(theirs)
}

/// Lets this process have as many files open as the system allows, because every
/// client needs some of them. Returns the limit from before, which is the right
/// one for other programs. Some of them do not work with a higher one.
pub(crate) fn allow_many_files() -> io::Result<Rlimit> {
    let usual = getrlimit(Resource::Nofile);
    let most = Rlimit {
        current: usual.maximum,
        maximum: usual.maximum,
    };
    setrlimit(Resource::Nofile, most)?;
    Ok(usual)
}

/// Whether timers of the calling thread fire without the delay of about 50 us
/// that lets the kernel combine them. Programs inherit this when they start.
pub(crate) fn wake_on_time(is_exact: bool) -> io::Result<()> {
    let slack = is_exact.then_some(NonZeroU64::MIN);
    Ok(set_current_timer_slack(slack)?)
}
