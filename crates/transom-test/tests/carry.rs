//! What happens while the user drags something from one program to another.

use std::{fs, path::Path, time::Duration};

use arbtest::arbitrary::{Result, Unstructured};
use transom_core::{Action, Direction, OutputRef, Step, Switch, WorkspaceRef};
use transom_test::{
    Anchor, CarryEvent, ClientId, ConstraintAdjustment, Copied, Gravity, Harness, Place,
    PointerEvent, Position, VirtualOutput, Window, Written,
};

const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;
const ESCAPE: u32 = 1;

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const WHITE: [u8; 3] = [255, 255, 255];
const BLACK: [u8; 3] = [0, 0, 0];

const TEXT: &str = "text/plain";

/// An output that refreshes every ten milliseconds.
const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 200,
    height: 120,
    scale: 1.0,
    refresh: 100_000,
};

/// Two windows fit next to each other. At an edge, the view moves by a tenth of
/// a pixel in a millisecond.
const SETTINGS: &str = "layout { usual = scroller, border = 0, gaps { inner = 0, outer = 0 } }\n\
                        cursor.hide_after_ms = 100\n\
                        dragging {\n  edge = 10, scroll_after_ms = 100, scroll_speed = 100,\n  \
                        switch_after_ms = 200,\n}\n";

type Id = (ClientId, Window);

fn millis(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

fn start(name: &str, text: &str) -> Harness {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("carry-{name}.stav"));
    fs::write(&path, format!("{SETTINGS}{text}")).expect("the directory for tests can be written");
    let config = transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"));
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&config);
    harness
}

/// Opens a window of a client of its own that takes text.
fn open(harness: &mut Harness, color: [u8; 3]) -> Id {
    let client = harness.connect();
    let window = harness[client].open_window();
    harness.settle();
    obey(harness, (client, window), color);
    harness[client].want_carried(Some(TEXT));
    harness.show();
    (client, window)
}

/// Draws a window with the size that it was asked to have.
fn obey(harness: &mut Harness, (client, window): Id, color: [u8; 3]) {
    let size = harness[client].configure(window).expect("it is configured");
    harness[client].acknowledge(window);
    harness[client].draw(window, size.width, size.height, color);
    harness.settle();
}

/// A red window on the left and a blue one on the right, which has the focus.
fn two(name: &str) -> (Harness, [Id; 2]) {
    let mut harness = start(name, "");
    let windows = [RED, BLUE].map(|color| open(&mut harness, color));
    (harness, windows)
}

/// Three windows next to each other. The view begins at the red one, which has
/// the focus, and the green one is out of view.
fn three(name: &str, text: &str) -> (Harness, [Id; 3]) {
    let mut harness = start(name, text);
    let windows = [RED, BLUE, GREEN].map(|color| open(&mut harness, color));
    for _ in 0..2 {
        harness.act(Action::Focus {
            step: Step::Toward(Direction::Left),
            across_outputs: false,
        });
    }
    harness.show();
    assert_eq!(row(&mut harness), [RED, BLUE]);
    (harness, windows)
}

/// Presses the button in a window and lets its client begin a drag of text.
fn carry(harness: &mut Harness, (client, window): Id, at: (f64, f64)) -> Copied {
    harness.point(at.0, at.1);
    harness.press_button(LEFT);
    let contents = [(TEXT, Written::from("hello"))];
    let carried = harness[client].start_carrying(window, &contents, None);
    harness.settle();
    carried
}

/// The color of a point, at this moment.
fn color(harness: &mut Harness, (x, y): (usize, usize)) -> [u8; 3] {
    let output = harness.first_output();
    let [r, g, b, _] = harness.visible(output).pixel(x, y);
    [r, g, b]
}

/// The colors near the left and the right end of the output.
fn row(harness: &mut Harness) -> [[u8; 3]; 2] {
    [(15, 60), (185, 60)].map(|point| color(harness, point))
}

fn has_focus(harness: &Harness, (client, window): Id) -> bool {
    harness[client].keyboard_focus() == Some(Place::Main(window))
}

fn is_active(harness: &Harness, (client, window): Id) -> bool {
    let last = harness[client].configure(window);
    last.expect("it is configured").is_active
}

/// Reads what was dropped on a client.
fn read(harness: &mut Harness, client: ClientId) -> Option<Vec<u8>> {
    let pasted = harness[client].take_dropped(TEXT);
    harness.settle();
    harness[client].pasted(pasted).map(<[u8]>::to_vec)
}

#[test]
fn something_that_is_dropped_on_a_window_reaches_its_program() {
    let (mut harness, [red, blue]) = two("dropped");
    let carried = carry(&mut harness, red, (50.0, 60.0));
    assert!(has_focus(&harness, red));
    let types = vec![TEXT.to_owned()];
    let entered = CarryEvent::Entered(Place::Main(red.1), (50.0, 60.0), types.clone());
    assert_eq!(harness[red.0].take_carry_events(), [entered]);
    harness.point(150.0, 60.0);
    harness.point(160.0, 70.0);
    harness.release_button(LEFT);

    let place = Place::Main(blue.1);
    let expected = [
        CarryEvent::Entered(place, (50.0, 60.0), types),
        CarryEvent::Moved((60.0, 70.0)),
        CarryEvent::Dropped,
    ];
    let events = harness[blue.0].take_carry_events();
    assert_eq!(events[..3], expected);
    assert!(has_focus(&harness, blue));

    assert_eq!(read(&mut harness, blue.0).as_deref(), Some(&b"hello"[..]));
    assert!(!harness[red.0].is_finished(carried));
    harness[blue.0].finish_dropped();
    harness.settle();
    assert!(harness[red.0].is_finished(carried));
    assert!(!harness[red.0].is_replaced(carried));
}

#[test]
fn nobody_has_the_pointer_while_something_is_dragged() {
    let (mut harness, [red, blue]) = two("pointer");
    harness.point(150.0, 60.0);
    harness.point(50.0, 60.0);
    for (client, _) in [red, blue] {
        harness[client].take_pointer_events();
    }
    carry(&mut harness, red, (50.0, 60.0));
    harness.point(150.0, 60.0);
    harness.press_button(RIGHT);
    assert_eq!(harness[red.0].pointer(), None);
    assert_eq!(harness[blue.0].pointer(), None);
    assert_eq!(harness[blue.0].take_pointer_events(), []);

    harness.release_button(LEFT);
    let events = harness[blue.0].take_carry_events();
    assert!(events.contains(&CarryEvent::Dropped), "{events:?}");
    harness.release_button(RIGHT);
    let entered = PointerEvent::Entered(Place::Main(blue.1), (50.0, 60.0));
    assert_eq!(harness[blue.0].take_pointer_events(), [entered]);
}

#[test]
fn a_program_can_open_a_menu_after_a_drop() {
    let (mut harness, [red, blue]) = two("menu");
    harness.settle();
    let menu = Position {
        size: (40, 40),
        area: ((10, 10), (1, 1)),
        anchor: Anchor::BottomRight,
        gravity: Gravity::BottomRight,
        adjustments: ConstraintAdjustment::None,
        is_reactive: false,
    };
    for is_dropped in [false, true] {
        if is_dropped {
            carry(&mut harness, red, (50.0, 60.0));
            harness.point(150.0, 60.0);
            harness.release_button(LEFT);
        }
        let popup = harness[blue.0].open_popup(Place::Main(blue.1), menu, Some(0));
        harness.settle();
        assert_eq!(harness[blue.0].is_dismissed(popup), !is_dropped);
        harness[blue.0].destroy_popup(popup);
        harness.settle();
    }
}

#[test]
fn a_picture_goes_with_the_pointer_until_the_drop() {
    let (mut harness, [red, _]) = two("icon");
    harness.point(50.0, 60.0);
    harness.press_button(LEFT);
    let contents = [(TEXT, Written::from("hello"))];
    harness[red.0].start_carrying(red.1, &contents, Some((60, WHITE)));
    harness.settle();
    harness.point(20.0, 20.0);
    harness.advance(millis(150));
    assert_eq!(color(&mut harness, (75, 75)), WHITE);
    assert_eq!(color(&mut harness, (21, 90)), RED);

    harness.point(80.0, 40.0);
    harness.advance(millis(20));
    assert_eq!(color(&mut harness, (45, 60)), RED);
    assert_eq!(color(&mut harness, (135, 95)), WHITE);

    harness[red.0].redraw_icon(60, GREEN, (-40, -10));
    harness.settle();
    harness.advance(millis(20));
    assert_eq!(color(&mut harness, (45, 60)), GREEN);
    assert_eq!(color(&mut harness, (135, 95)), BLUE);

    harness.release_button(LEFT);
    harness.advance(millis(20));
    assert_eq!(color(&mut harness, (45, 60)), RED);
}

#[test]
fn something_that_nobody_takes_goes_back() {
    let (mut harness, [red, blue]) = two("refused");
    harness[blue.0].want_carried(None);
    let carried = carry(&mut harness, red, (50.0, 60.0));
    harness.point(150.0, 60.0);
    harness.release_button(LEFT);
    assert!(harness[red.0].is_replaced(carried));
    assert!(has_focus(&harness, red));
}

#[test]
fn escape_cancels_a_drag_and_no_program_learns_about_it() {
    let (mut harness, [red, blue]) = two("escape");
    let carried = carry(&mut harness, red, (50.0, 60.0));
    harness.point(150.0, 60.0);
    for (client, _) in [red, blue] {
        harness[client].take_key_events();
        harness[client].take_pointer_events();
    }
    harness.tap(&[ESCAPE]);
    assert!(harness[red.0].is_replaced(carried));
    let events = harness[blue.0].take_carry_events();
    assert_eq!(events.last(), Some(&CarryEvent::Left));

    harness.release_button(LEFT);
    let entered = PointerEvent::Entered(Place::Main(blue.1), (50.0, 60.0));
    assert_eq!(harness[blue.0].take_pointer_events(), [entered]);
    for (client, _) in [red, blue] {
        assert_eq!(harness[client].take_key_events(), []);
    }
    harness.tap(&[ESCAPE]);
    assert_eq!(harness[red.0].take_key_events().len(), 2);
}

#[test]
fn something_can_be_dropped_two_workspaces_further() {
    let mut harness = start("workspaces", "");
    let red = open(&mut harness, RED);
    harness.act(Action::ShowWorkspace(WorkspaceRef::Number(2)));
    open(&mut harness, BLUE);
    harness.act(Action::ShowWorkspace(WorkspaceRef::Number(3)));
    let green = open(&mut harness, GREEN);
    harness.act(Action::ShowWorkspace(WorkspaceRef::Number(1)));
    harness.show();

    carry(&mut harness, red, (50.0, 60.0));
    harness.point(50.0, 115.0);
    harness.advance(millis(190));
    assert_eq!(row(&mut harness)[0], RED);
    harness.advance(millis(30));
    assert_eq!(row(&mut harness)[0], BLUE);
    harness.advance(millis(200));
    assert_eq!(row(&mut harness)[0], GREEN);

    harness.point(50.0, 60.0);
    harness.advance(millis(500));
    harness.release_button(LEFT);
    harness.advance(millis(20));
    assert_eq!(read(&mut harness, green.0).as_deref(), Some(&b"hello"[..]));
    assert_eq!(row(&mut harness)[0], GREEN);
    assert!(has_focus(&harness, green));
}

#[test]
fn a_cancelled_drag_leaves_the_workspace_and_the_view_as_they_were() {
    for (name, text) in [
        ("back", ""),
        ("back-raised", "dragging.raise_after_ms = 50"),
    ] {
        cancel_after_moving(name, text);
    }
}

fn cancel_after_moving(name: &str, text: &str) {
    let (mut harness, [red, ..]) = three(name, text);
    harness.act(Action::ShowWorkspace(WorkspaceRef::Number(2)));
    open(&mut harness, WHITE);
    harness.act(Action::ShowWorkspace(WorkspaceRef::Number(1)));
    harness.show();

    for ends_with_key in [true, false] {
        let carried = carry(&mut harness, red, (50.0, 60.0));
        harness.point(199.0, 60.0);
        harness.advance(millis(3000));
        assert_eq!(row(&mut harness), [BLUE, GREEN]);
        harness.point(50.0, 119.0);
        harness.advance(millis(300));
        assert_eq!(row(&mut harness), [WHITE, BLACK]);

        harness.point(150.0, 60.0);
        if ends_with_key {
            harness.tap(&[ESCAPE]);
        }
        harness.release_button(LEFT);
        harness.show();
        assert!(harness[red.0].is_replaced(carried));
        assert_eq!(row(&mut harness), [RED, BLUE]);
        assert!(has_focus(&harness, red));
    }
}

#[test]
fn a_cancelled_drag_brings_a_scratch_workspace_back() {
    let (mut harness, _) = three("back-scratch", "scratch_workspace music {}");
    let second = harness.add_output(VirtualOutput {
        position: (200, 0),
        ..OUTPUT
    });
    harness.act(Action::ShowScratchWorkspace {
        name: "music".into(),
        switch: Switch::On,
    });
    let white = open(&mut harness, WHITE);
    let before = row(&mut harness);
    let blue = |harness: &mut Harness| {
        let on_second = WorkspaceRef::On(OutputRef::Id(second));
        harness.act(Action::ShowWorkspace(on_second));
        (open(harness, BLUE), 250.0)
    };
    for is_same_output in [true, false] {
        let (from, x) = match is_same_output {
            true => (white, 50.0),
            false => blue(&mut harness),
        };
        carry(&mut harness, from, (x, 60.0));
        harness.point(50.0, 119.0);
        harness.advance(millis(300));
        assert_eq!(row(&mut harness), [BLACK, BLACK]);
        harness.tap(&[ESCAPE]);
        harness.release_button(LEFT);
        harness.show();
        assert_eq!(row(&mut harness), before);
        assert!(has_focus(&harness, from));
    }
}

#[test]
fn the_view_moves_while_something_is_held_at_an_edge() {
    let (mut harness, [red, _, green]) = three("scroll", "");
    carry(&mut harness, red, (50.0, 60.0));
    harness.point(195.0, 60.0);
    harness.advance(millis(90));
    assert_eq!(color(&mut harness, (99, 60)), RED);
    harness.advance(millis(410));
    let reached = (0..100).find(|x| color(&mut harness, (*x, 60)) == BLUE);
    let reached = reached.expect("the blue window came closer");
    assert!((75..90).contains(&reached), "{reached}");

    harness.point(100.0, 60.0);
    harness.advance(millis(500));
    assert_eq!(color(&mut harness, (reached, 60)), BLUE);
    assert_eq!(color(&mut harness, (reached - 1, 60)), RED);

    harness.point(199.0, 60.0);
    harness.advance(millis(5000));
    assert_eq!(row(&mut harness), [BLUE, GREEN]);
    harness.release_button(LEFT);
    harness.show();
    assert_eq!(row(&mut harness), [BLUE, GREEN]);
    assert!(has_focus(&harness, green));

    carry(&mut harness, green, (150.0, 60.0));
    harness.point(1.0, 60.0);
    harness.advance(millis(5000));
    assert_eq!(row(&mut harness), [RED, BLUE]);
}

#[test]
fn a_window_comes_to_the_front_when_something_is_held_over_it() {
    for (name, raises) in [("raises", true), ("stays", false)] {
        let text = if raises {
            "dragging.raise_after_ms = 300"
        } else {
            ""
        };
        let (mut harness, [red, blue, _]) = three(name, text);
        carry(&mut harness, red, (50.0, 60.0));
        harness.point(150.0, 60.0);
        harness.advance(millis(200));
        assert!(!is_active(&harness, blue));
        harness.point(120.0, 60.0);
        harness.advance(millis(200));
        assert_eq!(is_active(&harness, blue), raises);
        assert!(has_focus(&harness, red));
        harness.release_button(LEFT);
        assert!(has_focus(&harness, blue));
    }
}

#[test]
fn an_edge_changes_the_output_that_it_belongs_to() {
    let (mut harness, [red, ..]) = three("outputs", "");
    let second = harness.add_output(VirtualOutput {
        position: (200, 0),
        ..OUTPUT
    });
    let on_second = WorkspaceRef::On(OutputRef::Id(second));
    harness.act(Action::ShowWorkspace(on_second));
    let white = open(&mut harness, WHITE);
    harness.show();
    let is_white = |harness: &mut Harness| {
        let [r, g, b, _] = harness.visible(second).pixel(15, 60);
        [r, g, b] == WHITE
    };
    assert!(is_white(&mut harness));
    carry(&mut harness, red, (50.0, 60.0));
    harness.point(300.0, 119.0);
    harness.advance(millis(300));
    assert!(!is_white(&mut harness));
    assert_eq!(row(&mut harness), [RED, BLUE]);
    harness.tap(&[ESCAPE]);
    harness.show();
    assert!(is_white(&mut harness));
    assert!(has_focus(&harness, red));
    assert!(!has_focus(&harness, white));
}

#[test]
fn a_drag_ends_when_its_program_ends() {
    for (name, crashes) in [("source-crash", true), ("source-end", false)] {
        let (mut harness, [red, blue]) = two(name);
        let carried = carry(&mut harness, red, (50.0, 60.0));
        harness.point(150.0, 60.0);
        if crashes {
            harness[red.0].crash();
        } else {
            harness[red.0].withdraw(carried);
        }
        harness.settle();
        let events = harness[blue.0].take_carry_events();
        assert_eq!(events.last(), Some(&CarryEvent::Left));
        assert!(harness[blue.0].pointer().is_some());

        harness[blue.0].take_pointer_events();
        harness.release_button(LEFT);
        assert_eq!(harness[blue.0].take_pointer_events(), []);
        harness.press_button(LEFT);
        let expected = [PointerEvent::Pressed(LEFT)];
        assert_eq!(harness[blue.0].take_pointer_events(), expected);
    }
}

#[test]
fn a_drag_goes_on_when_the_program_below_it_ends() {
    let (mut harness, [red, blue, green]) = three("target", "");
    carry(&mut harness, red, (50.0, 60.0));
    harness.point(150.0, 60.0);
    harness[blue.0].crash();
    harness.show();
    assert_eq!(row(&mut harness), [RED, GREEN]);
    harness.release_button(LEFT);
    assert_eq!(read(&mut harness, green.0).as_deref(), Some(&b"hello"[..]));
}

#[test]
fn a_drag_without_a_source_is_only_for_its_own_program() {
    let (mut harness, [red, blue]) = two("private");
    harness.point(50.0, 60.0);
    harness.press_button(LEFT);
    harness[red.0].start_carrying_privately(red.1);
    harness.settle();
    harness.point(150.0, 60.0);
    harness.release_button(LEFT);
    assert_eq!(harness[blue.0].take_carry_events(), []);
    assert!(has_focus(&harness, red));

    harness.point(50.0, 60.0);
    harness.press_button(LEFT);
    harness[red.0].start_carrying_privately(red.1);
    harness.settle();
    harness.point(60.0, 60.0);
    harness.release_button(LEFT);
    let events = harness[red.0].take_carry_events();
    let entered = CarryEvent::Entered(Place::Main(red.1), (50.0, 60.0), Vec::new());
    assert!(events.contains(&entered), "{events:?}");
    assert!(events.contains(&CarryEvent::Dropped), "{events:?}");
}

#[test]
fn only_the_program_with_the_pressed_button_can_begin_a_drag() {
    let (mut harness, [red, blue]) = two("press");
    harness.point(150.0, 60.0);
    harness.press_button(LEFT);
    harness.release_button(LEFT);
    let contents = [(TEXT, Written::from("hello"))];
    harness[blue.0].start_carrying(blue.1, &contents, None);
    harness.settle();
    harness.point(50.0, 60.0);
    harness.press_button(LEFT);
    harness[blue.0].start_carrying(blue.1, &contents, None);
    harness.settle();
    harness.release_button(LEFT);
    assert_eq!(harness[red.0].take_carry_events(), []);
    assert!(harness[red.0].pointer().is_some());
}

/// Lets a user and three clients do things in any order, and checks that
/// everything still works after that.
fn play(input: &mut Unstructured<'_>) -> Result<()> {
    let name = format!("play-{:?}", std::thread::current().id());
    let (mut harness, windows) = three(&name, "dragging.raise_after_ms = 50");
    let mut ended = [false; 3];
    let mut held = false;
    for _ in 0..input.int_in_range(1..=25)? {
        let index = input.choose_index(3)?;
        let (client, window) = windows[index];
        let contents = [(TEXT, Written::from("hello"))];
        match input.int_in_range(0..=11)? {
            0..=2 => {
                let x = *input.choose(&[1.0, 50.0, 100.0, 150.0, 199.0])?;
                let y = *input.choose(&[1.0, 60.0, 119.0])?;
                harness.point(x, y);
            }
            3 | 4 => {
                held = !held;
                match held {
                    true => harness.press_button(LEFT),
                    false => harness.release_button(LEFT),
                }
            }
            5 | 6 if !ended[index] => {
                harness[client].start_carrying(window, &contents, None);
            }
            7 if !ended[index] => harness[client].start_carrying_privately(window),
            8 if !ended[index] && input.ratio(1, 3)? => {
                ended[index] = true;
                harness[client].crash();
            }
            9 => harness.tap(&[ESCAPE]),
            10 => harness.act(Action::ShowWorkspace(WorkspaceRef::Next)),
            _ => harness.advance(millis(input.int_in_range(1..=400)?)),
        }
        if input.arbitrary()? {
            harness.settle();
        }
    }
    harness.settle();
    if held {
        harness.release_button(LEFT);
    }
    harness.act(Action::ShowWorkspace(WorkspaceRef::Number(1)));
    harness.show();
    let source = open(&mut harness, WHITE);
    let target = open(&mut harness, BLACK);
    harness.show();
    carry(&mut harness, source, (50.0, 60.0));
    harness.point(150.0, 60.0);
    harness.release_button(LEFT);
    assert_eq!(read(&mut harness, target.0).as_deref(), Some(&b"hello"[..]));
    Ok(())
}

#[test]
fn no_order_of_drags_and_ends_leaves_something_broken() {
    arbtest::arbtest(play).budget_ms(1_000);
}
