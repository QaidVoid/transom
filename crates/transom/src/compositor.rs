//! The Wayland side of the compositor: its clients, their surfaces and the
//! protocols they speak.

use std::{
    io,
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixStream,
    },
    sync::Arc,
    time::Duration,
};

use calloop::{Interest, LoopHandle};
use smithay::{
    backend::{
        allocator::dmabuf::Dmabuf,
        egl::EGLDevice,
        renderer::{ImportDma, gles::GlesRenderer, utils::on_commit_buffer_handler},
    },
    delegate_dispatch2,
    desktop::utils::send_frames_surface_tree,
    output::Output,
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::{
            Client, Display, DisplayHandle, Resource,
            backend::ClientData,
            protocol::{wl_buffer::WlBuffer, wl_seat::WlSeat, wl_surface::WlSurface},
        },
    },
    utils::{Physical, Serial, Size},
    wayland::{
        buffer::BufferHandler,
        compositor::{
            BufferAssignment, CompositorClientState, CompositorHandler, CompositorState,
            SurfaceAttributes, add_blocker, add_pre_commit_hook, with_states,
        },
        dmabuf::{
            DmabufFeedbackBuilder, DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier,
            get_dmabuf,
        },
        output::OutputHandler,
        shell::xdg::{
            PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
        },
        shm::{ShmHandler, ShmState},
        single_pixel_buffer::SinglePixelBufferState,
        viewporter::ViewporterState,
    },
};
use tracing::debug;

use crate::{
    backend::Backend,
    render::{self, DrawError},
};

/// A running compositor with one output.
///
/// It never waits and never reads a clock. Its owner decides when to handle
/// requests and what time it is.
#[derive(Debug)]
pub struct Compositor {
    display: Display<State>,
    state: State,
}

impl Compositor {
    pub(crate) fn new(
        output: Output,
        mut backend: Backend,
        event_loop: LoopHandle<'static, Self>,
    ) -> io::Result<Self> {
        let display = Display::new().map_err(io::Error::other)?;
        let handle = display.handle();
        output.create_global::<State>(&handle);
        SinglePixelBufferState::new::<State>(&handle);
        ViewporterState::new::<State>(&handle);
        let mut state = State {
            compositor: CompositorState::new::<State>(&handle),
            shell: XdgShellState::new::<State>(&handle),
            shm: ShmState::new::<State>(&handle, Vec::new()),
            dmabuf: offer_dmabuf(backend.renderer(), &handle),
            backend,
            event_loop,
            output,
            windows: Vec::new(),
            is_frame_due: false,
            is_waiting: false,
        };
        state.schedule_frame();
        Ok(Self { display, state })
    }

    /// Adds the client at the other end of `stream`.
    ///
    /// # Errors
    ///
    /// Fails when the client cannot be registered.
    pub fn connect(&mut self, stream: UnixStream) -> io::Result<()> {
        self.display
            .handle()
            .insert_client(stream, Arc::new(ClientState::default()))?;
        Ok(())
    }

    /// Something that can be read when requests have arrived.
    pub(crate) fn requests(&self) -> io::Result<OwnedFd> {
        self.display.as_fd().try_clone_to_owned()
    }

    /// Handles every request that has arrived and sends the replies. Returns
    /// the number of requests.
    ///
    /// # Errors
    ///
    /// Fails when the connection to the clients as a whole breaks. A client
    /// that misbehaves is disconnected and does not cause an error.
    pub fn dispatch(&mut self) -> io::Result<usize> {
        let requests = self.display.dispatch_clients(&mut self.state)?;
        self.flush()?;
        Ok(requests)
    }

    /// Sends the clients everything that waits for them.
    ///
    /// # Errors
    ///
    /// Fails under the same conditions as [`Compositor::dispatch`].
    pub fn flush(&mut self) -> io::Result<()> {
        self.display.flush_clients()
    }

    /// Whether somebody has to call [`draw_frame`](Self::draw_frame) for an
    /// output that has no display. This is so once for each frame.
    pub(crate) fn start_waiting(&mut self) -> bool {
        let is_due = self.state.is_frame_due && !self.state.is_waiting;
        self.state.is_waiting |= is_due;
        is_due
    }

    /// Shows the present state, and tells every client that asked for it that
    /// now is a good time to draw again.
    ///
    /// # Errors
    ///
    /// Fails when the picture cannot be drawn or shown.
    pub fn draw_frame(&mut self, now: Duration) -> Result<(), DrawError> {
        self.state.is_frame_due = false;
        self.state.is_waiting = false;
        let (backend, output, surfaces) = self.scene();
        backend.draw(output, surfaces)?;
        for window in &self.state.windows {
            let output = &self.state.output;
            send_frames_surface_tree(window.wl_surface(), output, now, None, |_, _| {
                Some(output.clone())
            });
        }
        Ok(())
    }

    /// The backend, the output, and the surfaces of all windows from the
    /// topmost one to the lowest.
    pub(crate) fn scene(
        &mut self,
    ) -> (
        &mut Backend,
        &Output,
        impl Iterator<Item = &WlSurface> + use<'_>,
    ) {
        let State {
            backend,
            output,
            windows,
            ..
        } = &mut self.state;
        let surfaces = windows.iter().rev().map(ToplevelSurface::wl_surface);
        (backend, output, surfaces)
    }

    /// Follows a change of the window that shows the output.
    pub(crate) fn resize(&mut self, size: Size<i32, Physical>, scale: f64) {
        if let Backend::Nested(nested) = &self.state.backend {
            nested.fit(&self.state.output, size, scale);
        }
        for window in &self.state.windows {
            self.state.fill_output(window);
            window.send_pending_configure();
        }
        self.state.schedule_frame();
    }
}

#[derive(Debug)]
struct State {
    compositor: CompositorState,
    shell: XdgShellState,
    shm: ShmState,
    dmabuf: DmabufState,
    backend: Backend,
    event_loop: LoopHandle<'static, Compositor>,
    output: Output,
    windows: Vec<ToplevelSurface>,
    is_frame_due: bool,
    is_waiting: bool,
}

/// Lets clients share GPU buffers, when a GPU does the drawing and can read
/// any.
///
/// A renderer on the processor accepts ordinary memory too. A client could
/// shrink that afterwards, and reading it would then end the compositor.
fn offer_dmabuf(renderer: &GlesRenderer, handle: &DisplayHandle) -> DmabufState {
    let mut state = DmabufState::new();
    let formats = renderer.dmabuf_formats();
    let device = EGLDevice::device_for_display(renderer.egl_context().display())
        .ok()
        .filter(|device| !device.is_software());
    let (Some(device), Some(_)) = (device, formats.iter().next()) else {
        return state;
    };
    let node = device.try_get_render_node().ok().flatten();
    let feedback = node.and_then(|node| {
        DmabufFeedbackBuilder::new(node.dev_id(), formats.iter().copied())
            .build()
            .ok()
    });
    match feedback {
        Some(feedback) => {
            state.create_global_with_default_feedback::<State>(handle, &feedback);
        }
        None => {
            state.create_global::<State>(handle, formats);
        }
    }
    state
}

impl State {
    fn schedule_frame(&mut self) {
        if !self.is_frame_due {
            self.is_frame_due = true;
            self.backend.schedule();
        }
    }

    /// Asks a window to take the size of the output.
    fn fill_output(&self, window: &ToplevelSurface) {
        let (size, scale) = render::extent(&self.output);
        let size = size.to_f64().to_logical(scale).to_i32_round();
        window.with_pending_state(|state| {
            state.size = Some(size);
            state.states.set(xdg_toplevel::State::Activated);
        });
    }

    /// Holds a commit back until the GPU of the client has finished its
    /// buffer.
    fn wait_for_buffer(&mut self, surface: &WlSurface) {
        let buffer = with_states(surface, |states| {
            let mut attributes = states.cached_state.get::<SurfaceAttributes>();
            match &attributes.pending().buffer {
                Some(BufferAssignment::NewBuffer(buffer)) => get_dmabuf(buffer).ok().cloned(),
                _ => None,
            }
        });
        let Some((blocker, ready)) =
            buffer.and_then(|buffer| buffer.generate_blocker(Interest::READ).ok())
        else {
            return;
        };
        let Some(client) = surface.client() else {
            return;
        };
        let waiting = self.event_loop.insert_source(ready, move |(), _, owner| {
            let handle = owner.display.handle();
            let state = &mut owner.state;
            client_state(&client).blocker_cleared(state, &handle);
            Ok(())
        });
        if waiting.is_ok() {
            add_blocker(surface, blocker);
        }
    }
}

fn client_state(client: &Client) -> &CompositorClientState {
    &client
        .get_data::<ClientState>()
        .expect("every client is inserted with its state")
        .compositor
}

#[derive(Debug, Default)]
struct ClientState {
    compositor: CompositorClientState,
}

impl ClientData for ClientState {}

impl CompositorHandler for State {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        client_state(client)
    }

    fn new_surface(&mut self, surface: &WlSurface) {
        add_pre_commit_hook::<Self, _>(surface, |state, _, surface| state.wait_for_buffer(surface));
    }

    fn commit(&mut self, surface: &WlSurface) {
        on_commit_buffer_handler::<Self>(surface);
        let window = self.windows.iter().find(|w| w.wl_surface() == surface);
        if let Some(window) = window
            && !window.is_initial_configure_sent()
        {
            window.send_configure();
        }
        self.schedule_frame();
    }
}

impl BufferHandler for State {
    fn buffer_destroyed(&mut self, _buffer: &WlBuffer) {}
}

impl ShmHandler for State {
    fn shm_state(&self) -> &ShmState {
        &self.shm
    }
}

impl DmabufHandler for State {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dmabuf
    }

    fn dmabuf_imported(&mut self, _: &DmabufGlobal, buffer: Dmabuf, notifier: ImportNotifier) {
        if self
            .backend
            .renderer()
            .import_dmabuf(&buffer, None)
            .is_err()
        {
            notifier.failed();
            return;
        }
        if notifier.successful::<Self>().is_err() {
            debug!("a client left before its buffer was imported");
        }
    }
}

impl OutputHandler for State {}

impl XdgShellHandler for State {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.shell
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        self.fill_output(&surface);
        self.windows.push(surface);
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        self.windows.retain(|window| *window != surface);
        self.schedule_frame();
    }

    fn new_popup(&mut self, surface: PopupSurface, _positioner: PositionerState) {
        surface.send_popup_done();
    }

    fn grab(&mut self, _surface: PopupSurface, _seat: WlSeat, _serial: Serial) {}

    fn reposition_request(
        &mut self,
        _surface: PopupSurface,
        _positioner: PositionerState,
        _token: u32,
    ) {
    }
}

delegate_dispatch2!(State);
