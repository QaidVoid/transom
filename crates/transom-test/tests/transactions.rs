//! What is seen while windows change their sizes together.

use std::{collections::BTreeMap, time::Duration};

use arbtest::arbitrary::{Result, Unstructured};
use transom_config::Config;
use transom_core::{
    Action, Change, Direction, LayoutKind, Length, Settings, TileSettings, WindowCommand,
};
use transom_test::{Client, ClientId, Configure, Harness, Picture, VirtualOutput, Window};

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255, 255, 255];
const LIMIT: Duration = Duration::from_millis(150);

/// An output that refreshes every ten milliseconds.
const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 80,
    height: 40,
    scale: 1.0,
    refresh: 100_000,
};

/// The first window takes three quarters, and nothing is between windows.
fn harness() -> Harness {
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&Config {
        settings: Settings {
            layout: LayoutKind::Tile,
            tile: TileSettings {
                share: 750_000,
                ..TileSettings::default()
            },
            ..Settings::default()
        },
        border: 0,
        ..Config::default()
    });
    harness
}

fn millis(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

fn fill(harness: &mut Harness, (client, window): (ClientId, Window), color: [u8; 3]) {
    harness.settle();
    let size = harness[client].configure(window).expect("it is configured");
    harness[client].acknowledge(window);
    harness[client].draw(window, size.width, size.height, color);
    harness.settle();
}

/// A red window on the left and a blue one on the right, each of a client of
/// its own.
fn two_windows() -> (Harness, [(ClientId, Window); 2]) {
    let mut harness = harness();
    let windows = [RED, BLUE].map(|color| {
        let client = harness.connect();
        let window = (client, harness[client].open_window());
        fill(&mut harness, window, color);
        window
    });
    fill(&mut harness, windows[0], RED);
    harness.show();
    assert_eq!(stripes(&visible(&mut harness)), [(RED, 60), (BLUE, 20)]);
    (harness, windows)
}

fn visible(harness: &mut Harness) -> Picture {
    let output = harness.first_output();
    harness.visible(output)
}

/// The colors of a row of pixels from left to right, with their widths.
fn stripes(picture: &Picture) -> Vec<([u8; 3], usize)> {
    let mut stripes: Vec<([u8; 3], usize)> = Vec::new();
    for x in 0..80 {
        let [r, g, b, _] = picture.pixel(x, 20);
        match stripes.last_mut() {
            Some((color, width)) if *color == [r, g, b] => *width += 1,
            _ => stripes.push(([r, g, b], 1)),
        }
    }
    stripes
}

fn swap(direction: Direction) -> Action {
    Action::ChangeWindow {
        window: None,
        command: WindowCommand::Move {
            direction,
            whole_group: false,
        },
    }
}

fn last(harness: &mut Harness, (client, window): (ClientId, Window)) -> Configure {
    harness.settle();
    harness[client].configure(window).expect("it is configured")
}

#[test]
fn windows_that_swap_change_in_one_frame() {
    let (mut harness, [red, blue]) = two_windows();
    let before = visible(&mut harness);

    harness.act(swap(Direction::Left));
    harness.advance(millis(30));
    assert!(visible(&mut harness) == before);
    fill(&mut harness, red, RED);
    harness.advance(millis(60));
    assert!(visible(&mut harness) == before);
    fill(&mut harness, blue, BLUE);
    harness.advance(millis(10));

    assert_eq!(stripes(&visible(&mut harness)), [(BLUE, 60), (RED, 20)]);
}

#[test]
fn a_slow_client_delays_the_others_only_up_to_the_limit() {
    let (mut harness, [red, blue]) = two_windows();
    let before = visible(&mut harness);

    harness.act(swap(Direction::Left));
    fill(&mut harness, blue, BLUE);
    harness.advance(LIMIT - millis(1));
    assert!(visible(&mut harness) == before);
    harness.advance(millis(11));

    let after = visible(&mut harness);
    assert_eq!(stripes(&after), [(BLUE, 60), (RED, 20)]);
    fill(&mut harness, red, WHITE);
    harness.advance(millis(10));
    assert_eq!(stripes(&visible(&mut harness)), [(BLUE, 60), (WHITE, 20)]);
}

#[test]
fn a_late_window_that_is_too_small_is_filled_up() {
    let (mut harness, [red, _]) = two_windows();
    harness.act(swap(Direction::Left));
    fill(&mut harness, red, RED);
    harness.advance(LIMIT + millis(10));

    let after = stripes(&visible(&mut harness));
    let [(BLUE, 20), (filling, 40), (RED, 20)] = after[..] else {
        panic!("the blue window should be filled up, but this is seen: {after:?}");
    };
    assert_ne!(filling, [0, 0, 0]);
}

#[test]
fn a_late_window_that_catches_up_is_drawn_completely() {
    let (mut harness, [red, blue]) = two_windows();
    harness.act(swap(Direction::Left));
    fill(&mut harness, blue, BLUE);
    harness.advance(LIMIT + millis(10));

    harness[red.0].acknowledge(red.1);
    for color in [WHITE, GREEN, BLUE] {
        harness[blue.0].paint(blue.1, (0, 0), (2, 2), color);
        harness.show();
    }
    harness[red.0].draw_carelessly(red.1, (20, 40), ((5, 5), (5, 5)), WHITE);
    harness.advance(millis(10));
    assert_eq!(stripes(&visible(&mut harness)), [(BLUE, 60), (WHITE, 20)]);
}

#[test]
fn a_client_that_agrees_to_a_size_but_draws_nothing_is_not_filled_up() {
    let (mut harness, [red, blue]) = two_windows();
    harness.act(swap(Direction::Left));
    fill(&mut harness, red, RED);
    harness.advance(LIMIT + millis(10));
    harness[blue.0].acknowledge(blue.1);
    harness.advance(millis(20));
    let expected = [(BLUE, 20), ([0, 0, 0], 40), (RED, 20)];
    assert_eq!(stripes(&visible(&mut harness)), expected);
}

#[test]
fn a_client_that_was_late_does_not_delay_the_next_change() {
    let (mut harness, [_, blue]) = two_windows();
    harness.act(swap(Direction::Left));
    harness.advance(LIMIT + millis(10));
    fill(&mut harness, blue, BLUE);

    harness.act(swap(Direction::Right));
    fill(&mut harness, blue, BLUE);
    harness.advance(millis(20));
    assert_eq!(stripes(&visible(&mut harness)), [(RED, 60), (BLUE, 20)]);
}

#[test]
fn only_a_commit_that_follows_the_new_size_counts_as_ready() {
    let (mut harness, [red, blue]) = two_windows();
    harness.act(swap(Direction::Left));
    fill(&mut harness, blue, BLUE);

    harness[red.0].draw(red.1, 60, 40, GREEN);
    harness.advance(millis(20));
    assert_eq!(stripes(&visible(&mut harness)), [(GREEN, 60), (BLUE, 20)]);
    harness[red.0].acknowledge(red.1);
    harness.advance(millis(20));
    assert_eq!(stripes(&visible(&mut harness)), [(GREEN, 60), (BLUE, 20)]);
    harness[red.0].draw(red.1, 20, 40, RED);
    harness.advance(millis(10));
    assert_eq!(stripes(&visible(&mut harness)), [(BLUE, 60), (RED, 20)]);
}

#[test]
fn a_window_that_is_ready_shows_nothing_newer_before_the_others() {
    let (mut harness, [red, blue]) = two_windows();
    let before = visible(&mut harness);
    harness.act(swap(Direction::Left));
    fill(&mut harness, blue, BLUE);
    for color in [WHITE, GREEN] {
        harness.advance(millis(20));
        fill(&mut harness, blue, color);
        assert!(visible(&mut harness) == before);
    }
    harness.advance(millis(20));
    assert!(visible(&mut harness) == before);
    fill(&mut harness, red, RED);
    harness.advance(millis(10));
    assert_eq!(stripes(&visible(&mut harness)), [(GREEN, 60), (RED, 20)]);
}

/// Makes the left window narrower twice, by ten pixels each time.
fn shrink_twice(harness: &mut Harness, windows: [(ClientId, Window); 2]) {
    for width in [50, 40] {
        shrink(harness);
        assert_eq!(last(harness, windows[0]).width, width);
    }
}

#[test]
fn a_client_may_skip_a_size() {
    let (mut harness, windows) = two_windows();
    let before = visible(&mut harness);
    shrink_twice(&mut harness, windows);
    fill(&mut harness, windows[0], RED);
    harness.advance(millis(20));
    assert!(visible(&mut harness) == before);
    fill(&mut harness, windows[1], BLUE);
    harness.advance(millis(10));
    assert_eq!(stripes(&visible(&mut harness)), [(RED, 40), (BLUE, 40)]);
}

#[test]
fn an_answer_to_an_old_size_shows_the_old_change() {
    let (mut harness, windows) = two_windows();
    shrink(&mut harness);
    harness.settle();
    for ((client, window), width, color) in [(windows[0], 50, RED), (windows[1], 30, BLUE)] {
        harness[client].acknowledge(window);
        assert_eq!(last(&mut harness, (client, window)).width, width);
        harness[client].draw(window, width, 40, color);
    }
    shrink(&mut harness);
    harness.advance(millis(20));
    assert_eq!(stripes(&visible(&mut harness)), [(RED, 50), (BLUE, 30)]);
    for (window, color) in windows.into_iter().zip([RED, BLUE]) {
        fill(&mut harness, window, color);
    }
    harness.advance(millis(10));
    assert_eq!(stripes(&visible(&mut harness)), [(RED, 40), (BLUE, 40)]);
}

#[test]
fn changes_that_keep_coming_do_not_delay_the_first_one() {
    let (mut harness, [_, blue]) = two_windows();
    let before = visible(&mut harness);
    for _ in 0..15 {
        harness.act(Action::ChangeWindow {
            window: None,
            command: WindowCommand::Width(Change::By(Length::Pixels(1))),
        });
        fill(&mut harness, blue, BLUE);
        assert!(visible(&mut harness) == before);
        harness.advance(millis(10));
    }
    harness.advance(millis(10));
    assert!(visible(&mut harness) != before);
}

#[test]
fn a_window_that_goes_away_is_seen_until_the_others_take_its_place() {
    let ways: [fn(&mut Client, Window); 3] =
        [Client::unmap, Client::close, |client, _| client.crash()];
    for go in ways {
        let (mut harness, [red, blue]) = two_windows();
        let before = visible(&mut harness);
        go(&mut harness[blue.0], blue.1);
        harness.advance(millis(50));
        assert!(visible(&mut harness) == before);
        fill(&mut harness, red, RED);
        harness.advance(millis(10));
        assert_eq!(stripes(&visible(&mut harness)), [(RED, 80)]);
    }
}

/// Makes the left window ten pixels narrower.
fn shrink(harness: &mut Harness) {
    harness.act(Action::ChangeWindow {
        window: None,
        command: WindowCommand::Width(Change::By(Length::Pixels(10))),
    });
}

/// Lets time pass and expects the same picture all the time.
fn expect_no_change(harness: &mut Harness, before: &Picture) {
    for _ in 0..20 {
        harness.advance(millis(1));
        assert!(visible(harness) == *before);
    }
}

#[test]
fn a_window_that_closes_while_all_others_are_ready_leaves_no_hole() {
    let (mut harness, [red, blue]) = two_windows();
    let before = visible(&mut harness);
    shrink(&mut harness);
    fill(&mut harness, red, RED);
    harness[blue.0].close(blue.1);
    expect_no_change(&mut harness, &before);
    fill(&mut harness, red, RED);
    harness.advance(millis(10));
    assert_eq!(stripes(&visible(&mut harness)), [(RED, 80)]);
}

#[test]
fn a_ready_window_that_goes_away_is_seen_as_it_was() {
    let (mut harness, [red, blue]) = two_windows();
    let before = visible(&mut harness);
    shrink(&mut harness);
    fill(&mut harness, blue, BLUE);
    shrink(&mut harness);
    harness[blue.0].unmap(blue.1);
    expect_no_change(&mut harness, &before);
    fill(&mut harness, red, RED);
    harness.advance(millis(10));
    assert_eq!(stripes(&visible(&mut harness)), [(RED, 80)]);
}

#[test]
fn an_answer_to_a_size_that_was_replaced_is_not_seen() {
    let (mut harness, [red, blue]) = two_windows();
    let before = visible(&mut harness);
    shrink(&mut harness);
    harness[red.0].acknowledge(red.1);
    harness[blue.0].close(blue.1);
    harness.settle();
    harness[red.0].draw(red.1, 50, 40, RED);
    expect_no_change(&mut harness, &before);
    fill(&mut harness, red, RED);
    harness.advance(millis(10));
    assert_eq!(stripes(&visible(&mut harness)), [(RED, 80)]);
}

#[test]
fn a_window_that_opens_appears_when_the_others_made_space() {
    let mut harness = harness();
    let first = harness.connect();
    let red = (first, harness[first].open_window());
    fill(&mut harness, red, RED);
    harness.show();

    let blue = (first, harness[first].open_window());
    fill(&mut harness, blue, BLUE);
    harness.advance(millis(50));
    assert_eq!(stripes(&visible(&mut harness)), [(RED, 80)]);
    fill(&mut harness, red, RED);
    harness.advance(millis(10));
    assert_eq!(stripes(&visible(&mut harness)), [(RED, 60), (BLUE, 20)]);
}

/// A client that needs some time for every answer.
struct Slow {
    client: ClientId,
    window: Window,
    color: [u8; 3],
    answered: usize,
    asked: Option<Duration>,
}

/// Lets time pass. Clients answer after at most 40 milliseconds, and every
/// frame has to be complete.
fn pass(
    harness: &mut Harness,
    windows: &mut [Slow],
    now: &mut Duration,
    time: u64,
    input: &mut Unstructured<'_>,
) -> Result<()> {
    for _ in 0..time {
        for slow in windows.iter_mut() {
            let configures = harness[slow.client].configures(slow.window).len();
            if configures <= slow.answered {
                continue;
            }
            let asked = *slow.asked.get_or_insert(*now);
            if *now - asked >= millis(38) || input.ratio(1, 20)? {
                slow.asked = None;
                slow.answered = configures;
                fill(harness, (slow.client, slow.window), slow.color);
            }
        }
        harness.advance(millis(1));
        *now += millis(1);
        check(&visible(harness));
    }
    Ok(())
}

/// Every window has to be a rectangle, and nothing may be left between them.
fn check(picture: &Picture) {
    let mut areas = BTreeMap::new();
    for (y, x) in (0..40).flat_map(|y| (0..80).map(move |x| (y, x))) {
        let color = picture.pixel(x, y);
        assert_ne!(color, [0, 0, 0, 255], "there is a hole at ({x}, {y})");
        let area = areas.entry(color).or_insert((x, x, y, y, 0));
        let (left, right, top, bottom, pixels) = *area;
        *area = (
            left.min(x),
            right.max(x),
            top.min(y),
            bottom.max(y),
            pixels + 1,
        );
    }
    for (color, (left, right, top, bottom, pixels)) in areas {
        let size = (right + 1 - left) * (bottom + 1 - top);
        assert_eq!(size, pixels, "{color:?} is not a rectangle");
    }
}

fn disorder(input: &mut Unstructured<'_>) -> Result<()> {
    let mut harness = harness();
    let mut now = Duration::ZERO;
    let client = harness.connect();
    let window = harness[client].open_window();
    fill(&mut harness, (client, window), [10, 10, 10]);
    harness.show();
    let first = Slow {
        client,
        window,
        color: [10, 10, 10],
        answered: harness[client].configures(window).len(),
        asked: None,
    };
    let mut windows = vec![first];
    let mut opened = 0;
    for _ in 0..input.int_in_range(1..=8)? {
        for _ in 0..input.int_in_range(1..=3)? {
            match input.int_in_range(0..=4)? {
                0 if windows.len() < 4 => {
                    let client = if input.arbitrary()? {
                        harness.connect()
                    } else {
                        windows[0].client
                    };
                    let window = harness[client].open_window();
                    harness.settle();
                    opened += 1;
                    windows.push(Slow {
                        client,
                        window,
                        color: [200, 100, opened],
                        answered: 0,
                        asked: None,
                    });
                }
                1 if windows.iter().filter(|it| it.answered > 0).count() > 1 => {
                    let open = windows.iter().filter(|it| it.answered > 0).count();
                    let chosen = input.choose_index(open)?;
                    let mut open = (0..windows.len()).filter(|it| windows[*it].answered > 0);
                    let chosen = open.nth(chosen).expect("there are as many");
                    let slow = windows.remove(chosen);
                    let client = &mut harness[slow.client];
                    match input.int_in_range(0..=2)? {
                        0 => client.unmap(slow.window),
                        1 => client.close(slow.window),
                        _ if windows.iter().any(|it| it.client == slow.client) => {
                            client.close(slow.window);
                        }
                        _ => client.crash(),
                    }
                }
                2 => harness.act(swap(Direction::Left)),
                3 => harness.act(Action::ChangeWindow {
                    window: None,
                    command: WindowCommand::Width(Change::By(Length::Pixels(
                        input.int_in_range(-9..=9)?,
                    ))),
                }),
                _ => {}
            }
            let time = input.int_in_range(0..=30)?;
            pass(&mut harness, &mut windows, &mut now, time, input)?;
        }
        pass(&mut harness, &mut windows, &mut now, 150, input)?;
    }
    Ok(())
}

#[test]
fn every_frame_is_complete_while_the_clients_are_fast_enough() {
    arbtest::arbtest(disorder)
        .size_min(1 << 9)
        .size_max(1 << 12)
        .budget_ms(4_000);
}
