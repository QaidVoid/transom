//! Reads configurations from disk.

use std::{fs, os::unix::fs::symlink, path::PathBuf, sync::mpsc};

use transom_config::{load, load_in_background};

/// A new directory for one test.
fn directory(name: &str) -> PathBuf {
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(path.join("config")).expect("the directory can be created");
    path
}

fn write(path: PathBuf, text: &str) {
    fs::write(path, text).expect("the file can be written");
}

#[test]
fn a_linked_main_file_finds_the_files_beside_the_real_one() {
    let path = directory("linked");
    fs::create_dir(path.join("real")).expect("the directory can be created");
    write(
        path.join("real/transom.stav"),
        "include \"./gaps.stav\"\nfocus_follows_pointer = true\n",
    );
    write(path.join("real/gaps.stav"), "layout.gaps.inner = 3\n");
    symlink("../real/transom.stav", path.join("config/transom.stav"))
        .expect("the link can be created");

    let config = load(&path.join("config/transom.stav")).expect("the files are valid");
    assert!(config.settings.focus_follows_pointer);
    assert_eq!(config.settings.gaps.inner, 3);
}

#[test]
fn a_file_outside_the_directory_is_refused() {
    let path = directory("outside");
    write(path.join("other.stav"), "layout.gaps.inner = 3\n");
    write(
        path.join("config/transom.stav"),
        "include \"../other.stav\"\n",
    );
    let error = load(&path.join("config/transom.stav")).expect_err("the file is outside");
    assert!(error.to_string().contains("transom.stav:1:"), "{error}");
}

#[test]
fn a_missing_file_is_named_in_the_error() {
    let path = directory("missing").join("config/transom.stav");
    let error = load(&path).expect_err("there is no file");
    assert!(error.to_string().contains("transom.stav"), "{error}");
}

#[test]
fn loading_in_the_background_hands_over_the_result() {
    let path = directory("background").join("config/transom.stav");
    write(path.clone(), "dynamic_workspaces = false\n");
    let (sender, receiver) = mpsc::channel();
    let thread = load_in_background(path, move |result| {
        sender.send(result).expect("the test waits");
    })
    .expect("a thread can be created");
    let config = receiver.recv().expect("the thread sends something");
    assert!(!config.expect("the file is valid").settings.dynamic);
    thread.join().expect("the thread ends by itself");
}
