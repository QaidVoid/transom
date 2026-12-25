//! Lets the Wayland conformance suite run Transom without a display.
//!
//! The suite loads this library, starts a compositor for every test and talks to
//! it as a client. The compositor has a thread of its own. The bindings of the
//! suite and the one function that asks a window for its number need unsafe
//! code, which is why this crate is no part of the workspace.

use std::{
    collections::HashMap,
    io,
    os::{
        fd::{AsRawFd, OwnedFd, RawFd},
        unix::net::UnixStream,
    },
    path::Path,
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use transom::{
    gl::Device,
    headless::{ClientId, Headless, VirtualOutput},
    trust::Source,
};
use transom_core::{Action, Anchor, FloatCommand, Origin, Spot};
use wayland_sys::{
    client::{wayland_client_handle, wl_display, wl_proxy},
    common::{wl_fixed_t, wl_fixed_to_double},
    ffi_dispatch,
};
use wlcs::{
    Wlcs, extension_list,
    ffi_display_server_api::{
        WlcsExtensionDescriptor, WlcsIntegrationDescriptor, WlcsServerIntegration,
    },
    ffi_wrappers::wlcs_server,
    wlcs_server_integration,
};

wlcs_server_integration!(Server);

static EXTENSIONS: &[WlcsExtensionDescriptor] = extension_list!(
    ("ext_data_control_manager_v1", 1),
    ("ext_foreign_toplevel_image_capture_source_manager_v1", 1),
    ("ext_foreign_toplevel_list_v1", 1),
    ("ext_image_copy_capture_manager_v1", 1),
    ("ext_output_image_capture_source_manager_v1", 1),
    ("wl_compositor", 6),
    ("wl_data_device_manager", 3),
    ("wl_output", 4),
    ("wl_seat", 10),
    ("wl_shm", 2),
    ("wl_subcompositor", 1),
    ("wp_fractional_scale_manager_v1", 1),
    ("wp_viewporter", 1),
    ("xdg_wm_base", 7),
    ("zwlr_foreign_toplevel_manager_v1", 3),
    ("zwlr_layer_shell_v1", 5),
    ("zwlr_virtual_pointer_manager_v1", 2),
    ("zwp_input_method_manager_v2", 1),
    ("zwp_pointer_constraints_v1", 1),
    ("zwp_primary_selection_device_manager_v1", 1),
    ("zwp_relative_pointer_manager_v1", 1),
    ("zwp_text_input_manager_v3", 1),
    ("zxdg_decoration_manager_v1", 2),
    ("zxdg_output_manager_v1", 3),
);

static DESCRIPTOR: WlcsIntegrationDescriptor = WlcsIntegrationDescriptor {
    version: 1,
    num_extensions: EXTENSIONS.len(),
    supported_extensions: EXTENSIONS.as_ptr(),
};

const OUTPUT: VirtualOutput = VirtualOutput {
    position: (0, 0),
    width: 1280,
    height: 1024,
    scale: 1.0,
    refresh: 1_000_000,
};

/// How long the compositor waits for the suite before it looks after its
/// clients again.
const TURN: Duration = Duration::from_millis(1);

/// How long the output may take to show the latest state.
const PATIENCE: Duration = Duration::from_millis(100);

/// Something that the suite wants from the compositor.
enum Wish {
    /// A client is at the other end of this stream. The suite knows it by the
    /// number of its own end.
    Connect(UnixStream, RawFd),
    /// The window of this client with this surface goes to a place. Nobody can
    /// place a panel, so nothing happens to one.
    Place(RawFd, u32, (i32, i32)),
    /// The pointer goes to a place.
    Point(f64, f64),
    /// The pointer moves by a distance.
    Push(f64, f64),
    /// A button of the mouse goes down or up.
    Button(u32, bool),
}

/// The way to the thread of the compositor.
#[derive(Clone)]
struct Line(Sender<(Wish, Sender<()>)>);

impl Line {
    /// Asks for something and waits until it is done, so nothing that the client
    /// does next can come before it.
    fn ask(&self, wish: Wish) {
        let (done, is_done) = mpsc::channel();
        self.0.send((wish, done)).expect("the compositor runs");
        is_done.recv().expect("the compositor goes on");
    }
}

/// A compositor that a test talks to.
struct Server {
    running: Option<(Line, JoinHandle<()>)>,
}

impl Server {
    fn line(&self) -> &Line {
        let running = self.running.as_ref();
        &running.expect("the compositor was started").0
    }
}

impl Wlcs for Server {
    type Pointer = Pointer;
    type Touch = Touch;

    fn new() -> Self {
        Self { running: None }
    }

    fn start(&mut self) {
        let (wishes, received) = mpsc::channel();
        let thread = thread::spawn(move || run(&received));
        self.running = Some((Line(wishes), thread));
    }

    fn stop(&mut self) {
        if let Some((line, thread)) = self.running.take() {
            drop(line);
            thread.join().expect("the compositor ends without a panic");
        }
    }

    fn create_client_socket(&self) -> io::Result<OwnedFd> {
        let (ours, theirs) = UnixStream::pair()?;
        self.line().ask(Wish::Connect(ours, theirs.as_raw_fd()));
        Ok(theirs.into())
    }

    fn position_window_absolute(
        &self,
        display: *mut wl_display,
        surface: *mut wl_proxy,
        x: i32,
        y: i32,
    ) {
        let client = unsafe { ffi_dispatch!(wayland_client_handle(), wl_display_get_fd, display) };
        let surface = unsafe { ffi_dispatch!(wayland_client_handle(), wl_proxy_get_id, surface) };
        self.line().ask(Wish::Place(client, surface, (x, y)));
    }

    fn create_pointer(&mut self) -> Option<Pointer> {
        Some(Pointer(self.line().clone()))
    }

    fn create_touch(&mut self) -> Option<Touch> {
        Some(Touch)
    }

    fn get_descriptor(&self) -> &WlcsIntegrationDescriptor {
        &DESCRIPTOR
    }
}

/// The mouse.
struct Pointer(Line);

impl wlcs::Pointer for Pointer {
    fn move_absolute(&mut self, x: wl_fixed_t, y: wl_fixed_t) {
        self.0
            .ask(Wish::Point(wl_fixed_to_double(x), wl_fixed_to_double(y)));
    }

    fn move_relative(&mut self, x: wl_fixed_t, y: wl_fixed_t) {
        self.0
            .ask(Wish::Push(wl_fixed_to_double(x), wl_fixed_to_double(y)));
    }

    fn button_up(&mut self, button: i32) {
        self.0.ask(Wish::Button(button.cast_unsigned(), false));
    }

    fn button_down(&mut self, button: i32) {
        self.0.ask(Wish::Button(button.cast_unsigned(), true));
    }
}

/// A touchscreen that nobody touches, because Transom does not support one yet.
/// The suite crashes without any.
struct Touch;

impl wlcs::Touch for Touch {
    fn touch_down(&mut self, _: wl_fixed_t, _: wl_fixed_t) {}

    fn touch_move(&mut self, _: wl_fixed_t, _: wl_fixed_t) {}

    fn touch_up(&mut self) {}
}

fn run(wishes: &Receiver<(Wish, Sender<()>)>) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("config.stav");
    let config = transom_config::load(&path).unwrap_or_else(|error| panic!("{error}"));
    let device = Device::software().unwrap_or_else(|error| panic!("{error}"));
    let mut compositor = Headless::new(&device).expect("the compositor starts");
    compositor.configure(&config, Duration::ZERO);
    compositor.add_output(OUTPUT);
    let (start, mut clients) = (Instant::now(), HashMap::new());
    loop {
        let wish = wishes.recv_timeout(TURN);
        let (wish, done) = match wish {
            Err(RecvTimeoutError::Disconnected) => break,
            Ok(wish) => wish,
            Err(RecvTimeoutError::Timeout) => {
                let now = start.elapsed();
                compositor.dispatch(now).expect("the compositor goes on");
                continue;
            }
        };
        show(&mut compositor, start);
        fulfill(&mut compositor, &mut clients, wish, start.elapsed());
        show(&mut compositor, start);
        done.send(()).expect("the suite waits");
    }
}

/// Lets the output show the latest state, because the pointer hits only what can
/// be seen. A client that never comes to rest does not hold this up for long.
fn show(compositor: &mut Headless, start: Instant) {
    let end = start.elapsed() + PATIENCE;
    loop {
        let now = start.elapsed();
        compositor.dispatch(now).expect("the compositor goes on");
        if compositor.is_idle() || now > end {
            break;
        }
        thread::sleep(TURN / 4);
    }
}

fn fulfill(
    compositor: &mut Headless,
    clients: &mut HashMap<RawFd, ClientId>,
    wish: Wish,
    now: Duration,
) {
    match wish {
        Wish::Connect(stream, name) => {
            let client = compositor.connect(stream, Source::Ordinary);
            clients.insert(name, client.expect("a client can connect"));
        }
        Wish::Place(client, surface, (x, y)) => {
            let Some(window) = compositor.window_of(&clients[&client], surface) else {
                return;
            };
            let spot = Spot {
                x: Anchor::Start(x),
                y: Anchor::Start(y),
                size: None,
            };
            let action = Action::Float {
                window: Some(window),
                command: FloatCommand::Place(spot),
            };
            compositor.act(action, Origin::User);
        }
        Wish::Point(x, y) => compositor.move_pointer(x, y, now),
        Wish::Push(x, y) => compositor.push_pointer((x, y), (x, y), now),
        Wish::Button(code, is_pressed) => compositor.button(code, is_pressed, now),
    }
}
