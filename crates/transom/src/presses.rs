//! What the user did last, so that a client can prove that it acts on that, and
//! so that a new window does not get what the user types for another one.

use std::sync::atomic::{AtomicU64, Ordering};

use rustix::process::{Pid, getpgid};
use smithay::{
    reexports::wayland_server::{Client, DisplayHandle, Resource, protocol::wl_surface::WlSurface},
    utils::Serial,
};

use crate::compositor::attention;

/// How many keys and buttons are remembered. A client that is a little slow
/// still answers to an earlier one.
const REMEMBERED: usize = 16;

/// How many started programs are remembered.
const STARTED: usize = 64;

/// The last keys and buttons, and the clients that learned about them.
#[derive(Debug, Default)]
pub(crate) struct Presses {
    list: Vec<(Serial, Client)>,
    /// The client on which something was dropped after them.
    dropped_on: Option<Client>,
    /// Counts everything that happens here, so that one can tell what was first.
    moment: u64,
    /// The last programs that the compositor started, by the number of their
    /// process group, and when that was.
    started: Vec<(Pid, u64)>,
}

/// When the user dealt with a client.
#[derive(Debug, Default)]
pub(crate) struct Attention {
    /// When it was started or connected, or when it learned about a key or a
    /// button.
    used: AtomicU64,
    /// When it learned about a key that types something.
    typed: AtomicU64,
}

impl Attention {
    /// Whether the user typed into this client after dealing with the other
    /// one. That is never so for a client and itself.
    pub(crate) fn is_newer(&self, other: &Self) -> bool {
        self.typed.load(Ordering::Relaxed) > other.used.load(Ordering::Relaxed)
    }
}

impl Presses {
    fn tick(&mut self) -> u64 {
        self.moment += 1;
        self.moment
    }

    /// Notes that a surface learns about a key or a button.
    pub(crate) fn note(&mut self, serial: Serial, surface: Option<&WlSurface>) {
        self.dropped_on = None;
        if let Some(client) = surface.and_then(Resource::client) {
            let moment = self.tick();
            attention(&client).used.store(moment, Ordering::Relaxed);
            if self.list.len() == REMEMBERED {
                self.list.remove(0);
            }
            self.list.push((serial, client));
        }
    }

    /// Notes that the last key typed something into a surface.
    pub(crate) fn typed(&self, surface: Option<&WlSurface>) {
        if let Some(client) = surface.and_then(Resource::client) {
            let typed = &attention(&client).typed;
            typed.store(self.moment, Ordering::Relaxed);
        }
    }

    /// Notes that the compositor started a program, which leads a process group
    /// of its own.
    pub(crate) fn started(&mut self, program: Pid) {
        let moment = self.tick();
        self.started.retain(|(known, _)| *known != program);
        if self.started.len() == STARTED {
            self.started.remove(0);
        }
        self.started.push((program, moment));
    }

    /// Notes that a client connected. When it belongs to a program that the
    /// compositor started, the start is what counts.
    pub(crate) fn connected(&mut self, client: &Client, handle: &DisplayHandle) {
        let process = client.get_credentials(handle).ok();
        let process = process.and_then(|process| Pid::from_raw(process.pid));
        let group = process.and_then(|process| getpgid(Some(process)).ok());
        let mut started = self.started.iter();
        let start = started.find(|(program, _)| Some(*program) == group);
        let start = start.map(|(_, moment)| *moment);
        let moment = start.unwrap_or_else(|| self.tick());
        attention(client).used.store(moment, Ordering::Relaxed);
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
