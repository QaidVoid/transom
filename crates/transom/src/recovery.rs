//! Gets the GPU and the graphics card back.
//!
//! A GPU that hangs is reset by the system, and everything that was made with
//! the renderer is lost. The graphics card belongs to somebody else while
//! another session is shown. In both cases the clients stay and nothing is
//! drawn until it works again.

use std::time::Duration;

use tracing::{debug, info, warn};

use crate::{compositor::State, screen::Screen};

/// The time between two attempts. A reset takes up to some seconds.
const PAUSE: Duration = Duration::from_millis(250);

/// What is known about the GPU and the graphics card.
#[derive(Debug, Default)]
pub(crate) struct Recovery {
    /// Whether something happened after which the GPU may be lost.
    is_doubtful: bool,
    attempt: Option<Attempt>,
}

/// The next attempt to get back what is gone.
#[derive(Debug, Clone, Copy)]
struct Attempt {
    at: Duration,
    is_first: bool,
}

impl Recovery {
    /// Notes that the GPU may be lost.
    pub(crate) fn doubt(&mut self) {
        self.is_doubtful = true;
    }

    /// Whether nothing can be drawn at present.
    pub(crate) fn is_waiting(&self) -> bool {
        self.attempt.is_some()
    }

    pub(crate) fn deadline(&self) -> Option<Duration> {
        self.attempt.map(|attempt| attempt.at)
    }

    /// Tries it at the time `at`.
    pub(crate) fn begin(&mut self, at: Duration) {
        self.attempt = Some(Attempt { at, is_first: true });
    }

    /// Gives up for as long as another session is shown.
    pub(crate) fn stop(&mut self) {
        self.attempt = None;
    }
}

impl State {
    /// Finds out whether the GPU still has what the renderer made.
    pub(crate) fn check_gpu(&mut self, now: Duration) {
        let is_known = self.recovery.is_waiting() || !self.backend.is_ready();
        if !is_known && self.backend.is_lost() {
            warn!("the GPU was reset, so everything is drawn from nothing");
            self.recovery.begin(now + PAUSE);
        }
    }

    /// Tries to get back what is gone, when it is time for that.
    pub(crate) fn recover(&mut self, now: Duration) {
        if std::mem::take(&mut self.recovery.is_doubtful) {
            self.check_gpu(now);
        }
        let due = self.recovery.attempt.filter(|attempt| attempt.at <= now);
        let Some(Attempt { is_first, .. }) = due else {
            return;
        };
        if let Err(error) = self.backend.recover() {
            match is_first {
                true => warn!(%error, "nothing can be shown yet, so this is tried again"),
                false => debug!(%error, "still nothing can be shown"),
            }
            self.recovery.attempt = Some(Attempt {
                at: now + PAUSE,
                is_first: false,
            });
            return;
        }
        info!("the outputs can show something again");
        self.recovery.attempt = None;
        self.windows.forget_pictures();
        self.captures.start_over();
        self.look_at_monitors();
        self.screens.iter_mut().for_each(Screen::start_over);
    }
}
