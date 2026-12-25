//! Fixed workspaces start their programs and keep the windows of those.

use std::{fs, path::Path};

use transom_config::{Config, Start};
use transom_core::{Action, WorkspaceRef};
use transom_test::{ClientId, Harness, Place, VirtualOutput, Window};

const A: u32 = 30;

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 200,
    height: 120,
    scale: 1.0,
    refresh: 60_000,
};

const SETTINGS: &str = r#"
workspace code { number = 1, startup = ["editor"] }
workspace web { number = 2, startup = ["browser", "mail"] }
workspace chat { number = 3 }
program editor { command = ["editor"] }
program browser { command = ["browser"] }
program mail { command = ["mail"] }
"#;

fn load(name: &str, settings: &str) -> Config {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("workspaces-{name}.stav"));
    fs::write(&path, settings).expect("the directory for tests can be written");
    transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"))
}

fn start(name: &str) -> Harness {
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&load(name, SETTINGS));
    harness.settle();
    harness
}

fn show(harness: &mut Harness, number: u32) {
    harness.act(Action::ShowWorkspace(WorkspaceRef::Number(number)));
    harness.settle();
}

fn open(harness: &mut Harness, client: ClientId) -> Window {
    let window = harness[client].open_window();
    harness.settle();
    harness[client].acknowledge(window);
    harness[client].draw(window, 100, 100, [255, 0, 0]);
    harness.settle();
    window
}

/// The number of the workspace that has the focus, and those of the windows.
fn numbers(harness: &Harness) -> (u32, Vec<u32>) {
    let state = harness.known();
    let mut workspaces = state.workspaces.iter();
    let current = workspaces.find(|workspace| workspace.is_focused);
    let windows = state.windows.iter().map(|window| {
        let mut workspaces = state.workspaces.iter();
        let home = workspaces.find(|workspace| workspace.id == window.workspace);
        home.expect("it exists").number
    });
    (current.expect("one has it").number, windows.collect())
}

fn programs(names: &[&str]) -> Vec<Start> {
    let names = names.iter().map(|name| (*name).to_owned());
    names.map(Start::Program).collect()
}

#[test]
fn a_workspace_starts_its_programs_when_it_is_shown_for_the_first_time() {
    let mut harness = start("first");
    assert_eq!(harness.take_starts(), programs(&["editor"]));
    show(&mut harness, 3);
    assert_eq!(harness.take_starts(), []);
    for expected in [programs(&["browser", "mail"]), Vec::new()] {
        show(&mut harness, 2);
        assert_eq!(harness.take_starts(), expected);
        show(&mut harness, 1);
        assert_eq!(harness.take_starts(), []);
    }
}

#[test]
fn a_reload_starts_nothing_for_a_workspace_that_was_used() {
    let mut harness = start("reload");
    show(&mut harness, 3);
    harness.take_starts();
    let settings = SETTINGS.replace("number = 3", "number = 3, startup = [\"mail\"]");
    harness.configure(&load("reload", &settings));
    harness.settle();
    show(&mut harness, 1);
    show(&mut harness, 3);
    assert_eq!(harness.take_starts(), []);
}

#[test]
fn a_workspace_that_becomes_fixed_starts_its_programs_when_it_is_shown_next() {
    let mut harness = start("becomes");
    show(&mut harness, 5);
    show(&mut harness, 1);
    harness.take_starts();
    let more = "workspace music { number = 5, startup = [\"mail\"] }\n";
    harness.configure(&load("becomes", &format!("{SETTINGS}{more}")));
    harness.settle();
    assert_eq!(harness.take_starts(), []);
    show(&mut harness, 5);
    assert_eq!(harness.take_starts(), programs(&["mail"]));
}

#[test]
fn a_program_gets_the_focus_when_the_user_waits_on_its_workspace() {
    let mut harness = start("waits");
    show(&mut harness, 2);
    let first = harness.connect();
    open(&mut harness, first);
    let browser = harness.connect_for(2);
    let window = open(&mut harness, browser);
    let focus = harness[browser].keyboard_focus();
    assert_eq!(focus, Some(Place::Main(window)));
}

#[test]
fn a_program_opens_on_its_workspace_after_the_user_went_away() {
    let mut harness = start("away");
    show(&mut harness, 2);
    let browser = harness.connect_for(2);
    show(&mut harness, 1);
    open(&mut harness, browser);
    open(&mut harness, browser);
    assert_eq!(numbers(&harness), (1, vec![2, 2]));
    show(&mut harness, 2);
    assert!(harness[browser].keyboard_focus().is_some());
}

#[test]
fn a_program_that_asks_for_the_focus_does_not_bring_the_user_to_its_workspace() {
    let mut harness = start("asks");
    let terminal = harness.connect();
    open(&mut harness, terminal);
    harness.press(A);
    harness.release(A);
    let press = harness[terminal].last_press();
    harness[terminal].ask_for_token(press);
    harness.settle();
    let token = harness[terminal].take_token().expect("a token arrives");
    let browser = harness.connect_for(2);
    let window = open(&mut harness, browser);
    harness[browser].activate(window, &token);
    harness.settle();
    assert_eq!(numbers(&harness), (1, vec![1, 2]));
}

#[test]
fn a_program_that_the_user_works_with_opens_windows_where_the_user_is() {
    let mut harness = start("works");
    show(&mut harness, 2);
    let browser = harness.connect_for(2);
    let window = open(&mut harness, browser);
    let focus = harness[browser].keyboard_focus();
    assert_eq!(focus, Some(Place::Main(window)));
    harness.press(A);
    harness.release(A);
    show(&mut harness, 1);
    open(&mut harness, browser);
    assert_eq!(numbers(&harness), (1, vec![2, 1]));
}
