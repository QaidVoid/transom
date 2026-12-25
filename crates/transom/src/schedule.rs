//! Decides when an output draws, and when a frame counts as shown.

use std::time::Duration;

/// Where an output is between two frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Nothing has changed since the last frame.
    Idle,
    /// Something changed and has not been drawn.
    Due,
    /// The display has a frame that nobody has seen yet. It appears at `until`,
    /// or when the display says so.
    Showing {
        expected: Duration,
        until: Option<Duration>,
        is_changed: bool,
    },
    /// There was nothing to show, so the output waits for as long as a frame
    /// would have taken.
    Resting { until: Duration, is_changed: bool },
}

/// How a wait of an output ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    /// A frame appeared, this many refreshes later than it could have.
    Shown { at: Duration, missed: u64 },
    /// The time of a frame passed without one.
    Rested { at: Duration },
}

/// The rhythm of one output. It never has more than one frame on the way.
#[derive(Debug)]
pub(crate) struct Schedule {
    refresh: Duration,
    latest: Duration,
    phase: Phase,
}

impl Schedule {
    /// A schedule for an output with this time between two refreshes, which
    /// has everything still to draw.
    pub(crate) fn new(refresh: Duration) -> Self {
        Self {
            refresh,
            latest: Duration::ZERO,
            phase: Phase::Due,
        }
    }

    pub(crate) fn set_refresh(&mut self, refresh: Duration) {
        self.refresh = refresh;
    }

    /// Notes that the output has to be drawn again.
    pub(crate) fn change(&mut self) {
        match &mut self.phase {
            Phase::Idle => self.phase = Phase::Due,
            Phase::Due => {}
            Phase::Showing { is_changed, .. } | Phase::Resting { is_changed, .. } => {
                *is_changed = true;
            }
        }
    }

    pub(crate) fn is_due(&self) -> bool {
        self.phase == Phase::Due
    }

    pub(crate) fn is_idle(&self) -> bool {
        self.phase == Phase::Idle
    }

    /// The time at which [`elapse`](Self::elapse) has something to do.
    pub(crate) fn deadline(&self) -> Option<Duration> {
        match self.phase {
            Phase::Idle | Phase::Due => None,
            Phase::Showing { until, .. } => until,
            Phase::Resting { until, .. } => Some(until),
        }
    }

    /// The first refresh after `now`, going by the last one that is known.
    pub(crate) fn next_refresh(&self, now: Duration) -> Duration {
        let since = now.saturating_sub(self.latest).as_nanos();
        let passed = since % self.refresh.as_nanos();
        let passed = Duration::from_nanos(u64::try_from(passed).unwrap_or(0));
        now.max(self.latest) + self.refresh - passed
    }

    /// Notes that the display got a frame. `until` is the time at which it
    /// appears, if that is known.
    pub(crate) fn submitted(&mut self, now: Duration, until: Option<Duration>) {
        self.phase = Phase::Showing {
            expected: self.next_refresh(now),
            until,
            is_changed: false,
        };
    }

    /// Forgets the frame that was on the way, because nobody will say that it
    /// appeared.
    pub(crate) fn start_over(&mut self) {
        self.phase = Phase::Due;
    }

    /// Notes that the display got nothing.
    pub(crate) fn rest(&mut self, now: Duration) {
        self.phase = Phase::Resting {
            until: self.next_refresh(now),
            is_changed: false,
        };
    }

    /// Notes that the display showed the frame that was on the way. Returns
    /// nothing when there was none.
    pub(crate) fn shown(&mut self, at: Duration) -> Option<End> {
        let Phase::Showing {
            expected,
            is_changed,
            ..
        } = self.phase
        else {
            return None;
        };
        let late = at.saturating_sub(expected) + self.refresh / 2;
        let missed = late.as_nanos() / self.refresh.as_nanos();
        self.latest = at;
        self.go_on(is_changed);
        Some(End::Shown {
            at,
            missed: u64::try_from(missed).unwrap_or(u64::MAX),
        })
    }

    /// Ends the present wait when its time has come.
    pub(crate) fn elapse(&mut self, now: Duration) -> Option<End> {
        let at = self.deadline().filter(|deadline| *deadline <= now)?;
        if let Phase::Resting { is_changed, .. } = self.phase {
            self.go_on(is_changed);
            return Some(End::Rested { at });
        }
        self.shown(at)
    }

    fn go_on(&mut self, is_changed: bool) {
        self.phase = if is_changed { Phase::Due } else { Phase::Idle };
    }
}
