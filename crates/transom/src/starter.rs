//! The first configuration of a user.

use std::{
    env,
    fs::{self, File},
    io::{self, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
};

use tracing::{info, warn};
use transom_config::Config;

/// Writes a configuration to begin with, unless there is something at this path
/// already. Returns whether it did.
pub(crate) fn write(path: &Path) -> bool {
    match create(path) {
        Ok(()) => {
            info!(path = %path.display(), "wrote a configuration to begin with");
            true
        }
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => false,
        Err(error) => {
            warn!(%error, path = %path.display(), "no configuration could be written");
            false
        }
    }
}

fn create(path: &Path) -> io::Result<()> {
    if let Some(directory) = path.parent() {
        fs::create_dir_all(directory)?;
    }
    let mut file = File::create_new(path)?;
    file.write_all(transom_config::starter(is_installed).as_bytes())
        .inspect_err(|_| {
            let _ = fs::remove_file(path);
        })
}

/// The configuration to begin with, for when there is none that can be used.
pub(crate) fn config() -> Config {
    Config::starter(&transom_config::starter(is_installed))
}

/// Whether there is a program with this name.
fn is_installed(name: &str) -> bool {
    let is_program = |path: &Path| {
        let data = fs::metadata(path);
        data.is_ok_and(|data| data.is_file() && data.permissions().mode() & 0o111 != 0)
    };
    let path = env::var_os("PATH").unwrap_or_default();
    env::split_paths(&path).any(|directory| is_program(&directory.join(name)))
}
