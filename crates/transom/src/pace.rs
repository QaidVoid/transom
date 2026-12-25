//! Finds the surfaces that change all the time, such as videos and games.

use std::{cell::Cell, time::Duration};

use smithay::{
    backend::renderer::{
        element::Kind,
        utils::{CommitCounter, RendererSurfaceStateUserData},
    },
    wayland::compositor::SurfaceData,
};

/// The longest time between two pictures of something that moves.
const SLOWEST: Duration = Duration::from_millis(100);

/// The number of pictures after which a surface counts as moving.
const ENOUGH: u32 = 10;

/// The last changes of a surface.
#[derive(Debug, Clone, Copy, Default)]
struct Pace {
    content: Option<CommitCounter>,
    at: Duration,
    /// The number of changes that came shortly after each other.
    changes: u32,
}

impl Pace {
    /// Takes in what is drawn at the time `now`.
    fn follow(&mut self, content: CommitCounter, now: Duration) {
        let is_soon = now.saturating_sub(self.at) <= SLOWEST;
        if self.content != Some(content) {
            self.content = Some(content);
            self.at = now;
            self.changes = match is_soon {
                true => self.changes.saturating_add(1),
                false => 0,
            };
        } else if !is_soon {
            self.changes = 0;
        }
    }

    fn is_moving(&self) -> bool {
        self.changes >= ENOUGH
    }
}

/// Tells whether a surface that is drawn at the time `now` is worth a plane of
/// the display for itself. That saves work only when its picture changes often.
pub(crate) fn kind_at(now: Duration) -> impl Fn(&SurfaceData) -> Kind {
    move |states| {
        let content = states
            .data_map
            .get::<RendererSurfaceStateUserData>()
            .and_then(|state| state.lock().ok())
            .map(|state| state.current_commit());
        let Some(content) = content else {
            return Kind::Unspecified;
        };
        states.data_map.insert_if_missing(Cell::<Pace>::default);
        let pace = states.data_map.get::<Cell<Pace>>();
        let cell = pace.expect("it was inserted on this thread");
        let mut pace = cell.get();
        pace.follow(content, now);
        cell.set(pace);
        match pace.is_moving() {
            true => Kind::ScanoutCandidate,
            false => Kind::Unspecified,
        }
    }
}

#[cfg(test)]
#[path = "pace_tests.rs"]
mod tests;
