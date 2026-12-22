//! What clients and the user see when windows open, draw and close.

use std::time::Duration;

use transom_test::{ClientId, Harness, VirtualOutput, Window};

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const BACKGROUND: [u8; 4] = [0, 0, 0, 255];

fn harness(scale: f64) -> Harness {
    Harness::new(VirtualOutput {
        width: 300,
        height: 200,
        scale,
        refresh: 60_000,
    })
}

fn opaque([r, g, b]: [u8; 3]) -> [u8; 4] {
    [r, g, b, 255]
}

fn open_and_fill(harness: &mut Harness, client: ClientId, color: [u8; 3]) -> Window {
    let window = harness[client].open_window();
    harness.settle();
    let size = harness[client]
        .configure(window)
        .expect("a new window is configured");
    harness[client].acknowledge(window);
    harness[client].draw(window, size.width, size.height, color);
    window
}

#[test]
fn a_window_fills_the_output_with_its_color() {
    for scale in [1.0, 2.0] {
        let mut harness = harness(scale);
        let client = harness.connect();
        open_and_fill(&mut harness, client, RED);

        let picture = harness.picture();
        for (x, y) in [(0, 0), (299, 0), (0, 199), (299, 199)] {
            assert_eq!(picture.pixel(x, y), opaque(RED), "({x}, {y}) at {scale}");
        }
    }
}

#[test]
fn a_window_smaller_than_asked_starts_at_the_top_left() {
    let mut harness = harness(1.0);
    let client = harness.connect();
    let window = harness[client].open_window();
    harness.settle();
    harness[client].acknowledge(window);
    harness[client].draw(window, 100, 50, RED);

    let picture = harness.picture();
    assert_eq!(picture.pixel(99, 49), opaque(RED));
    assert_eq!(picture.pixel(100, 49), BACKGROUND);
    assert_eq!(picture.pixel(99, 50), BACKGROUND);
}

#[test]
fn a_client_that_never_acknowledges_does_not_block_others() {
    let mut harness = harness(1.0);
    let stubborn = harness.connect();
    let polite = harness.connect();
    let ignored = harness[stubborn].open_window();
    harness.settle();
    assert!(harness[stubborn].configure(ignored).is_some());

    let window = open_and_fill(&mut harness, polite, BLUE);
    harness.advance(Duration::from_secs(1));

    assert_eq!(harness.picture().pixel(150, 100), opaque(BLUE));
    assert_eq!(harness[polite].frames(window).len(), 1);
}

#[test]
fn closing_a_window_reveals_the_one_below() {
    let mut harness = harness(1.0);
    let client = harness.connect();
    open_and_fill(&mut harness, client, RED);
    let top = open_and_fill(&mut harness, client, BLUE);
    assert_eq!(harness.picture().pixel(150, 100), opaque(BLUE));

    harness[client].close(top);

    assert_eq!(harness.picture().pixel(150, 100), opaque(RED));
}

#[test]
fn a_client_may_draw_again_once_the_output_refreshes() {
    let mut harness = harness(1.0);
    let client = harness.connect();
    let window = open_and_fill(&mut harness, client, RED);

    harness.advance(Duration::from_millis(16));
    assert!(harness[client].frames(window).is_empty());

    harness.advance(Duration::from_millis(1));
    assert_eq!(harness[client].frames(window), [16]);
}
