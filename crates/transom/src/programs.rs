//! Starts programs and notices when they end.

use std::{
    collections::BTreeMap,
    io,
    num::NonZeroU64,
    os::{
        fd::AsRawFd,
        unix::{net::UnixStream, process::CommandExt},
    },
    process::{Command, Stdio},
};

use calloop::{Interest, LoopHandle, Mode, PostAction, generic::Generic};
use rustix::{
    io::{FdFlags, fcntl_setfd},
    process::{Pid, PidfdFlags, pidfd_open},
    thread::set_current_timer_slack,
};
use tracing::{info, warn};
use transom_config::{Config, Program, Start};

use crate::{compositor::Compositor, trust::Source};

/// What every program that the compositor starts has in common.
#[derive(Debug)]
pub(crate) struct Programs {
    socket: String,
    environment: BTreeMap<String, String>,
    /// The programs of the configuration, by name.
    named: BTreeMap<String, Program>,
    event_loop: LoopHandle<'static, Compositor>,
}

impl Programs {
    /// `socket` is the name of the compositor's socket. There are no programs
    /// with a name yet.
    pub(crate) fn new(socket: String, event_loop: LoopHandle<'static, Compositor>) -> Self {
        Self {
            socket,
            environment: BTreeMap::new(),
            named: BTreeMap::new(),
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

    /// Does what a bind asked for.
    pub(crate) fn run(&self, compositor: &mut Compositor, start: &Start) {
        match start {
            Start::Command(command) => self.start(compositor, command),
            Start::Line(line) => {
                let arguments = ["-c".to_owned(), line.clone()];
                self.report(line, self.spawn(compositor, "sh", &arguments, None));
            }
            Start::Program(name) => self.start_named(compositor, name),
        }
    }

    /// Starts a program. When that fails, the log says why.
    pub(crate) fn start(&self, compositor: &mut Compositor, command: &[String]) {
        let [program, arguments @ ..] = command else {
            return;
        };
        self.report(program, self.spawn(compositor, program, arguments, None));
    }

    /// Starts a program of the configuration. When it lists the protocols that
    /// it may use, it gets a connection of its own, so that nobody else can
    /// pretend to be it.
    pub(crate) fn start_named(&self, compositor: &mut Compositor, name: &str) {
        let Some(program) = self.named.get(name) else {
            return;
        };
        let [command, arguments @ ..] = program.command.as_slice() else {
            return;
        };
        let connection = program
            .protocols
            .is_some()
            .then(|| connection(compositor, name));
        let pid = match connection.transpose() {
            Ok(theirs) => self.spawn(compositor, command, arguments, theirs),
            Err(error) => Err(error),
        };
        self.report(command, pid);
    }

    fn report(&self, program: &str, pid: io::Result<u32>) {
        match pid {
            Ok(pid) => info!(program, pid, "started a program"),
            Err(error) => warn!(program, %error, "a program could not be started"),
        }
    }

    /// `connection` stays open in the program, which uses it instead of the
    /// socket.
    fn spawn(
        &self,
        compositor: &mut Compositor,
        program: &str,
        arguments: &[String],
        connection: Option<UnixStream>,
    ) -> io::Result<u32> {
        let token = compositor.make_token();
        let mut command = Command::new(program);
        command
            .args(arguments)
            .envs(&self.environment)
            .env("WAYLAND_DISPLAY", &self.socket)
            .env("XDG_ACTIVATION_TOKEN", &token)
            .env("DESKTOP_STARTUP_ID", &token)
            .env_remove("WAYLAND_SOCKET")
            .env_remove("DISPLAY")
            .stdin(Stdio::null())
            .process_group(0);
        if let Some(connection) = &connection {
            fcntl_setfd(connection, FdFlags::empty())?;
            command.env("WAYLAND_SOCKET", connection.as_raw_fd().to_string());
        }
        wake_on_time(false)?;
        let child = command.spawn();
        wake_on_time(true)?;
        let mut child = child?;
        let pid = child.id();
        let process = Pid::from_child(&child);
        compositor.started(process);
        let end = pidfd_open(process, PidfdFlags::empty())?;
        let end = Generic::new(end, Interest::READ, Mode::OneShot);
        let name = program.to_owned();
        self.event_loop
            .insert_source(end, move |_, _, _| {
                let status = child.wait()?;
                info!(program = name, pid, %status, "a program ended");
                Ok(PostAction::Remove)
            })
            .map_err(io::Error::other)?;
        Ok(pid)
    }
}

/// Makes a connection that only the program with this name uses, and returns the
/// end of the program.
fn connection(compositor: &mut Compositor, name: &str) -> io::Result<UnixStream> {
    let (ours, theirs) = UnixStream::pair()?;
    compositor.connect(ours, Source::Program(name.to_owned()))?;
    Ok(theirs)
}

/// Whether timers of the calling thread fire without the delay of about 50 us
/// that lets the kernel combine them. Programs inherit this when they start.
pub(crate) fn wake_on_time(is_exact: bool) -> io::Result<()> {
    let slack = is_exact.then_some(NonZeroU64::MIN);
    Ok(set_current_timer_slack(slack)?)
}
