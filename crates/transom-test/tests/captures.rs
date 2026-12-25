//! Programs take pictures of outputs.

use std::{fs, path::Path, time::Duration};

use transom_config::Config;
use transom_test::{
    ClientId, Edges, Harness, KeyboardInteractivity, Layer, OutputId, Panel, PanelWish, Part, Shot,
    ShotAnswer, Transform, Viewer, VirtualMonitor, VirtualOutput, Window,
};
use wayland_client::protocol::wl_shm::Format;

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255, 255, 255];
const BLACK: [u8; 3] = [0, 0, 0];

/// What hides something.
const BOX: [u8; 3] = [31, 31, 36];

const REFRESH: Duration = Duration::from_millis(10);

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 200,
    height: 120,
    scale: 1.0,
    refresh: 100_000,
};

const SETTINGS: &str = r#"
layout { usual = tile, border = 0, gaps { inner = 0, outer = 0 }, tile { share = 0.5 } }
rules = [{ windows = [{ app_id = "secret" }], live = { hide_from = streams } }]
"#;

/// A square in the upper left corner.
const NOTE: PanelWish = PanelWish {
    layer: Layer::Top,
    size: (20, 10),
    edges: Edges::Top.union(Edges::Left),
    zone: 0,
    zone_edge: None,
    margins: [0; 4],
    keyboard: KeyboardInteractivity::None,
};

fn load(name: &str, more: &str) -> Config {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("captures-{name}.stav"));
    fs::write(&path, format!("{SETTINGS}{more}")).expect("the directory for tests can be written");
    transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"))
}

fn start(name: &str) -> Harness {
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&load(name, ""));
    harness
}

/// Opens a window that fills its place.
fn open(harness: &mut Harness, app_id: &str, color: [u8; 3]) -> (ClientId, Window) {
    let client = harness.connect();
    let window = harness[client].create_window();
    harness[client].set_app_id(window, app_id);
    harness[client].commit(window);
    harness.settle();
    fill(harness, (client, window), color);
    harness.show();
    (client, window)
}

fn fill(harness: &mut Harness, (client, window): (ClientId, Window), color: [u8; 3]) {
    harness[client].acknowledge(window);
    let size = harness[client].configure(window).expect("it has a size");
    harness[client].draw(window, size.width, size.height, color);
    harness.settle();
}

fn put_note(harness: &mut Harness, color: [u8; 3]) -> (ClientId, Panel) {
    let client = harness.connect();
    let note = harness[client].open_panel(None, NOTE);
    harness.settle();
    harness[client].draw_panel(note, color);
    harness.show();
    (client, note)
}

/// Asks for a picture and lets the compositor copy it.
fn shoot(harness: &mut Harness, client: ClientId, part: Option<Part>, waits: bool) -> Shot {
    let shot = harness[client].take_shot(0, part, false);
    harness.settle();
    harness[client].copy_shot(shot, waits);
    harness.settle();
    shot
}

fn is_ready(harness: &Harness, client: ClientId, shot: Shot) -> bool {
    matches!(
        harness[client].shot_answer(shot),
        Some(ShotAnswer::Ready(_))
    )
}

/// The parts that changed, once the picture is there.
fn changes(harness: &Harness, client: ClientId, shot: Shot) -> Vec<Part> {
    match harness[client].shot_answer(shot) {
        Some(ShotAnswer::Ready(changes)) => changes.clone(),
        answer => panic!("there is no picture: {answer:?}"),
    }
}

/// Compares a picture without turns with what a stream should show.
fn assert_complete(harness: &mut Harness, client: ClientId, shot: Shot, output: OutputId) {
    let right = harness.redraw_for(output, Viewer::Stream);
    let (width, height) = harness[client].shot_size(shot).expect("the size is known");
    assert_eq!((width as usize, height as usize), right.size());
    for (x, y) in (0..width).flat_map(|x| (0..height).map(move |y| (x, y))) {
        let [r, g, b, _] = right.pixel(x as usize, y as usize);
        assert_eq!(
            harness[client].shot_pixel(shot, (x, y)),
            [r, g, b],
            "{x}, {y}"
        );
    }
}

#[test]
fn a_picture_is_complete_and_comes_at_once() {
    for waits in [false, true] {
        let mut harness = start("complete");
        open(&mut harness, "a", RED);
        open(&mut harness, "b", GREEN);
        put_note(&mut harness, BLUE);
        let viewer = harness.connect();
        let shot = shoot(&mut harness, viewer, None, waits);
        let expected = match waits {
            true => vec![((0, 0), (200, 120))],
            false => Vec::new(),
        };
        assert_eq!(changes(&harness, viewer, shot), expected);
        let output = harness.first_output();
        assert_complete(&mut harness, viewer, shot, output);
        assert_eq!(harness[viewer].shot_pixel(shot, (150, 60)), GREEN);
    }
}

#[test]
fn a_program_that_waits_for_changes_gets_nothing_until_something_changes() {
    let mut harness = start("changes");
    open(&mut harness, "a", RED);
    let (panels, note) = put_note(&mut harness, BLUE);
    let viewer = harness.connect();
    shoot(&mut harness, viewer, None, true);
    harness.advance(REFRESH * 4);

    let shot = shoot(&mut harness, viewer, None, true);
    harness.advance(Duration::from_secs(5));
    assert_eq!(harness[viewer].shot_answer(shot), None);

    harness[panels].draw_panel(note, WHITE);
    harness.show();
    assert_eq!(changes(&harness, viewer, shot), [((0, 0), (20, 10))]);
    let output = harness.first_output();
    assert_complete(&mut harness, viewer, shot, output);
}

#[test]
fn a_change_between_two_pictures_is_in_the_second_one() {
    let mut harness = start("between");
    open(&mut harness, "a", RED);
    let (panels, note) = put_note(&mut harness, BLUE);
    let viewer = harness.connect();
    for waits in [true, false] {
        shoot(&mut harness, viewer, None, waits);
        for color in [WHITE, GREEN] {
            harness[panels].draw_panel(note, color);
            harness.show();
        }
        harness.advance(REFRESH * 3);
        let shot = shoot(&mut harness, viewer, None, true);
        assert_eq!(changes(&harness, viewer, shot), [((0, 0), (20, 10))]);
        assert_eq!(harness[viewer].shot_pixel(shot, (5, 5)), GREEN);
        harness[panels].draw_panel(note, BLUE);
        harness.show();
        harness.advance(REFRESH * 3);
    }
}

#[test]
fn a_program_gets_no_more_pictures_than_the_output_shows() {
    let mut harness = start("pace");
    open(&mut harness, "a", RED);
    let viewer = harness.connect();
    let other = harness.connect();
    shoot(&mut harness, viewer, None, false);
    let next = shoot(&mut harness, viewer, None, false);
    assert!(!is_ready(&harness, viewer, next));
    let unhindered = shoot(&mut harness, other, None, false);
    assert!(is_ready(&harness, other, unhindered));
    harness.advance(REFRESH);
    assert!(is_ready(&harness, viewer, next));
}

#[test]
fn a_part_of_an_output_is_given_in_logical_pixels() {
    let mut harness = Harness::new(VirtualOutput {
        scale: 2.0,
        ..OUTPUT
    });
    harness.configure(&load("part", ""));
    open(&mut harness, "a", RED);
    put_note(&mut harness, BLUE);
    let viewer = harness.connect();
    let shot = shoot(&mut harness, viewer, Some(((10, 5), (20, 15))), true);
    assert_eq!(harness[viewer].shot_size(shot), Some((40, 30)));
    assert_eq!(changes(&harness, viewer, shot), [((0, 0), (40, 30))]);
    let colors = [(0, 0), (19, 9), (20, 9), (19, 10), (39, 29)];
    let colors = colors.map(|at| harness[viewer].shot_pixel(shot, at));
    assert_eq!(colors, [BLUE, BLUE, RED, RED, RED]);

    let shot = harness[viewer].take_shot(0, Some(((-10, 50), (30, i32::MAX))), false);
    harness.settle();
    assert_eq!(harness[viewer].shot_size(shot), Some((40, 20)));
    let nothing = [
        ((100, 0), (10, 10)),
        ((0, 0), (0, 10)),
        ((0, 0), (10, -1)),
        ((i32::MAX, i32::MAX), (i32::MAX, i32::MAX)),
        ((i32::MIN, 0), (1, 1)),
    ];
    for part in nothing {
        let shot = harness[viewer].take_shot(0, Some(part), false);
        harness.settle();
        assert_eq!(harness[viewer].shot_answer(shot), Some(&ShotAnswer::Failed));
    }
}

/// Where a point of the picture that a person sees is in the memory of a
/// monitor that is turned.
fn in_memory(turn: Transform, (x, y): (i32, i32), (width, height): (i32, i32)) -> (i32, i32) {
    match turn {
        Transform::_90 => (y, width - 1 - x),
        Transform::_180 => (width - 1 - x, height - 1 - y),
        Transform::_270 => (height - 1 - y, x),
        _ => (x, y),
    }
}

#[test]
fn a_picture_of_a_turned_monitor_is_as_the_monitor_gets_it() {
    let turns = [
        ("left", Transform::_90),
        ("around", Transform::_180),
        ("right", Transform::_270),
    ];
    for (name, turn) in turns {
        let settings = format!("output o {{ connector = \"DP-1\", turn = {name} }}");
        let monitor = VirtualMonitor {
            connector: "DP-1".into(),
            serial: None,
            modes: vec![(200, 120, 100_000)],
        };
        let mut harness = Harness::on_monitors(&[monitor], &load(name, &settings));
        open(&mut harness, "a", RED);
        let (panels, note) = put_note(&mut harness, BLUE);
        let viewer = harness.connect();
        harness.settle();
        let output = harness.first_output();
        let seen = harness.redraw_for(output, Viewer::Stream);
        let size = (seen.size().0 as i32, seen.size().1 as i32);
        let shot = shoot(&mut harness, viewer, None, true);
        assert_eq!(harness[viewer].shot_size(shot), Some((200, 120)));
        for at in [(0, 0), (19, 9), (20, 9), (19, 10), (size.0 - 1, size.1 - 1)] {
            let [r, g, b, _] = seen.pixel(at.0 as usize, at.1 as usize);
            let place = in_memory(turn, at, size);
            assert_eq!(harness[viewer].shot_pixel(shot, place), [r, g, b], "{name}");
        }
        harness.advance(REFRESH * 3);
        let shot = shoot(&mut harness, viewer, None, true);
        harness[panels].draw_panel(note, WHITE);
        harness.show();
        let corners = [(0, 0), (19, 9)].map(|at| in_memory(turn, at, size));
        let start = (
            corners[0].0.min(corners[1].0),
            corners[0].1.min(corners[1].1),
        );
        let end = (
            corners[0].0.max(corners[1].0),
            corners[0].1.max(corners[1].1),
        );
        let part = (start, (end.0 - start.0 + 1, end.1 - start.1 + 1));
        assert_eq!(changes(&harness, viewer, shot), [part], "{name}");

        let part = Some(((0, 0), (20, 10)));
        harness.advance(REFRESH * 3);
        let shot = shoot(&mut harness, viewer, part, false);
        let (width, height) = harness[viewer].shot_size(shot).expect("it has a size");
        assert_eq!(width * height, 200);
        for at in [(0, 0), (width - 1, height - 1)] {
            assert_eq!(harness[viewer].shot_pixel(shot, at), WHITE, "{name}");
        }
    }
}

#[test]
fn the_cursor_is_in_a_picture_only_when_the_program_wants_it() {
    let mut harness = start("cursor");
    let (client, _) = open(&mut harness, "a", RED);
    harness.point(100.0, 60.0);
    harness[client].draw_cursor(10, WHITE, (5, 5));
    harness.show();
    let viewer = harness.connect();
    for (has_cursor, color) in [(true, WHITE), (false, RED)] {
        let shot = harness[viewer].take_shot(0, None, has_cursor);
        harness.settle();
        harness[viewer].copy_shot(shot, false);
        harness.advance(REFRESH * 2);
        assert_eq!(harness[viewer].shot_pixel(shot, (100, 60)), color);
    }
}

#[test]
fn a_picture_does_not_show_what_is_private() {
    let mut harness = start("private");
    open(&mut harness, "secret", RED);
    let viewer = harness.connect();
    let shot = shoot(&mut harness, viewer, None, false);
    assert_eq!(harness[viewer].shot_pixel(shot, (100, 60)), BOX);
}

#[test]
fn a_program_learns_nothing_from_changes_of_what_is_private() {
    let mut harness = start("quiet");
    let secret = open(&mut harness, "secret", RED);
    let viewer = harness.connect();
    shoot(&mut harness, viewer, None, true);
    let shot = shoot(&mut harness, viewer, None, true);
    for color in [GREEN, BLUE] {
        fill(&mut harness, secret, color);
        harness.show();
        harness.advance(REFRESH * 3);
    }
    assert_eq!(harness[viewer].shot_answer(shot), None);
}

#[test]
fn a_picture_of_a_locked_session_shows_only_the_lock() {
    let mut harness = start("locked");
    open(&mut harness, "a", RED);
    put_note(&mut harness, GREEN);
    let viewer = harness.connect();
    shoot(&mut harness, viewer, None, true);
    harness.advance(REFRESH * 3);
    let waiting = shoot(&mut harness, viewer, None, true);
    assert!(!is_ready(&harness, viewer, waiting));
    let locker = harness.connect();
    harness[locker].lock();
    harness.settle();
    let cover = harness[locker].cover(0);
    harness.settle();
    harness[locker].draw_cover(cover, BLUE);
    harness.show();
    harness.advance(REFRESH * 3);
    for at in [(5, 5), (100, 60)] {
        let color = harness[viewer].shot_pixel(waiting, at);
        assert!([BLUE, BLACK].contains(&color), "{color:?}");
    }
    let shot = shoot(&mut harness, viewer, None, false);
    for at in [(5, 5), (100, 60)] {
        assert_eq!(harness[viewer].shot_pixel(shot, at), BLUE);
    }
}

#[test]
fn a_picture_fails_when_its_output_changes_or_goes_away() {
    let monitor = |connector: &str| VirtualMonitor {
        connector: connector.into(),
        serial: None,
        modes: vec![(200, 120, 100_000)],
    };
    let ends: [fn(&mut Harness); 3] = [
        |harness| harness.unplug("DP-2"),
        |harness| {
            harness.configure(&load(
                "off",
                "output o { connector = \"DP-2\", enabled = false }",
            ))
        },
        |harness| {
            harness.configure(&load(
                "scale",
                "output o { connector = \"DP-2\", scale = 2.0 }",
            ))
        },
    ];
    for end in ends {
        let config = load("monitors", "");
        let monitors = [monitor("DP-1"), monitor("DP-2")];
        let mut harness = Harness::on_monitors(&monitors, &config);
        harness.show();
        let viewer = harness.connect();
        let take = |harness: &mut Harness| {
            let shot = harness[viewer].take_shot(1, None, false);
            harness.settle();
            shot
        };
        let first = take(&mut harness);
        harness[viewer].copy_shot(first, true);
        harness.settle();
        assert!(is_ready(&harness, viewer, first));
        let waiting = take(&mut harness);
        harness[viewer].copy_shot(waiting, true);
        let offered = take(&mut harness);
        harness.advance(REFRESH * 3);
        assert_eq!(harness[viewer].shot_answer(waiting), None);
        end(&mut harness);
        harness.show();
        harness[viewer].copy_shot(offered, false);
        harness.advance(REFRESH * 3);
        for shot in [waiting, offered] {
            assert_eq!(harness[viewer].shot_answer(shot), Some(&ShotAnswer::Failed));
        }
        let shot = shoot(&mut harness, viewer, None, false);
        assert!(is_ready(&harness, viewer, shot));
    }
}

#[test]
fn a_program_with_a_wrong_buffer_is_told_so() {
    let mistakes: [fn(&mut Harness, ClientId, Shot); 4] = [
        |harness, client, shot| {
            harness[client].copy_shot_as(shot, (199, 120), Format::Xrgb8888, false);
        },
        |harness, client, shot| {
            harness[client].copy_shot_as(shot, (200, 121), Format::Xrgb8888, false);
        },
        |harness, client, shot| {
            harness[client].copy_shot_as(shot, (200, 120), Format::Argb8888, false);
        },
        |harness, client, shot| {
            harness[client].copy_shot(shot, false);
            harness[client].copy_shot(shot, false);
        },
    ];
    for mistake in mistakes {
        let mut harness = start("wrong");
        open(&mut harness, "a", RED);
        let viewer = harness.connect();
        let shot = harness[viewer].take_shot(0, None, false);
        harness.settle();
        harness[viewer].expect_to_be_lost();
        mistake(&mut harness, viewer, shot);
        harness.settle();
        assert!(harness[viewer].is_lost());
        let next = harness.connect();
        let shot = shoot(&mut harness, next, None, false);
        assert!(is_ready(&harness, next, shot));
    }
}

#[test]
fn memory_that_became_too_short_harms_only_its_program() {
    let mut harness = start("short");
    open(&mut harness, "a", RED);
    let viewer = harness.connect();
    let shot = harness[viewer].take_shot(0, None, false);
    harness.settle();
    harness[viewer].expect_to_be_lost();
    harness[viewer].copy_shot(shot, false);
    harness[viewer].shorten_shot(shot);
    harness.settle();
    assert!(!is_ready(&harness, viewer, shot));
    let next = harness.connect();
    let shot = shoot(&mut harness, next, None, false);
    assert_eq!(harness[next].shot_pixel(shot, (100, 60)), RED);
}

#[test]
fn pictures_go_on_after_the_gpu_was_reset() {
    let mut harness = start("reset");
    let window = open(&mut harness, "a", RED);
    let viewer = harness.connect();
    shoot(&mut harness, viewer, None, true);
    harness.advance(REFRESH * 3);
    let shot = shoot(&mut harness, viewer, None, true);
    harness.lose_gpu();
    fill(&mut harness, window, GREEN);
    harness.advance(Duration::from_secs(5));
    fill(&mut harness, window, GREEN);
    harness.advance(Duration::from_secs(1));
    assert_eq!(harness[viewer].shot_pixel(shot, (100, 60)), GREEN);
}

#[test]
fn a_program_that_gives_up_or_ends_leaves_nothing_behind() {
    let mut harness = start("leave");
    open(&mut harness, "a", RED);
    let (panels, note) = put_note(&mut harness, BLUE);
    let viewer = harness.connect();
    shoot(&mut harness, viewer, None, true);
    let dropped = shoot(&mut harness, viewer, None, true);
    harness[viewer].drop_shot(dropped);
    let other = harness.connect();
    shoot(&mut harness, other, None, true);
    shoot(&mut harness, other, None, true);
    harness[other].crash();
    harness.settle();
    harness[panels].draw_panel(note, WHITE);
    harness.advance(REFRESH * 3);
    assert_eq!(harness[viewer].shot_answer(dropped), None);
    let shot = shoot(&mut harness, viewer, None, true);
    assert_eq!(harness[viewer].shot_pixel(shot, (5, 5)), WHITE);
}
