use std::io::Write;

use arbtest::arbitrary::{Result, Unstructured};
use rustix::fs::{MemfdFlags, memfd_create};

use super::*;

/// A file with one picture of a single pixel for each size.
fn file(sizes: &[u32]) -> Vec<u8> {
    let count = u32::try_from(sizes.len()).expect("there are few sizes");
    let mut table = vec![MAGIC, 16, 0x1_0000, count];
    let mut content = Vec::new();
    for (index, size) in (0..).zip(sizes) {
        table.extend([PICTURE, *size, 16 + count * 12 + index * 40]);
        content.extend([36, PICTURE, *size, 1, 1, 1, 0, 0, 0, *size]);
    }
    let numbers = table.into_iter().chain(content);
    numbers.flat_map(u32::to_le_bytes).collect()
}

/// A file in memory.
fn opened(bytes: &[u8]) -> File {
    let file = memfd_create("cursor", MemfdFlags::CLOEXEC).expect("memory can be allocated");
    let mut file = File::from(file);
    file.write_all(bytes).expect("memory can be written");
    file
}

/// The size of the pictures that are used, and how much they are stretched.
fn chosen(file: &File, size: u16, scale: f64) -> (u8, f64) {
    let design = read(file, size, scale).expect("the file is valid");
    let design = design.expect("the file has pictures");
    (design.pictures[0].pixels[0], design.stretch)
}

#[test]
fn a_cursor_grows_with_the_scale_from_the_size_that_the_theme_has() {
    let file = opened(&file(&[32, 48]));
    for (scale, expected) in [
        (1.0, (32, 1.0)),
        (1.25, (48, 40.0 / 48.0)),
        (1.5, (48, 1.0)),
        (2.0, (48, 64.0 / 48.0)),
    ] {
        assert_eq!(chosen(&file, 24, scale), expected, "at a scale of {scale}");
    }
    assert_eq!(chosen(&file, 40, 1.0), (48, 1.0));
}

#[test]
fn themes_that_are_based_on_each_other_are_searched_once() {
    let themes = tempdir("circle");
    for (theme, parents) in [("One", "Two, One"), ("Two", "One;Three")] {
        let directory = themes.join(theme);
        fs::create_dir_all(&directory).expect("the directory can be created");
        let text = format!("[Icon Theme]\nInherits={parents}\n");
        fs::write(directory.join("index.theme"), text).expect("the file can be written");
    }
    let theme = Theme::new("One".to_owned(), vec![themes.clone()]);
    assert_eq!(theme.load(CursorIcon::Default, 24, 1.0), None);
    let cursors = themes.join("Three/cursors");
    fs::create_dir_all(&cursors).expect("the directory can be created");
    fs::write(cursors.join("left_ptr"), file(&[24])).expect("the file can be written");
    assert!(theme.load(CursorIcon::Default, 24, 1.0).is_some());
    fs::remove_dir_all(themes).expect("the directory can be removed");
}

/// Damages a valid file in a few places.
fn damage(input: &mut Unstructured<'_>) -> Result<()> {
    let mut bytes = file(&[24, 32, 48]);
    for _ in 0..input.int_in_range(1..=4)? {
        let word = input.choose_index(bytes.len() / 4)?;
        let number = match input.arbitrary::<bool>()? {
            true => *input.choose(&[0, 1, 1024, 1025, u32::MAX])?,
            false => input.arbitrary::<u32>()?,
        };
        bytes[word * 4..][..4].copy_from_slice(&number.to_le_bytes());
    }
    bytes.truncate(input.int_in_range(0..=bytes.len())?);
    let file = opened(&bytes);
    if let Ok(Some(design)) = read(&file, 24, 1.5) {
        for picture in design.pictures {
            let pixels = u64::from(picture.width) * u64::from(picture.height);
            assert_eq!(picture.pixels.len() as u64, pixels * 4);
        }
    }
    Ok(())
}

#[test]
fn a_damaged_file_is_no_problem() {
    arbtest::arbtest(damage).budget_ms(500);
}

fn tempdir(name: &str) -> PathBuf {
    let directory = env::temp_dir().join(format!("transom-cursor-{name}-{}", std::process::id()));
    fs::create_dir_all(&directory).expect("the directory can be created");
    directory
}
