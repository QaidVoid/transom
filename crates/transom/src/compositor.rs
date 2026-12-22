//! The Wayland side of the compositor: its clients, their surfaces and the
//! protocols they speak.

use std::{io, os::unix::net::UnixStream, sync::Arc, time::Duration};

use smithay::{
    backend::renderer::utils::on_commit_buffer_handler,
    delegate_dispatch2,
    desktop::utils::send_frames_surface_tree,
    output::Output,
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::{
            Client, Display,
            backend::ClientData,
            protocol::{wl_buffer::WlBuffer, wl_seat::WlSeat, wl_surface::WlSurface},
        },
    },
    utils::Serial,
    wayland::{
        buffer::BufferHandler,
        compositor::{CompositorClientState, CompositorHandler, CompositorState},
        output::OutputHandler,
        shell::xdg::{
            PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
        },
        shm::{ShmHandler, ShmState},
    },
};

/// A running compositor with one output.
///
/// It never waits and never reads a clock. The backend that owns it decides
/// when to handle requests and what time it is.
#[derive(Debug)]
pub struct Compositor {
    display: Display<State>,
    state: State,
}

impl Compositor {
    /// Creates a compositor that shows its windows on `output`.
    ///
    /// # Errors
    ///
    /// Fails when the Wayland library cannot create a display.
    pub fn new(output: Output) -> io::Result<Self> {
        let display = Display::new().map_err(io::Error::other)?;
        let handle = display.handle();
        output.create_global::<State>(&handle);
        let state = State {
            compositor: CompositorState::new::<State>(&handle),
            shell: XdgShellState::new::<State>(&handle),
            shm: ShmState::new::<State>(&handle, Vec::new()),
            output,
            windows: Vec::new(),
        };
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

    /// Handles every request that has arrived and sends the replies. Returns
    /// the number of requests.
    ///
    /// # Errors
    ///
    /// Fails when the connection to the clients as a whole breaks. A client
    /// that misbehaves is disconnected and does not cause an error.
    pub fn dispatch(&mut self) -> io::Result<usize> {
        let requests = self.display.dispatch_clients(&mut self.state)?;
        self.display.flush_clients()?;
        Ok(requests)
    }

    /// Tells every client that asked for it that now is a good time to draw
    /// the next frame.
    ///
    /// # Errors
    ///
    /// Fails under the same conditions as [`Compositor::dispatch`].
    pub fn send_frame_callbacks(&mut self, now: Duration) -> io::Result<()> {
        let output = &self.state.output;
        for window in &self.state.windows {
            send_frames_surface_tree(window.wl_surface(), output, now, None, |_, _| {
                Some(output.clone())
            });
        }
        self.display.flush_clients()
    }

    /// The surfaces of all windows, from the topmost one to the lowest.
    pub fn surfaces(&self) -> impl Iterator<Item = &WlSurface> {
        self.state
            .windows
            .iter()
            .rev()
            .map(ToplevelSurface::wl_surface)
    }

    /// The output that shows the windows.
    pub fn output(&self) -> &Output {
        &self.state.output
    }
}

#[derive(Debug)]
struct State {
    compositor: CompositorState,
    shell: XdgShellState,
    shm: ShmState,
    output: Output,
    windows: Vec<ToplevelSurface>,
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
        &client
            .get_data::<ClientState>()
            .expect("every client is inserted with its state")
            .compositor
    }

    fn commit(&mut self, surface: &WlSurface) {
        on_commit_buffer_handler::<Self>(surface);
        let window = self.windows.iter().find(|w| w.wl_surface() == surface);
        if let Some(window) = window
            && !window.is_initial_configure_sent()
        {
            window.send_configure();
        }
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

impl OutputHandler for State {}

impl XdgShellHandler for State {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.shell
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        let scale = self.output.current_scale().fractional_scale();
        let size = self
            .output
            .current_mode()
            .map(|mode| mode.size.to_f64().to_logical(scale).to_i32_round());
        surface.with_pending_state(|state| {
            state.size = size;
            state.states.set(xdg_toplevel::State::Activated);
        });
        self.windows.push(surface);
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        self.windows.retain(|window| *window != surface);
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
