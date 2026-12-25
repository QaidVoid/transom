use std::{
    fs::{self, File},
    io::Write as _,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process,
    sync::mpsc::{Receiver, RecvTimeoutError, channel},
    thread,
    time::Duration,
};

use super::{QUIET, Reading, follow};
use crate::bell::Bell;

/// How long a reading may take before a test gives up.
const PATIENCE: Duration = Duration::from_secs(20);

/// A configuration that is followed.
struct Followed {
    directory: PathBuf,
    readings: Receiver<Reading>,
}

impl Followed {
    /// Follows `main` in a new directory, once `prepare` has filled it.
    fn new(name: &str, main: &str, prepare: impl FnOnce(&Path)) -> Self {
        let name = format!("transom-{}-watch-{name}", process::id());
        let directory = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).expect("the directory can be created");
        prepare(&directory);
        let (sender, readings) = channel();
        let path = directory.join(main);
        let bell = Bell::new().expect("there can be a bell");
        thread::spawn(move || follow(&path, bell, |reading| sender.send(reading).is_ok()));
        Self {
            directory,
            readings,
        }
    }

    fn next(&self) -> Reading {
        let reading = self.readings.recv_timeout(PATIENCE);
        reading.expect("the change is noticed")
    }

    /// The next reading, which has this inner gap.
    fn expect(&self, gap: i32, what: &str) {
        match self.next() {
            Reading::Good(config) => assert_eq!(config.settings.gaps.inner, gap, "{what}"),
            other => panic!("{what}: {other:?}"),
        }
    }

    /// Checks that nothing else is read.
    fn rest(&self, what: &str) {
        let reading = self.readings.recv_timeout(QUIET * 6);
        assert!(
            matches!(reading, Err(RecvTimeoutError::Timeout)),
            "{what}: {reading:?}"
        );
    }
}

impl Drop for Followed {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}

fn gap(gap: i32) -> String {
    format!("layout.gaps.inner = {gap}\n")
}

fn write(path: impl AsRef<Path>, text: &str) {
    fs::write(path, text).expect("the file can be written");
}

fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) {
    fs::rename(from, to).expect("the file can be renamed");
}

/// Changes a file in every way in which editors do that.
fn check_editors(followed: &Followed, file: &Path) {
    followed.expect(1, "at first");
    let (new, old) = (file.with_extension("new"), file.with_extension("old"));
    write(file, &gap(2));
    followed.expect(2, "written in place");
    followed.rest("written in place");

    write(&new, &gap(3));
    rename(&new, file);
    followed.expect(3, "replaced");
    followed.rest("replaced");

    rename(file, &old);
    write(file, &gap(4));
    fs::remove_file(&old).expect("the backup can be removed");
    followed.expect(4, "renamed and written again");
    followed.rest("renamed and written again");

    fs::remove_file(file).expect("the file can be removed");
    write(file, &gap(5));
    followed.expect(5, "removed and written again");
    followed.rest("removed and written again");
}

#[test]
fn every_way_to_save_the_main_file_is_noticed_once() {
    let followed = Followed::new("main", "a.stav", |path| write(path.join("a.stav"), &gap(1)));
    check_editors(&followed, &followed.directory.join("a.stav"));
}

#[test]
fn every_way_to_save_an_included_file_is_noticed_once() {
    let followed = Followed::new("included", "a.stav", |path| {
        write(path.join("a.stav"), "include \"./parts/b.stav\"\n");
        fs::create_dir(path.join("parts")).expect("the directory can be created");
        write(path.join("parts/b.stav"), &gap(1));
    });
    check_editors(&followed, &followed.directory.join("parts/b.stav"));
}

#[test]
fn a_file_is_read_only_when_nobody_writes_into_it() {
    let followed = Followed::new("slow", "a.stav", |path| write(path.join("a.stav"), &gap(1)));
    followed.expect(1, "at first");
    let mut file = File::create(followed.directory.join("a.stav")).expect("it can be opened");
    write!(file, "layout.gaps.inner = 2").expect("the first half can be written");
    followed.rest("half written");
    writeln!(file, "3").expect("the second half can be written");
    drop(file);
    followed.expect(23, "finished");
    followed.rest("finished");
}

#[test]
fn links_are_followed_to_other_files() {
    let followed = Followed::new("links", "config/a.stav", |path| {
        for (directory, number) in [("one", 1), ("two", 2)] {
            fs::create_dir(path.join(directory)).expect("the directory can be created");
            write(path.join(directory).join("a.stav"), &gap(number));
        }
        symlink("one", path.join("config")).expect("the link can be created");
    });
    let path = &followed.directory;
    followed.expect(1, "at first");
    symlink("two", path.join("new")).expect("the link can be created");
    rename(path.join("new"), path.join("config"));
    followed.expect(2, "another directory");
    write(path.join("two/a.stav"), &gap(3));
    followed.expect(3, "a change in it");
    write(path.join("one/a.stav"), &gap(4));
    followed.rest("a change in the old one");
}

#[test]
fn a_configuration_that_appears_later_is_found() {
    let followed = Followed::new("later", "new/a.stav", |_| {});
    assert!(matches!(followed.next(), Reading::Missing));
    let path = followed.directory.join("new");
    fs::create_dir(&path).expect("the directory can be created");
    assert!(matches!(followed.next(), Reading::Missing));
    write(path.join("a.stav"), &gap(1));
    followed.expect(1, "after it was written");
}

#[test]
fn a_mistake_is_told_and_its_repair_noticed() {
    let followed = Followed::new("mistake", "a.stav", |path| {
        write(path.join("a.stav"), "include \"./b.stav\"\n");
    });
    let Reading::Bad(error) = followed.next() else {
        panic!("the included file is missing");
    };
    assert!(error.to_string().contains("a.stav:1:"), "{error}");
    write(followed.directory.join("b.stav"), &gap(1));
    followed.expect(1, "after the repair");
    write(followed.directory.join("c.stav"), &gap(2));
    followed.rest("a file that does not belong to it");
}
