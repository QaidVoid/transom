//! Programs see all connected monitors and can arrange them.

use std::{fs, path::Path};

use transom_test::{
    ClientId, Harness, HeadWish, Place, Plan, PlanAnswer, Transform, VirtualMonitor,
};

const RED: [u8; 3] = [255, 0, 0];

const WISH: HeadWish<'_> = HeadWish {
    mode: None,
    custom_mode: None,
    position: None,
    scale: None,
    transform: None,
};

fn monitor(connector: &str) -> VirtualMonitor {
    VirtualMonitor {
        connector: connector.into(),
        serial: Some(format!("{connector}-serial")),
        modes: vec![(100, 80, 60_000), (100, 80, 30_000), (80, 60, 59_951)],
    }
}

fn load(name: &str, text: &str) -> transom_config::Config {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("arrangements-{name}.stav"));
    let layout = "layout { usual = monocle, border = 0, gaps { inner = 0, outer = 0 } }";
    fs::write(&path, format!("{layout}\n{text}")).expect("the directory can be written");
    transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"))
}

/// Two monitors, and a program that knows them.
fn start(name: &str) -> (Harness, ClientId) {
    let monitors = [monitor("DP-1"), monitor("DP-2")];
    let mut harness = Harness::on_monitors(&monitors, &load(name, ""));
    let program = harness.connect();
    harness[program].watch_heads();
    harness.settle();
    (harness, program)
}

fn plan(harness: &mut Harness, program: ClientId, wishes: &[(&str, Option<HeadWish>)]) -> Plan {
    let serial = harness[program].heads_serial();
    harness[program].plan(serial, wishes)
}

/// Lets a program use an arrangement that starts from what it knows.
fn apply(
    harness: &mut Harness,
    program: ClientId,
    wishes: &[(&str, Option<HeadWish>)],
) -> PlanAnswer {
    let plan = plan(harness, program, wishes);
    harness[program].apply_plan(plan);
    harness.show();
    harness[program].plan_answer(plan)
}

#[test]
fn a_program_learns_what_every_monitor_is_and_can_do() {
    let (mut harness, program) = start("learns");
    let heads = harness[program].heads();
    assert_eq!(heads.keys().collect::<Vec<_>>(), ["DP-1", "DP-2"]);
    let second = &heads["DP-2"];
    assert_eq!(second.data[2].as_deref(), Some("DP-2-serial"));
    let modes = [(100, 80, 60_000), (100, 80, 30_000), (80, 60, 59_951)];
    assert_eq!(second.modes, modes);
    assert!(second.is_on);
    assert_eq!(second.mode, Some(0));
    assert_eq!((second.position, second.scale), ((100, 0), 1.0));
    assert_eq!(second.transform, Some(Transform::Normal));

    let serial = harness[program].heads_serial();
    harness.unplug("DP-1");
    harness.plug(&monitor("DP-3"));
    harness.settle();
    let heads = harness[program].heads();
    assert_eq!(heads.keys().collect::<Vec<_>>(), ["DP-2", "DP-3"]);
    assert_ne!(harness[program].heads_serial(), serial);

    let text = r#"output "off" { connector = "DP-2", enabled = false }
        output "on" { connector = "DP-3", scale = 2.0 }"#;
    harness.configure(&load("learns-settings", text));
    harness.settle();
    let heads = harness[program].heads();
    assert!(!heads["DP-2"].is_on);
    assert_eq!(heads["DP-3"].scale, 2.0);

    harness[program].stop_watching_heads();
    harness.settle();
    harness.unplug("DP-3");
    harness.settle();
    assert_eq!(harness[program].heads().len(), 2);
}

#[test]
fn a_program_arranges_all_monitors_at_once() {
    let (mut harness, program) = start("arranges");
    let client = harness.connect();
    let window = harness[client].open_window();
    harness.settle();
    harness[client].acknowledge(window);
    harness[client].draw(window, 100, 80, RED);
    harness.show();
    let first = HeadWish {
        mode: Some(("DP-1", 2)),
        position: Some((50, 0)),
        scale: Some(2.0),
        transform: Some(Transform::_90),
        ..WISH
    };
    let second = HeadWish {
        custom_mode: Some((100, 80, 30_000)),
        position: Some((-50, 0)),
        ..WISH
    };
    let wishes = [("DP-1", Some(first)), ("DP-2", Some(second))];
    let answer = apply(&mut harness, program, &wishes);
    assert_eq!(answer, PlanAnswer::Succeeded);
    let heads = harness[program].heads();
    let first = &heads["DP-1"];
    assert_eq!(
        (first.mode, first.position, first.scale),
        (Some(2), (50, 0), 2.0)
    );
    assert_eq!(first.transform, Some(Transform::_90));
    let second = &heads["DP-2"];
    assert_eq!((second.mode, second.position), (Some(1), (-50, 0)));
    harness.settle();
    assert_eq!(harness[client].output_area(0), ((50, 0), (30, 40)));

    let wishes = [("DP-1", None), ("DP-2", Some(WISH))];
    let answer = apply(&mut harness, program, &wishes);
    assert_eq!(answer, PlanAnswer::Succeeded);
    assert_eq!(harness.output_at("DP-1"), None);
    assert_eq!(harness[client].outputs_of(Place::Main(window)), [1]);
    assert!(!harness[program].heads()["DP-1"].is_on);

    let wishes = [("DP-1", Some(WISH)), ("DP-2", Some(WISH))];
    let answer = apply(&mut harness, program, &wishes);
    assert_eq!(answer, PlanAnswer::Succeeded);
    let first = &harness[program].heads()["DP-1"];
    assert_eq!((first.mode, first.scale), (Some(2), 2.0));
}

#[test]
fn a_program_that_knows_an_outdated_state_changes_nothing() {
    let (mut harness, program) = start("outdated");
    let small = HeadWish {
        mode: Some(("DP-1", 2)),
        ..WISH
    };
    let wishes = [("DP-1", Some(small)), ("DP-2", Some(WISH))];
    let plans = [(); 3].map(|()| plan(&mut harness, program, &wishes));
    harness.plug(&monitor("DP-3"));
    harness.settle();
    let heads = harness[program].heads();
    harness[program].apply_plan(plans[0]);
    harness[program].test_plan(plans[1]);
    harness.settle();
    for plan in &plans[..2] {
        assert_eq!(harness[program].plan_answer(*plan), PlanAnswer::Cancelled);
    }
    assert_eq!(harness[program].heads(), heads);

    let other = harness.connect();
    harness[other].watch_heads();
    harness.settle();
    let all = ["DP-1", "DP-2", "DP-3"].map(|it| (it, Some(WISH)));
    let mut moved = all;
    moved[2].1 = Some(HeadWish {
        position: Some((0, 80)),
        ..WISH
    });
    let mine = plan(&mut harness, program, &moved);
    let theirs = plan(&mut harness, other, &all);
    harness[program].apply_plan(mine);
    harness[other].apply_plan(theirs);
    harness.settle();
    let answers = [(program, mine), (other, theirs)];
    let answers = answers.map(|(client, plan)| harness[client].plan_answer(plan));
    assert!(answers.contains(&PlanAnswer::Succeeded), "{answers:?}");
    assert!(answers.contains(&PlanAnswer::Cancelled), "{answers:?}");
}

#[test]
fn a_test_changes_nothing() {
    let (mut harness, program) = start("test");
    let heads = harness[program].heads();
    let serial = harness[program].heads_serial();
    let small = HeadWish {
        mode: Some(("DP-1", 2)),
        ..WISH
    };
    let wishes = [("DP-1", Some(small)), ("DP-2", None)];
    let possible = plan(&mut harness, program, &wishes);
    harness[program].test_plan(possible);
    harness.show();
    let answer = harness[program].plan_answer(possible);
    assert_eq!(answer, PlanAnswer::Succeeded);
    harness.limit(Some(100 * 80 * 60));
    let wishes = [("DP-1", Some(WISH)), ("DP-2", Some(WISH))];
    let impossible = plan(&mut harness, program, &wishes);
    harness[program].test_plan(impossible);
    harness.show();
    let answer = harness[program].plan_answer(impossible);
    assert_eq!(answer, PlanAnswer::Failed);
    assert_eq!(harness[program].heads(), heads);
    assert_eq!(harness[program].heads_serial(), serial);
    harness.limit(None);
    harness.plug(&monitor("DP-3"));
    harness.settle();
    let mut later = harness[program].heads();
    later.remove("DP-3");
    assert_eq!(later, heads);
}

#[test]
fn an_arrangement_that_is_not_possible_changes_no_monitor() {
    let (mut harness, program) = start("impossible");
    let heads = harness[program].heads();
    let moved = HeadWish {
        position: Some((300, 0)),
        ..WISH
    };
    let impossible = [
        HeadWish {
            custom_mode: Some((90, 80, 0)),
            ..WISH
        },
        HeadWish {
            custom_mode: Some((100_000, 80, 0)),
            ..WISH
        },
        HeadWish {
            scale: Some(20.0),
            ..WISH
        },
        HeadWish {
            position: Some((i32::MAX, 0)),
            ..WISH
        },
        HeadWish {
            transform: Some(Transform::Flipped),
            ..WISH
        },
    ];
    for wish in impossible {
        let wishes = [("DP-1", Some(moved)), ("DP-2", Some(wish))];
        let answer = apply(&mut harness, program, &wishes);
        assert_eq!(answer, PlanAnswer::Failed, "{wish:?}");
        assert_eq!(harness[program].heads(), heads);
    }
    let small = HeadWish {
        mode: Some(("DP-2", 2)),
        ..WISH
    };
    harness.decide([transom_test::Fate::Fails]);
    let wishes = [("DP-1", Some(moved)), ("DP-2", Some(small))];
    let answer = apply(&mut harness, program, &wishes);
    assert_eq!(answer, PlanAnswer::Failed);
    assert_eq!(harness[program].heads(), heads);
}

#[test]
fn turning_off_every_monitor_ends_by_itself() {
    let (mut harness, program) = start("none");
    let wishes = [("DP-1", None), ("DP-2", None)];
    let answer = apply(&mut harness, program, &wishes);
    assert_eq!(answer, PlanAnswer::Succeeded);
    assert_eq!(harness.output_at("DP-1"), None);
    harness.advance(std::time::Duration::from_secs(16));
    assert!(harness[program].heads().values().all(|head| head.is_on));
}

#[test]
fn an_arrangement_without_a_meaning_ends_only_its_client() {
    let both = |wish: HeadWish<'static>| vec![("DP-1", Some(wish)), ("DP-2", Some(WISH))];
    let cases = [
        vec![("DP-1", Some(WISH))],
        vec![("DP-1", Some(WISH)), ("DP-1", None), ("DP-2", None)],
        both(HeadWish {
            mode: Some(("DP-2", 1)),
            ..WISH
        }),
        both(HeadWish {
            mode: Some(("DP-1", 1)),
            custom_mode: Some((100, 80, 0)),
            ..WISH
        }),
        both(HeadWish {
            custom_mode: Some((0, 80, 0)),
            ..WISH
        }),
        both(HeadWish {
            scale: Some(0.0),
            ..WISH
        }),
    ];
    for (place, wishes) in cases.iter().enumerate() {
        let (mut harness, program) = start("senseless");
        let other = harness.connect();
        harness.settle();
        harness[program].expect_to_be_lost();
        let plan = plan(&mut harness, program, wishes);
        harness[program].apply_plan(plan);
        harness.settle();
        assert!(harness[program].is_lost(), "{place}");
        assert!(!harness[other].is_lost());
    }
    let (mut harness, program) = start("again");
    harness[program].expect_to_be_lost();
    let wishes = [("DP-1", Some(WISH)), ("DP-2", Some(WISH))];
    let plan = plan(&mut harness, program, &wishes);
    harness[program].apply_plan(plan);
    harness[program].apply_plan(plan);
    harness.settle();
    assert!(harness[program].is_lost());
}
