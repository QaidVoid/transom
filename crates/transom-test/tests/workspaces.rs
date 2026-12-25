//! Fixed workspaces start their programs and keep the windows of those.

use std::{fs, path::Path};

use transom_config::{Config, Start};
use transom_core::{Action, Switch, WindowState, WorkspaceRef};
use transom_test::{ClientId, Harness, Place, VirtualOutput, Window};

const A: u32 = 30;
const LEFT: u32 = 0x110;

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
scratch_workspace music { startup = ["player"] }
program player { command = ["player"] }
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

fn toggle_music(harness: &mut Harness) {
    harness.act(Action::ShowScratchWorkspace {
        name: "music".into(),
        switch: Switch::Toggle,
    });
    harness.show();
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
    let more = "workspace files { number = 5, startup = [\"mail\"] }\n";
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
    let browser = harness.connect_for("web");
    let window = open(&mut harness, browser);
    let focus = harness[browser].keyboard_focus();
    assert_eq!(focus, Some(Place::Main(window)));
}

#[test]
fn a_program_opens_on_its_workspace_after_the_user_went_away() {
    let mut harness = start("away");
    show(&mut harness, 2);
    let browser = harness.connect_for("web");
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
    let browser = harness.connect_for("web");
    let window = open(&mut harness, browser);
    harness[browser].activate(window, &token);
    harness.settle();
    assert_eq!(numbers(&harness), (1, vec![1, 2]));
}

#[test]
fn a_program_that_the_user_works_with_opens_windows_where_the_user_is() {
    let mut harness = start("works");
    show(&mut harness, 2);
    let browser = harness.connect_for("web");
    let window = open(&mut harness, browser);
    let focus = harness[browser].keyboard_focus();
    assert_eq!(focus, Some(Place::Main(window)));
    harness.press(A);
    harness.release(A);
    show(&mut harness, 1);
    open(&mut harness, browser);
    assert_eq!(numbers(&harness), (1, vec![2, 1]));
}

#[test]
fn a_scratch_workspace_starts_its_programs_once_and_gets_their_windows() {
    let mut harness = start("scratch");
    harness.take_starts();
    for expected in [programs(&["player"]), Vec::new()] {
        toggle_music(&mut harness);
        assert_eq!(harness.take_starts(), expected);
        toggle_music(&mut harness);
    }
    let editor = harness.connect();
    let below = open(&mut harness, editor);
    let player = harness.connect_for("music");
    let above = open(&mut harness, player);
    assert_eq!(harness[editor].keyboard_focus(), Some(Place::Main(below)));
    toggle_music(&mut harness);
    assert_eq!(harness[player].keyboard_focus(), Some(Place::Main(above)));
    assert!(harness[player].configure(above).unwrap().is_active);
}

#[test]
fn a_scratch_workspace_darkens_what_it_covers_until_a_window_below_is_clicked() {
    let settings = "layout { usual = tile, border = 0, gaps { inner = 0, outer = 0 } }\n\
                    scratch_workspace music { layout = floating }\n\
                    layout.floating.place = center\n";
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&load("covers", settings));
    let output = harness.first_output();
    let editor = harness.connect();
    let below = harness[editor].open_window();
    harness.settle();
    harness.act(Action::SetState {
        window: None,
        state: WindowState::Fullscreen,
        switch: Switch::On,
    });
    harness.settle();
    harness[editor].acknowledge(below);
    harness[editor].draw(below, 200, 120, [200, 100, 0]);
    let bright = [200, 100, 0, 255];
    let dark = [100, 50, 0, 255];
    let seen = |harness: &mut Harness| {
        let picture = harness.picture();
        assert_eq!(picture, harness.full_redraw(output));
        [picture.pixel(180, 100), picture.pixel(100, 60)]
    };
    assert_eq!(seen(&mut harness), [bright, bright]);
    toggle_music(&mut harness);
    assert_eq!(seen(&mut harness), [dark, dark]);
    let known = harness.known().workspaces.iter();
    let known = known.map(|it| (it.is_scratch, it.is_shown, it.is_focused));
    let known: Vec<_> = known.filter(|(_, is_shown, _)| *is_shown).collect();
    assert_eq!(known, [(false, true, false), (true, true, true)]);
    let told = harness[editor].configures(below).len();

    let player = harness.connect();
    let above = harness[player].open_window();
    harness.settle();
    harness[player].acknowledge(above);
    harness[player].draw(above, 60, 40, [0, 0, 255]);
    harness.settle();
    assert_eq!(seen(&mut harness), [dark, [0, 0, 255, 255]]);
    assert_eq!(harness[player].keyboard_focus(), Some(Place::Main(above)));

    harness.point(5.0, 5.0);
    harness.press_button(LEFT);
    harness.release_button(LEFT);
    assert_eq!(seen(&mut harness), [bright, bright]);
    assert_eq!(harness[editor].keyboard_focus(), Some(Place::Main(below)));
    let sizes = harness[editor].configures(below)[told..].iter();
    assert!(
        sizes
            .map(|it| (it.width, it.height))
            .all(|it| it == (200, 120))
    );
}
