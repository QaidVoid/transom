//! What happens when the GPU or the display is gone for a while.

use std::time::Duration;

use transom_config::Config;
use transom_core::{LayoutKind, Settings};
use transom_test::{ClientId, Harness, VirtualMonitor, VirtualOutput, Window};

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const REFRESH: Duration = Duration::from_millis(10);

/// The time after a refresh at which the next frame starts.
const START: Duration = Duration::from_millis(9);

/// An output that refreshes every ten milliseconds.
const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 64,
    height: 48,
    scale: 1.0,
    refresh: 100_000,
};

fn open(harness: &mut Harness, client: ClientId, color: [u8; 3]) -> Window {
    let window = harness[client].open_window();
    harness.settle();
    answer(harness, client, window, color);
    window
}

/// Lets a client draw a window as large as it should be.
fn answer(harness: &mut Harness, client: ClientId, window: Window, color: [u8; 3]) {
    harness[client].acknowledge(window);
    let size = harness[client].configure(window);
    let size = size.expect("the window has a size");
    harness[client].draw(window, size.width, size.height, color);
}

/// Two windows side by side, once everything rests.
fn two_windows() -> (Harness, ClientId, [Window; 2]) {
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&Config {
        settings: Settings {
            layout: LayoutKind::Tile,
            ..Settings::default()
        },
        border: 0,
        ..Config::default()
    });
    let client = harness.connect();
    let first = open(&mut harness, client, RED);
    harness.show();
    let second = open(&mut harness, client, BLUE);
    harness.settle();
    answer(&mut harness, client, first, RED);
    harness.show();
    (harness, client, [first, second])
}

/// Checks that the output shows everything that it should.
fn check(harness: &mut Harness, what: &str) {
    let seen = harness.picture();
    let output = harness.first_output();
    assert!(seen == harness.full_redraw(output), "{what}");
    assert_eq!(seen.pixel(8, 24), [255, 0, 0, 255], "{what}");
    assert_eq!(seen.pixel(56, 24), [0, 255, 0, 255], "{what}");
}

#[test]
fn a_gpu_that_is_lost_at_any_step_of_a_frame_comes_back() {
    for step in ["at rest", "before", "while drawing", "on the way", "after"] {
        let (mut harness, client, [_, window]) = two_windows();
        if step == "at rest" {
            harness.lose_gpu();
        }
        harness.advance(REFRESH * 2);
        answer(&mut harness, client, window, GREEN);
        harness.settle();
        match step {
            "before" => harness.lose_gpu(),
            "while drawing" => harness.lose_gpu_while_drawing(),
            "on the way" => {
                harness.advance(START);
                harness.lose_gpu();
            }
            "after" => {
                harness.show();
                harness.lose_gpu();
                answer(&mut harness, client, window, GREEN);
            }
            _ => {}
        }
        check(&mut harness, step);
    }
}

#[test]
fn clients_go_on_slowly_until_the_gpu_works_again() {
    let (mut harness, client, [_, window]) = two_windows();
    let before = harness[client].frames(window).len();
    harness.lose_gpu();
    harness.resist(12);
    let mut seen = before;
    answer(&mut harness, client, window, GREEN);
    for _ in 0..30 {
        harness.advance(Duration::from_millis(100));
        let frames = harness[client].frames(window).len();
        if frames > seen {
            seen = frames;
            answer(&mut harness, client, window, GREEN);
        }
    }
    assert!((2..=4).contains(&(seen - before)), "{}", seen - before);
    let output = harness.first_output();
    assert_eq!(harness.counts(output).refused, 0);
    check(&mut harness, "after three seconds");
}

#[test]
fn a_window_that_closed_before_the_gpu_was_lost_is_not_drawn_any_more() {
    let (mut harness, client, [first, second]) = two_windows();
    let output = harness.first_output();
    for _ in 0..8 {
        harness[client].add_child(second, (20, 0), (4, 4), GREEN);
    }
    answer(&mut harness, client, second, BLUE);
    harness.show();
    harness.pause();
    harness[client].unmap(first);
    harness.settle();
    harness.lose_gpu();
    harness.resume();
    harness.advance(REFRESH * 2);
    let seen = harness.visible(output);
    assert_eq!(seen.pixel(8, 24), [0, 0, 0, 255]);
    assert_eq!(seen.pixel(56, 24), [0, 0, 255, 255]);
    answer(&mut harness, client, second, BLUE);
    assert_eq!(harness.picture().pixel(8, 24), [0, 0, 255, 255]);
}

#[test]
fn nothing_is_drawn_while_another_session_is_shown() {
    let (mut harness, client, [_, window]) = two_windows();
    let output = harness.first_output();
    harness.pause();
    let before = harness.counts(output).drawn;
    answer(&mut harness, client, window, GREEN);
    harness.advance(REFRESH * 100);
    assert_eq!(harness.counts(output).drawn, before);
    harness.resist(3);
    harness.resume();
    check(&mut harness, "after the return");
}

fn monitor(connector: &str) -> VirtualMonitor {
    VirtualMonitor {
        connector: connector.to_owned(),
        serial: Some(connector.to_owned()),
        modes: vec![(64, 48, 100_000)],
    }
}

#[test]
fn a_lost_gpu_is_noticed_without_a_change_when_the_system_reports_something() {
    let mut harness = Harness::on_monitors(&[monitor("A")], &Config::default());
    let output = harness.first_output();
    harness.show();
    let before = harness.counts(output).drawn;
    harness.lose_gpu();
    harness.plug(&monitor("A"));
    harness.show();
    assert_eq!(harness.counts(output).drawn, before + 1);
    assert!(harness.visible(output) == harness.full_redraw(output));
}

#[test]
fn monitors_that_changed_while_another_session_was_shown_are_followed() {
    let mut harness = Harness::on_monitors(&[monitor("A")], &Config::default());
    harness.show();
    harness.pause();
    harness.unplug("A");
    harness.plug(&monitor("B"));
    harness.settle();
    assert_eq!(harness.output_at("B"), None);
    harness.resume();
    assert_eq!(harness.output_at("A"), None);
    let output = harness.output_at("B").expect("the new monitor is used");
    harness.show();
    assert!(harness.visible(output) == harness.full_redraw(output));
}
