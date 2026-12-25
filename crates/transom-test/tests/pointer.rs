//! Where the pointer goes, and how it looks.

use std::{collections::BTreeSet, fs, path::Path, time::Duration};

use arbtest::arbitrary::{Result, Unstructured};
use transom_config::Config;
use transom_test::{
    ClientId, Harness, OutputId, Place, PointerEvent, Scroll, ScrollAxis, ScrollSource, Shape,
    VirtualOutput, Window,
};

const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;
const A: u32 = 30;
const SHIFT: u32 = 42;
const SUPER: u32 = 125;

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const GREEN: [u8; 3] = [0, 255, 0];
const BACKGROUND: [u8; 4] = [0, 0, 0, 255];

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 100,
    height: 60,
    scale: 1.0,
    refresh: 100_000,
};

/// Two windows share the output, with a line of two pixels around each.
const HALVES: &str = "layout { usual = tile, border = 2, gaps { inner = 0, outer = 0 }, \
                      tile { share = 0.5 } }\n";

fn opaque([r, g, b]: [u8; 3]) -> [u8; 4] {
    [r, g, b, 255]
}

fn millis(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

fn load(name: &str, text: &str) -> Config {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("pointer-{name}.stav"));
    fs::write(&path, text).expect("the directory for tests can be written");
    transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"))
}

/// Two windows share the output. `text` is added to the configuration, and
/// `name` tells its file from those of other tests.
fn halves(name: &str, text: &str) -> Harness {
    halves_on(OUTPUT, name, text)
}

fn halves_on(output: VirtualOutput, name: &str, text: &str) -> Harness {
    let mut harness = Harness::new(output);
    harness.configure(&load(name, &format!("{HALVES}{text}")));
    harness
}

/// Opens a window that has the size it is given.
fn open(harness: &mut Harness, client: ClientId, color: [u8; 3]) -> Window {
    let window = harness[client].open_window();
    harness.settle();
    fill(harness, client, window, color);
    window
}

fn fill(harness: &mut Harness, client: ClientId, window: Window, color: [u8; 3]) {
    let size = harness[client].configure(window).expect("it is configured");
    harness[client].acknowledge(window);
    harness[client].draw(window, size.width, size.height, color);
    harness.settle();
}

/// One client with a window on the left and another one with a window on the
/// right. Both can be seen.
fn two(harness: &mut Harness) -> [(ClientId, Window); 2] {
    let windows = [RED, BLUE].map(|color| {
        let client = harness.connect();
        (client, open(harness, client, color))
    });
    for ((client, window), color) in windows.into_iter().zip([RED, BLUE]) {
        fill(harness, client, window, color);
    }
    harness.show();
    let at_left = harness.picture().pixel(10, 30);
    let mut windows = windows;
    if at_left != opaque(RED) {
        windows.reverse();
    }
    for (client, _) in windows {
        harness[client].take_pointer_events();
    }
    windows
}

fn at(harness: &Harness, (client, window): (ClientId, Window)) -> Option<(f64, f64)> {
    let (place, position) = harness[client].pointer()?;
    (place == Place::Main(window)).then_some(position)
}

#[test]
fn a_window_learns_everything_about_the_pointer_in_its_order() {
    let mut harness = halves("order", "");
    let [left, right] = two(&mut harness);
    harness.point(10.0, 20.0);
    harness.point(12.5, 20.25);
    harness.press_button(LEFT);
    harness.press_button(RIGHT);
    harness.release_button(LEFT);
    harness.scroll(Scroll::steps(0, 2));
    harness.release_button(RIGHT);
    harness.point(60.0, 20.0);
    assert_eq!(
        harness[left.0].take_pointer_events(),
        [
            PointerEvent::Entered(Place::Main(left.1), (8.0, 18.0)),
            PointerEvent::Moved((10.5, 18.25)),
            PointerEvent::Pressed(LEFT),
            PointerEvent::Pressed(RIGHT),
            PointerEvent::Released(LEFT),
            PointerEvent::Scrolled(Scroll::steps(0, 2)),
            PointerEvent::Released(RIGHT),
            PointerEvent::Left,
        ]
    );
    assert_eq!(at(&harness, right), Some((8.0, 18.0)));
}

#[test]
fn a_window_gets_all_details_of_scrolling() {
    let mut harness = halves("scrolling", "");
    let [left, _] = two(&mut harness);
    harness.point(10.0, 20.0);
    harness[left.0].take_pointer_events();
    let fine = Scroll {
        source: ScrollSource::Wheel,
        y: ScrollAxis {
            distance: 1.875,
            turned: 15,
            is_inverted: true,
            ..ScrollAxis::default()
        },
        ..Scroll::default()
    };
    let fingers = Scroll {
        source: ScrollSource::Finger,
        x: ScrollAxis {
            distance: -3.5,
            ..ScrollAxis::default()
        },
        y: ScrollAxis {
            distance: 7.25,
            ..ScrollAxis::default()
        },
    };
    let end = ScrollAxis {
        is_over: true,
        ..ScrollAxis::default()
    };
    let lifted = Scroll {
        source: ScrollSource::Finger,
        x: end,
        y: end,
    };
    for scroll in [fine, fingers, lifted] {
        harness.scroll(scroll);
        let events = harness[left.0].take_pointer_events();
        assert_eq!(events, [PointerEvent::Scrolled(scroll)]);
    }
}

#[test]
fn a_click_hits_what_the_visible_frame_shows() {
    let mut harness = halves("visible", "");
    let [left, _] = two(&mut harness);
    harness.point(10.0, 20.0);
    harness.show();
    harness[left.0].set_input(left.1, Some(((30, 0), (10, 60))));
    harness[left.0].commit(left.1);
    harness.settle();
    harness.press_button(LEFT);
    harness.release_button(LEFT);
    let events = harness[left.0].take_pointer_events();
    assert_eq!(
        events[1..],
        [PointerEvent::Pressed(LEFT), PointerEvent::Released(LEFT)]
    );
    harness.show();
    assert_eq!(at(&harness, left), None);
    harness.point(33.0, 20.0);
    assert_eq!(at(&harness, left), Some((31.0, 18.0)));
}

#[test]
fn a_child_gets_the_pointer_beyond_its_window() {
    let mut harness = halves("child", "");
    let [left, right] = two(&mut harness);
    harness[right.0].add_child(right.1, (-20, 10), (40, 10), GREEN);
    harness[right.0].set_geometry(right.1, (0, 0), (46, 56));
    fill(&mut harness, right.0, right.1, BLUE);
    harness.show();
    for (x, position) in [(40.0, (8.0, 3.0)), (60.0, (28.0, 3.0))] {
        harness.point(x, 15.0);
        let child = Place::Child(right.1);
        assert_eq!(harness[right.0].pointer(), Some((child, position)));
    }
    harness.point(60.0, 25.0);
    assert_eq!(at(&harness, right), Some((8.0, 23.0)));
    harness.point(40.0, 25.0);
    assert_eq!(at(&harness, left), Some((38.0, 23.0)));
}

#[test]
fn a_child_moves_only_when_its_window_commits() {
    let mut harness = halves("moving", "");
    let [_, (client, window)] = two(&mut harness);
    harness[client].add_child(window, (0, 0), (40, 40), GREEN);
    fill(&mut harness, client, window, BLUE);
    harness[client].free_child(window);
    harness.show();
    harness.point(80.0, 32.0);
    let child = Place::Child(window);
    assert_eq!(harness[client].pointer(), Some((child, (28.0, 30.0))));

    harness[client].move_child(window, (20, 10));
    harness[client].commit_child(window);
    harness.settle();
    harness.show();
    assert_eq!(harness[client].pointer(), Some((child, (28.0, 30.0))));

    harness[client].commit(window);
    harness.settle();
    harness.show();
    assert_eq!(harness[client].pointer(), Some((child, (8.0, 20.0))));
}

#[test]
fn a_held_button_keeps_the_pointer_at_its_window() {
    let mut harness = halves("held", "");
    let [left, right] = two(&mut harness);
    harness.point(10.0, 20.0);
    harness.press_button(LEFT);
    harness.point(80.0, 10.0);
    assert_eq!(at(&harness, left), Some((78.0, 8.0)));
    harness.press_button(RIGHT);
    harness.release_button(LEFT);
    assert_eq!(at(&harness, left), Some((78.0, 8.0)));
    assert_eq!(harness[right.0].take_pointer_events(), []);
    harness.release_button(RIGHT);
    assert_eq!(at(&harness, left), None);
    assert_eq!(at(&harness, right), Some((28.0, 8.0)));
}

#[test]
fn nobody_learns_about_a_button_whose_window_is_gone() {
    type Leave = fn(&mut Harness, (ClientId, Window));
    let ways: [Leave; 3] = [
        |harness, (client, window)| harness[client].destroy(window),
        |harness, (client, window)| harness[client].unmap(window),
        |harness, (client, _)| harness[client].crash(),
    ];
    for leave in ways {
        let mut harness = halves("gone", "");
        let [left, right] = two(&mut harness);
        harness.point(10.0, 20.0);
        harness.press_button(LEFT);
        leave(&mut harness, left);
        harness.show();
        fill(&mut harness, right.0, right.1, BLUE);
        harness.show();
        harness.point(20.0, 20.0);
        harness.scroll(Scroll::steps(0, 1));
        let owner = harness[left.0].pointer();
        assert!(owner.is_none() || harness[left.0].is_lost());
        harness.release_button(LEFT);
        assert_eq!(
            harness[right.0].take_pointer_events(),
            [PointerEvent::Entered(Place::Main(right.1), (18.0, 18.0))]
        );
        harness.press_button(LEFT);
        assert_eq!(harness[right.0].held_buttons(), &BTreeSet::from([LEFT]));
    }
}

#[test]
fn a_window_gets_a_resting_pointer_when_it_appears_below_it() {
    let mut harness = halves("resting", "");
    harness.point(10.0, 20.0);
    let client = harness.connect();
    let window = open(&mut harness, client, RED);
    harness.show();
    assert_eq!(at(&harness, (client, window)), Some((8.0, 18.0)));
}

#[test]
fn a_click_gives_the_keyboard_before_the_window_learns_about_the_button() {
    let mut harness = halves("click", "");
    let windows = two(&mut harness);
    for (x, (client, window)) in [(10.0, windows[0]), (60.0, windows[1]), (10.0, windows[0])] {
        harness.point(x, 20.0);
        harness.press_button(LEFT);
        assert_eq!(harness[client].keyboard_focus(), Some(Place::Main(window)));
        harness.release_button(LEFT);
    }
    harness.point(51.0, 20.0);
    harness.press_button(LEFT);
    let (client, window) = windows[1];
    assert_eq!(harness[client].keyboard_focus(), Some(Place::Main(window)));
}

#[test]
fn the_focus_follows_a_pointer_that_moves_and_not_one_that_rests() {
    let mut harness = halves("follow", "focus_follows_pointer = true\n");
    let [left, right] = two(&mut harness);
    harness.point(60.0, 20.0);
    assert_eq!(
        harness[right.0].keyboard_focus(),
        Some(Place::Main(right.1))
    );
    harness.point(10.0, 20.0);
    assert_eq!(harness[left.0].keyboard_focus(), Some(Place::Main(left.1)));
    let client = harness.connect();
    let window = open(&mut harness, client, GREEN);
    harness.show();
    assert_eq!(harness[client].keyboard_focus(), Some(Place::Main(window)));
}

#[test]
fn a_bind_takes_a_button_away_from_the_window() {
    let binds = "binds.\"Mod+MouseLeft\" = spawn([\"menu\"])\n";
    let mut harness = halves("button-bind", binds);
    let [left, _] = two(&mut harness);
    harness.point(10.0, 20.0);
    harness[left.0].take_pointer_events();
    harness.press(SUPER);
    harness.press_button(LEFT);
    harness.release(SUPER);
    harness.release_button(LEFT);
    assert_eq!(harness.take_starts().len(), 1);
    assert_eq!(harness[left.0].take_pointer_events(), []);
    harness.press_button(LEFT);
    let events = harness[left.0].take_pointer_events();
    assert_eq!(events, [PointerEvent::Pressed(LEFT)]);
}

#[test]
fn a_bind_runs_once_for_every_whole_step_of_a_wheel() {
    let binds = "binds.\"Mod+ScrollDown\" = spawn([\"down\"])\n";
    let mut harness = halves("wheel-bind", binds);
    let [left, _] = two(&mut harness);
    harness.point(10.0, 20.0);
    harness[left.0].take_pointer_events();
    let eighth = Scroll {
        y: ScrollAxis {
            distance: 1.875,
            turned: 15,
            ..ScrollAxis::default()
        },
        ..Scroll::default()
    };
    harness.press(SUPER);
    for _ in 0..12 {
        harness.scroll(eighth);
    }
    assert_eq!(harness.take_starts().len(), 1);
    harness.scroll(Scroll::steps(0, 3));
    assert_eq!(harness.take_starts().len(), 3);
    assert_eq!(harness[left.0].take_pointer_events(), []);
    harness.scroll(Scroll::steps(0, -1));
    harness.release(SUPER);
    harness.scroll(eighth);
    assert_eq!(harness.take_starts().len(), 0);
    let events = harness[left.0].take_pointer_events();
    assert_eq!(
        events,
        [
            PointerEvent::Scrolled(Scroll::steps(0, -1)),
            PointerEvent::Scrolled(eighth),
        ]
    );
}

#[test]
fn the_pointer_stays_where_an_output_is() {
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&load(
        "outputs",
        "layout { usual = monocle, border = 0, gaps { inner = 0, outer = 0 } }",
    ));
    let first = harness.connect();
    let window = open(&mut harness, first, RED);
    let output = harness.add_output(VirtualOutput {
        position: (100, 40),
        width: 60,
        height: 60,
        scale: 1.5,
        refresh: 100_000,
    });
    harness.show();
    harness.point(-50.0, 500.0);
    assert_eq!(at(&harness, (first, window)), Some((0.0, 59.0)));
    harness.point(110.0, 10.0);
    assert_eq!(at(&harness, (first, window)), Some((99.0, 10.0)));
    harness.point(130.0, 60.0);
    harness.press_button(LEFT);
    harness.release_button(LEFT);
    let second = harness.connect();
    let other = open(&mut harness, second, GREEN);
    harness.show();
    assert_eq!(at(&harness, (second, other)), Some((30.0, 20.0)));
    harness.remove_output(output);
    harness.settle();
    fill(&mut harness, second, other, GREEN);
    harness.show();
    let owners = [(first, window), (second, other)];
    let positions = owners.map(|owner| at(&harness, owner));
    assert!(positions.contains(&Some((99.0, 59.0))), "{positions:?}");
}

#[test]
fn the_cursor_is_seen_at_once_when_it_leaves_an_output_that_is_gone() {
    let mut harness = Harness::new(OUTPUT);
    let first = harness.first_output();
    let output = harness.add_output(VirtualOutput {
        position: (100, 0),
        ..OUTPUT
    });
    harness.point(150.0, 30.0);
    harness.show();
    let without = harness.visible(first);
    harness.remove_output(output);
    harness.show();
    assert_ne!(harness.visible(first), without);
}

/// Everything that is not the background, as its left, top, right and bottom
/// edge.
fn seen(harness: &mut Harness, color: [u8; 3]) -> Option<[usize; 4]> {
    let picture = harness.picture();
    let pixels = (0..60).flat_map(|y| (0..100).map(move |x| (x, y)));
    let mut pixels = pixels.filter(|(x, y)| picture.pixel(*x, *y) == opaque(color));
    let (x, y) = pixels.next()?;
    Some(pixels.fold(
        [x, y, x + 1, y + 1],
        |[left, top, right, bottom], (x, y)| {
            [left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1)]
        },
    ))
}

#[test]
fn the_cursor_of_a_client_points_with_its_hotspot_at_every_scale() {
    for (scale, area) in [(1.0, [36, 28, 44, 36]), (2.0, [34, 26, 50, 42])] {
        let output = VirtualOutput { scale, ..OUTPUT };
        let mut harness = halves_on(output, "hotspot", "");
        let client = harness.connect();
        open(&mut harness, client, RED);
        harness.show();
        harness.point(40.0 / scale, 32.0 / scale);
        let hotspot = if scale == 1.0 { (4, 4) } else { (3, 3) };
        harness[client].draw_cursor(8, GREEN, hotspot);
        assert_eq!(seen(&mut harness, GREEN), Some(area));
        harness.point(41.0 / scale, 32.0 / scale);
        let [left, top, right, bottom] = area;
        let moved = Some([left + 1, top, right + 1, bottom]);
        assert_eq!(seen(&mut harness, GREEN), moved);
    }
}

#[test]
fn a_cursor_that_moves_its_content_still_points_at_the_same_place() {
    let mut harness = halves("offset", "");
    let client = harness.connect();
    open(&mut harness, client, RED);
    harness.show();
    harness.point(40.0, 32.0);
    harness[client].draw_cursor(8, GREEN, (4, 4));
    harness.show();
    let frames = harness[client].cursor_frames();
    assert_eq!(frames, 1, "it can go on with its animation");
    harness[client].redraw_cursor(12, GREEN, (-2, -2));
    assert_eq!(seen(&mut harness, GREEN), Some([34, 26, 46, 38]));
}

#[test]
fn a_client_can_hide_the_cursor_only_while_it_has_the_pointer() {
    let mut harness = halves("hidden", "");
    let client = harness.connect();
    open(&mut harness, client, RED);
    harness.show();
    let without = harness.picture();
    harness.point(40.0, 32.0);
    assert_ne!(harness.picture(), without);
    harness[client].hide_cursor();
    assert_eq!(harness.picture(), without);
    harness.point(1.0, 1.0);
    assert_ne!(harness.picture(), without);
    harness[client].hide_cursor();
    assert_ne!(harness.picture(), without);
}

#[test]
fn the_cursor_hides_while_typing_and_after_a_while() {
    let text = "cursor { hide_when_typing = true, hide_after_ms = 1000 }\n";
    let mut harness = halves("hiding", text);
    let client = harness.connect();
    open(&mut harness, client, RED);
    harness.show();
    let without = harness.picture();
    harness.point(40.0, 32.0);
    let with = harness.picture();
    assert_ne!(with, without);
    harness.tap(&[SHIFT]);
    assert_eq!(harness.picture(), with);
    harness.tap(&[A]);
    assert_eq!(harness.picture(), without);
    harness.point(40.0, 32.0);
    assert_eq!(harness.picture(), with);
    harness.advance(millis(900));
    harness.scroll(Scroll::steps(0, 1));
    harness.advance(millis(900));
    assert_eq!(harness.picture(), with);
    harness.advance(millis(200));
    assert_eq!(harness.picture(), without);
}

/// Writes a cursor in the format of its themes. Every picture is a square with
/// one color, given as its size, its color and its time.
fn write_cursor(theme: &Path, name: &str, pictures: &[(u32, [u8; 3], u32)]) {
    let count = u32::try_from(pictures.len()).expect("there are few pictures");
    let mut table = vec![u32::from_le_bytes(*b"Xcur"), 16, 0x1_0000, count];
    let mut content = Vec::new();
    for (size, [r, g, b], delay) in pictures {
        let start = (4 + count * 3) * 4 + u32::try_from(content.len() * 4).expect("it is small");
        table.extend([0xfffd_0002, *size, start]);
        let hotspot = size / 4;
        content.extend([
            36,
            0xfffd_0002,
            *size,
            1,
            *size,
            *size,
            hotspot,
            hotspot,
            *delay,
        ]);
        let color = u32::from_be_bytes([255, *r, *g, *b]);
        content.extend((0..size * size).map(|_| color));
    }
    let numbers = table.into_iter().chain(content);
    let bytes: Vec<u8> = numbers.flat_map(u32::to_le_bytes).collect();
    fs::create_dir_all(theme.join("cursors")).expect("the directory can be created");
    fs::write(theme.join("cursors").join(name), bytes).expect("the file can be written");
}

#[test]
fn a_theme_gives_the_cursor_that_a_client_asks_for_at_every_scale() {
    let themes = Path::new(env!("CARGO_TARGET_TMPDIR")).join("themes-scale");
    write_cursor(
        &themes.join("Base"),
        "left_ptr",
        &[(12, GREEN, 0), (16, GREEN, 0)],
    );
    write_cursor(
        &themes.join("Mine"),
        "pointer",
        &[(12, BLUE, 0), (16, BLUE, 0)],
    );
    let index = "[Icon Theme]\nInherits = Base\n";
    fs::write(themes.join("Mine/index.theme"), index).expect("the file can be written");
    for (scale, side, offset) in [(1.0, 12, 3), (1.25, 15, 4), (2.0, 24, 6)] {
        let output = VirtualOutput { scale, ..OUTPUT };
        let mut harness = Harness::new(output);
        harness.use_cursor_themes(themes.clone());
        let text = format!("{HALVES}cursor {{ theme = \"Mine\", size = 12 }}\n");
        harness.configure(&load("theme", &text));
        let client = harness.connect();
        open(&mut harness, client, RED);
        harness.show();
        harness.point(40.0 / scale, 32.0 / scale);
        let area = [
            40 - offset,
            32 - offset,
            40 - offset + side,
            32 - offset + side,
        ];
        assert_eq!(
            seen(&mut harness, GREEN),
            Some(area),
            "at a scale of {scale}"
        );
        harness[client].choose_cursor(Shape::Pointer);
        assert_eq!(
            seen(&mut harness, BLUE),
            Some(area),
            "at a scale of {scale}"
        );
        assert_eq!(seen(&mut harness, GREEN), None);
        harness[client].choose_cursor(Shape::Crosshair);
        assert_eq!(
            seen(&mut harness, GREEN),
            Some(area),
            "at a scale of {scale}"
        );
    }
}

#[test]
fn the_cursor_shows_that_something_is_dragged() {
    let themes = Path::new(env!("CARGO_TARGET_TMPDIR")).join("themes-carry");
    let theme = themes.join("default");
    write_cursor(&theme, "default", &[(24, GREEN, 0)]);
    write_cursor(&theme, "grabbing", &[(24, BLUE, 0)]);
    let mut harness = Harness::new(OUTPUT);
    harness.use_cursor_themes(themes);
    let client = harness.connect();
    let window = open(&mut harness, client, RED);
    harness.show();
    harness.point(40.0, 32.0);
    harness.press_button(LEFT);
    let contents = [("text/plain", "hello".into())];
    harness[client].start_carrying(window, &contents, None);
    harness.settle();
    assert!(seen(&mut harness, BLUE).is_some());
    harness.release_button(LEFT);
    assert_eq!(seen(&mut harness, BLUE), None);
    assert!(seen(&mut harness, GREEN).is_some());
}

#[test]
fn an_animated_cursor_changes_in_its_time() {
    let themes = Path::new(env!("CARGO_TARGET_TMPDIR")).join("themes-animated");
    let pictures = [(24, GREEN, 100), (24, BLUE, 200)];
    write_cursor(&themes.join("default"), "default", &pictures);
    let mut harness = Harness::new(OUTPUT);
    harness.use_cursor_themes(themes);
    harness.point(40.0, 32.0);
    harness.advance(millis(50));
    let output = harness.first_output();
    let mut colors = Vec::new();
    for _ in 0..6 {
        colors.push(harness.visible(output).pixel(40, 32));
        harness.advance(millis(100));
    }
    assert_eq!(colors, [GREEN, BLUE, BLUE, GREEN, BLUE, BLUE].map(opaque));
    let drawn = harness.counts(output).drawn;
    harness.advance(millis(300));
    assert_eq!(harness.counts(output).drawn - drawn, 2);
}

#[test]
fn a_cursor_leaves_no_trace_on_any_output() {
    let mut harness = Harness::new(OUTPUT);
    let first = harness.first_output();
    let second = harness.add_output(VirtualOutput {
        position: (100, 0),
        scale: 1.5,
        ..OUTPUT
    });
    let blank = |harness: &mut Harness, output: OutputId| {
        let picture = harness.visible(output);
        let mut pixels = (0..60).flat_map(|y| (0..100).map(move |x| (x, y)));
        pixels.all(|(x, y)| picture.pixel(x, y) == BACKGROUND)
    };
    for (x, on_first, on_second) in [
        (50.0, true, false),
        (95.0, true, true),
        (140.0, false, true),
        (99.0, true, true),
        (30.0, true, false),
    ] {
        harness.point(x, 20.0);
        harness.show();
        for (output, is_seen) in [(first, on_first), (second, on_second)] {
            assert_eq!(blank(&mut harness, output), !is_seen, "at {x}");
            assert_eq!(harness.visible(output), harness.full_redraw(output));
        }
    }
}

#[test]
fn a_moving_pointer_costs_one_frame_for_each_refresh() {
    let mut harness = halves("frames", "");
    let [left, _] = two(&mut harness);
    let output = harness.first_output();
    let before = harness.counts(output).drawn;
    for step in 0..100_u32 {
        harness.point(10.0 + f64::from(step) / 4.0, 20.0);
        harness.advance(millis(1));
    }
    let drawn = harness.counts(output).drawn - before;
    assert!((9..=12).contains(&drawn), "{drawn} frames in ten refreshes");
    let events = harness[left.0].take_pointer_events();
    assert_eq!(events.len(), 100, "no movement is lost");
}

/// Something that happens in a random order.
fn disorder(input: &mut Unstructured<'_>, config: &Config) -> Result<()> {
    let mut harness = Harness::new(OUTPUT);
    harness.configure(config);
    let clients = [harness.connect(), harness.connect()];
    let mut windows: Vec<(ClientId, Window)> = Vec::new();
    let mut held = BTreeSet::new();
    while !input.is_empty() {
        let window = |input: &mut Unstructured<'_>, windows: &[(ClientId, Window)]| {
            let is_there = !windows.is_empty();
            is_there.then(|| input.choose(windows).copied()).transpose()
        };
        match input.int_in_range(0..=9_u8)? {
            0 | 1 => {
                let [x, y] = [input.int_in_range(-5..=105)?, input.int_in_range(-5..=65)?];
                harness.point(f64::from(x), f64::from(y));
            }
            2 | 3 => {
                let button = *input.choose(&[LEFT, RIGHT])?;
                if held.remove(&button) {
                    harness.release_button(button);
                } else {
                    held.insert(button);
                    harness.press_button(button);
                }
            }
            4 => {
                let client = *input.choose(&clients)?;
                windows.push((client, open(&mut harness, client, RED)));
            }
            5 => {
                if let Some((client, window)) = window(input, &windows)? {
                    windows.retain(|it| *it != (client, window));
                    harness[client].destroy(window);
                }
            }
            6 => {
                if let Some((client, window)) = window(input, &windows)? {
                    fill(&mut harness, client, window, BLUE);
                }
            }
            7 => {
                if let Some((client, window)) = window(input, &windows)? {
                    let part = input.arbitrary::<bool>()?.then_some(((5, 5), (20, 20)));
                    harness[client].set_input(window, part);
                    harness[client].commit(window);
                }
            }
            8 => harness.tap(&[SUPER, A]),
            _ => harness.advance(millis(input.int_in_range(1..=30)?)),
        }
        let owners = clients.map(|client| harness[client].pointer().is_some());
        assert_ne!(owners, [true, true], "two clients have the pointer");
    }
    for button in held {
        harness.release_button(button);
    }
    harness.advance(millis(500));
    for client in clients {
        assert!(harness[client].held_buttons().is_empty());
    }
    let output = harness.first_output();
    assert_eq!(harness.visible(output), harness.full_redraw(output));
    Ok(())
}

#[test]
fn no_order_of_events_leaves_a_button_behind_in_a_window() {
    let config = load("random", &format!("{HALVES}focus_follows_pointer = true\n"));
    arbtest::arbtest(|input| disorder(input, &config)).budget_ms(3_000);
}
