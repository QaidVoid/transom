//! Scratchpads start their programs and find the windows of those.

use std::{fs, path::Path, time::Duration};

use transom_config::Start;
use transom_core::{Action, Switch};
use transom_test::{ClientId, Harness, Place, VirtualOutput, Window};

const A: u32 = 30;

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 200,
    height: 120,
    scale: 1.0,
    refresh: 60_000,
};

const SETTINGS: &str = r#"
layout { usual = tile, border = 0, gaps { inner = 0, outer = 0 } }
program chat { command = ["chat"] }
program notes { command = ["notes"] }
scratchpad chat {
  program = "chat", windows = [{ app_id = "Chat" }], width = px(100), height = px(60)
}
scratchpad notes { program = "notes" }
"#;

fn start(name: &str) -> Harness {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("scratchpads-{name}.stav"));
    fs::write(&path, SETTINGS).expect("the directory for tests can be written");
    let config = transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"));
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&config);
    harness.settle();
    harness
}

/// Shows or hides a scratchpad. Returns the names of the programs that start.
fn press(harness: &mut Harness, name: &str) -> Vec<String> {
    harness.act(Action::ShowScratchpad {
        name: name.into(),
        switch: Switch::Toggle,
    });
    harness.settle();
    let starts = harness.take_starts().into_iter();
    let names = starts.map(|start| match start {
        Start::Program(name) => name,
        other => panic!("{other:?} is no program"),
    });
    names.collect()
}

/// Opens a window that says what it is, and draws it in the size that it is
/// asked for.
fn open(harness: &mut Harness, client: ClientId, app: &str) -> Window {
    let window = harness[client].create_window();
    harness[client].set_app_id(window, app);
    harness[client].commit(window);
    harness.settle();
    draw(harness, client, window);
    window
}

fn draw(harness: &mut Harness, client: ClientId, window: Window) {
    let size = harness[client].configure(window).expect("it is configured");
    harness[client].acknowledge(window);
    let side = |length: i32| if length == 0 { 50 } else { length };
    harness[client].draw(window, side(size.width), side(size.height), [255, 0, 0]);
    harness.settle();
}

/// The scratchpads in which windows are, in the order in which these opened.
fn scratchpads(harness: &Harness) -> Vec<Option<String>> {
    let windows = harness.known().windows.iter();
    windows.map(|window| window.scratchpad.clone()).collect()
}

fn chat() -> Option<String> {
    Some("chat".into())
}

#[test]
fn a_scratchpad_starts_its_program_once_and_gets_its_first_window() {
    let mut harness = start("first");
    let other = harness.connect();
    open(&mut harness, other, "Editor");
    assert_eq!(press(&mut harness, "chat"), ["chat"]);
    harness.advance(Duration::from_secs(5));
    for _ in 0..4 {
        assert_eq!(press(&mut harness, "chat"), Vec::<String>::new());
    }
    let client = harness.connect_for_scratchpad(1);
    let window = open(&mut harness, client, "Something");
    let size = harness[client].configure(window).unwrap();
    assert_eq!((size.width, size.height), (100, 60));
    let second = open(&mut harness, client, "Chat");
    assert_eq!(scratchpads(&harness), [None, chat(), None]);

    for expected in [second, window, second] {
        press(&mut harness, "chat");
        let focus = harness[client].keyboard_focus();
        assert_eq!(focus, Some(Place::Main(expected)));
    }
}

#[test]
fn a_start_takes_no_window_of_another_program_unless_that_fits() {
    let mut harness = start("others");
    let other = harness.connect();
    open(&mut harness, other, "Chat");
    press(&mut harness, "chat");
    press(&mut harness, "notes");
    let editor = open(&mut harness, other, "Editor");
    let dialog = harness[other].create_window();
    harness[other].set_parent(dialog, Some(editor));
    harness[other].set_app_id(dialog, "Chat");
    harness[other].commit(dialog);
    harness.settle();
    draw(&mut harness, other, dialog);
    assert_eq!(scratchpads(&harness), [None, None, None]);
    open(&mut harness, other, "Chat");
    open(&mut harness, other, "Chat");
    assert_eq!(scratchpads(&harness), [None, None, None, chat(), None]);
}

#[test]
fn a_program_that_hands_over_to_a_running_one_fills_the_scratchpad() {
    let mut harness = start("token");
    let running = harness.connect();
    let old = open(&mut harness, running, "Chat");
    let stranger = open(&mut harness, running, "Editor");
    press(&mut harness, "chat");
    let token = harness.token_for_scratchpad(1);
    harness.end_scratchpad_program(1, true);
    harness[running].activate(stranger, &token);
    harness.settle();
    assert_eq!(scratchpads(&harness), [None, None]);
    let token = harness.token_for_scratchpad(1);
    harness[running].activate(old, &token);
    harness.settle();
    assert_eq!(scratchpads(&harness), [chat(), None]);

    press(&mut harness, "notes");
    let token = harness.token_for_scratchpad(2);
    let window = harness[running].create_window();
    harness[running].activate(window, &token);
    harness[running].commit(window);
    harness.settle();
    draw(&mut harness, running, window);
    let notes = Some("notes".to_owned());
    assert_eq!(scratchpads(&harness), [chat(), None, notes]);
}

#[test]
fn a_scratchpad_can_be_started_again_when_no_window_came() {
    let mut harness = start("failed");
    assert_eq!(press(&mut harness, "chat"), ["chat"]);
    harness.end_scratchpad_program(1, false);
    assert_eq!(press(&mut harness, "chat"), ["chat"]);
    harness.end_scratchpad_program(2, true);
    harness.advance(Duration::from_secs(4));
    assert_eq!(press(&mut harness, "chat"), Vec::<String>::new());
    harness.advance(Duration::from_secs(2));
    assert_eq!(press(&mut harness, "chat"), ["chat"]);
    harness.advance(Duration::from_secs(29));
    assert_eq!(press(&mut harness, "chat"), Vec::<String>::new());
    harness.advance(Duration::from_secs(2));
    assert_eq!(press(&mut harness, "chat"), ["chat"]);
    let late = harness.connect_for_scratchpad(3);
    open(&mut harness, late, "Something");
    assert_eq!(scratchpads(&harness), [None]);
}

#[test]
fn a_scratchpad_does_not_take_the_keys_from_what_the_user_types_meanwhile() {
    let mut harness = start("typing");
    let editor = harness.connect();
    let text = open(&mut harness, editor, "Editor");
    press(&mut harness, "chat");
    let client = harness.connect_for_scratchpad(1);
    harness.tap(&[A]);
    open(&mut harness, client, "Chat");
    assert_eq!(scratchpads(&harness), [None, chat()]);
    assert_eq!(harness[editor].keyboard_focus(), Some(Place::Main(text)));
}
