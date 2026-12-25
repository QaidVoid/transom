//! The examples in the documentation.

use std::{
    fs,
    path::{Path, PathBuf},
};

/// All pages below a directory.
fn pages(directory: &Path) -> Vec<PathBuf> {
    let entries = fs::read_dir(directory).expect("the documentation can be read");
    let paths = entries.map(|entry| entry.expect("the documentation can be read").path());
    paths
        .filter(|path| !path.ends_with("node_modules") && !path.ends_with(".vitepress"))
        .flat_map(|path| match path.is_dir() {
            true => pages(&path),
            false => vec![path],
        })
        .filter(|path| path.extension().is_some_and(|extension| extension == "md"))
        .collect()
}

/// The configurations in a page.
fn examples(page: &str) -> impl Iterator<Item = &str> {
    let starts = page.split("```stav\n").skip(1);
    starts.map(|rest| rest.split("```").next().unwrap_or(rest))
}

#[test]
fn every_example_is_a_configuration_without_mistakes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("documentation");
    fs::create_dir_all(&directory).expect("the directory for tests can be written");
    for name in ["binds.stav", "rules.stav"] {
        fs::write(directory.join(name), "").expect("the directory for tests can be written");
    }
    let mut mistakes = String::new();
    let mut count = 0;
    let mut all = pages(&root.join("docs"));
    all.push(root.join("README.md"));
    for page in all {
        let text = fs::read_to_string(&page).expect("the documentation can be read");
        for example in examples(&text) {
            let file = directory.join("example.stav");
            fs::write(&file, example).expect("the directory for tests can be written");
            count += 1;
            if let Err(error) = transom_config::load(&file) {
                mistakes += &format!("{}:\n{example}\n{error}\n\n", page.display());
            }
        }
    }
    assert!(count > 0, "there are no examples");
    assert!(mistakes.is_empty(), "{mistakes}");
}
