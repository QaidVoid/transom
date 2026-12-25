//! Programs that type and move the pointer instead of the user.

use std::{fs, path::Path, time::Duration};

use arbtest::arbitrary::{Result, Unstructured};
use transom_core::{Action, WindowRef};
use transom_test::{
    ClientId, Harness, KeyEvent, KeyModifiers, Place, VirtualKeyboard, VirtualOutput, Window,
    keymap_of,
};

const LEFT: u32 = 0x110;
const ONE: u32 = 2;
const TWO: u32 = 3;
const A: u32 = 30;
const SHIFT: u32 = 42;
const Y: u32 = 21;
const K: u32 = 37;
const CAPS: u32 = 58;
const SUPER: u32 = 125;

/// The bit of Shift in the modifiers of every keymap here.
const SHIFT_BIT: u32 = 1;

/// The bit of Caps Lock.
const CAPS_BIT: u32 = 2;

const NOTHING: KeyModifiers = KeyModifiers {
    held: 0,
    locked: 0,
    layout: 0,
};

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 300,
    height: 200,
    scale: 1.0,
    refresh: 60_000,
};

/// Windows share the output from left to right, without any space between them.
fn start(name: &str) -> Harness {
    let mut harness = Harness::new(OUTPUT);
    configure(&mut harness, name, "\"us\", \"us(dvorak)\"");
    harness
}

fn configure(harness: &mut Harness, name: &str, layouts: &str) {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("virtual-{name}.stav"));
    let text = "layout { usual = tile, border = 0, gaps { inner = 0, outer = 0 }, \
                tile { share = 0.5 } }\nbinds.\"Mod+A\" = spawn([\"a\"])\n\
                binds.\"Mod+ScrollDown\" = spawn([\"wheel\"])\n\
                binds.\"Mod+K\" = use_keyboard_layout(next)\n";
    let text = format!("{text}keyboard {{ layouts = [{layouts}] }}\n");
    fs::write(&path, text).expect("the directory for tests can be written");
    let config = transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"));
    harness.configure(&config);
}

fn obey(harness: &mut Harness, (client, window): (ClientId, Window)) {
    harness.settle();
    let size = harness[client].configure(window).expect("it is configured");
    harness[client].acknowledge(window);
    harness[client].draw(window, size.width, size.height, [255, 0, 0]);
    harness.settle();
}

fn open(harness: &mut Harness) -> (ClientId, Window) {
    let client = harness.connect();
    let window = harness[client].open_window();
    obey(harness, (client, window));
    (client, window)
}

/// A window with the keyboard, and a program that types into it.
fn typing(name: &str, letters: &str) -> (Harness, ClientId, (ClientId, VirtualKeyboard)) {
    let mut harness = start(name);
    let (client, _) = open(&mut harness);
    let robot = harness.connect();
    let keyboard = harness[robot].add_keyboard();
    harness[robot].send_keymap(keyboard, &keymap_of(letters), None);
    harness.settle();
    harness[client].take_key_events();
    (harness, client, (robot, keyboard))
}

fn send(
    harness: &mut Harness,
    (robot, keyboard): (ClientId, VirtualKeyboard),
    code: u32,
    is_pressed: bool,
) {
    harness[robot].send_key(keyboard, code, is_pressed);
    harness.settle();
}

fn tap(harness: &mut Harness, keyboard: (ClientId, VirtualKeyboard), codes: &[u32]) {
    for code in codes {
        send(harness, keyboard, *code, true);
    }
    for code in codes.iter().rev() {
        send(harness, keyboard, *code, false);
    }
}

/// A keyboard with the keymap of the user.
fn same_keyboard(
    harness: &mut Harness,
    client: ClientId,
    robot: ClientId,
) -> (ClientId, VirtualKeyboard) {
    let keymap = harness[client].keymap().0.to_owned();
    let keyboard = harness[robot].add_keyboard();
    harness[robot].send_keymap(keyboard, &keymap, None);
    harness.settle();
    (robot, keyboard)
}

#[test]
fn a_program_and_the_user_type_with_keymaps_of_their_own() {
    let (mut harness, client, robot) = typing("both", "żó");
    harness.tap(&[A]);
    tap(&mut harness, robot, &[1]);
    harness.tap(&[SHIFT, A]);
    tap(&mut harness, robot, &[2]);
    tap(&mut harness, robot, &[1]);
    harness.tap(&[ONE]);
    assert_eq!(harness[client].take_typed(), "ażAóż1");
}

#[test]
fn a_program_with_the_keymap_of_the_user_makes_no_client_read_another() {
    let (mut harness, client, (robot, _)) = typing("same", "x");
    let keyboard = same_keyboard(&mut harness, client, robot);
    let before = harness[client].keymap().1;
    tap(&mut harness, keyboard, &[SHIFT, A]);
    harness.tap(&[A]);
    assert_eq!(harness[client].take_typed(), "Aa");
    assert_eq!(harness[client].keymap().1, before);
}

#[test]
fn modifiers_that_the_user_holds_do_not_change_what_a_program_types() {
    let (mut harness, client, robot) = typing("modifiers", "ab");
    harness.press(SHIFT);
    tap(&mut harness, robot, &[1]);
    harness.press(ONE);
    harness.release(ONE);
    harness.release(SHIFT);
    assert_eq!(harness[client].take_typed(), "a!");
    assert_eq!(harness[client].modifiers(), NOTHING);
}

#[test]
fn a_key_that_two_hold_belongs_to_the_last_one() {
    let (mut harness, client, robot) = typing("shared", "ab");
    for is_user_first in [true, false] {
        for by_user in [is_user_first, !is_user_first] {
            match by_user {
                true => harness.press(ONE),
                false => send(&mut harness, robot, ONE, true),
            }
        }
        let expected = [
            KeyEvent::Pressed(ONE),
            KeyEvent::Released(ONE),
            KeyEvent::Pressed(ONE),
        ];
        assert_eq!(harness[client].take_key_events(), expected);
        for by_user in [is_user_first, !is_user_first] {
            assert!(harness[client].held_keys().contains(&ONE));
            match by_user {
                true => harness.release(ONE),
                false => send(&mut harness, robot, ONE, false),
            }
        }
        assert_eq!(harness[client].take_key_events(), [KeyEvent::Released(ONE)]);
    }
}

#[test]
fn a_keyboard_that_goes_away_leaves_no_key_and_no_modifier() {
    for says_modifiers in [false, true] {
        let (mut harness, client, (robot, _)) = typing("gone", "x");
        let (_, keyboard) = same_keyboard(&mut harness, client, robot);
        send(&mut harness, (robot, keyboard), SHIFT, true);
        if says_modifiers {
            let held = KeyModifiers {
                held: SHIFT_BIT,
                ..NOTHING
            };
            harness[robot].send_modifiers(keyboard, held);
        }
        send(&mut harness, (robot, keyboard), A, true);
        assert_eq!(harness[client].take_typed(), "A");
        harness[robot].remove_keyboard(keyboard);
        harness.settle();
        assert!(harness[client].held_keys().is_empty());
        assert_eq!(harness[client].modifiers(), NOTHING);
        harness.tap(&[A]);
        assert_eq!(harness[client].take_typed(), "a");
    }
}

#[test]
fn a_program_that_names_its_modifiers_is_believed_whatever_its_keys_do() {
    let (mut harness, client, (robot, _)) = typing("named", "x");
    let (_, keyboard) = same_keyboard(&mut harness, client, robot);
    let locked = KeyModifiers {
        locked: CAPS_BIT,
        ..NOTHING
    };
    harness[robot].send_modifiers(keyboard, locked);
    harness.settle();
    assert_eq!(harness[client].modifiers(), locked);
    tap(&mut harness, (robot, keyboard), &[CAPS]);
    tap(&mut harness, (robot, keyboard), &[A]);
    assert_eq!(harness[client].take_typed(), "A");
}

#[test]
fn a_key_that_a_program_presses_twice_goes_up_once() {
    let (mut harness, client, (robot, _)) = typing("twice", "x");
    let keyboard = same_keyboard(&mut harness, client, robot);
    for is_pressed in [true, true, false] {
        send(&mut harness, keyboard, SHIFT, is_pressed);
    }
    tap(&mut harness, keyboard, &[A]);
    assert_eq!(harness[client].take_typed(), "a");
}

#[test]
fn a_click_of_the_user_has_the_modifiers_of_the_user() {
    let (mut harness, client, robot) = typing("click", "ab");
    harness.show();
    harness.point(100.0, 100.0);
    harness.press(SHIFT);
    tap(&mut harness, robot, &[1]);
    assert_eq!(harness[client].modifiers(), NOTHING);
    harness.press_button(LEFT);
    assert_eq!(harness[client].modifiers().held, SHIFT_BIT);
}

#[test]
fn a_window_follows_the_layout_of_the_user_after_a_program_typed() {
    let (mut harness, client, robot) = typing("layout", "ab");
    harness.press(SUPER);
    tap(&mut harness, robot, &[1]);
    harness.press(K);
    assert_eq!(harness[client].modifiers().layout, 1);
    harness.release(K);
    harness.release(SUPER);
    harness.tap(&[SHIFT, K]);
    assert_eq!(harness[client].take_typed(), "aT");
}

#[test]
fn a_program_keeps_its_letters_when_the_user_changes_the_layout() {
    let (mut harness, client, (robot, _)) = typing("letters", "x");
    let keyboard = same_keyboard(&mut harness, client, robot);
    harness.press(SUPER);
    tap(&mut harness, keyboard, &[K]);
    harness.tap(&[K]);
    tap(&mut harness, keyboard, &[K]);
    assert_eq!(harness[client].take_typed(), "kk");
}

#[test]
fn a_program_and_the_user_type_on_after_a_reload() {
    let (mut harness, client, robot) = typing("reload", "ab");
    tap(&mut harness, robot, &[1]);
    configure(&mut harness, "reload", "\"de\"");
    tap(&mut harness, robot, &[2]);
    harness.tap(&[Y]);
    assert_eq!(harness[client].take_typed(), "abz");
}

#[test]
fn a_new_window_does_not_take_what_a_program_types_for_another() {
    let (mut harness, client, robot) = typing("focus", "ab");
    let slow = harness.connect();
    tap(&mut harness, robot, &[1]);
    let window = harness[slow].open_window();
    obey(&mut harness, (slow, window));
    assert!(harness[client].keyboard_focus().is_some());
}

#[test]
fn a_new_keymap_lets_go_of_the_keys_of_the_old_one() {
    let (mut harness, client, (robot, keyboard)) = typing("again", "ab");
    send(&mut harness, (robot, keyboard), 1, true);
    harness[robot].send_keymap(keyboard, &keymap_of("xy"), None);
    harness.settle();
    assert!(harness[client].held_keys().is_empty());
    tap(&mut harness, (robot, keyboard), &[1]);
    assert_eq!(harness[client].take_typed(), "ax");
}

#[test]
fn a_program_can_use_the_binds() {
    let (mut harness, client, (robot, _)) = typing("binds", "x");
    let keyboard = same_keyboard(&mut harness, client, robot);
    tap(&mut harness, keyboard, &[SUPER, A]);
    assert_eq!(harness.take_starts().len(), 1);
    assert_eq!(harness[client].take_typed(), "");
    assert!(harness[client].held_keys().is_empty());

    harness.press(SUPER);
    tap(&mut harness, keyboard, &[A]);
    harness.release(SUPER);
    assert_eq!(harness.take_starts().len(), 0);
    assert_eq!(harness[client].take_typed(), "a");

    let pointer = harness[robot].add_pointer(None);
    harness[robot].send_steps(pointer, 1);
    send(&mut harness, keyboard, SUPER, true);
    harness[robot].send_steps(pointer, 1);
    harness.settle();
    assert_eq!(harness.take_starts().len(), 1);
}

#[test]
fn the_next_window_understands_the_user_after_a_program_typed_into_the_last() {
    let (mut harness, first, robot) = typing("next", "ab");
    let (second, _) = open(&mut harness);
    harness.act(Action::FocusWindow(WindowRef::Last));
    send(&mut harness, robot, 1, true);
    harness.act(Action::FocusWindow(WindowRef::Last));
    send(&mut harness, robot, 1, false);
    harness.tap(&[A]);
    tap(&mut harness, robot, &[2]);
    harness.act(Action::FocusWindow(WindowRef::Last));
    harness.tap(&[TWO]);
    assert_eq!(harness[first].take_typed(), "a2");
    assert_eq!(harness[second].take_typed(), "ab");
}

#[test]
fn a_keymap_that_cannot_be_read_stops_only_the_program_that_sent_it() {
    let mut harness = start("broken");
    let (client, _) = open(&mut harness);
    let robot = harness.connect();
    let good = keymap_of("ab");
    let wrong = [
        ("nonsense", None),
        (good.as_str(), Some(1 << 28)),
        (good.as_str(), Some(1 << 18)),
        (good.as_str(), Some(0)),
    ];
    for (text, size) in wrong {
        let keyboard = harness[robot].add_keyboard();
        harness[robot].send_keymap(keyboard, text, size);
        harness[robot].remove_keyboard(keyboard);
        harness.settle();
    }
    let keyboard = harness[robot].add_keyboard();
    harness[robot].send_keymap(keyboard, &good, None);
    tap(&mut harness, (robot, keyboard), &[1, u32::MAX, 100_000, 2]);
    assert_eq!(harness[client].take_typed(), "ab");
}

#[test]
fn a_pointer_of_a_program_moves_on_the_output_that_it_chose() {
    let mut harness = start("outputs");
    harness.add_output(VirtualOutput {
        position: (300, 0),
        ..OUTPUT
    });
    let (client, _) = open(&mut harness);
    let robot = harness.connect();
    harness.show();
    for (output, width, expected) in [
        (Some(0), 100, Some((78.0, 102.0))),
        (Some(1), 100, None),
        (None, 200, Some((78.0, 102.0))),
    ] {
        let pointer = harness[robot].add_pointer(output);
        harness[robot].send_place(pointer, (25, 50), (width, 100));
        harness[robot].send_motion(pointer, (3.0, 2.0));
        harness.settle();
        let place = harness[client].pointer().map(|(_, place)| place);
        assert_eq!(place, expected);
    }
}

#[test]
fn a_pointer_that_goes_away_leaves_no_button() {
    let (mut harness, client, (robot, _)) = typing("buttons", "x");
    harness.show();
    harness.point(100.0, 100.0);
    let pointer = harness[robot].add_pointer(None);
    harness[robot].send_button(pointer, LEFT, true);
    harness.settle();
    assert!(harness[client].held_buttons().contains(&LEFT));
    harness[robot].remove_pointer(pointer);
    harness.settle();
    assert!(harness[client].held_buttons().is_empty());
}

#[test]
fn a_program_does_not_let_go_of_a_button_that_the_user_holds() {
    let (mut harness, client, (robot, _)) = typing("holds", "x");
    harness.show();
    harness.point(100.0, 100.0);
    let pointer = harness[robot].add_pointer(None);
    harness.press_button(LEFT);
    harness[robot].send_button(pointer, LEFT, true);
    harness[robot].send_button(pointer, LEFT, false);
    harness.settle();
    assert!(harness[client].held_buttons().contains(&LEFT));
    harness.release_button(LEFT);
    assert!(harness[client].held_buttons().is_empty());
}

/// Lets the user and programs type at the same time while windows come and go.
fn disorder(harness: &mut Harness, input: &mut Unstructured<'_>) -> Result<()> {
    let mut windows = vec![open(harness), open(harness)];
    let robot = harness.connect();
    let maps = [
        keymap_of("abc"),
        harness[windows[0].0].keymap().0.to_owned(),
    ];
    let mut keyboards = Vec::new();
    for map in &maps {
        let keyboard = harness[robot].add_keyboard();
        harness[robot].send_keymap(keyboard, map, None);
        keyboards.push(keyboard);
    }
    let codes = [1, ONE, TWO, A, SHIFT, SUPER];
    let mut held = Vec::new();
    for _ in 0..input.int_in_range(1..=60)? {
        let code = *input.choose(&codes)?;
        let index = input.choose_index(2)?;
        match input.int_in_range(0..=11)? {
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
            4..=7 => {
                let is_pressed = input.arbitrary()?;
                harness[robot].send_key(keyboards[index], code, is_pressed);
            }
            8 => harness[robot].send_modifiers(
                keyboards[index],
                KeyModifiers {
                    held: input.int_in_range(0..=1)?,
                    ..NOTHING
                },
            ),
            9 => {
                harness[robot].remove_keyboard(keyboards[index]);
                keyboards[index] = harness[robot].add_keyboard();
                harness[robot].send_keymap(keyboards[index], &maps[index], None);
            }
            10 => harness.act(Action::FocusWindow(WindowRef::Last)),
            _ => {
                let (client, window) = windows.remove(index);
                harness[client].destroy(window);
                harness.settle();
                windows.push(open(harness));
            }
        }
        if input.ratio(1, 2)? {
            harness.settle();
        }
        harness.advance(Duration::from_millis(1));
    }
    for keyboard in keyboards {
        harness[robot].remove_keyboard(keyboard);
    }
    for code in held {
        harness.release(code);
    }
    harness.settle();
    harness.take_starts();
    let (client, _) = *windows
        .iter()
        .find(|(client, _)| harness[*client].keyboard_focus().is_some())
        .expect("one window has the keyboard");
    assert!(harness[client].held_keys().is_empty());
    assert_eq!(harness[client].modifiers(), NOTHING);
    harness[client].take_typed();
    harness.tap(&[A]);
    assert_eq!(harness[client].take_typed(), "a");
    let place = harness[client].keyboard_focus();
    assert!(matches!(place, Some(Place::Main(_))));
    Ok(())
}

#[test]
fn no_order_of_keys_from_users_and_programs_leaves_one_behind() {
    arbtest::arbtest(|input| disorder(&mut start("random"), input))
        .size_min(1 << 9)
        .size_max(1 << 11)
        .budget_ms(3_000);
}

#[test]
fn a_program_that_types_into_its_own_windows_can_crash() {
    let mut harness = start("itself");
    let robot = harness.connect();
    let first = harness[robot].open_window();
    obey(&mut harness, (robot, first));
    let keyboard = harness[robot].add_keyboard();
    harness[robot].send_keymap(keyboard, &keymap_of("a"), None);
    let second = harness[robot].open_window();
    obey(&mut harness, (robot, second));
    harness[robot].renew_keyboard();
    harness.settle();
    harness.act(Action::FocusWindow(WindowRef::Last));
    assert_eq!(harness[robot].keyboard_focus(), Some(Place::Main(first)));
    send(&mut harness, (robot, keyboard), ONE, true);
    harness[robot].crash();
    harness.settle();
    let (client, _) = open(&mut harness);
    harness.tap(&[A]);
    assert_eq!(harness[client].take_typed(), "a");
}
