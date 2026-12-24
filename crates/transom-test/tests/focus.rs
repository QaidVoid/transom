//! Which windows get the focus without the user picking them.

use std::{fs, path::Path};

use transom_core::{Action, WindowRef};
use transom_test::{
    ClientId, Edges, Harness, KeyboardInteractivity, Layer, PanelWish, Place, VirtualOutput, Window,
};

const A: u32 = 30;
const SHIFT: u32 = 42;
const LEFT: u32 = 0x110;

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 300,
    height: 200,
    scale: 1.0,
    refresh: 60_000,
};

const BAR: PanelWish = PanelWish {
    layer: Layer::Top,
    size: (0, 20),
    edges: Edges::Top.union(Edges::Left).union(Edges::Right),
    zone: 20,
    zone_edge: None,
    margins: [0; 4],
    keyboard: KeyboardInteractivity::None,
};

/// Uses a configuration that is written like the one of a user.
fn start(name: &str, text: &str) -> Harness {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("focus-{name}.stav"));
    let text = format!("layout.usual = tile\n{text}");
    fs::write(&path, text).expect("the directory for tests can be written");
    let config = transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"));
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&config);
    harness
}

/// Draws a window as the compositor wants it.
fn obey(harness: &mut Harness, client: ClientId, window: Window) {
    harness.settle();
    let size = harness[client].configure(window).expect("it is configured");
    harness[client].acknowledge(window);
    let (width, height) = (size.width.max(50), size.height.max(50));
    harness[client].draw(window, width, height, [255, 0, 0]);
    harness.settle();
}

fn open(harness: &mut Harness, client: ClientId) -> Window {
    let window = harness[client].open_window();
    obey(harness, client, window);
    window
}

/// Opens a window of a program with this name.
fn open_as(harness: &mut Harness, client: ClientId, app_id: &str) -> Window {
    let window = harness[client].create_window();
    harness[client].set_app_id(window, app_id);
    harness[client].commit(window);
    obey(harness, client, window);
    window
}

fn tap(harness: &mut Harness, key: u32) {
    harness.press(key);
    harness.release(key);
}

fn has_focus(harness: &Harness, client: ClientId, window: Window) -> bool {
    harness[client].keyboard_focus() == Some(Place::Main(window))
}

fn focus_urgent(harness: &mut Harness) {
    harness.act(Action::FocusWindow(WindowRef::Urgent));
}

#[test]
fn a_program_that_starts_after_the_last_key_gets_the_focus() {
    let mut harness = start("after", "");
    let terminal = harness.connect();
    let first = open(&mut harness, terminal);
    tap(&mut harness, A);
    let program = harness.connect();
    let window = open(&mut harness, program);
    assert!(has_focus(&harness, program, window));
    assert!(!has_focus(&harness, terminal, first));
}

#[test]
fn a_program_does_not_get_what_the_user_types_for_another_one() {
    let mut harness = start("typing", "");
    let terminal = harness.connect();
    let first = open(&mut harness, terminal);
    let program = harness.connect();
    tap(&mut harness, A);
    let window = harness[program].open_window();
    harness.settle();
    let before = harness[program].configure(window);
    assert!(!before.expect("it is configured").is_active);
    obey(&mut harness, program, window);
    assert!(has_focus(&harness, terminal, first));

    focus_urgent(&mut harness);
    assert!(has_focus(&harness, program, window));
}

#[test]
fn a_key_that_types_nothing_does_not_keep_the_focus() {
    let mut harness = start("shift", "");
    let terminal = harness.connect();
    open(&mut harness, terminal);
    let program = harness.connect();
    tap(&mut harness, SHIFT);
    let window = open(&mut harness, program);
    assert!(has_focus(&harness, program, window));
}

#[test]
fn a_program_that_is_typed_into_can_open_more_windows() {
    let mut harness = start("more", "");
    let program = harness.connect();
    open(&mut harness, program);
    tap(&mut harness, A);
    let second = open(&mut harness, program);
    assert!(has_focus(&harness, program, second));
}

#[test]
fn a_window_that_opens_after_a_click_on_its_program_gets_the_focus() {
    let mut harness = start("click", "");
    let shell = harness.connect();
    let bar = harness[shell].open_panel(None, BAR);
    harness.settle();
    harness[shell].draw_panel(bar, [0, 0, 255]);
    harness.show();
    let terminal = harness.connect();
    let first = open(&mut harness, terminal);
    tap(&mut harness, A);
    harness.point(100.0, 5.0);
    harness.press_button(LEFT);
    harness.release_button(LEFT);
    assert!(has_focus(&harness, terminal, first));
    let window = open(&mut harness, shell);
    assert!(has_focus(&harness, shell, window));
}

#[test]
fn a_rule_decides_about_the_focus_of_a_new_window() {
    let rules = r#"rules = [
        { windows = [{ app_id = "eager" }], open = { focus = true } },
        { windows = [{ app_id = "shy" }], open = { focus = false } },
    ]"#;
    let mut harness = start("rule", rules);
    let terminal = harness.connect();
    let first = open(&mut harness, terminal);
    let program = harness.connect();
    open_as(&mut harness, program, "shy");
    assert!(has_focus(&harness, terminal, first));
    focus_urgent(&mut harness);
    assert!(has_focus(&harness, terminal, first));

    tap(&mut harness, A);
    let eager = open_as(&mut harness, program, "eager");
    assert!(has_focus(&harness, program, eager));
}
