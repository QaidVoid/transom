use std::{
    collections::BTreeSet,
    error::Error,
    fs::File,
    io::{self, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::{UnixListener, UnixStream},
    },
    time::Duration,
};

use rustix::fs::{MemfdFlags, memfd_create};
use wayland_client::{
    Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    backend::WaylandError,
    delegate_noop, event_created_child,
    protocol::{
        wl_buffer::WlBuffer,
        wl_callback::{self, WlCallback},
        wl_compositor::WlCompositor,
        wl_registry::{self, WlRegistry},
        wl_shm::{self, WlShm},
        wl_shm_pool::WlShmPool,
        wl_surface::WlSurface,
    },
};
use wayland_protocols::{
    wp::{
        linux_dmabuf::zv1::client::{
            zwp_linux_buffer_params_v1::{self, Flags, ZwpLinuxBufferParamsV1},
            zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
        },
        presentation_time::client::{
            wp_presentation::WpPresentation,
            wp_presentation_feedback::{self, WpPresentationFeedback},
        },
        security_context::v1::client::{
            wp_security_context_manager_v1::WpSecurityContextManagerV1,
            wp_security_context_v1::WpSecurityContextV1,
        },
    },
    xdg::shell::client::{
        xdg_surface::{self, XdgSurface},
        xdg_toplevel::{self, XdgToplevel},
        xdg_wm_base::{self, XdgWmBase},
    },
};

/// Identifies a window of a [`Client`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window(usize);

/// The size the compositor asked a window to take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Configure {
    /// Width in logical pixels, or zero when the client may choose.
    pub width: i32,
    /// Height in logical pixels, or zero when the client may choose.
    pub height: i32,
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

/// Identifies a GPU buffer that a [`Client`] wants to share.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuBuffer(usize);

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
    connection: Connection,
    queue: EventQueue<State>,
    state: State,
}

impl Client {
    pub(crate) fn new(stream: UnixStream) -> Self {
        let connection = Connection::from_socket(stream).expect("the socket is connected");
        let queue = connection.new_event_queue();
        let registry = connection.display().get_registry(&queue.handle(), ());
        Self {
            connection,
            queue,
            state: State {
                registry: Some(registry),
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
            Ok(events) => events,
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
        let handle = self.queue.handle();
        let window = Window(self.state.windows.len());
        let globals = &self.state.globals;
        let surface = bound(&globals.compositor).create_surface(&handle, ());
        let role = bound(&globals.shell).get_xdg_surface(&surface, &handle, window);
        let toplevel = role.get_toplevel(&handle, window);
        surface.commit();
        self.state.windows.push(WindowState {
            surface,
            role,
            toplevel,
            size: (0, 0),
            configure: None,
            frames: Vec::new(),
            sightings: Vec::new(),
            picture: Pixels::new(0, 0),
        });
        window
    }

    /// The latest configure of a window, whether or not it was acknowledged.
    pub fn configure(&self, window: Window) -> Option<Configure> {
        self.state.windows[window.0].configure
    }

    /// Accepts the latest configure. It takes effect with the next drawing.
    ///
    /// # Panics
    ///
    /// Panics when the compositor has not sent a configure.
    pub fn acknowledge(&mut self, window: Window) {
        let window = &self.state.windows[window.0];
        let configure = window
            .configure
            .expect("the window has received a configure");
        window.role.ack_configure(configure.serial);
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
        let handle = self.queue.handle();
        let state = &mut self.state.windows[window.0];
        state.picture.fill((x, y), (width, height), color);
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
        let Shared::Accepted(buffer) = &self.state.buffers[buffer.0] else {
            panic!("the compositor has not accepted the buffer");
        };
        let surface = &self.state.windows[window.0].surface;
        surface.attach(Some(buffer), 0, 0);
        surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        surface.commit();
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
}

fn bound<T>(global: &Option<T>) -> &T {
    global
        .as_ref()
        .expect("the compositor offers the globals that every client needs")
}

#[derive(Debug, Default)]
struct State {
    globals: Globals,
    windows: Vec<WindowState>,
    buffers: Vec<Shared>,
    registry: Option<WlRegistry>,
    offers: Vec<Offer>,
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

#[derive(Debug, Default)]
struct Globals {
    compositor: Option<WlCompositor>,
    shm: Option<WlShm>,
    shell: Option<XdgWmBase>,
    dmabuf: Option<ZwpLinuxDmabufV1>,
    presentation: Option<WpPresentation>,
    sandboxes: Option<WpSecurityContextManagerV1>,
}

#[derive(Debug)]
struct WindowState {
    surface: WlSurface,
    role: XdgSurface,
    toplevel: XdgToplevel,
    size: (i32, i32),
    configure: Option<Configure>,
    frames: Vec<u32>,
    sightings: Vec<Option<Sighting>>,
    picture: Pixels,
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
        let buffer = pool.create_buffer(0, width, height, width * 4, format, handle, ());
        pool.destroy();
        buffer
    }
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
            name, interface, ..
        } = event
        else {
            return;
        };
        let globals = &mut state.globals;
        if interface == WlCompositor::interface().name {
            globals.compositor = Some(registry.bind(name, 4, handle, ()));
        } else if interface == WlShm::interface().name {
            globals.shm = Some(registry.bind(name, 1, handle, ()));
        } else if interface == XdgWmBase::interface().name {
            globals.shell = Some(registry.bind(name, 1, handle, ()));
        } else if interface == ZwpLinuxDmabufV1::interface().name {
            globals.dmabuf = Some(registry.bind(name, 3, handle, ()));
        } else if interface == WpPresentation::interface().name {
            globals.presentation = Some(registry.bind(name, 1, handle, ()));
        } else if interface == WpSecurityContextManagerV1::interface().name {
            globals.sandboxes = Some(registry.bind(name, 1, handle, ()));
        }
        state.offers.push(Offer { name, interface });
    }
}

impl Dispatch<XdgWmBase, ()> for State {
    fn event(
        _: &mut Self,
        shell: &XdgWmBase,
        event: xdg_wm_base::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            shell.pong(serial);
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
        if let xdg_toplevel::Event::Configure { width, height, .. } = event {
            state.windows[window.0].size = (width, height);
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
            let (width, height) = window.size;
            window.configure = Some(Configure {
                width,
                height,
                serial,
            });
        }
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
                tv_sec_lo, tv_nsec, ..
            } => Sighting::Seen(Duration::new(tv_sec_lo.into(), tv_nsec)),
            wp_presentation_feedback::Event::Discarded => Sighting::Unseen,
            _ => return,
        };
        let answer = &mut state.windows[window.0].sightings[*picture];
        assert_eq!(*answer, None, "a picture gets one answer");
        *answer = Some(sighting);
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

delegate_noop!(State: WlCompositor);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: WpSecurityContextManagerV1);
delegate_noop!(State: WpSecurityContextV1);
delegate_noop!(State: ignore WlBuffer);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WpPresentation);
delegate_noop!(State: ignore WlSurface);
delegate_noop!(State: ignore ZwpLinuxDmabufV1);
