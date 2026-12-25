//! Pinned windows that go from one output to another.

use std::{fs, path::Path, time::Duration};

use transom_core::{Action, OutputId, OutputRef, PinTo, WorkspaceRef};
use transom_test::{ClientId, Harness, Picture, VirtualOutput, Window};

const RED: [u8; 4] = [255, 0, 0, 255];

const LEFT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 200,
    height: 120,
    scale: 1.0,
    refresh: 60_000,
};

/// Smaller, faster and with another scale.
const RIGHT: VirtualOutput = VirtualOutput {
    position: (200, 0),
    width: 180,
    height: 150,
    scale: 1.5,
    refresh: 144_000,
};

fn start(name: &str, layout: &str) -> (Harness, [OutputId; 2]) {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("pins-{name}.stav"));
    let text =
        format!("layout {{ usual = {layout}, border = 0, gaps {{ inner = 0, outer = 0 }} }}");
    fs::write(&path, text).expect("the directory for tests can be written");
    let config = transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"));
    let mut harness = Harness::new(LEFT);
    harness.configure(&config);
    let outputs = [harness.first_output(), harness.add_output(RIGHT)];
    (harness, outputs)
}

/// Opens a red window that every workspace shows.
fn open_pinned(harness: &mut Harness) -> (ClientId, Window) {
    let client = harness.connect();
    let window = harness[client].open_window();
    draw(harness, (client, window));
    harness.act(Action::TogglePin {
        window: None,
        to: PinTo::Everywhere,
    });
    harness.show();
    (client, window)
}

fn draw(harness: &mut Harness, (client, window): (ClientId, Window)) {
    harness.settle();
    let size = harness[client].configure(window).expect("it is configured");
    harness[client].acknowledge(window);
    let side = |length: i32| if length == 0 { 60 } else { length };
    harness[client].draw(window, side(size.width), side(size.height), [255, 0, 0]);
    harness.settle();
}

fn choose(harness: &mut Harness, output: OutputId) {
    let workspace = WorkspaceRef::On(OutputRef::Id(output));
    harness.act(Action::ShowWorkspace(workspace));
}

fn is_red(picture: &Picture) -> bool {
    let (width, height) = picture.size();
    let mut places = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
    places.any(|(x, y)| picture.pixel(x, y) == RED)
}

/// Lets time pass and looks at both outputs after every millisecond. The window
/// is never on both. Returns for how long it was on none.
fn watch(harness: &mut Harness, outputs: [OutputId; 2], millis: u32) -> u32 {
    let mut missing = 0;
    for _ in 0..millis {
        harness.advance(Duration::from_millis(1));
        match outputs.map(|output| is_red(&harness.visible(output))) {
            [true, true] => panic!("the window is on both outputs"),
            [false, false] => missing += 1,
            _ => {}
        }
    }
    missing
}

#[test]
fn a_window_that_changes_outputs_is_never_on_both() {
    let (mut harness, outputs) = start("both", "floating");
    open_pinned(&mut harness);
    for (round, target) in outputs.into_iter().rev().cycle().take(8).enumerate() {
        let pause = u32::try_from(round).expect("there are few rounds") * 3;
        watch(&mut harness, outputs, 20 + pause);
        choose(&mut harness, target);
        let missing = watch(&mut harness, outputs, 60);
        assert!(missing <= 17 + 7 + 1, "it was away for {missing} ms");
        assert!(is_red(&harness.visible(target)));
    }
}

#[test]
fn a_window_that_goes_back_and_forth_quickly_ends_where_the_user_is() {
    let (mut harness, outputs) = start("quick", "floating");
    open_pinned(&mut harness);
    for pause in [1, 2, 5, 9, 3, 1, 1, 14, 4] {
        choose(&mut harness, outputs[1]);
        watch(&mut harness, outputs, pause);
        choose(&mut harness, outputs[0]);
        watch(&mut harness, outputs, pause);
    }
    choose(&mut harness, outputs[1]);
    watch(&mut harness, outputs, 60);
    assert!(is_red(&harness.visible(outputs[1])));
}

#[test]
fn a_window_does_not_wait_for_ever_for_the_output_that_it_leaves() {
    let (mut harness, outputs) = start("late", "floating");
    open_pinned(&mut harness);
    harness.delay(outputs[0], 60);
    choose(&mut harness, outputs[1]);
    watch(&mut harness, outputs, 100);
    assert!(!is_red(&harness.visible(outputs[1])));
    harness.advance(Duration::from_millis(100));
    assert!(is_red(&harness.visible(outputs[1])));

    let (mut harness, outputs) = start("gone", "floating");
    open_pinned(&mut harness);
    harness.delay(outputs[0], 60);
    choose(&mut harness, outputs[1]);
    harness.advance(Duration::from_millis(5));
    harness.remove_output(outputs[0]);
    harness.advance(Duration::from_millis(20));
    assert!(is_red(&harness.visible(outputs[1])));
}

#[test]
fn a_pinned_tile_is_told_its_size_on_the_other_output_once() {
    let (mut harness, outputs) = start("tile", "tile");
    let (client, window) = open_pinned(&mut harness);
    draw(&mut harness, (client, window));
    let before = harness[client].configures(window).len();
    choose(&mut harness, outputs[1]);
    draw(&mut harness, (client, window));
    let missing = watch(&mut harness, outputs, 60);
    assert!(missing <= 17 + 7 + 1, "it was away for {missing} ms");
    let sizes = &harness[client].configures(window)[before..];
    let sizes: Vec<_> = sizes.iter().map(|it| (it.width, it.height)).collect();
    assert_eq!(sizes, [(120, 100)]);
    assert!(is_red(&harness.visible(outputs[1])));
}
