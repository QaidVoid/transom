//! Where keys go: to binds, or to the window with the keyboard.

use std::{collections::BTreeSet, fs, path::Path, time::Duration};

use arbtest::arbitrary::{Result, Unstructured};
use transom::headless::Headless;
use transom_config::{Config, Start};
use transom_test::{ClientId, Device, Harness, KeyEvent, Place, VirtualOutput, Window};

const ESCAPE: u32 = 1;
const Q: u32 = 16;
const CTRL: u32 = 29;
const A: u32 = 30;
const H: u32 = 35;
const K: u32 = 37;
const L: u32 = 38;
const SHIFT: u32 = 42;
const X: u32 = 45;
const C: u32 = 46;
const ALT: u32 = 56;
const CAPS: u32 = 58;
const F2: u32 = 60;
const NUM_LOCK: u32 = 69;
const KEYPAD_ONE: u32 = 79;
const SUPER: u32 = 125;

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 80,
    height: 40,
    scale: 1.0,
    refresh: 100_000,
};

/// Two layouts in which most letters lie on other keys.
const TWO_LAYOUTS: &str = r#"
keyboard {
  layouts = ["us", "us(dvorak)"]
  options = ["compose:ralt", "ctrl:nocaps"]
}
binds."Mod+K" = use_keyboard_layout(next)
binds."Mod+Q" = spawn(["quit"])
"#;

fn millis(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

/// Uses a configuration that is written like the one of a user. `name` tells
/// its file from those of other tests.
fn configure(harness: &mut Harness, name: &str, text: &str) {
    harness.configure(&load(name, text));
}

fn load(name: &str, text: &str) -> Config {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("keyboard-{name}.stav"));
    fs::write(&path, text).expect("the directory for tests can be written");
    transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"))
}

fn configured(name: &str, text: &str) -> Harness {
    let mut harness = Harness::new(OUTPUT);
    configure(&mut harness, name, text);
    harness
}

fn open(harness: &mut Harness, client: ClientId) -> Window {
    let window = harness[client].open_window();
    harness.settle();
    harness[client].acknowledge(window);
    harness[client].draw(window, 20, 20, [255, 0, 0]);
    harness.settle();
    window
}

/// A client with a window that has the keyboard.
fn listener(harness: &mut Harness) -> (ClientId, Window) {
    let client = harness.connect();
    let window = open(harness, client);
    assert_eq!(harness[client].keyboard_focus(), Some(Place::Main(window)));
    harness[client].take_key_events();
    (client, window)
}

fn started(harness: &mut Harness) -> usize {
    harness.take_starts().len()
}

#[test]
fn every_layout_types_its_own_letters() {
    let mut harness = configured("letters", TWO_LAYOUTS);
    let (client, _) = listener(&mut harness);
    harness.tap(&[X]);
    harness.tap(&[SHIFT, X]);
    harness.tap(&[SUPER, K]);
    harness.tap(&[X]);
    harness.tap(&[SHIFT, X]);
    harness.tap(&[SUPER, H]);
    assert_eq!(harness[client].take_typed(), "xXqQd");
}

#[test]
fn a_bind_follows_the_letters_of_a_latin_layout() {
    let mut harness = configured("latin", TWO_LAYOUTS);
    harness.tap(&[SUPER, K]);
    harness.tap(&[SUPER, Q]);
    assert_eq!(started(&mut harness), 0);
    harness.tap(&[SUPER, X]);
    assert_eq!(started(&mut harness), 1);
}

#[test]
fn a_bind_works_while_a_layout_without_latin_letters_is_active() {
    let text = r#"
    keyboard.layouts = ["ru", "us(dvorak)"]
    binds."Mod+Q" = spawn(["quit"])
    "#;
    let mut harness = configured("cyrillic", text);
    harness.tap(&[SUPER, X]);
    assert_eq!(started(&mut harness), 1);
    harness.tap(&[SUPER, Q]);
    assert_eq!(started(&mut harness), 0);
}

#[test]
fn an_option_of_the_keymap_counts_for_binds_and_windows() {
    let text = format!("{TWO_LAYOUTS}\nbinds.\"Ctrl+Q\" = spawn([\"quit\"])");
    let mut harness = configured("caps", &text);
    let (client, _) = listener(&mut harness);
    harness.tap(&[CAPS, Q]);
    assert_eq!(started(&mut harness), 1);
    harness.press(CAPS);
    assert_eq!(harness[client].modifiers().held, 4);
}

#[test]
fn a_window_sees_nothing_of_a_key_that_a_bind_took() {
    let mut harness = configured("taken", TWO_LAYOUTS);
    let (client, _) = listener(&mut harness);
    harness.press(SUPER);
    harness.press(Q);
    harness.release(SUPER);
    harness.release(Q);
    let seen = [KeyEvent::Pressed(SUPER), KeyEvent::Released(SUPER)];
    assert_eq!(harness[client].take_key_events(), seen);
    let quit = Start::Command(vec!["quit".into()]);
    assert_eq!(harness.take_starts(), [quit]);
}

#[test]
fn a_window_sees_nothing_of_a_key_that_switches_the_terminal() {
    let mut harness = configured("terminal", "");
    let (client, _) = listener(&mut harness);
    harness.tap(&[CTRL, ALT, F2]);
    let seen = [
        KeyEvent::Pressed(CTRL),
        KeyEvent::Pressed(ALT),
        KeyEvent::Released(ALT),
        KeyEvent::Released(CTRL),
    ];
    assert_eq!(harness[client].take_key_events(), seen);
}

#[test]
fn a_held_bind_repeats_at_the_pace_of_the_keyboard() {
    let text = r#"
    keyboard { repeat_delay_ms = 300, repeat_rate = 50 }
    bind "Mod+Q" { run = [spawn(["again"])], repeat = true }
    "#;
    let mut harness = configured("repeat", text);
    let (client, _) = listener(&mut harness);
    assert_eq!(harness[client].repeat(), (50, 300));
    harness.press(SUPER);
    harness.press(Q);
    harness.advance(millis(299));
    assert_eq!(started(&mut harness), 1);
    harness.advance(millis(41));
    assert_eq!(started(&mut harness), 3);
    harness.release(Q);
    harness.advance(millis(500));
    assert_eq!(started(&mut harness), 0);
}

#[test]
fn a_chord_that_is_not_completed_sends_nothing() {
    let text = r#"
    chord_timeout_ms = 1000
    binds."Mod+K, Mod+C" = spawn(["chord"])
    "#;
    let mut harness = configured("chord", text);
    let (client, _) = listener(&mut harness);
    harness.press(SUPER);
    harness[client].take_key_events();
    let modifiers = harness[client].modifiers();
    harness.tap(&[K]);
    harness.tap(&[SHIFT]);
    assert_eq!(harness[client].modifiers(), modifiers);
    harness.tap(&[A]);
    assert_eq!(harness[client].take_key_events(), []);
    harness.tap(&[K]);
    harness.advance(millis(1001));
    assert_eq!(harness[client].take_key_events(), []);
    harness.tap(&[A]);
    let seen = [KeyEvent::Pressed(A), KeyEvent::Released(A)];
    assert_eq!(harness[client].take_key_events(), seen);
    assert_eq!(started(&mut harness), 0);
}

#[test]
fn a_modifier_pressed_during_a_chord_counts_after_it() {
    let text = r#"
    chord_timeout_ms = 1000
    binds."Mod+K, Mod+C" = spawn(["chord"])
    "#;
    let mut harness = configured("later", text);
    let (client, _) = listener(&mut harness);
    harness.tap(&[SUPER, K]);
    harness.press(SHIFT);
    assert_eq!(harness[client].modifiers().held, 0);
    harness.advance(millis(1001));
    assert_eq!(harness[client].modifiers().held, 1);
    harness.tap(&[A]);
    harness.release(SHIFT);
    assert_eq!(harness[client].modifiers().held, 0);
    assert_eq!(harness[client].take_typed(), "A");
}

#[test]
fn a_window_that_gets_the_keyboard_learns_which_modifiers_are_held() {
    let mut harness = configured(
        "focus",
        "binds.\"Mod+L\" = focus(right)\nlayout.usual = tile",
    );
    let (first, _) = listener(&mut harness);
    let (second, _) = listener(&mut harness);
    harness.tap(&[SUPER, H]);
    harness.act(transom_core::Action::FocusWindow(
        transom_core::WindowRef::Last,
    ));
    harness.press(SUPER);
    harness.press(L);
    assert_eq!(harness[first].keyboard_focus(), None);
    assert_eq!(harness[second].held_keys(), &BTreeSet::from([SUPER]));
    assert_eq!(harness[second].modifiers().held, 64);
    harness.release(SUPER);
    harness.release(L);
    assert_eq!(harness[second].modifiers().held, 0);
}

#[test]
fn a_window_that_disappears_gives_the_keyboard_to_the_next() {
    let mut harness = configured("closed", "");
    let (first, window) = listener(&mut harness);
    let (_, _) = listener(&mut harness);
    let (third, last) = listener(&mut harness);
    harness.press(A);
    harness[third].destroy(last);
    harness.settle();
    assert_eq!(harness[third].keyboard_focus(), None);
    let (crashed, _) = listener(&mut harness);
    harness[crashed].crash();
    harness.settle();
    harness.release(A);
    harness[first].destroy(window);
    harness.settle();
    assert_eq!(harness[first].keyboard_focus(), None);
}

#[test]
fn a_client_that_listens_late_hears_nothing_about_the_keys_of_binds() {
    let mut harness = configured("late", TWO_LAYOUTS);
    let (client, _) = listener(&mut harness);
    harness.press(SUPER);
    harness.press(Q);
    harness[client].renew_keyboard();
    harness.settle();
    assert_eq!(harness[client].held_keys(), &BTreeSet::from([SUPER]));
    harness.release(Q);
    harness.release(SUPER);
    assert_eq!(harness[client].held_keys(), &BTreeSet::new());
}

#[test]
fn a_reload_keeps_the_active_layout_and_the_locks() {
    let mut harness = configured("before", TWO_LAYOUTS);
    let (client, _) = listener(&mut harness);
    harness.tap(&[SUPER, K]);
    harness.tap(&[NUM_LOCK]);
    let three = "keyboard { layouts = [\"ru\", \"us\", \"us(dvorak)\"] }";
    configure(&mut harness, "after", three);
    harness[client].take_typed();
    harness.tap(&[X]);
    harness.tap(&[KEYPAD_ONE]);
    assert_eq!(harness[client].take_typed(), "q1");
    configure(&mut harness, "gone", "");
    harness.tap(&[X]);
    harness.tap(&[KEYPAD_ONE]);
    assert_eq!(harness[client].take_typed(), "x1");
}

#[test]
fn a_session_starts_with_the_first_layout() {
    let device = Device::software().expect("software GL is installed");
    let mut compositor = Headless::new(&device).expect("the compositor starts");
    let text = "keyboard.layouts = [\"us(dvorak)\", \"us\"]\nbinds.\"q\" = spawn([\"quit\"])";
    compositor.configure(&load("first", text), Duration::ZERO);
    compositor.key(X, true, Duration::ZERO);
    assert_eq!(compositor.take_starts().len(), 1);
}

#[test]
fn num_lock_is_on_at_the_start_when_the_user_wants_that() {
    let text = "keyboard.num_lock = true";
    let mut harness = configured("numbers", text);
    let (client, _) = listener(&mut harness);
    harness.tap(&[KEYPAD_ONE]);
    harness.tap(&[NUM_LOCK]);
    configure(&mut harness, "numbers", text);
    harness.tap(&[KEYPAD_ONE]);
    assert_eq!(harness[client].take_typed(), "1");
}

#[test]
fn a_reload_while_a_bind_is_held_leaves_no_key_behind() {
    let mut harness = configured("held", TWO_LAYOUTS);
    let (client, _) = listener(&mut harness);
    harness.press(SUPER);
    harness.press(Q);
    configure(&mut harness, "held", "keyboard.layouts = [\"us\", \"de\"]");
    assert_eq!(harness[client].modifiers().held, 64);
    harness.release(Q);
    harness.release(SUPER);
    assert_eq!(harness[client].held_keys(), &BTreeSet::new());
    assert_eq!(harness[client].modifiers().held, 0);
}

const WAY_OUT: &str = r#"
binds."Mod+Q" = spawn(["quit"])
binds."Mod+Escape" = toggle_inhibit
"#;

#[test]
fn a_window_can_have_all_keys_until_the_user_takes_them_back() {
    let mut harness = configured("inhibit", WAY_OUT);
    let (client, window) = listener(&mut harness);
    harness[client].want_all_keys(window, true);
    harness.tap(&[SUPER, Q]);
    assert!(harness[client].has_all_keys(window));
    assert_eq!(started(&mut harness), 0);
    assert!(
        harness[client]
            .take_key_events()
            .contains(&KeyEvent::Pressed(Q))
    );

    harness.tap(&[SUPER, ESCAPE]);
    assert!(!harness[client].has_all_keys(window));
    harness[client].want_all_keys(window, false);
    harness[client].want_all_keys(window, true);
    harness.tap(&[SUPER, Q]);
    assert_eq!(started(&mut harness), 1);

    harness.tap(&[SUPER, ESCAPE]);
    assert!(harness[client].has_all_keys(window));
    harness.tap(&[SUPER, Q]);
    assert_eq!(started(&mut harness), 0);
}

#[test]
fn a_window_does_not_get_all_keys_without_a_way_out() {
    let mut harness = configured("trap", TWO_LAYOUTS);
    let (client, window) = listener(&mut harness);
    harness[client].want_all_keys(window, true);
    harness.tap(&[SUPER, Q]);
    assert!(!harness[client].has_all_keys(window));
    assert_eq!(started(&mut harness), 1);
}

#[test]
fn only_the_focused_window_can_have_all_keys() {
    let mut harness = configured("other", WAY_OUT);
    let (client, window) = listener(&mut harness);
    harness[client].want_all_keys(window, true);
    listener(&mut harness);
    harness.tap(&[SUPER, Q]);
    assert_eq!(started(&mut harness), 1);
}

/// The bit of XKB for each modifier among the keys of the next test.
fn bits(held: &BTreeSet<u32>) -> u32 {
    let bits = [(SHIFT, 1), (CTRL, 4), (SUPER, 64)];
    let held = bits.into_iter().filter(|(key, _)| held.contains(key));
    held.map(|(_, bit)| bit).sum()
}

const RANDOM: &str = r#"
chord_timeout_ms = 100
binds."Mod+H" = focus(left)
binds."Mod+L" = focus(right)
binds."Mod+K, Mod+C" = use_keyboard_layout(next)
binds."Mod+K, Shift+C" = focus(first)
binds."Mod+Escape" = toggle_inhibit
bind "Mod+Q" { run = [close_window, focus(left)] }
bind "Ctrl+A" { run = [] }
"#;

/// Lets keys, windows, reloads and clients come in any order. The clients
/// themselves panic when a key is pressed twice, or released without a press.
fn disorder(input: &mut Unstructured<'_>, configs: &[Config; 2]) -> Result<()> {
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&configs[0]);
    let clients = [harness.connect(), harness.connect()];
    let mut windows = vec![(clients[0], open(&mut harness, clients[0]))];
    let mut held = BTreeSet::new();
    for _ in 0..input.int_in_range(1..=60)? {
        match input.int_in_range(0..=19)? {
            0 if windows.len() < 4 => {
                let client = *input.choose(&clients)?;
                windows.push((client, open(&mut harness, client)));
            }
            1 if !windows.is_empty() => {
                let index = input.choose_index(windows.len())?;
                let (client, window) = windows.swap_remove(index);
                harness[client].destroy(window);
            }
            2 => harness[*input.choose(&clients)?].renew_keyboard(),
            3 => harness.configure(&configs[0]),
            4 => harness.configure(&configs[1]),
            5 if !windows.is_empty() => {
                let (client, window) = *input.choose(&windows)?;
                harness[client].want_all_keys(window, input.arbitrary()?);
            }
            6 | 7 => {
                harness.advance(millis(input.int_in_range(1..=700)?));
            }
            _ => {
                let key = *input.choose(&[SUPER, SHIFT, CTRL, A, C, H, K, L, Q, ESCAPE])?;
                if held.remove(&key) {
                    harness.release(key);
                } else {
                    held.insert(key);
                    harness.press(key);
                }
            }
        }
        harness.settle();
        let focused = clients.map(|client| harness[client].keyboard_focus());
        let owners = focused.iter().flatten().count();
        assert_eq!(owners, windows.len().min(1), "one window has the keyboard");
        for client in clients {
            let known = harness[client].held_keys();
            assert!(known.is_subset(&held), "{known:?} of {held:?}");
        }
    }
    harness.advance(millis(100));
    for _ in 0..2 {
        for client in clients {
            if harness[client].keyboard_focus().is_some() {
                assert_eq!(harness[client].modifiers().held, bits(&held));
            }
        }
        for key in std::mem::take(&mut held) {
            harness.release(key);
        }
        harness.advance(millis(100));
    }
    for client in clients {
        assert_eq!(harness[client].held_keys(), &BTreeSet::new());
    }
    Ok(())
}

#[test]
fn no_order_of_events_leaves_a_key_behind_in_a_window() {
    let one = format!("{RANDOM}\nkeyboard.layouts = [\"us\", \"ru\"]");
    let two = format!("{RANDOM}\nkeyboard.layouts = [\"ru\", \"us\", \"us(dvorak)\"]");
    let configs = [load("random-one", &one), load("random-two", &two)];
    arbtest::arbtest(|input| disorder(input, &configs)).budget_ms(3_000);
}
