use super::*;

#[test]
fn a_log_never_takes_more_than_two_files_of_the_largest_size() {
    let directory = tempdir("capped");
    let path = directory.join("a.log");
    let mut log = CappedFile::create(path.clone(), 100).expect("the file can be created");
    for number in 0..50 {
        writeln!(log, "line number {number:03}").expect("the file can be written");
    }
    let read = |path| fs::read_to_string(path).expect("the file can be read");
    let (new, old) = (read(path), read(directory.join("a.log.old")));
    assert!(new.len() <= 100 && old.len() <= 100, "{new}{old}");
    assert!(new.ends_with("line number 049\n"), "{new}");
    let lines = format!("{old}{new}").lines().count();
    assert!(lines > 6, "only {lines} lines are left");
    fs::remove_dir_all(directory).expect("the directory can be removed");
}

#[test]
fn the_log_of_the_session_before_is_kept() {
    let directory = tempdir("before");
    let path = directory.join("a.log");
    for text in ["first", "second", "third"] {
        let mut log = CappedFile::create(path.clone(), 100).expect("the file can be created");
        log.write_all(text.as_bytes())
            .expect("the file can be written");
    }
    let old = fs::read_to_string(path.with_extension("log.old"));
    assert_eq!(old.expect("the old file is there"), "second");
    fs::remove_dir_all(directory).expect("the directory can be removed");
}

fn tempdir(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("transom-log-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    path
}
