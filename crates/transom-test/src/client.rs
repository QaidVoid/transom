use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fs::File,
    io::{self, Write},
    net::Shutdown,
    os::{
        fd::{AsFd, OwnedFd},
        unix::{
            fs::FileExt,
            net::{UnixListener, UnixStream},
        },
    },
    time::Duration,
};

use rustix::fs::{MemfdFlags, memfd_create};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum,
    backend::WaylandError,
    delegate_noop, event_created_child,
    protocol::{
        wl_buffer::{self, WlBuffer},
        wl_callback::{self, WlCallback},
        wl_compositor::WlCompositor,
        wl_keyboard::{self, WlKeyboard},
        wl_pointer::{self, WlPointer},
        wl_region::WlRegion,
        wl_registry::{self, WlRegistry},
        wl_seat::WlSeat,
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_subcompositor::WlSubcompositor,
        wl_subsurface::WlSubsurface,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::{
    wp::{
        commit_timing::v1::client::{
            wp_commit_timer_v1::WpCommitTimerV1,
            wp_commit_timing_manager_v1::WpCommitTimingManagerV1,
        },
        cursor_shape::v1::client::{
            wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
            wp_cursor_shape_manager_v1::WpCursorShapeManagerV1,
        },
        fifo::v1::client::{wp_fifo_manager_v1::WpFifoManagerV1, wp_fifo_v1::WpFifoV1},
        keyboard_shortcuts_inhibit::zv1::client::{
            zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1,
            zwp_keyboard_shortcuts_inhibitor_v1::{self, ZwpKeyboardShortcutsInhibitorV1},
        },
        linux_dmabuf::zv1::client::{
            zwp_linux_buffer_params_v1::{self, Flags, ZwpLinuxBufferParamsV1},
            zwp_linux_dmabuf_feedback_v1::{self, ZwpLinuxDmabufFeedbackV1},
            zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
        },
        linux_drm_syncobj::v1::client::{
            wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1,
            wp_linux_drm_syncobj_surface_v1::WpLinuxDrmSyncobjSurfaceV1,
            wp_linux_drm_syncobj_timeline_v1::WpLinuxDrmSyncobjTimelineV1,
        },
        presentation_time::client::{
            wp_presentation::WpPresentation,
            wp_presentation_feedback::{self, Kind, WpPresentationFeedback},
        },
        security_context::v1::client::{
            wp_security_context_manager_v1::WpSecurityContextManagerV1,
            wp_security_context_v1::WpSecurityContextV1,
        },
    },
    xdg::{
        decoration::zv1::client::{
            zxdg_decoration_manager_v1::ZxdgDecorationManagerV1,
            zxdg_toplevel_decoration_v1::{self, Mode, ZxdgToplevelDecorationV1},
        },
        shell::client::{
            xdg_popup::{self, XdgPopup},
            xdg_positioner::{Anchor, ConstraintAdjustment, Gravity, XdgPositioner},
            xdg_surface::{self, XdgSurface},
            xdg_toplevel::{self, ResizeEdge, XdgToplevel},
            xdg_wm_base::{self, XdgWmBase},
        },
    },
};

use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1},
    zwlr_layer_surface_v1::{self, Anchor as Edges, KeyboardInteractivity, ZwlrLayerSurfaceV1},
};

use crate::{
    KeyEvent, KeyModifiers, Place, PointerEvent, activation::Activation,
    arrangements::Arrangements, carry::Carries, clipboard::Selections, colors::ColorControls,
    constraints::Holds, input_method::Texts, keyboard::Keyboard, locker::Locker, outputs::Outputs,
    pointer::Pointer, power::PowerSwitches, recorder::Recordings, relations::Relations,
    shots::Shots, sleeper::Sleeper, taskbar::Taskbar, virtual_input::VirtualDevices,
};

/// Identifies a window of a [`Client`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Window(usize);

/// Identifies a popup of a [`Client`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Popup(usize);

/// Identifies a panel of a [`Client`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Panel(usize);

/// What a client wants a panel to be.
#[derive(Debug, Clone, Copy)]
pub struct PanelWish {
    /// The layer in which it lies.
    pub layer: Layer,
    /// Width and height, where zero means as much as there is.
    pub size: (u32, u32),
    /// The edges of the output that it touches.
    pub edges: Edges,
    /// The space that it wants for itself.
    pub zone: i32,
    /// The edge at which it wants that space, if its edges do not say it.
    pub zone_edge: Option<Edges>,
    /// The distance from the upper, right, lower and left edge.
    pub margins: [i32; 4],
    /// When it wants the keyboard.
    pub keyboard: KeyboardInteractivity,
}

/// Where a client wants a popup, relative to the window or popup that it
/// belongs to.
#[derive(Debug, Clone, Copy)]
pub struct Position {
    /// The width and height of the popup.
    pub size: (i32, i32),
    /// The start and the size of the area next to which it opens.
    pub area: ((i32, i32), (i32, i32)),
    /// The side of the area at which it opens.
    pub anchor: Anchor,
    /// The direction in which it opens from there.
    pub gravity: Gravity,
    /// What the compositor may change when there is not enough space.
    pub adjustments: ConstraintAdjustment,
    /// Whether it should be placed again when its window moves.
    pub is_reactive: bool,
}

/// What the compositor asked a window to be.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Configure {
    /// Width in logical pixels, or zero when the client may choose.
    pub width: i32,
    /// Height in logical pixels, or zero when the client may choose.
    pub height: i32,
    /// Whether the window should look like the one with the focus.
    pub is_active: bool,
    /// Whether it is maximized.
    pub is_maximized: bool,
    /// Whether it is fullscreen.
    pub is_fullscreen: bool,
    /// Whether all its edges touch others.
    pub has_tiled_edges: bool,
    /// Whether the user drags one of its edges.
    pub is_resizing: bool,
    /// Whether the client should draw a title bar and the edges by itself. That
    /// is unknown when it did not ask.
    pub draws_edges: Option<bool>,
    serial: u32,
}

/// What became of a picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sighting {
    /// It was visible from this time on.
    Seen(Duration),
    /// Nobody ever saw it.
    Unseen,
}

/// Kinds of memory that a window can use.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MemoryOffer {
    /// Whether the display may read them itself.
    pub is_direct: bool,
    /// The number of each format and that of the layout in memory.
    pub formats: Vec<(u32, u64)>,
}

/// What a client learned so far about the memory for a window.
#[derive(Debug, Default)]
struct MemoryState {
    table: Vec<(u32, u64)>,
    next: MemoryOffer,
    coming: Vec<MemoryOffer>,
    offers: Vec<MemoryOffer>,
}

/// Identifies a GPU buffer that a [`Client`] wants to share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuBuffer(usize);

/// Identifies a timeline that a [`Client`] told the compositor about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeline(usize);

/// Memory of a GPU that holds a picture.
#[derive(Debug)]
pub struct GpuMemory {
    /// Width in pixels.
    pub width: i32,
    /// Height in pixels.
    pub height: i32,
    /// The DRM code of the pixel format.
    pub format: u32,
    /// The DRM code of the way in which the pixels are laid out.
    pub modifier: u64,
    /// The memory of each plane, with its offset and stride in bytes.
    pub planes: Vec<(OwnedFd, u32, u32)>,
}

/// A Wayland client that does only what the test tells it to do.
///
/// It never acknowledges a configure or draws on its own, so a test can act as
/// a client that is slow, stubborn or stuck.
#[derive(Debug)]
pub struct Client {
    stream: UnixStream,
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
}

impl Client {
    pub(crate) fn new(stream: UnixStream, shell_version: u32) -> Self {
        let copy = stream.try_clone().expect("a socket can be copied");
        let connection = Connection::from_socket(stream).expect("the socket is connected");
        let queue = connection.new_event_queue();
        let registry = connection.display().get_registry(&queue.handle(), ());
        Self {
            stream: copy,
            connection,
            queue,
            state: State {
                registry: Some(registry),
                shell_version,
                ..State::default()
            },
        }
    }

    /// Sends pending requests and handles the events that have arrived.
    /// Returns the number of events and never waits.
    pub(crate) fn exchange(&mut self) -> usize {
        if self.state.is_lost {
            return 0;
        }
        match self.try_exchange() {
            Ok(events) => events + self.state.selections.go_on(),
            Err(_) if self.state.may_be_lost => {
                self.state.is_lost = true;
                0
            }
            Err(error) => self.fail(&*error),
        }
    }

    fn try_exchange(&mut self) -> Result<usize, Box<dyn Error>> {
        let mut events = self.queue.dispatch_pending(&mut self.state)?;
        self.connection.flush()?;
        if let Some(guard) = self.queue.prepare_read() {
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(e)) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e.into()),
            }
        }
        events += self.queue.dispatch_pending(&mut self.state)?;
        Ok(events)
    }

    fn fail(&self, error: &dyn Error) -> ! {
        match self.connection.protocol_error() {
            Some(protocol) => panic!("the compositor disconnected a client: {protocol}"),
            None => panic!("a client lost its connection: {error}"),
        }
    }

    /// Asks for a new window. The compositor answers with a configure.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer windows.
    pub fn open_window(&mut self) -> Window {
        let window = self.create_window();
        self.commit(window);
        window
    }

    /// Creates a window without asking for its first configure, so that it
    /// can be described before [`commit`](Self::commit).
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer windows.
    pub fn create_window(&mut self) -> Window {
        let handle = self.queue.handle();
        let window = Window(self.state.windows.len());
        let globals = &self.state.globals;
        let surface = bound(&globals.compositor).create_surface(&handle, ());
        let role = bound(&globals.shell).get_xdg_surface(&surface, &handle, window);
        let toplevel = role.get_toplevel(&handle, window);
        self.state.windows.push(WindowState {
            surface,
            role,
            toplevel,
            next: Configure::default(),
            configures: Vec::new(),
            acknowledged: None,
            capabilities: Vec::new(),
            is_asked_to_close: false,
            inhibitor: None,
            has_all_keys: false,
            decoration: None,
            draws_edges: None,
            frames: Vec::new(),
            sightings: Vec::new(),
            direct_sightings: 0,
            turns: None,
            timer: None,
            memory: MemoryState::default(),
            picture: Pixels::new(0, 0),
            child: None,
        });
        window
    }

    /// Hands over what was said about a window since the last time.
    pub fn commit(&mut self, window: Window) {
        self.state.windows[window.0].surface.commit();
    }

    /// Names the application of a window.
    pub fn set_app_id(&mut self, window: Window, app_id: &str) {
        let toplevel = &self.state.windows[window.0].toplevel;
        toplevel.set_app_id(app_id.to_owned());
    }

    /// Gives a window a title.
    pub fn set_title(&mut self, window: Window, title: &str) {
        let toplevel = &self.state.windows[window.0].toplevel;
        toplevel.set_title(title.to_owned());
    }

    /// Asks who draws the edges of a window, and says whether the client wants to
    /// do that. Without `wants_to`, it does not care.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn ask_for_edges(&mut self, window: Window, wants_to: Option<bool>) {
        let handle = self.queue.handle();
        let decorations = bound(&self.state.globals.decorations);
        let window_state = &mut self.state.windows[window.0];
        let decoration = window_state.decoration.get_or_insert_with(|| {
            decorations.get_toplevel_decoration(&window_state.toplevel, &handle, window)
        });
        match wants_to {
            Some(true) => decoration.set_mode(Mode::ClientSide),
            Some(false) => decoration.set_mode(Mode::ServerSide),
            None => decoration.unset_mode(),
        }
    }

    /// Does not ask any more who draws the edges of a window.
    ///
    /// # Panics
    ///
    /// Panics when it never asked.
    pub fn forget_edges(&mut self, window: Window) {
        let window = &mut self.state.windows[window.0];
        let decoration = window.decoration.take();
        decoration.expect("the client asked").destroy();
        window.draws_edges = None;
        window.surface.commit();
    }

    /// Lets a window belong to another one.
    pub fn set_parent(&mut self, window: Window, parent: Option<Window>) {
        let parent = parent.map(|parent| &self.state.windows[parent.0].toplevel);
        self.state.windows[window.0].toplevel.set_parent(parent);
    }

    /// Sets the smallest and the largest size that a window accepts, with
    /// zero for no limit.
    pub fn set_limits(&mut self, window: Window, min: (i32, i32), max: (i32, i32)) {
        let toplevel = &self.state.windows[window.0].toplevel;
        toplevel.set_min_size(min.0, min.1);
        toplevel.set_max_size(max.0, max.1);
    }

    /// Says which part of the picture is the window. The rest is its shadow.
    pub fn set_geometry(&mut self, window: Window, at: (i32, i32), size: (i32, i32)) {
        let role = &self.state.windows[window.0].role;
        role.set_window_geometry(at.0, at.1, size.0, size.1);
    }

    /// Asks for the user to move a window with the pointer. `press` is the
    /// number of the button that started this.
    ///
    /// # Panics
    ///
    /// Panics when there is no seat.
    pub fn start_move(&mut self, window: Window, press: u32) {
        let seat = self.state.globals.seat.as_ref().expect("there is a seat");
        self.state.windows[window.0].toplevel._move(seat, press);
    }

    /// Asks for the user to resize a window with the pointer. `press` is the
    /// number of the button that started this.
    ///
    /// # Panics
    ///
    /// Panics when there is no seat.
    pub fn start_resize(&mut self, window: Window, edge: ResizeEdge, press: u32) {
        let seat = self.state.globals.seat.as_ref().expect("there is a seat");
        let toplevel = &self.state.windows[window.0].toplevel;
        toplevel.resize(seat, press, edge);
    }

    /// Asks for a window to be maximized, or not any more.
    pub fn maximize(&mut self, window: Window, is_on: bool) {
        let toplevel = &self.state.windows[window.0].toplevel;
        if is_on {
            toplevel.set_maximized();
        } else {
            toplevel.unset_maximized();
        }
    }

    /// Asks for a window to be fullscreen, or not any more.
    pub fn fullscreen(&mut self, window: Window, is_on: bool) {
        let toplevel = &self.state.windows[window.0].toplevel;
        if is_on {
            toplevel.set_fullscreen(None);
        } else {
            toplevel.unset_fullscreen();
        }
    }

    /// Takes the picture of a window away, which closes it. It can open again
    /// like a new one.
    pub fn unmap(&mut self, window: Window) {
        let window = &mut self.state.windows[window.0];
        window.configures.clear();
        window.surface.attach(None, 0, 0);
        window.surface.commit();
    }

    /// Whether the compositor asked a window to close.
    pub fn is_asked_to_close(&self, window: Window) -> bool {
        self.state.windows[window.0].is_asked_to_close
    }

    /// Stops answering whether this client is still there.
    pub fn freeze(&mut self) {
        self.state.is_frozen = true;
        self.state.may_be_lost = true;
    }

    /// What the compositor says a user can do with a window.
    pub fn capabilities(&self, window: Window) -> &[u32] {
        &self.state.windows[window.0].capabilities
    }

    /// Every configure of a window since it opened, whether or not it was
    /// acknowledged.
    pub fn configures(&self, window: Window) -> &[Configure] {
        &self.state.windows[window.0].configures
    }

    /// The latest configure of a window, whether or not it was acknowledged.
    pub fn configure(&self, window: Window) -> Option<Configure> {
        self.configures(window).last().copied()
    }

    /// Accepts the latest configure, unless that happened already. It takes
    /// effect with the next drawing.
    ///
    /// # Panics
    ///
    /// Panics when the compositor has not sent a configure.
    pub fn acknowledge(&mut self, window: Window) {
        let window = &mut self.state.windows[window.0];
        let configure = window
            .configures
            .last()
            .expect("the window has received a configure");
        if window.acknowledged.replace(configure.serial) != Some(configure.serial) {
            window.role.ack_configure(configure.serial);
        }
    }

    /// Fills a window with one opaque color, given as red, green and blue. Asks
    /// to be told when to draw again and when the picture was seen.
    ///
    /// # Panics
    ///
    /// Panics when the buffer cannot be allocated.
    pub fn draw(&mut self, window: Window, width: i32, height: i32, color: [u8; 3]) {
        let state = &mut self.state.windows[window.0];
        state.picture = Pixels::new(width, height);
        self.paint(window, (0, 0), (width, height), color);
    }

    /// Fills a surface with one color.
    pub(crate) fn fill_surface(
        &self,
        surface: &WlSurface,
        (width, height): (i32, i32),
        color: [u8; 3],
    ) {
        let mut picture = Pixels::new(width, height);
        picture.fill((0, 0), (width, height), color);
        let buffer = picture.buffer(bound(&self.state.globals.shm), &self.queue.handle());
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, width, height);
        surface.commit();
    }

    /// Binds something that the compositor offers.
    pub(crate) fn bind_offer<T>(&self, version: u32) -> T
    where
        T: Proxy + 'static,
        State: Dispatch<T, ()>,
    {
        let interface = T::interface().name;
        let mut offers = self.state.offers.iter();
        let offer = offers.find(|offer| offer.interface == interface);
        let offer = offer.unwrap_or_else(|| panic!("the compositor does not offer {interface}"));
        let registry = self.state.registry.as_ref();
        let registry = registry.expect("the client has the registry");
        registry.bind(offer.name, version, &self.queue.handle(), ())
    }

    /// Fills a window like [`draw`](Self::draw), but tells the compositor that
    /// only one part changed, as a careless client does.
    ///
    /// # Panics
    ///
    /// Panics when the part lies outside the picture.
    pub fn draw_carelessly(
        &mut self,
        window: Window,
        (width, height): (i32, i32),
        part: ((i32, i32), (i32, i32)),
        color: [u8; 3],
    ) {
        let state = &mut self.state.windows[window.0];
        state.picture = Pixels::new(width, height);
        state.picture.fill((0, 0), (width, height), color);
        self.paint(window, part.0, part.1, color);
    }

    /// Changes a part of the last picture, and tells the compositor that only
    /// this part changed. Otherwise the same as [`draw`](Self::draw).
    ///
    /// # Panics
    ///
    /// Panics when the part lies outside the picture.
    pub fn paint(
        &mut self,
        window: Window,
        (x, y): (i32, i32),
        (width, height): (i32, i32),
        color: [u8; 3],
    ) {
        let state = &mut self.state.windows[window.0];
        state.picture.fill((x, y), (width, height), color);
        self.present(window, (x, y), (width, height));
    }

    /// Hands over the picture of a window, of which a part changed.
    fn present(&mut self, window: Window, (x, y): (i32, i32), (width, height): (i32, i32)) {
        let handle = self.queue.handle();
        let state = &mut self.state.windows[window.0];
        let buffer = state
            .picture
            .buffer(bound(&self.state.globals.shm), &handle);
        let surface = &state.surface;
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(x, y, width, height);
        surface.frame(&handle, window);
        let question = (window, state.sightings.len());
        state.sightings.push(None);
        bound(&self.state.globals.presentation).feedback(surface, &handle, question);
        surface.commit();
    }

    /// Asks to be told when to draw again, without drawing anything.
    pub fn ask(&mut self, window: Window) {
        let surface = &self.state.windows[window.0].surface;
        surface.frame(&self.queue.handle(), window);
        surface.commit();
    }

    /// What the compositor said about each picture that was drawn into a
    /// window. It is `None` for those that it has not answered yet.
    pub fn sightings(&self, window: Window) -> &[Option<Sighting>] {
        &self.state.windows[window.0].sightings
    }

    /// How many pictures of a window the display read from the buffer of the
    /// client, as far as the compositor says.
    pub fn direct_sightings(&self, window: Window) -> usize {
        self.state.windows[window.0].direct_sightings
    }

    /// Lets the next picture of a window wait until the one before was seen for
    /// one refresh, and the one after that wait for this one.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn wait_for_turn(&mut self, window: Window) {
        let handle = self.queue.handle();
        let state = &mut self.state.windows[window.0];
        let manager = bound(&self.state.globals.fifo);
        let get = || manager.get_fifo(&state.surface, &handle, ());
        let turns = state.turns.get_or_insert_with(get);
        turns.wait_barrier();
        turns.set_barrier();
    }

    /// Asks that the next picture of a window is seen at this time or as soon as
    /// possible after it. The time has seconds and nanoseconds, which may be
    /// too many.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn wait_until(&mut self, window: Window, (seconds, nanoseconds): (u64, u32)) {
        let handle = self.queue.handle();
        let state = &mut self.state.windows[window.0];
        let manager = bound(&self.state.globals.commit_timing);
        let get = || manager.get_timer(&state.surface, &handle, ());
        let timer = state.timer.get_or_insert_with(get);
        timer.set_timestamp((seconds >> 32) as u32, seconds as u32, nanoseconds);
    }

    /// The names of everything that the compositor offers to this client.
    pub fn offers(&self) -> BTreeSet<&str> {
        let offers = self.state.offers.iter();
        offers.map(|offer| offer.interface.as_str()).collect()
    }

    /// The number under which the compositor offers something.
    ///
    /// # Panics
    ///
    /// Panics when it does not offer that.
    pub fn number_of(&self, interface: &str) -> u32 {
        let mut offers = self.state.offers.iter();
        let offer = offers.find(|offer| offer.interface == interface);
        offer.expect("the compositor offers it").name
    }

    /// Takes the global that opens sandboxes by its number, whether or not it
    /// was offered. When that is an error, [`is_lost`](Self::is_lost) says so.
    pub fn take_sandboxes(&mut self, number: u32) {
        self.state.may_be_lost = true;
        let handle = self.queue.handle();
        bound(&self.state.registry).bind::<WpSecurityContextManagerV1, _, _>(
            number,
            1,
            &handle,
            (),
        );
    }

    /// Goes away without closing anything, like a program that crashed.
    ///
    /// # Panics
    ///
    /// Panics when the client is gone already.
    pub fn crash(&mut self) {
        let end = self.stream.shutdown(Shutdown::Both);
        end.expect("the client is connected");
        self.state.is_lost = true;
        self.state.selections.end();
    }

    pub(crate) fn handle(&self) -> QueueHandle<State> {
        self.queue.handle()
    }

    pub(crate) fn carries(&mut self) -> &mut Carries {
        &mut self.state.carries
    }

    /// The main surface of a window.
    pub(crate) fn surface(&self, window: Window) -> &WlSurface {
        &self.state.windows[window.0].surface
    }

    /// The surface at a place, if there is one.
    pub(crate) fn toplevel(&self, window: Window) -> &XdgToplevel {
        &self.state.windows[window.0].toplevel
    }

    pub(crate) fn surface_at(&self, place: Place) -> Option<&WlSurface> {
        let state = &self.state;
        match place {
            Place::Main(window) => Some(&state.windows[window.0].surface),
            Place::Child(window) => {
                let child = state.windows[window.0].child.as_ref();
                child.map(|(surface, _)| surface)
            }
            Place::Popup(popup) => Some(&state.popups[popup.0].surface),
            Place::Panel(panel) => Some(&state.panels[panel.0].surface),
            Place::Cursor => state.cursor.as_ref(),
            Place::Suggestions => state.texts.suggestions(),
            Place::Cover(cover) => Some(state.locker.surface(cover)),
        }
    }

    pub(crate) fn outputs(&self) -> &Outputs {
        &self.state.outputs
    }

    pub(crate) fn outputs_mut(&mut self) -> &mut Outputs {
        &mut self.state.outputs
    }

    /// Fills a window with columns that have two colors in turn. `size` is in
    /// pixels of the picture.
    pub(crate) fn draw_columns(
        &mut self,
        window: Window,
        (width, height): (i32, i32),
        colors: [[u8; 3]; 2],
    ) {
        let state = &mut self.state.windows[window.0];
        state.picture = Pixels::new(width, height);
        for (x, color) in (0..width).zip(colors.into_iter().cycle()) {
            state.picture.fill((x, 0), (1, height), color);
        }
        self.present(window, (0, 0), (width, height));
    }

    pub(crate) fn create_surface(&self) -> WlSurface {
        let globals = &self.state.globals;
        bound(&globals.compositor).create_surface(&self.queue.handle(), ())
    }

    /// Fills a surface with a square of one color, and moves its content.
    pub(crate) fn fill(&self, surface: &WlSurface, side: i32, color: [u8; 3], by: (i32, i32)) {
        let handle = self.queue.handle();
        let mut picture = Pixels::new(side, side);
        picture.fill((0, 0), (side, side), color);
        let buffer = picture.buffer(bound(&self.state.globals.shm), &handle);
        surface.attach(Some(&buffer), 0, 0);
        surface.offset(by.0, by.1);
        surface.damage_buffer(0, 0, side, side);
        surface.commit();
    }

    pub(crate) fn activation(&mut self) -> &mut Activation {
        &mut self.state.activation
    }

    pub(crate) fn state(&self) -> &State {
        &self.state
    }

    pub(crate) fn state_mut(&mut self) -> &mut State {
        &mut self.state
    }

    pub(crate) fn mouse(&self) -> &WlPointer {
        bound(&self.state.globals.pointer)
    }

    pub(crate) fn create_region(&self) -> WlRegion {
        let compositor = bound(&self.state.globals.compositor);
        compositor.create_region(&self.queue.handle(), ())
    }

    /// The seat of the user, for requests that name one.
    ///
    /// # Panics
    ///
    /// Panics when the compositor offers none.
    pub fn seat(&self) -> &WlSeat {
        bound(&self.state.globals.seat)
    }

    pub(crate) fn selections(&mut self) -> &mut Selections {
        &mut self.state.selections
    }

    pub(crate) fn listen_to_selections(&mut self) {
        let handle = self.queue.handle();
        let seat = self.state.globals.seat.as_ref().expect("there is a seat");
        self.state.selections.listen(seat, &handle);
    }

    pub(crate) fn flush(&self) {
        self.connection.flush().expect("the client is connected");
    }

    /// Whether the compositor has disconnected this client.
    pub fn is_lost(&self) -> bool {
        self.state.is_lost
    }

    /// Lets every program that connects to `listener` count as one that runs
    /// in a sandbox, until the other end of `end` is closed.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn open_sandbox(
        &mut self,
        listener: &UnixListener,
        end: &UnixStream,
        engine: Option<&str>,
        app_id: Option<&str>,
    ) {
        let handle = self.queue.handle();
        let context = bound(&self.state.globals.sandboxes).create_listener(
            listener.as_fd(),
            end.as_fd(),
            &handle,
            (),
        );
        if let Some(engine) = engine {
            context.set_sandbox_engine(engine.to_owned());
        }
        if let Some(app_id) = app_id {
            context.set_app_id(app_id.to_owned());
        }
        context.commit();
        context.destroy();
    }

    /// Whether the compositor offers to accept memory of a GPU.
    pub fn can_share(&self) -> bool {
        self.state.globals.dmabuf.is_some()
    }

    /// Asks the compositor to accept memory of a GPU as a buffer.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn share(&mut self, memory: &GpuMemory) -> GpuBuffer {
        let handle = self.queue.handle();
        let buffer = GpuBuffer(self.state.buffers.len());
        self.state.buffers.push(Shared::Asked);
        let high = u32::try_from(memory.modifier >> 32).expect("32 bits are left");
        let low = u32::try_from(memory.modifier & u64::from(u32::MAX)).expect("32 bits are left");
        let parameters = bound(&self.state.globals.dmabuf).create_params(&handle, buffer);
        for (index, (plane, offset, stride)) in (0..).zip(&memory.planes) {
            parameters.add(plane.as_fd(), index, *offset, *stride, high, low);
        }
        let format = memory.format;
        parameters.create(memory.width, memory.height, format, Flags::empty());
        buffer
    }

    /// Whether the compositor accepted a shared buffer, or `None` when it has
    /// not answered yet.
    pub fn is_accepted(&self, buffer: GpuBuffer) -> Option<bool> {
        match self.state.buffers[buffer.0] {
            Shared::Asked => None,
            Shared::Refused => Some(false),
            Shared::Accepted(_) => Some(true),
        }
    }

    /// Fills a window with a shared buffer.
    ///
    /// # Panics
    ///
    /// Panics when the compositor has not accepted the buffer.
    pub fn show(&mut self, window: Window, buffer: GpuBuffer) {
        let surface = &self.state.windows[window.0].surface;
        surface.attach(Some(self.accepted(buffer)), 0, 0);
        surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        surface.commit();
    }

    pub(crate) fn accepted(&self, buffer: GpuBuffer) -> &WlBuffer {
        match &self.state.buffers[buffer.0] {
            Shared::Accepted(buffer) => buffer,
            _ => panic!("the compositor has not accepted the buffer"),
        }
    }

    pub(crate) fn shm(&self) -> &WlShm {
        bound(&self.state.globals.shm)
    }

    /// Asks which kinds of memory a window should use. From then on,
    /// [`memory_offers`](Self::memory_offers) says it.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer GPU buffers.
    pub fn ask_for_memory(&mut self, window: Window) {
        let dmabuf = bound(&self.state.globals.dmabuf);
        let surface = &self.state.windows[window.0].surface;
        dmabuf.get_surface_feedback(surface, &self.queue.handle(), window);
    }

    /// The kinds of memory that a window should use, from the best to the worst.
    pub fn memory_offers(&self, window: Window) -> &[MemoryOffer] {
        &self.state.windows[window.0].memory.offers
    }

    /// Whether the compositor lets clients say when their buffers are finished.
    pub fn can_sync(&self) -> bool {
        self.state.globals.explicit_sync.is_some()
    }

    /// Tells the compositor about a timeline on which points say when buffers
    /// are finished and free.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn import_timeline(&mut self, timeline: &OwnedFd) -> Timeline {
        let handle = self.queue.handle();
        let manager = bound(&self.state.globals.explicit_sync);
        let timeline = manager.import_timeline(timeline.as_fd(), &handle, ());
        self.state.timelines.push(timeline);
        Timeline(self.state.timelines.len() - 1)
    }

    /// Fills a window with a shared buffer that is finished at the point
    /// `ready`. The compositor signals the point `free` when it does not need the
    /// buffer any more.
    ///
    /// # Panics
    ///
    /// Panics when the compositor has not accepted the buffer.
    pub fn show_synced(
        &mut self,
        window: Window,
        buffer: GpuBuffer,
        ready: (Timeline, u64),
        free: (Timeline, u64),
    ) {
        let handle = self.queue.handle();
        let manager = bound(&self.state.globals.explicit_sync);
        let surface = &self.state.windows[window.0].surface;
        let sync = self.state.synced.entry(window.0);
        let sync = sync.or_insert_with(|| manager.get_surface(surface, &handle, ()));
        let halves = |point: u64| ((point >> 32) as u32, point as u32);
        let line = |timeline: Timeline| &self.state.timelines[timeline.0];
        let (high, low) = halves(ready.1);
        sync.set_acquire_point(line(ready.0), high, low);
        let (high, low) = halves(free.1);
        sync.set_release_point(line(free.0), high, low);
        self.show(window, buffer);
    }

    /// The times in milliseconds at which the compositor asked the window to
    /// draw again.
    pub fn frames(&self, window: Window) -> &[u32] {
        &self.state.windows[window.0].frames
    }

    /// Closes a window but keeps its surface with the last picture, as a client
    /// may do when it wants to reuse the surface.
    pub fn close(&mut self, window: Window) {
        let window = &self.state.windows[window.0];
        window.toplevel.destroy();
        window.role.destroy();
    }

    /// Closes a window together with its surface. When it has the keyboard, it
    /// loses it without being told.
    pub fn destroy(&mut self, window: Window) {
        self.close(window);
        self.state.keyboard.forget(Place::Main(window));
        self.state.pointer.forget(Place::Main(window));
        self.state.windows[window.0].surface.destroy();
    }

    /// Lets only a part of a window take input, or all of it. This counts from
    /// the next commit on.
    pub fn set_input(&mut self, window: Window, part: Option<((i32, i32), (i32, i32))>) {
        let handle = self.queue.handle();
        let surface = &self.state.windows[window.0].surface;
        let region = part.map(|((x, y), (width, height))| {
            let region = bound(&self.state.globals.compositor).create_region(&handle, ());
            region.add(x, y, width, height);
            region
        });
        surface.set_input_region(region.as_ref());
        if let Some(region) = region {
            region.destroy();
        }
    }

    /// Adds a surface with one color that belongs to a window and lies above
    /// it. It is there from the next commit of the window on.
    pub fn add_child(
        &mut self,
        window: Window,
        at: (i32, i32),
        (width, height): (i32, i32),
        color: [u8; 3],
    ) {
        let handle = self.queue.handle();
        let globals = &self.state.globals;
        let surface = bound(&globals.compositor).create_surface(&handle, ());
        let parent = &mut self.state.windows[window.0];
        let subcompositor = bound(&globals.subcompositor);
        let role = subcompositor.get_subsurface(&surface, &parent.surface, &handle, ());
        role.set_position(at.0, at.1);
        let mut picture = Pixels::new(width, height);
        picture.fill((0, 0), (width, height), color);
        surface.attach(Some(&picture.buffer(bound(&globals.shm), &handle)), 0, 0);
        surface.damage_buffer(0, 0, width, height);
        surface.commit();
        parent.child = Some((surface, role));
    }

    /// Lets the child of a window change without waiting for the window.
    ///
    /// # Panics
    ///
    /// Panics when the window has no child.
    pub fn free_child(&mut self, window: Window) {
        self.child(window).1.set_desync();
    }

    /// Asks for another place for the child of a window.
    ///
    /// # Panics
    ///
    /// Panics when the window has no child.
    pub fn move_child(&mut self, window: Window, (x, y): (i32, i32)) {
        self.child(window).1.set_position(x, y);
    }

    /// Commits only the child of a window.
    ///
    /// # Panics
    ///
    /// Panics when the window has no child.
    pub fn commit_child(&mut self, window: Window) {
        self.child(window).0.commit();
    }

    fn child(&self, window: Window) -> &(WlSurface, WlSubsurface) {
        let child = self.state.windows[window.0].child.as_ref();
        child.expect("the window has a child")
    }

    /// Opens a panel on an output, which is counted from the first one, or on
    /// one that the compositor chooses. The compositor answers with a size.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer panels.
    pub fn open_panel(&mut self, output: Option<usize>, wish: PanelWish) -> Panel {
        self.open_named_panel(output, wish, "test")
    }

    /// Opens a panel like [`open_panel`](Self::open_panel), with this name.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer panels.
    pub fn open_named_panel(
        &mut self,
        output: Option<usize>,
        wish: PanelWish,
        name: &str,
    ) -> Panel {
        let handle = self.queue.handle();
        let panel = Panel(self.state.panels.len());
        let globals = &self.state.globals;
        let surface = bound(&globals.compositor).create_surface(&handle, ());
        let role = bound(&globals.layers).get_layer_surface(
            &surface,
            output.map(|output| &self.state.outputs.list[output]),
            wish.layer,
            name.to_owned(),
            &handle,
            panel,
        );
        self.state.panels.push(PanelState {
            surface,
            role,
            layer: wish.layer,
            configures: Vec::new(),
            acknowledged: None,
            is_closed: false,
            frames: 0,
        });
        self.change_panel(panel, wish);
        panel
    }

    /// Says something else about a panel.
    pub fn change_panel(&mut self, panel: Panel, wish: PanelWish) {
        let panel = &mut self.state.panels[panel.0];
        let role = &panel.role;
        role.set_size(wish.size.0, wish.size.1);
        role.set_anchor(wish.edges);
        role.set_exclusive_zone(wish.zone);
        if let Some(edge) = wish.zone_edge {
            role.set_exclusive_edge(edge);
        }
        let [top, right, bottom, left] = wish.margins;
        role.set_margin(top, right, bottom, left);
        role.set_keyboard_interactivity(wish.keyboard);
        if std::mem::replace(&mut panel.layer, wish.layer) != wish.layer {
            role.set_layer(wish.layer);
        }
        panel.surface.commit();
    }

    /// Accepts the size of a panel and fills it with one color.
    ///
    /// # Panics
    ///
    /// Panics when the compositor has not sent a configure.
    pub fn draw_panel(&mut self, panel: Panel, color: [u8; 3]) {
        let size = self.panel_size(panel).expect("the panel has a size");
        self.draw_panel_as(panel, size, color);
    }

    /// Accepts the size of a panel and fills another one with one color.
    ///
    /// # Panics
    ///
    /// Panics when the compositor has not sent a configure.
    pub fn draw_panel_as(&mut self, panel: Panel, (width, height): (i32, i32), color: [u8; 3]) {
        let handle = self.queue.handle();
        let id = panel;
        let panel = &mut self.state.panels[id.0];
        let (serial, _) = *panel.configures.last().expect("the panel has a size");
        if panel.acknowledged.replace(serial) != Some(serial) {
            panel.role.ack_configure(serial);
        }
        let mut picture = Pixels::new(width, height);
        picture.fill((0, 0), (width, height), color);
        let buffer = picture.buffer(bound(&self.state.globals.shm), &handle);
        panel.surface.attach(Some(&buffer), 0, 0);
        panel.surface.damage_buffer(0, 0, width, height);
        panel.surface.frame(&handle, id);
        panel.surface.commit();
    }

    /// The last size that the compositor gave a panel.
    pub fn panel_size(&self, panel: Panel) -> Option<(i32, i32)> {
        Some(self.state.panels[panel.0].configures.last()?.1)
    }

    /// How often the compositor gave a panel a size.
    pub fn panel_sizes(&self, panel: Panel) -> usize {
        self.state.panels[panel.0].configures.len()
    }

    /// How often a panel was asked to draw again.
    pub fn panel_frames(&self, panel: Panel) -> usize {
        self.state.panels[panel.0].frames
    }

    /// Whether the compositor closed a panel.
    pub fn is_closed(&self, panel: Panel) -> bool {
        self.state.panels[panel.0].is_closed
    }

    /// Takes the picture of a panel away.
    pub fn hide_panel(&mut self, panel: Panel) {
        let place = Place::Panel(panel);
        self.state.keyboard.forget(place);
        self.state.pointer.forget(place);
        let surface = &self.state.panels[panel.0].surface;
        surface.attach(None, 0, 0);
        surface.commit();
    }

    /// Closes a panel together with its surface.
    pub fn destroy_panel(&mut self, panel: Panel) {
        let place = Place::Panel(panel);
        self.state.keyboard.forget(place);
        self.state.pointer.forget(place);
        let panel = &self.state.panels[panel.0];
        panel.role.destroy();
        panel.surface.destroy();
    }

    /// Opens a popup. With `press`, it asks for the keyboard and gives this
    /// number of a key or button as the reason.
    pub fn open_popup(&mut self, parent: Place, position: Position, press: Option<u32>) -> Popup {
        let handle = self.queue.handle();
        let popup = Popup(self.state.popups.len());
        let globals = &self.state.globals;
        let state = &self.state;
        let host = match parent {
            Place::Panel(panel) => Some(&state.panels[panel.0].role),
            _ => None,
        };
        let parent = match parent {
            Place::Popup(parent) => Some(&state.popups[parent.0].role),
            Place::Main(window) | Place::Child(window) => Some(&state.windows[window.0].role),
            Place::Panel(_) | Place::Cursor | Place::Suggestions | Place::Cover(_) => None,
        };
        let surface = bound(&globals.compositor).create_surface(&handle, ());
        let role = bound(&globals.shell).get_xdg_surface(&surface, &handle, popup);
        let positioner = self.positioner(position);
        let menu = role.get_popup(parent, &positioner, &handle, popup);
        positioner.destroy();
        if let Some(host) = host {
            host.get_popup(&menu);
        }
        if let Some(press) = press {
            menu.grab(bound(&globals.seat), press);
        }
        surface.commit();
        self.state.popups.push(PopupState {
            surface,
            role,
            popup: menu,
            next: ((0, 0), (0, 0)),
            configure: None,
            count: 0,
            serial: 0,
            acknowledged: None,
            token: None,
            is_dismissed: false,
            frames: 0,
        });
        popup
    }

    fn positioner(&self, position: Position) -> XdgPositioner {
        let shell = bound(&self.state.globals.shell);
        let positioner = shell.create_positioner(&self.queue.handle(), ());
        let ((x, y), (width, height)) = position.area;
        positioner.set_size(position.size.0, position.size.1);
        positioner.set_anchor_rect(x, y, width, height);
        positioner.set_anchor(position.anchor);
        positioner.set_gravity(position.gravity);
        positioner.set_constraint_adjustment(position.adjustments);
        if position.is_reactive {
            positioner.set_reactive();
        }
        positioner
    }

    /// Says which part of the picture is the popup. The rest is its shadow.
    pub fn set_popup_geometry(&mut self, popup: Popup, at: (i32, i32), size: (i32, i32)) {
        let role = &self.state.popups[popup.0].role;
        role.set_window_geometry(at.0, at.1, size.0, size.1);
    }

    /// Asks for another place for a popup. The compositor repeats `token` in
    /// its answer.
    pub fn move_popup(&mut self, popup: Popup, position: Position, token: u32) {
        let positioner = self.positioner(position);
        let popup = &self.state.popups[popup.0].popup;
        popup.reposition(&positioner, token);
        positioner.destroy();
    }

    /// Accepts the place of a popup and fills it with one color.
    ///
    /// # Panics
    ///
    /// Panics when the compositor has not sent a configure.
    pub fn draw_popup(&mut self, popup: Popup, color: [u8; 3]) {
        let handle = self.queue.handle();
        let id = popup;
        let popup = &mut self.state.popups[id.0];
        let (_, (width, height)) = popup.configure.expect("the popup has a place");
        if popup.acknowledged.replace(popup.serial) != Some(popup.serial) {
            popup.role.ack_configure(popup.serial);
        }
        let mut picture = Pixels::new(width, height);
        picture.fill((0, 0), (width, height), color);
        let buffer = picture.buffer(bound(&self.state.globals.shm), &handle);
        popup.surface.attach(Some(&buffer), 0, 0);
        popup.surface.damage_buffer(0, 0, width, height);
        popup.surface.frame(&handle, id);
        popup.surface.commit();
    }

    /// The last place of a popup relative to its parent, and its size.
    pub fn popup_place(&self, popup: Popup) -> Option<((i32, i32), (i32, i32))> {
        self.state.popups[popup.0].configure
    }

    /// How often the compositor gave a popup a place.
    pub fn popup_places(&self, popup: Popup) -> usize {
        self.state.popups[popup.0].count
    }

    /// The token of the last answer to [`move_popup`](Self::move_popup).
    pub fn popup_token(&self, popup: Popup) -> Option<u32> {
        self.state.popups[popup.0].token
    }

    /// How often a popup was asked to draw again.
    pub fn popup_frames(&self, popup: Popup) -> usize {
        self.state.popups[popup.0].frames
    }

    /// Whether the compositor closed a popup.
    pub fn is_dismissed(&self, popup: Popup) -> bool {
        self.state.popups[popup.0].is_dismissed
    }

    /// Takes the picture of a popup away.
    pub fn hide_popup(&mut self, popup: Popup) {
        let surface = &self.state.popups[popup.0].surface;
        surface.attach(None, 0, 0);
        surface.commit();
    }

    /// Closes a popup together with its surface.
    pub fn destroy_popup(&mut self, popup: Popup) {
        self.state.keyboard.forget(Place::Popup(popup));
        self.state.pointer.forget(Place::Popup(popup));
        let popup = &self.state.popups[popup.0];
        popup.popup.destroy();
        popup.role.destroy();
        popup.surface.destroy();
    }

    /// Expects that the compositor disconnects this client.
    pub fn expect_to_be_lost(&mut self) {
        self.state.may_be_lost = true;
    }

    /// The number of the last button or key that this client learned about.
    pub fn last_press(&self) -> Option<u32> {
        self.state.pointer.press.max(self.state.keyboard.press)
    }

    /// The surface that has the pointer, if it is one of this client, and the
    /// position in it.
    pub fn pointer(&self) -> Option<(Place, (f64, f64))> {
        let pointer = &self.state.pointer;
        Some((pointer.focus?, pointer.position))
    }

    /// The codes of the buttons that this client believes to be held.
    pub fn held_buttons(&self) -> &BTreeSet<u32> {
        &self.state.pointer.held
    }

    /// What the compositor said about the pointer since the last call.
    pub fn take_pointer_events(&mut self) -> Vec<PointerEvent> {
        std::mem::take(&mut self.state.pointer.events)
    }

    /// Hides the pointer while it is over this client.
    pub fn hide_cursor(&mut self) {
        let serial = self.state.pointer.serial;
        bound(&self.state.globals.pointer).set_cursor(serial, None, 0, 0);
    }

    /// Asks for a cursor of the theme while the pointer is over this client.
    pub fn choose_cursor(&mut self, shape: Shape) {
        let handle = self.queue.handle();
        let globals = &self.state.globals;
        let device = bound(&globals.shapes).get_pointer(bound(&globals.pointer), &handle, ());
        device.set_shape(self.state.pointer.serial, shape);
        device.destroy();
    }

    /// Uses a square with one color as the cursor while the pointer is over
    /// this client. `hotspot` is the place in it that points.
    pub fn draw_cursor(&mut self, side: i32, color: [u8; 3], hotspot: (i32, i32)) {
        let surface = self.create_surface();
        let serial = self.state.pointer.serial;
        let (x, y) = hotspot;
        bound(&self.state.globals.pointer).set_cursor(serial, Some(&surface), x, y);
        self.state.cursor = Some(surface);
        self.redraw_cursor(side, color, (0, 0));
    }

    /// Changes the surface that is used as the cursor, and moves its content.
    ///
    /// # Panics
    ///
    /// Panics when there is no such surface.
    pub fn redraw_cursor(&mut self, side: i32, color: [u8; 3], by: (i32, i32)) {
        let surface = bound(&self.state.cursor);
        surface.frame(&self.queue.handle(), ());
        self.fill(surface, side, color, by);
    }

    /// How often the surface that is used as the cursor was asked to draw
    /// again.
    pub fn cursor_frames(&self) -> usize {
        self.state.cursor_frames
    }

    /// The number with which a surface of this client got the pointer last.
    pub fn last_enter(&self) -> u32 {
        self.state.pointer.serial
    }

    /// The surface that has the keyboard, if it is one of this client.
    pub fn keyboard_focus(&self) -> Option<Place> {
        self.state.keyboard.focus
    }

    /// The codes of the keys that this client believes to be held.
    pub fn held_keys(&self) -> &BTreeSet<u32> {
        &self.state.keyboard.held
    }

    /// The modifiers that this client knows about.
    pub fn modifiers(&self) -> KeyModifiers {
        self.state.keyboard.modifiers
    }

    /// The keymap with which this client understands keys, and how often it got
    /// one.
    pub fn keymap(&self) -> (&str, usize) {
        let keyboard = &self.state.keyboard;
        (&keyboard.keymap, keyboard.keymaps)
    }

    /// The text that was typed into this client since the last call.
    pub fn take_typed(&mut self) -> String {
        std::mem::take(&mut self.state.keyboard.typed)
    }

    /// What the compositor said about keys since the last call.
    pub fn take_key_events(&mut self) -> Vec<KeyEvent> {
        std::mem::take(&mut self.state.keyboard.events)
    }

    /// How often a second a held key should repeat, and after how many
    /// milliseconds.
    pub fn repeat(&self) -> (i32, i32) {
        self.state.keyboard.repeat
    }

    /// Stops listening to the keyboard and begins again.
    pub fn renew_keyboard(&mut self) {
        let handle = self.queue.handle();
        let globals = &mut self.state.globals;
        if let Some(old) = globals.keyboard.take() {
            old.release();
        }
        self.state.keyboard = Keyboard::default();
        globals.keyboard = Some(bound(&globals.seat).get_keyboard(&handle, ()));
    }

    /// Asks to get the keys of binds while a window has the keyboard, or not
    /// any more.
    pub fn want_all_keys(&mut self, window: Window, is_on: bool) {
        let handle = self.queue.handle();
        let globals = &self.state.globals;
        let state = &mut self.state.windows[window.0];
        state.has_all_keys = false;
        if let Some(old) = state.inhibitor.take() {
            old.destroy();
        }
        state.inhibitor = is_on.then(|| {
            let (manager, seat) = (bound(&globals.inhibitors), bound(&globals.seat));
            manager.inhibit_shortcuts(&state.surface, seat, &handle, window)
        });
    }

    /// Whether the compositor says that a window gets the keys of binds.
    pub fn has_all_keys(&self, window: Window) -> bool {
        self.state.windows[window.0].has_all_keys
    }
}

fn bound<T>(global: &Option<T>) -> &T {
    global
        .as_ref()
        .expect("the compositor offers the globals that every client needs")
}

#[derive(Debug, Default)]
pub(crate) struct State {
    globals: Globals,
    windows: Vec<WindowState>,
    popups: Vec<PopupState>,
    panels: Vec<PanelState>,
    buffers: Vec<Shared>,
    timelines: Vec<WpLinuxDrmSyncobjTimelineV1>,
    /// The windows that say when their buffers are finished.
    synced: BTreeMap<usize, WpLinuxDrmSyncobjSurfaceV1>,
    registry: Option<WlRegistry>,
    offers: Vec<Offer>,
    keyboard: Keyboard,
    pointer: Pointer,
    pub(crate) selections: Selections,
    pub(crate) carries: Carries,
    pub(crate) outputs: Outputs,
    pub(crate) activation: Activation,
    pub(crate) holds: Holds,
    pub(crate) virtual_devices: VirtualDevices,
    pub(crate) texts: Texts,
    pub(crate) relations: Relations,
    pub(crate) taskbar: Taskbar,
    pub(crate) locker: Locker,
    pub(crate) sleeper: Sleeper,
    pub(crate) power: PowerSwitches,
    pub(crate) colors: ColorControls,
    pub(crate) shots: Shots,
    pub(crate) recordings: Recordings,
    pub(crate) arrangements: Arrangements,
    cursor: Option<WlSurface>,
    cursor_frames: usize,
    /// The newest version of the protocols for windows and panels that this
    /// client knows.
    shell_version: u32,
    is_frozen: bool,
    may_be_lost: bool,
    is_lost: bool,
}

/// Something that the compositor offers.
#[derive(Debug)]
struct Offer {
    name: u32,
    interface: String,
}

/// What the compositor said about a shared buffer.
#[derive(Debug)]
enum Shared {
    Asked,
    Refused,
    Accepted(WlBuffer),
}

impl State {
    /// What a surface is.
    pub(crate) fn place(&self, surface: &WlSurface) -> Option<Place> {
        let mut popups = (0..).map(Popup).zip(&self.popups);
        let popup = popups.find(|(_, popup)| popup.surface == *surface);
        let mut windows = (0..).map(Window).zip(&self.windows);
        let window = || {
            windows.find_map(|(id, window)| {
                let child = window.child.as_ref().map(|(child, _)| child);
                if window.surface == *surface {
                    Some(Place::Main(id))
                } else {
                    (child == Some(surface)).then_some(Place::Child(id))
                }
            })
        };
        let mut panels = (0..).map(Panel).zip(&self.panels);
        let panel = panels.find(|(_, panel)| panel.surface == *surface);
        let popup = popup.map(|(id, _)| Place::Popup(id));
        let suggestions = self.texts.suggestions() == Some(surface);
        popup
            .or(panel.map(|(id, _)| Place::Panel(id)))
            .or(suggestions.then_some(Place::Suggestions))
            .or(self.locker.cover_of(surface).map(Place::Cover))
            .or_else(window)
    }
}

#[derive(Debug, Default)]
struct Globals {
    compositor: Option<WlCompositor>,
    shm: Option<WlShm>,
    shell: Option<XdgWmBase>,
    dmabuf: Option<ZwpLinuxDmabufV1>,
    explicit_sync: Option<WpLinuxDrmSyncobjManagerV1>,
    fifo: Option<WpFifoManagerV1>,
    commit_timing: Option<WpCommitTimingManagerV1>,
    presentation: Option<WpPresentation>,
    sandboxes: Option<WpSecurityContextManagerV1>,
    seat: Option<WlSeat>,
    keyboard: Option<WlKeyboard>,
    pointer: Option<WlPointer>,
    shapes: Option<WpCursorShapeManagerV1>,
    subcompositor: Option<WlSubcompositor>,
    inhibitors: Option<ZwpKeyboardShortcutsInhibitManagerV1>,
    decorations: Option<ZxdgDecorationManagerV1>,
    layers: Option<ZwlrLayerShellV1>,
}

#[derive(Debug)]
struct WindowState {
    surface: WlSurface,
    role: XdgSurface,
    toplevel: XdgToplevel,
    /// What was said since the last configure.
    next: Configure,
    configures: Vec<Configure>,
    acknowledged: Option<u32>,
    capabilities: Vec<u32>,
    is_asked_to_close: bool,
    inhibitor: Option<ZwpKeyboardShortcutsInhibitorV1>,
    has_all_keys: bool,
    decoration: Option<ZxdgToplevelDecorationV1>,
    draws_edges: Option<bool>,
    frames: Vec<u32>,
    sightings: Vec<Option<Sighting>>,
    direct_sightings: usize,
    turns: Option<WpFifoV1>,
    timer: Option<WpCommitTimerV1>,
    memory: MemoryState,
    picture: Pixels,
    child: Option<(WlSurface, WlSubsurface)>,
}

#[derive(Debug)]
struct PopupState {
    surface: WlSurface,
    role: XdgSurface,
    popup: XdgPopup,
    /// What was said since the last configure.
    next: ((i32, i32), (i32, i32)),
    configure: Option<((i32, i32), (i32, i32))>,
    /// The number of configures.
    count: usize,
    serial: u32,
    acknowledged: Option<u32>,
    token: Option<u32>,
    is_dismissed: bool,
    frames: usize,
}

#[derive(Debug)]
struct PanelState {
    surface: WlSurface,
    role: ZwlrLayerSurfaceV1,
    layer: Layer,
    /// The numbers of the configures with their sizes.
    configures: Vec<(u32, (i32, i32))>,
    acknowledged: Option<u32>,
    is_closed: bool,
    frames: usize,
}

/// A picture in the memory of a client.
#[derive(Debug)]
struct Pixels {
    width: i32,
    height: i32,
    bytes: Vec<u8>,
}

impl Pixels {
    fn new(width: i32, height: i32) -> Self {
        Self {
            width,
            height,
            bytes: vec![u8::MAX; index(width * height * 4)],
        }
    }

    fn fill(&mut self, (x, y): (i32, i32), (width, height): (i32, i32), [r, g, b]: [u8; 3]) {
        assert!(x + width <= self.width, "the part is too wide");
        for row in y..y + height {
            let start = index((row * self.width + x) * 4);
            let pixels = &mut self.bytes[start..start + index(width * 4)];
            for pixel in pixels.as_chunks_mut::<4>().0 {
                *pixel = [b, g, r, u8::MAX];
            }
        }
    }

    fn buffer(&self, shm: &WlShm, handle: &QueueHandle<State>) -> WlBuffer {
        let mut file = File::from(
            memfd_create("transom-test", MemfdFlags::CLOEXEC).expect("memory can be allocated"),
        );
        file.write_all(&self.bytes).expect("memory can be written");
        let (width, height) = (self.width, self.height);
        let pool = shm.create_pool(file.as_fd(), width * height * 4, handle, ());
        let format = wl_shm::Format::Xrgb8888;
        let buffer = pool.create_buffer(0, width, height, width * 4, format, handle, Once);
        pool.destroy();
        buffer
    }
}

/// Marks a buffer that is not used again after the compositor gave it back.
#[derive(Debug)]
struct Once;

impl Dispatch<WlBuffer, Once> for State {
    fn event(
        _: &mut Self,
        buffer: &WlBuffer,
        _: wl_buffer::Event,
        _: &Once,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        buffer.destroy();
    }
}

/// The edges of a window that can touch others.
const EDGES: [xdg_toplevel::State; 4] = [
    xdg_toplevel::State::TiledLeft,
    xdg_toplevel::State::TiledRight,
    xdg_toplevel::State::TiledTop,
    xdg_toplevel::State::TiledBottom,
];

/// The numbers in an array of the protocol.
fn numbers(bytes: &[u8]) -> impl Iterator<Item = u32> {
    let numbers = bytes.as_chunks::<4>().0.iter();
    numbers.map(|number| u32::from_ne_bytes(*number))
}

fn index(value: i32) -> usize {
    usize::try_from(value).expect("a picture has no negative places")
}

impl Dispatch<WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        (): &(),
        _: &Connection,
        handle: &QueueHandle<Self>,
    ) {
        let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        else {
            if let wl_registry::Event::GlobalRemove { name } = event {
                state.outputs.forget(name);
            }
            return;
        };
        let globals = &mut state.globals;
        if interface == WlCompositor::interface().name {
            globals.compositor = Some(registry.bind(name, 6, handle, ()));
        } else if interface == WlShm::interface().name {
            globals.shm = Some(registry.bind(name, 1, handle, ()));
        } else if interface == XdgWmBase::interface().name {
            let version = version.min(state.shell_version);
            globals.shell = Some(registry.bind(name, version, handle, ()));
        } else if interface == ZwlrLayerShellV1::interface().name {
            let version = version.min(state.shell_version);
            globals.layers = Some(registry.bind(name, version, handle, ()));
        } else if interface == ZwpLinuxDmabufV1::interface().name {
            globals.dmabuf = Some(registry.bind(name, 4, handle, ()));
        } else if interface == WpLinuxDrmSyncobjManagerV1::interface().name {
            globals.explicit_sync = Some(registry.bind(name, 1, handle, ()));
        } else if interface == WpFifoManagerV1::interface().name {
            globals.fifo = Some(registry.bind(name, 1, handle, ()));
        } else if interface == WpCommitTimingManagerV1::interface().name {
            globals.commit_timing = Some(registry.bind(name, 1, handle, ()));
        } else if interface == WpPresentation::interface().name {
            globals.presentation = Some(registry.bind(name, 1, handle, ()));
        } else if interface == WpSecurityContextManagerV1::interface().name {
            globals.sandboxes = Some(registry.bind(name, 1, handle, ()));
        } else if interface == WlSeat::interface().name {
            let version = version.min(WlSeat::interface().version);
            let seat: WlSeat = registry.bind(name, version, handle, ());
            globals.keyboard = Some(seat.get_keyboard(handle, ()));
            globals.pointer = Some(seat.get_pointer(handle, ()));
            globals.seat = Some(seat);
        } else if interface == ZwpKeyboardShortcutsInhibitManagerV1::interface().name {
            globals.inhibitors = Some(registry.bind(name, 1, handle, ()));
        } else if interface == WpCursorShapeManagerV1::interface().name {
            globals.shapes = Some(registry.bind(name, 1, handle, ()));
        } else if interface == ZxdgDecorationManagerV1::interface().name {
            globals.decorations = Some(registry.bind(name, 1, handle, ()));
        } else if interface == WlSubcompositor::interface().name {
            globals.subcompositor = Some(registry.bind(name, 1, handle, ()));
        }
        state.selections.bind(registry, (name, &interface), handle);
        state.outputs.bind(registry, (name, &interface), handle);
        state.activation.bind(registry, (name, &interface), handle);
        state.holds.bind(registry, (name, &interface), handle);
        state
            .virtual_devices
            .bind(registry, (name, &interface), handle);
        state.texts.bind(registry, (name, &interface), handle);
        state.relations.bind(registry, (name, &interface), handle);
        if let Some(seat) = &state.globals.seat {
            state.selections.listen(seat, handle);
        }
        state.offers.push(Offer { name, interface });
    }
}

impl Dispatch<XdgWmBase, ()> for State {
    fn event(
        state: &mut Self,
        shell: &XdgWmBase,
        event: xdg_wm_base::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            xdg_wm_base::Event::Ping { serial } if !state.is_frozen => shell.pong(serial),
            _ => {}
        }
    }
}

impl Dispatch<XdgToplevel, Window> for State {
    fn event(
        state: &mut Self,
        _: &XdgToplevel,
        event: xdg_toplevel::Event,
        window: &Window,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let window = &mut state.windows[window.0];
        match event {
            xdg_toplevel::Event::Configure {
                width,
                height,
                states,
            } => {
                let states: Vec<_> = numbers(&states)
                    .filter_map(|state| xdg_toplevel::State::try_from(state).ok())
                    .collect();
                window.next = Configure {
                    width,
                    height,
                    is_active: states.contains(&xdg_toplevel::State::Activated),
                    is_maximized: states.contains(&xdg_toplevel::State::Maximized),
                    is_fullscreen: states.contains(&xdg_toplevel::State::Fullscreen),
                    has_tiled_edges: EDGES.iter().all(|edge| states.contains(edge)),
                    is_resizing: states.contains(&xdg_toplevel::State::Resizing),
                    draws_edges: None,
                    serial: 0,
                };
            }
            xdg_toplevel::Event::WmCapabilities { capabilities } => {
                window.capabilities = numbers(&capabilities).collect();
                window.capabilities.sort_unstable();
            }
            xdg_toplevel::Event::Close => window.is_asked_to_close = true,
            _ => {}
        }
    }
}

impl Dispatch<XdgSurface, Window> for State {
    fn event(
        state: &mut Self,
        _: &XdgSurface,
        event: xdg_surface::Event,
        window: &Window,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            let window = &mut state.windows[window.0];
            window.configures.push(Configure {
                serial,
                draws_edges: window.draws_edges,
                ..window.next
            });
        }
    }
}

impl Dispatch<ZxdgToplevelDecorationV1, Window> for State {
    fn event(
        state: &mut Self,
        _: &ZxdgToplevelDecorationV1,
        event: zxdg_toplevel_decoration_v1::Event,
        window: &Window,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zxdg_toplevel_decoration_v1::Event::Configure { mode } = event {
            let mode = mode.into_result().expect("the mode is known");
            state.windows[window.0].draws_edges = Some(mode == Mode::ClientSide);
        }
    }
}

impl Dispatch<XdgSurface, Popup> for State {
    fn event(
        state: &mut Self,
        _: &XdgSurface,
        event: xdg_surface::Event,
        popup: &Popup,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            let popup = &mut state.popups[popup.0];
            popup.configure = Some(popup.next);
            popup.serial = serial;
            popup.count += 1;
        }
    }
}

impl Dispatch<XdgPopup, Popup> for State {
    fn event(
        state: &mut Self,
        _: &XdgPopup,
        event: xdg_popup::Event,
        popup: &Popup,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let popup = &mut state.popups[popup.0];
        match event {
            xdg_popup::Event::Configure {
                x,
                y,
                width,
                height,
            } => popup.next = ((x, y), (width, height)),
            xdg_popup::Event::Repositioned { token } => popup.token = Some(token),
            xdg_popup::Event::PopupDone => {
                assert!(!popup.is_dismissed, "a popup is closed only once");
                popup.is_dismissed = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwlrLayerSurfaceV1, Panel> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        panel: &Panel,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let panel = &mut state.panels[panel.0];
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                let length = |length: u32| i32::try_from(length).expect("a size can be used");
                let size = (length(width), length(height));
                panel.configures.push((serial, size));
            }
            zwlr_layer_surface_v1::Event::Closed => panel.is_closed = true,
            _ => {}
        }
    }
}

impl Dispatch<WlCallback, Panel> for State {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        _: wl_callback::Event,
        panel: &Panel,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.panels[panel.0].frames += 1;
    }
}

impl Dispatch<WlCallback, Popup> for State {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        _: wl_callback::Event,
        popup: &Popup,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.popups[popup.0].frames += 1;
    }
}

impl Dispatch<WlCallback, Window> for State {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        event: wl_callback::Event,
        window: &Window,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { callback_data } = event {
            state.windows[window.0].frames.push(callback_data);
        }
    }
}

impl Dispatch<WpPresentationFeedback, (Window, usize)> for State {
    fn event(
        state: &mut Self,
        _: &WpPresentationFeedback,
        event: wp_presentation_feedback::Event,
        (window, picture): &(Window, usize),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let sighting = match event {
            wp_presentation_feedback::Event::Presented {
                tv_sec_lo,
                tv_nsec,
                flags,
                ..
            } => {
                let is_direct =
                    matches!(flags, WEnum::Value(kind) if kind.contains(Kind::ZeroCopy));
                state.windows[window.0].direct_sightings += usize::from(is_direct);
                Sighting::Seen(Duration::new(tv_sec_lo.into(), tv_nsec))
            }
            wp_presentation_feedback::Event::Discarded => Sighting::Unseen,
            _ => return,
        };
        let answer = &mut state.windows[window.0].sightings[*picture];
        assert_eq!(*answer, None, "a picture gets one answer");
        *answer = Some(sighting);
    }
}

impl Dispatch<ZwpLinuxDmabufFeedbackV1, Window> for State {
    fn event(
        state: &mut Self,
        _: &ZwpLinuxDmabufFeedbackV1,
        event: zwp_linux_dmabuf_feedback_v1::Event,
        window: &Window,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let memory = &mut state.windows[window.0].memory;
        match event {
            zwp_linux_dmabuf_feedback_v1::Event::FormatTable { fd, size } => {
                let mut table = vec![0; size as usize];
                let file = File::from(fd);
                file.read_exact_at(&mut table, 0)
                    .expect("the table can be read");
                let (entries, _) = table.as_chunks::<16>();
                let entries = entries.iter().map(|entry| {
                    let entry = u128::from_ne_bytes(*entry);
                    (entry as u32, (entry >> 64) as u64)
                });
                memory.table = entries.collect();
            }
            zwp_linux_dmabuf_feedback_v1::Event::TrancheFlags { flags } => {
                let direct = zwp_linux_dmabuf_feedback_v1::TrancheFlags::Scanout;
                memory.next.is_direct =
                    matches!(flags, WEnum::Value(flags) if flags.contains(direct));
            }
            zwp_linux_dmabuf_feedback_v1::Event::TrancheFormats { indices } => {
                let (indices, _) = indices.as_chunks();
                let indices = indices.iter().map(|index| u16::from_ne_bytes(*index));
                let formats = indices.map(|index| memory.table[usize::from(index)]);
                memory.next.formats.extend(formats);
            }
            zwp_linux_dmabuf_feedback_v1::Event::TrancheDone => {
                memory.coming.push(std::mem::take(&mut memory.next));
            }
            zwp_linux_dmabuf_feedback_v1::Event::Done => {
                memory.offers = std::mem::take(&mut memory.coming);
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpLinuxBufferParamsV1, GpuBuffer> for State {
    fn event(
        state: &mut Self,
        parameters: &ZwpLinuxBufferParamsV1,
        event: zwp_linux_buffer_params_v1::Event,
        buffer: &GpuBuffer,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.buffers[buffer.0] = match event {
            zwp_linux_buffer_params_v1::Event::Created { buffer } => Shared::Accepted(buffer),
            _ => Shared::Refused,
        };
        parameters.destroy();
    }

    event_created_child!(State, ZwpLinuxBufferParamsV1, [
        zwp_linux_buffer_params_v1::EVT_CREATED_OPCODE => (WlBuffer, ()),
    ]);
}

impl Dispatch<WlKeyboard, ()> for State {
    fn event(
        state: &mut Self,
        keyboard: &WlKeyboard,
        event: wl_keyboard::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if state.globals.keyboard.as_ref() != Some(keyboard) {
            return;
        }
        let place = match &event {
            wl_keyboard::Event::Enter { surface, .. } => state.place(surface),
            _ => None,
        };
        state.keyboard.follow(event, place);
    }
}

impl Dispatch<ZwpKeyboardShortcutsInhibitorV1, Window> for State {
    fn event(
        state: &mut Self,
        _: &ZwpKeyboardShortcutsInhibitorV1,
        event: zwp_keyboard_shortcuts_inhibitor_v1::Event,
        window: &Window,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let is_active = matches!(event, zwp_keyboard_shortcuts_inhibitor_v1::Event::Active);
        state.windows[window.0].has_all_keys = is_active;
    }
}

impl Dispatch<WlPointer, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlPointer,
        event: wl_pointer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let place = match &event {
            wl_pointer::Event::Enter { surface, .. } => state.place(surface),
            _ => None,
        };
        state.pointer.follow(event, place);
    }
}

impl Dispatch<WlCallback, ()> for State {
    fn event(
        state: &mut Self,
        _: &WlCallback,
        _: wl_callback::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.cursor_frames += 1;
    }
}

delegate_noop!(State: WlCompositor);
delegate_noop!(State: WlRegion);
delegate_noop!(State: XdgPositioner);
delegate_noop!(State: WlSubcompositor);
delegate_noop!(State: WlSubsurface);
delegate_noop!(State: WpCursorShapeDeviceV1);
delegate_noop!(State: WpCursorShapeManagerV1);
delegate_noop!(State: ZwpKeyboardShortcutsInhibitManagerV1);
delegate_noop!(State: ZxdgDecorationManagerV1);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: ZwlrLayerShellV1);
delegate_noop!(State: WpSecurityContextManagerV1);
delegate_noop!(State: WpSecurityContextV1);
delegate_noop!(State: ignore WlBuffer);
delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WpPresentation);
delegate_noop!(State: ignore ZwpLinuxDmabufV1);
delegate_noop!(State: ignore WpCommitTimerV1);
delegate_noop!(State: ignore WpCommitTimingManagerV1);
delegate_noop!(State: ignore WpFifoManagerV1);
delegate_noop!(State: ignore WpFifoV1);
delegate_noop!(State: ignore WpLinuxDrmSyncobjManagerV1);
delegate_noop!(State: ignore WpLinuxDrmSyncobjSurfaceV1);
delegate_noop!(State: ignore WpLinuxDrmSyncobjTimelineV1);
