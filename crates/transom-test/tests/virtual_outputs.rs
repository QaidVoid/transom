//! Outputs without a monitor, which only programs can see.

use std::{fs, path::Path, time::Duration};

use transom_config::Config;
use transom_core::OutputId;
use transom_ipc::{Action, OutputChange, OutputRef, Switch, Turn, WorkspaceRef};
use transom_test::{
    ClientId, Harness, HeadWish, HoldKind, LockAnswer, Place, PlanAnswer, PointerEvent, PowerEvent,
    Shot, ShotAnswer, Subject, Viewer, VirtualMonitor, VirtualOutput, Window,
};

const SUPER: u32 = 125;
const B: u32 = 48;
const M: u32 = 50;
const Q: u32 = 16;
const T: u32 = 20;
const V: u32 = 47;
const LEFT: u32 = 0x110;

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];

const REFRESH: Duration = Duration::from_millis(10);
const SECOND: Duration = Duration::from_secs(1);

const SETTINGS: &str = r#"
layout { usual = monocle, border = 0, gaps { inner = 0, outer = 0 } }
binds {
  "Mod+T" = change_output(named("screen"), enabled(toggle)),
  "Mod+B" = return_pointer,
  "Mod+M" = turn_monitors_off,
  "Mod+Q" = quit(),
}
bind "Mod+V" {
  run = [
    create_virtual_output("tablet", 120, 90, 100.0),
    send_workspace_to_output(named("tablet")),
  ]
}
"#;

fn load(name: &str, text: &str) -> Config {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("virtual-{name}.stav"));
    fs::write(&path, format!("{SETTINGS}{text}")).expect("the directory can be written");
    transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"))
}

fn monitor(connector: &str) -> VirtualMonitor {
    VirtualMonitor {
        connector: connector.into(),
        serial: Some(connector.into()),
        modes: vec![(200, 150, 60_000)],
    }
}

/// One monitor, which is 200 pixels wide.
fn start(name: &str, text: &str) -> Harness {
    Harness::on_monitors(&[monitor("DP-1")], &load(name, text))
}

fn create(name: &str) -> Action {
    Action::CreateVirtualOutput {
        name: name.into(),
        width: 120,
        height: 90,
        refresh: 100.0,
        scale: 1.0,
    }
}

fn remove(name: &str) -> Action {
    Action::RemoveVirtualOutput { name: name.into() }
}

fn change(name: &str, change: OutputChange) -> Action {
    Action::ChangeOutput {
        output: named(name),
        change,
        confirm: false,
    }
}

fn named(name: &str) -> OutputRef {
    OutputRef::Named { name: name.into() }
}

/// The place and the size of an output, in logical pixels.
fn area(harness: &Harness, connector: &str) -> [i32; 4] {
    let mut outputs = harness.known().outputs.iter();
    let output = outputs.find(|output| output.connector == connector);
    let area = output.expect("the output is listed").area;
    [area.x, area.y, area.width, area.height]
}

fn open(harness: &mut Harness) -> (ClientId, Window) {
    let client = harness.connect();
    let window = harness[client].open_window();
    harness.settle();
    fill(harness, (client, window), RED);
    harness.show();
    (client, window)
}

/// Draws a window in the size that it should have.
fn fill(harness: &mut Harness, (client, window): (ClientId, Window), color: [u8; 3]) {
    harness[client].acknowledge(window);
    let size = harness[client].configure(window).expect("it has a size");
    harness[client].draw(window, size.width, size.height, color);
    harness.settle();
}

/// Creates an output and opens a window that fills it.
fn stream(harness: &mut Harness) -> (OutputId, ClientId, Window) {
    let (client, window) = open(harness);
    harness.ask(create("tablet"), None).expect("it is created");
    let to = Action::SendWorkspaceToOutput {
        workspace: WorkspaceRef::Current,
        output: named("tablet"),
    };
    harness.ask(to, None).expect("it goes there");
    fill(harness, (client, window), RED);
    harness.advance(SECOND * 3);
    let output = harness.output_at("tablet").expect("the output exists");
    (output, client, window)
}

/// Lets a client draw a new picture each time it is asked to. Returns how often
/// that was.
fn play(
    harness: &mut Harness,
    (client, window): (ClientId, Window),
    time: Duration,
    mut tick: impl FnMut(&mut Harness),
) -> usize {
    harness[client].draw(window, 120, 90, GREEN);
    let before = harness[client].frames(window).len();
    let mut seen = before;
    for step in 0..time.as_millis() {
        harness.advance(Duration::from_millis(1));
        let frames = harness[client].frames(window).len();
        if frames > seen {
            seen = frames;
            let color = if step % 2 == 0 { RED } else { GREEN };
            harness[client].draw(window, 120, 90, color);
        }
        tick(harness);
    }
    seen - before
}

/// Asks for a picture of the output with this number. When it waits, it comes
/// after the next change.
fn shoot(harness: &mut Harness, viewer: ClientId, output: usize, waits: bool) -> Shot {
    let shot = harness[viewer].take_shot(output, None, false);
    harness.settle();
    harness[viewer].copy_shot(shot, waits);
    harness.settle();
    shot
}

fn is_ready(harness: &Harness, viewer: ClientId, shot: Shot) -> bool {
    let answer = harness[viewer].shot_answer(shot);
    matches!(answer, Some(ShotAnswer::Ready(_)))
}

#[test]
fn an_output_can_be_created_and_changed_and_gives_its_windows_back() {
    let mut harness = start("create", "");
    let (_, client, window) = stream(&mut harness);
    let place = Place::Main(window);
    assert_eq!(area(&harness, "tablet"), [200, 0, 120, 90]);
    assert_eq!(harness[client].output_area(1), ((200, 0), (120, 90)));
    assert_eq!(harness[client].outputs_of(place), [1]);
    let listed = harness.known().outputs.iter();
    let listed = listed.map(|output| (output.connector.as_str(), output.is_virtual));
    assert_eq!(
        listed.collect::<Vec<_>>(),
        [("DP-1", false), ("tablet", true)]
    );

    let changes = [
        OutputChange::Mode {
            width: 300,
            height: 240,
            refresh: Some(30.0),
        },
        OutputChange::Scale { factor: 2.0 },
        OutputChange::Position { x: -150, y: 7 },
        OutputChange::Turn { turn: Turn::Left },
    ];
    for it in changes {
        harness
            .ask(change("tablet", it), None)
            .expect("it can change");
    }
    assert_eq!(area(&harness, "tablet"), [-150, 7, 120, 150]);
    let newcomer = harness.connect();
    harness.settle();
    assert_eq!(harness[newcomer].output_modes(1), [(300, 240, 30_000)]);
    let wanted = harness[client].configure(window).expect("it has a size");
    assert_eq!((wanted.width, wanted.height), (120, 150));

    harness.ask(remove("tablet"), None).expect("it is removed");
    harness.show();
    assert_eq!(harness.output_at("tablet"), None);
    assert_eq!(harness[client].outputs_of(place), [0]);
    harness.ask(create("tablet"), None).expect("it returns");
    harness.show();
    assert_eq!(area(&harness, "tablet"), [200, 0, 120, 90]);
    assert_eq!(harness[client].outputs_of(place), [2]);
}

#[test]
fn a_bind_creates_an_output_and_uses_it_at_once() {
    let mut harness = start("bind", "");
    let (client, window) = open(&mut harness);
    harness.tap(&[SUPER, V]);
    harness.show();
    assert_eq!(harness[client].outputs_of(Place::Main(window)), [1]);
}

#[test]
fn an_output_of_the_settings_follows_them() {
    let screen =
        r#"output screen { virtual = true, mode = { width = 100, height = 80 }, scale = 2.0 }"#;
    let mut harness = start("settings", screen);
    harness.settle();
    assert_eq!(area(&harness, "screen"), [200, 0, 50, 40]);
    let output = harness.output_at("screen");

    harness.configure(&load("settings-2", "output screen { virtual = true }"));
    harness.settle();
    assert_eq!(area(&harness, "screen"), [200, 0, 1920, 1080]);
    assert_eq!(harness.output_at("screen"), output);

    harness.tap(&[SUPER, T]);
    harness.show();
    assert_eq!(harness.output_at("screen"), None);
    assert_eq!(harness.known().outputs.len(), 2);
    harness.tap(&[SUPER, T]);
    harness.show();
    assert!(harness.output_at("screen").is_some());
    let refusal = harness.ask(remove("screen"), None).unwrap_err();
    assert!(refusal.contains("configuration"), "{refusal}");

    harness.configure(&load("settings-3", ""));
    harness.settle();
    assert_eq!(harness.output_at("screen"), None);
    assert_eq!(harness.known().outputs.len(), 1);
}

#[test]
fn an_output_that_was_created_survives_other_settings() {
    let mut harness = start("survives", "");
    harness.ask(create("tablet"), None).expect("it is created");
    let scale = change("tablet", OutputChange::Scale { factor: 2.0 });
    harness.ask(scale, None).expect("it can change");
    harness.ask(create("other"), None).expect("it is created");
    let output = harness.output_at("tablet");
    harness.configure(&load(
        "survives-2",
        r#"output other { connector = "DP-1", scale = 2.0 }"#,
    ));
    harness.settle();
    assert_eq!(harness.output_at("tablet"), output);
    assert_eq!(area(&harness, "tablet"), [100, 0, 60, 45]);
    assert_eq!(area(&harness, "other"), [160, 0, 120, 90]);
}

#[test]
fn a_name_belongs_to_one_output() {
    let text = r#"
    output off { virtual = true, enabled = false }
    output desk { connector = "DP-1" }
    output "a\u{0}b" { virtual = true }
    "#;
    let mut harness = start("names", text);
    harness.ask(create("tablet"), None).expect("it is created");
    for name in ["DP-1", "desk", "tablet", "off", "", "a\0b"] {
        assert!(harness.ask(create(name), None).is_err(), "{name:?}");
    }
    assert!(harness.ask(remove("DP-1"), None).is_err());
    assert_eq!(harness.known().outputs.len(), 3);

    harness.ask(create("DP-2"), None).expect("nothing is there");
    harness.plug(&monitor("DP-2"));
    assert_eq!(area(&harness, "DP-2"), [200, 0, 200, 150]);
    harness.unplug("DP-2");
    assert_eq!(area(&harness, "DP-2"), [320, 0, 120, 90]);
}

#[test]
fn an_output_that_cannot_be_is_refused() {
    let mut harness = start("refused", "");
    let sizes = [
        (0, 90, 60.0, 1.0),
        (120, 90, 0.0, 1.0),
        (120, 90, 60.0, 0.1),
    ];
    for (width, height, refresh, scale) in sizes {
        let wanted = Action::CreateVirtualOutput {
            name: "tablet".into(),
            width,
            height,
            refresh,
            scale,
        };
        assert!(harness.ask(wanted, None).is_err());
    }
    assert_eq!(harness.known().outputs.len(), 1);
}

#[test]
fn an_output_stands_beside_those_that_are_no_monitors() {
    let mut harness = Harness::new(VirtualOutput {
        position: (0, 0),
        width: 200,
        height: 150,
        scale: 1.0,
        refresh: 60_000,
    });
    harness.configure(&load("beside", ""));
    harness.ask(create("tablet"), None).expect("it is created");
    assert!(harness.ask(create("HEADLESS-1"), None).is_err());
    let scale = change("tablet", OutputChange::Scale { factor: 2.0 });
    harness.ask(scale, None).expect("it can change");
    harness.advance(Duration::from_secs(20));
    assert_eq!(area(&harness, "tablet"), [200, 0, 60, 45]);

    let away = change("tablet", OutputChange::Position { x: -500, y: 0 });
    harness.ask(away, None).expect("it can move");
    harness.ask(create("other"), None).expect("it is created");
    assert_eq!(area(&harness, "other"), [200, 0, 120, 90]);
}

#[test]
fn an_output_that_nobody_looks_at_draws_nothing() {
    let mut harness = start("nobody", "");
    let (output, client, window) = stream(&mut harness);
    let turns = play(&mut harness, (client, window), SECOND * 5, |_| {});
    assert!((4..=7).contains(&turns), "{turns}");
    let counts = harness.counts(output);
    assert_eq!((counts.drawn, counts.direct, counts.pixels), (0, 0, 0));
    assert!(harness.is_black(output));
}

#[test]
fn an_output_that_a_program_watches_keeps_its_rate() {
    let mut harness = start("watched", "");
    let (output, client, window) = stream(&mut harness);
    let viewer = harness.connect();
    harness.settle();
    let mut shot = shoot(&mut harness, viewer, 1, true);
    let mut pictures = 0;
    let turns = play(&mut harness, (client, window), SECOND, |harness| {
        if is_ready(harness, viewer, shot) {
            shot = shoot(harness, viewer, 1, true);
            pictures += 1;
        }
    });
    assert!((95..=101).contains(&turns), "{turns}");
    assert!((90..=101).contains(&pictures), "{pictures}");
    assert_eq!(harness.counts(output).drawn, 0);
}

#[test]
fn a_program_that_looks_now_and_then_slows_no_client_down() {
    let mut harness = start("now-and-then", "");
    let (_, client, window) = stream(&mut harness);
    let viewer = harness.connect();
    harness.settle();
    shoot(&mut harness, viewer, 1, false);
    let mut step = 0;
    let turns = play(&mut harness, (client, window), SECOND * 2, |harness| {
        step += 1;
        if step % 500 == 0 {
            shoot(harness, viewer, 1, false);
        }
    });
    assert!((190..=201).contains(&turns), "{turns}");
}

#[test]
fn a_recorded_window_on_an_output_that_nobody_sees_keeps_its_rate() {
    let mut harness = start("recorded", "");
    let (_, client, window) = stream(&mut harness);
    let viewer = harness.connect();
    harness[viewer].open_taskbar();
    harness.settle();
    let recording = harness[viewer].record(Subject::Window(0), false);
    harness.settle();
    harness[viewer].record_next(recording, &[]);
    harness.settle();
    let turns = play(&mut harness, (client, window), SECOND, |harness| {
        if harness[viewer].recorded(recording).is_some() {
            harness[viewer].record_next(recording, &[]);
        }
    });
    assert!((95..=101).contains(&turns), "{turns}");
}

#[test]
fn a_program_that_waits_for_a_change_sees_it_at_once() {
    let mut harness = start("waits", "");
    let (_, client, window) = stream(&mut harness);
    let viewer = harness.connect();
    harness.settle();
    shoot(&mut harness, viewer, 1, true);
    harness.advance(SECOND * 5);
    let shot = shoot(&mut harness, viewer, 1, true);
    harness.advance(SECOND * 5);
    assert_eq!(harness[viewer].shot_answer(shot), None);

    let before = harness[client].frames(window).len();
    harness[client].draw(window, 120, 90, GREEN);
    harness.advance(REFRESH * 2);
    assert!(is_ready(&harness, viewer, shot));
    assert_eq!(harness[viewer].shot_pixel(shot, (60, 45)), GREEN);
    assert_eq!(harness[client].frames(window).len(), before + 1);
}

#[test]
fn the_first_picture_of_an_output_is_complete() {
    let mut harness = start("first", "");
    let (output, ..) = stream(&mut harness);
    let viewer = harness.connect();
    harness.settle();
    let shot = shoot(&mut harness, viewer, 1, false);
    let right = harness.redraw_for(output, Viewer::Stream);
    assert_eq!(harness[viewer].shot_size(shot), Some((120, 90)));
    for (x, y) in (0..120).flat_map(|x| (0..90).map(move |y| (x, y))) {
        let [r, g, b, _] = right.pixel(x as usize, y as usize);
        assert_eq!(harness[viewer].shot_pixel(shot, (x, y)), [r, g, b]);
    }
    assert_eq!(harness[viewer].shot_pixel(shot, (60, 45)), RED);
}

#[test]
fn a_window_on_an_output_gets_the_pointer() {
    let mut harness = start("pointer", "");
    let (_, client, window) = stream(&mut harness);
    harness.point(230.0, 40.0);
    harness.settle();
    let at = harness[client].pointer();
    assert_eq!(at, Some((Place::Main(window), (30.0, 40.0))));
}

#[test]
fn a_key_brings_the_pointer_and_the_focus_back() {
    for follows in [true, false] {
        let name = format!("back-{follows}");
        let mut harness = start(&name, &format!("focus_follows_pointer = {follows}"));
        stream(&mut harness);
        harness.point(230.0, 40.0);
        harness.press_button(LEFT);
        harness.release_button(LEFT);
        let focused = |harness: &Harness| {
            let mut outputs = harness.known().outputs.iter();
            let focused = outputs.find(|output| output.is_focused);
            focused.map(|output| output.connector.clone())
        };
        harness.settle();
        assert_eq!(focused(&harness).as_deref(), Some("tablet"));

        harness.tap(&[SUPER, B]);
        harness.settle();
        assert_eq!(focused(&harness).as_deref(), Some("DP-1"));
        let (client, window) = open(&mut harness);
        let on_it = (Place::Main(window), (100.0, 75.0));
        assert_eq!(harness[client].pointer(), Some(on_it));

        harness.point(20.0, 30.0);
        harness.tap(&[SUPER, B]);
        harness.settle();
        let on_it = (Place::Main(window), (20.0, 30.0));
        assert_eq!(harness[client].pointer(), Some(on_it));
    }
}

#[test]
fn the_pointer_returns_to_the_nearest_monitor_even_from_a_game() {
    let monitors = [monitor("DP-1"), monitor("DP-2")];
    let mut harness = Harness::on_monitors(&monitors, &load("game", ""));
    let (_, client, window) = stream(&mut harness);
    harness.point(430.0, 40.0);
    harness.press_button(LEFT);
    harness.release_button(LEFT);
    let hold = harness[client].hold_pointer(Place::Main(window), HoldKind::Lock, None, true);
    harness.settle();
    assert!(harness[client].holds_pointer(hold));
    harness[client].take_pointer_events();

    harness.tap(&[SUPER, B]);
    harness.settle();
    assert!(!harness[client].holds_pointer(hold));
    let events = harness[client].take_pointer_events();
    let moves = |event: &PointerEvent| matches!(event, PointerEvent::Moved(_));
    assert!(!events.iter().any(moves), "{events:?}");
    let (client, window) = open(&mut harness);
    assert_eq!(harness[client].outputs_of(Place::Main(window)), [1]);
    let on_it = (Place::Main(window), (100.0, 75.0));
    assert_eq!(harness[client].pointer(), Some(on_it));
}

#[test]
fn a_question_to_the_user_is_asked_where_the_user_sees_it() {
    let config = load("asked", "");
    for (name, place) in [("tablet", 0), ("DP-2", 1)] {
        let monitors = [monitor("DP-1"), monitor("DP-2")];
        let mut harness = Harness::on_monitors(&monitors, &config);
        stream(&mut harness);
        let outputs = ["DP-1", "DP-2", "tablet"].map(|it| harness.output_at(it).unwrap());
        let before = outputs.map(|it| harness.full_redraw(it));
        let show = Action::ShowWorkspace {
            workspace: WorkspaceRef::On {
                output: named(name),
            },
        };
        harness.ask(show, None).expect("it has the focus");
        harness.tap(&[SUPER, Q]);
        harness.show();
        let after = outputs.map(|it| harness.full_redraw(it));
        let changed = [0, 1, 2].map(|it| before[it] != after[it]);
        assert_eq!(changed, [0, 1, 2].map(|it| it == place), "{name}");
    }
}

#[test]
fn an_output_stays_awake_when_the_monitors_sleep() {
    let mut harness = start("sleep", "");
    let (_, client, window) = stream(&mut harness);
    let viewer = harness.connect();
    harness.settle();
    harness.tap(&[SUPER, M]);
    harness.settle();
    let monitor = harness.first_output();
    assert!(harness.is_black(monitor));
    let switch = harness[viewer].power_switch(1);
    harness.settle();
    harness[viewer].set_power(switch, false);
    harness.settle();
    let events = harness[viewer].power_events(switch);
    assert_eq!(events, [PowerEvent::On, PowerEvent::On]);
    let before = harness[client].frames(window).len();
    harness[client].draw(window, 120, 90, GREEN);
    harness.settle();
    let shot = shoot(&mut harness, viewer, 1, false);
    assert_eq!(harness[viewer].shot_pixel(shot, (60, 45)), GREEN);
    harness.advance(REFRESH * 2);
    assert_eq!(harness[client].frames(window).len(), before + 1);

    harness.point(20.0, 20.0);
    harness.show();
    assert!(!harness.is_black(monitor));
}

#[test]
fn a_locker_does_not_wait_for_an_output_that_nobody_sees() {
    let mut harness = start("lock", "");
    stream(&mut harness);
    let locker = harness.connect();
    harness[locker].lock();
    harness.advance(Duration::from_millis(50));
    assert_eq!(harness[locker].lock_answer(), LockAnswer::Locked);
    let viewer = harness.connect();
    harness.settle();
    let shot = shoot(&mut harness, viewer, 1, false);
    assert_ne!(harness[viewer].shot_pixel(shot, (60, 45)), RED);
}

#[test]
fn settings_that_leave_only_a_virtual_output_keep_the_monitors_on() {
    let text = r#"
    output monitor { connector = "DP-1", enabled = false }
    output screen { virtual = true }
    output other { virtual = true, enabled = false }
    "#;
    let mut harness = start("last", text);
    harness.settle();
    assert!(harness.output_at("DP-1").is_some());
    assert!(harness.output_at("screen").is_some());
    assert!(harness.output_at("other").is_none());
}

#[test]
fn the_user_can_turn_the_last_monitor_off_beside_a_virtual_output() {
    let mut harness = start("off", "output screen { virtual = true }");
    let off = OutputChange::Enabled {
        switch: Switch::Off,
    };
    harness.ask(change("DP-1", off), None).expect("it is off");
    harness.ask(Action::KeepOutputs, None).expect("it stays");
    harness.advance(Duration::from_secs(20));
    assert!(harness.output_at("DP-1").is_none());
}

#[test]
fn a_program_for_display_settings_gives_an_output_any_size() {
    let mut harness = start("heads", "");
    harness.ask(create("tablet"), None).expect("it is created");
    let program = harness.connect();
    harness[program].watch_heads();
    harness.settle();
    let wish = HeadWish {
        custom_mode: Some((333, 111, 50_000)),
        scale: Some(1.5),
        ..HeadWish::default()
    };
    let before = harness[program].heads();
    let wishes = [("DP-1", Some(HeadWish::default())), ("tablet", Some(wish))];
    let serial = harness[program].heads_serial();
    let plan = harness[program].plan(serial, &wishes);
    harness[program].test_plan(plan);
    harness.settle();
    assert_eq!(harness[program].plan_answer(plan), PlanAnswer::Succeeded);
    harness.plug(&monitor("DP-2"));
    harness.unplug("DP-2");
    assert_eq!(harness[program].heads()["tablet"], before["tablet"]);

    let serial = harness[program].heads_serial();
    let plan = harness[program].plan(serial, &wishes);
    harness[program].apply_plan(plan);
    harness.settle();
    assert_eq!(harness[program].plan_answer(plan), PlanAnswer::Succeeded);
    let head = &harness[program].heads()["tablet"];
    assert_eq!(head.modes, [(333, 111, 50_000)]);
    assert_eq!((head.mode, head.scale), (Some(0), 1.5));
    assert_eq!(area(&harness, "tablet"), [200, 0, 222, 74]);
}

#[test]
fn a_window_learns_the_size_and_the_scale_of_an_output_at_once() {
    let mut harness = start("at-once", "");
    let (_, client, window) = stream(&mut harness);
    let program = harness.connect();
    harness[program].watch_heads();
    harness.settle();
    let before = harness[client].configures(window).len();
    let wish = HeadWish {
        custom_mode: Some((400, 200, 60_000)),
        scale: Some(2.0),
        ..HeadWish::default()
    };
    let wishes = [("DP-1", Some(HeadWish::default())), ("tablet", Some(wish))];
    let serial = harness[program].heads_serial();
    let plan = harness[program].plan(serial, &wishes);
    harness[program].apply_plan(plan);
    harness.settle();
    let sizes = harness[client].configures(window)[before..].iter();
    let sizes: Vec<_> = sizes.map(|it| (it.width, it.height)).collect();
    assert_eq!(sizes, [(200, 100)]);
}

#[test]
fn an_output_outlives_a_gpu_that_forgets_everything() {
    let mut harness = start("gpu", "");
    let (_, client, window) = stream(&mut harness);
    harness.lose_gpu();
    harness[client].draw(window, 120, 90, GREEN);
    harness.advance(SECOND * 2);
    let viewer = harness.connect();
    harness.settle();
    let shot = shoot(&mut harness, viewer, 1, false);
    assert_eq!(harness[viewer].shot_pixel(shot, (60, 45)), GREEN);
}

#[test]
fn a_window_that_leaves_an_output_is_seen_on_the_monitor_soon() {
    let mut harness = start("leaves", "");
    let (_, client, window) = stream(&mut harness);
    harness[client].draw(window, 120, 90, GREEN);
    harness.settle();
    let back = Action::SendWorkspaceToOutput {
        workspace: WorkspaceRef::Current,
        output: named("DP-1"),
    };
    harness.ask(back, None).expect("it goes there");
    fill(&mut harness, (client, window), GREEN);
    harness.advance(Duration::from_millis(40));
    let output = harness.first_output();
    assert_eq!(harness.visible(output).pixel(100, 75)[..3], GREEN);
}
