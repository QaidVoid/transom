//! What other programs can know and do.

use arbtest::arbitrary::{Result, Unstructured};
use transom_ipc::{Action, OtherWindow, Step, Switch, WorkspaceRef};
use transom_test::{ClientId, Harness, VirtualOutput, Window, any};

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
