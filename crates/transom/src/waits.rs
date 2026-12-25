//! Commits that wait for their buffers or for their time.

use std::{sync::Arc, time::Duration};

use smithay::{
    reexports::{
        calloop::{LoopHandle, RegistrationToken},
        wayland_server::{Client, DisplayHandle, Resource, protocol::wl_surface::WlSurface},
    },
    wayland::compositor::{Barrier, Cacheable},
};

use crate::compositor::Compositor;

/// How many commits of a client may wait at a time, whatever it is for.
pub(crate) const MAX_COMMITS: usize = 1 << 10;

/// Counts a commit until it is applied or its surface is gone, by one more
/// reference to the counter of its client.
#[derive(Debug, Default)]
pub(crate) struct Counted(pub(crate) Option<Arc<()>>);

impl Cacheable for Counted {
    fn commit(&mut self, _: &DisplayHandle) -> Self {
        std::mem::take(self)
    }

    fn merge_into(self, _: &mut Self, _: &DisplayHandle) {}
}

/// The commits that wait. A client can let one wait forever, so each is
/// forgotten together with its surface.
#[derive(Debug, Default)]
pub(crate) struct Waits(Vec<Wait>);

#[derive(Debug)]
struct Wait {
    surface: WlSurface,
    /// What tells that the wait is over.
    end: Barrier,
    reason: Reason,
}

#[derive(Debug)]
enum Reason {
    /// The GPU of the client has not finished the buffer. This is the source of
    /// the event that it has.
    Buffer(RegistrationToken),
    /// The content must not be seen before this time.
    Time(Duration),
}

impl Waits {
    pub(crate) fn add_buffer(
        &mut self,
        surface: &WlSurface,
        end: &Barrier,
        source: RegistrationToken,
    ) {
        self.add(surface, end, Reason::Buffer(source));
    }

    pub(crate) fn add_time(&mut self, surface: &WlSurface, end: &Barrier, time: Duration) {
        self.add(surface, end, Reason::Time(time));
    }

    fn add(&mut self, surface: &WlSurface, end: &Barrier, reason: Reason) {
        self.0.push(Wait {
            surface: surface.clone(),
            end: end.clone(),
            reason,
        });
    }

    /// Notes that a buffer is finished.
    pub(crate) fn finish(&mut self, end: &Barrier) {
        end.signal();
        self.0.retain(|wait| wait.end != *end);
    }

    /// The times before which content must not be seen.
    pub(crate) fn times(&self) -> impl Iterator<Item = (&WlSurface, Duration)> {
        self.0.iter().filter_map(|wait| match wait.reason {
            Reason::Buffer(_) => None,
            Reason::Time(time) => Some((&wait.surface, time)),
        })
    }

    /// Ends the waits for a time that `is_due`. Their clients are added to
    /// `freed`.
    pub(crate) fn elapse(
        &mut self,
        is_due: impl Fn(&WlSurface, Duration) -> bool,
        freed: &mut Vec<Client>,
    ) {
        let is_over = |wait: &mut Wait| match wait.reason {
            Reason::Buffer(_) => false,
            Reason::Time(time) => is_due(&wait.surface, time),
        };
        for wait in self.0.extract_if(.., is_over) {
            wait.end.signal();
            freed.extend(wait.surface.client());
        }
    }

    /// Forgets the commits of a surface that is gone.
    pub(crate) fn forget(
        &mut self,
        surface: &WlSurface,
        event_loop: &LoopHandle<'static, Compositor>,
    ) {
        for wait in self.0.extract_if(.., |wait| wait.surface == *surface) {
            if let Reason::Buffer(source) = wait.reason {
                event_loop.remove(source);
            }
        }
    }
}
