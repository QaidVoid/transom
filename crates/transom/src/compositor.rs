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
    output::Output,
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::{
            Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource,
            backend::{ClientData, ClientId, GlobalId},
            protocol::{wl_buffer::WlBuffer, wl_seat::WlSeat, wl_surface::WlSurface},
        },
    },
    utils::{Physical, Serial, Size},
    wayland::{
        Dispatch2, GlobalDispatch2,
        buffer::BufferHandler,
        compositor::{
            BufferAssignment, CompositorClientState, CompositorHandler, CompositorState,
            SurfaceAttributes, TraversalAction, add_blocker, add_pre_commit_hook, get_parent,
            is_sync_subsurface, with_states, with_surface_tree_downward,
        },
        dmabuf::{
            DmabufFeedbackBuilder, DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier,
            get_dmabuf,
        },
        output::OutputHandler,
        presentation::PresentationState,
        security_context::{
            SecurityContext, SecurityContextHandler, SecurityContextListenerSource,
            SecurityContextState,
        },
        shell::xdg::{
            PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
        },
        shm::{ShmHandler, ShmState},
        single_pixel_buffer::SinglePixelBufferState,
        viewporter::ViewporterState,
    },
};
use tracing::{debug, info, warn};

use crate::{
    backend::Backend,
    feedback,
    render::{self, DrawError, Surfaces},
    screen::{OutputId, Screen},
    trust::{self, Origin, Pass, Trust},
};

/// How long an output is still known to clients that did not notice that it is
/// gone. Without this, a client that binds it at the wrong moment would be
/// disconnected.
const GRACE: Duration = Duration::from_secs(10);

/// The clock that clients use to tell when their content was seen.
const MONOTONIC: u32 = 1;

/// A running compositor.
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
        mut backend: Backend,
        event_loop: LoopHandle<'static, Self>,
    ) -> io::Result<Self> {
        let display = Display::new().map_err(io::Error::other)?;
        let handle = display.handle();
        SinglePixelBufferState::new::<State>(&handle);
        ViewporterState::new::<State>(&handle);
        PresentationState::new::<State>(&handle, MONOTONIC);
        SecurityContextState::new::<State, _>(&handle, |_| true);
        let state = State {
            compositor: CompositorState::new::<State>(&handle),
            shell: XdgShellState::new::<State>(&handle),
            shm: ShmState::new::<State>(&handle, Vec::new()),
            dmabuf: offer_dmabuf(backend.renderer(), &handle),
            backend,
            event_loop,
            screens: Vec::new(),
            next_output: 1,
            trust: trust::Rules::new(),
            leaving: Vec::new(),
            windows: Vec::new(),
        };
        Ok(Self { display, state })
    }

    /// Starts to show an output, which `create` makes from its number.
    pub(crate) fn add_output(&mut self, create: impl FnOnce(u32) -> Output) -> OutputId {
        let state = &mut self.state;
        let id = OutputId(state.next_output);
        state.next_output += 1;
        let output = create(id.0);
        let global = output.create_global::<State>(&self.display.handle());
        if let Backend::Headless(memory) = &mut state.backend {
            memory.add(output.clone());
        }
        let transform = state.backend.transform();
        state
            .screens
            .push(Screen::new(id, output, global, transform));
        state.move_windows(None, Some(id));
        id
    }

    /// Stops showing an output. Its windows go to another one.
    pub(crate) fn remove_output(&mut self, id: OutputId, now: Duration) {
        let state = &mut self.state;
        let Some(index) = state.screens.iter().position(|screen| screen.id == id) else {
            return;
        };
        let screen = state.screens.remove(index);
        if let Backend::Headless(memory) = &mut state.backend {
            memory.remove(&screen.output);
        }
        self.display
            .handle()
            .disable_global::<State>(screen.global.clone());
        state.leaving.push((now + GRACE, screen.global.clone()));
        let next = state.screens.first().map(|screen| screen.id);
        state.move_windows(Some(id), next);
    }

    /// Adds the client at the other end of `stream`, which comes from `origin`.
    ///
    /// # Errors
    ///
    /// Fails when the client cannot be registered.
    pub fn connect(&mut self, stream: UnixStream, origin: Origin) -> io::Result<()> {
        let client = ClientState {
            compositor: CompositorClientState::default(),
            pass: self.state.trust.pass(origin),
        };
        self.display
            .handle()
            .insert_client(stream, Arc::new(client))?;
        Ok(())
    }

    /// Changes who may use privileged protocols. Until this is called for the
    /// first time, nobody may.
    pub fn trust(&mut self, trust: Trust) {
        self.state.trust.set(trust);
    }

    /// Something that can be read when requests have arrived.
    pub(crate) fn requests(&self) -> io::Result<OwnedFd> {
        self.display.as_fd().try_clone_to_owned()
    }

    /// Handles every request that has arrived and returns their number.
    ///
    /// # Errors
    ///
    /// Fails when the connection to the clients as a whole breaks. A client
    /// that misbehaves is disconnected and does not cause an error.
    pub fn dispatch(&mut self) -> io::Result<usize> {
        self.display.dispatch_clients(&mut self.state)
    }

    /// Sends the clients everything that waits for them.
    ///
    /// # Errors
    ///
    /// Fails under the same conditions as [`Compositor::dispatch`].
    pub fn flush(&mut self) -> io::Result<()> {
        self.display.flush_clients()
    }

    /// Does everything whose time has come, and draws the outputs that changed
    /// and can take a frame.
    ///
    /// # Errors
    ///
    /// Fails when nothing can be drawn any more. A frame that is lost is tried
    /// again and is no error.
    pub(crate) fn run(&mut self, now: Duration) -> Result<(), DrawError> {
        let State {
            screens,
            backend,
            windows,
            leaving,
            ..
        } = &mut self.state;
        for screen in screens {
            let surfaces = surfaces(windows, screen.id);
            screen.elapse(backend, surfaces.clone(), now);
            if screen.is_due() && backend.is_ready() {
                screen.draw(backend, surfaces, now)?;
            }
        }
        leaving.retain(|(until, global)| {
            let is_over = *until <= now;
            if is_over {
                self.display.handle().remove_global::<State>(global.clone());
            }
            !is_over
        });
        Ok(())
    }

    /// The time at which [`run`](Self::run) has something to do, even when no
    /// request arrives.
    pub(crate) fn deadline(&self) -> Option<Duration> {
        let screens = self.state.screens.iter().filter_map(Screen::deadline);
        screens
            .chain(self.state.leaving.iter().map(|(until, _)| *until))
            .min()
    }

    /// Notes that the window which shows the output is done with the last
    /// frame.
    pub(crate) fn refreshed(&mut self, now: Duration) {
        let state = &mut self.state;
        if let Backend::Nested(nested) = &mut state.backend {
            nested.refreshed();
        }
        for screen in &mut state.screens {
            screen.shown(&mut state.backend, now);
        }
    }

    /// Follows a change of the window that shows the output.
    pub(crate) fn resize(&mut self, size: Size<i32, Physical>, scale: f64) {
        let state = &mut self.state;
        let transform = state.backend.transform();
        for screen in &mut state.screens {
            if let Backend::Nested(nested) = &state.backend {
                nested.fit(&screen.output, size, scale);
            }
            screen.fit(transform);
        }
        for window in &self.state.windows {
            self.state.fill_output(window);
            window.toplevel.send_pending_configure();
        }
    }

    pub(crate) fn screens(&self) -> &[Screen] {
        &self.state.screens
    }

    /// The backend, an output, and the surfaces of its windows. Returns nothing
    /// when the output is gone.
    pub(crate) fn scene(
        &mut self,
        id: OutputId,
    ) -> Option<(&mut Backend, &Output, impl Surfaces<'_>)> {
        let State {
            backend,
            screens,
            windows,
            ..
        } = &mut self.state;
        let screen = screens.iter().find(|screen| screen.id == id)?;
        Some((backend, &screen.output, surfaces(windows, id)))
    }
}

/// A window and the output that shows it.
#[derive(Debug)]
struct Window {
    toplevel: ToplevelSurface,
    output: Option<OutputId>,
}

fn surfaces(windows: &[Window], output: OutputId) -> impl Surfaces<'_> {
    windows
        .iter()
        .rev()
        .filter(move |window| window.output == Some(output))
        .map(|window| window.toplevel.wl_surface())
}

#[derive(Debug)]
struct State {
    compositor: CompositorState,
    shell: XdgShellState,
    shm: ShmState,
    dmabuf: DmabufState,
    backend: Backend,
    event_loop: LoopHandle<'static, Compositor>,
    screens: Vec<Screen>,
    next_output: u32,
    trust: trust::Rules,
    leaving: Vec<(Duration, GlobalId)>,
    windows: Vec<Window>,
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
    /// Lets an output draw again.
    fn change(&mut self, output: Option<OutputId>) {
        let mut screens = self.screens.iter_mut();
        if let Some(screen) = screens.find(|screen| Some(screen.id) == output) {
            screen.change();
        }
    }

    /// Gives all windows of one output to another.
    fn move_windows(&mut self, from: Option<OutputId>, to: Option<OutputId>) {
        for window in self.windows.iter_mut().filter(|it| it.output == from) {
            window.output = to;
        }
        for window in self.windows.iter().filter(|it| it.output == to) {
            self.fill_output(window);
            if window.toplevel.is_initial_configure_sent() {
                window.toplevel.send_pending_configure();
            }
        }
        self.change(to);
    }

    /// The output with the fewest windows.
    fn emptiest_output(&self) -> Option<OutputId> {
        let ids = self.screens.iter().map(|screen| screen.id);
        ids.min_by_key(|id| surfaces(&self.windows, *id).count())
    }

    /// Asks a window to take the size of its output.
    fn fill_output(&self, window: &Window) {
        let mut screens = self.screens.iter();
        let Some(screen) = screens.find(|screen| Some(screen.id) == window.output) else {
            return;
        };
        let (size, scale) = render::extent(&screen.output);
        let size = size.to_f64().to_logical(scale).to_i32_round();
        window.toplevel.with_pending_state(|state| {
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

#[derive(Debug)]
struct ClientState {
    compositor: CompositorClientState,
    pass: Pass,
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
        if is_sync_subsurface(surface) {
            return;
        }
        with_surface_tree_downward(
            surface,
            (),
            |_, _, ()| TraversalAction::DoChildren(()),
            |_, states, ()| feedback::collect(states),
            |_, _, ()| true,
        );
        let mut root = surface.clone();
        while let Some(parent) = get_parent(&root) {
            root = parent;
        }
        let mut windows = self.windows.iter();
        let Some(window) = windows.find(|window| *window.toplevel.wl_surface() == root) else {
            return;
        };
        if root == *surface && !window.toplevel.is_initial_configure_sent() {
            window.toplevel.send_configure();
        }
        self.change(window.output);
    }

    fn destroyed(&mut self, surface: &WlSurface) {
        feedback::forget(surface);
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
        let window = Window {
            toplevel: surface,
            output: self.emptiest_output(),
        };
        self.fill_output(&window);
        self.windows.push(window);
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        let mut windows = self.windows.iter();
        if let Some(index) = windows.position(|window| window.toplevel == surface) {
            let window = self.windows.remove(index);
            self.change(window.output);
        }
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

impl SecurityContextHandler for State {
    fn context_created(&mut self, source: SecurityContextListenerSource, context: SecurityContext) {
        let origin = Origin::Sandbox {
            engine: context.sandbox_engine,
            app_id: context.app_id,
        };
        info!(?origin, "a sandbox can connect programs");
        let source = self
            .event_loop
            .insert_source(source, move |stream, (), compositor| {
                if let Err(error) = compositor.connect(stream, origin.clone()) {
                    warn!(%error, "a program in a sandbox could not connect");
                }
            });
        if let Err(error) = source {
            warn!(%error, "a sandbox cannot connect programs");
        }
    }
}

impl<I: Resource, D: Dispatch2<I, Self>> Dispatch<I, D> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &I,
        request: I::Request,
        data: &D,
        handle: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        data.request(state, client, resource, request, handle, init);
    }

    fn destroyed(state: &mut Self, client: ClientId, resource: &I, data: &D) {
        data.destroyed(state, client, resource);
    }
}

/// Every global of every protocol goes through here, so this is the one place
/// that decides who sees it.
impl<I: Resource, D: GlobalDispatch2<I, Self>> GlobalDispatch<I, D> for State {
    fn bind(
        state: &mut Self,
        handle: &DisplayHandle,
        client: &Client,
        resource: New<I>,
        data: &D,
        init: &mut DataInit<'_, Self>,
    ) {
        data.bind(state, handle, client, resource, init);
    }

    fn can_view(client: Client, data: &D) -> bool {
        let state = client.get_data::<ClientState>();
        state.is_some_and(|state| state.pass.admits(I::interface().name)) && data.can_view(&client)
    }
}
