//! Menus: where they open, who gets the input, and when they close.

use std::{fs, path::Path, time::Duration};

use arbtest::arbitrary::{Result, Unstructured};
use transom_config::Config;
use transom_core::{Action, WindowRef};
use transom_test::{
    Anchor, ClientId, ConstraintAdjustment, Gravity, Harness, Place, PointerEvent, Popup, Position,
    VirtualOutput, Window,
};

const LEFT: u32 = 0x110;
const A: u32 = 30;

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const GREEN: [u8; 3] = [0, 255, 0];
const WHITE: [u8; 3] = [255, 255, 255];

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 200,
    height: 100,
    scale: 1.0,
    refresh: 100_000,
};

/// Two windows share the output, with a line of two pixels around each.
const HALVES: &str = "layout { usual = tile, border = 2, gaps { inner = 0, outer = 0 }, \
                      tile { share = 0.5 } }\n";

/// A menu of 40 by 30 that opens to the lower right of a point in the parent.
const fn menu(x: i32, y: i32) -> Position {
    Position {
        size: (40, 30),
        area: ((x, y), (1, 1)),
        anchor: Anchor::TopLeft,
        gravity: Gravity::BottomRight,
        adjustments: ConstraintAdjustment::empty(),
        is_reactive: false,
    }
}

type Owner = (ClientId, Window);

fn load(name: &str, text: &str) -> Config {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("popups-{name}.stav"));
    fs::write(&path, text).expect("the directory for tests can be written");
    transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"))
}

fn fill(harness: &mut Harness, (client, window): Owner, color: [u8; 3]) {
    let size = harness[client].configure(window).expect("it is configured");
    harness[client].acknowledge(window);
    harness[client].draw(window, size.width, size.height, color);
    harness.settle();
}

fn open(harness: &mut Harness, client: ClientId, color: [u8; 3]) -> Owner {
    let window = harness[client].open_window();
    harness.settle();
    fill(harness, (client, window), color);
    (client, window)
}

/// A red window on the left and a blue one of another client on the right.
/// `text` is added to the configuration, and `name` tells its file from those
/// of other tests.
fn halves(name: &str, text: &str) -> (Harness, [Owner; 2]) {
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&load(name, &format!("{HALVES}{text}")));
    let colors = [RED, BLUE];
    let mut windows = colors.map(|color| {
        let client = harness.connect();
        open(&mut harness, client, color)
    });
    for (window, color) in windows.into_iter().zip(colors) {
        fill(&mut harness, window, color);
    }
    if harness.picture().pixel(10, 50) != [255, 0, 0, 255] {
        windows.reverse();
        for (window, color) in windows.into_iter().zip(colors) {
            fill(&mut harness, window, color);
        }
    }
    harness.show();
    (harness, windows)
}

/// Clicks at a place, so that the window there has the focus and its client a
/// reason to open a menu.
fn click(harness: &mut Harness, x: f64, y: f64) {
    harness.point(x, y);
    harness.press_button(LEFT);
    harness.release_button(LEFT);
}

/// Opens a popup and draws it when it was given a place.
fn pop(
    harness: &mut Harness,
    client: ClientId,
    parent: Place,
    position: Position,
    press: Option<u32>,
) -> Popup {
    let popup = harness[client].open_popup(parent, position, press);
    harness.settle();
    if harness[client].popup_place(popup).is_some() {
        harness[client].draw_popup(popup, GREEN);
        harness.show();
    }
    popup
}

/// Opens a menu in answer to the last key or button.
fn pop_menu(harness: &mut Harness, client: ClientId, parent: Place, position: Position) -> Popup {
    let press = harness[client].last_press();
    assert!(press.is_some(), "the client has a reason");
    let popup = pop(harness, client, parent, position, press);
    assert_eq!(harness[client].keyboard_focus(), Some(Place::Popup(popup)));
    popup
}

/// A menu at (20, 20) of the left window, with another one that was opened
/// from it.
fn chain(harness: &mut Harness, (client, window): Owner) -> [Popup; 2] {
    click(harness, 10.0, 10.0);
    let first = pop_menu(harness, client, Place::Main(window), menu(20, 20));
    let second = pop_menu(harness, client, Place::Popup(first), menu(40, 5));
    [first, second]
}

fn color(harness: &mut Harness, x: usize, y: usize) -> [u8; 3] {
    let [r, g, b, _] = harness.picture().pixel(x, y);
    [r, g, b]
}

#[test]
fn a_popup_lies_above_all_windows_and_beyond_its_own() {
    let (mut harness, [left, _]) = halves("above", "");
    let popup = pop(
        &mut harness,
        left.0,
        Place::Main(left.1),
        menu(80, 20),
        None,
    );
    assert_eq!(
        harness[left.0].popup_place(popup),
        Some(((80, 20), (40, 30)))
    );
    for (x, y, expected) in [
        (82, 22, GREEN),
        (121, 51, GREEN),
        (81, 22, RED),
        (122, 22, BLUE),
        (110, 52, BLUE),
    ] {
        assert_eq!(color(&mut harness, x, y), expected, "at ({x}, {y})");
    }
    harness.point(110.0, 30.0);
    assert_eq!(
        harness[left.0].pointer(),
        Some((Place::Popup(popup), (28.0, 8.0)))
    );
    assert_eq!(harness[left.0].popup_frames(popup), 1);
}

#[test]
fn a_popup_is_placed_without_the_shadows() {
    let (mut harness, [left, _]) = halves("shadow", "");
    harness[left.0].set_geometry(left.1, (10, 5), (96, 96));
    harness[left.0].draw(left.1, 116, 116, RED);
    harness.show();
    let popup = pop(
        &mut harness,
        left.0,
        Place::Main(left.1),
        menu(20, 20),
        None,
    );
    assert_eq!(color(&mut harness, 22, 22), GREEN);
    assert_eq!(color(&mut harness, 21, 22), RED);
    harness[left.0].set_popup_geometry(popup, (5, 10), (30, 15));
    harness[left.0].draw_popup(popup, GREEN);
    assert_eq!(color(&mut harness, 17, 12), GREEN);
    assert_eq!(color(&mut harness, 57, 42), RED);
}

#[test]
fn a_nested_popup_turns_around_at_the_edge_of_the_output() {
    let (mut harness, [_, right]) = halves("nested", "");
    let parent = pop(
        &mut harness,
        right.0,
        Place::Main(right.1),
        menu(10, 10),
        None,
    );
    let beside = Position {
        area: ((0, 0), (40, 10)),
        anchor: Anchor::TopRight,
        adjustments: ConstraintAdjustment::FlipX,
        ..menu(0, 0)
    };
    let child = pop(&mut harness, right.0, Place::Popup(parent), beside, None);
    assert_eq!(
        harness[right.0].popup_place(child),
        Some(((40, 0), (40, 30)))
    );
    let beside = Position {
        size: (60, 30),
        ..beside
    };
    let child = pop(&mut harness, right.0, Place::Popup(parent), beside, None);
    let place = Some(((-60, 0), (60, 30)));
    assert_eq!(harness[right.0].popup_place(child), place);
    assert_eq!(color(&mut harness, 53, 13), GREEN);
}

#[test]
fn a_click_on_another_window_closes_the_whole_chain_and_picks_it() {
    let (mut harness, [left, right]) = halves("elsewhere", "");
    let [first, second] = chain(&mut harness, left);
    harness[right.0].take_pointer_events();
    harness.point(150.0, 80.0);
    assert_eq!(harness[right.0].take_pointer_events(), []);
    harness.press_button(LEFT);
    for popup in [first, second] {
        assert!(harness[left.0].is_dismissed(popup));
    }
    assert_eq!(harness[left.0].keyboard_focus(), None);
    let focus = harness[right.0].keyboard_focus();
    assert_eq!(focus, Some(Place::Main(right.1)));
    assert_eq!(
        harness[right.0].take_pointer_events(),
        [
            PointerEvent::Entered(Place::Main(right.1), (48.0, 78.0)),
            PointerEvent::Pressed(LEFT),
        ]
    );
    for (x, y) in [(30, 30), (70, 40)] {
        assert_eq!(color(&mut harness, x, y), RED);
    }
}

#[test]
fn a_click_on_no_window_returns_the_keyboard_to_the_one_with_the_menu() {
    let (mut harness, [left, _]) = halves("line", "");
    let [first, second] = chain(&mut harness, left);
    harness.point(1.0, 50.0);
    harness.press_button(LEFT);
    for popup in [first, second] {
        assert!(harness[left.0].is_dismissed(popup));
    }
    let focus = harness[left.0].keyboard_focus();
    assert_eq!(focus, Some(Place::Main(left.1)));
}

#[test]
fn a_client_with_a_menu_decides_itself_about_clicks_on_its_window() {
    let (mut harness, [left, _]) = halves("own", "");
    let [first, second] = chain(&mut harness, left);
    harness[left.0].take_pointer_events();
    click(&mut harness, 10.0, 80.0);
    assert_eq!(
        harness[left.0].take_pointer_events()[1..],
        [PointerEvent::Pressed(LEFT), PointerEvent::Released(LEFT)]
    );
    for popup in [first, second] {
        assert!(!harness[left.0].is_dismissed(popup));
    }
    let focus = harness[left.0].keyboard_focus();
    assert_eq!(focus, Some(Place::Popup(second)));
}

#[test]
fn the_keyboard_goes_back_step_by_step() {
    let (mut harness, [left, _]) = halves("back", "");
    let [first, second] = chain(&mut harness, left);
    harness.tap(&[A]);
    assert_eq!(harness[left.0].take_typed(), "a");
    harness[left.0].destroy_popup(second);
    harness.settle();
    let focus = harness[left.0].keyboard_focus();
    assert_eq!(focus, Some(Place::Popup(first)));
    harness[left.0].hide_popup(first);
    harness.settle();
    let focus = harness[left.0].keyboard_focus();
    assert_eq!(focus, Some(Place::Main(left.1)));
    assert_eq!(color(&mut harness, 30, 30), RED);
}

#[test]
fn a_parent_that_closes_first_takes_its_popups_along() {
    type Leave = fn(&mut Harness, Owner, Popup);
    let ways: [(Leave, bool); 3] = [
        (
            |harness, (client, _), popup| harness[client].destroy_popup(popup),
            true,
        ),
        (
            |harness, (client, window), _| harness[client].unmap(window),
            false,
        ),
        (
            |harness, (client, window), _| harness[client].destroy(window),
            false,
        ),
    ];
    for (leave, is_window_there) in ways {
        let (mut harness, [left, right]) = halves("parent", "");
        let tip = pop(&mut harness, left.0, Place::Main(left.1), menu(0, 60), None);
        let [first, second] = chain(&mut harness, left);
        let third = pop(
            &mut harness,
            left.0,
            Place::Popup(second),
            menu(0, 25),
            None,
        );
        leave(&mut harness, left, first);
        harness.settle();
        for popup in [second, third] {
            assert!(harness[left.0].is_dismissed(popup));
        }
        assert_eq!(harness[left.0].is_dismissed(tip), !is_window_there);
        let (owner, other) = match is_window_there {
            true => (left, right),
            false => (right, left),
        };
        let focus = harness[owner.0].keyboard_focus();
        assert_eq!(focus, Some(Place::Main(owner.1)));
        assert_eq!(harness[other.0].keyboard_focus(), None);
        fill(&mut harness, right, BLUE);
        assert_ne!(color(&mut harness, 70, 40), GREEN);
        for popup in [third, second] {
            harness[left.0].destroy_popup(popup);
        }
        harness.show();
    }
}

#[test]
fn a_menu_without_a_reason_is_refused() {
    let (mut harness, [left, right]) = halves("reason", "");
    click(&mut harness, 150.0, 50.0);
    let of_another = harness[right.0].last_press();
    click(&mut harness, 10.0, 10.0);
    let own = harness[left.0].last_press();
    let main = Place::Main(left.1);
    for press in [Some(0), of_another] {
        let popup = pop(&mut harness, left.0, main, menu(20, 20), press);
        assert!(harness[left.0].is_dismissed(popup));
        assert_eq!(harness[left.0].popup_place(popup), None);
        assert_eq!(harness[left.0].keyboard_focus(), Some(main));
    }
    click(&mut harness, 150.0, 50.0);
    let popup = pop(&mut harness, left.0, main, menu(20, 20), own);
    assert!(harness[left.0].is_dismissed(popup));
    let focus = harness[right.0].keyboard_focus();
    assert_eq!(focus, Some(Place::Main(right.1)));
}

#[test]
fn a_submenu_needs_no_click_of_its_own() {
    let (mut harness, [(client, window), _]) = halves("submenu", "");
    click(&mut harness, 10.0, 10.0);
    let first = pop_menu(&mut harness, client, Place::Main(window), menu(20, 20));
    let second = pop(
        &mut harness,
        client,
        Place::Popup(first),
        menu(40, 5),
        Some(0),
    );
    assert!(!harness[client].is_dismissed(second));
    let focus = harness[client].keyboard_focus();
    assert_eq!(focus, Some(Place::Popup(second)));
}

#[test]
fn a_menu_opens_with_a_key_too() {
    let (mut harness, [left, _]) = halves("key", "");
    click(&mut harness, 10.0, 10.0);
    harness.tap(&[A]);
    pop_menu(&mut harness, left.0, Place::Main(left.1), menu(20, 20));
}

#[test]
fn a_menu_takes_the_pointer_from_the_button_that_opened_it() {
    let (mut harness, [left, right]) = halves("drag", "");
    harness.point(10.0, 10.0);
    harness.press_button(LEFT);
    let popup = pop_menu(&mut harness, left.0, Place::Main(left.1), menu(20, 20));
    harness[left.0].take_pointer_events();
    harness[right.0].take_pointer_events();
    harness.point(150.0, 50.0);
    harness.point(32.0, 32.0);
    harness.release_button(LEFT);
    assert_eq!(
        harness[left.0].take_pointer_events(),
        [
            PointerEvent::Left,
            PointerEvent::Entered(Place::Popup(popup), (10.0, 10.0)),
            PointerEvent::Released(LEFT),
        ]
    );
    assert_eq!(harness[right.0].take_pointer_events(), []);
    assert!(!harness[left.0].is_dismissed(popup));
}

#[test]
fn a_menu_does_not_get_a_button_that_its_client_did_not_see() {
    let (mut harness, [left, _]) = halves("unseen", "");
    click(&mut harness, 10.0, 10.0);
    harness.point(1.0, 50.0);
    harness.press_button(LEFT);
    let popup = pop_menu(&mut harness, left.0, Place::Main(left.1), menu(20, 20));
    harness[left.0].take_pointer_events();
    harness.point(32.0, 32.0);
    assert_eq!(harness[left.0].take_pointer_events(), []);
    harness.release_button(LEFT);
    let events = harness[left.0].take_pointer_events();
    let place = Place::Popup(popup);
    assert_eq!(events, [PointerEvent::Entered(place, (10.0, 10.0))]);
}

#[test]
fn a_menu_stays_open_while_the_pointer_crosses_other_windows() {
    let (mut harness, [left, right]) = halves("cross", "focus_follows_pointer = true\n");
    let [_, second] = chain(&mut harness, left);
    harness.point(150.0, 50.0);
    harness.point(140.0, 50.0);
    let focus = harness[left.0].keyboard_focus();
    assert_eq!(focus, Some(Place::Popup(second)));
    assert_eq!(harness[right.0].pointer(), None);
}

#[test]
fn a_menu_closes_when_a_bind_picks_another_window() {
    let (mut harness, [left, right]) = halves("bind", "");
    let [first, second] = chain(&mut harness, left);
    harness.act(Action::FocusWindow(WindowRef::Last));
    for popup in [first, second] {
        assert!(harness[left.0].is_dismissed(popup));
    }
    let focus = harness[right.0].keyboard_focus();
    assert_eq!(focus, Some(Place::Main(right.1)));
}

#[test]
fn a_menu_has_to_belong_to_the_topmost_one() {
    let (mut harness, [left, _]) = halves("topmost", "");
    chain(&mut harness, left);
    let press = harness[left.0].last_press();
    harness[left.0].expect_to_be_lost();
    harness[left.0].open_popup(Place::Main(left.1), menu(0, 0), press);
    harness.settle();
    assert!(harness[left.0].is_lost());
}

#[test]
fn a_popup_moves_when_its_client_asks() {
    let (mut harness, [left, _]) = halves("move", "");
    let main = Place::Main(left.1);
    let popup = pop(&mut harness, left.0, main, menu(20, 20), None);
    let place = Position {
        size: (20, 10),
        ..menu(60, 60)
    };
    harness[left.0].move_popup(popup, place, 7);
    harness.show();
    assert_eq!(harness[left.0].popup_token(popup), Some(7));
    assert_eq!(color(&mut harness, 30, 30), GREEN);
    harness[left.0].draw_popup(popup, WHITE);
    assert_eq!(color(&mut harness, 30, 30), RED);
    for (x, y, expected) in [(62, 62, WHITE), (81, 71, WHITE), (82, 72, RED)] {
        assert_eq!(color(&mut harness, x, y), expected);
    }
}

#[test]
fn only_a_reactive_popup_follows_its_window() {
    let (mut harness, [left, right]) = halves("reactive", "");
    let still = Position {
        size: (130, 30),
        adjustments: ConstraintAdjustment::SlideX,
        ..menu(0, 10)
    };
    let follows = Position {
        is_reactive: true,
        ..still
    };
    let [still, follows] = [still, follows]
        .map(|position| pop(&mut harness, right.0, Place::Main(right.1), position, None));
    let slid = Some(((-32, 10), (130, 30)));
    assert_eq!(harness[right.0].popup_place(still), slid);
    assert_eq!(harness[right.0].popup_place(follows), slid);
    harness[left.0].destroy(left.1);
    harness.settle();
    fill(&mut harness, right, BLUE);
    harness.show();
    assert_eq!(harness[right.0].popup_place(still), slid);
    let place = Some(((0, 10), (130, 30)));
    assert_eq!(harness[right.0].popup_place(follows), place);
    assert_eq!(harness[right.0].popup_places(follows), 2);
}

/// Something that happens in a random order.
fn disorder(input: &mut Unstructured<'_>, config: &Config) -> Result<()> {
    let mut harness = Harness::new(OUTPUT);
    harness.configure(config);
    let clients = [harness.connect(), harness.connect()];
    let mut windows = clients.map(|client| open(&mut harness, client, RED));
    let mut popups: Vec<(usize, Popup, bool)> = Vec::new();
    let mut is_held = false;
    while !input.is_empty() {
        match input.int_in_range(0..=9_u8)? {
            0 | 1 => {
                let [x, y] = [input.int_in_range(-5..=205)?, input.int_in_range(-5..=105)?];
                harness.point(f64::from(x), f64::from(y));
            }
            2 | 3 => {
                match is_held {
                    true => harness.release_button(LEFT),
                    false => harness.press_button(LEFT),
                }
                is_held = !is_held;
            }
            4..=6 => {
                let owner = input.choose_index(clients.len())?;
                let (client, window) = windows[owner];
                let mut open = popups.iter().rev().filter(|(it, popup, has_grab)| {
                    *it == owner && *has_grab && !harness[client].is_dismissed(*popup)
                });
                let parent = open.next();
                let parent = parent.map_or(Place::Main(window), |(_, it, _)| Place::Popup(*it));
                let [x, y] = [
                    input.int_in_range(-20..=120)?,
                    input.int_in_range(-20..=120)?,
                ];
                let position = Position {
                    adjustments: ConstraintAdjustment::from_bits_truncate(input.arbitrary()?),
                    is_reactive: input.arbitrary()?,
                    ..menu(x, y)
                };
                let press = harness[client].last_press();
                let press = press.filter(|_| input.ratio(3, 4).unwrap_or(false));
                let popup = pop(&mut harness, client, parent, position, press);
                popups.push((owner, popup, press.is_some()));
            }
            7 if !popups.is_empty() => {
                let (owner, popup, _) = popups.remove(input.choose_index(popups.len())?);
                harness[clients[owner]].destroy_popup(popup);
            }
            8 => {
                let owner = input.choose_index(clients.len())?;
                harness[clients[owner]].destroy(windows[owner].1);
                harness.settle();
                for (_, popup, _) in popups.extract_if(.., |(it, ..)| *it == owner) {
                    assert!(harness[clients[owner]].is_dismissed(popup));
                    harness[clients[owner]].destroy_popup(popup);
                }
                windows[owner] = open(&mut harness, clients[owner], BLUE);
            }
            _ => harness.advance(Duration::from_millis(input.int_in_range(1..=30)?)),
        }
        harness.settle();
        let focused = clients.map(|client| harness[client].keyboard_focus().is_some());
        assert_ne!(focused, [true, true], "two clients have the keyboard");
        assert_ne!(focused, [false, false], "nobody has the keyboard");
    }
    if is_held {
        harness.release_button(LEFT);
    }
    for (owner, popup, _) in popups.into_iter().rev() {
        harness[clients[owner]].destroy_popup(popup);
    }
    harness.advance(Duration::from_millis(500));
    let mains = windows.map(|(client, window)| {
        assert!(harness[client].held_buttons().is_empty());
        harness[client].keyboard_focus() == Some(Place::Main(window))
    });
    assert!(mains.contains(&true), "a window has the keyboard again");
    let output = harness.first_output();
    assert_eq!(harness.visible(output), harness.full_redraw(output));
    Ok(())
}

#[test]
fn no_order_of_events_leaves_a_menu_or_its_keyboard_behind() {
    let config = load("random", &format!("{HALVES}focus_follows_pointer = true\n"));
    arbtest::arbtest(|input| disorder(input, &config)).budget_ms(3_000);
}
