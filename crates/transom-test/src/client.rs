use std::{
    fs::File,
    io::{self, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixStream,
    },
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
    wp::linux_dmabuf::zv1::client::{
        zwp_linux_buffer_params_v1::{self, Flags, ZwpLinuxBufferParamsV1},
        zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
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
        connection.display().get_registry(&queue.handle(), ());
        Self {
            connection,
            queue,
            state: State::default(),
        }
    }

    /// Sends pending requests and handles the events that have arrived.
    /// Returns the number of events and never waits.
    pub(crate) fn exchange(&mut self) -> usize {
        let mut events = self.handle_events();
        self.connection.flush().unwrap_or_else(|e| self.fail(&e));
        if let Some(guard) = self.queue.prepare_read() {
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(e)) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => self.fail(&e),
            }
        }
        events += self.handle_events();
        events
    }

    fn handle_events(&mut self) -> usize {
        self.queue
            .dispatch_pending(&mut self.state)
            .unwrap_or_else(|e| self.fail(&e))
    }

    fn fail(&self, error: &dyn std::error::Error) -> ! {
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

    /// Fills a window with one opaque color, given as red, green and blue, and
    /// asks to be told when to draw again.
    ///
    /// # Panics
    ///
    /// Panics when the buffer cannot be allocated.
    pub fn draw(&mut self, window: Window, width: i32, height: i32, [r, g, b]: [u8; 3]) {
        let handle = self.queue.handle();
        let stride = width * 4;
        let bytes = stride * height;
        let pixels = [b, g, r, u8::MAX].repeat(
            usize::try_from(width * height).expect("a window has a positive number of pixels"),
        );
        let mut file = File::from(
            memfd_create("transom-test", MemfdFlags::CLOEXEC).expect("memory can be allocated"),
        );
        file.write_all(&pixels).expect("memory can be written");

        let pool = bound(&self.state.globals.shm).create_pool(file.as_fd(), bytes, &handle, ());
        let format = wl_shm::Format::Argb8888;
        let buffer = pool.create_buffer(0, width, height, stride, format, &handle, ());
        pool.destroy();

        let surface = &self.state.windows[window.0].surface;
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, width, height);
        surface.frame(&handle, window);
        surface.commit();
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
}

#[derive(Debug)]
struct WindowState {
    surface: WlSurface,
    role: XdgSurface,
    toplevel: XdgToplevel,
    size: (i32, i32),
    configure: Option<Configure>,
    frames: Vec<u32>,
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
        }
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
delegate_noop!(State: ignore WlBuffer);
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore WlSurface);
delegate_noop!(State: ignore ZwpLinuxDmabufV1);
