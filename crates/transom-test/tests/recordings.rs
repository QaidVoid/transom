//! Programs record outputs, windows and the cursor.

use std::{fs, path::Path, time::Duration};

use transom_config::Config;
use transom_core::{Action, WorkspaceRef};
use transom_test::{
    Anchor, ClientId, ConstraintAdjustment, Edges, Gravity, Harness, KeyboardInteractivity, Layer,
    Panel, PanelWish, Part, Place, Position, Recorded, Recording, RecordingMistake, Subject,
    Viewer, VirtualMonitor, VirtualOutput, Window,
};
use wayland_client::protocol::{wl_output::Transform, wl_shm::Format};
use wayland_protocols::ext::image_copy_capture::v1::client::ext_image_copy_capture_frame_v1::FailureReason;

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];
const WHITE: [u8; 4] = [255, 255, 255, 255];
const NOTHING: [u8; 4] = [0; 4];

/// What hides something.
const BOX: [u8; 4] = [31, 31, 36, 255];

const F5: u32 = 63;

const REFRESH: Duration = Duration::from_millis(10);

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 200,
    height: 120,
    scale: 1.0,
    refresh: 100_000,
};

const WHOLE: Part = ((0, 0), (200, 120));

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

type Opened = (ClientId, Window);

fn load(name: &str, more: &str) -> Config {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("recordings-{name}.stav"));
    fs::write(&path, format!("{SETTINGS}{more}")).expect("the directory for tests can be written");
    transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"))
}

fn start(name: &str) -> Harness {
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&load(name, ""));
    harness
}

fn solid([r, g, b, _]: [u8; 4]) -> [u8; 3] {
    [r, g, b]
}

/// Opens a window that fills its place.
fn open(harness: &mut Harness, app_id: &str, color: [u8; 4]) -> Opened {
    let client = harness.connect();
    let window = harness[client].create_window();
    harness[client].set_app_id(window, app_id);
    harness[client].commit(window);
    harness.settle();
    fill(harness, (client, window), color);
    harness.show();
    (client, window)
}

fn fill(harness: &mut Harness, (client, window): Opened, color: [u8; 4]) {
    harness[client].acknowledge(window);
    let size = harness[client].configure(window).expect("it has a size");
    harness[client].draw(window, size.width, size.height, solid(color));
    harness.settle();
}

fn put_note(harness: &mut Harness, color: [u8; 4]) -> (ClientId, Panel) {
    let client = harness.connect();
    let note = harness[client].open_panel(None, NOTE);
    harness.settle();
    harness[client].draw_panel(note, solid(color));
    harness.show();
    (client, note)
}

/// Connects a program that knows the windows.
fn watch(harness: &mut Harness) -> ClientId {
    let viewer = harness.connect();
    harness[viewer].open_taskbar();
    harness.settle();
    viewer
}

/// The window with this application among those that a program can record.
fn named(harness: &Harness, viewer: ClientId, app_id: &str) -> Subject {
    let mut windows = harness[viewer].named_windows().iter();
    let place = windows.position(|window| window.app_id == app_id);
    Subject::Window(place.expect("it is listed"))
}

fn record(harness: &mut Harness, viewer: ClientId, subject: Subject) -> Recording {
    let recording = harness[viewer].record(subject, false);
    harness.settle();
    recording
}

/// Asks for the next picture and gives it time to come.
fn next(harness: &mut Harness, viewer: ClientId, recording: Recording) {
    harness[viewer].record_next(recording, &[]);
    harness.advance(REFRESH * 3);
}

fn size(harness: &Harness, viewer: ClientId, recording: Recording) -> (i32, i32) {
    let terms = harness[viewer].recording_terms(recording);
    terms.expect("the program knows what memory it needs").size
}

/// The parts that changed, once the picture is there.
fn changes(harness: &Harness, viewer: ClientId, recording: Recording) -> Vec<Part> {
    match harness[viewer].recorded(recording) {
        Some(Recorded::Ready { changes, .. }) => changes.clone(),
        answer => panic!("there is no picture: {answer:?}"),
    }
}

fn assert_failed(harness: &Harness, viewer: ClientId, recording: Recording, reason: FailureReason) {
    let answer = harness[viewer].recorded(recording);
    assert_eq!(answer, Some(&Recorded::Failed(reason)));
}

#[test]
fn a_recording_gets_a_whole_picture_and_then_what_changes() {
    let mut harness = start("changes");
    open(&mut harness, "a", RED);
    let (panels, note) = put_note(&mut harness, BLUE);
    let viewer = harness.connect();
    harness.settle();
    let recording = record(&mut harness, viewer, Subject::Output(0));
    assert_eq!(size(&harness, viewer, recording), (200, 120));
    next(&mut harness, viewer, recording);
    assert_eq!(changes(&harness, viewer, recording), [WHOLE]);

    next(&mut harness, viewer, recording);
    assert_eq!(harness[viewer].recorded(recording), None);
    harness[panels].draw_panel(note, solid(WHITE));
    harness.advance(REFRESH * 3);
    assert_eq!(changes(&harness, viewer, recording), [((0, 0), (20, 10))]);
    let output = harness.first_output();
    let right = harness.redraw_for(output, Viewer::Stream);
    for (x, y) in (0..200).flat_map(|x| (0..120).map(move |y| (x, y))) {
        let pixel = harness[viewer].recorded_pixel(recording, (x, y));
        assert_eq!(pixel, right.pixel(x as usize, y as usize), "{x}, {y}");
    }
}

#[test]
fn memory_that_lacks_older_changes_gets_them_too() {
    let mut harness = start("stale");
    open(&mut harness, "a", RED);
    let (panels, note) = put_note(&mut harness, BLUE);
    let viewer = harness.connect();
    harness.settle();
    let recording = record(&mut harness, viewer, Subject::Output(0));
    next(&mut harness, viewer, recording);
    harness[viewer].spoil_recording(recording);
    let stale = [((50, 80), (10, 10_000)), ((0, 60), (200, 10))];
    harness[viewer].record_next(recording, &stale);
    harness[panels].draw_panel(note, solid(WHITE));
    harness.advance(REFRESH * 3);
    assert_eq!(changes(&harness, viewer, recording), [((0, 0), (20, 10))]);
    for (at, color) in [((5, 5), WHITE), ((100, 65), RED), ((55, 119), RED)] {
        assert_eq!(harness[viewer].recorded_pixel(recording, at), color);
    }
}

#[test]
fn a_recorded_window_is_alone_in_its_picture() {
    let mut harness = start("alone");
    let left = open(&mut harness, "left", RED);
    open(&mut harness, "right", GREEN);
    fill(&mut harness, left, RED);
    put_note(&mut harness, BLUE);
    let viewer = watch(&mut harness);
    let subject = named(&harness, viewer, "left");
    let recording = record(&mut harness, viewer, subject);
    assert_eq!(size(&harness, viewer, recording), (100, 120));
    next(&mut harness, viewer, recording);
    assert_eq!(changes(&harness, viewer, recording), [((0, 0), (100, 120))]);
    for at in [(0, 0), (99, 119)] {
        assert_eq!(harness[viewer].recorded_pixel(recording, at), RED);
    }
}

#[test]
fn a_recorded_window_is_transparent_where_its_client_draws_nothing() {
    let mut harness = start("transparent");
    let (client, window) = open(&mut harness, "a", RED);
    let viewer = watch(&mut harness);
    let subject = named(&harness, viewer, "a");
    harness[client].set_geometry(window, (0, 0), (200, 120));
    harness[client].draw(window, 150, 120, solid(RED));
    harness.show();
    let recording = record(&mut harness, viewer, subject);
    let terms = harness[viewer].recording_terms(recording);
    let terms = terms.expect("the program knows what memory it needs");
    assert_eq!(terms.formats, [Format::Argb8888, Format::Xrgb8888]);
    next(&mut harness, viewer, recording);
    let (width, _) = size(&harness, viewer, recording);
    assert_eq!(width, 200);
    assert_eq!(harness[viewer].recorded_pixel(recording, (149, 5)), RED);
    assert_eq!(harness[viewer].recorded_pixel(recording, (150, 5)), NOTHING);
}

#[test]
fn a_recorded_window_shows_its_menus_and_not_its_shadow() {
    let mut harness = start("menu");
    let (client, window) = open(&mut harness, "a", RED);
    harness[client].set_geometry(window, (10, 10), (180, 100));
    harness[client].draw(window, 200, 120, solid(WHITE));
    harness[client].paint(window, (10, 10), (180, 100), solid(RED));
    harness.show();
    let position = Position {
        size: (30, 20),
        area: ((40, 50), (1, 1)),
        anchor: Anchor::TopLeft,
        gravity: Gravity::BottomRight,
        adjustments: ConstraintAdjustment::empty(),
        is_reactive: false,
    };
    let menu = harness[client].open_popup(Place::Main(window), position, None);
    harness.settle();
    harness[client].draw_popup(menu, solid(GREEN));
    harness.show();
    let viewer = watch(&mut harness);
    let subject = named(&harness, viewer, "a");
    let recording = record(&mut harness, viewer, subject);
    assert_eq!(size(&harness, viewer, recording), (180, 100));
    next(&mut harness, viewer, recording);
    let menu = [
        ((0, 0), RED),
        ((179, 99), RED),
        ((39, 50), RED),
        ((40, 50), GREEN),
        ((69, 69), GREEN),
        ((70, 69), RED),
    ];
    for (at, color) in menu {
        assert_eq!(
            harness[viewer].recorded_pixel(recording, at),
            color,
            "{at:?}"
        );
    }
}

#[test]
fn a_window_that_nobody_sees_goes_on_while_it_is_recorded() {
    let mut harness = start("unseen");
    let (client, window) = open(&mut harness, "a", RED);
    let viewer = watch(&mut harness);
    let subject = named(&harness, viewer, "a");
    let recording = record(&mut harness, viewer, subject);
    harness.act(Action::ShowWorkspace(WorkspaceRef::Number(2)));
    harness.show();
    next(&mut harness, viewer, recording);
    let before = harness[client].frames(window).len();
    for color in [GREEN, BLUE, WHITE] {
        fill(&mut harness, (client, window), color);
        next(&mut harness, viewer, recording);
        assert_eq!(harness[viewer].recorded_pixel(recording, (50, 50)), color);
    }
    assert_eq!(harness[client].frames(window).len(), before + 3);
}

#[test]
fn a_recorded_window_that_changes_its_size_needs_other_memory() {
    let mut harness = start("resized");
    let left = open(&mut harness, "left", RED);
    let viewer = watch(&mut harness);
    let subject = named(&harness, viewer, "left");
    let recording = record(&mut harness, viewer, subject);
    next(&mut harness, viewer, recording);
    next(&mut harness, viewer, recording);
    assert_eq!(harness[viewer].recorded(recording), None);
    open(&mut harness, "right", GREEN);
    fill(&mut harness, left, RED);
    harness.show();
    assert_eq!(size(&harness, viewer, recording), (100, 120));
    assert_failed(
        &harness,
        viewer,
        recording,
        FailureReason::BufferConstraints,
    );
    next(&mut harness, viewer, recording);
    assert_eq!(changes(&harness, viewer, recording), [((0, 0), (100, 120))]);
}

#[test]
fn a_recording_ends_with_what_it_shows() {
    let monitor = |connector: &str| VirtualMonitor {
        connector: connector.into(),
        serial: None,
        modes: vec![(200, 120, 100_000)],
    };
    let monitors = [monitor("DP-1"), monitor("DP-2")];
    let mut harness = Harness::on_monitors(&monitors, &load("ends", ""));
    let (client, window) = open(&mut harness, "a", RED);
    let viewer = watch(&mut harness);
    let subject = named(&harness, viewer, "a");
    let of_output = record(&mut harness, viewer, Subject::Output(1));
    let of_window = record(&mut harness, viewer, subject);
    let of_cursor = harness[viewer].record_cursor(subject);
    harness.settle();
    for recording in [of_output, of_window] {
        next(&mut harness, viewer, recording);
        next(&mut harness, viewer, recording);
        assert_eq!(harness[viewer].recorded(recording), None);
        assert!(!harness[viewer].is_recording_over(recording));
    }
    harness.unplug("DP-2");
    harness[client].destroy(window);
    harness.show();
    for recording in [of_output, of_window] {
        assert_failed(&harness, viewer, recording, FailureReason::Stopped);
        harness[viewer].record_next(recording, &[]);
        harness.settle();
        assert_failed(&harness, viewer, recording, FailureReason::Stopped);
    }
    for recording in [of_output, of_window, of_cursor] {
        assert!(harness[viewer].is_recording_over(recording));
    }
}

#[test]
fn a_recorded_window_that_is_private_is_only_an_area() {
    let mut harness = start("private");
    let secret = open(&mut harness, "secret", RED);
    let viewer = watch(&mut harness);
    let subject = named(&harness, viewer, "secret");
    let recording = record(&mut harness, viewer, subject);
    next(&mut harness, viewer, recording);
    assert_eq!(harness[viewer].recorded_pixel(recording, (100, 60)), BOX);
    next(&mut harness, viewer, recording);
    fill(&mut harness, secret, GREEN);
    harness.advance(REFRESH * 3);
    assert_eq!(harness[viewer].recorded(recording), None);
}

#[test]
fn a_window_is_not_recorded_while_the_session_is_locked() {
    let mut harness = start("locked");
    let window = open(&mut harness, "a", RED);
    let viewer = watch(&mut harness);
    let subject = named(&harness, viewer, "a");
    let recording = record(&mut harness, viewer, subject);
    next(&mut harness, viewer, recording);
    let locker = harness.connect();
    harness[locker].lock();
    harness.settle();
    let cover = harness[locker].cover(0);
    harness.settle();
    harness[locker].draw_cover(cover, solid(BLUE));
    harness.show();
    next(&mut harness, viewer, recording);
    fill(&mut harness, window, GREEN);
    harness.advance(REFRESH * 3);
    assert_eq!(harness[viewer].recorded(recording), None);
    harness[locker].unlock();
    harness.advance(REFRESH * 3);
    assert_eq!(harness[viewer].recorded_pixel(recording, (100, 60)), GREEN);
}

#[test]
fn a_program_can_follow_the_cursor_and_record_its_picture() {
    let mut harness = start("cursor");
    let (client, _) = open(&mut harness, "a", RED);
    harness.point(100.0, 60.0);
    harness[client].draw_cursor(10, solid(WHITE), (3, 4));
    harness.show();
    let viewer = harness.connect();
    harness.settle();
    let recording = harness[viewer].record_cursor(Subject::Output(0));
    harness.settle();
    let place = |harness: &Harness| harness[viewer].recorded_cursor(recording);
    assert_eq!(place(&harness), Some(((100, 60), (3, 4))));
    assert_eq!(size(&harness, viewer, recording), (10, 10));
    next(&mut harness, viewer, recording);
    assert_eq!(changes(&harness, viewer, recording), [((0, 0), (10, 10))]);
    assert_eq!(harness[viewer].recorded_pixel(recording, (9, 9)), WHITE);

    next(&mut harness, viewer, recording);
    harness.point(40.0, 30.0);
    harness.advance(REFRESH * 3);
    assert_eq!(place(&harness), Some(((40, 30), (3, 4))));
    assert_eq!(harness[viewer].recorded(recording), None);
    harness[client].draw_cursor(10, solid(BLUE), (5, 5));
    harness.advance(REFRESH * 3);
    assert_eq!(place(&harness), Some(((40, 30), (5, 5))));
    assert_eq!(harness[viewer].recorded_pixel(recording, (9, 9)), BLUE);
    harness[client].hide_cursor();
    harness.settle();
    assert_eq!(place(&harness), None);
}

#[test]
fn the_cursor_belongs_to_a_recorded_window_only_while_it_is_over_that() {
    let mut harness = start("over");
    let left = open(&mut harness, "left", RED);
    let right = open(&mut harness, "right", GREEN);
    fill(&mut harness, left, RED);
    harness.point(150.0, 60.0);
    harness[right.0].draw_cursor(10, solid(WHITE), (5, 5));
    harness.show();
    let viewer = watch(&mut harness);
    let subject = named(&harness, viewer, "right");
    let followed = harness[viewer].record_cursor(subject);
    let with_cursor = harness[viewer].record(subject, true);
    harness.settle();
    let place = |harness: &Harness| harness[viewer].recorded_cursor(followed);
    assert_eq!(place(&harness), Some(((50, 60), (5, 5))));
    next(&mut harness, viewer, with_cursor);
    let middle = |harness: &Harness| harness[viewer].recorded_pixel(with_cursor, (50, 60));
    assert_eq!(middle(&harness), WHITE);

    harness[viewer].record_next(with_cursor, &[]);
    harness.point(99.0, 60.0);
    harness.advance(REFRESH * 3);
    assert_eq!(place(&harness), None);
    assert_eq!(middle(&harness), GREEN);
    assert_eq!(harness[viewer].recorded_pixel(with_cursor, (0, 60)), GREEN);
}

#[test]
fn the_cursor_belongs_to_every_output_that_shows_a_part_of_it() {
    let mut harness = start("parts");
    harness.add_output(VirtualOutput {
        position: (200, 0),
        ..OUTPUT
    });
    let (client, _) = open(&mut harness, "a", RED);
    harness.point(150.0, 60.0);
    harness[client].draw_cursor(10, solid(WHITE), (5, 5));
    harness.show();
    let viewer = harness.connect();
    harness.settle();
    let followed = [0, 1].map(|output| harness[viewer].record_cursor(Subject::Output(output)));
    let mut places = |x: f64| {
        harness.point(x, 60.0);
        harness.settle();
        followed.map(|recording| {
            let place = harness[viewer].recorded_cursor(recording);
            place.map(|(position, _)| position)
        })
    };
    assert_eq!(places(150.0), [Some((150, 60)), None]);
    assert_eq!(places(197.0), [Some((197, 60)), Some((-3, 60))]);
    assert_eq!(places(250.0), [None, Some((50, 60))]);
}

#[test]
fn a_program_learns_what_memory_it_needs_even_when_there_is_no_cursor() {
    let mut harness = start("absent");
    let viewer = harness.connect();
    harness.settle();
    let recording = harness[viewer].record_cursor(Subject::Output(0));
    harness.settle();
    assert_eq!(harness[viewer].recorded_cursor(recording), None);
    assert!(harness[viewer].recording_terms(recording).is_some());
}

#[test]
fn a_recording_of_a_turned_monitor_says_how_it_is_turned() {
    let monitor = VirtualMonitor {
        connector: "DP-1".into(),
        serial: None,
        modes: vec![(200, 120, 100_000)],
    };
    let config = load("turned", "output o { connector = \"DP-1\", turn = left }");
    let mut harness = Harness::on_monitors(&[monitor], &config);
    open(&mut harness, "a", RED);
    let viewer = harness.connect();
    harness.settle();
    let recording = record(&mut harness, viewer, Subject::Output(0));
    assert_eq!(size(&harness, viewer, recording), (200, 120));
    next(&mut harness, viewer, recording);
    let answer = harness[viewer].recorded(recording);
    let Some(Recorded::Ready { transform, .. }) = answer else {
        panic!("there is no picture: {answer:?}");
    };
    assert_eq!(*transform, Transform::_90);
}

#[test]
fn a_recording_goes_on_after_its_monitor_slept() {
    let monitor = VirtualMonitor {
        connector: "DP-1".into(),
        serial: None,
        modes: vec![(200, 120, 100_000)],
    };
    let mut harness = Harness::on_monitors(
        &[monitor],
        &load("asleep", "binds { \"F5\" = turn_monitors_off }\n"),
    );
    let window = open(&mut harness, "a", RED);
    let viewer = harness.connect();
    harness.settle();
    let recording = record(&mut harness, viewer, Subject::Output(0));
    next(&mut harness, viewer, recording);
    harness.tap(&[F5]);
    harness.advance(REFRESH * 3);
    assert!(harness.is_black(harness.first_output()));
    assert!(!harness[viewer].is_recording_over(recording));
    let later = record(&mut harness, viewer, Subject::Output(0));
    next(&mut harness, viewer, later);
    assert_eq!(harness[viewer].recorded_pixel(later, (5, 5)), RED);
    next(&mut harness, viewer, recording);
    harness.push(1.0, 0.0);
    fill(&mut harness, window, GREEN);
    harness.advance(Duration::from_secs(1));
    assert_eq!(harness[viewer].recorded_pixel(recording, (5, 5)), GREEN);
}

#[test]
fn the_last_picture_still_comes_after_the_end_of_a_recording() {
    let mut harness = start("last");
    let window = open(&mut harness, "a", RED);
    let viewer = harness.connect();
    harness.settle();
    let recording = record(&mut harness, viewer, Subject::Output(0));
    next(&mut harness, viewer, recording);
    next(&mut harness, viewer, recording);
    harness[viewer].stop_recording(recording);
    harness.settle();
    fill(&mut harness, window, GREEN);
    harness.advance(REFRESH * 3);
    assert_eq!(harness[viewer].recorded_pixel(recording, (5, 5)), GREEN);
}

#[test]
fn a_recording_with_wrong_memory_fails_and_goes_on() {
    let mut harness = start("memory");
    let left = open(&mut harness, "left", RED);
    let viewer = watch(&mut harness);
    let subject = named(&harness, viewer, "left");
    let recording = record(&mut harness, viewer, subject);
    harness[viewer].record_next(recording, &[]);
    open(&mut harness, "right", GREEN);
    fill(&mut harness, left, RED);
    harness.settle();
    next(&mut harness, viewer, recording);
    assert_eq!(size(&harness, viewer, recording), (100, 120));
    assert_eq!(harness[viewer].recorded_pixel(recording, (5, 5)), RED);
}

#[test]
fn a_program_that_records_wrongly_is_disconnected_and_nobody_else() {
    let mistakes = [
        RecordingMistake::UnknownOption,
        RecordingMistake::TwoPictures,
        RecordingMistake::NoBuffer,
        RecordingMistake::LateBuffer,
        RecordingMistake::AskedTwice,
        RecordingMistake::WrongPart,
        RecordingMistake::TwoCursorSessions,
    ];
    for mistake in mistakes {
        let mut harness = start("wrong");
        open(&mut harness, "a", RED);
        let [wrong, right] = [(); 2].map(|()| harness.connect());
        harness.settle();
        let other = record(&mut harness, right, Subject::Output(0));
        let recording = harness[wrong].record_cursor(Subject::Output(0));
        harness.settle();
        harness[wrong].expect_to_be_lost();
        harness[wrong].misuse_recording(recording, mistake);
        harness.settle();
        assert!(harness[wrong].is_lost(), "{mistake:?}");
        next(&mut harness, right, other);
        assert_eq!(changes(&harness, right, other), [WHOLE], "{mistake:?}");
    }
}
