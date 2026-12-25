//! What windows say about themselves and each other: dialogs, their kind, how
//! opaque they are, and the bell.

use std::{fs, path::Path};

use transom_core::{Action, WindowRef};
use transom_test::{
    Anchor, ClientId, ConstraintAdjustment, Gravity, Harness, Place, Position, VirtualOutput,
    Window,
};

const A: u32 = 30;
const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 300,
    height: 200,
    scale: 1.0,
    refresh: 60_000,
};

fn start(name: &str, text: &str) -> Harness {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("relations-{name}.stav"));
    let text =
        format!("layout {{ usual = tile, border = 0, gaps {{ inner = 0, outer = 0 }} }}\n{text}");
    fs::write(&path, text).expect("the directory for tests can be written");
    let config = transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"));
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&config);
    harness
}

/// Draws a window as the compositor wants it.
fn obey(harness: &mut Harness, (client, window): (ClientId, Window), color: [u8; 3]) {
    harness.settle();
    let size = harness[client].configure(window).expect("it is configured");
    harness[client].acknowledge(window);
    let side = |length: i32| if length == 0 { 100 } else { length };
    harness[client].draw(window, side(size.width), side(size.height), color);
    harness.settle();
}

fn open(harness: &mut Harness) -> (ClientId, Window) {
    let client = harness.connect();
    let window = harness[client].open_window();
    obey(harness, (client, window), RED);
    (client, window)
}

fn has_focus(harness: &Harness, (client, window): (ClientId, Window)) -> bool {
    harness[client].keyboard_focus() == Some(Place::Main(window))
}

/// Lets a client that is there already open a dialog for a window of another
/// one, as a file chooser does.
fn choose_file(
    harness: &mut Harness,
    (client, window): (ClientId, Window),
    chooser: ClientId,
) -> (Window, transom_test::ForeignParent) {
    harness[client].export(window);
    harness.settle();
    let name = harness[client]
        .exported()
        .expect("it has a name")
        .to_owned();
    let dialog = harness[chooser].open_window();
    let parent = harness[chooser].set_foreign_parent(dialog, &name);
    (dialog, parent)
}

#[test]
fn a_dialog_of_another_program_opens_above_the_window_that_it_is_for() {
    let mut harness = start("chooser", "");
    let chooser = harness.connect();
    let app = open(&mut harness);
    harness.tap(&[A]);
    let (dialog, _parent) = choose_file(&mut harness, app, chooser);
    obey(&mut harness, (chooser, dialog), GREEN);
    assert!(has_focus(&harness, (chooser, dialog)));
    harness.show();
    let picture = harness.visible(harness.first_output());
    assert_eq!(picture.pixel(150, 100)[..3], GREEN);
    assert_eq!(picture.pixel(5, 5)[..3], RED);
    let size = harness[app.0].configure(app.1).expect("it is configured");
    assert_eq!((size.width, size.height), (300, 200));
}

#[test]
fn a_window_without_a_parent_does_not_take_the_focus_from_typing() {
    let mut harness = start("stranger", "");
    let stranger = harness.connect();
    let app = open(&mut harness);
    harness.tap(&[A]);
    let window = harness[stranger].open_window();
    harness[stranger].set_foreign_parent(window, "made up");
    obey(&mut harness, (stranger, window), GREEN);
    assert!(has_focus(&harness, app));
}

#[test]
fn a_window_that_would_belong_to_itself_is_refused() {
    let mut harness = start("loop", "");
    let app = open(&mut harness);
    let odd = open(&mut harness);
    harness[odd.0].export(odd.1);
    harness.settle();
    let name = harness[odd.0].exported().expect("it has a name").to_owned();
    harness[odd.0].expect_to_be_lost();
    harness[odd.0].set_foreign_parent(odd.1, &name);
    harness.settle();
    assert!(harness[odd.0].is_lost());
    assert!(has_focus(&harness, app));
}

#[test]
fn a_dialog_outlives_the_relation_to_its_window() {
    for is_exporter in [true, false] {
        let mut harness = start("ends", "");
        let chooser = harness.connect();
        let app = open(&mut harness);
        let (dialog, parent) = choose_file(&mut harness, app, chooser);
        harness[chooser].set_modal(dialog, true);
        obey(&mut harness, (chooser, dialog), GREEN);
        harness.act(Action::FocusWindow(WindowRef::Last));
        assert!(has_focus(&harness, (chooser, dialog)));
        if is_exporter {
            harness[app.0].end_export();
        } else {
            parent.end();
        }
        harness.settle();
        harness.act(Action::FocusWindow(WindowRef::Last));
        assert!(has_focus(&harness, app), "{is_exporter}");
    }
}

#[test]
fn a_modal_dialog_has_the_focus_in_place_of_its_window() {
    let mut harness = start("modal", "");
    let (client, window) = open(&mut harness);
    let dialog = harness[client].open_window();
    harness[client].set_parent(dialog, Some(window));
    obey(&mut harness, (client, dialog), GREEN);
    harness.act(Action::FocusWindow(WindowRef::Last));
    assert!(has_focus(&harness, (client, window)));
    harness[client].set_modal(dialog, true);
    harness.settle();
    assert!(has_focus(&harness, (client, dialog)));
    harness.act(Action::FocusWindow(WindowRef::Last));
    assert!(has_focus(&harness, (client, dialog)));
    harness[client].set_modal(dialog, false);
    harness.settle();
    harness.act(Action::FocusWindow(WindowRef::Last));
    assert!(has_focus(&harness, (client, window)));
}

#[test]
fn the_bell_marks_a_window_that_the_user_does_not_look_at() {
    let quiet =
        "rules = [{ windows = [{ app_id = \"quiet\" }], live = { focus_requests = ignore } }]";
    let mut harness = start("bell", quiet);
    let first = open(&mut harness);
    let second = open(&mut harness);
    let third = harness.connect();
    let window = harness[third].open_window();
    harness[third].set_app_id(window, "quiet");
    obey(&mut harness, (third, window), RED);
    let focus_urgent = Action::FocusWindow(WindowRef::Urgent);

    harness[first.0].add_child(first.1, (0, 0), (20, 20), GREEN);
    harness[first.0].ring(Some(Place::Child(first.1)));
    harness.settle();
    assert!(has_focus(&harness, (third, window)));
    harness.act(focus_urgent.clone());
    assert!(has_focus(&harness, first));

    harness[third].ring(Some(Place::Main(window)));
    harness[second.0].ring(None);
    harness.settle();
    harness.act(focus_urgent);
    assert!(has_focus(&harness, first));
}

#[test]
fn a_menu_rings_for_its_window() {
    let mut harness = start("menu", "");
    let (client, window) = open(&mut harness);
    let position = Position {
        size: (40, 40),
        area: ((10, 10), (1, 1)),
        anchor: Anchor::BottomRight,
        gravity: Gravity::BottomRight,
        adjustments: ConstraintAdjustment::empty(),
        is_reactive: false,
    };
    let menu = harness[client].open_popup(Place::Main(window), position, None);
    harness.settle();
    harness[client].draw_popup(menu, GREEN);
    open(&mut harness);
    open(&mut harness);
    harness[client].ring(Some(Place::Popup(menu)));
    harness.settle();
    harness.act(Action::FocusWindow(WindowRef::Urgent));
    assert!(has_focus(&harness, (client, window)));
}

#[test]
fn a_rule_follows_the_tag_of_a_window() {
    let rule = "rules = [{ windows = [{ tag = \"palette\" }], open = { floating = true } }]";
    let mut harness = start("tag", rule);
    let client = harness.connect();
    let window = harness[client].open_window();
    harness[client].set_tag(window, "palette");
    harness.settle();
    let size = harness[client].configure(window).expect("it is configured");
    assert_eq!((size.width, size.height), (0, 0));

    let late = open(&mut harness);
    harness[late.0].set_tag(late.1, "palette");
    harness.settle();
    harness.show();
    let other = open(&mut harness);
    let size = harness[other.0]
        .configure(other.1)
        .expect("it is configured");
    assert_eq!((size.width, size.height), (300, 200));
}

#[test]
fn a_program_can_make_its_window_transparent() {
    let mut harness = start("alpha", "");
    let (client, window) = open(&mut harness);
    harness.show();
    harness[client].set_alpha(window, u32::MAX / 2);
    harness[client].commit(window);
    harness.show();
    let picture = harness.visible(harness.first_output());
    let [red, green, blue, _] = picture.pixel(150, 100);
    assert!((126..=129).contains(&red), "{red}");
    assert_eq!((green, blue), (0, 0));
}
