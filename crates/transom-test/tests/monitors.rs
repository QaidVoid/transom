//! Monitors that come and go, change what they show, and sleep.

use std::{fs, path::Path, time::Duration};

use transom_config::Config;
use transom_core::{Action, OutputRef, WorkspaceRef};
use transom_test::{
    ClientId, Fate, Harness, KeyEvent, Place, PowerEvent, PowerSwitch, VirtualMonitor, Window,
};

const SUPER: u32 = 125;
const F1: u32 = 59;
const F2: u32 = 60;
const F3: u32 = 61;
const F4: u32 = 62;
const F5: u32 = 63;
const F6: u32 = 64;
const A: u32 = 30;
const LEFT: u32 = 0x110;

const RED: [u8; 3] = [255, 0, 0];

/// Binds that change outputs, and a layout in which every window fills one.
const BINDS: &str = r#"
layout { usual = monocle, border = 0, gaps = { inner = 0, outer = 0 } }
binds."Mod+F1" = change_output(named("DP-1"), mode(80, 60), confirm = true)
binds."Mod+F2" = keep_outputs
binds."Mod+F3" = restore_outputs
binds."Mod+F4" = change_output(named("DP-1"), enabled(toggle))
binds."Mod+F5" = turn_monitors_off
binds."Mod+F6" = change_output(current, scale(2.0), confirm = true)
"#;

/// Goes to the next monitor.
const NEXT: Action = Action::ShowWorkspace(WorkspaceRef::On(OutputRef::Next));

/// Uses a configuration that is written like the one of a user. `name` tells
/// its file from those of other tests.
fn load(name: &str, text: &str) -> Config {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("monitors-{name}.stav"));
    fs::write(&path, format!("{BINDS}\n{text}")).expect("the directory can be written");
    transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"))
}

fn monitor(connector: &str, serial: Option<&str>) -> VirtualMonitor {
    VirtualMonitor {
        connector: connector.into(),
        serial: serial.map(Into::into),
        modes: vec![(100, 80, 60_000), (100, 80, 30_000), (80, 60, 60_000)],
    }
}

fn one(name: &str, text: &str) -> Harness {
    Harness::on_monitors(&[monitor("DP-1", Some("1"))], &load(name, text))
}

fn two(name: &str, text: &str) -> Harness {
    let monitors = [monitor("DP-1", Some("1")), monitor("DP-2", Some("2"))];
    Harness::on_monitors(&monitors, &load(name, text))
}

fn open(harness: &mut Harness, client: ClientId) -> Window {
    let window = harness[client].open_window();
    harness.settle();
    harness[client].acknowledge(window);
    fill(harness, client, window);
    window
}

/// Draws a window in the size that it should have.
fn fill(harness: &mut Harness, client: ClientId, window: Window) -> (i32, i32) {
    harness[client].acknowledge(window);
    let wanted = harness[client].configure(window);
    let wanted = wanted.expect("the window has a size");
    let size = (wanted.width, wanted.height);
    harness[client].draw(window, size.0, size.1, RED);
    harness.show();
    size
}

fn size(harness: &mut Harness, connector: &str) -> (usize, usize) {
    let output = harness.output_at(connector).expect("the output exists");
    harness.show();
    harness.visible(output).size()
}

#[test]
fn a_window_returns_with_its_monitor_to_any_connector() {
    let mut harness = two("return", "");
    let client = harness.connect();
    harness.act(NEXT);
    harness.point(150.0, 40.0);
    let window = open(&mut harness, client);
    let place = Place::Main(window);
    assert_eq!(harness[client].outputs_of(place), [1]);

    harness.unplug("DP-2");
    harness.show();
    assert_eq!(harness[client].outputs_of(place), [0]);

    harness.plug(&monitor("HDMI-A-1", Some("2")));
    harness.show();
    assert_eq!(harness[client].outputs_of(place), [2]);
}

#[test]
fn another_monitor_at_the_same_connector_is_another_output() {
    let mut harness = one("swap", "");
    let before = harness.output_at("DP-1");
    harness.plug(&monitor("DP-1", Some("2")));
    let after = harness.output_at("DP-1");
    assert!(after.is_some() && after != before);
}

#[test]
fn monitors_stand_where_the_settings_say_or_to_the_right_of_all_others() {
    let mut harness = two(
        "places",
        r#"
        output "side" { model = "Virtual", serial = "2", turn = right, scale = 2.0 }
        output "main" { connector = "DP-1", scale = 1.25, position = { x = -20, y = 10 } }
        "#,
    );
    let client = harness.connect();
    harness.settle();
    assert_eq!(harness[client].output_area(0), ((-20, 10), (80, 64)));
    assert_eq!(harness[client].output_area(1), ((60, 0), (40, 50)));
    assert_eq!(size(&mut harness, "DP-2"), (80, 100));
}

#[test]
fn a_change_of_the_settings_reaches_monitors_that_are_on() {
    let mut harness = one("before", "");
    let client = harness.connect();
    let window = open(&mut harness, client);
    let output = harness.output_at("DP-1");
    let config = load(
        "after",
        r#"output "DP" { connector = "DP-1", mode = { width = 80, height = 60 }, scale = 2.0 }"#,
    );
    harness.configure(&config);
    harness.settle();
    assert_eq!(harness.output_at("DP-1"), output);
    assert_eq!(size(&mut harness, "DP-1"), (80, 60));
    assert_eq!(fill(&mut harness, client, window), (40, 30));
    assert_eq!(harness[client].buffer_scale(Place::Main(window)), Some(2));
    let output = harness.first_output();
    assert_eq!(harness.visible(output), harness.full_redraw(output));
}

#[test]
fn the_pointer_stays_on_its_monitor_when_that_moves() {
    let mut harness = two("pointer", "");
    let client = harness.connect();
    harness.act(NEXT);
    harness.point(150.0, 40.0);
    let window = open(&mut harness, client);
    harness.unplug("DP-1");
    harness.show();
    assert_eq!(
        harness[client].pointer(),
        Some((Place::Main(window), (50.0, 40.0)))
    );
}

#[test]
fn a_monitor_that_the_settings_turn_off_is_used_when_no_other_is_left() {
    let mut harness = two(
        "lid",
        r#"output "lid" { connector = "DP-2", enabled = false }"#,
    );
    assert_eq!(harness.output_at("DP-2"), None);
    harness.unplug("DP-1");
    assert!(harness.output_at("DP-2").is_some());
    harness.plug(&monitor("DP-1", Some("1")));
    assert_eq!(harness.output_at("DP-2"), None);
}

#[test]
fn a_change_that_the_graphics_card_refuses_leaves_everything_as_it_was() {
    let mut harness = one("refused", "");
    let client = harness.connect();
    open(&mut harness, client);
    let output = harness.first_output();
    let before = harness.counts(output);
    harness.limit(Some(1));
    harness.tap(&[SUPER, F1]);
    assert!(!harness.is_black(output));
    assert_eq!(size(&mut harness, "DP-1"), (100, 80));
    assert_eq!(harness.counts(output), before);
    harness.advance(Duration::from_secs(20));
    assert_eq!(size(&mut harness, "DP-1"), (100, 80));
}

#[test]
fn a_change_that_fails_after_all_leaves_a_picture() {
    let mut harness = one("failed", "");
    let output = harness.first_output();
    harness.show();
    harness.decide([Fate::Fails]);
    harness.tap(&[SUPER, F1]);
    assert_eq!(size(&mut harness, "DP-1"), (100, 80));
    assert!(!harness.is_black(output));
}

#[test]
fn a_new_monitor_that_needs_too_much_gets_a_lower_mode() {
    let mut harness = one("lower", "");
    harness.limit(Some(100 * 80 * 90));
    harness.plug(&monitor("DP-2", Some("2")));
    assert_eq!(size(&mut harness, "DP-1"), (100, 80));
    let output = harness.output_at("DP-2").expect("it is on");
    let before = harness.counts(output);
    let client = harness.connect();
    harness.act(NEXT);
    harness.point(150.0, 40.0);
    let window = open(&mut harness, client);
    assert_eq!(harness[client].outputs_of(Place::Main(window)), [1]);
    assert!(harness.counts(output).drawn > before.drawn);
}

#[test]
fn a_monitor_that_was_refused_can_be_turned_on_later() {
    let mut harness = one("later", "");
    harness.limit(Some(100 * 80 * 60));
    harness.unplug("DP-1");
    harness.plug(&monitor("DP-2", Some("2")));
    harness.plug(&monitor("DP-1", Some("1")));
    assert_eq!(harness.output_at("DP-1"), None);
    harness.limit(None);
    harness.tap(&[SUPER, F4]);
    assert_eq!(size(&mut harness, "DP-1"), (100, 80));
}

#[test]
fn a_monitor_with_a_lower_mode_does_not_keep_others_from_changing() {
    let mut harness = one("beside", "");
    harness.limit(Some(100 * 80 * 100));
    harness.plug(&monitor("DP-2", Some("2")));
    assert_eq!(size(&mut harness, "DP-2"), (80, 60));
    let client = harness.connect();
    harness.tap(&[SUPER, F6]);
    assert_eq!(harness[client].output_area(0).1, (50, 40));
    assert_eq!(size(&mut harness, "DP-2"), (80, 60));
    harness.tap(&[SUPER, F4]);
    assert_eq!(size(&mut harness, "DP-2"), (100, 80));
}

#[test]
fn a_change_goes_away_unless_somebody_keeps_it() {
    let mut harness = one("trial", "");
    harness.tap(&[SUPER, F1]);
    assert_eq!(size(&mut harness, "DP-1"), (80, 60));
    harness.advance(Duration::from_secs(14));
    assert_eq!(size(&mut harness, "DP-1"), (80, 60));
    harness.advance(Duration::from_secs(2));
    assert_eq!(size(&mut harness, "DP-1"), (100, 80));

    harness.tap(&[SUPER, F1]);
    harness.tap(&[SUPER, F3]);
    assert_eq!(size(&mut harness, "DP-1"), (100, 80));

    harness.tap(&[SUPER, F1]);
    harness.tap(&[SUPER, F2]);
    harness.advance(Duration::from_secs(20));
    assert_eq!(size(&mut harness, "DP-1"), (80, 60));
}

#[test]
fn several_changes_go_away_together() {
    let mut harness = one("several", "");
    let client = harness.connect();
    harness.tap(&[SUPER, F1]);
    harness.advance(Duration::from_secs(10));
    harness.tap(&[SUPER, F6]);
    assert_eq!(harness[client].output_area(0).1, (40, 30));
    harness.advance(Duration::from_secs(10));
    assert_eq!(harness[client].output_area(0).1, (40, 30));
    harness.advance(Duration::from_secs(6));
    assert_eq!(harness[client].output_area(0).1, (100, 80));
}

#[test]
fn new_settings_replace_a_change_by_hand() {
    let mut harness = one("by-hand", "");
    harness.tap(&[SUPER, F1]);
    harness.tap(&[SUPER, F2]);
    let same = load("same", "clipboard.keep = false");
    harness.configure(&same);
    assert_eq!(size(&mut harness, "DP-1"), (80, 60));
    let other = load("different", r#"output "DP" { connector = "DP-1" }"#);
    harness.configure(&other);
    assert_eq!(size(&mut harness, "DP-1"), (100, 80));
}

#[test]
fn the_last_monitor_that_is_turned_off_by_hand_returns_by_itself() {
    let mut harness = one("last", "");
    let client = harness.connect();
    let window = open(&mut harness, client);
    harness.tap(&[SUPER, F4]);
    assert_eq!(harness.output_at("DP-1"), None);
    harness.advance(Duration::from_secs(16));
    let output = harness.output_at("DP-1").expect("it is on again");
    harness.show();
    let red = harness.visible(output).pixel(50, 40);
    assert_eq!(red[..3], RED);
    assert!(!harness[client].is_asked_to_close(window));
}

#[test]
fn a_monitor_that_the_user_turned_off_is_used_when_no_other_is_left() {
    let mut harness = two("other", "");
    harness.tap(&[SUPER, F4]);
    assert_eq!(harness.output_at("DP-1"), None);
    harness.advance(Duration::from_secs(20));
    assert_eq!(harness.output_at("DP-1"), None);
    harness.unplug("DP-2");
    assert!(harness.output_at("DP-1").is_some());
}

#[test]
fn a_monitor_that_sleeps_wakes_with_an_input_that_no_window_gets() {
    let mut harness = one("sleep", "");
    let output = harness.first_output();
    let client = harness.connect();
    open(&mut harness, client);
    let sleep = |harness: &mut Harness| {
        harness.tap(&[SUPER, F5]);
        harness.advance(Duration::from_secs(60));
        assert!(harness.is_black(output));
        harness[client].take_key_events();
        harness[client].take_pointer_events();
    };

    sleep(&mut harness);
    harness.tap(&[A]);
    harness.show();
    assert!(!harness.is_black(output));
    let keys = harness[client].take_key_events();
    let is_key = |event: &KeyEvent| matches!(event, KeyEvent::Pressed(_) | KeyEvent::Released(_));
    assert!(!keys.iter().any(is_key), "{keys:?}");
    harness.tap(&[A]);
    assert!(harness[client].take_key_events().iter().any(is_key));

    sleep(&mut harness);
    harness.press_button(LEFT);
    harness.release_button(LEFT);
    harness.show();
    assert!(!harness.is_black(output));
    assert_eq!(harness[client].take_pointer_events(), []);

    sleep(&mut harness);
    harness.point(20.0, 20.0);
    harness.show();
    assert!(!harness.is_black(output));
}

#[test]
fn a_monitor_that_seems_to_be_gone_while_it_sleeps_keeps_its_windows() {
    let mut harness = two("asleep", "");
    let client = harness.connect();
    harness.act(NEXT);
    harness.point(150.0, 40.0);
    let window = open(&mut harness, client);
    harness.tap(&[SUPER, F5]);
    harness.unplug("DP-2");
    harness.plug(&monitor("DP-2", Some("2")));
    harness.tap(&[A]);
    harness.show();
    assert_eq!(harness[client].outputs_of(Place::Main(window)), [1]);
}

/// A program with a switch for each of two monitors.
fn switches(harness: &mut Harness) -> (ClientId, [PowerSwitch; 2]) {
    let client = harness.connect();
    let switches = [0, 1].map(|output| harness[client].power_switch(output));
    harness.settle();
    for switch in switches {
        assert_eq!(harness[client].power_events(switch), [PowerEvent::On]);
    }
    (client, switches)
}

fn set_power(harness: &mut Harness, client: ClientId, switch: PowerSwitch, is_on: bool) {
    harness[client].set_power(switch, is_on);
    harness.show();
}

fn is_black(harness: &mut Harness, connector: &str) -> bool {
    let output = harness.output_at(connector).expect("the output exists");
    harness.is_black(output)
}

#[test]
fn a_monitor_that_a_program_turns_off_sleeps_while_another_one_is_used() {
    let mut harness = two("single", "");
    let client = harness.connect();
    harness.act(NEXT);
    let hidden = open(&mut harness, client);
    harness.act(NEXT);
    open(&mut harness, client);
    assert_eq!(harness[client].outputs_of(Place::Main(hidden)), [1]);
    let (program, [_, second]) = switches(&mut harness);
    set_power(&mut harness, program, second, false);
    assert_eq!(harness[program].power_events(second), [PowerEvent::Off]);
    assert!(is_black(&mut harness, "DP-2"));
    assert!(!is_black(&mut harness, "DP-1"));

    harness[client].take_typed();
    harness.tap(&[A]);
    harness.point(20.0, 20.0);
    harness[client].draw(hidden, 100, 80, [0, 255, 0]);
    harness.advance(Duration::from_secs(1));
    assert_eq!(harness[client].take_typed(), "a");
    assert!(is_black(&mut harness, "DP-2"));

    set_power(&mut harness, program, second, true);
    assert_eq!(harness[program].power_events(second), [PowerEvent::On]);
    assert!(!is_black(&mut harness, "DP-2"));
}

#[test]
fn an_input_wakes_all_monitors_when_programs_turned_off_every_one() {
    let mut harness = two("every", "");
    let (program, switches) = switches(&mut harness);
    for switch in switches {
        set_power(&mut harness, program, switch, false);
    }
    set_power(&mut harness, program, switches[1], true);
    assert!(is_black(&mut harness, "DP-1") && !is_black(&mut harness, "DP-2"));
    set_power(&mut harness, program, switches[1], false);
    for switch in switches {
        harness[program].power_events(switch);
    }
    assert!(is_black(&mut harness, "DP-1") && is_black(&mut harness, "DP-2"));
    harness.point(20.0, 20.0);
    harness.show();
    assert!(!is_black(&mut harness, "DP-1") && !is_black(&mut harness, "DP-2"));
    for switch in switches {
        assert_eq!(harness[program].power_events(switch), [PowerEvent::On]);
    }
}

#[test]
fn a_monitor_that_sleeps_wakes_with_another_mode() {
    let mut harness = two("dark-mode", "");
    let (program, [_, second]) = switches(&mut harness);
    set_power(&mut harness, program, second, false);
    harness[program].power_events(second);
    let small = r#"output "DP" { connector = "DP-2", mode = { width = 80, height = 60 } }"#;
    harness.configure(&load("dark-mode-small", small));
    harness.show();
    assert_eq!(size(&mut harness, "DP-2"), (80, 60));
    assert!(!is_black(&mut harness, "DP-2"));
    assert_eq!(harness[program].power_events(second), [PowerEvent::On]);
}

#[test]
fn a_program_learns_that_its_monitor_is_gone() {
    let mut harness = two("switch-gone", "");
    let (program, [_, second]) = switches(&mut harness);
    harness.unplug("DP-2");
    harness.settle();
    assert_eq!(harness[program].power_events(second), [PowerEvent::Failed]);
    set_power(&mut harness, program, second, false);
    assert!(!is_black(&mut harness, "DP-1"));
}

#[test]
fn a_monitor_that_seems_to_be_gone_stays_until_it_should_wake() {
    let mut harness = two("doubt", "");
    let client = harness.connect();
    harness.act(NEXT);
    harness.point(150.0, 40.0);
    let window = open(&mut harness, client);
    let (program, [_, second]) = switches(&mut harness);
    set_power(&mut harness, program, second, false);
    harness.unplug("DP-2");
    harness.plug(&monitor("DP-3", Some("3")));
    harness.show();
    assert_eq!(harness[client].outputs_of(Place::Main(window)), [1]);
    assert!(!is_black(&mut harness, "DP-3"));

    set_power(&mut harness, program, second, true);
    assert_eq!(harness.output_at("DP-2"), None);
    assert_ne!(harness[client].outputs_of(Place::Main(window)), [1]);
}

#[test]
fn another_monitor_can_replace_one_that_sleeps() {
    let mut harness = two("replaced", "");
    let (program, [_, second]) = switches(&mut harness);
    let before = harness.output_at("DP-2");
    set_power(&mut harness, program, second, false);
    harness.plug(&monitor("DP-2", Some("4")));
    harness.show();
    assert_ne!(harness.output_at("DP-2"), before);
    assert!(!is_black(&mut harness, "DP-2"));
}

#[test]
fn a_session_goes_on_without_any_monitor() {
    let mut harness = two("none", "");
    let client = harness.connect();
    let window = open(&mut harness, client);
    harness.unplug("DP-1");
    harness.unplug("DP-2");
    let second = harness[client].open_window();
    harness.advance(Duration::from_secs(5));
    harness.plug(&monitor("DP-3", None));
    harness[client].acknowledge(second);
    harness[client].draw(second, 20, 20, RED);
    harness.settle();
    fill(&mut harness, client, second);
    assert!(!harness[client].is_asked_to_close(window));
    let output = harness.output_at("DP-3").expect("it is on");
    assert_eq!(harness.visible(output).pixel(50, 40)[..3], RED);
}

#[test]
fn settings_that_the_graphics_card_refuses_keep_the_picture_and_say_so() {
    let mut harness = one("kept", "");
    let client = harness.connect();
    open(&mut harness, client);
    let output = harness.first_output();
    let plain = harness.visible(output);
    harness.limit(Some(1));
    let small = "mode = { width = 80, height = 60 }";
    let settings = |mode: &str| format!(r#"output "DP" {{ connector = "DP-1", {mode} }}"#);
    harness.configure(&load("kept-refused", &settings(small)));
    assert_eq!(size(&mut harness, "DP-1"), (100, 80));
    assert_ne!(harness.visible(output), plain);
    harness.configure(&load("kept-good", &settings("scale = 1.0")));
    harness.show();
    assert_eq!(harness.visible(output), plain);
}

#[test]
fn a_mode_that_the_monitor_does_not_offer_keeps_the_present_one() {
    let mut harness = one(
        "present",
        r#"output "DP" { connector = "DP-1", mode = { width = 80, height = 60 } }"#,
    );
    harness.show();
    let plain = harness.visible(harness.first_output());
    let config = load(
        "present-missing",
        r#"output "DP" { connector = "DP-1", mode = { width = 81, height = 60 } }"#,
    );
    harness.configure(&config);
    assert_eq!(size(&mut harness, "DP-1"), (80, 60));
    assert_ne!(harness.visible(harness.first_output()), plain);
    harness.show_mistakes(None);
    harness.show();
    assert_ne!(harness.visible(harness.first_output()), plain);
}

#[test]
fn programs_learn_of_a_monitor_that_stays_off() {
    let settings = r#"output "lid" { connector = "DP-2", enabled = false }"#;
    let mut harness = one("off_is_known", settings);
    let known = |harness: &Harness| {
        let outputs = harness.known().outputs.iter();
        let outputs = outputs.map(|it| (it.connector.clone(), it.mode.is_some()));
        outputs.collect::<Vec<_>>()
    };
    harness.plug(&monitor("DP-2", Some("2")));
    assert_eq!(
        known(&harness),
        [("DP-1".into(), true), ("DP-2".into(), false)]
    );
    harness.unplug("DP-2");
    assert_eq!(known(&harness), [("DP-1".into(), true)]);
}
