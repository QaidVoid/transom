//! Commits that wait until the GPU of a client has finished their buffers.

use smithay::{
    reexports::{
        calloop::{LoopHandle, RegistrationToken},
        wayland_server::{Client, Resource, protocol::wl_surface::WlSurface},
    },
    wayland::compositor::Barrier,
};

use crate::compositor::Compositor;

/// How many commits of a client may wait at a time. Each keeps a file open.
pub(crate) const MAX_COMMITS: usize = 1 << 10;

/// The commits that wait. A client can let one wait forever, so each is
/// forgotten together with its surface.
#[derive(Debug, Default)]
pub(crate) struct Waits(Vec<Wait>);

#[derive(Debug)]
struct Wait {
    surface: WlSurface,
    /// What tells that the buffer is finished.
    picture: Barrier,
    /// The source of the event that it is.
    source: RegistrationToken,
}

impl Waits {
    /// How many commits of a client wait.
    pub(crate) fn of(&self, client: &Client) -> usize {
        let is_own = |wait: &&Wait| wait.surface.client().as_ref() == Some(client);
        self.0.iter().filter(is_own).count()
    }

    pub(crate) fn add(&mut self, surface: WlSurface, picture: Barrier, source: RegistrationToken) {
        self.0.push(Wait {
            surface,
            picture,
            source,
        });
    }

    /// Notes that a buffer is finished.
    pub(crate) fn finish(&mut self, picture: &Barrier) {
        self.0.retain(|wait| wait.picture != *picture);
    }

    /// Forgets the commits of a surface that is gone.
    pub(crate) fn forget(
        &mut self,
        surface: &WlSurface,
        event_loop: &LoopHandle<'static, Compositor>,
    ) {
        for wait in self.0.extract_if(.., |wait| wait.surface == *surface) {
            event_loop.remove(wait.source);
        }
    }
}
