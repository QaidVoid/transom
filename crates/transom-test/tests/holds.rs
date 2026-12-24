//! Programs that lock the pointer, keep it in a region or put it somewhere.

use std::{fs, path::Path};

use arbtest::arbitrary::{Result, Unstructured};
use transom_core::{Action, WindowRef};
use transom_test::{
    ClientId, Edges, Harness, Hold, HoldKind, KeyboardInteractivity, Layer, PanelWish, Place,
    PointerEvent, VirtualOutput, Window,
};

const LEFT: u32 = 0x110;
const ESCAPE: u32 = 1;
const SUPER: u32 = 125;

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 300,
    height: 200,
    scale: 1.0,
    refresh: 60_000,
};

/// Something small in the middle that lies above everything.
const NOTICE: PanelWish = PanelWish {
    layer: Layer::Overlay,
    size: (60, 60),
    edges: Edges::empty(),
    zone: 0,
    zone_edge: None,
    margins: [0; 4],
    keyboard: KeyboardInteractivity::OnDemand,
};

/// Windows share the output from left to right, without any space between them.
fn start(name: &str) -> Harness {
    start_with(name, "tile")
}

fn start_with(name: &str, layout: &str) -> Harness {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("holds-{name}.stav"));
    let rest = "border = 0, gaps { inner = 0, outer = 0 }, tile { share = 0.5 }";
    let binds = "binds.\"Mod+Escape\" = free_pointer";
    let text = format!("layout {{ usual = {layout}, {rest} }}\n{binds}\n");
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
    harness[client].draw(window, size.width, size.height, [255, 0, 0]);
    harness.settle();
}

fn open(harness: &mut Harness) -> (ClientId, Window) {
    let client = harness.connect();
    let window = harness[client].open_window();
    obey(harness, (client, window));
    harness[client].listen_to_mouse();
    (client, window)
}

/// Two windows, of which the left one has the focus and the pointer.
fn two(name: &str) -> (Harness, [(ClientId, Window); 2]) {
    let mut harness = start(name);
    let first = open(&mut harness);
    let second = open(&mut harness);
    obey(&mut harness, first);
    harness.show();
    harness.point(100.0, 80.0);
    harness.act(Action::FocusWindow(WindowRef::Last));
    harness.show();
    assert_eq!(position(&harness, first), Some((100.0, 80.0)));
    (harness, [first, second])
}

fn hold(
    harness: &mut Harness,
    (client, window): (ClientId, Window),
    kind: HoldKind,
    area: Option<((i32, i32), (i32, i32))>,
    lasts: bool,
) -> Hold {
    let hold = harness[client].hold_pointer(Place::Main(window), kind, area, lasts);
    harness[client].commit(window);
    harness.settle();
    hold
}

fn lock(harness: &mut Harness, window: (ClientId, Window)) -> Hold {
    let hold = hold(harness, window, HoldKind::Lock, None, true);
    assert!(harness[window.0].holds_pointer(hold));
    hold
}

/// Takes the pointer back with a bind.
fn free(harness: &mut Harness) {
    harness.press(SUPER);
    harness.press(ESCAPE);
    harness.release(ESCAPE);
    harness.release(SUPER);
}

/// Where the pointer is on a window.
fn position(harness: &Harness, (client, window): (ClientId, Window)) -> Option<(f64, f64)> {
    let (place, position) = harness[client].pointer()?;
    (place == Place::Main(window)).then_some(position)
}

#[test]
fn a_locked_pointer_stays_and_its_program_still_hears_the_mouse() {
    let (mut harness, [game, _]) = two("lock");
    let hold = lock(&mut harness, game);
    harness[game.0].take_pointer_events();
    harness[game.0].take_movements();
    harness.push(30.0, 10.0);
    harness.push(500.0, 0.0);
    let movements = harness[game.0].take_movements();
    assert_eq!(movements[0], ((30.0, 10.0), (15.0, 5.0)));
    assert_eq!(movements[1], ((500.0, 0.0), (250.0, 0.0)));
    assert_eq!(harness[game.0].take_pointer_events(), []);

    harness[game.0].end_hold(hold);
    harness.push(-10.0, 5.0);
    assert_eq!(position(&harness, game), Some((90.0, 85.0)));
}

#[test]
fn a_device_that_knows_only_places_does_not_move_a_locked_pointer() {
    let (mut harness, [game, _]) = two("places");
    lock(&mut harness, game);
    harness[game.0].take_movements();
    harness.point(120.0, 85.0);
    assert_eq!(position(&harness, game), Some((100.0, 80.0)));
    let movements = harness[game.0].take_movements();
    assert_eq!(movements, [((20.0, 5.0), (20.0, 5.0))]);
}

#[test]
fn a_lock_ends_with_the_focus_and_only_a_lasting_one_returns() {
    for kind in [HoldKind::Lock, HoldKind::Confine] {
        for lasts in [false, true] {
            let (mut harness, [game, _]) = two("focus");
            let hold = hold(&mut harness, game, kind, None, lasts);
            assert!(harness[game.0].holds_pointer(hold));

            harness.act(Action::FocusWindow(WindowRef::Last));
            assert!(!harness[game.0].holds_pointer(hold));
            harness.push(100.0, 0.0);
            assert_eq!(position(&harness, game), None);

            harness.push(-100.0, 0.0);
            assert!(!harness[game.0].holds_pointer(hold));
            harness.act(Action::FocusWindow(WindowRef::Last));
            assert_eq!(harness[game.0].holds_pointer(hold), lasts);
        }
    }
}

#[test]
fn a_window_without_the_focus_cannot_lock_the_pointer() {
    let (mut harness, [game, other]) = two("unfocused");
    harness.push(100.0, 0.0);
    let hold = hold(&mut harness, other, HoldKind::Lock, None, true);
    assert!(!harness[other.0].holds_pointer(hold));
    harness.push(-100.0, 0.0);
    assert_eq!(position(&harness, game), Some((100.0, 80.0)));
}

#[test]
fn the_pointer_is_free_after_the_window_that_locked_it_is_gone() {
    let (mut harness, [game, other]) = two("gone");
    lock(&mut harness, game);
    harness[game.0].close(game.1);
    harness.settle();
    obey(&mut harness, other);
    harness.show();
    assert_eq!(position(&harness, other), Some((100.0, 80.0)));
    harness.push(10.0, 0.0);
    assert_eq!(position(&harness, other), Some((110.0, 80.0)));
}

#[test]
fn a_confined_pointer_slides_along_the_edges_of_its_region() {
    let (mut harness, [game, _]) = two("confine");
    let area = Some(((50, 50), (80, 60)));
    hold(&mut harness, game, HoldKind::Confine, area, true);
    harness.push(500.0, 10.0);
    let (x, y) = position(&harness, game).expect("it stays on the window");
    assert!((129.0..130.0).contains(&x), "{x}");
    assert_eq!(y, 90.0);
    harness.push(-5.0, 500.0);
    let (_, y) = position(&harness, game).expect("it stays on the window");
    assert!((109.0..110.0).contains(&y), "{y}");
    harness.push(-500.0, -500.0);
    let (x, y) = position(&harness, game).expect("it stays on the window");
    assert!((50.0..51.0).contains(&x) && (50.0..51.0).contains(&y));
}

#[test]
fn a_confined_pointer_does_not_leave_its_window() {
    let (mut harness, [game, _]) = two("window");
    hold(&mut harness, game, HoldKind::Confine, None, true);
    harness.push(500.0, 0.0);
    let (x, _) = position(&harness, game).expect("it stays on the window");
    assert!((149.0..150.0).contains(&x), "{x}");
}

#[test]
fn a_lock_with_a_region_begins_once_the_pointer_is_there() {
    let (mut harness, [game, _]) = two("region");
    let area = Some(((0, 0), (50, 50)));
    let hold = hold(&mut harness, game, HoldKind::Lock, area, true);
    assert!(!harness[game.0].holds_pointer(hold));
    harness.push(-60.0, -40.0);
    assert!(harness[game.0].holds_pointer(hold));
    harness.push(60.0, 40.0);
    assert_eq!(position(&harness, game), Some((40.0, 40.0)));
}

#[test]
fn a_bind_takes_the_pointer_back_until_the_next_click() {
    let (mut harness, [game, _]) = two("bind");
    let hold = lock(&mut harness, game);
    free(&mut harness);
    assert!(!harness[game.0].holds_pointer(hold));
    harness.push(10.0, 0.0);
    assert_eq!(position(&harness, game), Some((110.0, 80.0)));
    harness.press_button(LEFT);
    harness.release_button(LEFT);
    assert!(harness[game.0].holds_pointer(hold));

    free(&mut harness);
    for is_back in [false, true] {
        harness.act(Action::FocusWindow(WindowRef::Last));
        assert_eq!(harness[game.0].holds_pointer(hold), is_back);
    }
}

#[test]
fn the_pointer_appears_where_a_game_showed_its_own_cursor() {
    for (hint, expected) in [((20.0, 30.0), (20.0, 30.0)), ((400.0, 30.0), (100.0, 80.0))] {
        for ends_itself in [true, false] {
            let (mut harness, [game, _]) = two("hint");
            let hold = lock(&mut harness, game);
            harness[game.0].hint(hold, hint);
            harness[game.0].commit(game.1);
            harness.settle();
            assert_eq!(position(&harness, game), Some((100.0, 80.0)));
            if ends_itself {
                harness[game.0].end_hold(hold);
                harness.settle();
            } else {
                harness.act(Action::FocusWindow(WindowRef::Last));
            }
            assert_eq!(position(&harness, game), Some(expected));
        }
    }
}

#[test]
fn something_that_appears_above_a_game_does_not_take_its_pointer() {
    let (mut harness, [game, _]) = two("above");
    harness.point(140.0, 100.0);
    let hold = lock(&mut harness, game);
    let shell = harness.connect();
    let notice = harness[shell].open_panel(None, NOTICE);
    harness.settle();
    harness[shell].draw_panel(notice, [0, 0, 255]);
    harness.show();
    assert!(harness[game.0].holds_pointer(hold));
    harness[game.0].take_pointer_events();
    harness.press_button(LEFT);
    harness.release_button(LEFT);
    let events = harness[game.0].take_pointer_events();
    assert_eq!(
        events,
        [PointerEvent::Pressed(LEFT), PointerEvent::Released(LEFT)]
    );
    assert!(harness[game.0].holds_pointer(hold));

    harness[game.0].end_hold(hold);
    harness.settle();
    assert_eq!(position(&harness, game), None);
}

#[test]
fn only_the_program_with_the_pointer_can_put_it_somewhere() {
    let (mut harness, [own, other]) = two("warp");
    let serial = harness[own.0].last_enter();
    let mut warp = |(client, window): (ClientId, Window), to, serial| {
        harness[client].warp_pointer(Place::Main(window), to, serial);
        harness.settle();
        position(&harness, own)
    };
    assert_eq!(warp(own, (20.0, 30.0), serial), Some((20.0, 30.0)));
    assert_eq!(warp(own, (40.0, 30.0), serial + 1000), Some((20.0, 30.0)));
    assert_eq!(warp(own, (200.0, 30.0), serial), Some((20.0, 30.0)));
    assert_eq!(warp(other, (40.0, 30.0), serial), Some((20.0, 30.0)));

    let area = Some(((0, 0), (60, 60)));
    let confined = hold(&mut harness, own, HoldKind::Confine, area, true);
    for (to, expected) in [((25.0, 30.0), (25.0, 30.0)), ((90.0, 30.0), (25.0, 30.0))] {
        harness[own.0].warp_pointer(Place::Main(own.1), to, serial);
        harness.settle();
        assert_eq!(position(&harness, own), Some(expected));
    }
    harness[own.0].end_hold(confined);

    lock(&mut harness, own);
    harness[own.0].warp_pointer(Place::Main(own.1), (50.0, 50.0), serial);
    harness.settle();
    assert_eq!(position(&harness, own), Some((25.0, 30.0)));
}

#[test]
fn a_window_that_moves_below_a_locked_pointer_does_not_hear_about_it() {
    let (mut harness, [other, game]) = two("moves");
    harness.push(100.0, 0.0);
    harness.act(Action::FocusWindow(WindowRef::Last));
    let hold = lock(&mut harness, game);
    harness[game.0].take_pointer_events();
    harness[other.0].close(other.1);
    harness.settle();
    obey(&mut harness, game);
    harness.show();
    assert!(harness[game.0].holds_pointer(hold));
    assert_eq!(harness[game.0].take_pointer_events(), []);
    harness[game.0].end_hold(hold);
    harness.push(1.0, 0.0);
    assert_eq!(position(&harness, game), Some((201.0, 80.0)));
}

#[test]
fn the_user_can_carry_something_out_of_a_window_that_locked_the_pointer() {
    let (mut harness, [own, other]) = two("carry");
    let hold = lock(&mut harness, own);
    harness.press_button(LEFT);
    harness[own.0].start_carrying(own.1, &[], None);
    harness.settle();
    assert!(!harness[own.0].holds_pointer(hold));
    harness.push(100.0, 0.0);
    harness.release_button(LEFT);
    assert_eq!(position(&harness, other), Some((50.0, 80.0)));
}

#[test]
fn a_window_that_covers_a_game_and_has_the_focus_gets_the_pointer() {
    let mut harness = start_with("covers", "monocle");
    let game = open(&mut harness);
    harness.show();
    harness.point(100.0, 80.0);
    let hold = lock(&mut harness, game);
    let other = open(&mut harness);
    harness.show();
    assert!(!harness[game.0].holds_pointer(hold));
    assert_eq!(position(&harness, other), Some((100.0, 80.0)));
}

/// Lets two programs and the user do anything with the pointer.
fn disorder(harness: &mut Harness, input: &mut Unstructured<'_>) -> Result<()> {
    let mut windows = [open(harness), open(harness)];
    let mut holds: [Option<Hold>; 2] = [None, None];
    for _ in 0..input.int_in_range(1..=40)? {
        let index = input.choose_index(windows.len())?;
        let (client, window) = windows[index];
        match input.int_in_range(0..=9)? {
            0 | 1 => {
                if let Some(hold) = holds[index].take() {
                    harness[client].end_hold(hold);
                } else {
                    let kind = *input.choose(&[HoldKind::Lock, HoldKind::Confine])?;
                    let area = ((input.int_in_range(-20..=150)?, 0), (60, 200));
                    let area = input.arbitrary::<bool>()?.then_some(area);
                    holds[index] = Some(hold(harness, windows[index], kind, area, true));
                }
            }
            2 => harness.act(Action::FocusWindow(WindowRef::Last)),
            3 => {
                harness.press_button(LEFT);
                if input.arbitrary()? {
                    harness.push(20.0, 0.0);
                }
                harness.release_button(LEFT);
            }
            4 => {
                free(harness);
            }
            5 => {
                harness[client].close(window);
                harness.settle();
                windows[index] = open(harness);
                holds[index] = None;
            }
            6 => obey(harness, (client, window)),
            7 => {
                let serial = harness[client].last_enter();
                harness[client].warp_pointer(Place::Main(window), (30.0, 30.0), serial);
            }
            _ => harness.push(
                f64::from(input.int_in_range(-200..=200)?),
                f64::from(input.int_in_range(-200..=200)?),
            ),
        }
        harness.settle();
        for ((client, window), hold) in windows.iter().zip(&holds) {
            if hold.is_some_and(|hold| harness[*client].holds_pointer(hold)) {
                let place = Some(Place::Main(*window));
                assert_eq!(harness[*client].keyboard_focus(), place);
                assert_eq!(harness[*client].pointer().map(|(place, _)| place), place);
            }
        }
    }
    Ok(())
}

#[test]
fn no_order_of_events_lets_a_window_hold_the_pointer_without_the_focus() {
    arbtest::arbtest(|input| disorder(&mut start("random"), input))
        .size_min(1 << 9)
        .size_max(1 << 11)
        .budget_ms(3_000);
}
