//! What a client can do to the compositor and to the other clients: nothing.

use std::{fs, path::Path, time::Duration};

use transom_core::{Action, WindowRef};
use transom_test::{Argument, ClientId, Harness, Hostile, Place, VirtualOutput, Window};

const A: u32 = 30;
const RED: [u8; 3] = [255, 0, 0];

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 300,
    height: 200,
    scale: 1.0,
    refresh: 60_000,
};

fn start(name: &str) -> Harness {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("hostile-{name}.stav"));
    let text = "layout { usual = tile, border = 0, gaps { inner = 0, outer = 0 } }";
    fs::write(&path, text).expect("the directory for tests can be written");
    let config = transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"));
    let mut harness = Harness::new(OUTPUT);
    harness.configure(&config);
    harness
}

fn draw(harness: &mut Harness, (client, window): (ClientId, Window)) {
    harness.settle();
    let size = harness[client].configure(window).expect("it is configured");
    harness[client].acknowledge(window);
    harness[client].draw(window, size.width.max(1), size.height.max(1), RED);
    harness.settle();
}

fn open(harness: &mut Harness) -> (ClientId, Window) {
    let client = harness.connect();
    let window = harness[client].open_window();
    draw(harness, (client, window));
    (client, window)
}

/// Whether a client that behaves still gets its window shown, the focus and the
/// keys, and whether nothing is left of the others.
fn check(harness: &mut Harness, (client, window): (ClientId, Window)) {
    harness.advance(Duration::from_secs(30));
    harness.point(150.0, 100.0);
    harness.act(Action::FocusWindow(WindowRef::Last));
    draw(harness, (client, window));
    harness.show();
    assert_eq!(harness[client].keyboard_focus(), Some(Place::Main(window)));
    harness[client].take_typed();
    harness.tap(&[A]);
    assert_eq!(harness[client].take_typed(), "a");
    let picture = harness.visible(harness.first_output());
    for place in [(0, 0), (299, 199)] {
        assert_eq!(picture.pixel(place.0, place.1)[..3], RED);
    }
}

#[test]
fn no_order_of_requests_disturbs_the_other_clients() {
    arbtest::arbtest(|input| {
        let mut harness = start("random");
        let good = open(&mut harness);
        harness.disturb(input);
        check(&mut harness, good);
        Ok(())
    })
    .size_min(1 << 10)
    .size_max(1 << 14)
    .budget_ms(4_000);
}

#[test]
fn a_client_whose_waiting_change_breaks_a_rule_is_not_heard_again() {
    let mut harness = start("waiting");
    let good = open(&mut harness);
    let mut client = harness.connect_hostile();
    let surface = client.open_window();
    harness.settle();
    client.read();
    client.show_first(10, 10);
    draw(&mut harness, good);
    let other = harness.connect();
    let window = harness[other].open_window();
    draw(&mut harness, (other, window));
    client.read();
    let viewporter = client.bind("wp_viewporter");
    let arguments = vec![Argument::Number(surface)];
    let viewport = client.request(viewporter, "get_viewport", arguments);
    let viewport = viewport.expect("the request creates something");
    let source = [0, 0, 1_000 << 8, 1_000 << 8].map(Argument::Number);
    client.request(viewport, "set_source", source.into());
    client.show_first(10, 10);
    harness.settle();
    client.bind("wl_shm");
    harness.settle();
    client.read();
    assert!(!client.is_connected());
    let error = client.error().unwrap_or_default();
    assert!(error.contains("source rectangle"), "{error}");
    harness[other].close(window);
    check(&mut harness, good);
}

/// Lets a client do something many times until it is disconnected. Returns why
/// and how often it could.
fn repeat(harness: &mut Harness, mut act: impl FnMut(&mut Hostile)) -> (String, u32) {
    let mut client = harness.connect_hostile();
    let mut times = 0;
    while client.is_connected() && times < 100_000 {
        for _ in 0..10 {
            act(&mut client);
            times += 1;
        }
        harness.settle();
        client.read();
    }
    (client.error().unwrap_or_default().to_owned(), times)
}

#[test]
fn a_client_that_takes_too_much_is_disconnected() {
    let mut harness = start("greedy");
    let good = open(&mut harness);
    let mut compositor = None;
    let (error, times) = repeat(&mut harness, |client| {
        let compositor = *compositor.get_or_insert_with(|| client.bind("wl_compositor"));
        client.request(compositor, "create_surface", Vec::new());
    });
    assert!(error.contains("wl_surface"), "{error}");
    assert!((4_000..10_000).contains(&times), "{times}");

    let mut compositor = None;
    let (error, _) = repeat(&mut harness, |client| {
        let compositor = *compositor.get_or_insert_with(|| client.bind("wl_compositor"));
        client.request(compositor, "create_region", Vec::new());
    });
    assert!(error.contains("objects"), "{error}");

    let (error, _) = repeat(&mut harness, |client| {
        client.buffer(4, 4);
    });
    assert!(error.contains("wl_buffer"), "{error}");
    check(&mut harness, good);
}

#[test]
fn a_window_cannot_be_two_dialogs() {
    let mut harness = start("dialogs");
    let mut client = harness.connect_hostile();
    client.open_window();
    let window = client.first("xdg_toplevel").expect("it has a window");
    let dialogs = client.bind("xdg_wm_dialog_v1");
    let mut mark = |client: &mut Hostile| {
        client.request(dialogs, "get_xdg_dialog", vec![Argument::Number(window)]);
        harness.settle();
        client.read();
    };
    mark(&mut client);
    assert!(client.is_connected());
    mark(&mut client);
    assert!(!client.is_connected());
}

#[test]
fn a_client_that_never_answers_cannot_fill_the_memory() {
    let mut harness = start("silent");
    let good = open(&mut harness);
    let mut client = harness.connect_hostile();
    client.open_window();
    harness.settle();
    client.read();
    client.show_first(10, 10);
    harness.settle();
    let window = client.first("xdg_toplevel").expect("it has a window");
    let mut turns = 0;
    while client.is_connected() && turns < 20_000 {
        for request in ["set_maximized", "unset_maximized"] {
            client.request(window, request, Vec::new());
            harness.settle();
            client.read();
        }
        turns += 1;
    }
    let error = client.error().unwrap_or_default();
    assert!(error.contains("configures"), "{error}");
    check(&mut harness, good);
}

/// Lets a client read everything that waits for it. Returns how many bytes that
/// were.
fn read_all(harness: &mut Harness, client: &mut Hostile) -> usize {
    let mut bytes = 0;
    loop {
        harness.settle();
        match client.read() {
            0 => return bytes,
            more => bytes += more,
        }
    }
}

#[test]
fn a_client_that_does_not_listen_for_a_while_stays_connected() {
    let mut harness = start("busy");
    let mut client = harness.connect_hostile();
    client.open_window();
    let seat = client.bind("wl_seat");
    client.request(seat, "get_pointer", Vec::new());
    harness.settle();
    client.read();
    client.show_first(300, 200);
    harness.show();
    client.read();
    let move_often = |harness: &mut Harness, times: u32| {
        for time in 0..times {
            harness.point(f64::from(time % 2) + 10.0, 10.0);
        }
    };
    move_often(&mut harness, 10_000);
    let bytes = read_all(&mut harness, &mut client);
    assert!(client.is_connected());
    assert!(bytes > 250_000, "{bytes}");
    move_often(&mut harness, 60_000);
    read_all(&mut harness, &mut client);
    assert!(!client.is_connected());
}
