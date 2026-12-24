//! How large clients draw their windows, and what they are told for that.

use std::{fs, path::Path};

use transom_core::{Action, OutputRef, WorkspaceRef};
use transom_test::{
    Anchor, ClientId, ConstraintAdjustment, Edges, Gravity, Harness, KeyboardInteractivity, Layer,
    PanelWish, Place, Position, VirtualOutput, Window,
};

const LEFT: u32 = 0x110;
const SUPER: u32 = 125;

const RED: [[u8; 3]; 2] = [[255, 0, 0], [200, 0, 0]];
const BLUE: [[u8; 3]; 2] = [[0, 0, 255], [0, 0, 200]];
const GREEN: [[u8; 3]; 2] = [[0, 255, 0], [0, 200, 0]];
const GRAY: [[u8; 3]; 2] = [[250, 250, 250], [200, 200, 200]];

/// What is seen where there is no window.
const BACKGROUND: [u8; 3] = [0, 0, 0];

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 300,
    height: 200,
    scale: 1.0,
    refresh: 60_000,
};

const BAR: PanelWish = PanelWish {
    layer: Layer::Top,
    size: (0, 10),
    edges: Edges::Top.union(Edges::Left).union(Edges::Right),
    zone: 10,
    zone_edge: None,
    margins: [0; 4],
    keyboard: KeyboardInteractivity::None,
};

const MENU: Position = Position {
    size: (40, 40),
    area: ((10, 10), (1, 1)),
    anchor: Anchor::BottomRight,
    gravity: Gravity::BottomRight,
    adjustments: ConstraintAdjustment::None,
    is_reactive: false,
};

/// Uses a configuration that is written like the one of a user.
fn start(name: &str, output: VirtualOutput, text: &str) -> Harness {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("scales-{name}.stav"));
    let text = format!("layout {{ gaps.inner = 0, {text} }}");
    let text = format!("{text}\nbinds.\"Mod+MouseLeft\" = drag_to_move\n");
    fs::write(&path, text).expect("the directory for tests can be written");
    let config = transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"));
    let mut harness = Harness::new(output);
    harness.configure(&config);
    harness
}

fn open(harness: &mut Harness, client: ClientId) -> Window {
    let window = harness[client].open_window();
    harness[client].ask_for_scale(Place::Main(window));
    harness.settle();
    window
}

/// Draws a window as the compositor wants it.
fn obey(harness: &mut Harness, client: ClientId, window: Window, colors: [[u8; 3]; 2]) {
    let size = harness[client].configure(window).expect("it is configured");
    harness[client].acknowledge(window);
    harness[client].draw_exactly(window, (size.width, size.height), colors);
    harness.settle();
}

#[test]
fn a_new_window_knows_its_scale_before_it_draws() {
    for (scale, whole) in [(1.0, None), (1.25, Some(2)), (1.5, Some(2)), (2.0, Some(2))] {
        let output = VirtualOutput { scale, ..OUTPUT };
        let mut harness = start("first", output, "usual = tile");
        let client = harness.connect();
        let window = open(&mut harness, client);
        let place = Place::Main(window);
        assert_eq!(harness[client].exact_scale(place), Some(scale));
        assert_eq!(harness[client].buffer_scale(place), whole, "{scale}");
        assert_eq!(harness[client].outputs_of(place), [0; 0]);
        obey(&mut harness, client, window, RED);
        harness.show();
        assert_eq!(harness[client].outputs_of(place), [0]);
    }
}

#[test]
fn everything_that_belongs_to_a_window_has_its_scale() {
    let output = VirtualOutput {
        scale: 1.5,
        ..OUTPUT
    };
    let mut harness = start("parts", output, "usual = tile");
    let client = harness.connect();
    let window = open(&mut harness, client);
    obey(&mut harness, client, window, RED);
    harness[client].add_child(window, (10, 10), (20, 20), BLUE[0]);
    harness[client].commit(window);
    let popup = harness[client].open_popup(Place::Main(window), MENU, None);
    let panel = harness[client].open_panel(None, BAR);
    harness.settle();
    for place in [
        Place::Child(window),
        Place::Popup(popup),
        Place::Panel(panel),
    ] {
        harness[client].ask_for_scale(place);
        harness.settle();
        assert_eq!(harness[client].exact_scale(place), Some(1.5), "{place:?}");
        assert_eq!(harness[client].buffer_scale(place), Some(2), "{place:?}");
    }
    harness[client].draw_popup(popup, BLUE[0]);
    harness.settle();
    for place in [Place::Child(window), Place::Popup(popup)] {
        assert_eq!(harness[client].outputs_of(place), [0], "{place:?}");
    }
}

#[test]
fn a_window_on_two_outputs_has_the_larger_scale() {
    let mut harness = start("two", OUTPUT, "usual = floating, border = 0");
    harness.add_output(VirtualOutput {
        position: (300, 0),
        scale: 1.75,
        ..OUTPUT
    });
    let client = harness.connect();
    let window = open(&mut harness, client);
    let place = Place::Main(window);
    harness[client].acknowledge(window);
    harness[client].draw_exactly(window, (100, 100), RED);
    harness.show();
    let known = |harness: &Harness| {
        let client = &harness[client];
        (client.outputs_of(place), client.exact_scale(place))
    };
    assert_eq!(known(&harness), (vec![0], Some(1.0)));

    harness.point(150.0, 100.0);
    harness.press(SUPER);
    harness.press_button(LEFT);
    harness.point(290.0, 100.0);
    harness.show();
    assert_eq!(known(&harness), (vec![0, 1], Some(1.75)));

    harness.point(400.0, 60.0);
    harness.release_button(LEFT);
    harness.release(SUPER);
    harness.show();
    assert_eq!(known(&harness), (vec![1], Some(1.75)));

    harness.act(Action::ShowWorkspace(WorkspaceRef::Next));
    harness.show();
    assert_eq!(known(&harness), (vec![], Some(1.75)));
}

#[test]
fn a_menu_follows_its_window_to_another_output() {
    let mut harness = start("menu", OUTPUT, "usual = floating, border = 0");
    harness.add_output(VirtualOutput {
        position: (300, 0),
        scale: 1.5,
        ..OUTPUT
    });
    let client = harness.connect();
    let window = open(&mut harness, client);
    harness[client].acknowledge(window);
    harness[client].draw_exactly(window, (100, 100), RED);
    harness.settle();
    let popup = harness[client].open_popup(Place::Main(window), MENU, None);
    harness.settle();
    harness[client].draw_popup(popup, BLUE[0]);
    harness.show();
    let place = Place::Popup(popup);
    assert_eq!(harness[client].outputs_of(place), [0]);

    harness.act(Action::SendWorkspaceToOutput {
        workspace: WorkspaceRef::Current,
        output: OutputRef::Next,
    });
    harness.show();
    assert_eq!(harness[client].outputs_of(place), [1]);
    assert_eq!(harness[client].buffer_scale(place), Some(2));
}

#[test]
fn the_cursor_of_a_client_has_the_scale_of_the_output_below_it() {
    let mut harness = start("cursor", OUTPUT, "usual = floating, border = 0");
    harness.add_output(VirtualOutput {
        position: (300, 0),
        scale: 2.0,
        ..OUTPUT
    });
    let client = harness.connect();
    let window = open(&mut harness, client);
    harness[client].acknowledge(window);
    harness[client].draw_exactly(window, (100, 100), RED);
    harness.show();
    harness.point(150.0, 100.0);
    harness[client].draw_cursor(16, BLUE[0], (0, 0));
    harness.settle();
    assert_eq!(harness[client].outputs_of(Place::Cursor), [0]);

    harness.press(SUPER);
    harness.press_button(LEFT);
    harness.point(380.0, 60.0);
    harness.release_button(LEFT);
    harness.release(SUPER);
    harness.show();
    harness[client].draw_cursor(16, BLUE[0], (0, 0));
    harness.settle();
    assert_eq!(harness[client].outputs_of(Place::Cursor), [1]);
    assert_eq!(harness[client].buffer_scale(Place::Cursor), Some(2));
}

#[test]
fn clients_know_the_logical_place_and_size_of_outputs() {
    let mut harness = start("logical", OUTPUT, "usual = tile");
    harness.add_output(VirtualOutput {
        position: (300, 40),
        scale: 1.25,
        ..OUTPUT
    });
    let client = harness.connect();
    harness.settle();
    assert_eq!(harness[client].output_area(0), ((0, 0), (300, 200)));
    assert_eq!(harness[client].output_area(1), ((300, 40), (240, 160)));
}

/// The columns of a row that one window covers. They have the two colors in
/// turn, or the picture was stretched.
fn columns(row: &[[u8; 3]], colors: [[u8; 3]; 2]) -> std::ops::Range<usize> {
    let is_own = |color: &[u8; 3]| colors.contains(color);
    let start = row.iter().position(is_own).expect("the window is seen");
    let own = row[start..].iter().take_while(|color| is_own(color));
    let end = start + own.count();
    assert!(
        !row[end..].iter().any(is_own),
        "the window is in two places"
    );
    let is_stretched = row[start..end].windows(2).any(|pair| pair[0] == pair[1]);
    assert!(!is_stretched, "a column is there twice or is missing");
    start..end
}

/// Looks at four windows in a row, which begin at `start_at`.
fn check_row(scale: f64, width: u16, border: usize, start_at: u16) {
    let what = format!("a width of {width} at {scale} with a line of {border}");
    let output = VirtualOutput {
        width: 400,
        scale,
        ..OUTPUT
    };
    let layout =
        format!("scroller.default_width = px({width}), border = {border}, gaps.outer = {start_at}");
    let mut harness = start("exact", output, &layout);
    let client = harness.connect();
    let colors = [RED, BLUE, GREEN, GRAY];
    let windows = colors.map(|colors| {
        let window = open(&mut harness, client);
        obey(&mut harness, client, window, colors);
        window
    });
    for (window, colors) in windows.into_iter().zip(colors) {
        obey(&mut harness, client, window, colors);
    }
    harness.show();
    let picture = harness.picture();
    let row = (0..usize::from(output.width)).map(|x| {
        let [r, g, b, _] = picture.pixel(x, 100);
        [r, g, b]
    });
    let row: Vec<_> = row.collect();
    let columns = colors.map(|colors| columns(&row, colors));
    for (columns, colors) in columns.iter().zip(colors).skip(1) {
        assert_eq!(row[columns.start], colors[0], "the start is cut: {what}");
    }
    for pair in columns.windows(2) {
        let between = &row[pair[0].end..pair[1].start];
        assert!(!between.contains(&BACKGROUND), "a gap: {what}");
        let is_right = (2 * border..=4 * border + 1).contains(&between.len());
        assert!(is_right, "{} pixels: {what}", between.len());
    }
    let edge = (f64::from(start_at + 4 * width) * scale).round();
    let seen = row.iter().rposition(|color| *color != BACKGROUND);
    let end = seen.expect("the windows are seen") + 1;
    assert!((edge - end as f64).abs() < 0.5, "it ends at {end}: {what}");
    let line = end - columns[3].end;
    assert!(line >= border.min(1), "the line is covered: {what}");
}

#[test]
fn pictures_are_not_stretched_and_neighbors_touch_at_every_scale() {
    for scale in [1.25, 1.5, 1.75] {
        for width in (40..=43).chain(50..=53) {
            for border in 0..=2 {
                check_row(scale, width, border, 0);
            }
        }
    }
    check_row(1.25, 40, 1, 1);
}
