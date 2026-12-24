//! What the user did last, so that a client can prove that it acts on that.

use smithay::{
    reexports::wayland_server::{Client, Resource, protocol::wl_surface::WlSurface},
    utils::Serial,
};

/// How many keys and buttons are remembered. A client that is a little slow
/// still answers to an earlier one.
const REMEMBERED: usize = 16;

/// The last keys and buttons, and the clients that learned about them.
#[derive(Debug, Default)]
pub(crate) struct Presses {
    list: Vec<(Serial, Client)>,
}

impl Presses {
    /// Notes that a surface learns about a key or a button.
    pub(crate) fn note(&mut self, serial: Serial, surface: Option<&WlSurface>) {
        if let Some(client) = surface.and_then(Resource::client) {
            if self.list.len() == REMEMBERED {
                self.list.remove(0);
            }
            self.list.push((serial, client));
        }
    }

    /// Whether a client learned about a key or a button with this number.
    pub(crate) fn has(&self, serial: Serial, client: Option<&Client>) -> bool {
        let mut list = self.list.iter();
        list.any(|(known, owner)| *known == serial && Some(owner) == client)
    }
}
