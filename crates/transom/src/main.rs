//! The Transom compositor.

use std::{
    env, error::Error, ffi::OsString, io, io::Write, path::PathBuf, process::ExitCode,
    time::Duration,
};

mod msg;

use transom::session::{self, Options, Show};

const HELP: &str = "\
Usage: transom [OPTIONS] [-- PROGRAM [ARGUMENTS]]
       transom msg [--json] QUESTION
       transom check [FILE]
       transom interface

Runs a Wayland session, and PROGRAM in it. From a terminal it uses the monitors
of this machine, and otherwise a window of the present session.

Commands:
  msg                Asks a running session for something, see `transom msg --help`
  check              Looks for mistakes in the configuration, or in FILE
  interface          Prints what an editor needs to know about the settings

Options:
  -c, --config FILE      Reads the configuration from FILE
      --headless         Shows nothing, for tests and remote machines
      --timeout SECONDS  Ends the session after this time
      --panic SECONDS    Crashes after this time, to see what that leaves behind
  -h, --help             Prints this text
  -V, --version          Prints the version
";

fn main() -> ExitCode {
    match start(env::args_os().skip(1)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("transom: {error}");
            let mut source = error.source();
            while let Some(error) = source {
                eprintln!("  {error}");
                source = error.source();
            }
            ExitCode::FAILURE
        }
    }
}

fn start(mut arguments: impl Iterator<Item = OsString>) -> Result<(), Box<dyn Error>> {
    let mut show = match has_display() {
        true => Show::InWindow,
        false => Show::OnMonitors,
    };
    let (mut config, mut limit, mut panic) = (None, None, None);
    let mut is_first = true;
    while let Some(argument) = arguments.next() {
        let is_command = std::mem::replace(&mut is_first, false);
        match argument.to_str() {
            Some("msg") if is_command => return msg::run(arguments),
            Some("check") if is_command => return check(arguments),
            Some("interface") if is_command => {
                no_more(arguments)?;
                return Ok(io::stdout().write_all(transom_config::interface().as_bytes())?);
            }
            Some("-c" | "--config") => {
                let path = arguments.next().ok_or("`--config` needs a file")?;
                config = Some(PathBuf::from(path));
            }
            Some("--headless") => show = Show::Nowhere,
            Some("--timeout") => limit = Some(seconds(arguments.next())?),
            Some("--panic") => panic = Some(seconds(arguments.next())?),
            Some("-h" | "--help") => {
                return Ok(io::stdout().write_all(HELP.as_bytes())?);
            }
            Some("-V" | "--version") => {
                let version = env!("CARGO_PKG_VERSION");
                return Ok(writeln!(io::stdout(), "transom {version}")?);
            }
            Some("--") => break,
            _ => return Err(format!("unknown argument {argument:?}, see `transom --help`").into()),
        }
    }
    let command = arguments
        .map(|argument| argument.into_string())
        .collect::<Result<_, _>>()
        .map_err(|argument| format!("{argument:?} is not valid text"))?;
    if let Some(path) = config.as_ref().filter(|path| !path.exists()) {
        return Err(format!("there is no file {}", path.display()).into());
    }
    let is_usual = config.is_none();
    session::run(Options {
        show,
        limit,
        panic,
        runtime: directory("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR is not set")?,
        state: user_directory("XDG_STATE_HOME", ".local/state")?.join("transom"),
        config: match config {
            Some(path) => path,
            None => usual_config()?,
        },
        create_config: is_usual,
        command,
    })?;
    Ok(())
}

/// Looks for mistakes in the configuration.
fn check(mut arguments: impl Iterator<Item = OsString>) -> Result<(), Box<dyn Error>> {
    let path = match arguments.next() {
        Some(path) => PathBuf::from(path),
        None => usual_config()?,
    };
    no_more(arguments)?;
    if !path.exists() {
        return Err(format!("there is no file {}", path.display()).into());
    }
    transom_config::load(&path).map_err(|error| format!("there are mistakes\n{error}"))?;
    writeln!(io::stdout(), "{} has no mistakes", path.display())?;
    Ok(())
}

fn no_more(mut arguments: impl Iterator<Item = OsString>) -> Result<(), String> {
    match arguments.next() {
        Some(argument) => Err(format!("{argument:?} is too much, see `transom --help`")),
        None => Ok(()),
    }
}

/// Where the configuration is when nobody says something else.
fn usual_config() -> Result<PathBuf, String> {
    Ok(user_directory("XDG_CONFIG_HOME", ".config")?.join("transom/transom.stav"))
}

fn seconds(argument: Option<OsString>) -> Result<Duration, &'static str> {
    let number = argument.and_then(|argument| argument.to_str()?.parse().ok());
    number
        .map(Duration::from_secs)
        .ok_or("a number of seconds is missing")
}

fn has_display() -> bool {
    ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "DISPLAY"]
        .iter()
        .any(|name| env::var_os(name).is_some_and(|value| !value.is_empty()))
}

/// The absolute path in a variable of the environment. A relative one does not
/// count.
fn directory(variable: &str) -> Option<PathBuf> {
    env::var_os(variable)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
}

fn user_directory(variable: &str, usual: &str) -> Result<PathBuf, String> {
    directory(variable)
        .or_else(|| Some(directory("HOME")?.join(usual)))
        .ok_or_else(|| format!("neither {variable} nor HOME is set"))
}
