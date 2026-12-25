//! The connections of the clients, kept to cut those that do not end alone.

use std::{io, net::Shutdown, os::unix::net::UnixStream};

use smithay::reexports::wayland_server::{Client, DisplayHandle, backend::ClientId};
use tracing::debug;

/// The connections of all clients.
#[derive(Debug, Default)]
pub(crate) struct Lines {
    list: Vec<(ClientId, UnixStream)>,
}

impl Lines {
    pub(crate) fn add(&mut self, client: &Client, line: UnixStream) {
        self.list.push((client.id(), line));
    }

    /// All clients that did not end yet, as far as anybody knows.
    pub(crate) fn clients(&self) -> impl Iterator<Item = &ClientId> {
        self.list.iter().map(|(id, _)| id)
    }

    /// Cuts the connections of all clients that count as gone.
    ///
    /// A client that breaks a rule outside a request of its own, for example with
    /// a change that had to wait, counts as gone at once. One more request would
    /// still be handled, which must not happen, and none may ever come.
    pub(crate) fn cut(&mut self, display: &DisplayHandle) {
        let backend = display.backend_handle();
        let is_there = |id: &ClientId| backend.get_client_data(id.clone()).is_ok();
        if self.list.iter().all(|(id, _)| is_there(id)) {
            return;
        }
        if let Err(error) = display.clone().flush_clients() {
            debug!(%error, "not every client could be told why it ends");
        }
        self.list.retain(|(id, line)| {
            let is_there = is_there(id);
            if !is_there && let Err(error) = end(line) {
                debug!(%error, "a connection could not be cut");
            }
            is_there
        });
    }
}

/// Ends a connection, unless the other side did that already.
fn end(line: &UnixStream) -> io::Result<()> {
    match line.shutdown(Shutdown::Both) {
        Err(error) if error.kind() == io::ErrorKind::NotConnected => Ok(()),
        result => result,
    }
}
