//! Clients that decide when each of their pictures is seen, and clients that
//! nobody can see at all.

use std::{fs, path::Path, time::Duration};

use transom_config::Config;
use transom_core::{LayoutKind, Settings};
use transom_test::{ClientId, Harness, Sighting, VirtualMonitor, VirtualOutput, Window};

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const REFRESH: Duration = Duration::from_millis(10);
const SUPER: u32 = 125;
const F5: u32 = 63;

/// An output that refreshes every ten milliseconds.
const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 64,
    height: 48,
    scale: 1.0,
    refresh: 100_000,
};

fn start(layout: LayoutKind) -> Harness {
    let mut harness = Harness::new(OUTPUT);
    let settings = Settings {
        layout,
        ..Settings::default()
    };
    harness.configure(&Config {
        settings,
        border: 0,
        ..Config::default()
    });
    harness
}

/// Opens a window and draws it in the size that it should have.
fn open(harness: &mut Harness, client: ClientId) -> Window {
    let window = harness[client].open_window();
    harness.settle();
    draw(harness, client, window, RED);
    harness.show();
    window
}

/// Draws a window and lets the client talk about nothing else yet.
fn draw(harness: &mut Harness, client: ClientId, window: Window, color: [u8; 3]) {
    let size = harness[client].configure(window);
    let (width, height) = size.map_or((64, 48), |size| (size.width, size.height));
    harness[client].acknowledge(window);
    harness[client].draw(window, width, height, color);
}

/// A window that fills the output, once it was seen.
fn visible_window() -> (Harness, ClientId, Window) {
    let mut harness = start(LayoutKind::Monocle);
    let client = harness.connect();
    let window = open(&mut harness, client);
    (harness, client, window)
}

/// A window below another one.
fn hidden_window() -> (Harness, ClientId, Window) {
    let (mut harness, client, hidden) = visible_window();
    let other = harness.connect();
    open(&mut harness, other);
    (harness, client, hidden)
}

/// The time at which the last picture of a window that was seen appeared.
fn last_seen(harness: &Harness, client: ClientId, window: Window) -> Duration {
    let mut sightings = harness[client].sightings(window).iter().rev();
    let last = sightings.find_map(|sighting| match sighting {
        Some(Sighting::Seen(at)) => Some(*at),
        _ => None,
    });
    last.expect("it was seen")
}

/// Asks that the next picture is seen at a time.
fn wait_until(harness: &mut Harness, client: ClientId, window: Window, time: Duration) {
    harness[client].wait_until(window, (time.as_secs(), time.subsec_nanos()));
}

/// Draws this many pictures at once that wait for each other.
fn queue(harness: &mut Harness, client: ClientId, window: Window, count: u8) {
    for number in 0..count {
        harness[client].wait_for_turn(window);
        harness[client].draw(window, 64, 48, [number, 0, 0]);
    }
}

#[test]
fn every_picture_that_waits_for_its_turn_is_seen_once_and_in_order() {
    let (mut harness, client, window) = visible_window();
    let output = harness.first_output();
    let before = harness[client].sightings(window).len();
    let start = last_seen(&harness, client, window);

    queue(&mut harness, client, window, 20);
    let mut colors = Vec::new();
    for _ in 0..25 {
        harness.advance(REFRESH);
        colors.push(harness.visible(output).pixel(5, 5)[0]);
    }

    colors.dedup();
    assert!(colors.ends_with(&(0..20).collect::<Vec<_>>()), "{colors:?}");
    let sightings = &harness[client].sightings(window)[before..];
    let times = (1..=20).map(|refresh| Some(Sighting::Seen(start + REFRESH * refresh)));
    assert_eq!(sightings, times.collect::<Vec<_>>());
}

#[test]
fn a_picture_that_does_not_wait_replaces_the_one_before() {
    let (mut harness, client, window) = visible_window();
    let before = harness[client].sightings(window).len();

    for number in 0..20 {
        harness[client].draw(window, 64, 48, [number, 0, 0]);
    }
    harness.advance(REFRESH * 5);

    let (last, others) = harness[client].sightings(window)[before..]
        .split_last()
        .expect("there are pictures");
    assert!(matches!(last, Some(Sighting::Seen(_))));
    assert!(others.iter().all(|other| *other == Some(Sighting::Unseen)));
}

/// How many of the pictures of a window were applied since `before`. All but the
/// newest one of them were replaced without being seen.
fn progress(harness: &Harness, client: ClientId, window: Window, before: usize) -> usize {
    let sightings = &harness[client].sightings(window)[before..];
    let unseen = sightings.iter();
    unseen.filter(|it| **it == Some(Sighting::Unseen)).count()
}

#[test]
fn a_hidden_window_that_waits_for_its_turn_goes_on_slowly() {
    let (mut harness, client, window) = hidden_window();
    let before = harness[client].sightings(window).len();

    queue(&mut harness, client, window, 20);
    harness.advance(Duration::from_millis(5_500));

    let progress = progress(&harness, client, window, before);
    assert!((4..=6).contains(&progress), "{progress} pictures");
}

#[test]
fn a_window_without_an_output_goes_on_slowly() {
    let (mut harness, client, window) = visible_window();
    harness.remove_output(harness.first_output());
    harness.settle();
    let before = harness[client].sightings(window).len();
    let frames = harness[client].frames(window).len();

    queue(&mut harness, client, window, 20);
    harness.advance(Duration::from_millis(5_500));

    let progress = progress(&harness, client, window, before);
    assert!((4..=6).contains(&progress), "{progress} pictures");
    let frames = harness[client].frames(window).len() - frames;
    assert!((4..=6).contains(&frames), "{frames} frames");
}

#[test]
fn a_client_goes_on_when_the_output_with_its_picture_disappears() {
    let (mut harness, client, window) = visible_window();
    let other = harness.add_output(VirtualOutput {
        position: (64, 0),
        ..OUTPUT
    });
    let start = last_seen(&harness, client, window);
    let frames = harness[client].frames(window).len();

    queue(&mut harness, client, window, 5);
    harness.advance(REFRESH - Duration::from_micros(500));
    assert_eq!(last_seen(&harness, client, window), start);
    harness.remove_output(harness.first_output());
    harness.advance(REFRESH * 10);

    assert_eq!(harness[client].frames(window).len() - frames, 5);
    assert_eq!(harness.visible(other).pixel(5, 5)[0], 4);
}

#[test]
fn a_client_goes_on_slowly_while_the_monitors_are_off() {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("pacing-off.stav");
    let text = "layout { usual = monocle, border = 0 }\nbinds.\"Mod+F5\" = turn_monitors_off\n";
    fs::write(&path, text).expect("the directory can be written");
    let config = transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"));
    let monitor = VirtualMonitor {
        connector: "DP-1".into(),
        serial: None,
        modes: vec![(64, 48, 100_000)],
    };
    let mut harness = Harness::on_monitors(&[monitor], &config);
    let client = harness.connect();
    let window = open(&mut harness, client);
    harness.tap(&[SUPER, F5]);
    harness.settle();
    let frames = harness[client].frames(window).len();

    queue(&mut harness, client, window, 20);
    harness.advance(Duration::from_millis(5_500));

    let frames = harness[client].frames(window).len() - frames;
    assert!((4..=6).contains(&frames), "{frames} frames");
}

#[test]
fn a_picture_with_a_time_is_seen_at_the_first_refresh_that_is_not_before_it() {
    let (mut harness, client, window) = visible_window();
    let start = last_seen(&harness, client, window);
    let imprecise = Duration::from_micros(200);
    let cases = [
        (REFRESH * 3, REFRESH * 3),
        (REFRESH * 7 + imprecise, REFRESH * 7),
        (REFRESH * 9 - imprecise, REFRESH * 9),
        (REFRESH * 12 + REFRESH / 2, REFRESH * 13),
        (REFRESH * 20 + REFRESH / 8, REFRESH * 21),
    ];
    let before = harness[client].sightings(window).len();

    for (number, (wanted, _)) in cases.into_iter().enumerate() {
        wait_until(&mut harness, client, window, start + wanted);
        let color = if number % 2 == 0 { BLUE } else { RED };
        harness[client].draw(window, 64, 48, color);
    }
    harness.advance(REFRESH * 30);

    let sightings = &harness[client].sightings(window)[before..];
    let expected = cases.map(|(_, seen)| Some(Sighting::Seen(start + seen)));
    assert_eq!(sightings, expected);
}

#[test]
fn a_picture_with_a_time_that_is_over_is_seen_at_once() {
    let (mut harness, client, window) = visible_window();
    harness.advance(Duration::from_secs(5));
    let now = harness.now();

    wait_until(&mut harness, client, window, Duration::from_secs(1));
    harness[client].draw(window, 64, 48, BLUE);
    harness.advance(REFRESH * 2);

    let seen = last_seen(&harness, client, window);
    assert!(seen > now && seen <= now + REFRESH * 2);
}

#[test]
fn a_picture_with_a_time_after_a_long_rest_is_not_seen_early() {
    let (mut harness, client, window) = visible_window();
    let time = harness.now() + Duration::from_secs(30) + REFRESH / 3;

    wait_until(&mut harness, client, window, time);
    harness[client].draw(window, 64, 48, BLUE);
    harness.advance(Duration::from_secs(31));

    let seen = last_seen(&harness, client, window);
    assert!(seen >= time && seen <= time + REFRESH * 2, "{seen:?}");
}

#[test]
fn a_picture_for_the_far_future_stops_only_its_own_window() {
    for time in [(3_000_000_000, 0), (u64::MAX, 999_999_999)] {
        let mut harness = start(LayoutKind::Tile);
        let (far, near) = (harness.connect(), harness.connect());
        let stuck = open(&mut harness, far);
        let free = open(&mut harness, near);
        draw(&mut harness, far, stuck, RED);
        harness.show();

        harness[far].wait_until(stuck, time);
        draw(&mut harness, far, stuck, BLUE);
        draw(&mut harness, near, free, BLUE);
        harness.advance(Duration::from_secs(100));
        let picture = harness.picture();
        let has = |color: [u8; 4]| (0..64).any(|x| picture.pixel(x, 24) == color);
        assert!(has([255, 0, 0, 255]) && has([0, 0, 255, 255]));

        harness[far].destroy(stuck);
        harness.settle();
        draw(&mut harness, near, free, BLUE);
        let picture = harness.picture();
        assert!((0..64).all(|x| picture.pixel(x, 24) == [0, 0, 255, 255]));
    }
}

#[test]
fn a_hidden_picture_with_a_time_goes_on_at_that_time() {
    let (mut harness, client, window) = hidden_window();
    let before = harness[client].sightings(window).len();
    let time = harness.now() + Duration::from_secs(3);

    wait_until(&mut harness, client, window, time);
    harness[client].draw(window, 64, 48, BLUE);
    harness[client].draw(window, 64, 48, RED);
    harness.advance(Duration::from_millis(2_900));
    assert_eq!(progress(&harness, client, window, before), 0);
    harness.advance(Duration::from_millis(200));
    assert_eq!(progress(&harness, client, window, before), 1);
}

#[test]
fn a_change_of_the_layout_waits_for_a_window_whose_time_has_not_come() {
    let mut harness = start(LayoutKind::Tile);
    let client = harness.connect();
    let first = open(&mut harness, client);
    let second = open(&mut harness, client);
    draw(&mut harness, client, first, RED);
    draw(&mut harness, client, second, BLUE);
    let before = harness.picture();
    let output = harness.first_output();
    let time = harness.now() + REFRESH * 6;

    harness[client].destroy(second);
    harness.settle();
    wait_until(&mut harness, client, first, time);
    draw(&mut harness, client, first, RED);
    harness.advance(REFRESH * 4);
    assert_eq!(harness.visible(output), before);

    harness.advance(REFRESH * 4);
    let picture = harness.visible(output);
    assert!((0..64).all(|x| picture.pixel(x, 24) == [255, 0, 0, 255]));
}

#[test]
fn a_client_with_too_many_commits_that_wait_is_disconnected() {
    let (mut harness, client, window) = visible_window();
    let other = harness.connect();
    harness[client].wait_until(window, (1 << 40, 0));
    for _ in 0..1_000 {
        harness[client].commit(window);
    }
    harness.settle();

    harness[client].expect_to_be_lost();
    for _ in 0..100 {
        harness[client].commit(window);
    }
    harness.settle();

    assert!(harness[client].is_lost());
    assert!(!harness[other].is_lost());
}

#[test]
fn a_client_goes_on_when_the_display_does_not_show_its_picture_for_long() {
    let (mut harness, client, window) = visible_window();
    let frames = harness[client].frames(window).len();
    harness.delay(harness.first_output(), 1_000);

    queue(&mut harness, client, window, 1);
    harness.advance(Duration::from_millis(1_500));

    assert_eq!(harness[client].frames(window).len() - frames, 1);
}

#[test]
fn a_time_with_too_many_nanoseconds_is_an_error() {
    let (mut harness, client, window) = visible_window();
    harness[client].expect_to_be_lost();

    harness[client].wait_until(window, (u64::MAX, u32::MAX));
    harness[client].draw(window, 64, 48, RED);
    harness.settle();

    assert!(harness[client].is_lost());
}

#[test]
fn a_client_learns_whether_the_display_reads_its_buffer() {
    let (mut harness, client, window) = visible_window();
    harness[client].draw(window, 64, 48, BLUE);
    harness.show();
    assert_eq!(harness[client].direct_sightings(window), 0);

    harness.take_pictures(harness.first_output(), 0);
    harness[client].draw(window, 64, 48, RED);
    harness.show();
    assert_eq!(harness[client].direct_sightings(window), 1);
}
