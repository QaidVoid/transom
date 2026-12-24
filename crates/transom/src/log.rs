//! The log file.

use std::{
    fs::{self, File},
    io::{self, Write},
    panic,
    path::{Path, PathBuf},
    str::FromStr,
    sync::Mutex,
};

use tracing::{error, level_filters::LevelFilter};
use tracing_subscriber::{filter::Targets, layer::SubscriberExt, util::SubscriberInitExt};

/// How large a log file can get. Together with the one before it, a session
/// uses twice as much at most.
const MAX_SIZE: u64 = 4 * 1024 * 1024;

/// Writes everything that is logged from now on to `path`, panics included.
/// What was there before is kept as one older file, with `.old` at the end of
/// its name.
///
/// `filter` chooses what is written, such as `debug` or
/// `info,smithay=warn`. The latter is also what applies without one that makes
/// sense.
///
/// # Errors
///
/// Fails when the file cannot be created.
pub fn start(path: PathBuf, filter: Option<&str>) -> io::Result<()> {
    let file = Mutex::new(CappedFile::create(path, MAX_SIZE)?);
    let filter = filter
        .and_then(|filter| Targets::from_str(filter).ok())
        .unwrap_or_else(|| {
            Targets::new()
                .with_default(LevelFilter::INFO)
                .with_target("smithay", LevelFilter::WARN)
        });
    let lines = tracing_subscriber::fmt::layer()
        .with_ansi(false)
        .with_writer(file);
    tracing_subscriber::registry()
        .with(lines)
        .with(filter)
        .try_init()
        .map_err(io::Error::other)?;
    let usual = panic::take_hook();
    panic::set_hook(Box::new(move |details| {
        error!("{details}");
        usual(details);
    }));
    Ok(())
}

/// A file that starts anew before it gets too large.
#[derive(Debug)]
struct CappedFile {
    file: File,
    path: PathBuf,
    size: u64,
    limit: u64,
}

impl CappedFile {
    fn create(path: PathBuf, limit: u64) -> io::Result<Self> {
        if let Some(directory) = path.parent() {
            fs::create_dir_all(directory)?;
        }
        Ok(Self {
            file: begin(&path)?,
            path,
            size: 0,
            limit,
        })
    }
}

/// Moves the present file out of the way and creates an empty one.
fn begin(path: &Path) -> io::Result<File> {
    let mut old = path.as_os_str().to_owned();
    old.push(".old");
    match fs::rename(path, old) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => File::create(path),
    }
}

impl Write for CappedFile {
    fn write(&mut self, text: &[u8]) -> io::Result<usize> {
        let length = u64::try_from(text.len()).unwrap_or(u64::MAX);
        if self.size > 0 && self.size.saturating_add(length) > self.limit {
            self.file = begin(&self.path)?;
            self.size = 0;
        }
        self.file.write_all(text)?;
        self.size += length;
        Ok(text.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[cfg(test)]
#[path = "log_tests.rs"]
mod tests;
