//! Reads the configuration again when one of its files changes.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    ffi::{OsStr, OsString},
    fs, io,
    mem::MaybeUninit,
    os::{fd::OwnedFd, unix::ffi::OsStrExt},
    path::{Component, Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fs::inotify::{self, CreateFlags, ReadFlags, Reader, WatchFlags},
    io::Errno,
};
use tracing::{debug, warn};
use transom_config::{Config, Invalid};

use crate::bell::Bell;

/// How long the files have to stay as they are. An editor makes several changes
/// for one that the user sees.
const QUIET: Duration = Duration::from_millis(50);

/// How many links are followed to one file, like the kernel does it.
const MAX_LINKS: usize = 40;

/// Room for many changes at once.
const BUFFER: usize = 16 * 1024;

/// What a look at the configuration found.
#[derive(Debug)]
pub(crate) enum Reading {
    /// It can be used.
    Good(Box<Config>),
    /// It has mistakes.
    Bad(Invalid),
    /// There is no main file.
    Missing,
}

/// Reads the configuration at `path`, and again after every change of a file
/// that it consists of. Each result goes to `tell`, until that returns `false`.
/// A result that is out of date already is left out, except for the first one.
/// When `bell` rings, the configuration is read again without a change.
///
/// This blocks the thread that calls it.
pub(crate) fn follow(path: &Path, bell: Bell, mut tell: impl FnMut(Reading) -> bool) {
    let watcher = Watcher::new(bell)
        .inspect_err(|error| warn!(%error, "changes of the configuration will not be noticed"));
    let Ok(watcher) = watcher else {
        tell(read(path, |_| {}));
        return;
    };
    let watcher = Rc::new(RefCell::new(watcher));
    let mut is_first = true;
    loop {
        watcher.borrow_mut().begin();
        watcher.borrow_mut().add(path);
        let reading = read(path, {
            let watcher = watcher.clone();
            move |path| watcher.borrow_mut().add(path)
        });
        let mut watcher = watcher.borrow_mut();
        watcher.end();
        let is_current = !watcher.has_news();
        if (is_first || is_current) && !tell(reading) {
            return;
        }
        is_first = false;
        if let Err(error) = watcher.wait() {
            warn!(%error, "changes of the configuration are not noticed any more");
            return;
        }
    }
}

/// Reads the configuration once. `visit` gets every file before it is read.
fn read(path: &Path, visit: impl Fn(&Path) + 'static) -> Reading {
    if !path.try_exists().unwrap_or(true) {
        return Reading::Missing;
    }
    match transom_config::load_with(path, visit) {
        Ok(config) => Reading::Good(Box::new(config)),
        Err(error) => Reading::Bad(error),
    }
}

/// Knows which files matter, and waits until one of them changes.
///
/// The directories are watched instead of the files, because many programs
/// replace a file instead of writing into it.
#[derive(Debug)]
struct Watcher {
    inotify: OwnedFd,
    bell: Bell,
    directories: HashMap<i32, Directory>,
    /// The directories, for as long as the files are collected.
    before: HashSet<i32>,
    /// The files that somebody writes into right now.
    open: HashSet<(i32, OsString)>,
    /// When something changed last, since the files were collected.
    changed: Option<Instant>,
}

/// A directory in which something matters.
#[derive(Debug)]
struct Directory {
    path: PathBuf,
    names: HashSet<OsString>,
}

impl Watcher {
    fn new(bell: Bell) -> io::Result<Self> {
        Ok(Self {
            bell,
            inotify: inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?,
            directories: HashMap::new(),
            before: HashSet::new(),
            open: HashSet::new(),
            changed: None,
        })
    }

    /// Starts to collect the files that matter from now on. Those from before
    /// matter until [`end`](Self::end), so that no change is missed.
    fn begin(&mut self) {
        self.changed = None;
        self.before = self.directories.drain().map(|(watch, _)| watch).collect();
    }

    fn end(&mut self) {
        for watch in self.before.drain() {
            if !self.directories.contains_key(&watch) {
                let _ = inotify::remove_watch(&self.inotify, watch);
            }
        }
        let directories = &self.directories;
        self.open.retain(|(watch, name)| {
            let directory = directories.get(watch);
            directory.is_some_and(|directory| directory.names.contains(name))
        });
    }

    /// Watches a file, and every link on the way to it.
    fn add(&mut self, path: &Path) {
        let flags = WatchFlags::ATTRIB
            | WatchFlags::CLOSE_WRITE
            | WatchFlags::CREATE
            | WatchFlags::DELETE
            | WatchFlags::DELETE_SELF
            | WatchFlags::MODIFY
            | WatchFlags::MOVE
            | WatchFlags::MOVE_SELF
            | WatchFlags::ONLYDIR;
        for (path, name) in steps(path) {
            match inotify::add_watch(&self.inotify, &path, flags) {
                Ok(watch) => {
                    let directory = self.directories.entry(watch).or_insert(Directory {
                        path,
                        names: HashSet::new(),
                    });
                    directory.names.insert(name);
                }
                Err(error) => {
                    debug!(%error, directory = %path.display(), "a directory is not watched");
                }
            }
        }
    }

    /// Whether something changed since the last call of [`begin`](Self::begin).
    fn has_news(&mut self) -> bool {
        if let Err(error) = self.look() {
            debug!(%error, "the changes could not be read");
        }
        self.changed.is_some()
    }

    /// Waits until something has changed and everything is quiet again, or until
    /// the bell rings. A file that is open for writing is not quiet, because it
    /// may be half finished.
    fn wait(&mut self) -> io::Result<()> {
        loop {
            if self.bell.has_rung() {
                return Ok(());
            }
            self.look()?;
            let changed = self.changed.filter(|_| self.open.is_empty());
            let patience = changed.map(|changed| QUIET.saturating_sub(changed.elapsed()));
            if patience.is_some_and(|patience| patience.is_zero()) {
                return Ok(());
            }
            let patience = patience.map(|time| Timespec {
                tv_sec: 0,
                tv_nsec: time.as_nanos() as i64,
            });
            let mut events = [
                PollFd::new(&self.inotify, PollFlags::IN),
                PollFd::new(&self.bell, PollFlags::IN),
            ];
            match poll(&mut events, patience.as_ref()) {
                Ok(_) | Err(Errno::INTR) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }

    /// Takes in every change that has happened until now.
    fn look(&mut self) -> io::Result<()> {
        let mut buffer = [MaybeUninit::uninit(); BUFFER];
        let mut changes = Reader::new(&self.inotify, &mut buffer);
        loop {
            let change = match changes.next() {
                Ok(change) => change,
                Err(Errno::AGAIN) => return Ok(()),
                Err(Errno::INTR) => continue,
                Err(error) => return Err(error.into()),
            };
            let (watch, events) = (change.wd(), change.events());
            if events.contains(ReadFlags::QUEUE_OVERFLOW) {
                self.open.clear();
                self.changed = Some(Instant::now());
                continue;
            }
            let Some(directory) = self.directories.get(&watch) else {
                continue;
            };
            let Some(name) = change.file_name() else {
                self.changed = Some(Instant::now());
                continue;
            };
            let name = OsStr::from_bytes(name.to_bytes());
            if !directory.names.contains(name) {
                continue;
            }
            self.changed = Some(Instant::now());
            let file = (watch, name.to_owned());
            let is_begun = events.contains(ReadFlags::CREATE)
                && fs::symlink_metadata(directory.path.join(name))
                    .is_ok_and(|file| file.is_file() && file.len() == 0);
            if events.contains(ReadFlags::MODIFY) || is_begun {
                self.open.insert(file);
            } else if !events.contains(ReadFlags::ATTRIB) {
                self.open.remove(&file);
            }
        }
    }
}

/// The directories and the names in them that decide which file a path leads
/// to. That is the file itself and every link on the way. When something is
/// missing, it is the last one.
fn steps(path: &Path) -> Vec<(PathBuf, OsString)> {
    let mut steps = Vec::new();
    let mut at = PathBuf::from("/");
    let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let mut rest: Vec<OsString> = parts(&path);
    while let Some(part) = rest.pop() {
        if part == ".." {
            at.pop();
            continue;
        }
        let next = at.join(&part);
        let target = fs::read_link(&next).ok();
        let is_missing = fs::symlink_metadata(&next).is_err();
        if target.is_some() || is_missing || rest.is_empty() {
            steps.push((at.clone(), part));
        }
        if is_missing || steps.len() > MAX_LINKS {
            break;
        }
        match target {
            Some(target) => {
                if target.is_absolute() {
                    at = PathBuf::from("/");
                }
                rest.extend(parts(&target));
            }
            None => at = next,
        }
    }
    steps
}

/// The parts of a path, the last one first.
fn parts(path: &Path) -> Vec<OsString> {
    let parts = path.components().rev().filter_map(|part| match part {
        Component::Normal(name) => Some(name.to_owned()),
        Component::ParentDir => Some("..".into()),
        _ => None,
    });
    parts.collect()
}

#[cfg(test)]
#[path = "watch_tests.rs"]
mod tests;
