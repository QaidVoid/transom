//! Monitors that come and go very often.

use std::{
    env, fs,
    process::Command,
    thread,
    time::{Duration, Instant},
};

use arbtest::arbitrary::{Result, Unstructured};
use transom_config::Config;
use transom_test::{ClientId, Fate, Harness, VirtualMonitor, Window};

const CONNECTORS: [&str; 3] = ["DP-1", "DP-2", "HDMI-A-1"];
/// Tells software GL how many threads draw. The memory of those threads depends
/// on how the system schedules them.
const DRAWING_THREADS: &str = "LP_NUM_THREADS";
const WINDOWS: usize = 6;
/// How much more memory may be in use later. The renderer and the records of the
/// test need some. Losing one picture with every change would take far more.
const MORE_MEMORY: usize = 4 << 20;

fn monitor(connector: &str, serial: &str) -> VirtualMonitor {
    VirtualMonitor {
        connector: connector.into(),
        serial: Some(serial.into()),
        modes: vec![(200, 120, 60_000), (100, 80, 60_000)],
    }
}

/// The memory of this process that is in use, in bytes, without that of files.
fn memory() -> usize {
    let text = fs::read_to_string("/proc/self/smaps_rollup").expect("the system tells it");
    let line = text.lines().find(|line| line.starts_with("Anonymous:"));
    let words = line.and_then(|line| line.split_whitespace().nth(1));
    let kibibytes: usize = words
        .and_then(|it| it.parse().ok())
        .expect("it is a number");
    kibibytes * 1024
}

fn files() -> usize {
    let files = fs::read_dir("/proc/self/fd").expect("the system tells it");
    files.count()
}

/// The number of open files after at most this time, or as soon as there are no
/// more than `few`. The memory that clients share is closed by a thread of its
/// own, a bit later.
fn files_after(patience: Duration, few: usize) -> usize {
    let end = Instant::now() + patience;
    let mut least = files();
    while least > few && Instant::now() < end {
        thread::sleep(Duration::from_millis(1));
        least = least.min(files());
    }
    least
}

/// Plugs in, unplugs or changes something, and lets some of that fail.
fn disturb(harness: &mut Harness, bytes: &mut Unstructured) -> Result<()> {
    let connector = *bytes.choose(&CONNECTORS)?;
    if bytes.ratio(1, 4)? {
        let fate = match bytes.arbitrary()? {
            true => Fate::Fails,
            false => Fate::Unplugs(connector.into()),
        };
        harness.decide([Fate::Works, fate]);
    }
    match bytes.ratio(1, 2)? {
        true => harness.unplug(connector),
        false => {
            let serial = *bytes.choose(&["1", "2", "3"])?;
            harness.plug(&monitor(connector, serial));
        }
    }
    if bytes.ratio(1, 2)? {
        harness.show();
    }
    Ok(())
}

/// Brings everything back to one monitor and checks that nothing is lost.
fn rest(harness: &mut Harness, client: ClientId, windows: &[Window]) {
    harness.decide([]);
    for connector in CONNECTORS {
        harness.unplug(connector);
    }
    harness.plug(&monitor("DP-1", "1"));
    harness.advance(Duration::from_secs(10));
    for window in windows {
        let size = harness[client].configure(*window);
        let size = size.expect("the window has a size");
        harness[client].acknowledge(*window);
        harness[client].draw(*window, size.width, size.height, [255, 0, 0]);
        assert!(!harness[client].is_asked_to_close(*window));
    }
    harness.show();
    let output = harness.output_at("DP-1").expect("the monitor is on");
    let seen = harness.visible(output);
    assert_eq!(seen, harness.full_redraw(output));
    let red = (0..200).any(|x| seen.pixel(x, 60)[..3] == [255, 0, 0]);
    assert!(red, "no window can be seen");
}

/// This looks at the memory and the open files of the whole process, so it has
/// one of its own.
#[test]
fn a_thousand_changes_of_the_monitors_lose_nothing() {
    if env::var_os(DRAWING_THREADS).is_none_or(|threads| threads != "0") {
        let program = env::current_exe().expect("the test is a program");
        let result = Command::new(program).env(DRAWING_THREADS, "0").output();
        let result = result.expect("the test can be started again");
        let text = String::from_utf8_lossy(&result.stdout);
        assert!(result.status.success(), "{text}");
        return;
    }
    let mut harness = Harness::on_monitors(&[monitor("DP-1", "1")], &Config::default());
    let client = harness.connect();
    let windows: Vec<_> = (0..WINDOWS)
        .map(|_| {
            let window = harness[client].open_window();
            harness.settle();
            harness[client].acknowledge(window);
            harness[client].draw(window, 50, 50, [255, 0, 0]);
            harness.settle();
            window
        })
        .collect();
    let data: Vec<u8> = (0..1u64 << 18)
        .map(|index| index.wrapping_mul(0x9e37_79b9_7f4a_7c15).to_be_bytes()[1])
        .collect();
    let mut bytes = Unstructured::new(&data);
    let mut round = |harness: &mut Harness, count: usize| {
        for _ in 0..count {
            disturb(harness, &mut bytes).expect("there are enough bytes");
        }
        rest(harness, client, &windows);
    };
    round(&mut harness, 100);
    let early = (files_after(Duration::from_millis(100), 0), memory());
    round(&mut harness, 900);
    let late = (files_after(Duration::from_secs(5), early.0), memory());
    let newcomer = harness.connect();
    assert_eq!(harness[newcomer].known_outputs(), 1);
    assert!(late.0 <= early.0, "{early:?} became {late:?}");
    assert!(late.1 < early.1 + MORE_MEMORY, "{early:?} became {late:?}");
}
