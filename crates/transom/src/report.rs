//! Writes down what happened when the compositor breaks.

use std::{
    backtrace::Backtrace,
    fs::File,
    io::{self, Write},
    panic,
    path::{Path, PathBuf},
    thread,
};

use tracing::error;

/// Writes a report to `path` when a thread panics, from now on. A report that
/// is there already is replaced.
///
/// What the process did before in such a case happens after that.
pub(crate) fn on_panic(path: PathBuf) {
    let usual = panic::take_hook();
    panic::set_hook(Box::new(move |details| {
        error!("{details}");
        let result = write(&path, &details.to_string(), &Backtrace::force_capture());
        usual(details);
        match result {
            Ok(()) => eprintln!("transom: a report is in {}", path.display()),
            Err(error) => error!(%error, "no report could be written"),
        }
    }));
}

/// Writes the message before the backtrace, because finding the names of the
/// functions can fail.
fn write(path: &Path, details: &str, backtrace: &Backtrace) -> io::Result<()> {
    let mut file = File::create(path)?;
    let thread = thread::current();
    writeln!(file, "Transom {}", env!("CARGO_PKG_VERSION"))?;
    writeln!(file, "Thread {}", thread.name().unwrap_or("without a name"))?;
    writeln!(file, "{details}\n")?;
    writeln!(file, "{backtrace}")
}
