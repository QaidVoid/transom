//! What Transom itself shows above the windows.

use std::{fs, path::Path, time::Duration};

use transom_config::{Config, Invalid, load};
use transom_test::{
    ClientId, Harness, KeyEvent, Picture, Place, PointerEvent, Scroll, ScrollAxis, VirtualOutput,
    Window, keymap_of,
};

const ESCAPE: u32 = 1;
const TAB: u32 = 15;
const Q: u32 = 16;
const W: u32 = 17;
const ENTER: u32 = 28;
const A: u32 = 30;
const L: u32 = 38;
const SUPER: u32 = 125;
const LEFT: u32 = 0x110;

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 1280,
    height: 720,
    scale: 1.0,
    refresh: 60_000,
};

const CENTER: (f64, f64) = (640.0, 360.0);

const RED: [u8; 4] = [255, 0, 0, 255];

/// The color of the backgrounds of all views.
const LEAD: [u8; 4] = [22, 27, 42, 255];

/// The color of the line around the question.
const LINE: [u8; 4] = [50, 59, 86, 255];

const BINDS: &str = "
binds.\"Mod+L\" = show_binds()
binds.\"Mod+Q\" = quit()
binds.\"Mod+W\" = spawn([\"started\"])
layout { usual = monocle, border = 0, gaps { inner = 0, outer = 0 } }
";

fn read(name: &str, text: &str) -> Result<Config, Invalid> {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("ui-{name}.stav"));
    fs::write(&path, text).expect("the directory for tests can be written");
    load(&path)
}

fn valid(name: &str, text: &str) -> Config {
    read(name, text).unwrap_or_else(|error| panic!("{error}"))
}

fn mistake(name: &str) -> Invalid {
    read(name, "binds.\"Mod+Q\" = close_windw").expect_err("this has a mistake")
}

/// An output with a red window on all of it, which has the keyboard.
fn desk(output: VirtualOutput, config: &Config) -> (Harness, ClientId, Window) {
    let mut harness = Harness::new(output);
    harness.configure(config);
    let client = harness.connect();
    let window = harness[client].open_window();
    harness.settle();
    let size = harness[client].configure(window).expect("it is configured");
    harness[client].acknowledge(window);
    harness[client].draw(window, size.width, size.height, [255, 0, 0]);
    harness.show();
    assert_eq!(harness[client].keyboard_focus(), Some(Place::Main(window)));
    harness[client].take_typed();
    (harness, client, window)
}

/// Whether nothing is seen but the window.
fn is_plain(harness: &mut Harness) -> bool {
    let picture = harness.picture();
    let (width, height) = picture.size();
    (0..height).all(|y| (0..width).all(|x| picture.pixel(x, y) == RED))
}

fn is_same(a: &Picture, b: &Picture) -> bool {
    let (width, height) = a.size();
    a.size() == b.size() && (0..height).all(|y| (0..width).all(|x| a.pixel(x, y) == b.pixel(x, y)))
}

fn is_button(event: &PointerEvent) -> bool {
    matches!(event, PointerEvent::Pressed(_) | PointerEvent::Released(_))
}

fn click(harness: &mut Harness, (x, y): (f64, f64)) {
    harness.point(x, y);
    harness.press_button(LEFT);
    harness.release_button(LEFT);
}

#[test]
fn a_mistake_is_shown_until_it_is_corrected_and_the_window_keeps_the_keyboard() {
    let (mut harness, client, _) = desk(OUTPUT, &valid("corrected", BINDS));
    let error = mistake("corrected-bad");
    harness.show_mistakes(Some(&error));
    assert!(!is_plain(&mut harness));
    harness.tap(&[A]);
    assert_eq!(harness[client].take_typed(), "a");
    assert!(!is_plain(&mut harness));
    harness.show_mistakes(None);
    assert!(is_plain(&mut harness));
}

#[test]
fn a_click_on_a_mistake_takes_it_away_and_reaches_no_window() {
    let (mut harness, client, _) = desk(OUTPUT, &valid("clicked", BINDS));
    harness.point(CENTER.0, 60.0);
    let plain = harness.picture();
    harness.show_mistakes(Some(&mistake("clicked-bad")));
    harness.show();
    assert_eq!(harness[client].pointer(), None);
    harness[client].take_pointer_events();
    click(&mut harness, (CENTER.0, 60.0));
    assert!(
        harness[client]
            .take_pointer_events()
            .iter()
            .all(|event| !is_button(event))
    );
    assert!(is_same(&plain, &harness.picture()));
    click(&mut harness, (CENTER.0, 60.0));
    assert!(harness[client].take_pointer_events().iter().any(is_button));
}

#[test]
fn mistakes_can_be_left_to_the_log() {
    let text = format!("{BINDS}\nnotices.mistakes = false");
    let (mut harness, ..) = desk(OUTPUT, &valid("log", &text));
    harness.show_mistakes(Some(&mistake("log-bad")));
    assert!(is_plain(&mut harness));
}

#[test]
fn the_list_shows_the_binds_in_use_after_they_changed() {
    let before = valid("list-before", BINDS);
    let after = valid(
        "list-after",
        &format!("{BINDS}\nbinds.\"Mod+A\" = close_window"),
    );
    let list = |harness: &mut Harness| {
        harness.tap(&[SUPER, L]);
        harness.picture()
    };
    let (mut harness, ..) = desk(OUTPUT, &before);
    let old = list(&mut harness);
    harness.configure(&after);
    let changed = harness.picture();
    let (mut fresh, ..) = desk(OUTPUT, &after);
    assert!(!is_same(&old, &changed));
    assert!(is_same(&changed, &list(&mut fresh)));
}

#[test]
fn any_key_hides_the_list_and_only_binds_still_work() {
    let (mut harness, client, _) = desk(OUTPUT, &valid("hide", BINDS));
    for keys in [&[A][..], &[ESCAPE], &[SUPER, L], &[SUPER, W]] {
        harness.tap(&[SUPER, L]);
        assert!(!is_plain(&mut harness), "{keys:?}");
        harness.tap(keys);
        assert!(is_plain(&mut harness), "{keys:?}");
    }
    assert_eq!(harness[client].take_typed(), "");
    assert_eq!(harness.take_starts().len(), 1);
    harness.tap(&[A]);
    assert_eq!(harness[client].take_typed(), "a");
}

#[test]
fn a_long_list_can_be_scrolled() {
    let mut text = BINDS.to_owned();
    for number in 1..=120 {
        text += &format!(
            "binds.\"code:{}\" = show_workspace(number({number}))\n",
            number + 200
        );
    }
    let (mut harness, ..) = desk(OUTPUT, &valid("long", &text));
    harness.tap(&[SUPER, L]);
    harness.point(CENTER.0, CENTER.1);
    let before = harness.picture();
    harness.scroll(Scroll {
        y: ScrollAxis {
            distance: 60.0,
            turned: 120,
            ..ScrollAxis::default()
        },
        ..Scroll::default()
    });
    assert!(!is_same(&before, &harness.picture()));
}

#[test]
fn the_session_ends_only_when_the_question_is_confirmed() {
    let (mut harness, client, _) = desk(OUTPUT, &valid("quit", BINDS));
    let question = |harness: &mut Harness| {
        harness.tap(&[SUPER, Q]);
        assert!(!is_plain(harness));
    };
    question(&mut harness);
    harness.tap(&[A]);
    harness.tap(&[SUPER, W]);
    harness.tap(&[ESCAPE]);
    assert!(is_plain(&mut harness));
    question(&mut harness);
    harness.tap(&[TAB]);
    harness.tap(&[ENTER]);
    assert!(is_plain(&mut harness), "the other choice is to stay");
    assert!(!harness.is_over());
    assert_eq!(harness[client].take_typed(), "");
    assert!(harness.take_starts().is_empty());
    question(&mut harness);
    harness.tap(&[ENTER]);
    assert!(harness.is_over());
}

#[test]
fn a_session_can_end_without_a_question() {
    let text = "binds.\"Mod+Q\" = quit(ask = false)";
    let (mut harness, ..) = desk(OUTPUT, &valid("at-once", text));
    harness.tap(&[SUPER, Q]);
    assert!(harness.is_over());
}

#[test]
fn a_question_leaves_no_window_the_pointer_and_no_key_pressed() {
    let (mut harness, client, _) = desk(OUTPUT, &valid("held", BINDS));
    harness.point(10.0, 10.0);
    assert!(harness[client].pointer().is_some());
    harness.press(A);
    harness.tap(&[SUPER, Q]);
    harness.show();
    assert_eq!(harness[client].pointer(), None);
    harness[client].take_pointer_events();
    click(&mut harness, (10.0, 10.0));
    assert!(harness[client].take_pointer_events().is_empty());
    harness[client].take_key_events();
    harness.release(A);
    assert_eq!(harness[client].take_key_events(), [KeyEvent::Released(A)]);
    harness.press(L);
    harness.release(L);
    harness.press(L);
    harness.tap(&[ESCAPE]);
    harness.release(L);
    assert_eq!(harness[client].take_key_events(), []);
    assert!(harness[client].pointer().is_some());
}

#[test]
fn a_virtual_keyboard_answers_the_question_and_types_into_no_window() {
    let (mut harness, client, _) = desk(OUTPUT, &valid("virtual", BINDS));
    let keyboard = harness[client].add_keyboard();
    harness[client].send_keymap(keyboard, &keymap_of("ab"), None);
    harness.settle();
    harness.tap(&[SUPER, Q]);
    harness[client].send_key(keyboard, 1, true);
    harness[client].send_key(keyboard, 1, false);
    harness.settle();
    assert_eq!(harness[client].take_typed(), "");
    assert!(!is_plain(&mut harness));
}

/// Scales with which most logical pixels do not end where a physical one does.
const SCALES: [f64; 4] = [1.0, 1.25, 1.5, 1.75];

fn scaled(scale: f64) -> VirtualOutput {
    VirtualOutput {
        width: (1280.0 * scale) as u16,
        height: (720.0 * scale) as u16,
        scale,
        ..OUTPUT
    }
}

#[test]
fn a_view_that_changes_looks_as_if_it_was_drawn_from_nothing() {
    for scale in SCALES {
        let (mut harness, ..) = desk(scaled(scale), &valid("damage", BINDS));
        let output = harness.first_output();
        harness.tap(&[SUPER, Q]);
        for x in [480.0, 485.0, 490.0, 495.0] {
            harness.point(x, 400.0);
            harness.show();
        }
        let before = harness.counts(output).pixels;
        for x in (500..=820).step_by(20) {
            harness.point(f64::from(x), 400.0);
            harness.show();
            let full = harness.full_redraw(output);
            assert!(is_same(&harness.visible(output), &full), "{scale} {x}");
        }
        let drawn = harness.counts(output).pixels - before;
        let all = (1280.0 * 720.0 * scale * scale) as u64;
        assert!(drawn < all / 4, "{drawn} of {all} pixels at {scale}");
    }
}

#[test]
fn straight_lines_of_a_view_are_sharp_at_every_scale() {
    for scale in SCALES {
        let (mut harness, ..) = desk(scaled(scale), &valid("sharp", BINDS));
        harness.tap(&[SUPER, Q]);
        let picture = harness.picture();
        let (width, height) = picture.size();
        let (x, y) = (width / 2, height / 2);
        let top = (0..height).find(|y| picture.pixel(x, *y) == LEAD);
        let left = (0..width).find(|x| picture.pixel(*x, y) == LEAD);
        let (top, left) = top.zip(left).expect("the view is there");
        for step in 1..=scale.round() as usize {
            assert_eq!(picture.pixel(x, top - step), LINE, "{scale} {step}");
            assert_eq!(picture.pixel(left - step, y), LINE, "{scale} {step}");
        }
    }
}

#[test]
fn a_view_follows_when_its_output_goes_away() {
    let mut harness = Harness::new(OUTPUT);
    let other = harness.add_output(VirtualOutput {
        position: (1280, 0),
        ..OUTPUT
    });
    let first = harness.first_output();
    harness.show_mistakes(Some(&mistake("unplugged-bad")));
    harness.show();
    let shows = |harness: &mut Harness, output| {
        let picture = harness.visible(output);
        picture.pixel(640, 36) == LEAD
    };
    assert!(shows(&mut harness, first) && !shows(&mut harness, other));
    harness.remove_output(first);
    harness.show();
    assert!(shows(&mut harness, other));
}

#[test]
fn nothing_wakes_up_for_a_view_that_does_not_move() {
    let (mut harness, ..) = desk(OUTPUT, &valid("rest", BINDS));
    let output = harness.first_output();
    harness.tap(&[SUPER, L]);
    harness.show();
    let before = harness.counts(output);
    harness.advance(Duration::from_secs(60));
    assert_eq!(harness.counts(output), before);
}
