//! What a compositor that runs for long keeps of clients that are gone: nothing.

use std::{
    env, fs,
    hash::{BuildHasher, RandomState},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use arbtest::arbitrary::Unstructured;
use transom_config::Config;
use transom_ipc::Action;
use transom_test::{Argument, Harness, VirtualOutput};

/// How many seconds the test lasts, when it should not end soon.
const SECONDS: &str = "TRANSOM_ENDURANCE_SECONDS";

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 300,
    height: 200,
    scale: 1.0,
    refresh: 60_000,
};

/// Held by the test that runs, because all tests share the memory they measure.
static TURN: Mutex<()> = Mutex::new(());

fn wait_for_turn() -> MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The memory that this process has for itself, in KiB. What the system moved
/// to the swap counts too.
fn memory() -> u64 {
    let text = fs::read_to_string("/proc/self/status").expect("the kernel tells");
    let size = |name: &str| {
        let line = text.lines().find_map(|line| line.strip_prefix(name));
        let number = line.and_then(|line| line.split_whitespace().next());
        let number = number.expect("the kernel tells every size");
        number.parse::<u64>().expect("it is a number")
    };
    size("RssAnon:") + size("VmSwap:")
}

/// The next of many numbers that look random.
fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

#[test]
fn clients_that_are_gone_leave_no_memory_behind() {
    let _turn = wait_for_turn();
    let seconds = env::var(SECONDS).ok().and_then(|text| text.parse().ok());
    let seconds = seconds.unwrap_or(6);
    let mut state = RandomState::new().hash_one(0) | 1;
    println!("the seed is {state:#x}");
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&Config::default());
    let unseen = Action::CreateVirtualOutput {
        name: "unseen".into(),
        width: 300,
        height: 200,
        refresh: 60.0,
        scale: 1.5,
    };
    harness.ask(unseen, None).expect("it is created");
    let start = Instant::now();
    let mut bytes = Vec::new();
    let mut after_warmup = None;
    let mut told = 0;
    while start.elapsed() < Duration::from_secs(seconds) {
        bytes.clear();
        bytes.extend((0..1 << 11).flat_map(|_| next(&mut state).to_le_bytes()));
        harness.disturb(&mut Unstructured::new(&bytes));
        harness.advance(Duration::from_secs(30));
        if start.elapsed() > Duration::from_secs(seconds) / 3 {
            after_warmup.get_or_insert_with(memory);
        }
        if start.elapsed().as_secs() / 60 > told {
            told += 1;
            println!("{} KiB after {told} minutes", memory());
        }
    }
    let grown = memory().saturating_sub(after_warmup.unwrap_or_default());
    println!("it grew by {grown} KiB");
    assert!(grown < 8_192, "{grown} KiB");
}

#[test]
fn a_program_that_exits_with_an_open_dialog_leaves_no_memory_behind() {
    let _turn = wait_for_turn();
    let mut harness = Harness::new(OUTPUT);
    let mut visit = || {
        let mut client = harness.connect_hostile();
        client.open_window();
        let window = client.first("xdg_toplevel").expect("it has a window");
        let dialogs = client.bind("xdg_wm_dialog_v1");
        client.request(dialogs, "get_xdg_dialog", vec![Argument::Number(window)]);
        harness.settle();
        client.read();
        client.show_first(100, 100);
        harness.show();
        drop(client);
        harness.show();
    };
    (0..100).for_each(|_| visit());
    let before = memory();
    (0..500).for_each(|_| visit());
    let grown = memory().saturating_sub(before);
    assert!(grown < 8_192, "{grown} KiB");
}
