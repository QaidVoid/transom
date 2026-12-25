//! Tells clients when to go on, whether or not anybody can see them.
//!
//! A client asks for a callback when it wants to draw again, and it can let a
//! commit wait until the content before was seen. Both end with the frame that
//! shows the content. When no frame does, they end after a while.

use std::time::Duration;

use smithay::{
    reexports::wayland_server::{
        Client, Resource,
        protocol::{wl_callback::WlCallback, wl_surface::WlSurface},
    },
    wayland::{
        compositor::{Barrier, SurfaceAttributes, SurfaceData, with_states},
        fifo::{FifoBarrierCachedState, FifoCachedState},
    },
};

/// How long a client waits at most before it goes on. That is how often a
/// surface that nobody can see may draw.
pub(crate) const PATIENCE: Duration = Duration::from_secs(1);

/// Notes what the next commit of a surface wants from the ones around it.
/// Returns what tells that the content before it was seen, if it has to wait
/// for that.
pub(crate) fn take_turn(states: &SurfaceData) -> Option<Barrier> {
    let wishes = *states.cached_state.get::<FifoCachedState>().pending();
    let mut turns = states.cached_state.get::<FifoBarrierCachedState>();
    let turn = &mut turns.pending().barrier;
    let before = turn.take_if(|_| wishes.wait_barrier);
    if wishes.set_barrier {
        *turn = Some(Barrier::new(false));
    }
    before.filter(|before| !before.is_signaled())
}

/// Whether a client waits for something about the present content of a surface.
pub(crate) fn is_awaited(states: &SurfaceData) -> bool {
    let mut attributes = states.cached_state.get::<SurfaceAttributes>();
    let mut turns = states.cached_state.get::<FifoBarrierCachedState>();
    let turn = turns.current().barrier.as_ref();
    !attributes.current().frame_callbacks.is_empty() || turn.is_some_and(|turn| !turn.is_signaled())
}

/// What clients wait for.
#[derive(Debug, Default)]
pub(crate) struct Signs {
    callbacks: Vec<WlCallback>,
    turns: Vec<(Barrier, Client)>,
}

impl Signs {
    pub(crate) fn is_empty(&self) -> bool {
        self.callbacks.is_empty() && self.turns.is_empty()
    }

    /// Takes everything that is about the present content of a surface.
    pub(crate) fn take(&mut self, surface: &WlSurface, states: &SurfaceData) {
        let mut attributes = states.cached_state.get::<SurfaceAttributes>();
        self.callbacks
            .append(&mut attributes.current().frame_callbacks);
        let mut turns = states.cached_state.get::<FifoBarrierCachedState>();
        let turn = turns.current().barrier.take();
        self.turns.extend(turn.zip(surface.client()));
    }

    /// Lets the clients go on. Those with commits that waited are added to
    /// `freed`.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the protocol counts milliseconds and starts again after 49 days"
    )]
    pub(crate) fn give(&mut self, now: Duration, freed: &mut Vec<Client>) {
        for callback in self.callbacks.drain(..) {
            callback.done(now.as_millis() as u32);
        }
        for (turn, client) in self.turns.drain(..) {
            turn.signal();
            freed.push(client);
        }
    }
}

/// The surfaces that no frame has shown since their clients began to wait.
#[derive(Debug, Default)]
pub(crate) struct Overlooked(Vec<(WlSurface, Option<Duration>)>);

impl Overlooked {
    /// Notes that a client waits for something about a surface.
    pub(crate) fn add(&mut self, surface: &WlSurface) {
        if self.0.iter().all(|(known, _)| known != surface) {
            self.0.push((surface.clone(), None));
        }
    }

    /// Forgets the surfaces that a frame has taken care of, and starts to count
    /// the time for new ones.
    pub(crate) fn check(&mut self, now: Duration) {
        self.0.retain_mut(|(surface, until)| {
            until.get_or_insert(now + PATIENCE);
            with_states(surface, is_awaited)
        });
    }

    /// The time at which [`elapse`](Self::elapse) has something to do.
    pub(crate) fn deadline(&self) -> Option<Duration> {
        self.0.iter().filter_map(|(_, until)| *until).min()
    }

    /// Lets the clients go on that have waited long enough.
    pub(crate) fn elapse(&mut self, now: Duration, freed: &mut Vec<Client>) {
        let is_over = |until: Option<Duration>| until.is_some_and(|until| until <= now);
        for (surface, _) in self.0.extract_if(.., |(_, until)| is_over(*until)) {
            let mut signs = Signs::default();
            with_states(&surface, |states| signs.take(&surface, states));
            signs.give(now, freed);
        }
    }
}
