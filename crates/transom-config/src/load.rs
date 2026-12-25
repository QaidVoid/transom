//! Reading, checking and evaluating a configuration.

use std::{borrow::Cow, fmt, fs, path::Path};

use stav::{
    AttrPath, Diagnostics, Evaluated, FileDiagnostic, Host, ImportRoot, Limits, LoadError, Loader,
    Marks, MemoryLoader, RelPath, RootSpec, Severity,
};
use stav_caps::DiskLoader;

use crate::{config::Config, schema::Source};

/// The name of the type of all settings.
const ROOT: &str = "Config";

/// The key that gets the action that somebody asks for.
const ASKED: &str = "F1";

const PRELUDE: &str = include_str!("prelude.stav");

/// The largest file of a configuration, in bytes.
const MAX_FILE: usize = 1024 * 1024;

/// How many errors are shown. One mistake can cause thousands.
const MAX_SHOWN: usize = 20;

/// A configuration that cannot be used. The text says why, with the place of
/// each error.
#[derive(Clone)]
pub struct Invalid(Diagnostics);

/// One mistake in a configuration, for somebody who reads it on the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mistake {
    /// The file, unless the mistake belongs to none.
    pub file: Option<String>,
    /// The line and the column in the file. Both start at one.
    pub at: (usize, usize),
    /// The line as it is written there.
    pub line: String,
    /// What is wrong.
    pub message: String,
    /// What would correct it, if that is known.
    pub help: Option<String>,
}

impl Invalid {
    /// Everything that is wrong.
    pub fn mistakes(&self) -> impl Iterator<Item = Mistake> {
        self.errors().map(|item| {
            let found = item.file.and_then(|file| {
                let name = self.0.file_name(file)?;
                Some((name, self.0.source(file)?))
            });
            let start = item.diagnostic.span.start;
            let at = found.map_or((1, 1), |(_, text)| Marks::new(text).line_column(start));
            let line = found.and_then(|(_, text)| text.lines().nth(at.0.saturating_sub(1)));
            Mistake {
                file: found.map(|(name, _)| name.to_owned()),
                at,
                line: line.unwrap_or_default().to_owned(),
                message: item.diagnostic.message.clone(),
                help: item.diagnostic.help.clone(),
            }
        })
    }

    fn errors(&self) -> impl Iterator<Item = &FileDiagnostic> {
        let is_error = |item: &&FileDiagnostic| item.diagnostic.severity == Severity::Error;
        self.0.iter().filter(is_error)
    }
}

impl fmt::Debug for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for Invalid {}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shown = self.errors().take(MAX_SHOWN).cloned();
        write!(f, "{}", self.0.with_items(shown))?;
        let count = self.errors().count();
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
/// much. While a session runs, the compositor does it on a thread of its own.
///
/// # Errors
///
/// Fails when a file cannot be read, when the configuration has a mistake,
/// and when it needs more steps or memory than it may use.
pub fn load(path: &Path) -> Result<Config, Invalid> {
    load_with(path, |_| {})
}

/// Loads a configuration like [`load`] does. `visit` gets the path of every
/// file and directory that matters, before anything is read from it. Some of
/// them may not exist.
///
/// # Errors
///
/// Fails under the same conditions as [`load`].
pub fn load_with(path: &Path, visit: impl Fn(&Path) + 'static) -> Result<Config, Invalid> {
    let real = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let disk = DiskLoader::default();
    evaluate(Visiting { disk, visit }, &real)
}

/// Reads files, after it has said which ones.
struct Visiting<F> {
    disk: DiskLoader,
    visit: F,
}

impl<F: Fn(&Path)> Visiting<F> {
    fn visit(&self, root: &ImportRoot, file: Option<&RelPath>) {
        match file {
            Some(file) => (self.visit)(&root.path().join(file.as_str())),
            None => (self.visit)(root.path()),
        }
    }
}

impl<F: Fn(&Path)> Loader for Visiting<F> {
    fn std_module(&self, name: &str) -> Option<Cow<'static, str>> {
        self.disk.std_module(name)
    }

    fn read(&self, root: &ImportRoot, file: &RelPath) -> Result<String, LoadError> {
        self.visit(root, Some(file));
        self.disk.read(root, file)
    }

    fn read_within(
        &self,
        root: &ImportRoot,
        file: &RelPath,
        length: usize,
    ) -> Result<String, LoadError> {
        self.visit(root, Some(file));
        self.disk.read_within(root, file, length)
    }

    fn is_file(&self, root: &ImportRoot, file: &RelPath) -> bool {
        self.visit(root, Some(file));
        self.disk.is_file(root, file)
    }

    fn list(&self, root: &ImportRoot, dir: Option<&RelPath>) -> Result<Vec<String>, LoadError> {
        self.visit(root, dir);
        self.disk.list(root, dir)
    }
}

/// Reads an action as it stands in a bind, such as `focus(left)`.
///
/// # Errors
///
/// Fails when the text is no action. The places in the message count from the
/// second line on, because the text stands on a line of its own.
pub fn action(text: &str) -> Result<transom_ipc::Action, Invalid> {
    let bind = format!("binds.{ASKED} =\n{text}\n");
    let entry = Path::new("action");
    let loader = MemoryLoader::new().with_file("action", &bind);
    let evaluated = run(loader, entry)?;
    let mut source: Source = evaluated.get(&AttrPath::default()).map_err(Invalid)?;
    let action = source.binds.remove(ASKED);
    Ok(action.expect("the text gives this key an action"))
}

/// Describes the settings for tools that check Stav, such as its language
/// server.
///
/// # Panics
///
/// Panics when the settings of Transom themselves are broken.
pub fn interface() -> String {
    host(MemoryLoader::new())
        .interface(&RootSpec::new(ROOT, Vec::new(), Vec::new()))
        .unwrap_or_else(|error| panic!("the settings cannot be described: {error}"))
}

fn host(loader: impl Loader + 'static) -> Host {
    let mut host = Host::new(loader);
    host.max_source_len = MAX_FILE;
    host.prelude
        .push(stav::Source::new("transom/prelude.stav", PRELUDE));
    host
}

pub(crate) fn evaluate(loader: impl Loader + 'static, entry: &Path) -> Result<Config, Invalid> {
    let evaluated = run(loader, entry)?;
    evaluated
        .get::<Source>(&AttrPath::default())
        .and_then(|source| source.into_config(&evaluated))
        .map_err(Invalid)
}

fn run(loader: impl Loader + 'static, entry: &Path) -> Result<Evaluated, Invalid> {
    let host = host(loader);
    let directory = entry.parent().unwrap_or(Path::new(""));
    let root = RootSpec::new(
        ROOT,
        vec![entry.to_owned()],
        vec![ImportRoot::new(directory)],
    );
    stav::check(&host, &root)
        .and_then(|checked| checked.eval(&limits()))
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
