//! Locked means locked, on every output and at every moment.

use std::{collections::BTreeSet, fs, path::Path, time::Duration};

use arbtest::arbitrary::{Result, Unstructured};
use transom_config::Start;
use transom_core::{Action, FloatCommand, OutputId, Switch};
use transom_test::{
    Anchor, Board, ClientId, ConstraintAdjustment, Cover, Field, Gravity, Harness, LockAnswer,
    Place, PointerEvent, Position, VirtualMonitor, VirtualOutput, Window,
};

const LEFT: u32 = 0x110;
const A: u32 = 30;
const Q: u32 = 16;
const M: u32 = 50;
const F5: u32 = 63;
const F6: u32 = 64;
const SUPER: u32 = 125;

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];

const TICK: Duration = Duration::from_millis(1);

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 300,
    height: 200,
    scale: 1.0,
    refresh: 60_000,
};

const MENU: Position = Position {
    size: (40, 30),
    area: ((10, 10), (1, 1)),
    anchor: Anchor::TopLeft,
    gravity: Gravity::BottomRight,
    adjustments: ConstraintAdjustment::empty(),
    is_reactive: false,
};

const SETTINGS: &str = r#"
layout { usual = monocle, border = 0, gaps { inner = 0, outer = 0 } }
program locker { command = ["locker"] }
locker = "locker"
binds."Mod+M" = spawn(["open"])
binds."Mod+Q" = quit()
binds."Mod+MouseLeft" = drag_to_move
bind "Mod+F6" { run = [spawn(["marked"])], when_locked = true }
bind "Mod+F5" { run = [turn_monitors_off], when_locked = true }
"#;

fn config(name: &str) -> transom_config::Config {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("lock-{name}.stav"));
    fs::write(&path, SETTINGS).expect("the directory for tests can be written");
    transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"))
}

fn start(name: &str) -> Harness {
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&config(name));
    harness
}

fn monitor(connector: &str) -> VirtualMonitor {
    VirtualMonitor {
        connector: connector.into(),
        serial: Some(connector.into()),
        modes: vec![(300, 200, 60_000)],
    }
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

fn lock(harness: &mut Harness) -> ClientId {
    let locker = harness.connect();
    harness[locker].lock();
    harness.settle();
    locker
}

fn cover(harness: &mut Harness, locker: ClientId, output: usize) -> Cover {
    let cover = harness[locker].cover(output);
    harness.settle();
    harness[locker].draw_cover(cover, GREEN);
    harness.settle();
    cover
}

fn answer(harness: &Harness, locker: ClientId) -> LockAnswer {
    harness[locker].lock_answer()
}

fn color(harness: &mut Harness, output: OutputId) -> [u8; 3] {
    let [red, green, blue, _] = harness.visible(output).pixel(150, 100);
    [red, green, blue]
}

/// Lets the time pass in small steps until the locker has an answer. Nobody may
/// see the window then or later.
fn wait(harness: &mut Harness, locker: ClientId, outputs: &[OutputId]) {
    for _ in 0..200 {
        if answer(harness, locker) == LockAnswer::Locked {
            for output in outputs {
                assert_ne!(color(harness, *output), RED);
            }
        }
        harness.advance(TICK);
    }
    assert_eq!(answer(harness, locker), LockAnswer::Locked);
}

fn started(harness: &mut Harness) -> Vec<Start> {
    harness.settle();
    harness.take_starts()
}

fn locker_program() -> Vec<Start> {
    vec![Start::Program("locker".into())]
}

#[test]
fn a_locker_learns_that_it_locked_only_when_the_session_is_out_of_sight() {
    for step in 0..34 {
        for (delay, is_direct) in [(0, false), (3, false), (0, true)] {
            let mut harness = start("steps");
            let output = harness.first_output();
            if is_direct {
                harness.take_pictures(output, 0);
            }
            let (client, window) = open(&mut harness);
            harness.delay(output, delay);
            harness[client].draw(window, 300, 200, RED);
            harness.advance(TICK * step);
            let locker = lock(&mut harness);
            assert_eq!(answer(&harness, locker), LockAnswer::Pending);
            harness[client].draw(window, 300, 200, RED);
            wait(&mut harness, locker, &[output]);
        }
    }
}

#[test]
fn a_session_that_locks_again_at_once_is_out_of_sight_too() {
    for step in 0..60 {
        let mut harness = start("again");
        let output = harness.first_output();
        open(&mut harness);
        let first = lock(&mut harness);
        harness.show();
        harness.delay(output, 2);
        harness[first].unlock();
        harness.advance(TICK * step);
        let second = lock(&mut harness);
        wait(&mut harness, second, &[output]);
    }
}

#[test]
fn a_locker_fills_the_outputs_until_it_unlocks() {
    let mut harness = start("fills");
    let output = harness.first_output();
    open(&mut harness);
    let locker = lock(&mut harness);
    harness.show();
    let plain = color(&mut harness, output);
    assert!(plain != RED && plain != [0; 3], "{plain:?}");
    let shown = cover(&mut harness, locker, 0);
    assert_eq!(harness[locker].cover_size(shown), Some((300, 200)));
    harness.show();
    assert_eq!(color(&mut harness, output), GREEN);

    harness[locker].unlock();
    harness.show();
    assert_eq!(color(&mut harness, output), RED);
}

#[test]
fn keys_reach_only_the_locker() {
    let mut harness = start("keys");
    let (client, window) = open(&mut harness);
    harness[client].take_typed();
    let locker = lock(&mut harness);
    harness.tap(&[A]);
    assert_eq!(harness[client].keyboard_focus(), None);
    let shown = cover(&mut harness, locker, 0);
    harness.tap(&[A]);
    let (late, _) = open(&mut harness);
    harness.tap(&[A]);
    assert_eq!(harness[client].take_typed(), "");
    assert_eq!(harness[late].take_typed(), "");
    let place = Some(Place::Cover(shown));
    assert_eq!(harness[locker].keyboard_focus(), place);
    assert_eq!(harness[locker].take_typed(), "aa");

    harness[locker].unlock();
    harness[late].crash();
    harness.show();
    harness.tap(&[A]);
    assert_eq!(harness[client].keyboard_focus(), Some(Place::Main(window)));
    assert_eq!(harness[client].take_typed(), "a");
    assert_eq!(harness[locker].take_typed(), "");
}

#[test]
fn the_pointer_reaches_only_the_locker() {
    let mut harness = start("pointer");
    let (client, _) = open(&mut harness);
    harness.point(50.0, 50.0);
    harness.press_button(LEFT);
    assert!(harness[client].pointer().is_some());
    harness[client].take_pointer_events();
    let locker = lock(&mut harness);
    assert_eq!(harness[client].pointer(), None);
    let is_release = |event: &PointerEvent| matches!(event, PointerEvent::Released(_));
    let events = harness[client].take_pointer_events();
    assert!(!events.iter().any(is_release), "{events:?}");
    harness.point(60.0, 50.0);
    let shown = cover(&mut harness, locker, 0);
    harness.show();
    harness.point(70.0, 50.0);
    assert_eq!(
        harness[locker].pointer(),
        Some((Place::Cover(shown), (70.0, 50.0)))
    );
    harness.release_button(LEFT);
    harness.press_button(LEFT);
    harness.release_button(LEFT);
    assert_eq!(harness[client].take_pointer_events(), []);
    let place = harness[locker].pointer();
    assert_eq!(place, Some((Place::Cover(shown), (70.0, 50.0))));
}

#[test]
fn only_marked_binds_work_while_the_session_is_locked() {
    let mut harness = start("binds");
    open(&mut harness);
    lock(&mut harness);
    harness.tap(&[SUPER, M]);
    assert_eq!(started(&mut harness), []);
    harness.tap(&[SUPER, F6]);
    assert_eq!(
        started(&mut harness),
        [Start::Command(vec!["marked".into()])]
    );
}

#[test]
fn an_input_method_learns_nothing_from_the_locker() {
    let mut harness = start("method");
    let (client, _) = open(&mut harness);
    harness[client].add_fields();
    let method = harness.connect();
    harness[method].become_method();
    harness[method].grab_keys();
    harness.settle();
    harness[client].use_field(Field::default());
    harness.settle();
    harness.tap(&[A]);
    assert!(!harness[method].take_method_events().is_empty());

    let locker = lock(&mut harness);
    harness[locker].add_fields();
    cover(&mut harness, locker, 0);
    harness[locker].use_field(Field::default());
    harness.settle();
    harness[method].take_method_events();
    harness.tap(&[A]);
    assert!(!harness[locker].has_field_focus());
    assert_eq!(harness[method].take_method_events(), []);
    assert_eq!(harness[locker].take_typed(), "a");
}

#[test]
fn a_locker_is_not_told_what_was_copied() {
    let mut harness = start("copied");
    let (client, _) = open(&mut harness);
    harness.tap(&[A]);
    harness[client].copy(Board::Clipboard, &[("text/plain", "secret".into())]);
    harness.settle();
    let locker = lock(&mut harness);
    cover(&mut harness, locker, 0);
    assert_eq!(harness[locker].offered(Board::Clipboard), None);
}

#[test]
fn a_monitor_that_appears_starts_covered_and_the_locker_waits_for_it() {
    let monitors = [monitor("DP-1"), monitor("DP-2")];
    let mut harness = Harness::on_monitors(&monitors[..1], &config("appears"));
    let first = harness.output_at("DP-1").expect("it is on");
    open(&mut harness);
    let locker = lock(&mut harness);
    harness.plug(&monitors[1]);
    let second = harness.output_at("DP-2").expect("it is on");
    assert_eq!(answer(&harness, locker), LockAnswer::Pending);
    harness.advance(Duration::from_millis(100));
    wait(&mut harness, locker, &[first, second]);
    harness.unplug("DP-2");
    harness.plug(&monitors[1]);
    let second = harness.output_at("DP-2").expect("it is on");
    harness.show();
    let plain = color(&mut harness, first);
    assert_eq!(color(&mut harness, second), plain);
    cover(&mut harness, locker, 2);
    harness.show();
    assert_eq!(color(&mut harness, second), GREEN);
}

#[test]
fn a_slow_monitor_keeps_the_locker_waiting() {
    let monitors = [monitor("DP-1"), monitor("DP-2")];
    let mut harness = Harness::on_monitors(&monitors, &config("slow"));
    let outputs = ["DP-1", "DP-2"].map(|name| harness.output_at(name).expect("it is on"));
    let (client, window) = open(&mut harness);
    for output in outputs {
        harness.delay(output, 6);
        harness[client].draw(window, 300, 200, RED);
        harness.settle();
        let locker = lock(&mut harness);
        wait(&mut harness, locker, &outputs);
        harness[locker].unlock();
        harness.show();
    }
}

#[test]
fn the_session_locks_at_once_when_there_is_nothing_to_see() {
    let mut harness = start("unseen");
    let output = harness.first_output();
    open(&mut harness);
    harness.remove_output(output);
    let locker = lock(&mut harness);
    assert_eq!(answer(&harness, locker), LockAnswer::Locked);
    let output = harness.add_output(OUTPUT);
    harness.show();
    assert_ne!(color(&mut harness, output), RED);
}

#[test]
fn monitors_that_wake_show_no_window_of_a_locked_session() {
    let mut harness = Harness::on_monitors(&[monitor("DP-1")], &config("wakes"));
    let output = harness.first_output();
    open(&mut harness);
    harness.tap(&[SUPER, F5]);
    let locker = lock(&mut harness);
    assert_eq!(answer(&harness, locker), LockAnswer::Locked);
    harness.tap(&[A]);
    harness.show();
    assert_ne!(color(&mut harness, output), RED);
}

#[test]
fn a_session_that_comes_back_shows_no_window_when_it_was_locked_meanwhile() {
    let mut harness = start("back");
    let output = harness.first_output();
    open(&mut harness);
    harness.pause();
    let locker = lock(&mut harness);
    assert_eq!(answer(&harness, locker), LockAnswer::Locked);
    harness.resume();
    harness.show();
    assert_ne!(color(&mut harness, output), RED);
}

#[test]
fn a_second_locker_is_refused_while_the_first_one_lives() {
    let mut harness = start("second");
    let output = harness.first_output();
    open(&mut harness);
    let first = lock(&mut harness);
    cover(&mut harness, first, 0);
    for _ in 0..2 {
        let second = lock(&mut harness);
        assert_eq!(answer(&harness, second), LockAnswer::Finished);
        harness[second].give_lock_up();
        harness.show();
        assert_eq!(color(&mut harness, output), GREEN);
    }
    assert_eq!(answer(&harness, first), LockAnswer::Locked);
}

#[test]
fn a_locker_that_changes_its_mind_gives_the_session_back() {
    let mut harness = start("mind");
    let output = harness.first_output();
    let (client, _) = open(&mut harness);
    let locker = lock(&mut harness);
    assert_eq!(answer(&harness, locker), LockAnswer::Pending);
    harness[locker].give_lock_up();
    harness.show();
    assert_eq!(color(&mut harness, output), RED);
    harness.tap(&[A]);
    assert!(harness[client].take_typed().contains('a'));
}

#[test]
fn a_locker_that_dies_leaves_the_session_locked_and_is_started_again() {
    for is_confirmed in [false, true] {
        let mut harness = start("dies");
        let output = harness.first_output();
        let (client, _) = open(&mut harness);
        harness[client].take_typed();
        let locker = lock(&mut harness);
        cover(&mut harness, locker, 0);
        if is_confirmed {
            harness.show();
        }
        harness[locker].crash();
        assert_eq!(started(&mut harness), locker_program());
        harness.advance(Duration::from_secs(4));
        assert_eq!(started(&mut harness), []);
        assert!(![RED, GREEN].contains(&color(&mut harness, output)));
        harness.tap(&[A]);
        assert_eq!(harness[client].take_typed(), "");
        harness.advance(Duration::from_secs(2));
        assert_eq!(started(&mut harness), locker_program());

        let next = lock(&mut harness);
        harness.show();
        assert_eq!(answer(&harness, next), LockAnswer::Locked);
        harness.advance(Duration::from_secs(20));
        assert_eq!(started(&mut harness), []);
        harness[next].unlock();
        harness.show();
        assert_eq!(color(&mut harness, output), RED);
    }
}

#[test]
fn a_locker_that_takes_over_cannot_unlock_by_changing_its_mind() {
    let mut harness = start("takeover");
    let output = harness.first_output();
    let (client, window) = open(&mut harness);
    let first = lock(&mut harness);
    harness.show();
    harness[first].crash();
    harness.settle();
    harness.pause();
    harness.resume();
    harness[client].draw(window, 300, 200, RED);
    let second = harness.connect();
    harness[second].lock();
    harness[second].give_lock_up();
    harness.show();
    assert_ne!(color(&mut harness, output), RED);
    harness.tap(&[A]);
    assert_eq!(harness[client].keyboard_focus(), None);
}

#[test]
fn a_lock_ends_what_the_pointer_was_doing() {
    let mut harness = start("doing");
    open(&mut harness);
    harness.point(50.0, 50.0);
    harness.start_pick().expect("the pointer is free");
    let locker = lock(&mut harness);
    assert_eq!(harness.take_pick(), Some(None));
    assert!(harness.start_pick().is_err());
    harness[locker].give_lock_up();
    harness.show();
    assert!(harness.start_pick().is_ok());
}

#[test]
fn a_window_stays_where_it_was_when_the_session_locks_during_a_drag() {
    let mut harness = start("drag");
    open(&mut harness);
    harness.act(Action::Float {
        window: None,
        command: FloatCommand::Set(Switch::On),
    });
    harness.show();
    let first = harness.known().windows[0].area;
    harness.point(150.0, 100.0);
    harness.press(SUPER);
    harness.press_button(LEFT);
    harness.release(SUPER);
    harness.point(160.0, 110.0);
    let place = harness.known().windows[0].area;
    assert_ne!(place, first);
    let locker = lock(&mut harness);
    harness.point(100.0, 120.0);
    assert_eq!(harness.known().windows[0].area, place);
    harness[locker].give_lock_up();
    harness.show();
    harness.point(120.0, 130.0);
    assert_eq!(harness.known().windows[0].area, place);
}

#[test]
fn something_that_is_carried_is_let_go_when_the_session_locks() {
    let mut harness = start("carried");
    let output = harness.first_output();
    let (client, window) = open(&mut harness);
    harness.point(150.0, 100.0);
    harness.press_button(LEFT);
    let contents = [("text/plain", "hello".into())];
    harness[client].start_carrying(window, &contents, Some((90, BLUE)));
    harness.settle();
    harness.point(110.0, 60.0);
    harness.show();
    assert_eq!(color(&mut harness, output), BLUE);
    let locker = lock(&mut harness);
    harness.show();
    assert_ne!(color(&mut harness, output), BLUE);
    harness[locker].unlock();
    harness.show();
    harness[client].take_carry_events();
    harness.point(120.0, 60.0);
    assert_eq!(harness[client].take_carry_events(), []);
}

#[test]
fn an_open_menu_closes_when_the_session_locks() {
    let mut harness = start("menu");
    let (client, window) = open(&mut harness);
    harness.point(50.0, 50.0);
    harness.press_button(LEFT);
    harness.release_button(LEFT);
    let press = harness[client].last_press();
    let popup = harness[client].open_popup(Place::Main(window), MENU, press);
    harness.settle();
    harness[client].draw_popup(popup, BLUE);
    harness.show();
    assert!(!harness[client].is_dismissed(popup));
    lock(&mut harness);
    assert!(harness[client].is_dismissed(popup));
}

#[test]
fn a_question_of_the_session_does_not_take_the_keys_of_the_locker() {
    let mut harness = start("question");
    let output = harness.first_output();
    open(&mut harness);
    harness.tap(&[SUPER, Q]);
    harness.show();
    assert_ne!(color(&mut harness, output), RED);
    let locker = lock(&mut harness);
    cover(&mut harness, locker, 0);
    harness.tap(&[A]);
    assert_eq!(harness[locker].take_typed(), "a");
    harness.show();
    let picture = harness.visible(output);
    let points = (0..300).flat_map(|x| (0..200).map(move |y| (x, y)));
    let is_green = |(x, y)| picture.pixel(x, y)[..3] == GREEN;
    assert!(points.into_iter().all(is_green));
}

fn play(random: &mut Unstructured<'_>) -> Result<()> {
    let mut harness = start("random");
    let output = harness.first_output();
    let (client, window) = open(&mut harness);
    harness[client].take_typed();
    let mut lockers: Vec<ClientId> = Vec::new();
    let mut covered = BTreeSet::new();
    let mut is_closed = false;
    while !random.is_empty() {
        let asks = random.int_in_range(0..=9)?;
        let index = random.choose_index(lockers.len().max(1))?;
        match (asks, lockers.get(index).copied()) {
            (0..=1, _) if lockers.len() < 3 => lockers.push(lock(&mut harness)),
            (2, Some(locker)) => {
                harness[locker].crash();
                lockers.swap_remove(index);
            }
            (3, Some(locker)) if answer(&harness, locker) == LockAnswer::Locked => {
                harness[locker].unlock();
                lockers.swap_remove(index);
                is_closed = false;
            }
            (4, Some(locker)) if answer(&harness, locker) != LockAnswer::Locked => {
                harness[locker].give_lock_up();
                lockers.swap_remove(index);
            }
            (5, Some(locker)) if covered.insert(locker) => {
                let shown = harness[locker].cover(0);
                harness.settle();
                if harness[locker].cover_size(shown).is_some() {
                    harness[locker].draw_cover(shown, BLUE);
                }
            }
            (6, _) => harness[client].draw(window, 300, 200, RED),
            (7, _) => {
                harness[client].take_typed();
                harness.tap(&[A]);
                if is_closed {
                    assert_eq!(harness[client].take_typed(), "");
                }
            }
            _ => harness.advance(TICK * random.int_in_range(1..=40)?),
        }
        harness.settle();
        let mut answers = lockers.iter().map(|locker| answer(&harness, *locker));
        is_closed |= answers.any(|answer| answer == LockAnswer::Locked);
        if is_closed {
            assert_ne!(color(&mut harness, output), RED);
        }
    }
    Ok(())
}

#[test]
fn a_locked_session_stays_out_of_sight_whatever_lockers_do() {
    arbtest::arbtest(play).budget_ms(3_000);
}

#[test]
fn a_monitor_that_sleeps_does_not_delay_the_lock_and_wakes_covered() {
    let monitors = [monitor("DP-1"), monitor("DP-2")];
    let mut harness = Harness::on_monitors(&monitors, &config("sleeps"));
    let program = harness.connect();
    let switch = harness[program].power_switch(1);
    harness[program].set_power(switch, false);
    harness.settle();
    let outputs = ["DP-1", "DP-2"].map(|it| harness.output_at(it).expect("it is on"));
    let locker = lock(&mut harness);
    cover(&mut harness, locker, 0);
    wait(&mut harness, locker, &outputs[..1]);
    cover(&mut harness, locker, 1);
    harness[program].set_power(switch, true);
    harness.show();
    assert_eq!(color(&mut harness, outputs[1]), GREEN);
}
