//! What other programs can know and do.

use std::{fs, path::Path};

use arbtest::arbitrary::{Result, Unstructured};
use transom_config::Config;
use transom_ipc::{Action, OtherWindow, PinTo, Step, Switch, WorkspaceRef};
use transom_test::{ClientId, Harness, PointerEvent, VirtualOutput, Window, any};

const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;
const ESCAPE: u32 = 1;

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 300,
    height: 200,
    scale: 1.0,
    refresh: 60_000,
};

fn open(harness: &mut Harness, title: &str) -> (ClientId, Window) {
    let client = harness.connect();
    let window = harness[client].open_window();
    harness[client].set_title(window, title);
    harness.settle();
    harness[client].acknowledge(window);
    harness[client].draw(window, 100, 100, [255; 3]);
    harness.settle();
    (client, window)
}

fn click(harness: &mut Harness, button: u32) {
    harness.press_button(button);
    harness.release_button(button);
}

/// The number of the window with this title.
fn number(harness: &Harness, title: &str) -> u64 {
    let mut windows = harness.known().windows.iter();
    let window = windows.find(|window| window.title == title);
    window.expect("the window is known").id
}

/// The title of the window with the focus.
fn focused(harness: &Harness) -> Option<&str> {
    let mut windows = harness.known().windows.iter();
    let window = windows.find(|window| window.is_focused)?;
    Some(&window.title)
}

#[test]
fn a_program_can_act_on_a_window_without_the_focus() {
    let mut harness = Harness::new(OUTPUT);
    open(&mut harness, "one");
    open(&mut harness, "two");
    let one = number(&harness, "one");

    let float = Action::Float { switch: Switch::On };
    harness.ask(float, Some(one)).expect("it can float");
    let is_floating = |harness: &Harness, title| {
        let windows = &harness.known().windows;
        let window = windows.iter().find(|window| window.title == title);
        window.is_some_and(|window| window.is_floating)
    };
    assert!(is_floating(&harness, "one"));
    assert!(!is_floating(&harness, "two"));
    assert_eq!(focused(&harness), Some("two"));

    let focus = Action::FocusWindow {
        window: OtherWindow::Last,
    };
    harness.ask(focus, Some(one)).expect("it can be focused");
    assert_eq!(focused(&harness), Some("one"));
}

#[test]
fn a_request_that_is_not_possible_says_why_and_changes_nothing() {
    let mut harness = Harness::new(OUTPUT);
    open(&mut harness, "one");
    let before = harness.known().clone();
    let one = number(&harness, "one");
    let focus = Action::Focus {
        step: Step::Left,
        across_outputs: false,
    };
    let far = Action::MoveView {
        pixels: 70_000,
        workspace: WorkspaceRef::Current,
    };
    let mode = Action::EnterMode {
        name: "nothing".into(),
    };
    for (action, window, reason) in [
        (Action::CloseWindow, Some(one + 100), "no window"),
        (focus, Some(one), "not about a window"),
        (far, None, "65535"),
        (mode, None, "no mode"),
        (Action::DragToMove, None, "button"),
    ] {
        let refusal = harness.ask(action.clone(), window);
        let refusal = refusal.expect_err("this is not possible");
        assert!(refusal.contains(reason), "{action:?}: {refusal}");
    }
    assert_eq!(*harness.known(), before);
}

/// Lets a program do random things while windows come and go. After each of
/// them, the harness compares what the events say with what is true.
fn play(random: &mut Unstructured<'_>) -> Result<()> {
    let mut harness = Harness::new(OUTPUT);
    let mut windows = Vec::new();
    while !random.is_empty() {
        match random.int_in_range(0..=9)? {
            0..=1 if windows.len() < 5 => {
                let title = format!("{}", windows.len());
                windows.push(open(&mut harness, &title));
            }
            2 if !windows.is_empty() => {
                let index = random.choose_index(windows.len())?;
                let (client, window) = windows.swap_remove(index);
                harness[client].close(window);
                harness.settle();
            }
            3 if !windows.is_empty() => {
                let (client, window) = *random.choose(&windows)?;
                let title = any::<String>(random)?;
                harness[client].set_title(window, &title);
                harness.settle();
            }
            _ => {
                let action = any::<Action>(random)?;
                let known: Vec<_> = harness.known().windows.iter().map(|it| it.id).collect();
                let window = match random.arbitrary()? {
                    true if !known.is_empty() => Some(*random.choose(&known)?),
                    _ => None,
                };
                let _ = harness.ask(action, window);
            }
        }
    }
    let windows = &harness.known().windows;
    assert!(windows.is_sorted_by_key(|window| window.id));
    Ok(())
}

#[test]
fn the_events_always_lead_to_the_present_state() {
    arbtest::arbtest(play).budget_ms(3_000);
}

/// The configuration checks an action in Stav, and the compositor checks one
/// from another program in Rust.
#[test]
fn programs_can_do_the_same_as_binds() {
    arbtest::arbtest(|random| {
        let action = any::<Action>(random)?;
        let text = serde_json::to_string(&action).expect("an action can be written");
        let text = serde_json::to_string(&text).expect("a text can be written");
        let bind = transom_config::action(&format!(
            "let read: Result<Action, Str> = parseJson({text}) in \
             match read {{ ok(value) => value, err(error) => fail(error) }}"
        ));
        match (bind, action.check()) {
            (Ok(bind), Ok(())) => assert_eq!(bind, action),
            (Err(_), Err(_)) => {}
            (bind, check) => panic!("{action:?}: {bind:?}, but {check:?}"),
        }
        Ok(())
    })
    .budget_ms(3_000);
}

#[test]
fn a_window_cannot_be_pinned_to_an_empty_list_of_workspaces() {
    let mut harness = Harness::new(OUTPUT);
    open(&mut harness, "one");
    let nowhere = || PinTo::Workspaces {
        workspaces: Vec::new(),
    };
    for action in [
        Action::Pin { to: nowhere() },
        Action::TogglePin { to: nowhere() },
    ] {
        assert!(action.check().is_err(), "{action:?}");
        assert!(harness.ask(action, None).is_err());
    }
}

#[test]
fn a_click_picks_a_window_and_its_program_never_learns_of_it() {
    let mut harness = Harness::new(OUTPUT);
    let (client, _) = open(&mut harness, "one");
    let (other, _) = open(&mut harness, "two");
    harness.show();
    harness.point(50.0, 50.0);
    click(&mut harness, LEFT);
    harness.point(200.0, 50.0);
    harness[client].take_pointer_events();
    harness[other].take_pointer_events();

    harness.start_pick().expect("the pointer is free");
    assert_eq!(harness[client].pointer(), None);
    assert_eq!(harness[other].pointer(), None);
    harness.point(50.0, 50.0);
    assert_eq!(harness.take_pick(), None);
    click(&mut harness, LEFT);
    assert_eq!(harness.take_pick(), Some(Some("one".into())));
    let is_press = |event: &PointerEvent| matches!(event, PointerEvent::Pressed(LEFT));
    assert!(!harness[client].take_pointer_events().iter().any(is_press));

    click(&mut harness, LEFT);
    assert!(harness[client].take_pointer_events().iter().any(is_press));
    assert_eq!(harness.take_pick(), None);
}

#[test]
fn escape_and_other_buttons_pick_no_window() {
    let mut harness = Harness::new(OUTPUT);
    let (client, _) = open(&mut harness, "one");
    harness.show();
    harness.point(50.0, 50.0);
    harness[client].take_key_events();
    harness.start_pick().expect("the pointer is free");
    harness.tap(&[ESCAPE]);
    assert_eq!(harness.take_pick(), Some(None));
    assert_eq!(harness[client].take_key_events(), []);
    assert!(harness[client].pointer().is_some());

    harness.start_pick().expect("the pointer is free");
    click(&mut harness, RIGHT);
    assert_eq!(harness.take_pick(), Some(None));
}

fn load(name: &str, text: &str) -> Config {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.stav"));
    fs::write(&path, text).expect("the directory for tests can be written");
    transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"))
}

#[test]
fn a_preview_names_the_windows_that_rules_would_treat_differently() {
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&load("preview_old", "layout.border = 2"));
    open(&mut harness, "one");
    open(&mut harness, "two");
    let before = harness.known().clone();
    let text = r#"
        layout.border = 5
        rules = [
          { windows = [{ title = "two" }], live = { decorations = client } },
          { windows = [{ title = "one" }], open = { fullscreen = true } },
        ]
    "#;
    let preview = harness.preview(&load("preview_new", text));
    let settings: Vec<_> = preview.settings.iter().map(|it| &*it.setting).collect();
    assert_eq!(settings, ["layout.border", "rules[0]", "rules[1]"]);
    let [window] = &preview.windows[..] else {
        panic!("{:?} is not one window", preview.windows);
    };
    assert_eq!(window.title, "two");
    let [setting] = &window.settings[..] else {
        panic!("{:?} is not one setting", window.settings);
    };
    assert_eq!(setting.setting, "decorations");
    assert_eq!(setting.after.as_deref(), Some("client"));
    harness.settle();
    assert_eq!(*harness.known(), before);
}
