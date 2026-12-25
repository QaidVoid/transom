//! What the user did last, so that a client can prove that it acts on that, and
//! so that a new window does not get what the user types for another one.

use std::{
    fs, iter,
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use rustix::process::{Pid, getpgid};
use smithay::{
    reexports::wayland_server::{
        Client, DisplayHandle, Resource, backend::ClientId, protocol::wl_surface::WlSurface,
    },
    utils::Serial,
};
use transom_core::WorkspaceId;

use crate::compositor::attention;

/// How many keys and buttons are remembered. A client that is a little slow
/// still answers to an earlier one.
const REMEMBERED: usize = 16;

/// How many started programs are remembered.
const STARTED: usize = 64;

/// How far a client can descend from a started program.
const NESTING: usize = 16;

/// A key or a button.
#[derive(Debug)]
struct Press {
    serial: Serial,
    client: Client,
    moment: u64,
    time: Duration,
}

/// The last keys and buttons, and the clients that learned about them.
#[derive(Debug, Default)]
pub(crate) struct Presses {
    list: Vec<Press>,
    /// The client on which something was dropped after them.
    dropped_on: Option<Client>,
    /// Counts everything that happens here, so that one can tell what was first.
    moment: u64,
    /// The last programs that the compositor started, by the number of their
    /// process group.
    started: Vec<(Pid, Beginning)>,
}

/// What a program was started for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// For a workspace.
    Workspace(WorkspaceId),
    /// For a scratchpad, by the number of the start.
    Scratchpad(u64),
}

/// How a program began.
#[derive(Debug, Clone, Copy)]
struct Beginning {
    moment: u64,
    purpose: Option<Purpose>,
}

/// When the user dealt with a client.
#[derive(Debug, Default)]
pub(crate) struct Attention {
    /// When it was started or connected, or when it learned about a key or a
    /// button.
    used: AtomicU64,
    /// When it learned about a key that types something.
    typed: AtomicU64,
    /// How it began, if it was started for something.
    beginning: OnceLock<Beginning>,
}

impl Attention {
    /// Whether the user typed into this client after dealing with the other
    /// one. That is never so for a client and itself.
    pub(crate) fn is_newer(&self, other: &Self) -> bool {
        self.typed.load(Ordering::Relaxed) > other.used.load(Ordering::Relaxed)
    }

    /// The workspace that this client was started for, as long as the user did
    /// not deal with it.
    pub(crate) fn workspace(&self) -> Option<WorkspaceId> {
        let used = self.used.load(Ordering::Relaxed);
        let beginning = self.beginning.get();
        match beginning.filter(|it| it.moment == used)?.purpose? {
            Purpose::Workspace(id) => Some(id),
            Purpose::Scratchpad(_) => None,
        }
    }

    /// The number of the start for a scratchpad that this client comes from.
    pub(crate) fn scratchpad(&self) -> Option<u64> {
        match self.beginning.get()?.purpose? {
            Purpose::Scratchpad(number) => Some(number),
            Purpose::Workspace(_) => None,
        }
    }

    fn begin(&self, beginning: Beginning) {
        self.used.store(beginning.moment, Ordering::Relaxed);
        if beginning.purpose.is_some() {
            self.beginning.get_or_init(|| beginning);
        }
    }

    /// Notes that the user wanted something from this client at a moment.
    pub(crate) fn wanted(&self, moment: u64) {
        self.used.fetch_max(moment, Ordering::Relaxed);
    }
}

impl Presses {
    /// Begins the next moment.
    pub(crate) fn tick(&mut self) -> u64 {
        self.moment += 1;
        self.moment
    }

    /// Notes that a surface learns about a key or a button.
    pub(crate) fn note(&mut self, serial: Serial, surface: Option<&WlSurface>, time: Duration) {
        self.dropped_on = None;
        if let Some(client) = surface.and_then(Resource::client) {
            let moment = self.tick();
            attention(&client).used.store(moment, Ordering::Relaxed);
            if self.list.len() == REMEMBERED {
                self.list.remove(0);
            }
            self.list.push(Press {
                serial,
                client,
                moment,
                time,
            });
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
    pub(crate) fn started(&mut self, program: Pid, purpose: Option<Purpose>) {
        let moment = self.tick();
        self.started.retain(|(known, _)| *known != program);
        if self.started.len() == STARTED {
            self.started.remove(0);
        }
        self.started.push((program, Beginning { moment, purpose }));
    }

    /// Notes that a client connected. When it belongs to a program that the
    /// compositor started, the start is what counts. One that the compositor
    /// connected itself says for what `purpose` that was.
    ///
    /// A program can leave the process group. It then still counts as started for
    /// a scratchpad when it descends from one that was.
    pub(crate) fn connected(
        &mut self,
        client: &Client,
        handle: &DisplayHandle,
        purpose: Option<Purpose>,
    ) {
        let process = client.get_credentials(handle).ok();
        let process = process.and_then(|process| Pid::from_raw(process.pid));
        let group = process.and_then(|process| getpgid(Some(process)).ok());
        let mut started = self.started.iter();
        let start = started.find(|(program, _)| Some(*program) == group);
        let start = start.map(|(_, beginning)| *beginning);
        attention(client).begin(start.unwrap_or_else(|| Beginning {
            moment: self.tick(),
            purpose: purpose.or_else(|| self.scratchpad_of(process?)),
        }));
    }

    /// The start for a scratchpad from which a process descends.
    fn scratchpad_of(&self, process: Pid) -> Option<Purpose> {
        let is_for_one = |beginning: &Beginning| {
            let purpose = beginning.purpose;
            matches!(purpose, Some(Purpose::Scratchpad(_)))
        };
        let starts = self.started.iter().filter(|(_, it)| is_for_one(it));
        let starts: Vec<_> = starts.collect();
        if starts.is_empty() {
            return None;
        }
        let mut line = iter::successors(Some(process), |process| parent(*process)).take(NESTING);
        line.find_map(|process| {
            let mut starts = starts.iter();
            starts.find(|(program, _)| *program == process)?.1.purpose
        })
    }

    /// Notes that the user dropped something on a client. That has no number, so
    /// the client may act on it with any, until the next key or button.
    pub(crate) fn drop_on(&mut self, client: Option<Client>) {
        self.dropped_on = client;
    }

    /// The moment of the key or button with this number, when the client learned
    /// about it and it is not older than `since`.
    pub(crate) fn find(&self, serial: Serial, client: &ClientId, since: Duration) -> Option<u64> {
        let mut list = self.list.iter();
        let press = list.find(|press| press.serial == serial && press.client.id() == *client);
        press
            .filter(|press| press.time >= since)
            .map(|press| press.moment)
    }

    /// Whether a client learned about a key or a button with this number.
    pub(crate) fn has(&self, serial: Serial, client: Option<&Client>) -> bool {
        let mut list = self.list.iter();
        let is_known = list.any(|press| press.serial == serial && Some(&press.client) == client);
        is_known || (client.is_some() && self.dropped_on.as_ref() == client)
    }
}

/// The process that started another one.
fn parent(process: Pid) -> Option<Pid> {
    let status = fs::read_to_string(format!("/proc/{}/stat", process.as_raw_nonzero())).ok()?;
    let (_, status) = status.rsplit_once(')')?;
    Pid::from_raw(status.split_whitespace().nth(1)?.parse().ok()?)
}

#[cfg(test)]
#[path = "presses_tests.rs"]
mod tests;
