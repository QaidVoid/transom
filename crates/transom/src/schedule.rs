//! Decides when an output draws, and when a frame counts as shown.

use std::time::Duration;

/// The least time that is kept free between a finished frame and its refresh.
const LEAST_MARGIN: Duration = Duration::from_millis(1);

/// How long the times of the refreshes can be told from the last one. The
/// clock of a display is not exactly that of the machine.
const FORESIGHT: Duration = Duration::from_secs(1);

/// Which part of the time between two refreshes a client may be wrong by when it
/// says at which one its content should be seen.
const PRECISION: u32 = 16;

/// Where an output is between two frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Nothing has changed since the last frame.
    Idle,
    /// Something changed and has not been drawn.
    Due { plan: Option<Plan> },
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

/// When the next frame is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Plan {
    start: Duration,
    /// The refresh that it does not miss when everything takes as long as
    /// usual.
    expected: Duration,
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
///
/// A frame starts as late as possible, so that it shows the newest content.
/// How late that is depends on how long the last frames took, and on a margin
/// that grows when one comes too late.
#[derive(Debug)]
pub(crate) struct Schedule {
    refresh: Duration,
    latest: Option<Duration>,
    /// How long it takes to draw a frame. Without it, every frame starts at
    /// once.
    work: Option<Duration>,
    margin: Duration,
    phase: Phase,
}

impl Schedule {
    /// A schedule for an output with this time between two refreshes, which
    /// has everything still to draw.
    pub(crate) fn new(refresh: Duration) -> Self {
        Self {
            refresh,
            latest: None,
            work: None,
            margin: LEAST_MARGIN,
            phase: Phase::Due { plan: None },
        }
    }

    pub(crate) fn set_refresh(&mut self, refresh: Duration) {
        self.refresh = refresh;
    }

    /// Notes that the output has to be drawn again.
    pub(crate) fn change(&mut self) {
        match &mut self.phase {
            Phase::Idle => self.phase = Phase::Due { plan: None },
            Phase::Due { .. } => {}
            Phase::Showing { is_changed, .. } | Phase::Resting { is_changed, .. } => {
                *is_changed = true;
            }
        }
    }

    /// Whether the next frame has to be drawn now. When it is too early for
    /// that, this decides when it is time.
    pub(crate) fn is_due(&mut self, now: Duration) -> bool {
        let Phase::Due { plan } = self.phase else {
            return false;
        };
        let plan = plan.unwrap_or_else(|| self.plan(now));
        self.phase = Phase::Due { plan: Some(plan) };
        plan.start <= now
    }

    /// Notes that the display takes no frame at present. When it does again,
    /// [`is_due`](Self::is_due) decides anew.
    pub(crate) fn hold(&mut self) {
        if let Phase::Due { plan } = &mut self.phase {
            *plan = None;
        }
    }

    fn plan(&self, now: Duration) -> Plan {
        let next = self.next_refresh(now);
        let is_known = self.latest.is_some_and(|latest| now < latest + FORESIGHT);
        let Some(work) = self.work.filter(|_| is_known) else {
            return Plan {
                start: now,
                expected: next + self.refresh,
            };
        };
        let lead = work + self.margin;
        if now + lead <= next {
            return Plan {
                start: next - lead,
                expected: next,
            };
        }
        let after = next + self.refresh;
        let start = match now + work <= next {
            true => now,
            false => now.max(after.saturating_sub(lead)),
        };
        Plan {
            start,
            expected: after,
        }
    }

    pub(crate) fn is_idle(&self) -> bool {
        self.phase == Phase::Idle
    }

    /// The time at which [`elapse`](Self::elapse) or
    /// [`is_due`](Self::is_due) has something to do.
    pub(crate) fn deadline(&self) -> Option<Duration> {
        match self.phase {
            Phase::Idle => None,
            Phase::Due { plan } => plan.map(|plan| plan.start),
            Phase::Showing { until, .. } => until,
            Phase::Resting { until, .. } => Some(until),
        }
    }

    /// The first refresh after `now`, going by the last one that is known.
    pub(crate) fn next_refresh(&self, now: Duration) -> Duration {
        let latest = self.latest.unwrap_or(now);
        let since = now.saturating_sub(latest).as_nanos();
        let passed = since % self.refresh.as_nanos();
        let passed = Duration::from_nanos(u64::try_from(passed).unwrap_or(0));
        now.max(latest) + self.refresh - passed
    }

    /// When content can be taken in that must not be seen before `time`. That is
    /// right after the last refresh before it. When the refreshes are not known,
    /// it is the time itself.
    pub(crate) fn opening(&self, time: Duration) -> Duration {
        let Some(latest) = self.latest.filter(|latest| time < *latest + FORESIGHT) else {
            return time;
        };
        let since = time.saturating_sub(latest + self.refresh / PRECISION);
        let refreshes = since.as_nanos().saturating_sub(1) / self.refresh.as_nanos();
        latest + self.refresh * u32::try_from(refreshes).unwrap_or(u32::MAX)
    }

    /// Notes that the display got a frame. `until` is the time at which it
    /// appears, if that is known.
    pub(crate) fn submitted(&mut self, now: Duration, until: Option<Duration>) {
        let expected = match self.phase {
            Phase::Due { plan: Some(plan) } => plan.expected,
            _ => self.next_refresh(now),
        };
        self.phase = Phase::Showing {
            expected,
            until,
            is_changed: false,
        };
    }

    /// Notes how long it took to draw a frame. Longer times count at once, and
    /// shorter ones bit by bit.
    pub(crate) fn took(&mut self, work: Duration) {
        let usual = self.work.unwrap_or_default();
        self.work = Some(work.max(usual - usual / 64));
    }

    /// Forgets the frame that was on the way, because nobody will say that it
    /// appeared.
    pub(crate) fn start_over(&mut self) {
        self.phase = Phase::Due { plan: None };
    }

    /// Notes that the display got nothing.
    pub(crate) fn rest(&mut self, now: Duration) {
        self.phase = Phase::Resting {
            until: self.next_refresh(now),
            is_changed: false,
        };
    }

    /// Notes that an output without a display has a new picture, which counts as
    /// shown at `until`.
    pub(crate) fn pretend(&mut self, until: Duration) {
        self.phase = Phase::Showing {
            expected: until,
            until: Some(until),
            is_changed: false,
        };
    }

    /// Lets the picture that nobody draws count as shown at the next refresh, if
    /// that is earlier.
    pub(crate) fn hurry(&mut self, now: Duration) {
        let next = self.next_refresh(now);
        if let Phase::Showing {
            expected,
            until: Some(until),
            ..
        } = &mut self.phase
            && next < *until
        {
            (*expected, *until) = (next, next);
        }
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
        self.margin = match missed {
            0 => (self.margin - self.margin / 16_384).max(LEAST_MARGIN),
            _ => (self.margin * 2).min(self.refresh.max(LEAST_MARGIN)),
        };
        self.latest = Some(at);
        self.go_on(is_changed);
        Some(End::Shown {
            at,
            missed: u64::try_from(missed).unwrap_or(u64::MAX),
        })
    }

    /// Ends the present wait when its time has come.
    pub(crate) fn elapse(&mut self, now: Duration) -> Option<End> {
        match self.phase {
            Phase::Resting { until, is_changed } if until <= now => {
                self.go_on(is_changed);
                Some(End::Rested { at: until })
            }
            Phase::Showing {
                until: Some(until), ..
            } if until <= now => self.shown(until),
            _ => None,
        }
    }

    fn go_on(&mut self, is_changed: bool) {
        self.phase = match is_changed {
            true => Phase::Due { plan: None },
            false => Phase::Idle,
        };
    }
}
