//! Where floating windows open, and which one is in front.

use std::{fs, path::Path};

use transom_core::{Action, FloatCommand, Grip, Point};
use transom_ipc::Area;
use transom_test::{ClientId, Harness, VirtualOutput, Window};

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 400,
    height: 300,
    scale: 1.0,
    refresh: 60_000,
};

const LEFT_BUTTON: u32 = 0x110;
const LOGO: u32 = 125;
const CTRL: u32 = 29;
const SHIFT: u32 = 42;

fn start(name: &str, floating: &str, open: &str) -> Harness {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("floating-{name}.stav"));
    let text = format!(
        "layout {{ border = 0, floating {{ {floating} }} }}\n\
         rules = [{{ windows = [{{ app_id = \".*\" }}], open = {{ floating = true, {open} }} }}]\n\
         binds.\"Mod+MouseLeft\" = drag_to_move\n\
         binds.\"Mod+Ctrl+MouseLeft\" = drag_to_move"
    );
    fs::write(&path, text).expect("the directory for tests can be written");
    let config = transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"));
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&config);
    harness
}

/// Opens a window that is 100 by 80 unless the compositor wants another size,
/// and returns that wish.
fn open(harness: &mut Harness, app: &str, color: [u8; 3]) -> ((ClientId, Window), (i32, i32)) {
    let client = harness.connect();
    let window = harness[client].open_window();
    harness[client].set_app_id(window, app);
    harness.settle();
    let size = harness[client].configure(window).expect("it is configured");
    draw(harness, (client, window), color);
    ((client, window), (size.width, size.height))
}

fn draw(harness: &mut Harness, (client, window): (ClientId, Window), color: [u8; 3]) {
    let size = harness[client].configure(window).expect("it is configured");
    harness[client].acknowledge(window);
    let side = |length: i32, own| if length == 0 { own } else { length };
    harness[client].draw(window, side(size.width, 100), side(size.height, 80), color);
    harness.settle();
}

fn area(harness: &Harness, app: &str) -> Area {
    let mut windows = harness.known().windows.iter();
    let window = windows.find(|window| window.app_id == app);
    window.and_then(|window| window.area).expect("it is shown")
}

#[test]
fn a_program_that_opens_again_is_told_its_last_size_and_returns_to_its_place() {
    let mut harness = start("returns", "", "");
    let ((client, window), size) = open(&mut harness, "mail", [255, 0, 0]);
    assert_eq!(size, (0, 0));
    for command in [
        FloatCommand::ResizeBy {
            x: Grip::End,
            y: Grip::End,
            by: Point { x: 30, y: 20 },
        },
        FloatCommand::MoveBy(Point { x: 90, y: 60 }),
    ] {
        harness.act(Action::Float {
            window: None,
            command,
        });
        harness.settle();
    }
    draw(&mut harness, (client, window), [255, 0, 0]);
    let before = area(&harness, "mail");
    harness[client].destroy(window);
    harness.settle();

    let (_, size) = open(&mut harness, "mail", [255, 0, 0]);
    assert_eq!(size, (130, 100));
    assert_eq!(area(&harness, "mail"), before);
}

#[test]
fn a_window_opens_around_the_pointer() {
    let mut harness = start("pointer", "place = pointer", "");
    harness.point(120.5, 200.0);
    open(&mut harness, "mail", [255, 0, 0]);
    let area = area(&harness, "mail");
    assert_eq!((area.x, area.y), (70, 160));
}

#[test]
fn a_rule_with_a_size_leaves_the_place_to_the_compositor() {
    let mut harness = start("sized", "", "width = px(120), height = px(100)");
    let (_, size) = open(&mut harness, "mail", [255, 0, 0]);
    assert_eq!(size, (120, 100));
    open(&mut harness, "other", [0, 255, 0]);
    let areas = ["mail", "other"].map(|app| area(&harness, app));
    let distance = (areas[0].x - areas[1].x).abs();
    let height = (areas[0].y - areas[1].y).abs();
    assert!(distance >= 120 || height >= 100, "{areas:?}");
}

#[test]
fn a_click_brings_a_window_to_the_front() {
    let mut harness = start("click", "place = center", "");
    open(&mut harness, "lower", [255, 0, 0]);
    open(&mut harness, "upper", [0, 255, 0]);
    let (lower, upper) = (area(&harness, "lower"), area(&harness, "upper"));
    let shared = (upper.x + 5, upper.y + 5);
    assert!(shared.0 < lower.x + 100 && shared.1 < lower.y + 80);
    let color = |harness: &mut Harness| {
        harness.show();
        let picture = harness.visible(harness.first_output());
        picture.pixel(shared.0 as usize, shared.1 as usize)
    };
    assert_eq!(color(&mut harness), [0, 255, 0, 255]);
    harness.point(f64::from(lower.x + 5), f64::from(lower.y + 5));
    harness.press_button(LEFT_BUTTON);
    harness.release_button(LEFT_BUTTON);
    harness.settle();
    assert_eq!(color(&mut harness), [255, 0, 0, 255]);
}

/// Opens a window at (150, 110) and takes hold of it at (200, 150).
fn hold(harness: &mut Harness) -> (ClientId, Window) {
    let (window, _) = open(harness, "mail", [255, 0, 0]);
    harness.show();
    harness.point(200.0, 150.0);
    harness.press(LOGO);
    harness.press_button(LEFT_BUTTON);
    harness.release(LOGO);
    window
}

#[test]
fn a_window_dropped_at_an_edge_is_told_the_size_of_the_half() {
    let mut harness = start("half", "", "");
    let (client, window) = hold(&mut harness);
    harness.point(2.0, 150.0);
    harness.release_button(LEFT_BUTTON);
    harness.settle();
    let size = harness[client].configure(window).expect("it is configured");
    assert_eq!((size.width, size.height), (188, 284));
    assert!(size.has_tiled_edges);
    draw(&mut harness, (client, window), [255, 0, 0]);
    let place = area(&harness, "mail");
    assert_eq!((place.x, place.y), (8, 8));
}

#[test]
fn shift_turns_the_edges_off_while_it_is_held() {
    for (name, key, left) in [("sticky", None, 8), ("shift", Some(SHIFT), 12)] {
        let mut harness = start(name, "", "");
        hold(&mut harness);
        if let Some(key) = key {
            harness.press(key);
        }
        harness.point(62.0, 150.0);
        harness.release_button(LEFT_BUTTON);
        harness.settle();
        assert_eq!(area(&harness, "mail").x, left);
    }
}

#[test]
fn ctrl_makes_a_dropped_window_a_tile_unless_it_belongs_to_the_bind() {
    for (name, is_first) in [("ctrl", false), ("ctrl-first", true)] {
        let mut harness = start(name, "", "");
        if is_first {
            harness.press(CTRL);
        }
        hold(&mut harness);
        if !is_first {
            harness.press(CTRL);
        }
        harness.point(210.0, 160.0);
        harness.release_button(LEFT_BUTTON);
        harness.settle();
        assert_eq!(harness.known().windows[0].is_floating, is_first);
    }
}
