//! Reading, checking and evaluating a configuration.

use std::{
    fmt, fs, io,
    path::{Path, PathBuf},
    thread::{self, JoinHandle},
};

use stav::{
    AttrPath, Diagnostics, FileDiagnostic, Host, ImportRoot, Limits, Loader, MemoryLoader,
    RootSpec, Severity,
};
use stav_caps::DiskLoader;

use crate::{config::Config, schema::Source};

const PRELUDE: &str = include_str!("prelude.stav");

/// The largest file of a configuration, in bytes.
const MAX_FILE: usize = 1024 * 1024;

/// How many errors are shown. One mistake can cause thousands.
const MAX_SHOWN: usize = 20;

/// A configuration that cannot be used. The text says why, with the place of
/// each error.
#[derive(Clone)]
pub struct Invalid(Diagnostics);

impl fmt::Debug for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for Invalid {}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let is_error = |item: &&FileDiagnostic| item.diagnostic.severity == Severity::Error;
        let shown = self.0.iter().filter(is_error).take(MAX_SHOWN).cloned();
        write!(f, "{}", self.0.with_items(shown))?;
        let count = self.0.iter().filter(is_error).count();
        match count.saturating_sub(MAX_SHOWN) {
            0 => Ok(()),
            more => writeln!(f, "and {more} more errors"),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        let loader = MemoryLoader::new().with_file("built-in/transom.stav", "");
        evaluate(loader, Path::new("built-in/transom.stav"))
            .unwrap_or_else(|error| panic!("the built-in settings do not work: {error}"))
    }
}

/// Loads the configuration whose main file is at `path`.
///
/// The file can include and import others from its directory and below. When
/// `path` is a symbolic link, the directory of the real file counts.
///
/// This can take long for a large configuration, or for one that computes
/// much. The compositor uses [`load_in_background`].
///
/// # Errors
///
/// Fails when a file cannot be read, when the configuration has a mistake,
/// and when it needs more steps or memory than it may use.
pub fn load(path: &Path) -> Result<Config, Invalid> {
    let real = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    evaluate(DiskLoader::default(), &real)
}

/// Does what [`load`] does on a thread of its own, and hands the result to
/// `done` on that thread. The thread cannot be stopped.
///
/// # Errors
///
/// Fails when the thread cannot be created.
pub fn load_in_background(
    path: PathBuf,
    done: impl FnOnce(Result<Config, Invalid>) + Send + 'static,
) -> io::Result<JoinHandle<()>> {
    thread::Builder::new()
        .name("config".into())
        .spawn(move || done(load(&path)))
}

fn evaluate(loader: impl Loader + 'static, entry: &Path) -> Result<Config, Invalid> {
    let mut host = Host::new(loader);
    host.max_source_len = MAX_FILE;
    host.prelude
        .push(stav::Source::new("transom/prelude.stav", PRELUDE));
    let directory = entry.parent().unwrap_or(Path::new(""));
    let root = RootSpec::new(
        "Config",
        vec![entry.to_owned()],
        vec![ImportRoot::new(directory)],
    );
    let evaluated = stav::check(&host, &root)
        .and_then(|checked| checked.eval(&limits()))
        .map_err(Invalid)?;
    evaluated
        .get::<Source>(&AttrPath::default())
        .and_then(|source| source.into_config(&evaluated))
        .map_err(Invalid)
}

/// What the evaluation of a configuration may use. One with 10 000 binds and
/// as many rules needs less than a tenth of the steps and a fifth of the
/// memory.
fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.steps = 5_000_000;
    limits.value_bytes = 256 * 1024 * 1024;
    limits.string_bytes = 1024 * 1024;
    limits.collection_len = 100_000;
    limits.depth = 200;
    limits
}

#[cfg(test)]
#[path = "load_tests.rs"]
pub(crate) mod tests;
