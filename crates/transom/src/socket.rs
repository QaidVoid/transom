//! The socket on which programs find the compositor.

use std::path::Path;

use smithay::reexports::wayland_server::{BindError, ListeningSocket};

/// How many compositors of one user can run beside each other.
const MAX_SOCKETS: u32 = 32;

/// Creates a socket in `directory` under the first free name and returns both.
/// What a compositor left there when it crashed is replaced. The socket is
/// removed when it is dropped.
///
/// The name `wayland-0` is never used, because programs try it when nobody
/// tells them a name.
pub(crate) fn listen(directory: &Path) -> Result<(ListeningSocket, String), BindError> {
    for number in 1..=MAX_SOCKETS {
        let name = format!("wayland-{number}");
        match ListeningSocket::bind_absolute(directory.join(&name)) {
            Err(BindError::AlreadyInUse) => {}
            result => return result.map(|socket| (socket, name)),
        }
    }
    Err(BindError::AlreadyInUse)
}
