//! What it costs that Transom can show something itself. This is alone in its
//! file, because it measures the whole process.

use std::fs;

use transom_config::load;
use transom_test::{Harness, VirtualOutput};

const ESCAPE: u32 = 1;
const L: u32 = 38;
const SUPER: u32 = 125;

/// What the first view takes at least, in KiB. It is about 10 MiB with
/// everything, and less than 7 when the fonts are loaded already.
const FONTS: u64 = 8192;

/// The memory of this process in KiB.
fn memory() -> u64 {
    let text = fs::read_to_string("/proc/self/status").expect("the system tells it");
    let line = text.lines().find(|line| line.starts_with("VmRSS:"));
    let number = line.and_then(|line| line.split_whitespace().nth(1));
    number
        .and_then(|it| it.parse().ok())
        .expect("there is a number")
}

#[test]
fn a_view_takes_memory_only_from_the_first_time_that_it_is_shown() {
    let mut harness = Harness::new(VirtualOutput {
        position: (0, 0),
        width: 320,
        height: 200,
        scale: 1.0,
        refresh: 60_000,
    });
    let path = concat!(env!("CARGO_TARGET_TMPDIR"), "/ui-memory.stav");
    fs::write(path, "binds.\"Mod+L\" = show_binds()").expect("the directory can be written");
    harness.configure(&load(path.as_ref()).expect("this has no mistake"));
    harness.show();
    let mut show = || {
        harness.tap(&[SUPER, L]);
        harness.show();
        harness.tap(&[ESCAPE]);
        harness.show();
        memory()
    };
    let before = memory();
    let first = show();
    let cost = first.saturating_sub(before);
    assert!(cost > FONTS, "{cost} KiB, so fonts were there before");
    let last = (0..20).map(|_| show()).last().unwrap_or(first);
    let more = last.saturating_sub(first);
    assert!(more < 2048, "{more} KiB more after some times");
}
