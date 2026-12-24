//! Which windows get the focus without the user picking them.

use std::{fs, path::Path, time::Duration};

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

/// A program with the focus, and another one with an open window.
fn two(name: &str, text: &str) -> (Harness, [(ClientId, Window); 2]) {
    let mut harness = start(name, text);
    let other = harness.connect();
    let theirs = open_as(&mut harness, other, "other");
    let asking = harness.connect();
    let own = open(&mut harness, asking);
    assert!(has_focus(&harness, asking, own));
    (harness, [(asking, own), (other, theirs)])
}

/// Lets a client ask for a token because of a press.
fn token(harness: &mut Harness, client: ClientId, press: Option<u32>) -> String {
    harness[client].ask_for_token(press);
    harness.settle();
    harness[client].take_token().expect("a token arrives")
}

fn token_of_a_key(harness: &mut Harness, client: ClientId) -> String {
    tap(harness, A);
    let press = harness[client].last_press();
    token(harness, client, press)
}

fn activate(harness: &mut Harness, (client, window): (ClientId, Window), token: &str) {
    harness[client].activate(window, token);
    harness.settle();
}

#[test]
fn a_program_that_the_user_sends_to_another_one_gives_it_the_focus() {
    let (mut harness, [(asking, _), other]) = two("token", "");
    let token = token_of_a_key(&mut harness, asking);
    activate(&mut harness, other, &token);
    assert!(has_focus(&harness, other.0, other.1));
}

#[test]
fn a_token_that_proves_nothing_only_marks_the_window() {
    type Make = fn(&mut Harness, ClientId, (ClientId, Window)) -> String;
    let ways: [(&str, Make); 6] = [
        ("without a key", |harness, asking, _| {
            tap(harness, A);
            token(harness, asking, None)
        }),
        ("with a key of somebody else", |harness, asking, other| {
            tap(harness, A);
            let press = harness[asking].last_press();
            token(harness, other.0, press)
        }),
        ("with an old key", |harness, asking, _| {
            tap(harness, A);
            harness.advance(Duration::from_secs(6));
            let press = harness[asking].last_press();
            token(harness, asking, press)
        }),
        ("an old one", |harness, asking, _| {
            let token = token_of_a_key(harness, asking);
            harness.advance(Duration::from_secs(31));
            token
        }),
        ("a used one", |harness, asking, other| {
            let token = token_of_a_key(harness, asking);
            activate(harness, other, &token);
            harness.act(Action::FocusWindow(WindowRef::Last));
            token
        }),
        ("one from before the last key", |harness, asking, _| {
            let token = token_of_a_key(harness, asking);
            tap(harness, A);
            token
        }),
    ];
    for (what, make) in ways {
        let (mut harness, [(asking, own), other]) = two("proof", "");
        let token = make(&mut harness, asking, other);
        activate(&mut harness, other, &token);
        assert!(has_focus(&harness, asking, own), "{what}");
        focus_urgent(&mut harness);
        assert!(has_focus(&harness, other.0, other.1), "{what}");
    }
}

#[test]
fn a_made_up_token_does_nothing() {
    let (mut harness, [(asking, own), other]) = two("made-up", "");
    tap(&mut harness, A);
    activate(&mut harness, other, "made up");
    focus_urgent(&mut harness);
    assert!(has_focus(&harness, asking, own));
}

#[test]
fn a_token_gives_the_focus_to_a_window_that_opens_later() {
    for is_configured in [false, true] {
        let (mut harness, [(asking, _), _]) = two("later", "");
        let program = harness.connect();
        let token = token_of_a_key(&mut harness, asking);
        let window = harness[program].create_window();
        if is_configured {
            harness[program].commit(window);
            harness.settle();
        }
        activate(&mut harness, (program, window), &token);
        if !is_configured {
            harness[program].commit(window);
        }
        harness.settle();
        let before = harness[program].configure(window);
        assert!(before.expect("it is configured").is_active);
        obey(&mut harness, program, window);
        assert!(has_focus(&harness, program, window));
    }
}

#[test]
fn a_rule_decides_about_requests_for_the_focus() {
    for (requests, is_proven, gets_focus, is_marked) in [
        ("allow", false, true, false),
        ("urgent", true, false, true),
        ("ignore", true, false, false),
    ] {
        let rule = format!(
            "rules = [{{ windows = [{{ app_id = \"other\" }}], live = {{ focus_requests = {requests} }} }}]"
        );
        let (mut harness, [(asking, _), other]) = two("requests", &rule);
        let token = match is_proven {
            true => token_of_a_key(&mut harness, asking),
            false => token(&mut harness, asking, None),
        };
        activate(&mut harness, other, &token);
        assert_eq!(
            has_focus(&harness, other.0, other.1),
            gets_focus,
            "{requests}"
        );
        focus_urgent(&mut harness);
        let is_there = has_focus(&harness, other.0, other.1);
        assert_eq!(is_there, gets_focus || is_marked, "{requests}");
    }
}

#[test]
fn a_program_that_makes_many_tokens_loses_only_its_oldest_ones() {
    let (mut harness, [(asking, own), other]) = two("many", "");
    let first = token_of_a_key(&mut harness, asking);
    let press = harness[asking].last_press();
    for _ in 0..100 {
        harness.advance(Duration::from_millis(1));
        token(&mut harness, asking, press);
    }
    harness.advance(Duration::from_millis(1));
    let last = token(&mut harness, asking, press);
    activate(&mut harness, other, &first);
    focus_urgent(&mut harness);
    assert!(has_focus(&harness, asking, own));
    activate(&mut harness, other, &last);
    assert!(has_focus(&harness, other.0, other.1));
}
