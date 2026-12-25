//! What clients and the user see when windows open, draw and close.

use std::{fs, path::Path, time::Duration};

use transom_config::Config;
use transom_core::{
    Action, FloatCommand, LayoutKind, PinTo, Settings, Switch, WindowState, WorkspaceRef,
};
use transom_test::{ClientId, Configure, Harness, Picture, Sighting, VirtualOutput, Window};

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const BACKGROUND: [u8; 4] = [0, 0, 0, 255];

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 300,
    height: 200,
    scale: 1.0,
    refresh: 60_000,
};

/// Two windows share the output, with a line of two pixels around each.
const HALVES: &str = "layout { usual = tile, border = 2, gaps { inner = 0, outer = 0 }, \
                      tile { share = 0.5 } }";

fn opaque([r, g, b]: [u8; 3]) -> [u8; 4] {
    [r, g, b, 255]
}

/// Uses a configuration that is written like the one of a user. `name` tells
/// its file from those of other tests.
fn configured(name: &str, text: &str) -> Harness {
    let mut harness = Harness::new(OUTPUT);
    configure(&mut harness, name, text);
    harness
}

fn configure(harness: &mut Harness, name: &str, text: &str) {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}.stav"));
    fs::write(&path, text).expect("the directory for tests can be written");
    let config = transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"));
    harness.configure(&config);
}

/// Every window fills the output, and the last one lies above the others.
fn plain(scale: f64) -> Harness {
    let mut harness = Harness::new(VirtualOutput { scale, ..OUTPUT });
    harness.configure(&Config {
        settings: Settings {
            layout: LayoutKind::Monocle,
            ..Settings::default()
        },
        border: 0,
        ..Config::default()
    });
    harness
}

/// Draws what the last configure asked for.
fn fill(harness: &mut Harness, client: ClientId, window: Window, color: [u8; 3]) {
    let size = last(harness, client, window);
    harness[client].acknowledge(window);
    harness[client].draw(window, size.width, size.height, color);
    harness.settle();
}

fn open_and_fill(harness: &mut Harness, client: ClientId, color: [u8; 3]) -> Window {
    let window = harness[client].open_window();
    fill(harness, client, window, color);
    window
}

/// Opens a window that names its application before its first commit.
fn open_as(harness: &mut Harness, client: ClientId, app_id: &str) -> Window {
    let window = harness[client].create_window();
    harness[client].set_app_id(window, app_id);
    harness[client].commit(window);
    fill(harness, client, window, RED);
    window
}

fn last(harness: &mut Harness, client: ClientId, window: Window) -> Configure {
    harness.settle();
    let configure = harness[client].configure(window);
    configure.expect("the window is configured")
}

fn size(configure: Configure) -> (i32, i32) {
    (configure.width, configure.height)
}

/// The smallest rectangle that holds all pixels of a color, as its first and
/// last column and its first and last row.
fn area(picture: &Picture, color: [u8; 3]) -> Option<[usize; 4]> {
    let mut area = None;
    for y in 0..200 {
        for x in 0..300 {
            if picture.pixel(x, y) == opaque(color) {
                let [left, right, top, bottom] = area.unwrap_or([x, x, y, y]);
                area = Some([left.min(x), right.max(x), top.min(y), bottom.max(y)]);
            }
        }
    }
    area
}

#[test]
fn a_window_fills_the_output_with_its_color() {
    for scale in [1.0, 2.0] {
        let mut harness = plain(scale);
        let client = harness.connect();
        open_and_fill(&mut harness, client, RED);
        assert_eq!(area(&harness.picture(), RED), Some([0, 299, 0, 199]));
    }
}

#[test]
fn a_client_that_never_acknowledges_does_not_block_others() {
    let mut harness = plain(1.0);
    let stubborn = harness.connect();
    let polite = harness.connect();
    let ignored = harness[stubborn].open_window();
    last(&mut harness, stubborn, ignored);

    let window = open_and_fill(&mut harness, polite, BLUE);
    harness.advance(Duration::from_secs(1));

    assert_eq!(harness.picture().pixel(150, 100), opaque(BLUE));
    assert_eq!(harness[polite].frames(window).len(), 1);
}

#[test]
fn closing_a_window_reveals_the_one_below() {
    let mut harness = plain(1.0);
    let client = harness.connect();
    open_and_fill(&mut harness, client, RED);
    let top = open_and_fill(&mut harness, client, BLUE);
    assert_eq!(harness.picture().pixel(150, 100), opaque(BLUE));

    harness[client].close(top);

    assert_eq!(harness.picture().pixel(150, 100), opaque(RED));
}

#[test]
fn a_window_is_configured_once_before_it_appears() {
    let rule = r#"rules = [{ windows = [{ app_id = "^dialog$" }], open = { floating = true, width = px(104), height = px(54) } }]"#;
    let mut harness = configured("configured_once", &format!("{HALVES}\n{rule}"));
    let client = harness.connect();
    for (app_id, expected) in [("editor", (296, 196)), ("dialog", (100, 50))] {
        let window = open_as(&mut harness, client, app_id);
        harness.show();
        let configures = harness[client].configures(window);
        assert_eq!(configures.len(), 1, "{app_id}: {configures:?}");
        assert_eq!(size(configures[0]), expected, "{app_id}");
        assert!(configures[0].is_active, "{app_id}");
    }
}

#[test]
fn windows_share_an_output_and_only_one_looks_active() {
    let mut harness = configured("share", HALVES);
    let client = harness.connect();
    let first = open_and_fill(&mut harness, client, RED);
    let second = open_and_fill(&mut harness, client, BLUE);
    fill(&mut harness, client, first, RED);

    let picture = harness.picture();
    assert_eq!(area(&picture, RED), Some([2, 147, 2, 197]));
    assert_eq!(area(&picture, BLUE), Some([152, 297, 2, 197]));
    let active = [first, second].map(|window| last(&mut harness, client, window).is_active);
    assert_eq!(active, [false, true]);
    let borders = [picture.pixel(0, 100), picture.pixel(299, 100)];
    assert_ne!(borders[0], borders[1]);
    assert!(!borders.contains(&BACKGROUND));
}

#[test]
fn a_window_that_is_not_visible_yet_changes_nothing_for_others() {
    let mut harness = configured("not_yet", HALVES);
    let client = harness.connect();
    let first = open_and_fill(&mut harness, client, RED);
    let before = harness[client].configures(first).len();

    let second = harness[client].open_window();
    assert_eq!(size(last(&mut harness, client, second)), (146, 196));
    harness.show();

    assert_eq!(harness[client].configures(first).len(), before);
    assert_eq!(area(&harness.picture(), RED), Some([2, 297, 2, 197]));
}

#[test]
fn a_window_opens_again_after_it_was_unmapped() {
    let mut harness = configured("again", HALVES);
    let client = harness.connect();
    let first = open_and_fill(&mut harness, client, RED);
    let second = open_and_fill(&mut harness, client, BLUE);

    harness[client].unmap(second);
    fill(&mut harness, client, first, RED);
    let picture = harness.picture();
    assert_eq!(area(&picture, RED), Some([2, 297, 2, 197]));
    assert_eq!(area(&picture, BLUE), None);

    harness[client].commit(second);
    fill(&mut harness, client, second, BLUE);
    assert_eq!(area(&harness.picture(), BLUE), Some([152, 297, 2, 197]));
}

#[test]
fn a_window_forgets_its_rules_when_it_is_unmapped() {
    let rule = r#"rules = [{ windows = [{ app_id = "^dialog$" }], open = { floating = true, width = px(104), height = px(54) } }]"#;
    let mut harness = configured("forgets", &format!("{HALVES}\n{rule}"));
    let client = harness.connect();
    let window = open_as(&mut harness, client, "dialog");
    harness[client].unmap(window);
    harness[client].commit(window);
    assert_eq!(size(last(&mut harness, client, window)), (296, 196));
}

const LATE: &str = r#"rules = [{ windows = [{ title = "7$" }], open = { floating = true, width = px(104), height = px(54) } }]"#;

#[test]
fn a_late_name_still_brings_a_window_to_its_place() {
    let mut harness = configured("late_name", &format!("{HALVES}\n{LATE}"));
    let client = harness.connect();
    let window = open_and_fill(&mut harness, client, RED);
    harness[client].set_title(window, "7");
    assert_eq!(size(last(&mut harness, client, window)), (100, 50));
}

#[test]
fn a_title_that_keeps_changing_moves_a_window_once() {
    let mut harness = configured("busy_title", &format!("{HALVES}\n{LATE}"));
    let client = harness.connect();
    let window = open_and_fill(&mut harness, client, RED);
    let before = harness[client].configures(window).len();
    for title in 0..60 {
        harness[client].set_title(window, &title.to_string());
        harness.settle();
    }
    assert_eq!(harness[client].configures(window).len(), before + 1);
}

#[test]
fn a_new_title_does_not_move_a_window_that_the_user_placed() {
    let mut harness = configured("placed_by_user", &format!("{HALVES}\n{LATE}"));
    let client = harness.connect();
    let window = open_and_fill(&mut harness, client, RED);
    harness.act(Action::SetState {
        window: None,
        state: WindowState::Maximized,
        switch: Switch::On,
    });
    let before = last(&mut harness, client, window);
    harness[client].set_title(window, "7");
    assert_eq!(last(&mut harness, client, window), before);
}

#[test]
fn a_parent_that_comes_late_keeps_its_dialog_above() {
    let mut harness = configured("late_parent", HALVES);
    let client = harness.connect();
    let dialog = harness[client].create_window();
    harness[client].set_limits(dialog, (80, 40), (80, 40));
    harness[client].commit(dialog);
    last(&mut harness, client, dialog);
    harness[client].acknowledge(dialog);
    harness[client].draw(dialog, 80, 40, BLUE);
    let parent = open_and_fill(&mut harness, client, RED);
    harness.act(Action::Float {
        window: None,
        command: FloatCommand::Set(Switch::On),
    });
    let covered = area(&harness.picture(), BLUE);

    harness[client].set_parent(dialog, Some(parent));
    harness[client].commit(dialog);
    harness.settle();

    let shown = area(&harness.picture(), BLUE).expect("the dialog is visible");
    assert_eq!((shown[1] - shown[0], shown[3] - shown[2]), (79, 39));
    assert_ne!(covered, Some(shown));
}

#[test]
fn a_window_that_takes_less_than_it_was_given_stays_at_the_top_left() {
    let mut harness = configured("takes_less", HALVES);
    let client = harness.connect();
    let window = harness[client].open_window();
    last(&mut harness, client, window);
    harness[client].acknowledge(window);
    harness[client].draw(window, 100, 50, RED);
    assert_eq!(area(&harness.picture(), RED), Some([2, 101, 2, 51]));
}

#[test]
fn the_shadow_of_a_window_lies_outside_of_its_place() {
    let mut harness = configured("shadow", HALVES);
    let client = harness.connect();
    let window = harness[client].open_window();
    let asked = last(&mut harness, client, window);
    harness[client].acknowledge(window);
    harness[client].set_geometry(window, (10, 10), size(asked));
    harness[client].draw(window, asked.width + 20, asked.height + 20, BLUE);
    harness[client].paint(window, (10, 10), size(asked), RED);
    assert_eq!(area(&harness.picture(), RED), Some([2, 297, 2, 197]));
    assert_eq!(harness[client].configures(window).len(), 1);
}

#[test]
fn a_client_can_maximize_and_fill_the_screen() {
    let mut harness = configured("states", "layout.gaps.outer = 10");
    let client = harness.connect();
    let window = open_and_fill(&mut harness, client, RED);
    let before = last(&mut harness, client, window);

    harness[client].maximize(window, true);
    let maximized = last(&mut harness, client, window);
    assert!(maximized.is_maximized);
    assert_eq!(size(maximized), (300, 200));
    harness[client].fullscreen(window, true);
    let fullscreen = last(&mut harness, client, window);
    assert!(fullscreen.is_fullscreen);
    assert_eq!(size(fullscreen), (300, 200));
    fill(&mut harness, client, window, RED);
    assert_eq!(area(&harness.picture(), RED), Some([0, 299, 0, 199]));

    harness[client].fullscreen(window, false);
    harness[client].maximize(window, false);
    let after = last(&mut harness, client, window);
    assert_eq!(size(after), size(before));
    assert!(!after.is_maximized && !after.is_fullscreen);
}

#[test]
fn a_request_that_changes_nothing_is_still_answered() {
    let mut harness = configured("answered", HALVES);
    let client = harness.connect();
    let window = open_and_fill(&mut harness, client, RED);
    let before = harness[client].configures(window).len();
    harness[client].maximize(window, false);
    harness.settle();
    assert_eq!(harness[client].configures(window).len(), before + 1);
}

#[test]
fn only_what_works_is_offered_to_windows() {
    const MAXIMIZE: u32 = 2;
    const FULLSCREEN: u32 = 3;
    let mut harness = Harness::new(OUTPUT);
    let client = harness.connect();
    let window = harness[client].open_window();
    harness.settle();
    let offered = harness[client].capabilities(window);
    assert_eq!(offered, [MAXIMIZE, FULLSCREEN]);
}

#[test]
fn tiled_windows_know_that_their_edges_touch_others() {
    let rule = r#"rules = [{ windows = [{ app_id = "^square$" }], live = { tiled_edges = true } }, { windows = [{ app_id = "^(square|round)$" }], open = { floating = true } }]"#;
    let mut harness = configured("edges", &format!("{HALVES}\n{rule}"));
    let client = harness.connect();
    for (app_id, expected) in [("tiled", true), ("round", false), ("square", true)] {
        let window = harness[client].create_window();
        harness[client].set_app_id(window, app_id);
        harness[client].commit(window);
        let configure = last(&mut harness, client, window);
        assert_eq!(configure.has_tiled_edges, expected, "{app_id}");
    }
}

#[test]
fn a_program_draws_no_title_bar_unless_a_rule_wants_it() {
    let rule = r#"rules = [{ windows = [{ app_id = "^own$" }], live = { decorations = client } }]"#;
    let mut harness = configured("title_bars", &format!("{HALVES}\n{rule}"));
    let client = harness.connect();
    for (app_id, expected) in [("own", true), ("other", false)] {
        let window = harness[client].create_window();
        harness[client].set_app_id(window, app_id);
        harness[client].ask_for_edges(window, Some(!expected));
        harness[client].commit(window);
        let first = last(&mut harness, client, window);
        assert_eq!(first.draws_edges, Some(expected), "{app_id}");
        fill(&mut harness, client, window, RED);

        for wants_to in [Some(expected), None] {
            let before = harness[client].configures(window).len();
            harness[client].ask_for_edges(window, wants_to);
            let answer = last(&mut harness, client, window);
            assert_eq!(answer.draws_edges, Some(expected), "{app_id}");
            assert_eq!(harness[client].configures(window).len(), before + 1);
        }
    }
}

#[test]
fn a_program_that_asks_again_who_draws_the_title_bar_gets_an_answer() {
    let mut harness = configured("same_title_bar", HALVES);
    let client = harness.connect();
    let window = open_and_fill(&mut harness, client, RED);
    for _ in 0..2 {
        let before = harness[client].configures(window).len();
        harness[client].ask_for_edges(window, Some(false));
        let answer = last(&mut harness, client, window);
        assert_eq!(answer.draws_edges, Some(false));
        assert_eq!(harness[client].configures(window).len(), before + 1);
    }
}

#[test]
fn a_program_can_ask_for_the_title_bar_of_an_open_window() {
    let rule = "rules = [{ when = { floating = true }, live = { decorations = client } }]";
    let mut harness = configured("late_title_bar", &format!("{HALVES}\n{rule}"));
    let client = harness.connect();
    let window = open_and_fill(&mut harness, client, RED);
    assert_eq!(last(&mut harness, client, window).draws_edges, None);
    harness[client].ask_for_edges(window, None);
    let answer = last(&mut harness, client, window);
    assert_eq!(answer.draws_edges, Some(false));
    harness.act(Action::Float {
        window: None,
        command: FloatCommand::Set(Switch::On),
    });
    let answer = last(&mut harness, client, window);
    assert_eq!(answer.draws_edges, Some(true));

    harness[client].forget_edges(window);
    harness[client].ask_for_edges(window, None);
    let answer = last(&mut harness, client, window);
    assert_eq!(answer.draws_edges, Some(true));
}

#[test]
fn a_client_that_knows_no_tiled_edges_still_gets_its_size() {
    let mut harness = configured("old_client", HALVES);
    let client = harness.connect_old(1);
    let window = open_and_fill(&mut harness, client, RED);
    let configure = last(&mut harness, client, window);
    assert!(!configure.has_tiled_edges);
    assert_eq!(size(configure), (296, 196));
    assert_eq!(area(&harness.picture(), RED), Some([2, 297, 2, 197]));
}

#[test]
fn a_window_of_another_workspace_is_not_active() {
    let mut harness = configured("elsewhere", HALVES);
    let client = harness.connect();
    let window = open_and_fill(&mut harness, client, RED);
    harness.act(Action::ShowWorkspace(WorkspaceRef::Number(2)));
    assert!(!last(&mut harness, client, window).is_active);
    assert_eq!(area(&harness.picture(), RED), None);
}

#[test]
fn a_client_that_does_not_answer_can_be_ended() {
    let mut harness = configured("stuck", HALVES);
    let client = harness.connect();
    let window = open_and_fill(&mut harness, client, RED);
    let border = harness.picture().pixel(0, 100);
    harness[client].freeze();

    harness.act(Action::CloseWindow(None));
    assert!(harness[client].is_asked_to_close(window));
    harness.advance(Duration::from_secs(10));
    assert_ne!(harness.picture().pixel(0, 100), border);
    assert!(!harness[client].is_lost());

    harness.act(Action::CloseWindow(None));
    assert!(harness[client].is_lost());
    assert_eq!(area(&harness.picture(), RED), None);
}

#[test]
fn a_client_that_ends_itself_with_a_bind_leaves_cleanly() {
    let text = format!("{HALVES}\nbinds.\"Mod+A\" = close_window");
    let mut harness = configured("itself", &text);
    let client = harness.connect();
    open_and_fill(&mut harness, client, RED);
    let keyboard = harness[client].add_keyboard();
    let keymap = harness[client].keymap().0.to_owned();
    harness[client].send_keymap(keyboard, &keymap, None);
    harness[client].freeze();
    for _ in 0..2 {
        for (code, is_pressed) in [(125, true), (30, true), (30, false), (125, false)] {
            harness[client].send_key(keyboard, code, is_pressed);
        }
        harness.settle();
        harness.advance(Duration::from_secs(10));
    }
    assert!(harness[client].is_lost());
    assert_eq!(area(&harness.picture(), RED), None);
    let other = harness.connect();
    open_and_fill(&mut harness, other, RED);
}

#[test]
fn a_client_that_answers_is_only_asked_to_close() {
    let mut harness = configured("asked", HALVES);
    let client = harness.connect();
    open_and_fill(&mut harness, client, RED);
    let before = harness.picture();
    for _ in 0..3 {
        harness.act(Action::CloseWindow(None));
        harness.advance(Duration::from_secs(10));
    }
    assert!(harness.picture() == before);
}

#[test]
fn a_pinned_window_keeps_the_focus_and_draws_on_every_workspace() {
    let mut harness = configured("pinned", HALVES);
    let client = harness.connect();
    let window = open_and_fill(&mut harness, client, RED);
    harness.act(Action::Pin {
        window: None,
        to: Some(PinTo::Output),
    });
    fill(&mut harness, client, window, RED);
    harness.act(Action::ShowWorkspace(WorkspaceRef::Number(2)));
    harness.act(Action::FocusOtherLayer);

    assert!(last(&mut harness, client, window).is_active);
    harness.show();
    let frames = harness[client].frames(window).len();
    fill(&mut harness, client, window, BLUE);
    assert_ne!(area(&harness.picture(), BLUE), None);
    assert_eq!(harness[client].frames(window).len(), frames + 1);
}

/// Lets a client draw a hundred pictures into a floating window, and returns
/// what it noticed: the configures, how often it was asked to draw, and how
/// many of its pictures were seen.
fn play(name: &str, switches: bool) -> (usize, usize, usize) {
    let mut harness = configured(name, "layout.usual = floating\nlayout.border = 4");
    for number in [2, 3] {
        harness.act(Action::ShowWorkspace(WorkspaceRef::Number(number)));
        let other = harness.connect();
        let window = harness[other].open_window();
        harness.settle();
        harness[other].acknowledge(window);
        harness[other].draw(window, 250, 150, BLUE);
        harness.settle();
    }
    let client = harness.connect();
    let window = harness[client].open_window();
    harness.settle();
    harness[client].acknowledge(window);
    harness[client].draw(window, 80, 60, RED);
    harness.settle();
    harness.act(Action::TogglePin {
        window: None,
        to: PinTo::Output,
    });
    harness.show();
    let place = area(&harness.picture(), RED);
    let before = harness[client].configures(window).len();
    let frames = harness[client].frames(window).len();
    for frame in 0..100_u8 {
        if switches {
            let number = 1 + u32::from(frame % 3);
            harness.act(Action::ShowWorkspace(WorkspaceRef::Number(number)));
        }
        let color = [255, frame, 0];
        harness[client].draw(window, 80, 60, color);
        harness.settle();
        harness.show();
        assert_eq!(area(&harness.picture(), color), place, "{frame}");
    }
    let client = &harness[client];
    let seen = client.sightings(window).iter().flatten();
    let seen = seen.filter(|sighting| matches!(sighting, Sighting::Seen { .. }));
    (
        client.configures(window).len() - before,
        client.frames(window).len() - frames,
        seen.count(),
    )
}

#[test]
fn a_pinned_window_does_not_notice_that_the_workspace_changes() {
    let quiet = play("pin-quiet", false);
    let busy = play("pin-busy", true);
    assert_eq!(busy, quiet);
    assert!(quiet.1 >= 99);
}

#[test]
fn a_pinned_window_has_a_border_of_its_own_color() {
    let mut harness = configured("pin-border", HALVES);
    let client = harness.connect();
    open_and_fill(&mut harness, client, RED);
    let mut borders = Vec::new();
    for _ in 0..3 {
        harness.show();
        borders.push(harness.picture().pixel(150, 0));
        harness.act(Action::TogglePin {
            window: None,
            to: PinTo::Output,
        });
        harness.settle();
    }
    assert_ne!(borders[0], borders[1]);
    assert_eq!(borders[0], borders[2]);
}
