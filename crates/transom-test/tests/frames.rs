//! When outputs draw, how much of them, and what clients learn about it.

use std::time::Duration;

use arbtest::arbitrary::{Result, Unstructured};
use transom_config::{Clipboard, Config};
use transom_core::{Action, LayoutKind, OutputRef, Settings, WorkspaceRef};
use transom_test::{
    ClientId, Edges, Harness, KeyboardInteractivity, Layer, PanelWish, Sighting, VirtualOutput,
    Window,
};

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255, 255, 255];
const REFRESH: Duration = Duration::from_millis(10);

/// The time after a refresh at which the next frame starts, on a display that
/// needs no time to draw.
const START: Duration = Duration::from_millis(9);

/// An output that refreshes every ten milliseconds.
const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 64,
    height: 48,
    scale: 1.0,
    refresh: 100_000,
};

/// A panel along the upper edge that takes no space from the windows.
const BAR: PanelWish = PanelWish {
    layer: Layer::Top,
    size: (0, 10),
    edges: Edges::Top.union(Edges::Left).union(Edges::Right),
    zone: 0,
    zone_edge: None,
    margins: [0; 4],
    keyboard: KeyboardInteractivity::None,
};

/// Every window fills the output, and the last one lies above the others.
fn plain() -> Harness {
    plain_on(OUTPUT)
}

fn plain_on(output: VirtualOutput) -> Harness {
    let mut harness = Harness::new(output);
    harness.configure(&Config {
        settings: Settings {
            layout: LayoutKind::Monocle,
            ..Settings::default()
        },
        border: 0,
        ..Config::default()
    });
    harness
}

fn open(harness: &mut Harness, client: ClientId) -> Window {
    let window = harness[client].open_window();
    harness.settle();
    harness[client].acknowledge(window);
    window
}

/// A client with a red window that fills the output, once everything rests.
fn red_window() -> (Harness, ClientId, Window) {
    let mut harness = plain();
    let client = harness.connect();
    let window = open(&mut harness, client);
    harness[client].draw(window, 64, 48, RED);
    harness.show();
    (harness, client, window)
}

/// Lets a client draw a new picture each time it is asked to.
fn play(harness: &mut Harness, client: ClientId, window: Window, time: Duration) -> usize {
    let before = harness[client].frames(window).len();
    let mut seen = before;
    for step in 0..time.as_millis() {
        harness.advance(Duration::from_millis(1));
        let frames = harness[client].frames(window).len();
        if frames > seen {
            seen = frames;
            let color = if step % 2 == 0 { RED } else { BLUE };
            harness[client].draw(window, 64, 48, color);
        }
    }
    seen - before
}

#[test]
fn an_output_draws_once_for_each_change_and_never_without_one() {
    let (mut harness, client, window) = red_window();
    let output = harness.first_output();
    let before = harness.counts(output);

    harness[client].draw(window, 64, 48, BLUE);
    harness.advance(Duration::from_secs(60));
    assert_eq!(harness.visible(output).pixel(5, 5), [0, 0, 255, 255]);
    harness[client].draw(window, 64, 48, WHITE);
    harness.advance(Duration::from_secs(60));

    let after = harness.counts(output);
    assert_eq!(after.drawn - before.drawn, 2);
    assert_eq!(after.skipped, before.skipped);
}

#[test]
fn a_blinking_cursor_repaints_only_its_own_area() {
    let (mut harness, client, window) = red_window();
    let output = harness.first_output();
    harness.show();
    for _ in 0..3 {
        harness[client].paint(window, (20, 10), (2, 8), WHITE);
        harness.show();
    }
    let before = harness.counts(output).pixels;

    for color in [RED, WHITE, RED, WHITE] {
        harness[client].paint(window, (20, 10), (2, 8), color);
        harness.show();
    }

    assert_eq!(harness.counts(output).pixels - before, 4 * 2 * 8);
}

#[test]
fn a_picture_is_seen_at_the_next_refresh() {
    let (mut harness, client, window) = red_window();
    let pictures = harness[client].sightings(window).len();
    let frames = harness[client].frames(window).len();
    let Some(Sighting::Seen(start)) = harness[client].sightings(window)[pictures - 1] else {
        panic!("the first picture was seen");
    };
    harness.advance(Duration::from_millis(4));

    harness[client].draw(window, 64, 48, BLUE);
    harness.advance(Duration::from_millis(5));
    assert_eq!(harness[client].sightings(window)[pictures], None);
    assert_eq!(harness[client].frames(window).len(), frames);
    harness.advance(Duration::from_millis(1));

    let seen = Sighting::Seen(start + REFRESH);
    assert_eq!(harness[client].sightings(window)[pictures], Some(seen));
    assert_eq!(harness[client].frames(window).len(), frames + 1);
}

#[test]
fn only_pictures_that_reached_the_display_count_as_seen() {
    let (mut harness, client, window) = red_window();
    let first = harness[client].sightings(window).len();

    harness[client].draw(window, 64, 48, BLUE);
    harness.advance(START);
    harness[client].draw(window, 64, 48, WHITE);
    harness.settle();
    harness[client].draw(window, 64, 48, RED);
    harness.show();

    let sightings = &harness[client].sightings(window)[first..];
    let [
        Some(Sighting::Seen(blue)),
        Some(Sighting::Unseen),
        Some(Sighting::Seen(red)),
    ] = sightings
    else {
        panic!("only the picture in the middle was never seen, but got {sightings:?}");
    };
    assert_eq!(*red - *blue, REFRESH);
}

#[test]
fn a_refused_frame_is_drawn_again_without_a_new_change() {
    let (mut harness, client, window) = red_window();
    let output = harness.first_output();
    let first = harness[client].sightings(window).len();

    harness.refuse(output, 3);
    harness[client].paint(window, (0, 0), (8, 8), BLUE);
    harness.show();

    assert_eq!(harness.counts(output).refused, 3);
    assert_eq!(harness.visible(output), harness.full_redraw(output));
    let sighting = harness[client].sightings(window)[first];
    assert!(matches!(sighting, Some(Sighting::Seen(_))), "{sighting:?}");
}

#[test]
fn a_refused_picture_that_was_replaced_was_never_seen() {
    let (mut harness, client, window) = red_window();
    let output = harness.first_output();
    let first = harness[client].sightings(window).len();

    harness.refuse(output, 2);
    harness[client].draw(window, 64, 48, BLUE);
    harness.advance(START);
    assert_eq!(harness.counts(output).refused, 2);
    harness[client].draw(window, 64, 48, WHITE);
    harness.show();

    let sightings = &harness[client].sightings(window)[first..];
    assert_eq!(sightings[0], Some(Sighting::Unseen));
    assert!(matches!(sightings[1], Some(Sighting::Seen(_))));
}

#[test]
fn a_late_frame_counts_the_refreshes_it_missed() {
    let (mut harness, client, window) = red_window();
    let output = harness.first_output();
    harness.delay(output, 3);
    harness[client].draw(window, 64, 48, BLUE);
    harness.show();
    assert_eq!(harness.counts(output).missed, 3);
}

#[test]
fn a_frame_shows_what_changed_shortly_before_its_refresh() {
    let (mut harness, client, window) = red_window();
    let output = harness.first_output();

    harness.advance(Duration::from_millis(1));
    harness[client].draw(window, 64, 48, BLUE);
    harness.advance(Duration::from_millis(7));
    harness[client].draw(window, 64, 48, WHITE);
    harness.advance(Duration::from_millis(2));

    assert_eq!(harness.visible(output).pixel(5, 5), [255; 4]);
}

#[test]
fn a_display_that_gets_slower_misses_only_one_refresh() {
    let (mut harness, client, window) = red_window();
    let output = harness.first_output();
    harness.slow_down(output, Duration::from_millis(6));
    harness[client].draw(window, 64, 48, BLUE);
    let before = harness.counts(output);

    play(&mut harness, client, window, Duration::from_secs(1));

    let after = harness.counts(output);
    assert_eq!(after.missed - before.missed, 1);
    let drawn = after.drawn - before.drawn;
    assert!((97..=99).contains(&drawn), "it drew {drawn} times");
}

#[test]
fn a_frame_that_cannot_be_ready_in_time_waits_for_newer_content() {
    let (mut harness, client, window) = red_window();
    let output = harness.first_output();
    harness.slow_down(output, Duration::from_millis(6));
    harness[client].draw(window, 64, 48, BLUE);
    harness.show();

    harness.advance(Duration::from_millis(5));
    harness[client].draw(window, 64, 48, RED);
    harness.advance(Duration::from_millis(3));
    harness[client].draw(window, 64, 48, WHITE);
    harness.advance(Duration::from_millis(12));

    assert_eq!(harness.visible(output).pixel(5, 5), [255; 4]);
}

#[test]
fn a_late_frame_makes_the_next_ones_start_earlier() {
    let (mut harness, client, window) = red_window();
    let output = harness.first_output();
    harness.delay(output, 1);
    harness[client].draw(window, 64, 48, BLUE);
    harness.show();

    harness[client].draw(window, 64, 48, WHITE);
    harness.advance(Duration::from_millis(8));
    harness[client].draw(window, 64, 48, RED);
    harness.advance(Duration::from_millis(2));

    assert_eq!(harness.visible(output).pixel(5, 5), [255; 4]);
}

#[test]
fn a_client_that_fills_the_display_is_shown_without_drawing() {
    let (mut harness, client, window) = red_window();
    let output = harness.first_output();
    harness.take_pictures(output, 0);
    let before = harness.counts(output);

    for color in [BLUE, WHITE, BLUE] {
        harness[client].draw(window, 64, 48, color);
        harness.show();
    }

    let after = harness.counts(output);
    assert_eq!(after.direct - before.direct, 3);
    assert_eq!((after.drawn, after.pixels), (before.drawn, before.pixels));
    assert_eq!(harness.visible(output), harness.full_redraw(output));
}

#[test]
fn a_panel_above_a_client_that_is_shown_directly_can_be_seen() {
    let (mut harness, client, window) = red_window();
    let output = harness.first_output();
    harness.take_pictures(output, 0);
    harness[client].draw(window, 64, 48, BLUE);
    harness.show();
    let direct = harness.counts(output).direct;

    let above = harness.connect();
    let panel = harness[above].open_panel(None, BAR);
    harness.settle();
    harness[above].draw_panel(panel, WHITE);
    harness.show();

    let picture = harness.visible(output);
    assert_eq!(picture.pixel(5, 5), [255; 4]);
    assert_eq!(picture.pixel(5, 20), [0, 0, 255, 255]);
    assert_eq!(harness.counts(output).direct, direct);
}

#[test]
fn a_refused_picture_of_a_client_is_drawn_before_the_same_refresh() {
    let (mut harness, client, window) = red_window();
    let output = harness.first_output();
    harness.take_pictures(output, 0);
    harness.refuse(output, 1);
    let before = harness.counts(output);

    harness[client].draw(window, 64, 48, BLUE);
    harness.advance(REFRESH);

    let after = harness.counts(output);
    assert_eq!(harness.visible(output).pixel(5, 5), [0, 0, 255, 255]);
    assert_eq!(after.refused - before.refused, 1);
    assert_eq!(after.drawn - before.drawn, 1);
    assert_eq!(after.direct, before.direct);
}

#[test]
fn the_first_frame_that_a_display_accepts_shows_the_newest_picture() {
    arbtest::arbtest(|input| {
        let (mut harness, client, window) = red_window();
        let output = harness.first_output();
        if input.arbitrary()? {
            harness.take_pictures(output, input.int_in_range(0..=5)?);
        }
        let refusals = input.int_in_range(0..=9)?;
        harness.refuse(output, refusals);
        for refresh in 0.. {
            let mut color = RED;
            for _ in 0..input.int_in_range(1..=3)? {
                color = [input.arbitrary()?, input.arbitrary()?, refresh];
                harness[client].draw(window, 64, 48, color);
                harness.settle();
            }
            let accepted = |harness: &Harness| {
                let counts = harness.counts(output);
                counts.drawn + counts.direct
            };
            let before = accepted(&harness);
            harness.advance(REFRESH);
            if accepted(&harness) > before {
                let [red, green, blue] = color;
                let pixel = harness.visible(output).pixel(5, 5);
                assert_eq!(pixel, [red, green, blue, 255]);
                assert_eq!(harness.counts(output).refused, u64::from(refusals));
                return Ok(());
            }
        }
        Ok(())
    })
    .budget_ms(1_000);
}

#[test]
fn a_client_that_draws_nothing_may_still_ask_when_to_draw() {
    let (mut harness, client, window) = red_window();
    let output = harness.first_output();
    let drawn = harness.counts(output).drawn;
    let before = harness[client].frames(window).len();

    for asked in 1..=5 {
        harness[client].ask(window);
        harness.advance(REFRESH);
        assert_eq!(harness[client].frames(window).len(), before + asked);
    }

    assert_eq!(harness.counts(output).drawn, drawn);
}

#[test]
fn a_hidden_window_draws_about_once_a_second() {
    let (mut harness, client, hidden) = red_window();
    let above = open(&mut harness, client);
    harness[client].draw(above, 64, 48, BLUE);
    harness.show();
    harness[client].draw(hidden, 64, 48, WHITE);

    let frames = play(&mut harness, client, hidden, Duration::from_secs(5));

    assert!((4..=5).contains(&frames), "it was asked {frames} times");
}

#[test]
fn every_output_refreshes_at_its_own_rate() {
    let mut harness = plain();
    let fast = harness.add_output(VirtualOutput {
        position: (64, 0),
        refresh: 250_000,
        ..OUTPUT
    });
    let (slow_client, fast_client) = (harness.connect(), harness.connect());
    let slow_window = open(&mut harness, slow_client);
    let fast_window = open(&mut harness, fast_client);
    harness[slow_client].draw(slow_window, 64, 48, RED);
    harness[fast_client].draw(fast_window, 64, 48, RED);
    harness.act(Action::SendToWorkspace {
        window: None,
        whole_group: false,
        workspace: WorkspaceRef::On(OutputRef::Id(fast)),
        follow: false,
    });
    harness.show();
    let slow = harness.first_output();
    let before = [slow, fast].map(|output| harness.counts(output).drawn);

    for _ in 0..100 {
        for (client, window) in [(slow_client, slow_window), (fast_client, fast_window)] {
            let color = if harness[client].frames(window).len() % 2 == 0 {
                RED
            } else {
                BLUE
            };
            harness[client].draw(window, 64, 48, color);
        }
        harness.advance(Duration::from_millis(2));
    }

    let after = [slow, fast].map(|output| harness.counts(output).drawn);
    assert!((19..=21).contains(&(after[0] - before[0])), "{after:?}");
    assert!((49..=51).contains(&(after[1] - before[1])), "{after:?}");
}

#[test]
fn the_windows_of_a_lost_output_go_to_another() {
    let mut harness = plain();
    let client = harness.connect();
    let window = open(&mut harness, client);
    harness[client].draw(window, 64, 48, RED);
    harness.show();
    let other = harness.add_output(VirtualOutput {
        position: (64, 0),
        width: 32,
        ..OUTPUT
    });
    harness.show();
    let first = harness[client].sightings(window).len();

    harness[client].draw(window, 64, 48, BLUE);
    harness.advance(START);
    harness.remove_output(harness.first_output());
    harness.show();

    assert_eq!(
        harness[client].sightings(window)[first],
        Some(Sighting::Unseen)
    );
    assert_eq!(harness.visible(other).pixel(5, 5), [0, 0, 255, 255]);
    let configure = harness[client].configure(window).map(|it| it.width);
    assert_eq!(configure, Some(32));
}

/// Lets clients, windows and the display do anything for a while.
fn disorder(harness: &mut Harness, input: &mut Unstructured<'_>) -> Result<()> {
    let client = harness.connect();
    let output = harness.first_output();
    let mut windows = Vec::new();
    for _ in 0..input.int_in_range(1..=40)? {
        let color = [input.arbitrary()?, input.arbitrary()?, input.arbitrary()?];
        match input.int_in_range(0..=12)? {
            0 if windows.len() < 4 => {
                let window = open(harness, client);
                let (width, height) = (input.int_in_range(8..=70)?, input.int_in_range(8..=50)?);
                harness[client].draw(window, width, height, color);
                windows.push((window, width, height));
            }
            1 if !windows.is_empty() => {
                let window = windows.swap_remove(input.choose_index(windows.len())?);
                harness[client].close(window.0);
            }
            2 => harness.refuse(output, input.int_in_range(1..=3)?),
            3 => harness.delay(output, input.int_in_range(1..=3)?),
            12 => harness.take_pictures(output, input.int_in_range(0..=2)?),
            4 | 5 => harness.advance(Duration::from_millis(input.int_in_range(1..=25)?)),
            6 | 7 if !windows.is_empty() => {
                let index = input.choose_index(windows.len())?;
                let (window, width, height) = &mut windows[index];
                let asked = harness[client].configure(*window);
                let asked = asked.expect("an open window is configured");
                if asked.width > 0 && asked.height > 0 {
                    (*width, *height) = (asked.width, asked.height);
                }
                harness[client].acknowledge(*window);
                harness[client].draw(*window, *width, *height, color);
            }
            _ if !windows.is_empty() => {
                let (window, width, height) = *input.choose(&windows)?;
                let (x, y) = (
                    input.int_in_range(0..=width - 1)?,
                    input.int_in_range(0..=height - 1)?,
                );
                let size = (
                    input.int_in_range(1..=width - x)?,
                    input.int_in_range(1..=height - y)?,
                );
                harness[client].paint(window, (x, y), size, color);
            }
            _ => {}
        }
    }
    Ok(())
}

#[test]
fn a_change_in_a_stretched_picture_leaves_no_edge() {
    for scale in [1.25, 1.5, 1.75, 3.0, 5.0] {
        let mut harness = plain_on(VirtualOutput { scale, ..OUTPUT });
        let client = harness.connect();
        let window = open(&mut harness, client);
        let size = harness[client].configure(window).expect("it is configured");
        let output = harness.first_output();
        harness[client].draw(window, size.width, size.height, RED);
        harness.show();
        for (x, color) in (0..size.width - 2).zip([BLUE, WHITE].into_iter().cycle()) {
            harness[client].paint(window, (x, 3), (2, 2), color);
            harness.show();
            let visible = harness.visible(output);
            assert!(
                visible == harness.full_redraw(output),
                "something of the old picture is seen at {scale}"
            );
        }
    }
}

#[test]
fn drawing_only_what_changed_looks_the_same_as_drawing_everything() {
    arbtest::arbtest(|input| {
        let scale = *input.choose(&[1.0, 1.25, 1.5, 1.75])?;
        let output = VirtualOutput { scale, ..OUTPUT };
        let mut harness = match input.arbitrary()? {
            true => plain_on(output),
            false => Harness::new(output),
        };
        disorder(&mut harness, input)?;
        harness.show();
        let output = harness.first_output();
        assert!(
            harness.visible(output) == harness.full_redraw(output),
            "the display shows something else than the windows"
        );
        Ok(())
    })
    .size_min(1 << 9)
    .size_max(1 << 11)
    .budget_ms(3_000);
}

#[test]
fn a_change_of_other_settings_draws_nothing_and_tells_clients_nothing() {
    let (mut harness, client, window) = red_window();
    let output = harness.first_output();
    let config = Config {
        settings: Settings {
            layout: LayoutKind::Monocle,
            ..Settings::default()
        },
        border: 0,
        ..Config::default()
    };
    let before = harness.counts(output);
    let keymaps = harness[client].keymap().1;
    let configures = harness[client].configures(window).len();
    harness.configure(&Config {
        env: [("FLAVOR".to_owned(), "salt".to_owned())].into(),
        clipboard: Clipboard {
            has_primary: !config.clipboard.has_primary,
            ..config.clipboard
        },
        ..config
    });
    harness.show();
    assert_eq!(harness.counts(output), before);
    assert_eq!(harness[client].keymap().1, keymaps);
    assert_eq!(harness[client].configures(window).len(), configures);
}
