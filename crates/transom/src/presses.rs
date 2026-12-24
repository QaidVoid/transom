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
    /// The client on which something was dropped after them.
    dropped_on: Option<Client>,
}

impl Presses {
    /// Notes that a surface learns about a key or a button.
    pub(crate) fn note(&mut self, serial: Serial, surface: Option<&WlSurface>) {
        self.dropped_on = None;
        if let Some(client) = surface.and_then(Resource::client) {
            if self.list.len() == REMEMBERED {
                self.list.remove(0);
            }
            self.list.push((serial, client));
        }
    }

    /// Notes that the user dropped something on a client. That has no number, so
    /// the client may act on it with any, until the next key or button.
    pub(crate) fn drop_on(&mut self, client: Option<Client>) {
        self.dropped_on = client;
    }

    /// Whether a client learned about a key or a button with this number.
    pub(crate) fn has(&self, serial: Serial, client: Option<&Client>) -> bool {
        let mut list = self.list.iter();
        let is_known = list.any(|(known, owner)| *known == serial && Some(owner) == client);
        is_known || (client.is_some() && self.dropped_on.as_ref() == client)
    }
}
