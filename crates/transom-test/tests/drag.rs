//! What happens while the user moves and resizes windows with the pointer.

use std::{fs, path::Path, time::Duration};

use arbtest::arbitrary::{Result, Unstructured};
use transom_config::Config;
use transom_core::{Action, FloatCommand, Spot, Switch, WindowState};
use transom_test::{
    Anchor, ClientId, ConstraintAdjustment, Gravity, Harness, Place, PointerEvent, Position,
    ResizeEdge, VirtualOutput, Window,
};

const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;
const SUPER: u32 = 125;

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const GREEN: [u8; 3] = [0, 255, 0];
const BLACK: [u8; 3] = [0, 0, 0];

/// The width of the line around a window.
const LINE: i32 = 2;

/// An output that refreshes every ten milliseconds.
const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 200,
    height: 120,
    scale: 1.0,
    refresh: 100_000,
};

const SETTINGS: &str = "layout { border = 2, gaps { inner = 0, outer = 0 }, tile { share = 0.5 }, floating { snap = 0 } }\n\
                        binds.\"Mod+MouseLeft\" = drag_to_move\n\
                        binds.\"Mod+MouseRight\" = drag_to_resize\n";

type Id = (ClientId, Window);

fn millis(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

fn load(name: &str, text: &str) -> Config {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("drag-{name}.stav"));
    fs::write(&path, format!("{SETTINGS}{text}")).expect("the directory for tests can be written");
    transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"))
}

/// Every window floats.
fn floating(name: &str) -> Harness {
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&load(name, "layout.usual = floating"));
    harness
}

/// Two windows share the output, a red one on the left and a blue one on the
/// right.
fn halves(name: &str) -> (Harness, [Id; 2]) {
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&load(name, "layout.usual = tile"));
    let windows = [RED, BLUE].map(|color| {
        let client = harness.connect();
        let id = (client, harness[client].open_window());
        obey(&mut harness, id, color);
        id
    });
    obey(&mut harness, windows[0], RED);
    harness.show();
    assert_eq!(color(&mut harness, 0, (50, 60)), RED);
    assert_eq!(color(&mut harness, 0, (150, 60)), BLUE);
    (harness, windows)
}

/// Draws a window with the size that it was asked to have.
fn obey(harness: &mut Harness, (client, window): Id, color: [u8; 3]) {
    harness.settle();
    let size = harness[client].configure(window).expect("it is configured");
    draw(harness, (client, window), (size.width, size.height), color);
}

fn draw(harness: &mut Harness, (client, window): Id, size: (i32, i32), color: [u8; 3]) {
    harness[client].acknowledge(window);
    harness[client].draw(window, size.0, size.1, color);
    harness.settle();
}

/// Opens a floating window of a client of its own. Its content begins at a
/// place on the first output.
fn open(harness: &mut Harness, at: (i32, i32), size: (i32, i32), color: [u8; 3]) -> Id {
    let client = harness.connect();
    let id = (client, harness[client].open_window());
    harness.settle();
    draw(harness, id, size, color);
    put(harness, at);
    harness[client].take_pointer_events();
    id
}

/// Moves the focused window to a place.
fn put(harness: &mut Harness, (x, y): (i32, i32)) {
    let anchor = transom_core::Anchor::Start;
    harness.act(Action::Float {
        window: None,
        command: FloatCommand::Place(Spot {
            x: anchor(x - LINE),
            y: anchor(y - LINE),
            size: None,
        }),
    });
    harness.show();
}

/// Presses a button on a point while the modifier for binds is held.
fn grab(harness: &mut Harness, button: u32, (x, y): (f64, f64)) {
    harness.point(x, y);
    harness.press(SUPER);
    harness.press_button(button);
    harness.release(SUPER);
    harness.advance(millis(20));
}

/// The color that an output shows at this moment.
fn color(harness: &mut Harness, output: usize, (x, y): (usize, usize)) -> [u8; 3] {
    let output = match output {
        0 => harness.first_output(),
        _ => harness.add_output(OUTPUT),
    };
    let [r, g, b, _] = harness.visible(output).pixel(x, y);
    [r, g, b]
}

/// The first and the last pixel of a row whose color is not that of the
/// background, at this moment.
fn extent(harness: &mut Harness, y: usize) -> (usize, usize) {
    let output = harness.first_output();
    let picture = harness.visible(output);
    let is_window = |x: &usize| picture.pixel(*x, y)[..3] != BLACK;
    let mut columns = (0..200).filter(is_window);
    let first = columns.next().expect("the row shows a window");
    (first, columns.next_back().unwrap_or(first))
}

fn asked(harness: &Harness, (client, window): Id) -> (i32, i32) {
    let configure = harness[client].configure(window);
    let configure = configure.expect("it is configured");
    (configure.width, configure.height)
}

fn count(harness: &Harness, (client, window): Id) -> usize {
    harness[client].configures(window).len()
}

fn is_resizing(harness: &Harness, (client, window): Id) -> bool {
    let configure = harness[client].configure(window);
    configure.is_some_and(|configure| configure.is_resizing)
}

#[test]
fn a_window_follows_the_pointer_and_stays_where_it_is_dropped() {
    let mut harness = floating("move");
    let id = open(&mut harness, (20, 20), (40, 30), RED);
    grab(&mut harness, LEFT, (55.0, 45.0));
    let before = count(&harness, id);
    for (x, end) in [(65.0, 71), (90.0, 96), (75.0, 81)] {
        harness.point(x, 55.0);
        harness.advance(millis(10));
        assert_eq!(extent(&mut harness, 35), (end - 43, end));
    }
    harness.release_button(LEFT);
    harness.point(180.0, 100.0);
    harness.show();
    assert_eq!(extent(&mut harness, 35), (38, 81));
    assert_eq!(count(&harness, id), before);
}

#[test]
fn a_dragged_window_is_seen_on_both_outputs_and_dropped_below_the_pointer() {
    let mut harness = floating("outputs");
    let second = harness.add_output(VirtualOutput {
        position: (200, 0),
        ..OUTPUT
    });
    harness.point(10.0, 10.0);
    harness.press_button(LEFT);
    harness.release_button(LEFT);
    let (client, window) = open(&mut harness, (20, 20), (40, 30), RED);
    grab(&mut harness, LEFT, (50.0, 40.0));
    harness.point(210.0, 80.0);
    harness.advance(millis(10));
    let seen = |harness: &mut Harness, output, x, y| {
        let [r, g, b, _] = harness.visible(output).pixel(x, y);
        [r, g, b]
    };
    let first = harness.first_output();
    assert_eq!(seen(&mut harness, first, 185, 65), RED);
    assert_eq!(seen(&mut harness, second, 5, 65), RED);
    assert_eq!(seen(&mut harness, first, 30, 30), BLACK);
    let before = harness[client].frames(window).len();
    harness[client].ask(window);
    harness.advance(millis(20));
    assert_eq!(harness[client].frames(window).len(), before + 1);

    harness.point(240.0, 80.0);
    harness.release_button(LEFT);
    for _ in 0..40 {
        harness.advance(millis(1));
        assert_eq!(seen(&mut harness, second, 15, 65), RED);
    }
    let pointer = harness[client].pointer();
    assert_eq!(pointer, Some((Place::Main(window), (30.0, 20.0))));
    assert_eq!(seen(&mut harness, first, 185, 65), BLACK);
    assert_eq!(seen(&mut harness, second, 15, 65), RED);
}

#[test]
fn no_client_has_the_pointer_while_a_window_is_dragged() {
    let mut harness = floating("silence");
    let below = open(&mut harness, (100, 20), (60, 60), BLUE);
    let id = open(&mut harness, (20, 20), (40, 30), RED);
    grab(&mut harness, LEFT, (50.0, 40.0));
    harness[id.0].take_pointer_events();
    harness[below.0].take_pointer_events();
    harness.point(120.0, 40.0);
    harness.press_button(RIGHT);
    harness.release_button(RIGHT);
    harness.point(130.0, 60.0);
    harness.advance(millis(30));
    assert_eq!(harness[id.0].take_pointer_events(), []);
    assert_eq!(harness[below.0].take_pointer_events(), []);
    harness.release_button(LEFT);
    harness.advance(millis(30));
    let place = Place::Main(id.1);
    let events = [PointerEvent::Entered(place, (30.0, 20.0))];
    assert_eq!(harness[id.0].take_pointer_events(), events);
}

#[test]
fn a_button_pressed_during_a_drag_does_not_hold_the_pointer_after_it() {
    let mut harness = floating("second");
    let below = open(&mut harness, (120, 20), (60, 60), BLUE);
    let _id = open(&mut harness, (20, 20), (40, 30), RED);
    grab(&mut harness, LEFT, (50.0, 40.0));
    harness.press_button(RIGHT);
    harness.release_button(LEFT);
    harness.show();
    harness.point(140.0, 40.0);
    let pointer = harness[below.0].pointer();
    assert_eq!(pointer, Some((Place::Main(below.1), (20.0, 20.0))));
    harness.release_button(RIGHT);
}

#[test]
fn a_window_that_a_client_let_the_user_move_does_not_keep_the_pointer() {
    let mut harness = floating("let-go");
    let below = open(&mut harness, (120, 20), (60, 60), BLUE);
    let (client, window) = open(&mut harness, (20, 20), (40, 30), RED);
    harness.point(30.0, 25.0);
    harness.press_button(LEFT);
    let press = harness[client].last_press().expect("a button was pressed");
    harness[client].start_move(window, press);
    harness.point(40.0, 25.0);
    harness.release_button(LEFT);
    harness.show();
    harness.press_button(RIGHT);
    harness.release_button(RIGHT);
    harness.point(140.0, 40.0);
    assert_eq!(harness[client].pointer(), None);
    let pointer = harness[below.0].pointer();
    assert_eq!(pointer, Some((Place::Main(below.1), (20.0, 20.0))));
}

#[test]
fn an_edge_follows_the_pointer_before_the_client_does() {
    let mut harness = floating("edge");
    let id = open(&mut harness, (60, 20), (60, 60), RED);
    grab(&mut harness, RIGHT, (62.0, 50.0));
    for (x, start) in [(52.0, 48), (42.0, 38), (72.0, 68)] {
        harness.point(x, 50.0);
        harness.advance(millis(10));
        assert_eq!(extent(&mut harness, 40), (start, 121));
        assert_eq!(color(&mut harness, 0, (110, 40)), RED);
    }
    assert!(is_resizing(&harness, id));
    harness.release_button(RIGHT);
    harness.settle();
    assert!(!is_resizing(&harness, id));
    assert_eq!(asked(&harness, id), (50, 60));
    harness.point(65.0, 40.0);
    assert_eq!(harness[id.0].pointer(), None);
    harness.point(5.0, 5.0);
    obey(&mut harness, id, GREEN);
    harness.show();
    assert_eq!(extent(&mut harness, 40), (68, 121));
    assert_eq!(color(&mut harness, 0, (71, 70)), GREEN);
}

#[test]
fn a_client_is_asked_for_one_size_at_a_time() {
    let mut harness = floating("one");
    let id = open(&mut harness, (20, 20), (60, 60), RED);
    grab(&mut harness, RIGHT, (75.0, 75.0));
    obey(&mut harness, id, RED);
    let before = count(&harness, id);
    for step in 1..=10 {
        harness.point(75.0 + f64::from(step), 75.0);
        harness.advance(millis(10));
    }
    assert_eq!(count(&harness, id), before + 1);
    assert_eq!(asked(&harness, id), (61, 60));
    obey(&mut harness, id, RED);
    harness.advance(millis(10));
    assert_eq!(count(&harness, id), before + 2);
    assert_eq!(asked(&harness, id), (70, 60));
    harness.point(95.0, 85.0);
    harness.release_button(RIGHT);
    assert_eq!(asked(&harness, id), (80, 70));
    assert_eq!(count(&harness, id), before + 3);
}

#[test]
fn a_client_that_keeps_its_size_learns_the_next_one() {
    let mut harness = floating("same");
    let id = open(&mut harness, (50, 20), (64, 60), RED);
    grab(&mut harness, RIGHT, (52.0, 50.0));
    obey(&mut harness, id, RED);
    for x in [50.0, 30.0] {
        harness.point(x, 50.0);
        harness.advance(millis(10));
        assert_eq!(asked(&harness, id), (66, 60));
    }
    draw(&mut harness, id, (64, 60), RED);
    harness.advance(millis(10));
    assert_eq!(asked(&harness, id), (86, 60));
}

#[test]
fn a_client_that_never_answers_keeps_the_frame_of_the_drag() {
    let mut harness = floating("never");
    let _id = open(&mut harness, (20, 20), (60, 60), RED);
    grab(&mut harness, RIGHT, (75.0, 50.0));
    harness.point(115.0, 50.0);
    harness.advance(millis(10));
    assert_ne!(color(&mut harness, 0, (100, 40)), BLACK);
    harness.release_button(RIGHT);
    harness.point(180.0, 110.0);
    for _ in 0..20 {
        assert_eq!(extent(&mut harness, 40), (18, 121));
        harness.advance(millis(50));
    }
    assert_eq!(color(&mut harness, 0, (40, 40)), RED);
}

#[test]
fn a_client_that_rounds_its_size_keeps_the_opposite_edge() {
    let mut harness = floating("cells");
    let id = open(&mut harness, (60, 20), (60, 60), RED);
    let round = |harness: &mut Harness| {
        harness.settle();
        let (width, height) = asked(harness, id);
        let cells = |length: i32| length / 8 * 8;
        draw(harness, id, (cells(width), cells(height)), RED);
    };
    grab(&mut harness, RIGHT, (62.0, 50.0));
    round(&mut harness);
    for x in [58.0, 49.0, 41.0, 47.0] {
        harness.point(x, 50.0);
        harness.advance(millis(10));
        round(&mut harness);
        harness.advance(millis(10));
        round(&mut harness);
        harness.advance(millis(10));
        let start = x as usize - 4;
        assert_eq!(extent(&mut harness, 40), (start, 121));
        assert_ne!(color(&mut harness, 0, (start + 3, 40)), BLACK);
    }
    harness.release_button(RIGHT);
    round(&mut harness);
    harness.show();
    assert_eq!(extent(&mut harness, 40), (46, 121));
}

#[test]
fn a_shadow_does_not_count_when_a_window_is_dragged() {
    let mut harness = floating("shadow");
    let client = harness.connect();
    let window = harness[client].open_window();
    harness.settle();
    harness[client].acknowledge(window);
    harness[client].set_geometry(window, (5, 5), (40, 30));
    harness[client].draw(window, 50, 40, RED);
    harness.settle();
    put(&mut harness, (60, 40));
    let id = (client, window);

    grab(&mut harness, RIGHT, (99.0, 69.0));
    harness.point(119.0, 79.0);
    harness.advance(millis(10));
    assert_eq!(asked(&harness, id), (60, 40));
    harness[client].acknowledge(window);
    harness[client].set_geometry(window, (5, 5), (60, 40));
    harness[client].draw(window, 70, 50, RED);
    harness.settle();
    harness.release_button(RIGHT);
    harness.point(5.0, 5.0);
    harness.show();
    assert_eq!(extent(&mut harness, 60), (55, 124));
    assert_eq!(harness[client].pointer(), None);
    harness.point(65.0, 45.0);
    let pointer = harness[client].pointer();
    assert_eq!(pointer, Some((Place::Main(window), (10.0, 10.0))));
}

#[test]
fn a_drag_that_ends_where_it_began_changes_nothing() {
    for (button, to) in [(LEFT, (90.0, 70.0)), (RIGHT, (30.0, 90.0))] {
        let mut harness = floating("nothing");
        let id = open(&mut harness, (20, 20), (40, 30), RED);
        let start = (22.0, 45.0);
        harness.point(start.0, start.1);
        let before = harness.picture();
        let size = asked(&harness, id);
        grab(&mut harness, button, start);
        harness.point(to.0, to.1);
        harness.advance(millis(10));
        assert_ne!(harness.picture(), before);
        let answer = |harness: &mut Harness| {
            if asked(harness, id) != (0, 0) {
                obey(harness, id, RED);
            }
        };
        answer(&mut harness);
        harness.point(start.0, start.1);
        harness.release_button(button);
        answer(&mut harness);
        harness.show();
        assert_eq!(harness.picture(), before);
        assert!(size == (0, 0) || asked(&harness, id) == size);
    }
}

#[test]
fn a_client_moves_and_resizes_its_window_with_a_button_that_is_held() {
    let mut harness = floating("request");
    let (client, window) = open(&mut harness, (20, 20), (40, 30), RED);
    harness.point(30.0, 25.0);
    harness.press_button(LEFT);
    let press = harness[client].last_press().expect("a button was pressed");
    harness[client].start_move(window, press);
    harness.advance(millis(20));
    assert_eq!(harness[client].pointer(), None);
    harness.point(50.0, 45.0);
    harness.advance(millis(10));
    assert_eq!(extent(&mut harness, 50), (38, 81));
    harness.release_button(LEFT);
    harness.show();
    let pointer = harness[client].pointer();
    assert_eq!(pointer, Some((Place::Main(window), (10.0, 5.0))));

    harness.point(20.0, 100.0);
    assert_eq!(harness[client].pointer(), None);
    harness.point(75.0, 60.0);
    harness.press_button(RIGHT);
    let press = harness[client].last_press().expect("a button was pressed");
    harness[client].start_resize(window, ResizeEdge::BottomRight, press);
    harness.settle();
    harness.point(95.0, 70.0);
    harness.advance(millis(10));
    assert_eq!(asked(&harness, (client, window)), (60, 40));
    harness.release_button(RIGHT);
}

#[test]
fn a_client_cannot_drag_its_window_without_a_button_that_is_held_on_it() {
    let mut harness = floating("refuse");
    let (other, foreign) = open(&mut harness, (100, 20), (40, 30), BLUE);
    let (client, window) = open(&mut harness, (20, 20), (40, 30), RED);
    let stays = |harness: &mut Harness, press, who: Id| {
        harness[who.0].start_move(who.1, press);
        harness[who.0].start_resize(who.1, ResizeEdge::Right, press);
        harness.settle();
        harness.point(60.0, 80.0);
        harness.advance(millis(20));
        assert_eq!(extent(harness, 42), (18, 141));
        assert_eq!(color(harness, 0, (25, 25)), RED);
        harness.point(30.0, 25.0);
        harness.show();
    };
    harness.point(30.0, 25.0);
    stays(&mut harness, 0, (client, window));

    harness.press_button(LEFT);
    let press = harness[client].last_press().expect("a button was pressed");
    stays(&mut harness, press, (other, foreign));
    stays(&mut harness, press + 1, (client, window));
    let edge = ResizeEdge::None;
    harness[client].start_resize(window, edge, press);
    harness.settle();
    assert!(harness[client].pointer().is_some());
    harness.release_button(LEFT);
    stays(&mut harness, press, (client, window));
    harness.press_button(LEFT);
    stays(&mut harness, press, (client, window));
}

#[test]
fn a_dragged_tile_shows_where_it_would_go_and_goes_there() {
    let (mut harness, [red, blue]) = halves("tiles");
    let before = harness.picture();
    grab(&mut harness, LEFT, (150.0, 60.0));
    harness.point(20.0, 100.0);
    harness.advance(millis(10));
    let shown = color(&mut harness, 0, (50, 20));
    assert_ne!(shown, RED);
    assert_eq!(color(&mut harness, 0, (150, 20)), BLUE);
    harness.point(150.0, 60.0);
    harness.advance(millis(10));
    assert_eq!(color(&mut harness, 0, (50, 20)), RED);
    harness.point(20.0, 100.0);
    harness.release_button(LEFT);
    obey(&mut harness, blue, BLUE);
    obey(&mut harness, red, RED);
    harness.point(150.0, 60.0);
    harness.show();
    assert_eq!(color(&mut harness, 0, (50, 20)), BLUE);
    assert_eq!(color(&mut harness, 0, (150, 20)), RED);
    assert_ne!(harness.picture(), before);
}

#[test]
fn both_tiles_follow_the_line_between_them() {
    let (mut harness, windows) = halves("line");
    grab(&mut harness, RIGHT, (110.0, 60.0));
    let before = windows.map(|id| count(&harness, id));
    for (x, line) in [(130.0, 120), (150.0, 140), (140.0, 130)] {
        harness.point(x, 60.0);
        harness.advance(millis(10));
        assert_eq!(color(&mut harness, 0, (60, 20)), RED);
        assert_eq!(color(&mut harness, 0, (line + 6, 20)), BLUE);
        assert_ne!(color(&mut harness, 0, (line - 6, 20)), BLUE);
    }
    for (id, before) in windows.into_iter().zip(before) {
        assert!(count(&harness, id) <= before + 1);
    }
    harness.release_button(RIGHT);
    harness.settle();
    assert_eq!(asked(&harness, windows[0]), (126, 116));
    assert_eq!(asked(&harness, windows[1]), (66, 116));
}

#[test]
fn a_menu_closes_when_its_window_is_dragged() {
    let mut harness = floating("menu");
    let (client, window) = open(&mut harness, (20, 20), (40, 30), RED);
    harness.point(30.0, 25.0);
    harness.press_button(RIGHT);
    let press = harness[client].last_press();
    let position = Position {
        size: (20, 20),
        area: ((0, 0), (10, 10)),
        anchor: Anchor::BottomRight,
        gravity: Gravity::BottomRight,
        adjustments: ConstraintAdjustment::empty(),
        is_reactive: false,
    };
    let popup = harness[client].open_popup(Place::Main(window), position, press);
    harness.settle();
    harness[client].draw_popup(popup, GREEN);
    harness.release_button(RIGHT);
    harness.show();
    assert!(!harness[client].is_dismissed(popup));
    grab(&mut harness, LEFT, (50.0, 45.0));
    assert!(harness[client].is_dismissed(popup));
    harness.release_button(LEFT);
}

#[test]
fn a_window_that_closes_in_the_hand_gives_the_pointer_back() {
    let mut harness = floating("close");
    let below = open(&mut harness, (100, 20), (60, 60), BLUE);
    let id = open(&mut harness, (20, 20), (40, 30), RED);
    grab(&mut harness, LEFT, (50.0, 40.0));
    harness.point(120.0, 40.0);
    harness.advance(millis(10));
    harness[id.0].destroy(id.1);
    harness.show();
    let pointer = harness[below.0].pointer();
    assert_eq!(pointer, Some((Place::Main(below.1), (20.0, 20.0))));
    harness.release_button(LEFT);
    assert_eq!(color(&mut harness, 0, (110, 30)), BLUE);
}

/// Something that happens in a random order.
fn disorder(input: &mut Unstructured<'_>, configs: &[Config; 2]) -> Result<()> {
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&configs[0]);
    let second = harness.add_output(VirtualOutput {
        position: (200, 0),
        width: 100,
        ..OUTPUT
    });
    let mut has_second = true;
    let clients = [harness.connect(), harness.connect()];
    let mut windows: Vec<Id> = Vec::new();
    let mut held = Vec::new();
    while !input.is_empty() {
        let some = |input: &mut Unstructured<'_>, windows: &[Id]| {
            let is_there = !windows.is_empty();
            is_there.then(|| input.choose(windows).copied()).transpose()
        };
        match input.int_in_range(0..=15_u8)? {
            0..=4 => {
                let [x, y] = [input.int_in_range(-5..=305)?, input.int_in_range(-5..=125)?];
                harness.point(f64::from(x), f64::from(y));
            }
            5 | 6 => {
                let button = *input.choose(&[LEFT, RIGHT])?;
                if let Some(place) = held.iter().position(|it| *it == button) {
                    held.remove(place);
                    harness.release_button(button);
                } else {
                    let is_bound = input.ratio(2, 3)?;
                    if is_bound {
                        harness.press(SUPER);
                    }
                    held.push(button);
                    harness.press_button(button);
                    if is_bound {
                        harness.release(SUPER);
                    }
                }
            }
            7 => {
                let client = *input.choose(&clients)?;
                let id = (client, harness[client].open_window());
                harness.settle();
                let size = asked(&harness, id);
                let size = if size.0 == 0 { (50, 40) } else { size };
                draw(&mut harness, id, size, RED);
                windows.push(id);
            }
            8 => {
                if let Some(id) = some(input, &windows)? {
                    windows.retain(|it| *it != id);
                    harness[id.0].destroy(id.1);
                }
            }
            9..=11 => {
                if let Some(id) = some(input, &windows)? {
                    let (width, height) = asked(&harness, id);
                    let size = match (width, height) {
                        (0, _) => (30, 30),
                        size if input.ratio(1, 3)? => (size.0 / 7 * 7 + 1, size.1 / 7 * 7 + 1),
                        size => size,
                    };
                    draw(&mut harness, id, size, BLUE);
                }
            }
            12 => {
                if let Some((client, window)) = some(input, &windows)?
                    && let Some(press) = harness[client].last_press()
                {
                    if input.arbitrary()? {
                        harness[client].start_move(window, press);
                    } else {
                        harness[client].start_resize(window, ResizeEdge::TopLeft, press);
                    }
                    harness.settle();
                }
            }
            13 => harness.act(match input.int_in_range(0..=3_u8)? {
                0 => Action::Float {
                    window: None,
                    command: FloatCommand::Set(transom_core::Switch::Toggle),
                },
                1 => Action::SetState {
                    window: None,
                    state: WindowState::Maximized,
                    switch: transom_core::Switch::Toggle,
                },
                2 => Action::SetState {
                    window: None,
                    state: WindowState::Fullscreen,
                    switch: transom_core::Switch::Toggle,
                },
                _ => Action::ShowWorkspace(transom_core::WorkspaceRef::Next),
            }),
            14 if input.ratio(1, 8)? && has_second => {
                has_second = false;
                harness.remove_output(second);
            }
            14 => harness.configure(input.choose(configs)?),
            _ => harness.advance(millis(input.int_in_range(1..=200)?)),
        }
    }
    for button in held {
        harness.release_button(button);
    }
    harness.advance(millis(500));
    for id in windows {
        assert!(!is_resizing(&harness, id), "a resize did not end");
        let (width, height) = asked(&harness, id);
        if width > 0 {
            draw(&mut harness, id, (width, height), BLUE);
        }
    }
    harness.show();
    let output = harness.first_output();
    assert_eq!(harness.visible(output), harness.full_redraw(output));
    let locate = |harness: &Harness| clients.map(|client| harness[client].pointer().is_some());
    harness.point(5.0, 5.0);
    let [r, g, b, _] = harness.picture().pixel(100, 60);
    harness.point(100.0, 60.0);
    assert!([r, g, b] != BLUE || locate(&harness) != [false; 2]);
    Ok(())
}

#[test]
fn no_order_of_events_leaves_a_window_in_the_hand() {
    let configs = ["tile", "floating"].map(|layout| {
        let name = format!("random-{layout}");
        load(&name, &format!("layout.usual = {layout}"))
    });
    arbtest::arbtest(|input| disorder(input, &configs)).budget_ms(3_000);
}

#[test]
fn a_window_of_a_scratch_workspace_stays_bright_while_it_is_moved() {
    let mut harness = Harness::new(OUTPUT);
    let text = "layout.usual = floating\nscratch_workspace music {}\n";
    harness.configure(&load("scratch", text));
    harness.act(Action::ShowScratchWorkspace {
        name: "music".into(),
        switch: Switch::On,
    });
    open(&mut harness, (20, 20), (60, 40), RED);
    grab(&mut harness, LEFT, (50.0, 40.0));
    harness.point(80.0, 50.0);
    harness.show();
    assert_eq!(color(&mut harness, 0, (100, 65)), RED);
}
