//! Text that an input method writes, and the keys that it gets for that.

use std::{fs, path::Path, time::Duration};

use arbtest::arbitrary::{Result, Unstructured};
use transom_core::{Action, WindowRef};
use transom_test::{
    Anchor, ClientId, ConstraintAdjustment, ContentHint, ContentPurpose, Field, Gravity, Harness,
    KeyEvent, KeyModifiers, MethodEvent, Place, Position, VirtualKeyboard, VirtualOutput, Window,
};

const LEFT: u32 = 0x110;
const Q: u32 = 16;
const A: u32 = 30;
const S: u32 = 31;
const SHIFT: u32 = 42;
const SUPER: u32 = 125;

/// The bit of Shift in the modifiers.
const SHIFT_BIT: u32 = 1;

const SHIFTED: KeyModifiers = KeyModifiers {
    held: SHIFT_BIT,
    locked: 0,
    layout: 0,
};

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 300,
    height: 200,
    scale: 1.0,
    refresh: 60_000,
};

/// Windows share the output from left to right, without any space between them.
fn start(name: &str) -> Harness {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("method-{name}.stav"));
    let text = "layout { usual = tile, border = 0, gaps { inner = 0, outer = 0 }, \
                tile { share = 0.5 } }\nbinds.\"Mod+Q\" = spawn([\"q\"])\n";
    fs::write(&path, text).expect("the directory for tests can be written");
    let config = transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"));
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&config);
    harness
}

fn obey(harness: &mut Harness, (client, window): (ClientId, Window)) {
    harness.settle();
    let size = harness[client].configure(window).expect("it is configured");
    harness[client].acknowledge(window);
    harness[client].draw(window, size.width, size.height, RED);
    harness.settle();
}

fn open(harness: &mut Harness) -> (ClientId, Window) {
    let client = harness.connect();
    let window = harness[client].open_window();
    harness[client].add_fields();
    obey(harness, (client, window));
    harness[client].take_key_events();
    (client, window)
}

/// An input method that hands back the keys which it does not use, as real ones
/// do.
fn method(harness: &mut Harness) -> (ClientId, VirtualKeyboard) {
    let client = harness.connect();
    harness[client].become_method();
    harness[client].grab_keys();
    harness.settle();
    let keymap = harness[client].method_keyboard().0.to_owned();
    let keyboard = harness[client].add_keyboard();
    harness[client].send_keymap(keyboard, &keymap, None);
    harness.settle();
    (client, keyboard)
}

fn use_field(harness: &mut Harness, client: ClientId, field: Field<'_>) {
    harness[client].use_field(field);
    harness.settle();
}

fn write(harness: &mut Harness, method: ClientId, preedit: &str, text: Option<&str>, age: u32) {
    harness[method].write(preedit, text, age);
    harness.settle();
}

fn written(harness: &mut Harness, client: ClientId) -> (String, String) {
    let (text, preedit) = harness[client].written();
    (text.to_owned(), preedit.to_owned())
}

fn texts(text: &str, preedit: &str) -> (String, String) {
    (text.to_owned(), preedit.to_owned())
}

/// The keys that an input method got, without their times.
fn keys(harness: &mut Harness, method: ClientId) -> Vec<KeyEvent> {
    let events = harness[method].take_method_events().into_iter();
    let keys = events.filter_map(|event| match event {
        MethodEvent::Pressed(code, _) => Some(KeyEvent::Pressed(code)),
        MethodEvent::Released(code) => Some(KeyEvent::Released(code)),
        _ => None,
    });
    keys.collect()
}

/// Gives the last press back that the input method got.
fn hand_back(harness: &mut Harness, (method, keyboard): (ClientId, VirtualKeyboard)) {
    let events = harness[method].take_method_events();
    for event in events {
        match event {
            MethodEvent::Pressed(code, time) => {
                harness[method].send_key_at(keyboard, code, true, time);
            }
            MethodEvent::Released(code) => harness[method].send_key(keyboard, code, false),
            _ => {}
        }
    }
    harness.settle();
}

#[test]
fn an_input_method_turns_keys_into_text() {
    let mut harness = start("compose");
    let (client, _) = open(&mut harness);
    let (method, _) = method(&mut harness);
    use_field(&mut harness, client, Field::default());
    harness.tap(&[A]);
    let expected = [KeyEvent::Pressed(A), KeyEvent::Released(A)];
    assert_eq!(keys(&mut harness, method), expected);
    write(&mut harness, method, "ni", None, 0);
    assert_eq!(written(&mut harness, client), texts("", "ni"));
    write(&mut harness, method, "", Some("你好"), 0);
    assert_eq!(written(&mut harness, client), texts("你好", ""));
    harness[method].erase(3);
    harness.settle();
    assert_eq!(written(&mut harness, client), texts("你", ""));
    assert_eq!(harness[client].take_key_events(), []);
}

#[test]
fn an_input_method_learns_about_the_field_in_use() {
    let mut harness = start("field");
    let (client, _) = open(&mut harness);
    let (method, _) = method(&mut harness);
    assert_eq!(harness[method].take_method_events(), []);
    let field = Field {
        text: Some(("zażółć", 4)),
        purpose: Some(ContentPurpose::Email),
        ..Field::default()
    };
    use_field(&mut harness, client, field);
    let expected = [
        MethodEvent::Activated,
        MethodEvent::Text("zażółć".to_owned(), 4),
        MethodEvent::Purpose(ContentPurpose::Email),
    ];
    assert_eq!(harness[method].take_method_events(), expected);

    let broken = Field {
        text: Some(("ż", 1)),
        ..Field::default()
    };
    use_field(&mut harness, client, broken);
    assert_eq!(
        harness[method].take_method_events(),
        [MethodEvent::Activated]
    );
    harness[client].leave_field();
    harness.settle();
    assert_eq!(
        harness[method].take_method_events(),
        [MethodEvent::Deactivated]
    );
}

#[test]
fn an_input_method_learns_nothing_about_a_password() {
    let password = Field {
        text: Some(("secret", 6)),
        purpose: Some(ContentPurpose::Password),
        ..Field::default()
    };
    let pin = Field {
        purpose: Some(ContentPurpose::Pin),
        ..password
    };
    let hidden = Field {
        purpose: None,
        hint: Some(ContentHint::HiddenText),
        ..password
    };
    let mut harness = start("password");
    let (client, _) = open(&mut harness);
    let (method, _) = method(&mut harness);
    for secret in [password, pin, hidden] {
        use_field(&mut harness, client, secret);
        harness.tap(&[A]);
        assert_eq!(harness[method].take_method_events(), []);
        assert_eq!(harness[client].take_typed(), "a");
        write(&mut harness, method, "", Some("x"), 0);
        assert_eq!(written(&mut harness, client), texts("", ""));
        harness[client].leave_field();
        harness.settle();
        assert_eq!(harness[method].take_method_events(), []);
    }
}

#[test]
fn a_field_that_becomes_a_password_takes_the_keys_back() {
    let mut harness = start("becomes");
    let (client, _) = open(&mut harness);
    let (method, _) = method(&mut harness);
    use_field(&mut harness, client, Field::default());
    write(&mut harness, method, "ni", None, 0);
    harness.press(A);
    harness[method].take_method_events();
    let secret = Field {
        text: Some(("secret", 6)),
        purpose: Some(ContentPurpose::Password),
        ..Field::default()
    };
    harness[client].change_field(secret);
    harness.settle();
    let expected = [MethodEvent::Deactivated, MethodEvent::Released(A)];
    assert_eq!(harness[method].take_method_events(), expected);
    assert_eq!(written(&mut harness, client), texts("", ""));
    harness.release(A);
    harness.tap(&[S]);
    assert_eq!(harness[method].take_method_events(), []);
    assert_eq!(harness[client].take_typed(), "s");

    let open = Field {
        text: Some(("", 0)),
        purpose: Some(ContentPurpose::Normal),
        ..Field::default()
    };
    harness[client].change_field(open);
    harness.settle();
    let events = harness[method].take_method_events();
    assert_eq!(events.first(), Some(&MethodEvent::Activated));
}

#[test]
fn text_that_was_meant_for_another_field_is_not_written() {
    let mut harness = start("late");
    let (first, _) = open(&mut harness);
    let (second, _) = open(&mut harness);
    let (method, _) = method(&mut harness);
    use_field(&mut harness, second, Field::default());
    write(&mut harness, method, "ni", None, 0);
    harness.act(Action::FocusWindow(WindowRef::Last));
    assert_eq!(written(&mut harness, second), texts("", ""));
    use_field(&mut harness, first, Field::default());
    write(&mut harness, method, "", Some("old"), 2);
    write(&mut harness, method, "", Some("old"), 1);
    assert_eq!(written(&mut harness, first), texts("", ""));
    write(&mut harness, method, "", Some("new"), 0);
    assert_eq!(written(&mut harness, first), texts("new", ""));
    assert_eq!(written(&mut harness, second), texts("", ""));
}

#[test]
fn text_arrives_although_the_client_said_something_meanwhile() {
    let mut harness = start("meanwhile");
    let (client, _) = open(&mut harness);
    let (method, _) = method(&mut harness);
    use_field(&mut harness, client, Field::default());
    let news = Field {
        text: Some(("abc", 3)),
        ..Field::default()
    };
    harness[client].change_field(news);
    harness.settle();
    write(&mut harness, method, "", Some("你"), 1);
    assert_eq!(written(&mut harness, client), texts("你", ""));
}

#[test]
fn keys_that_an_input_method_hands_back_reach_the_window() {
    let mut harness = start("back");
    let (client, _) = open(&mut harness);
    let method = method(&mut harness);
    use_field(&mut harness, client, Field::default());
    harness.press(A);
    assert_eq!(harness[client].take_typed(), "");
    hand_back(&mut harness, method);
    assert_eq!(harness[client].take_typed(), "a");
    harness.release(A);
    assert!(harness[client].held_keys().contains(&A));
    hand_back(&mut harness, method);
    assert!(harness[client].held_keys().is_empty());
}

#[test]
fn a_key_that_comes_back_too_late_does_not_reach_another_window() {
    let mut harness = start("too-late");
    let (first, _) = open(&mut harness);
    let (second, _) = open(&mut harness);
    let method = method(&mut harness);
    use_field(&mut harness, second, Field::default());
    harness.advance(Duration::from_secs(1));
    harness.press(A);
    harness.act(Action::FocusWindow(WindowRef::Last));
    hand_back(&mut harness, method);
    assert_eq!(harness[first].take_typed(), "");

    harness.release(A);
    use_field(&mut harness, first, Field::default());
    harness.advance(Duration::from_secs(1));
    harness.tap(&[A]);
    hand_back(&mut harness, method);
    assert_eq!(harness[first].take_typed(), "a");
    assert_eq!(harness[second].take_typed(), "");
}

#[test]
fn a_bind_comes_before_the_input_method() {
    let mut harness = start("bind");
    let (client, _) = open(&mut harness);
    let (method, _) = method(&mut harness);
    use_field(&mut harness, client, Field::default());
    harness.tap(&[SUPER, Q]);
    assert_eq!(harness.take_starts().len(), 1);
    let expected = [KeyEvent::Pressed(SUPER), KeyEvent::Released(SUPER)];
    assert_eq!(keys(&mut harness, method), expected);
}

#[test]
fn a_key_that_was_held_before_ends_where_it_began() {
    let mut harness = start("held");
    let (client, _) = open(&mut harness);
    harness.press(A);
    let (method, _) = method(&mut harness);
    use_field(&mut harness, client, Field::default());
    harness.press(S);
    harness.release(A);
    assert!(harness[client].held_keys().is_empty());
    assert_eq!(keys(&mut harness, method), [KeyEvent::Pressed(S)]);

    harness[client].leave_field();
    harness.settle();
    assert_eq!(keys(&mut harness, method), [KeyEvent::Released(S)]);
    harness[client].take_key_events();
    harness.release(S);
    assert_eq!(harness[client].take_key_events(), []);
    assert_eq!(keys(&mut harness, method), []);
}

#[test]
fn an_input_method_that_crashes_leaves_nothing_behind() {
    let mut harness = start("crash");
    let (client, _) = open(&mut harness);
    let method = method(&mut harness);
    use_field(&mut harness, client, Field::default());
    write(&mut harness, method.0, "ni", None, 0);
    harness.press(SHIFT);
    harness.press(A);
    hand_back(&mut harness, method);
    assert!(harness[client].held_keys().contains(&A));
    harness[method.0].crash();
    harness.settle();
    assert!(harness[client].held_keys().is_empty());
    assert_eq!(written(&mut harness, client), texts("", ""));
    assert!(!harness[client].has_field_focus());
    assert_eq!(harness[client].modifiers().held, SHIFT_BIT);
    harness.release(A);
    harness[client].take_typed();
    harness.press(S);
    harness.release(S);
    harness.release(SHIFT);
    assert_eq!(harness[client].take_typed(), "S");
    assert_eq!(harness[client].modifiers(), KeyModifiers::default());
}

#[test]
fn a_new_input_method_continues_where_the_last_one_ended() {
    let mut harness = start("next");
    let (client, _) = open(&mut harness);
    assert!(!harness[client].has_field_focus());
    let (first, _) = method(&mut harness);
    use_field(&mut harness, client, Field::default());
    let second = harness.connect();
    harness[second].become_method();
    harness.settle();
    assert!(harness[second].is_method_refused());
    harness[first].end_method();
    harness.settle();
    assert!(!harness[client].has_field_focus());
    harness[second].become_method();
    harness.settle();
    assert!(!harness[second].is_method_refused());
    assert!(harness[client].has_field_focus());
    use_field(&mut harness, client, Field::default());
    write(&mut harness, second, "", Some("ok"), 0);
    assert_eq!(written(&mut harness, client), texts("ok", ""));
}

#[test]
fn an_input_method_knows_the_layout_the_modifiers_and_the_pace() {
    let mut harness = start("knows");
    let (client, _) = open(&mut harness);
    let (method, _) = method(&mut harness);
    use_field(&mut harness, client, Field::default());
    let repeat = harness[client].repeat();
    assert_eq!(harness[method].method_repeat(), Some(repeat));
    let keymap = harness[client].keymap().0.to_owned();
    assert_eq!(harness[method].method_keyboard().0, keymap);
    harness.press(SHIFT);
    assert_eq!(harness[method].method_keyboard().1.held, SHIFT_BIT);
    assert_eq!(harness[client].modifiers().held, 0);
    harness[client].leave_field();
    harness.settle();
    assert_eq!(harness[client].modifiers().held, SHIFT_BIT);
}

#[test]
fn a_click_while_composing_has_the_modifiers_of_the_user() {
    let mut harness = start("click");
    let (client, _) = open(&mut harness);
    method(&mut harness);
    use_field(&mut harness, client, Field::default());
    harness.show();
    harness.point(20.0, 20.0);
    harness.press(SHIFT);
    harness.press_button(LEFT);
    assert_eq!(harness[client].modifiers().held, SHIFT_BIT);
}

#[test]
fn another_program_types_through_the_input_method() {
    let mut harness = start("robot");
    let (client, _) = open(&mut harness);
    let (method, _) = method(&mut harness);
    use_field(&mut harness, client, Field::default());
    let robot = harness.connect();
    let keyboard = harness[robot].add_keyboard();
    let keymap = transom_test::keymap_of("xy");
    harness[robot].send_keymap(keyboard, &keymap, None);
    harness.press(SHIFT);
    keys(&mut harness, method);
    harness[robot].send_modifiers(keyboard, SHIFTED);
    harness[robot].send_key(keyboard, 1, true);
    harness.settle();
    assert_eq!(keys(&mut harness, method), [KeyEvent::Pressed(1)]);
    assert_eq!(harness[method].method_keyboard().1, SHIFTED);
    assert_eq!(harness[client].modifiers(), KeyModifiers::default());
    let users = harness[client].keymap().0.to_owned();
    assert_ne!(harness[method].method_keyboard().0, users);
    harness.press(A);
    assert_eq!(harness[method].method_keyboard().0, users);
    harness[robot].send_key(keyboard, A, true);
    harness.settle();
    harness.release(A);
    harness[robot].crash();
    harness.settle();
    let expected = [
        KeyEvent::Pressed(A),
        KeyEvent::Released(A),
        KeyEvent::Pressed(A),
        KeyEvent::Released(A),
        KeyEvent::Released(1),
    ];
    assert_eq!(keys(&mut harness, method), expected);
    assert_eq!(harness[client].take_typed(), "");
}

#[test]
fn an_input_method_that_wants_no_more_keys_lets_go_of_those_of_the_window() {
    let mut harness = start("no-more");
    let (client, _) = open(&mut harness);
    let method = method(&mut harness);
    use_field(&mut harness, client, Field::default());
    harness.press(A);
    hand_back(&mut harness, method);
    harness[method.0].send_modifiers(method.1, SHIFTED);
    harness.settle();
    assert_eq!(harness[client].modifiers(), SHIFTED);
    assert!(harness[client].held_keys().contains(&A));
    harness[method.0].release_keys();
    harness.settle();
    assert!(harness[client].held_keys().is_empty());
    assert_eq!(harness[client].modifiers(), KeyModifiers::default());
}

#[test]
fn a_key_that_comes_back_does_not_run_a_bind() {
    let mut harness = start("no-bind");
    let (client, _) = open(&mut harness);
    let (method, keyboard) = method(&mut harness);
    use_field(&mut harness, client, Field::default());
    for code in [SUPER, Q] {
        harness[method].send_key(keyboard, code, true);
    }
    harness.settle();
    assert_eq!(harness.take_starts().len(), 0);
    assert!(harness[client].held_keys().contains(&Q));
}

#[test]
fn a_second_field_of_a_client_waits_until_the_first_one_is_left() {
    let mut harness = start("second");
    let (client, _) = open(&mut harness);
    let (method, _) = method(&mut harness);
    use_field(&mut harness, client, Field::default());
    harness[method].take_method_events();
    harness[client].add_fields();
    harness.settle();
    assert!(harness[client].has_field_focus());
    use_field(&mut harness, client, Field::default());
    assert_eq!(harness[method].take_method_events(), []);
}

#[test]
fn an_input_method_that_asks_again_for_the_keys_gets_only_new_ones() {
    let mut harness = start("again");
    let (client, _) = open(&mut harness);
    let (method, _) = method(&mut harness);
    use_field(&mut harness, client, Field::default());
    harness.press(A);
    harness[method].grab_keys();
    harness.settle();
    let expected = [KeyEvent::Pressed(A), KeyEvent::Released(A)];
    assert_eq!(keys(&mut harness, method), expected);
    harness.release(A);
    assert_eq!(keys(&mut harness, method), []);
}

#[test]
fn an_input_method_learns_that_keys_repeat_at_another_pace() {
    let mut harness = start("pace");
    let (method, _) = method(&mut harness);
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("method-pace-new.stav");
    let text = "keyboard { repeat_delay_ms = 300, repeat_rate = 50 }\n";
    fs::write(&path, text).expect("the directory for tests can be written");
    let config = transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"));
    harness.configure(&config);
    harness.settle();
    assert_eq!(harness[method].method_repeat(), Some((50, 300)));
}

#[test]
fn a_new_window_does_not_take_the_keys_of_somebody_who_composes() {
    let mut harness = start("new-window");
    let (client, _) = open(&mut harness);
    method(&mut harness);
    use_field(&mut harness, client, Field::default());
    let slow = harness.connect();
    harness.tap(&[A]);
    let window = harness[slow].open_window();
    obey(&mut harness, (slow, window));
    assert!(harness[client].keyboard_focus().is_some());
}

/// What lies next to a caret, with a client that shows it and a window.
fn suggesting(name: &str, caret: ((i32, i32), (i32, i32))) -> (Harness, ClientId, ClientId) {
    let mut harness = start(name);
    let (client, _) = open(&mut harness);
    let (method, _) = method(&mut harness);
    harness[method].suggest(40, GREEN);
    harness.settle();
    harness.show();
    assert_eq!(corner(&mut harness), None);
    let field = Field {
        caret: Some(caret),
        ..Field::default()
    };
    use_field(&mut harness, client, field);
    harness.show();
    (harness, client, method)
}

/// The upper left corner of what the input method shows.
fn corner(harness: &mut Harness) -> Option<(usize, usize)> {
    let picture = harness.visible(harness.first_output());
    let places = (0..200).flat_map(|y| (0..300).map(move |x| (x, y)));
    let mut green = places.filter(|(x, y)| picture.pixel(*x, *y)[..3] == GREEN);
    green.next()
}

#[test]
fn suggestions_lie_next_to_the_caret_and_stay_on_the_output() {
    for (caret, expected) in [
        (((20, 30), (2, 10)), (20, 40)),
        (((290, 30), (2, 10)), (260, 40)),
        (((20, 185), (2, 10)), (20, 145)),
        (((20, 10), (2, 188)), (20, 160)),
        (((-500, -500), (0, 0)), (0, 0)),
        (((i32::MAX, i32::MAX), (i32::MAX, -1)), (260, 160)),
    ] {
        let (mut harness, _, _) = suggesting("caret", caret);
        assert_eq!(corner(&mut harness), Some(expected), "{caret:?}");
    }
}

#[test]
fn suggestions_follow_the_caret_and_go_with_the_field() {
    let (mut harness, client, method) = suggesting("follow", ((20, 30), (2, 10)));
    let caret = harness[method].suggestion_caret();
    assert_eq!(caret, Some(((0, -10), (2, 10))));
    let field = Field {
        caret: Some(((50, 30), (2, 10))),
        ..Field::default()
    };
    harness[client].change_field(field);
    harness.show();
    assert_eq!(corner(&mut harness), Some((50, 40)));
    open(&mut harness);
    harness.act(Action::FocusWindow(WindowRef::Last));
    harness.show();
    assert_eq!(corner(&mut harness), None);
    use_field(&mut harness, client, field);
    harness.show();
    assert_eq!(corner(&mut harness), Some((50, 40)));
    harness[client].leave_field();
    harness.show();
    assert_eq!(corner(&mut harness), None);
    use_field(&mut harness, client, field);
    harness[method].end_suggestions();
    harness.show();
    assert_eq!(corner(&mut harness), None);
}

#[test]
fn suggestions_go_with_their_surface_and_with_the_input_method() {
    let caret = ((20, 30), (2, 10));
    let (mut harness, _, method) = suggesting("surface", caret);
    harness[method].drop_suggestions();
    harness.show();
    assert_eq!(corner(&mut harness), None);
    let (mut harness, _, method) = suggesting("ended", caret);
    harness[method].end_method();
    harness.show();
    assert_eq!(corner(&mut harness), None);
}

#[test]
fn a_click_on_suggestions_leaves_the_menu_with_the_text_open() {
    let mut harness = start("menu");
    let (client, window) = open(&mut harness);
    let (method, _) = method(&mut harness);
    harness.show();
    harness.point(20.0, 20.0);
    harness.press_button(LEFT);
    harness.release_button(LEFT);
    let press = harness[client].last_press();
    let position = Position {
        size: (60, 40),
        area: ((100, 50), (1, 1)),
        anchor: Anchor::BottomRight,
        gravity: Gravity::BottomRight,
        adjustments: ConstraintAdjustment::empty(),
        is_reactive: false,
    };
    let popup = harness[client].open_popup(Place::Main(window), position, press);
    harness.settle();
    harness[client].draw_popup(popup, [0, 0, 255]);
    harness.settle();
    assert_eq!(harness[client].keyboard_focus(), Some(Place::Popup(popup)));
    harness[method].suggest(40, GREEN);
    let field = Field {
        caret: Some(((10, 10), (2, 40))),
        ..Field::default()
    };
    use_field(&mut harness, client, field);
    harness.show();
    assert_eq!(corner(&mut harness), Some((111, 101)));
    harness.point(130.0, 120.0);
    harness.press_button(LEFT);
    harness.release_button(LEFT);
    assert_eq!(
        harness[method].pointer().map(|(place, _)| place),
        Some(Place::Suggestions)
    );
    assert_eq!(harness[client].keyboard_focus(), Some(Place::Popup(popup)));
}

/// Lets an input method, two windows and the user do anything.
fn disorder(harness: &mut Harness, input: &mut Unstructured<'_>) -> Result<()> {
    let mut windows = [open(harness), open(harness)];
    let mut present = Some(method(harness));
    let codes = [A, S, SHIFT];
    let mut held = Vec::new();
    for _ in 0..input.int_in_range(1..=60)? {
        let index = input.choose_index(2)?;
        let (client, window) = windows[index];
        let code = *input.choose(&codes)?;
        match input.int_in_range(0..=13)? {
            0..=3 => {
                let is_held = held.contains(&code);
                held.retain(|it| *it != code);
                if is_held {
                    harness.release(code);
                } else {
                    harness.press(code);
                    held.push(code);
                }
            }
            4 | 5 => {
                let purpose = [ContentPurpose::Normal, ContentPurpose::Password];
                harness[client].use_field(Field {
                    purpose: Some(*input.choose(&purpose)?),
                    ..Field::default()
                });
            }
            6 => harness[client].leave_field(),
            7 => harness.act(Action::FocusWindow(WindowRef::Last)),
            8 => {
                harness[client].destroy(window);
                harness.settle();
                windows[index] = open(harness);
            }
            9 => {
                if let Some((client, _)) = present.take() {
                    harness[client].crash();
                    harness.settle();
                } else {
                    present = Some(method(harness));
                }
            }
            10 | 11 => {
                if let Some(method) = present {
                    hand_back(harness, method);
                }
            }
            12 => {
                if let Some((client, _)) = present {
                    harness[client].release_keys();
                    if input.arbitrary()? {
                        harness[client].grab_keys();
                    }
                }
            }
            _ => {
                if let Some((client, _)) = present {
                    harness[client].write("p", Some("t"), 0);
                }
            }
        }
        if input.ratio(2, 3)? {
            harness.settle();
        }
        harness.advance(Duration::from_millis(1));
    }
    for code in held {
        harness.release(code);
    }
    harness.settle();
    if let Some((method, keyboard)) = present {
        harness[method].remove_keyboard(keyboard);
        harness[method].release_keys();
        harness.settle();
    }
    let has_keyboard =
        |(client, _): &&(ClientId, Window)| harness[*client].keyboard_focus().is_some();
    let (client, _) = *windows
        .iter()
        .find(has_keyboard)
        .expect("one window has the keyboard");
    assert!(harness[client].held_keys().is_empty());
    assert_eq!(harness[client].modifiers(), KeyModifiers::default());
    harness[client].take_typed();
    harness.tap(&[A]);
    assert_eq!(harness[client].take_typed(), "a");
    Ok(())
}

#[test]
fn no_order_of_events_lets_an_input_method_keep_a_key() {
    arbtest::arbtest(|input| disorder(&mut start("random"), input))
        .size_min(1 << 9)
        .size_max(1 << 11)
        .budget_ms(3_000);
}

#[test]
fn suggestions_stay_on_the_output_when_the_window_moves() {
    let mut harness = start("moves");
    let (first, other) = open(&mut harness);
    let (client, window) = open(&mut harness);
    obey(&mut harness, (first, other));
    let (method, _) = method(&mut harness);
    harness[method].suggest(40, GREEN);
    let field = Field {
        caret: Some(((120, 30), (2, 10))),
        ..Field::default()
    };
    use_field(&mut harness, client, field);
    harness.show();
    assert_eq!(corner(&mut harness), Some((260, 40)));
    harness[first].destroy(other);
    obey(&mut harness, (client, window));
    harness.show();
    assert_eq!(corner(&mut harness), Some((120, 40)));
}

#[test]
fn a_program_that_is_its_own_input_method_can_crash() {
    let mut harness = start("own");
    let client = harness.connect();
    harness[client].become_method();
    let window = harness[client].open_window();
    harness[client].add_fields();
    obey(&mut harness, (client, window));
    use_field(&mut harness, client, Field::default());
    assert!(harness[client].has_field_focus());
    harness[client].crash();
    harness.settle();
    let (other, _) = open(&mut harness);
    harness.tap(&[A]);
    assert_eq!(harness[other].take_typed(), "a");
}
