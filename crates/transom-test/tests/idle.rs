//! Programs learn when the user does nothing, and a visible window prevents it.

use std::{fs, path::Path, time::Duration};

use transom_core::{Action, Anchor, FloatCommand, Spot, Switch, WindowState};
use transom_test::{ClientId, Harness, LockAnswer, Scroll, VirtualOutput, Window, keymap_of};

const LEFT: u32 = 0x110;
const A: u32 = 30;
const F5: u32 = 63;
const SUPER: u32 = 125;

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];

/// The time after which the user counts as idle in these tests.
const PAUSE: u32 = 5_000;

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 300,
    height: 200,
    scale: 1.0,
    refresh: 60_000,
};

const SETTINGS: &str = r#"
layout { usual = monocle, border = 0, gaps { inner = 0, outer = 0 } }
binds."Mod+F5" = turn_monitors_off
"#;

fn seconds(seconds: u64) -> Duration {
    Duration::from_secs(seconds)
}

fn start(name: &str) -> Harness {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("idle-{name}.stav"));
    fs::write(&path, SETTINGS).expect("the directory for tests can be written");
    let config = transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"));
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&config);
    harness
}

fn open(harness: &mut Harness) -> (ClientId, Window) {
    let client = harness.connect();
    let window = harness[client].open_window();
    harness.settle();
    harness[client].acknowledge(window);
    harness[client].draw(window, 300, 200, RED);
    harness.show();
    (client, window)
}

/// Lets a window keep the session awake for a while, and ends that.
type End<'a> = dyn Fn(&mut Harness, ClientId, Window) + 'a;

/// Puts the focused window at a distance from the left edge.
fn place(left: i32) -> Action {
    Action::Float {
        window: None,
        command: FloatCommand::Place(Spot {
            x: Anchor::Start(left),
            y: Anchor::Start(0),
            size: None,
        }),
    }
}

#[test]
fn any_input_brings_an_idle_user_back() {
    let mut harness = start("input");
    let (client, _) = open(&mut harness);
    let script = harness.connect();
    let mouse = harness[script].add_pointer(None);
    let keys = harness[script].add_keyboard();
    harness[script].send_keymap(keys, &keymap_of("a"), None);
    harness.settle();
    let notice = harness[client].wait_for_idle(PAUSE);
    harness.advance(seconds(4));
    assert!(harness[client].idle_events(notice).is_empty());
    harness.advance(seconds(1));
    assert_eq!(harness[client].idle_events(notice), [true]);
    let inputs: [&dyn Fn(&mut Harness); 7] = [
        &|harness| harness.tap(&[A]),
        &|harness| harness.point(20.0, 30.0),
        &|harness| harness.push(3.0, 0.0),
        &|harness| {
            harness.press_button(LEFT);
            harness.release_button(LEFT);
        },
        &|harness| harness.scroll(Scroll::steps(0, 1)),
        &|harness| harness[script].send_motion(mouse, (1.0, 0.0)),
        &|harness| harness[script].send_key(keys, 1, true),
    ];
    for (place, input) in inputs.iter().enumerate() {
        input(&mut harness);
        harness.settle();
        harness.advance(seconds(4));
        assert_eq!(harness[client].idle_events(notice), [false], "{place}");
        harness.advance(seconds(1));
        assert_eq!(harness[client].idle_events(notice), [true], "{place}");
    }
}

#[test]
fn a_user_who_does_something_again_and_again_is_not_idle() {
    let mut harness = start("again");
    let (client, _) = open(&mut harness);
    harness.advance(seconds(20));
    let notice = harness[client].wait_for_idle(PAUSE);
    for _ in 0..5 {
        harness.advance(seconds(4));
        harness.tap(&[A]);
    }
    harness.advance(seconds(4));
    assert!(harness[client].idle_events(notice).is_empty());
    harness[client].forget_idle(notice);
    harness.advance(seconds(20));
    assert!(harness[client].idle_events(notice).is_empty());
}

#[test]
fn a_window_keeps_the_session_awake_only_while_it_is_visible() {
    let mut harness = start("visible");
    let player = open(&mut harness);
    harness[player.0].keep_awake(player.1);
    let watcher = harness.connect();
    let notice = harness[watcher].wait_for_idle(PAUSE);
    let strict = harness[watcher].wait_for_no_input(PAUSE);
    harness.advance(seconds(20));
    assert!(harness[watcher].idle_events(notice).is_empty());
    assert_eq!(harness[watcher].idle_events(strict), [true]);

    let other = open(&mut harness);
    harness.advance(seconds(4));
    assert!(harness[watcher].idle_events(notice).is_empty());
    harness.advance(seconds(1));
    assert_eq!(harness[watcher].idle_events(notice), [true]);

    harness[other.0].destroy(other.1);
    harness.show();
    assert_eq!(harness[watcher].idle_events(notice), [false]);
    harness.advance(seconds(20));
    assert!(harness[watcher].idle_events(notice).is_empty());

    harness.act(Action::SetState {
        window: None,
        state: WindowState::Minimized,
        switch: Switch::On,
    });
    harness.advance(seconds(6));
    assert_eq!(harness[watcher].idle_events(notice), [true]);
}

#[test]
fn a_window_that_another_one_covers_keeps_nothing_awake() {
    let mut harness = start("covered");
    let player = open(&mut harness);
    let cover = open(&mut harness);
    harness[cover.0].draw(cover.1, 300, 200, GREEN);
    harness.act(Action::Float {
        window: None,
        command: FloatCommand::Set(Switch::On),
    });
    harness.settle();
    harness[cover.0].acknowledge(cover.1);
    harness[cover.0].draw(cover.1, 300, 200, GREEN);
    harness.show();
    harness.act(place(0));
    harness.show();
    let output = harness.first_output();
    let corners = [(0, 0), (299, 199)];
    let seen = corners.map(|(x, y)| harness.visible(output).pixel(x, y));
    assert_eq!(seen, [[0, 255, 0, 255]; 2]);

    harness[player.0].keep_awake(player.1);
    let watcher = harness.connect();
    let notice = harness[watcher].wait_for_idle(PAUSE);
    harness.advance(seconds(6));
    assert_eq!(harness[watcher].idle_events(notice), [true]);
    harness.act(place(150));
    harness.advance(seconds(6));
    assert_eq!(harness[watcher].idle_events(notice), [false]);
}

#[test]
fn a_window_keeps_nothing_awake_behind_a_lock_or_on_a_dark_monitor() {
    let mut harness = start("hidden");
    let player = open(&mut harness);
    harness[player.0].keep_awake(player.1);
    let watcher = harness.connect();
    let notice = harness[watcher].wait_for_idle(PAUSE);
    let strict = harness[watcher].wait_for_no_input(PAUSE);
    harness.tap(&[SUPER, F5]);
    harness.advance(seconds(6));
    assert_eq!(harness[watcher].idle_events(notice), [true]);
    assert_eq!(harness[watcher].idle_events(strict), [true]);
    harness.point(20.0, 30.0);
    harness.settle();
    assert_eq!(harness[watcher].idle_events(notice), [false]);
    assert_eq!(harness[watcher].idle_events(strict), [false]);
    harness.advance(seconds(20));
    assert!(harness[watcher].idle_events(notice).is_empty());

    let locker = harness.connect();
    harness[locker].lock();
    harness.advance(seconds(6));
    assert_eq!(harness[locker].lock_answer(), LockAnswer::Locked);
    assert_eq!(harness[watcher].idle_events(notice), [true]);
}

#[test]
fn a_wish_to_stay_awake_ends_with_everything_that_it_belongs_to() {
    let mut harness = start("ends");
    let watcher = harness.connect();
    let notice = harness[watcher].wait_for_idle(PAUSE);
    let ends: [&End<'_>; 3] = [
        &|harness, client, window| {
            let twice = [(); 2].map(|()| harness[client].keep_awake(window));
            harness[client].allow_sleep(twice[0]);
            harness.advance(seconds(20));
            assert!(harness[watcher].idle_events(notice).is_empty());
            harness[client].allow_sleep(twice[1]);
        },
        &|harness, client, window| {
            harness[client].keep_awake(window);
            harness.advance(seconds(20));
            harness[client].destroy(window);
        },
        &|harness, client, window| {
            harness[client].keep_awake(window);
            harness.advance(seconds(20));
            harness[client].crash();
        },
    ];
    for end in ends {
        let (client, window) = open(&mut harness);
        harness.tap(&[A]);
        let _ = harness[watcher].idle_events(notice);
        end(&mut harness, client, window);
        harness.settle();
        assert!(harness[watcher].idle_events(notice).is_empty());
        harness.advance(seconds(6));
        assert_eq!(harness[watcher].idle_events(notice), [true]);
    }
}
