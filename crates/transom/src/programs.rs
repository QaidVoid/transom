//! Starts programs and notices when they end.

use std::{
    collections::BTreeMap,
    io,
    num::NonZeroU64,
    os::unix::process::CommandExt,
    process::{Command, Stdio},
};

use calloop::{Interest, LoopHandle, Mode, PostAction, generic::Generic};
use rustix::{
    process::{Pid, PidfdFlags, pidfd_open},
    thread::set_current_timer_slack,
};
use tracing::{info, warn};

use crate::compositor::Compositor;

/// What every program that the compositor starts has in common.
#[derive(Debug)]
pub(crate) struct Programs {
    socket: String,
    environment: BTreeMap<String, String>,
    event_loop: LoopHandle<'static, Compositor>,
}

impl Programs {
    /// `socket` is the name of the compositor's socket. `environment` is added
    /// to the variables that the compositor itself was started with.
    pub(crate) fn new(
        socket: String,
        environment: BTreeMap<String, String>,
        event_loop: LoopHandle<'static, Compositor>,
    ) -> Self {
        Self {
            socket,
            environment,
            event_loop,
        }
    }

    /// Starts a program. When that fails, the log says why.
    pub(crate) fn start(&self, command: &[String]) {
        let [program, arguments @ ..] = command else {
            return;
        };
        match self.spawn(program, arguments) {
            Ok(pid) => info!(program, pid, "started a program"),
            Err(error) => warn!(program, %error, "a program could not be started"),
        }
    }

    fn spawn(&self, program: &str, arguments: &[String]) -> io::Result<u32> {
        wake_on_time(false)?;
        let child = Command::new(program)
            .args(arguments)
            .envs(&self.environment)
            .env("WAYLAND_DISPLAY", &self.socket)
            .env_remove("WAYLAND_SOCKET")
            .env_remove("DISPLAY")
            .stdin(Stdio::null())
            .process_group(0)
            .spawn();
        wake_on_time(true)?;
        let mut child = child?;
        let pid = child.id();
        let end = pidfd_open(Pid::from_child(&child), PidfdFlags::empty())?;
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

/// Whether timers of the calling thread fire without the delay of about 50 us
/// that lets the kernel combine them. Programs inherit this when they start.
pub(crate) fn wake_on_time(is_exact: bool) -> io::Result<()> {
    let slack = is_exact.then_some(NonZeroU64::MIN);
    Ok(set_current_timer_slack(slack)?)
}
