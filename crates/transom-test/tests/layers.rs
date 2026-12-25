//! Panels, launchers and wallpapers.

use std::{fs, path::Path, time::Duration};

use arbtest::arbitrary::{Result, Unstructured};
use transom_config::Config;
use transom_core::{Action, Switch, WindowState};
use transom_test::{
    Anchor, ClientId, ConstraintAdjustment, Edges, Gravity, Harness, KeyboardInteractivity, Layer,
    Panel, PanelWish, Place, Position, VirtualOutput, Window,
};

const LEFT: u32 = 0x110;
const A: u32 = 30;

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255, 255, 255];
const BLACK: [u8; 3] = [0, 0, 0];

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 100,
    height: 60,
    scale: 1.0,
    refresh: 100_000,
};

/// A panel along the upper edge that is ten pixels high.
const BAR: PanelWish = PanelWish {
    layer: Layer::Top,
    size: (0, 10),
    edges: Edges::Top.union(Edges::Left).union(Edges::Right),
    zone: 10,
    zone_edge: None,
    margins: [0; 4],
    keyboard: KeyboardInteractivity::None,
};

/// Something in the middle of the output that covers the windows there.
const LAUNCHER: PanelWish = PanelWish {
    size: (20, 20),
    edges: Edges::empty(),
    zone: 0,
    keyboard: KeyboardInteractivity::Exclusive,
    ..BAR
};

const WALLPAPER: PanelWish = PanelWish {
    layer: Layer::Background,
    size: (0, 0),
    edges: Edges::all(),
    zone: -1,
    ..BAR
};

fn millis(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

/// Windows share the output and have no line around them.
fn harness(name: &str) -> Harness {
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&config(name));
    harness
}

fn config(name: &str) -> Config {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("layers-{name}.stav"));
    let text = "layout { usual = tile, border = 0, gaps { inner = 0, outer = 0 }, \
                tile { share = 0.5 } }\n";
    fs::write(&path, text).expect("the directory for tests can be written");
    transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"))
}

/// Opens a window of a client of its own, with the size that it is given.
fn open_window(harness: &mut Harness, color: [u8; 3]) -> (ClientId, Window) {
    let client = harness.connect();
    let window = harness[client].open_window();
    harness.settle();
    fill(harness, (client, window), color);
    (client, window)
}

fn fill(harness: &mut Harness, (client, window): (ClientId, Window), color: [u8; 3]) {
    let size = harness[client].configure(window).expect("it is configured");
    let size = match (size.width, size.height) {
        (0, 0) => (30, 30),
        size => size,
    };
    harness[client].acknowledge(window);
    harness[client].draw(window, size.0, size.1, color);
    harness.settle();
}

/// Opens a panel of a client of its own.
fn open_panel(harness: &mut Harness, wish: PanelWish, color: [u8; 3]) -> (ClientId, Panel) {
    let client = harness.connect();
    let panel = harness[client].open_panel(None, wish);
    harness.settle();
    harness[client].draw_panel(panel, color);
    harness.show();
    (client, panel)
}

fn change(harness: &mut Harness, (client, panel): (ClientId, Panel), wish: PanelWish) {
    harness[client].change_panel(panel, wish);
    harness.settle();
}

fn color(harness: &mut Harness, x: usize, y: usize) -> [u8; 3] {
    let [r, g, b, _] = harness.picture().pixel(x, y);
    [r, g, b]
}

fn size(harness: &Harness, (client, window): (ClientId, Window)) -> (i32, i32) {
    let size = harness[client].configure(window).expect("it is configured");
    (size.width, size.height)
}

fn click(harness: &mut Harness, x: f64, y: f64) {
    harness.point(x, y);
    harness.press_button(LEFT);
    harness.release_button(LEFT);
}

fn fullscreen(harness: &mut Harness, window: (ClientId, Window), is_on: bool) {
    harness[window.0].fullscreen(window.1, is_on);
    harness.settle();
    fill(harness, window, RED);
    harness.show();
}

#[test]
fn windows_leave_space_for_a_panel_until_it_is_gone() {
    let mut harness = harness("space");
    let window = open_window(&mut harness, RED);
    let panel = open_panel(&mut harness, BAR, GREEN);
    assert_eq!(size(&harness, window), (100, 50));
    fill(&mut harness, window, RED);
    assert_eq!(color(&mut harness, 50, 9), GREEN);
    assert_eq!(color(&mut harness, 50, 10), RED);
    assert_eq!(color(&mut harness, 50, 59), RED);

    let before = harness[panel.0].panel_sizes(panel.1);
    harness[panel.0].hide_panel(panel.1);
    harness.settle();
    assert_eq!(size(&harness, window), (100, 60));
    assert_eq!(harness[panel.0].panel_sizes(panel.1), before);
    change(&mut harness, panel, BAR);
    assert_eq!(harness[panel.0].panel_sizes(panel.1), before + 1);
    assert_eq!(size(&harness, window), (100, 60));
    harness[panel.0].draw_panel(panel.1, GREEN);
    harness.settle();
    assert_eq!(size(&harness, window), (100, 50));

    harness[panel.0].destroy_panel(panel.1);
    harness.settle();
    assert_eq!(size(&harness, window), (100, 60));
}

#[test]
fn windows_are_arranged_once_when_the_space_of_panels_changes() {
    let mut harness = harness("once");
    let window = open_window(&mut harness, RED);
    let (client, first) = open_panel(&mut harness, BAR, GREEN);
    let second = harness[client].open_panel(None, BAR);
    harness.settle();
    harness[client].draw_panel(second, BLUE);
    harness.settle();
    fill(&mut harness, window, RED);
    let count = |harness: &Harness| harness[window.0].configures(window.1).len();
    let before = count(&harness);
    for panel in [first, second] {
        let wish = PanelWish { zone: 15, ..BAR };
        harness[client].change_panel(panel, wish);
    }
    harness.settle();
    assert_eq!(count(&harness), before + 1);
    assert_eq!(size(&harness, window), (100, 30));
}

#[test]
fn a_panel_in_a_corner_takes_space_at_the_edge_that_it_names() {
    let mut harness = harness("corner");
    let window = open_window(&mut harness, RED);
    let corner = PanelWish {
        size: (30, 10),
        edges: Edges::Top | Edges::Left,
        ..BAR
    };
    let panel = open_panel(&mut harness, corner, GREEN);
    assert_eq!(size(&harness, window), (100, 60));
    let named = PanelWish {
        zone: 30,
        zone_edge: Some(Edges::Left),
        ..corner
    };
    change(&mut harness, panel, named);
    assert_eq!(size(&harness, window), (70, 60));
    fill(&mut harness, window, RED);
    assert_eq!(color(&mut harness, 29, 5), GREEN);
    assert_eq!(color(&mut harness, 29, 30), BLACK);
    assert_eq!(color(&mut harness, 30, 30), RED);
}

#[test]
fn an_old_client_can_have_panels() {
    let mut harness = harness("old");
    let window = open_window(&mut harness, RED);
    let client = harness.connect_old(4);
    let panel = harness[client].open_panel(None, BAR);
    harness.settle();
    assert_eq!(harness[client].panel_size(panel), Some((100, 10)));
    harness[client].draw_panel(panel, GREEN);
    harness.settle();
    assert_eq!(size(&harness, window), (100, 50));
}

#[test]
fn a_panel_with_another_size_keeps_to_its_edge() {
    let mut harness = harness("edge");
    let wish = PanelWish {
        edges: Edges::Bottom | Edges::Right,
        size: (20, 10),
        zone: 0,
        margins: [0, 5, 3, 0],
        ..BAR
    };
    let (client, panel) = open_panel(&mut harness, wish, GREEN);
    harness[client].draw_panel_as(panel, (30, 20), GREEN);
    harness.settle();
    assert_eq!(color(&mut harness, 65, 37), GREEN);
    assert_eq!(color(&mut harness, 94, 56), GREEN);
    assert_eq!(color(&mut harness, 64, 37), BLACK);
    assert_eq!(color(&mut harness, 95, 56), BLACK);
    assert_eq!(color(&mut harness, 94, 57), BLACK);
}

#[test]
fn a_panel_that_wants_all_keys_has_them_until_it_closes() {
    let mut harness = harness("exclusive");
    let window = open_window(&mut harness, RED);
    let first = open_panel(&mut harness, LAUNCHER, GREEN);
    let focus = |harness: &Harness, (client, panel): (ClientId, Panel)| {
        harness[client].keyboard_focus() == Some(Place::Panel(panel))
    };
    assert!(focus(&harness, first));
    click(&mut harness, 5.0, 5.0);
    let other = open_window(&mut harness, BLUE);
    harness.tap(&[A]);
    assert!(focus(&harness, first));
    assert_eq!(harness[first.0].take_typed(), "a");
    assert_eq!(harness[window.0].take_typed(), "");

    let overlay = PanelWish {
        layer: Layer::Overlay,
        ..LAUNCHER
    };
    let above = open_panel(&mut harness, overlay, WHITE);
    let second = open_panel(&mut harness, LAUNCHER, GREEN);
    assert!(focus(&harness, above));
    harness[above.0].destroy_panel(above.1);
    harness.settle();
    assert!(focus(&harness, second));
    let modest = PanelWish {
        keyboard: KeyboardInteractivity::None,
        ..LAUNCHER
    };
    change(&mut harness, second, modest);
    assert!(focus(&harness, first));
    harness[first.0].hide_panel(first.1);
    harness.settle();
    let place = Place::Main(other.1);
    assert_eq!(harness[other.0].keyboard_focus(), Some(place));
}

#[test]
fn a_panel_can_get_the_keyboard_with_a_click() {
    let mut harness = harness("demand");
    let window = open_window(&mut harness, RED);
    let has_window =
        |harness: &Harness| harness[window.0].keyboard_focus() == Some(Place::Main(window.1));
    let wish = PanelWish {
        keyboard: KeyboardInteractivity::OnDemand,
        ..BAR
    };
    let (client, panel) = open_panel(&mut harness, wish, GREEN);
    let mute = PanelWish {
        edges: Edges::Bottom,
        size: (100, 10),
        ..BAR
    };
    let _mute = open_panel(&mut harness, mute, WHITE);
    fill(&mut harness, window, RED);
    harness.show();
    let place = Some(Place::Panel(panel));
    assert!(has_window(&harness), "it does not take the keyboard");
    click(&mut harness, 50.0, 5.0);
    assert_eq!(harness[client].keyboard_focus(), place);
    click(&mut harness, 50.0, 30.0);
    assert!(has_window(&harness));
    click(&mut harness, 50.0, 55.0);
    assert!(has_window(&harness), "the other panel wants no keyboard");

    click(&mut harness, 50.0, 5.0);
    let other = open_window(&mut harness, BLUE);
    let place = Place::Main(other.1);
    assert_eq!(harness[other.0].keyboard_focus(), Some(place));
}

#[test]
fn only_the_topmost_layer_is_seen_above_a_fullscreen_window() {
    let mut harness = harness("fullscreen");
    let window = open_window(&mut harness, RED);
    let _wallpaper = open_panel(&mut harness, WALLPAPER, WHITE);
    let bar = open_panel(&mut harness, BAR, GREEN);
    fullscreen(&mut harness, window, true);
    assert_eq!(size(&harness, window), (100, 60));
    assert_eq!(color(&mut harness, 50, 5), RED);
    let hidden = open_panel(&mut harness, LAUNCHER, GREEN);
    assert_eq!(color(&mut harness, 50, 30), RED);
    let place = Place::Main(window.1);
    assert_eq!(harness[window.0].keyboard_focus(), Some(place));
    harness.point(50.0, 5.0);
    let pointer = harness[window.0].pointer();
    assert_eq!(pointer, Some((place, (50.0, 5.0))));

    let overlay = PanelWish {
        layer: Layer::Overlay,
        ..BAR
    };
    change(&mut harness, bar, overlay);
    assert_eq!(color(&mut harness, 80, 5), GREEN);
    harness[hidden.0].destroy_panel(hidden.1);
    fullscreen(&mut harness, window, false);
    assert_eq!(size(&harness, window), (100, 50));
}

#[test]
fn a_panel_that_goes_while_a_window_becomes_fullscreen_leaves_no_gap() {
    let mut harness = harness("both");
    let window = open_window(&mut harness, RED);
    let panel = open_panel(&mut harness, BAR, GREEN);
    fill(&mut harness, window, RED);
    harness[window.0].fullscreen(window.1, true);
    harness[panel.0].destroy_panel(panel.1);
    harness.settle();
    harness.advance(millis(5));
    fill(&mut harness, window, RED);
    assert_eq!(color(&mut harness, 50, 0), RED);
    fullscreen(&mut harness, window, false);
    assert_eq!(size(&harness, window), (100, 60));
    assert_eq!(color(&mut harness, 50, 0), RED);
}

#[test]
fn a_wallpaper_lies_below_windows_and_ignores_panels() {
    let mut harness = harness("wallpaper");
    let (client, wallpaper) = open_panel(&mut harness, WALLPAPER, WHITE);
    let _bar = open_panel(&mut harness, BAR, GREEN);
    assert_eq!(harness[client].panel_size(wallpaper), Some((100, 60)));
    assert_eq!(harness[client].panel_frames(wallpaper), 1);
    assert_eq!(color(&mut harness, 50, 5), GREEN);
    assert_eq!(color(&mut harness, 50, 30), WHITE);
    let _window = open_window(&mut harness, RED);
    assert_eq!(color(&mut harness, 50, 30), RED);
    assert_eq!(color(&mut harness, 50, 5), GREEN);
}

#[test]
fn a_menu_of_a_panel_opens_above_windows_and_closes_with_a_click() {
    let mut harness = harness("menu");
    let window = open_window(&mut harness, RED);
    let (client, panel) = open_panel(&mut harness, BAR, GREEN);
    fill(&mut harness, window, RED);
    harness.show();
    let position = Position {
        size: (20, 20),
        area: ((40, 0), (20, 10)),
        anchor: Anchor::Bottom,
        gravity: Gravity::Bottom,
        adjustments: ConstraintAdjustment::empty(),
        is_reactive: false,
    };
    let open = |harness: &mut Harness| {
        harness.point(50.0, 5.0);
        harness.press_button(LEFT);
        let press = harness[client].last_press();
        let menu = harness[client].open_popup(Place::Panel(panel), position, press);
        harness.settle();
        harness[client].draw_popup(menu, WHITE);
        harness.release_button(LEFT);
        harness.show();
        menu
    };
    let menu = open(&mut harness);
    let place = Some(Place::Popup(menu));
    assert_eq!(color(&mut harness, 42, 28), WHITE);
    assert_eq!(harness[client].keyboard_focus(), place);
    harness.point(50.0, 25.0);
    let pointer = harness[client].pointer();
    assert_eq!(pointer, Some((Place::Popup(menu), (10.0, 15.0))));
    click(&mut harness, 5.0, 50.0);
    assert!(harness[client].is_dismissed(menu));
    let place = Some(Place::Main(window.1));
    assert_eq!(harness[window.0].keyboard_focus(), place);

    let menu = open(&mut harness);
    harness[client].destroy_panel(panel);
    harness.settle();
    assert!(harness[client].is_dismissed(menu));
}

#[test]
fn a_menu_cannot_take_the_keys_from_a_panel_that_wants_them_all() {
    let mut harness = harness("steal");
    let (client, panel) = open_panel(&mut harness, BAR, GREEN);
    let launcher = open_panel(&mut harness, LAUNCHER, BLUE);
    harness.point(50.0, 5.0);
    harness.press_button(LEFT);
    let press = harness[client].last_press();
    let position = Position {
        size: (20, 20),
        area: ((0, 0), (20, 10)),
        anchor: Anchor::Bottom,
        gravity: Gravity::Bottom,
        adjustments: ConstraintAdjustment::empty(),
        is_reactive: false,
    };
    let menu = harness[client].open_popup(Place::Panel(panel), position, press);
    harness.settle();
    assert!(harness[client].is_dismissed(menu));
    let place = Some(Place::Panel(launcher.1));
    assert_eq!(harness[launcher.0].keyboard_focus(), place);
}

#[test]
fn a_panel_belongs_to_its_output_and_closes_with_it() {
    let mut harness = harness("outputs");
    let second = harness.add_output(VirtualOutput {
        position: (100, 0),
        ..OUTPUT
    });
    let client = harness.connect();
    let panel = harness[client].open_panel(Some(1), BAR);
    harness.settle();
    harness[client].draw_panel(panel, GREEN);
    harness.show();
    let [r, g, b, _] = harness.visible(second).pixel(50, 5);
    assert_eq!([r, g, b], GREEN);
    assert_eq!(color(&mut harness, 50, 5), BLACK);
    assert!(!harness[client].is_closed(panel));
    harness.remove_output(second);
    harness.settle();
    assert!(harness[client].is_closed(panel));
    harness[client].draw_panel(panel, WHITE);
    harness.settle();
    assert_eq!(color(&mut harness, 50, 5), BLACK);
}

/// Something that happens in a random order.
fn disorder(input: &mut Unstructured<'_>, config: &Config) -> Result<()> {
    let mut harness = Harness::new(OUTPUT);
    harness.configure(config);
    let clients = [harness.connect(), harness.connect()];
    let mut windows: Vec<(ClientId, Window)> = Vec::new();
    let mut panels: Vec<(ClientId, Panel)> = Vec::new();
    while !input.is_empty() {
        let client = *input.choose(&clients)?;
        let wish = |input: &mut Unstructured<'_>| -> Result<PanelWish> {
            let mut wish = *input.choose(&[BAR, LAUNCHER, WALLPAPER])?;
            let layers = [Layer::Overlay, Layer::Top, Layer::Bottom, Layer::Background];
            wish.layer = *input.choose(&layers)?;
            wish.zone = *input.choose(&[-1, 0, 5, 10, i32::MAX])?;
            wish.margins = [input.int_in_range(-20..=20)?, 0, i32::MIN, i32::MAX];
            wish.keyboard = *input.choose(&[
                KeyboardInteractivity::None,
                KeyboardInteractivity::OnDemand,
                KeyboardInteractivity::Exclusive,
            ])?;
            Ok(wish)
        };
        match input.int_in_range(0..=9_u8)? {
            0 => {
                let window = harness[client].open_window();
                windows.push((client, window));
                harness.settle();
                fill(&mut harness, (client, window), RED);
            }
            1 if !windows.is_empty() => fill(&mut harness, *input.choose(&windows)?, BLUE),
            2 if !windows.is_empty() => {
                let index = input.choose_index(windows.len())?;
                let (client, window) = windows.remove(index);
                harness[client].destroy(window);
            }
            3 => {
                let wish = wish(input)?;
                panels.push((client, harness[client].open_panel(None, wish)));
            }
            4 | 5 if !panels.is_empty() => {
                let (client, panel) = *input.choose(&panels)?;
                if harness[client].panel_size(panel).is_some() {
                    let size = (input.int_in_range(1..=120)?, input.int_in_range(1..=80)?);
                    harness[client].draw_panel_as(panel, size, GREEN);
                }
            }
            6 if !panels.is_empty() => {
                let panel = *input.choose(&panels)?;
                let is_new = harness[panel.0].panel_size(panel.1).is_none();
                if !is_new {
                    let wish = wish(input)?;
                    change(&mut harness, panel, wish);
                }
            }
            7 if !panels.is_empty() => {
                let index = input.choose_index(panels.len())?;
                let (client, panel) = panels.remove(index);
                harness[client].destroy_panel(panel);
            }
            8 => harness.act(Action::SetState {
                window: None,
                state: WindowState::Fullscreen,
                switch: Switch::Toggle,
            }),
            9 => {
                let [x, y] = [input.int_in_range(0..=99)?, input.int_in_range(0..=59)?];
                click(&mut harness, f64::from(x), f64::from(y));
            }
            _ => harness.advance(millis(input.int_in_range(1..=200)?)),
        }
        harness.settle();
        let owners = clients.map(|client| harness[client].keyboard_focus().is_some());
        assert_ne!(owners, [true, true], "two clients have the keyboard");
    }
    let output = harness.first_output();
    harness.show();
    assert_eq!(harness.visible(output), harness.full_redraw(output));
    for (client, panel) in panels {
        harness[client].destroy_panel(panel);
    }
    for (client, window) in windows {
        harness[client].destroy(window);
    }
    let last = open_window(&mut harness, WHITE);
    assert_eq!(size(&harness, last), (100, 60));
    let place = Some(Place::Main(last.1));
    assert_eq!(harness[last.0].keyboard_focus(), place);
    Ok(())
}

#[test]
fn no_order_of_panels_and_windows_leaves_something_behind() {
    let config = config("random");
    arbtest::arbtest(|input| disorder(input, &config)).budget_ms(3_000);
}

#[test]
fn a_scratch_workspace_darkens_the_wallpaper_and_leaves_the_panels_as_they_are() {
    let mut config = config("scratch");
    let scratch = &mut config.settings.scratch_workspaces;
    scratch.insert("music".into(), None);
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&config);
    let toggle = |harness: &mut Harness| {
        harness.act(Action::ShowScratchWorkspace {
            name: "music".into(),
            switch: Switch::Toggle,
        });
        harness.show();
    };
    open_panel(&mut harness, WALLPAPER, [200, 100, 0]);
    open_panel(&mut harness, BAR, GREEN);
    toggle(&mut harness);
    let seen = [(50, 5), (50, 40)].map(|(x, y)| color(&mut harness, x, y));
    assert_eq!(seen, [GREEN, [100, 50, 0]]);

    toggle(&mut harness);
    let window = open_window(&mut harness, WHITE);
    harness.act(Action::SetState {
        window: None,
        state: WindowState::Fullscreen,
        switch: Switch::On,
    });
    harness.settle();
    fill(&mut harness, window, [0, 0, 200]);
    toggle(&mut harness);
    assert_eq!(color(&mut harness, 50, 5), [0, 0, 100]);
}
