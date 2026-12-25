//! What recordings and pictures of the session do not show.

use std::{cell::Cell, fs, path::Path, time::Duration};

use arbtest::arbitrary::{Result, Unstructured};
use transom_config::Config;
use transom_core::{Action, Switch, WindowState};
use transom_test::{
    Anchor, ClientId, ConstraintAdjustment, Edges, Field, Gravity, Harness, KeyboardInteractivity,
    Layer, PanelWish, Place, Popup, Position, Shape, Viewer, VirtualOutput, Window, Written,
};

const LEFT: u32 = 0x110;

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255, 255, 255];

/// What hides something.
const BOX: [u8; 3] = [31, 31, 36];

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 200,
    height: 120,
    scale: 1.0,
    refresh: 100_000,
};

const RULES: &str = r#"
layout { usual = tile, border = 0, gaps { inner = 0, outer = 0 }, tile { share = 0.5 } }

rules = [
  { windows = [{ app_id = "boxed" }], live = { hide_from = streams } },
  { windows = [{ app_id = "gone" }], live = { hide_from = streams, hide_as = nothing } },
  { windows = [{ app_id = "never" }], live = { hide_from = captures } },
  { windows = [{ app_id = "public" }], live = { hide_from = nobody } },
]
panel_rules = [
  { panels = [{ name = "boxed" }], live = { hide_from = streams } },
  { panels = [{ name = "gone" }], live = { hide_from = streams, hide_as = nothing } },
]
"#;

const WALLPAPER: PanelWish = PanelWish {
    layer: Layer::Background,
    size: (0, 0),
    edges: Edges::all(),
    zone: -1,
    zone_edge: None,
    margins: [0; 4],
    keyboard: KeyboardInteractivity::None,
};

/// A square in the upper left corner.
const NOTE: PanelWish = PanelWish {
    layer: Layer::Top,
    size: (20, 20),
    edges: Edges::Top.union(Edges::Left),
    zone: 0,
    ..WALLPAPER
};

type Id = (ClientId, Window);

fn load(name: &str, text: &str) -> Config {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("privacy-{name}.stav"));
    fs::write(&path, text).expect("the directory for tests can be written");
    transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"))
}

/// An output with a white wallpaper.
fn start(name: &str) -> Harness {
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&load(name, RULES));
    let client = harness.connect();
    let wallpaper = harness[client].open_panel(None, WALLPAPER);
    harness.settle();
    harness[client].draw_panel(wallpaper, WHITE);
    harness.show();
    harness
}

fn open(harness: &mut Harness, app_id: &str, color: [u8; 3]) -> Id {
    let client = harness.connect();
    let window = harness[client].create_window();
    harness[client].set_app_id(window, app_id);
    harness[client].commit(window);
    harness.settle();
    fill(harness, (client, window), color);
    harness.show();
    (client, window)
}

/// Draws a window with the size that it was asked to have.
fn fill(harness: &mut Harness, (client, window): Id, color: [u8; 3]) {
    harness[client].acknowledge(window);
    let size = harness[client].configure(window);
    let size = size.map_or((0, 0), |size| (size.width, size.height));
    let size = if size.0 > 0 && size.1 > 0 {
        size
    } else {
        (60, 40)
    };
    harness[client].draw(window, size.0, size.1, color);
    harness.settle();
}

/// The color of a point for a viewer.
fn seen(harness: &mut Harness, viewer: Viewer, (x, y): (usize, usize)) -> [u8; 3] {
    let output = harness.first_output();
    let [r, g, b, _] = harness.redraw_for(output, viewer).pixel(x, y);
    [r, g, b]
}

/// The color of a point for the user, a stream and a screenshot.
fn views(harness: &mut Harness, at: (usize, usize)) -> [[u8; 3]; 3] {
    [Viewer::Display, Viewer::Stream, Viewer::Screenshot].map(|viewer| seen(harness, viewer, at))
}

fn popup(harness: &mut Harness, client: ClientId, parent: Place, color: [u8; 3]) -> Popup {
    let position = Position {
        size: (20, 20),
        area: ((0, 0), (10, 10)),
        anchor: Anchor::BottomRight,
        gravity: Gravity::BottomRight,
        adjustments: ConstraintAdjustment::empty(),
        is_reactive: false,
    };
    let popup = harness[client].open_popup(parent, position, None);
    harness.settle();
    if harness[client].popup_place(popup).is_some() {
        harness[client].draw_popup(popup, color);
        harness.settle();
    }
    popup
}

#[test]
fn a_private_window_is_seen_only_by_the_user() {
    let mut harness = start("window");
    let boxed = open(&mut harness, "boxed", RED);
    assert_eq!(views(&mut harness, (100, 60)), [RED, BOX, RED]);
    harness[boxed.0].destroy(boxed.1);
    harness.show();
    let gone = open(&mut harness, "gone", RED);
    assert_eq!(views(&mut harness, (100, 60)), [RED, WHITE, RED]);
    harness[gone.0].destroy(gone.1);
    harness.show();
    open(&mut harness, "never", RED);
    assert_eq!(views(&mut harness, (100, 60)), [RED, BOX, BOX]);
    open(&mut harness, "other", GREEN);
    let edges = [(50, 60), (150, 60)].map(|at| seen(&mut harness, Viewer::Stream, at));
    assert!(edges.contains(&GREEN), "{edges:?}");
}

#[test]
fn what_belongs_to_a_private_window_is_private_too() {
    let mut harness = start("belongs");
    let (client, window) = open(&mut harness, "gone", RED);
    harness[client].add_child(window, (150, 80), (20, 20), GREEN);
    fill(&mut harness, (client, window), RED);
    popup(&mut harness, client, Place::Main(window), BLUE);
    harness.show();
    assert_eq!(views(&mut harness, (160, 90)), [GREEN, WHITE, GREEN]);
    assert_eq!(views(&mut harness, (20, 20)), [BLUE, WHITE, BLUE]);
}

/// Opens a green dialog in the middle of the output.
fn open_dialog(harness: &mut Harness, (client, window): Id) -> Window {
    let dialog = harness[client].create_window();
    harness[client].set_parent(dialog, Some(window));
    harness[client].commit(dialog);
    harness.settle();
    harness[client].acknowledge(dialog);
    harness[client].draw(dialog, 60, 40, GREEN);
    harness.show();
    dialog
}

#[test]
fn a_dialog_is_as_private_as_its_window_unless_a_rule_says_otherwise() {
    let mut harness = start("dialog");
    let parent = open(&mut harness, "gone", RED);
    let dialog = open_dialog(&mut harness, parent);
    assert_eq!(views(&mut harness, (100, 60)), [GREEN, WHITE, GREEN]);
    harness[parent.0].set_app_id(dialog, "public");
    harness.settle();
    assert_eq!(seen(&mut harness, Viewer::Stream, (100, 60)), GREEN);
}

#[test]
fn a_dialog_stays_private_when_its_window_closes() {
    let mut harness = start("orphan");
    let parent = open(&mut harness, "gone", RED);
    open_dialog(&mut harness, parent);
    harness[parent.0].destroy(parent.1);
    harness.show();
    assert_eq!(views(&mut harness, (100, 60)), [GREEN, WHITE, GREEN]);
}

#[test]
fn a_dialog_stays_private_when_its_program_detaches_it() {
    let mut harness = start("detached");
    let parent = open(&mut harness, "gone", RED);
    let dialog = open_dialog(&mut harness, parent);
    harness[parent.0].set_parent(dialog, None);
    harness.show();
    assert_eq!(seen(&mut harness, Viewer::Display, (100, 60)), GREEN);
    assert_eq!(seen(&mut harness, Viewer::Stream, (100, 60)), WHITE);
}

#[test]
fn a_private_window_shows_no_popup_next_to_its_box() {
    let mut harness = start("beside");
    let other = open(&mut harness, "other", RED);
    let (client, window) = open(&mut harness, "boxed", BLUE);
    fill(&mut harness, other, RED);
    harness.show();
    let left = seen(&mut harness, Viewer::Display, (50, 60));
    let at = if left == BLUE { 95 } else { 195 };
    popup(&mut harness, client, Place::Main(window), GREEN);
    harness.show();
    let output = harness.first_output();
    let before = harness.redraw_for(output, Viewer::Stream);
    assert_eq!(before.pixel(at, 60)[..3], BOX);
    popup(&mut harness, client, Place::Main(window), WHITE);
    assert_eq!(harness.redraw_for(output, Viewer::Stream), before);
}

#[test]
fn what_is_dragged_out_of_a_private_window_is_private() {
    let mut harness = start("drag");
    for (name, color) in [("boxed", BOX), ("other", GREEN)] {
        let (client, window) = open(&mut harness, name, RED);
        harness.point(100.0, 60.0);
        harness.press_button(LEFT);
        let contents = [("text/plain", Written::from("secret"))];
        harness[client].start_carrying(window, &contents, Some((20, GREEN)));
        harness.settle();
        assert_eq!(seen(&mut harness, Viewer::Display, (115, 75)), GREEN);
        assert_eq!(seen(&mut harness, Viewer::Stream, (115, 75)), color);
        harness.release_button(LEFT);
        harness[client].destroy(window);
        harness.show();
    }
}

#[test]
fn the_cursor_does_not_tell_what_is_in_a_private_window() {
    let mut harness = start("cursor");
    let output = harness.first_output();
    for (name, is_private) in [("boxed", true), ("other", false)] {
        let (client, window) = open(&mut harness, name, RED);
        harness.point(100.0, 60.0);
        let mut pictures = Vec::new();
        for shape in [Shape::Text, Shape::Grab] {
            harness[client].choose_cursor(shape);
            harness.settle();
            pictures.push(harness.redraw_for(output, Viewer::Stream));
        }
        harness[client].draw_cursor(30, GREEN, (0, 0));
        harness.settle();
        assert_eq!(seen(&mut harness, Viewer::Display, (110, 70)), GREEN);
        pictures.push(harness.redraw_for(output, Viewer::Stream));
        let is_same = pictures.windows(2).all(|pair| pair[0] == pair[1]);
        assert_eq!(is_same, is_private, "{name}");
        harness[client].destroy(window);
        harness.show();
    }
}

#[test]
fn suggestions_for_a_private_window_are_private() {
    let mut harness = start("suggestions");
    for (name, color) in [("boxed", BOX), ("other", GREEN)] {
        let (client, window) = open(&mut harness, name, RED);
        harness[client].add_fields();
        let method = harness.connect();
        harness[method].become_method();
        harness.settle();
        harness[client].use_field(Field {
            caret: Some(((20, 20), (2, 10))),
            ..Field::default()
        });
        harness.settle();
        harness[method].suggest(20, GREEN);
        harness.show();
        assert_eq!(seen(&mut harness, Viewer::Display, (30, 40)), GREEN);
        assert_eq!(seen(&mut harness, Viewer::Stream, (30, 40)), color);
        harness[method].end_method();
        harness[client].destroy(window);
        harness.show();
    }
}

#[test]
fn a_private_panel_is_seen_only_by_the_user() {
    let mut harness = start("panel");
    let client = harness.connect();
    for (name, color) in [("boxed", BOX), ("gone", WHITE), ("other", GREEN)] {
        let panel = harness[client].open_named_panel(None, NOTE, name);
        harness.settle();
        harness[client].draw_panel(panel, GREEN);
        let menu = popup(&mut harness, client, Place::Panel(panel), RED);
        harness.show();
        assert_eq!(views(&mut harness, (5, 5)), [GREEN, color, GREEN]);
        let is_public = name == "other";
        let menu_color = if is_public { RED } else { WHITE };
        assert_eq!(seen(&mut harness, Viewer::Display, (25, 25)), RED);
        assert_eq!(seen(&mut harness, Viewer::Stream, (25, 25)), menu_color);
        harness[client].destroy_popup(menu);
        harness[client].destroy_panel(panel);
        harness.show();
    }
}

#[test]
fn a_change_of_the_rules_counts_at_once() {
    let mut harness = start("rules");
    let (client, window) = open(&mut harness, "other", RED);
    let panel = harness[client].open_named_panel(None, NOTE, "other");
    harness.settle();
    harness[client].draw_panel(panel, GREEN);
    harness.show();
    let hidden = r#"
rules = [{ windows = [{ title = "Private.*" }], live = { hide_from = streams } }]
panel_rules = [{ live = { hide_from = streams } }]
"#;
    let layout = RULES.lines().take(3).collect::<Vec<_>>().join("\n");
    harness.configure(&load("rules-hidden", &format!("{layout}{hidden}")));
    assert_eq!(seen(&mut harness, Viewer::Stream, (100, 60)), RED);
    assert_eq!(seen(&mut harness, Viewer::Stream, (5, 5)), BOX);
    harness[client].set_title(window, "Private browsing");
    harness.settle();
    assert_eq!(seen(&mut harness, Viewer::Stream, (100, 60)), BOX);
    harness.configure(&load("rules-open", &layout));
    assert_eq!(seen(&mut harness, Viewer::Stream, (100, 60)), RED);
    assert_eq!(seen(&mut harness, Viewer::Stream, (5, 5)), GREEN);
}

#[test]
fn a_private_window_in_fullscreen_hides_no_panel_from_streams() {
    let mut harness = start("fullscreen");
    let client = harness.connect();
    let panel = harness[client].open_named_panel(None, NOTE, "other");
    harness.settle();
    harness[client].draw_panel(panel, GREEN);
    for (name, color) in [("gone", GREEN), ("boxed", BOX)] {
        let window = open(&mut harness, name, RED);
        harness[window.0].fullscreen(window.1, true);
        harness.settle();
        fill(&mut harness, window, RED);
        harness.show();
        assert_eq!(views(&mut harness, (5, 5)), [RED, color, RED]);
        harness[window.0].destroy(window.1);
        harness.show();
    }
}

#[test]
fn the_last_picture_of_a_private_window_is_private() {
    for (name, color) in [("boxed", BOX), ("gone", WHITE), ("other", RED)] {
        let mut harness = start("last");
        let slow = open(&mut harness, "slow", BLUE);
        let window = open(&mut harness, name, RED);
        fill(&mut harness, slow, BLUE);
        harness.show();
        let left = seen(&mut harness, Viewer::Display, (50, 60));
        let at = if left == RED { (50, 60) } else { (150, 60) };
        harness[window.0].destroy(window.1);
        harness.settle();
        assert_eq!(views(&mut harness, at), [RED, color, RED], "{name}");
        harness.configure(&load("last-other", &RULES.replace("streams", "nobody")));
        let after = seen(&mut harness, Viewer::Stream, at);
        assert_ne!(after, RED, "{name}");
    }
}

/// Two sessions in which the same happens. Only what is private looks different
/// in them.
struct Twins {
    sessions: [Harness; 2],
    windows: Vec<Known>,
    panels: usize,
}

#[derive(Clone, Copy)]
struct Known {
    id: Id,
    is_private: bool,
}

/// How something looks in one of the sessions.
fn color(session: usize, is_private: bool) -> [u8; 3] {
    match (is_private, session) {
        (false, _) => BLUE,
        (true, 0) => RED,
        (true, _) => GREEN,
    }
}

impl Twins {
    fn new(config: &Config) -> Self {
        let sessions = [(); 2].map(|()| {
            let mut harness = Harness::new(OUTPUT);
            harness.configure(config);
            harness
        });
        Self {
            sessions,
            windows: Vec::new(),
            panels: 0,
        }
    }

    fn open(&mut self, name: &str, parent: Option<Known>) {
        let is_private = match parent {
            Some(parent) => parent.is_private,
            None => name != "other",
        };
        let ids = [0, 1].map(|session| {
            let harness = &mut self.sessions[session];
            let client = parent.map_or_else(|| harness.connect(), |parent| parent.id.0);
            let window = harness[client].create_window();
            match parent {
                Some(parent) => harness[client].set_parent(window, Some(parent.id.1)),
                None => harness[client].set_app_id(window, name),
            }
            harness[client].commit(window);
            harness.settle();
            harness[client].add_child(window, (5, 5), (10, 10), color(session, is_private));
            fill(harness, (client, window), color(session, is_private));
            (client, window)
        });
        assert!(ids[0] == ids[1], "the same happens in both sessions");
        let id = ids[0];
        self.windows.push(Known { id, is_private });
    }

    fn step(&mut self, input: &mut Unstructured<'_>) -> Result<()> {
        let known = match self.windows.is_empty() {
            true => None,
            false => Some(*input.choose(&self.windows)?),
        };
        let action = input.int_in_range(0..=11_u8)?;
        let at = (input.int_in_range(0..=199)?, input.int_in_range(0..=119)?);
        match (action, known) {
            (0 | 1, _) => {
                let name = *input.choose(&["boxed", "gone", "other"])?;
                if self.windows.len() < 5 {
                    self.open(name, None);
                }
                return Ok(());
            }
            (2, Some(parent)) if self.windows.len() < 5 => {
                self.open("", Some(parent));
                return Ok(());
            }
            (3, _) if self.panels < 3 => self.panels += 1,
            (3, _) => return Ok(()),
            (4, Some(known)) => self.windows.retain(|other| other.id != known.id),
            _ => {}
        }
        let name = *input.choose(&["boxed", "gone", "other"])?;
        let state = *input.choose(&[WindowState::Fullscreen, WindowState::Maximized])?;
        let shapes = [Shape::Text, Shape::Grab];
        for (session, harness) in self.sessions.iter_mut().enumerate() {
            let own = color(session, known.is_some_and(|known| known.is_private));
            match (action, known) {
                (3, _) => {
                    let client = harness.connect();
                    let panel = harness[client].open_named_panel(None, NOTE, name);
                    harness.settle();
                    let color = color(session, name != "other");
                    harness[client].draw_panel(panel, color);
                    popup(harness, client, Place::Panel(panel), color);
                }
                (4, Some(known)) => harness[known.id.0].destroy(known.id.1),
                (5, Some(known)) => fill(harness, known.id, own),
                (6, Some(known)) => {
                    popup(harness, known.id.0, Place::Main(known.id.1), own);
                }
                (7, _) => harness.point(f64::from(at.0), f64::from(at.1)),
                (8, Some(known)) => {
                    harness.press_button(LEFT);
                    let contents = [("text/plain", Written::from("text"))];
                    let icon = Some((15, own));
                    harness[known.id.0].start_carrying(known.id.1, &contents, icon);
                    harness.settle();
                    harness.point(f64::from(at.0), f64::from(at.1));
                }
                (9, _) => harness.release_button(LEFT),
                (10, Some(known)) if known.is_private => {
                    harness[known.id.0].choose_cursor(shapes[session]);
                }
                (11, Some(_)) => harness.act(Action::SetState {
                    window: None,
                    state,
                    switch: Switch::Toggle,
                }),
                _ => harness.advance(Duration::from_millis(20)),
            }
            harness.settle();
        }
        Ok(())
    }

    fn pictures_are_equal(&mut self, viewer: Viewer) -> bool {
        let [first, second] = &mut self.sessions;
        let output = first.first_output();
        first.redraw_for(output, viewer) == second.redraw_for(output, viewer)
    }
}

#[test]
fn no_stream_depends_on_what_is_private() {
    let config = load("random", RULES);
    let differences = Cell::new(0);
    arbtest::arbtest(|input| {
        let mut twins = Twins::new(&config);
        while !input.is_empty() {
            twins.step(input)?;
            assert!(twins.pictures_are_equal(Viewer::Stream));
            let is_different = !twins.pictures_are_equal(Viewer::Display);
            differences.set(differences.get() + u32::from(is_different));
        }
        Ok(())
    })
    .budget_ms(5_000);
    assert!(differences.get() > 0, "nothing private was ever visible");
}
