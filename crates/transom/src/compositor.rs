//! The Wayland side of the compositor: its clients, their surfaces and the
//! protocols they speak.

use std::{
    collections::BTreeMap,
    fmt, io,
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixStream,
    },
    sync::Arc,
    time::Duration,
};

use calloop::{Interest, LoopHandle, Mode as Trigger, PostAction, generic::Generic};
use rustix::process::Pid;
use smithay::{
    backend::{
        allocator::{Buffer as _, dmabuf::Dmabuf},
        renderer::{ImportDma, gles::GlesRenderer, sync::Fence, utils::on_commit_buffer_handler},
    },
    input::{SeatState, keyboard::Keycode},
    output::Output,
    reexports::{
        drm::control::crtc,
        input::Device,
        rustix::time::Timespec,
        wayland_protocols::xdg::{
            decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode, shell::server::xdg_toplevel,
        },
        wayland_server::{
            Client, DataInit, Dispatch, Display, DisplayHandle, GlobalDispatch, New, Resource,
            backend::{ClientData, ClientId, DisconnectReason, GlobalId},
            protocol::{
                wl_buffer::WlBuffer, wl_output::WlOutput, wl_seat::WlSeat, wl_surface::WlSurface,
            },
        },
    },
    utils::{Logical, Monotonic, Physical, Point, Serial, Size, Time},
    wayland::{
        Dispatch2, GlobalDispatch2,
        buffer::BufferHandler,
        commit_timing::{CommitTimerStateUserData, CommitTimingManagerState},
        compositor::{
            Barrier, BufferAssignment, CompositorClientState, CompositorHandler, CompositorState,
            SurfaceAttributes, TraversalAction, add_blocker, add_pre_commit_hook, get_parent,
            is_sync_subsurface, with_states, with_surface_tree_downward,
        },
        cursor_shape::CursorShapeManagerState,
        dmabuf::{
            DmabufFeedback, DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier, get_dmabuf,
        },
        drm_syncobj::{DrmSyncobjCachedState, DrmSyncobjHandler, DrmSyncobjState},
        fifo::FifoManagerState,
        fractional_scale::FractionalScaleManagerState,
        keyboard_shortcuts_inhibit::KeyboardShortcutsInhibitState,
        output::OutputManagerState,
        pointer_constraints::PointerConstraintsState,
        pointer_warp::PointerWarpManager,
        presentation::PresentationState,
        relative_pointer::RelativePointerManagerState,
        security_context::{
            SecurityContext, SecurityContextHandler, SecurityContextListenerSource,
            SecurityContextState,
        },
        shell::{
            wlr_layer::WlrLayerShellState,
            xdg::{
                Configure, PopupSurface, PositionerState, ShellClient, ToplevelSurface,
                XdgShellHandler, XdgShellState,
                decoration::{XdgDecorationHandler, XdgDecorationState},
            },
        },
        shm::{ShmHandler, ShmState},
        single_pixel_buffer::SinglePixelBufferState,
        viewporter::ViewporterState,
        xdg_activation::XdgActivationState,
    },
};
use tracing::{debug, info, warn};
use transom_config::{Config, Invalid, OutputSettings, Start};
use transom_core::{
    Action, DragKind, Input, NewOutput, Origin, OutputId, WindowId, WindowState, WorkspaceId,
};

use crate::{
    arrangements::Arrangements,
    backend::Backend,
    captures::Captures,
    carry::Carried,
    children,
    clipboard::{self, Clipboard},
    colors::Colors,
    cursor::{Cursor, Defaults, Visible},
    devices::Devices,
    drag,
    feedback::{self, Sight},
    foreign::{self, Exports},
    hotplug::plain_names,
    idle::Idle,
    image_copy,
    input_method::{self, Writing},
    keyboard::Keyboard,
    layers::{self, Layers},
    limits::{MAX_SANDBOXES, MAX_WAITING, Meter, OWN_ERROR},
    lines::Lines,
    lock::Lock,
    monitors::{Head, Monitors, Names},
    offers,
    pointer::{Pointer, Scroll},
    popups::{Hosts, Popups},
    power::Power,
    presses::{Attention, Presses, Purpose},
    progress::{self, Overlooked},
    recovery::Recovery,
    relations,
    render::{self, DrawError, Element, Picture},
    screen::Screen,
    screencopy,
    switching::OutputPicture,
    taskbars::Taskbars,
    trust::{self, Pass, Source, Trust},
    ui::Ui,
    viewer::Viewer,
    virtual_input::{self, Doer, VirtualKeyboards},
    waits::{Counted, MAX_COMMITS, Waits},
    windows::{FirstUse, Windows},
};

/// How long an output is still known to clients that did not notice that it is
/// gone. Without this, a client that binds it at the wrong moment would be
/// disconnected.
const GRACE: Duration = Duration::from_secs(10);

/// What clients may offer to the user because it works.
const CAPABILITIES: [xdg_toplevel::WmCapabilities; 2] = [
    xdg_toplevel::WmCapabilities::Maximize,
    xdg_toplevel::WmCapabilities::Fullscreen,
];

/// How many nanoseconds a second has.
const NANOSECONDS: u32 = 1_000_000_000;

/// The clock that clients use to tell when their content was seen.
const MONOTONIC: u32 = 1;

/// A running compositor.
///
/// It never waits and never reads a clock. Its owner decides when to handle
/// requests and what time it is.
#[derive(Debug)]
pub struct Compositor {
    display: Display<State>,
    lines: Lines,
    /// The configuration in use.
    pub(crate) config: Option<Config>,
    /// What is wrong in the files of the configuration as they are now.
    pub(crate) mistakes: Option<String>,
    /// Whether programs on the socket want to know the state.
    pub(crate) has_audience: bool,
    /// The state that other programs know, if any of them wanted to.
    pub(crate) known: Option<Arc<transom_ipc::State>>,
    pub(crate) state: State,
}

impl Compositor {
    pub(crate) fn new(
        mut backend: Backend,
        event_loop: LoopHandle<'static, Self>,
        now: Duration,
    ) -> io::Result<Self> {
        let display = Display::new().map_err(io::Error::other)?;
        let handle = display.handle();
        handle.set_default_max_buffer_size(MAX_WAITING);
        SinglePixelBufferState::new::<State>(&handle);
        ViewporterState::new::<State>(&handle);
        PresentationState::new::<State>(&handle, MONOTONIC);
        SecurityContextState::new::<State, _>(&handle, |_| true);
        let config = Config::default();
        let mut seats = SeatState::new();
        let windows = Windows::new(now, &config);
        let cursor = Cursor::new(match backend {
            Backend::Headless(_) => Defaults::none(),
            Backend::Nested(_) | Backend::Displays(_) => Defaults::from_environment(),
        });
        let mut keyboard = Keyboard::new(&mut seats, &handle, config)?;
        let pointer = Pointer::new(&mut keyboard.seat);
        CursorShapeManagerState::new::<State>(&handle);
        PointerConstraintsState::new::<State>(&handle);
        RelativePointerManagerState::new::<State>(&handle);
        PointerWarpManager::new::<State>(&handle);
        virtual_input::offer(&handle);
        input_method::offer(&handle);
        relations::offer(&handle);
        foreign::offer(&handle);
        screencopy::offer(&handle);
        image_copy::offer(&handle);
        let clipboard = Clipboard::new(&handle, &Config::default())?;
        XdgDecorationState::new::<State>(&handle);
        FractionalScaleManagerState::new::<State>(&handle);
        FifoManagerState::unmanaged::<State>(&handle);
        CommitTimingManagerState::unmanaged::<State>(&handle);
        OutputManagerState::new_with_xdg_output::<State>(&handle);
        let offer = offers::usual(backend.renderer());
        let state = State {
            compositor: CompositorState::new_v6::<State>(&handle),
            shell: XdgShellState::new_with_capabilities::<State>(&handle, CAPABILITIES),
            shm: ShmState::new::<State>(&handle, Vec::new()),
            recovery: Recovery::default(),
            dmabuf: offers::dmabuf(backend.renderer(), offer.as_ref(), &handle),
            explicit_sync: offers::explicit_sync(backend.renderer(), &handle),
            offer,
            waits: Waits::default(),
            overlooked: Overlooked::default(),
            freed: Vec::new(),
            backend,
            event_loop,
            screens: Vec::new(),
            monitors: Monitors::default(),
            trust: trust::Rules::new(),
            sandboxes: Arc::default(),
            leaving: Vec::new(),
            remains: Remains::default(),
            windows,
            layers: Layers::new(WlrLayerShellState::new::<State>(&handle)),
            popups: Popups::default(),
            presses: Presses::default(),
            seats,
            keyboard,
            virtual_keyboards: VirtualKeyboards::default(),
            writing: Writing::default(),
            exports: Exports::default(),
            pointer,
            cursor,
            clipboard,
            dragging: Config::default().dragging,
            carried: None,
            display: handle.clone(),
            inhibitors: KeyboardShortcutsInhibitState::new::<State>(&handle),
            activation: XdgActivationState::new::<State>(&handle),
            starts: Vec::new(),
            terminal: None,
            ui: Ui::default(),
            devices: Devices::default(),
            taskbars: Taskbars::new(&handle),
            lock: Lock::new(&handle),
            idle: Idle::new(&handle),
            power: Power::new(&handle),
            colors: Colors::new(&handle),
            captures: Captures::default(),
            arrangements: Arrangements::new(&handle),
            has_news: true,
            is_over: false,
        };
        Ok(Self {
            display,
            lines: Lines::default(),
            config: None,
            mistakes: None,
            has_audience: false,
            known: None,
            state,
        })
    }

    /// Starts to show an output. Returns nothing when there is one with this
    /// name.
    pub(crate) fn add_output(&mut self, output: Output) -> Option<OutputId> {
        let names = plain_names(&output);
        let id = self.state.show_output(output.clone(), names, false)?;
        if let Backend::Headless(memory) = &mut self.state.backend {
            memory.add(output);
        }
        Some(id)
    }

    /// Stops showing an output. Its workspaces go to another one.
    pub(crate) fn remove_output(&mut self, id: OutputId, now: Duration) {
        self.state.remove_output(id, now);
    }

    /// Uses the monitors that are connected, now and whenever that changes.
    /// Returns false when there are some, but none of them can show anything.
    pub(crate) fn use_monitors(
        &mut self,
        settings: &BTreeMap<String, OutputSettings>,
        now: Duration,
    ) -> bool {
        let state = &mut self.state;
        state.monitors.configure(settings);
        state.look_at_monitors();
        state.follow_monitors(now);
        if state.monitors.heads().iter().all(|head| head.is_virtual) {
            warn!("no monitor is connected, so nothing can be seen until one is");
            return true;
        }
        state.screens.iter().any(|screen| !screen.is_virtual)
    }

    /// Notes that monitors may have been connected or disconnected.
    pub(crate) fn look_at_monitors(&mut self) {
        self.state.look_at_monitors();
    }

    /// Makes a token that gives a program the focus, for one that is about to
    /// start.
    pub(crate) fn make_token(&mut self, purpose: Option<Purpose>) -> String {
        self.state.make_token(purpose)
    }

    /// Notes that a program was started, which leads a process group of its own.
    pub(crate) fn started(&mut self, program: Pid, purpose: Option<Purpose>) {
        self.state.presses.started(program, purpose);
    }

    /// Notes that a program ended or could not be started.
    pub(crate) fn program_ended(&mut self, purpose: Option<Purpose>, is_success: bool) {
        if let Some(Purpose::Scratchpad(number)) = purpose {
            self.state.windows.start_ended(number, is_success);
        }
    }

    /// Adds the client at the other end of `stream`, which comes from `source`.
    /// Returns its name.
    ///
    /// # Errors
    ///
    /// Fails when the client cannot be registered.
    pub fn connect(&mut self, stream: UnixStream, source: Source) -> io::Result<ClientId> {
        self.connect_for(stream, source, None)
    }

    /// The workspace with a name, if there is one.
    pub(crate) fn workspace_named(&self, name: &str) -> Option<WorkspaceId> {
        let mut workspaces = self.state.windows.model.workspaces();
        let found = workspaces.find(|(_, workspace)| workspace.name.as_deref() == Some(name));
        found.map(|(id, _)| id)
    }

    /// Adds a client like [`connect`](Self::connect), whose program was started for
    /// something.
    pub(crate) fn connect_for(
        &mut self,
        stream: UnixStream,
        source: Source,
        purpose: Option<Purpose>,
    ) -> io::Result<ClientId> {
        let client = ClientState {
            compositor: CompositorClientState::default(),
            pass: self.state.trust.pass(source),
            attention: Attention::default(),
            meter: Meter::default(),
            commits: Arc::default(),
        };
        let mut handle = self.display.handle();
        let line = stream.try_clone()?;
        let client = handle.insert_client(stream, Arc::new(client))?;
        self.lines.add(&client, line);
        self.state.presses.connected(&client, &handle, purpose);
        Ok(client.id())
    }

    pub(crate) fn window_of(&self, client: &ClientId, surface: u32) -> Option<WindowId> {
        self.state.windows.window_of(client, surface)
    }

    /// Uses another configuration. What is the same as before stays untouched.
    /// Until this is called for the first time, nobody may use a privileged
    /// protocol.
    ///
    /// A client that uses such a protocol without being allowed to any more is
    /// disconnected.
    pub fn configure(&mut self, config: &Config, now: Duration) {
        let old = self.config.replace(config.clone());
        self.state.has_news = true;
        let old = old.as_ref();
        let is_new =
            |is_same: fn(&Config, &Config) -> bool| old.is_none_or(|old| !is_same(old, config));
        let trust = Trust::from(config);
        if old.map(Trust::from).as_ref() != Some(&trust) {
            self.state.trust.set(trust);
            self.end_distrusted();
        }
        self.state.monitors.configure(&config.outputs);
        if is_new(|old, new| {
            old.settings == new.settings && old.border == new.border && old.rules == new.rules
        }) {
            self.state.windows.configure(config);
        }
        if is_new(|old, new| old.panel_rules == new.panel_rules) {
            self.state.layers.configure(&config.panel_rules);
        }
        if is_new(|old, new| old.keyboard == new.keyboard && old.binds == new.binds) {
            self.state.configure_keyboard(config, now);
            self.state.refresh_binds(now);
        }
        if is_new(|old, new| old.clipboard == new.clipboard) {
            self.state.configure_clipboard(config);
        }
        self.state.dragging = config.dragging;
        self.state.lock.configure(config.locker.as_ref());
        if is_new(|old, new| old.devices == new.devices) {
            self.state.devices.configure(&config.devices);
        }
        if is_new(|old, new| old.cursor == new.cursor) {
            self.state.cursor.configure(&config.cursor);
            self.state.change_cursor();
        }
        if old.is_some_and(|old| old.gpu != config.gpu) {
            info!("another graphics card is used from the next start on");
        }
    }

    /// Disconnects the clients that use a protocol which they may not use any
    /// more.
    fn end_distrusted(&self) {
        let handle = self.display.handle();
        let backend = handle.backend_handle();
        for id in self.lines.clients() {
            let Ok(data) = backend.get_client_data(id.clone()) else {
                continue;
            };
            let Some(state) = data.downcast_ref::<ClientState>() else {
                continue;
            };
            let mut misused = None;
            let looked = backend.with_all_objects_for(id.clone(), |object| {
                let needed = trust::privilege(object.interface().name);
                misused = misused.or(needed.filter(|needed| !state.pass.allows(*needed)));
            });
            if let Some(protocol) = misused.filter(|_| looked.is_ok()) {
                warn!(
                    ?protocol,
                    "a client lost its permission and is disconnected"
                );
                backend.kill_client(id.clone(), DisconnectReason::ConnectionClosed);
            }
        }
    }

    /// Uses other cursor themes than those of the environment.
    pub(crate) fn set_cursor_defaults(&mut self, defaults: Defaults) {
        self.state.cursor = Cursor::new(defaults);
    }

    /// The name of the cursor theme and the size that programs should use.
    pub(crate) fn cursor_theme(&self) -> (&str, u16) {
        self.state.cursor.theme()
    }

    /// Moves the pointer to a place among the outputs, in logical pixels.
    pub(crate) fn move_pointer(&mut self, location: Point<f64, Logical>, now: Duration) {
        if !self.state.wake_monitors(now) {
            self.state.move_pointer(location, now);
        }
    }

    /// Moves the pointer by a distance in logical pixels. `raw` is the distance
    /// without acceleration.
    pub(crate) fn push_pointer(
        &mut self,
        distance: Point<f64, Logical>,
        raw: Point<f64, Logical>,
        now: Duration,
    ) {
        if !self.state.wake_monitors(now) {
            self.state.push_pointer(distance, raw, now);
        }
    }

    /// Moves the pointer to a place on an output, where `(0, 0)` is its start
    /// and `(1, 1)` its end. It is the first one when there is no such output.
    pub(crate) fn move_pointer_within(
        &mut self,
        (x, y): (f64, f64),
        output: Option<OutputId>,
        now: Duration,
    ) {
        let screens = &self.state.screens;
        let screen = screens.iter().find(|screen| Some(screen.id) == output);
        if let Some(screen) = screen.or(screens.first()) {
            let area = screen.bounds();
            let place = Point::from((area.size.w * x, area.size.h * y));
            self.move_pointer(area.loc + place, now);
        }
    }

    /// The input devices of this machine.
    pub(crate) fn devices(&mut self) -> &mut Devices {
        self.state.has_news = true;
        &mut self.state.devices
    }

    /// The output that a device belongs to.
    pub(crate) fn output_of(&self, device: &Device) -> Option<OutputId> {
        let output = self.state.devices.output_of(device)?;
        self.state.windows.model.find_output(output).ok()
    }

    /// Handles a button that goes down or up. `code` is that of the kernel.
    pub(crate) fn button(&mut self, code: u32, is_pressed: bool, now: Duration) {
        if !(is_pressed && self.state.wake_monitors(now)) {
            self.state.button(code, is_pressed, &Doer::User, now);
        }
    }

    /// Handles a wheel or fingers on a touchpad.
    pub(crate) fn scroll(&mut self, scroll: Scroll, now: Duration) {
        if !self.state.wake_monitors(now) {
            self.state.scroll(scroll, &Doer::User, now);
        }
    }

    /// Does what somebody asked for. Something that cannot be done changes
    /// nothing.
    pub fn act(&mut self, action: Action, origin: Origin) {
        let _ = self.state.windows.act(action, origin);
    }

    /// Handles a key that goes down or up. `code` is that of XKB, which is the
    /// one of the kernel plus eight.
    pub(crate) fn key(&mut self, code: Keycode, is_pressed: bool, now: Duration) {
        self.state.key(code, is_pressed, now);
    }

    /// Lets go of every key, because nobody will say when they go up.
    pub(crate) fn release_keys(&mut self, now: Duration) {
        self.state.release_keys(now);
    }

    /// What binds, workspaces and scratchpads wanted to be started since the last
    /// call.
    pub(crate) fn take_starts(&mut self) -> Vec<(Start, Option<Purpose>)> {
        std::mem::take(&mut self.state.starts)
    }

    /// Starts the programs of the workspaces that are shown for the first time.
    fn begin_workspaces(&mut self) {
        let Some(config) = &self.config else {
            return;
        };
        for (id, workspace) in self.state.windows.first_uses() {
            let names = match workspace {
                FirstUse::Fixed(number) => config.workspace_startup.get(&number),
                FirstUse::Scratch(name) => config.scratch_workspace_startup.get(&name),
            };
            let names = names.into_iter().flatten();
            let purpose = Some(Purpose::Workspace(id));
            let starts = names.map(|name| (Start::Program(name.clone()), purpose));
            self.state.starts.extend(starts);
        }
    }

    /// Starts the programs of the scratchpads that were shown without a window.
    fn begin_scratchpads(&mut self) {
        for (name, number) in self.state.windows.take_starts() {
            let config = self.config.as_ref();
            let program = config.and_then(|config| config.scratchpad_programs.get(&name));
            match program {
                Some(program) => {
                    let start = Start::Program(program.clone());
                    let purpose = Some(Purpose::Scratchpad(number));
                    self.state.starts.push((start, purpose));
                }
                None => self.state.windows.start_ended(number, false),
            }
        }
    }

    /// The number of the terminal that the user asked for since the last call.
    pub(crate) fn take_terminal(&mut self) -> Option<i32> {
        self.state.terminal.take()
    }

    /// Whether the user wants to end the session.
    pub fn is_over(&self) -> bool {
        self.state.is_over
    }

    /// Shows what is wrong in the configuration that was read last. Without
    /// mistakes, it shows the monitors that are not as the settings say, if
    /// there are any. The settings do not change by this.
    pub fn show_mistakes(&mut self, error: Option<&Invalid>, now: Duration) {
        self.mistakes = error.map(ToString::to_string);
        self.state.has_news = true;
        match error.filter(|_| self.shows_mistakes()) {
            Some(error) => self.state.show_mistakes(error, self.config.is_none(), now),
            None => self.show_refused(now),
        }
    }

    /// Shows the list of all binds.
    pub(crate) fn show_binds(&mut self, now: Duration) {
        self.state.show_binds(Some(true), now);
    }

    fn shows_mistakes(&self) -> bool {
        let config = self.config.as_ref();
        config.is_none_or(|config| config.notices.mistakes)
    }

    fn show_refused(&mut self, now: Duration) {
        match self.state.monitors.refused.is_empty() || !self.shows_mistakes() {
            true => self.state.hide_mistakes(now),
            false => self.state.show_refused(now),
        }
    }

    /// Something that can be read when requests have arrived.
    pub(crate) fn requests(&self) -> io::Result<OwnedFd> {
        self.display.as_fd().try_clone_to_owned()
    }

    /// Handles every request that has arrived by the time `now` and returns
    /// their number.
    ///
    /// # Errors
    ///
    /// Fails when the connection to the clients as a whole breaks. A client
    /// that misbehaves is disconnected and does not cause an error.
    pub fn dispatch(&mut self, now: Duration) -> io::Result<usize> {
        self.state.windows.elapse(now);
        self.lines.cut(&self.display.handle());
        let requests = self.display.dispatch_clients(&mut self.state)?;
        for remove in std::mem::take(&mut self.state.remains.0) {
            remove(&mut self.state);
        }
        self.end_unresponsive();
        Ok(requests)
    }

    fn end_unresponsive(&mut self) {
        self.state.windows.end_unresponsive(&self.display.handle());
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
        self.end_unresponsive();
        self.state.elapse_clipboard(now);
        self.state.repeat_binds(now);
        self.state.elapse_carrying(now);
        self.state.recover(now);
        if self.state.follow_monitors(now) {
            self.show_refused(now);
        }
        self.state.follow_lock(now);
        self.state.elapse(now);
        let freed = std::mem::take(&mut self.state.freed);
        self.release(freed);
        let has_moved = self.state.arrange_layers();
        let is_changed = self.settle(now) | has_moved;
        if is_changed {
            self.state.follow_hosts();
            self.state.arrange_suggestions();
            self.state.tell_outputs();
            self.state.screens.iter_mut().for_each(Screen::change);
        }
        self.begin_workspaces();
        self.begin_scratchpads();
        self.state.follow_ui(now);
        self.state.check_drag();
        self.state.focus_keyboard();
        self.state.check_hold(now);
        self.state.aim(now);
        self.state.check_hold(now);
        self.state.tell_cursor();
        self.state.draw(now)?;
        self.state.capture(now);
        self.state.confirm_lock();
        self.state.follow_idle(now);
        self.state.power.tell(&self.state.screens);
        self.state.colors.follow(&self.state.screens);
        self.state.tell_arrangements();
        self.state.overlooked.check(now);
        self.state.leaving.retain(|(until, global)| {
            let is_over = *until <= now;
            if is_over {
                self.display.handle().remove_global::<State>(global.clone());
            }
            !is_over
        });
        self.tell_others();
        self.lines.cut(&self.display.handle());
        Ok(())
    }

    /// Tells other programs what changed, if any of them wants to know.
    fn tell_others(&mut self) {
        let state = &mut self.state;
        state.windows.list_for_others(&mut state.taskbars.names);
        if self.has_audience || state.taskbars.has_audience() {
            self.refresh_known();
            if let Some(known) = &self.known {
                let State {
                    taskbars,
                    screens,
                    display,
                    ..
                } = &mut self.state;
                taskbars.follow(known, screens, display);
            }
        }
    }

    /// Shows the changes of the layout that are ready. Returns whether there
    /// were any.
    fn settle(&mut self, now: Duration) -> bool {
        self.state.windows.elapse(now);
        let mut is_changed = false;
        loop {
            let is_finished = self.state.windows.settle(now);
            if is_finished {
                self.release(self.state.windows.clients());
            }
            let is_stale = self.state.windows.is_stale();
            is_changed |= is_finished | self.state.windows.refresh();
            if !is_finished && !is_stale {
                break;
            }
        }
        let State {
            windows, screens, ..
        } = &mut self.state;
        let pictures = |id| {
            let mut screens = screens.iter();
            screens.find(|screen| screen.id == id)?.pictures()
        };
        is_changed | windows.admit(pictures, now)
    }

    /// Applies the commits of these clients that nothing holds back any more.
    fn release(&mut self, clients: Vec<Client>) {
        let handle = self.display.handle();
        for client in clients {
            client_state(&client)
                .compositor
                .blocker_cleared(&mut self.state, &handle);
        }
    }

    /// Whether every output shows the latest state.
    pub(crate) fn is_idle(&self) -> bool {
        let state = &self.state;
        let is_shown = state.screens.iter().all(Screen::is_idle);
        state.windows.is_settled() && is_shown && !state.recovery.is_waiting()
    }

    /// The time at which [`run`](Self::run) has something to do, even when no
    /// request arrives.
    pub(crate) fn deadline(&self) -> Option<Duration> {
        let screens = self.state.screens.iter().filter_map(Screen::deadline);
        screens
            .chain(self.state.leaving.iter().map(|(until, _)| *until))
            .chain(self.state.windows.deadline())
            .chain(self.state.keyboard.deadline())
            .chain(self.state.cursor.deadline())
            .chain(self.state.clipboard.deadline())
            .chain(self.state.monitors.deadline())
            .chain(self.state.overlooked.deadline())
            .chain(self.state.recovery.deadline())
            .chain(self.state.openings())
            .chain(self.state.ui.deadline())
            .chain(self.state.lock.deadline())
            .chain(self.state.idle.deadline())
            .chain(self.state.captures.deadline())
            .chain(self.state.carried.as_ref().and_then(Carried::deadline))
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
            screen.shown(&mut state.backend, Sight::at(now), &mut state.freed);
        }
    }

    /// Notes that a monitor shows the frame that was on the way.
    pub(crate) fn appeared(&mut self, crtc: crtc::Handle, sight: Sight) {
        let State {
            backend,
            screens,
            freed,
            ..
        } = &mut self.state;
        let Backend::Displays(displays) = backend else {
            return;
        };
        let output = displays.shown(crtc);
        let screen = screens
            .iter_mut()
            .find(|screen| Some(&screen.output) == output);
        if let Some(screen) = screen {
            screen.shown(backend, sight, freed);
        }
    }

    /// Leaves the monitors and the keyboard to another session.
    pub(crate) fn pause(&mut self, now: Duration) {
        self.release_keys(now);
        self.state.recovery.stop();
        self.state.backend.pause();
    }

    /// Takes the monitors back and draws everything again, as soon as that is
    /// possible.
    pub(crate) fn resume(&mut self, now: Duration) {
        self.state.light(|_| true);
        self.state.recovery.begin(now);
        self.state.recover(now);
    }

    /// Follows a change of the window that shows the output.
    pub(crate) fn resize(&mut self, size: Size<i32, Physical>, scale: f64) {
        let state = &mut self.state;
        let transform = state.backend.transform();
        state.monitors.is_stale = true;
        for screen in state.screens.iter_mut().filter(|it| !it.is_virtual) {
            if let Backend::Nested(nested) = &state.backend {
                nested.fit(&screen.output, size, scale);
            }
            screen.fit(transform);
        }
        state.has_news = true;
        state.layers.disturb();
        state.arrange_layers();
        state.keep_pointer();
    }

    pub(crate) fn backend(&mut self) -> &mut Backend {
        &mut self.state.backend
    }

    pub(crate) fn screens(&self) -> &[Screen] {
        &self.state.screens
    }

    /// The backend and an output. Returns nothing when the output is gone or has
    /// no display.
    pub(crate) fn display(&mut self, id: OutputId) -> Option<(&mut Backend, &Output)> {
        let mut screens = self.state.screens.iter();
        let screen = screens.find(|screen| screen.id == id && !screen.is_virtual)?;
        Some((&mut self.state.backend, &screen.output))
    }

    /// Draws what an output shows to a viewer, from nothing. Returns nothing when
    /// the output is gone.
    pub(crate) fn picture(
        &mut self,
        id: OutputId,
        viewer: Viewer,
        now: Duration,
    ) -> Option<Result<Picture, DrawError>> {
        let State {
            backend,
            screens,
            windows,
            layers,
            popups,
            cursor,
            ui,
            lock,
            pointer,
            ..
        } = &mut self.state;
        let screen = screens.iter().find(|screen| screen.id == id)?;
        ui.render(id);
        let hosts = Hosts { windows, layers };
        let visible = visible(viewer, hosts, popups, cursor, pointer);
        let own = ((cursor, visible), &*ui, &*lock);
        let elements = elements(
            backend.renderer(),
            screen,
            hosts,
            popups,
            own,
            (viewer, now),
        );
        let picture = render::picture(backend.renderer(), &screen.output, &elements);
        Some(picture)
    }
}

/// What a viewer may see of the cursor. Its shape tells what is below it.
pub(crate) fn visible(
    viewer: Viewer,
    hosts: Hosts<'_>,
    popups: &Popups,
    cursor: &Cursor,
    pointer: &Pointer,
) -> Visible {
    let is_open = |host: &WlSurface| hosts.are_open(host, viewer);
    let below = pointer
        .target
        .as_ref()
        .map(|(surface, _)| popups.owner_of(surface));
    let origin = cursor.origin();
    Visible {
        has_image: true,
        has_shape: below.is_none_or(|host| is_open(&host)),
        has_icon: viewer == Viewer::Display
            || origin.is_none_or(|origin| origin.is_some_and(is_open)),
    }
}

/// Everything that an output shows to a viewer, from the topmost element to the
/// lowest.
pub(crate) fn elements<'a>(
    renderer: &mut GlesRenderer,
    screen: &Screen,
    hosts: Hosts<'a>,
    popups: &Popups,
    ((cursor, visible), ui, lock): ((&mut Cursor, Visible), &'a Ui, &Lock),
    (viewer, now): (Viewer, Duration),
) -> Vec<Element<'a>> {
    let Hosts { windows, layers } = hosts;
    let (id, scale) = (screen.id, screen.scale());
    let (above, below) = layers::around(windows, id, viewer);
    let place = (id, scale);
    let mut elements = Vec::new();
    cursor.elements(renderer, screen.bounds(), scale, visible, &mut elements);
    if !lock.is_open() {
        lock.elements(renderer, screen, &mut elements);
        return elements;
    }
    ui.elements(renderer, id, scale, &mut elements);
    popups.elements(renderer, hosts, place, viewer, &mut elements);
    layers.elements(renderer, above, place, viewer, &mut elements);
    windows.elements(renderer, id, scale, (viewer, now), &mut elements);
    layers.elements(renderer, below, place, viewer, &mut elements);
    elements
}

/// Lets an output know when the GPU has finished the frame that was started at
/// `start`. When that is not possible, it counts as finished now.
fn measure(
    event_loop: &LoopHandle<'static, Compositor>,
    finished: OwnedFd,
    id: OutputId,
    start: Duration,
) -> bool {
    let finished = Generic::new(finished, Interest::READ, Trigger::Level);
    let result = event_loop.insert_source(finished, move |_, _, compositor| {
        let mut screens = compositor.state.screens.iter_mut();
        if let Some(screen) = screens.find(|screen| screen.id == id) {
            screen.finished(start);
        }
        compositor.state.recovery.doubt();
        Ok(PostAction::Remove)
    });
    if let Err(error) = result {
        warn!(%error, "nobody can tell when a frame is finished");
        return false;
    }
    true
}

/// The surfaces that want to know about the frames of an output.
fn surfaces<'a>(
    screen: &Screen,
    hosts: Hosts<'a>,
    popups: &'a Popups,
    cursor: &'a Cursor,
    lock: &'a Lock,
) -> impl Iterator<Item = &'a WlSurface> + use<'a> {
    let mut location = cursor.location().into_iter();
    let has_pointer = location.any(|location| screen.bounds().contains(location));
    let cursor = cursor.surfaces().filter(move |_| has_pointer);
    let id = screen.id;
    let popups = popups.surfaces().filter_map(move |(popup, host)| {
        let is_here = hosts.is_on(host, id);
        is_here.then_some(popup)
    });
    let Hosts { windows, layers } = hosts;
    let surfaces = windows.surfaces(id).chain(layers.surfaces(id));
    let session = surfaces.chain(popups).filter(|_| lock.is_open());
    session.chain(lock.surfaces(id)).chain(cursor)
}

/// Cleans up after an object.
type Removal = Box<dyn FnOnce(&mut State)>;

/// What is left to do about the objects of clients that are gone.
#[derive(Default)]
struct Remains(Vec<Removal>);

impl fmt::Debug for Remains {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("Remains")
            .field(&self.0.len())
            .finish()
    }
}

/// Everything that requests of clients and input can change.
#[derive(Debug)]
pub(crate) struct State {
    compositor: CompositorState,
    shell: XdgShellState,
    shm: ShmState,
    dmabuf: DmabufState,
    pub(crate) recovery: Recovery,
    /// What clients learn about the memory they may share.
    pub(crate) offer: Option<DmabufFeedback>,
    /// Is there when the GPU supports it.
    explicit_sync: Option<DrmSyncobjState>,
    waits: Waits,
    overlooked: Overlooked,
    /// The clients that have commits which nothing holds back any more.
    pub(crate) freed: Vec<Client>,
    pub(crate) backend: Backend,
    pub(crate) event_loop: LoopHandle<'static, Compositor>,
    pub(crate) screens: Vec<Screen>,
    pub(crate) monitors: Monitors,
    trust: trust::Rules,
    /// Every sandbox that can connect programs has a copy of this.
    sandboxes: Arc<()>,
    leaving: Vec<(Duration, GlobalId)>,
    remains: Remains,
    pub(crate) windows: Windows,
    pub(crate) layers: Layers,
    pub(crate) popups: Popups,
    pub(crate) presses: Presses,
    pub(crate) activation: XdgActivationState,
    pub(crate) seats: SeatState<Self>,
    pub(crate) keyboard: Keyboard,
    pub(crate) virtual_keyboards: VirtualKeyboards,
    pub(crate) writing: Writing,
    pub(crate) exports: Exports,
    pub(crate) pointer: Pointer,
    pub(crate) cursor: Cursor,
    pub(crate) clipboard: Clipboard,
    pub(crate) dragging: transom_config::Dragging,
    /// What the pointer drags from one client to another.
    pub(crate) carried: Option<Carried>,
    pub(crate) display: DisplayHandle,
    pub(crate) inhibitors: KeyboardShortcutsInhibitState,
    /// What has to be started, and what for.
    pub(crate) starts: Vec<(Start, Option<Purpose>)>,
    /// The number of the terminal that the user wants to see.
    pub(crate) terminal: Option<i32>,
    pub(crate) ui: Ui,
    pub(crate) devices: Devices,
    pub(crate) taskbars: Taskbars,
    pub(crate) lock: Lock,
    pub(crate) idle: Idle,
    pub(crate) power: Power,
    pub(crate) colors: Colors,
    pub(crate) captures: Captures,
    pub(crate) arrangements: Arrangements,
    /// Whether other programs may learn something new, apart from windows.
    pub(crate) has_news: bool,
    /// Whether the user wants to end the session.
    pub(crate) is_over: bool,
}

/// When content of a surface can be taken in that must not be seen before `time`
/// on any output.
fn opening(screens: &[Screen], surface: &WlSurface, time: Duration) -> Duration {
    let openings = screens.iter();
    let openings = openings.filter_map(|screen| screen.opening(surface, time));
    openings.max().unwrap_or(time)
}

impl State {
    /// Adds an output that has something to show it already. Returns nothing
    /// when one is recognized by the same name.
    pub(crate) fn show_output(
        &mut self,
        output: Output,
        names: Names,
        is_virtual: bool,
    ) -> Option<OutputId> {
        let input = Input::OutputAdded(NewOutput {
            identity: names.identity,
            other_names: names.others,
            area: render::area(&output),
            is_virtual,
        });
        let id = self.windows.tell(input).new_output?;
        let global = output.create_global::<Self>(&self.display);
        let transform = self.backend.transform();
        self.screens.push(Screen::new(
            id,
            output,
            global,
            transform,
            self.offer.clone(),
            is_virtual,
        ));
        Some(id)
    }

    /// Stops showing an output. Its workspaces go to another one.
    pub(crate) fn remove_output(&mut self, id: OutputId, now: Duration) {
        let Some(index) = self.screens.iter().position(|screen| screen.id == id) else {
            return;
        };
        let mut screen = self.screens.remove(index);
        screen.let_go(now, &mut self.freed);
        screen.fill(None, None);
        if let Backend::Headless(memory) = &mut self.backend {
            memory.remove(&screen.output);
        }
        screen.output.leave_all();
        self.display.disable_global::<Self>(screen.global.clone());
        self.leaving.push((now + GRACE, screen.global));
        self.close_layers(id);
        self.windows.tell(Input::OutputRemoved(id));
        self.keep_pointer();
    }

    /// What is needed to change the monitors: the backend, the monitors that
    /// are connected, and what the outputs show.
    pub(crate) fn stage(
        &mut self,
        now: Duration,
    ) -> (&mut Backend, &[Head], Vec<OutputPicture<'_>>) {
        let Self {
            screens,
            backend,
            windows,
            layers,
            popups,
            cursor,
            monitors,
            ui,
            lock,
            ..
        } = self;
        let hosts = Hosts { windows, layers };
        let pictures = screens.iter().map(|screen| {
            let own = ((&mut *cursor, Visible::ALL), &*ui, &*lock);
            let elements = elements(
                backend.renderer(),
                screen,
                hosts,
                popups,
                own,
                (Viewer::Display, now),
            );
            (screen.output.clone(), elements)
        });
        let pictures = pictures.collect();
        (backend, monitors.heads(), pictures)
    }

    pub(crate) fn is_nested(&self) -> bool {
        matches!(self.backend, Backend::Nested(_))
    }

    /// Lets the frames become visible whose time has come, and notes which
    /// clients can go on.
    fn elapse(&mut self, now: Duration) {
        if self.cursor.elapse(now) {
            self.change_cursor();
        }
        let State {
            screens,
            backend,
            waits,
            overlooked,
            freed,
            ..
        } = self;
        for screen in &mut *screens {
            screen.elapse(backend, now, freed);
        }
        overlooked.elapse(now, freed);
        waits.elapse(
            |surface, time| opening(screens, surface, time) <= now,
            freed,
        );
    }

    /// When commits can be applied that wait for their time.
    fn openings(&self) -> impl Iterator<Item = Duration> {
        let times = self.waits.times();
        times.map(|(surface, time)| opening(&self.screens, surface, time))
    }

    /// Draws the outputs that changed and can take a frame.
    fn draw(&mut self, now: Duration) -> Result<(), DrawError> {
        if self.screens.iter_mut().any(|screen| screen.is_due(now)) {
            self.check_gpu(now);
        }
        let is_waiting = self.recovery.is_waiting();
        let State {
            event_loop,
            screens,
            backend,
            windows,
            layers,
            popups,
            cursor,
            ui,
            lock,
            colors,
            ..
        } = self;
        let hosts = Hosts { windows, layers };
        for screen in screens {
            if !screen.is_due(now) {
                continue;
            }
            if is_waiting || !backend.is_ready() || screen.is_dark {
                screen.hold();
                continue;
            }
            let (id, scale) = (screen.id, screen.scale());
            if screen.takes_colors() {
                colors.apply(backend, &screen.output, id);
            }
            let (above, below) = layers::around(windows, id, Viewer::Display);
            let targets = screen.coming_targets();
            if lock.is_open() {
                popups.aim(hosts, id, scale, targets);
                layers.aim(above, id, scale, targets);
                windows.aim(id, scale, targets);
                layers.aim(below, id, scale, targets);
                ui.render(id);
            } else {
                lock.aim(id, targets);
            }
            let own = ((&mut *cursor, Visible::ALL), &*ui, &*lock);
            let elements = elements(
                backend.renderer(),
                screen,
                hosts,
                popups,
                own,
                (Viewer::Display, now),
            );
            let surfaces = surfaces(screen, hosts, popups, cursor, lock);
            if let Some(finished) =
                screen.draw(backend, &elements, surfaces, !lock.is_open(), now)?
                && !measure(event_loop, finished, id, now)
            {
                screen.finished(now);
            }
            if ui.is_moving(id) {
                screen.change();
            }
        }
        Ok(())
    }

    /// Lets the outputs draw again that a window or panel is on.
    pub(crate) fn change(&mut self, host: &WlSurface) {
        let State {
            windows,
            layers,
            lock,
            ..
        } = self;
        let hosts = Hosts { windows, layers };
        for screen in &mut self.screens {
            if hosts.is_on(host, screen.id) || lock.is_on(host, screen.id) {
                screen.change();
            }
        }
    }

    /// Holds a commit back until its content can be shown, and until other
    /// windows are ready for the same change of the layout.
    fn hold(&mut self, surface: &WlSurface) {
        if takes_picture_away(surface) {
            self.keep(surface);
            self.windows.leave(surface);
            self.dismiss_popups_of(surface);
        }
        self.count_commit(surface);
        let turn = with_states(surface, progress::take_turn);
        let conditions = [
            self.wait_for_buffer(surface),
            self.wait_for_time(surface),
            turn.filter(|_| !is_sync_subsurface(surface)),
        ];
        let conditions: Vec<_> = conditions.into_iter().flatten().collect();
        let change = self.windows.hold(&root(surface), surface, &conditions);
        for condition in conditions.into_iter().chain(change) {
            add_blocker(surface, condition);
        }
    }

    /// Counts a commit for as long as it waits. A client with too many of them is
    /// disconnected.
    fn count_commit(&self, surface: &WlSurface) {
        let Some(client) = surface.client() else {
            return;
        };
        let commits = &client_state(&client).commits;
        with_states(surface, |states| {
            let mut counted = states.cached_state.get::<Counted>();
            counted.pending().0 = Some(commits.clone());
        });
        if Arc::strong_count(commits) > MAX_COMMITS {
            warn!("a client with too many commits that wait is disconnected");
            surface.post_error(OWN_ERROR, "too many commits wait");
        }
    }

    /// Keeps the picture of a window that goes away.
    fn keep(&mut self, surface: &WlSurface) {
        let screens = &self.screens;
        let scale = |id| {
            let screen = screens.iter().find(|screen| screen.id == id)?;
            Some(render::extent(&screen.output).1)
        };
        self.windows.keep(self.backend.renderer(), surface, scale);
    }

    /// Notes when a commit wants to be seen. Returns what tells that it is time.
    fn wait_for_time(&mut self, surface: &WlSurface) -> Option<Barrier> {
        let timestamp = with_states(surface, |states| {
            let timer = states.data_map.get::<CommitTimerStateUserData>()?;
            timer.borrow_mut().timestamp.take()
        })?;
        let time = Timespec::from(Time::<Monotonic>::from(timestamp));
        let Some(nanoseconds) = u32::try_from(time.tv_nsec)
            .ok()
            .filter(|nanoseconds| *nanoseconds < NANOSECONDS)
        else {
            surface.post_error(OWN_ERROR, "a time has too many nanoseconds");
            return None;
        };
        let seconds = u64::try_from(time.tv_sec).unwrap_or(u64::MAX);
        let end = Barrier::new(false);
        let time = Duration::new(seconds, nanoseconds);
        self.waits.add_time(surface, &end, time);
        Some(end)
    }

    /// Notes that the GPU of a client has finished a buffer.
    fn finish_buffer(&mut self, end: &Barrier, client: &Client) {
        self.waits.finish(end);
        self.freed.push(client.clone());
    }

    /// Lets a commit wait for the GPU of its client. Returns what tells that the
    /// buffer is finished, unless it is already.
    fn wait_for_buffer(&mut self, surface: &WlSurface) -> Option<Barrier> {
        let (buffer, point) = with_states(surface, |states| {
            let mut attributes = states.cached_state.get::<SurfaceAttributes>();
            let buffer = match &attributes.pending().buffer {
                Some(BufferAssignment::NewBuffer(buffer)) => get_dmabuf(buffer).ok().cloned(),
                _ => None,
            };
            let mut points = states.cached_state.get::<DrmSyncobjCachedState>();
            (buffer, points.pending().acquire_point.clone())
        });
        let (buffer, client) = buffer.zip(surface.client())?;
        let end = Barrier::new(false);
        let finished = end.clone();
        let source = match point {
            Some(point) if point.is_signaled() => return None,
            Some(point) => {
                let (_, ready) = point.generate_blocker().ok()?;
                let source = self.event_loop.insert_source(ready, move |(), (), owner| {
                    owner.state.finish_buffer(&finished, &client);
                    Ok(())
                });
                source.ok()?
            }
            None => {
                let (_, ready) = buffer.generate_blocker(Interest::READ).ok()?;
                let source = self.event_loop.insert_source(ready, move |(), _, owner| {
                    owner.state.finish_buffer(&finished, &client);
                    Ok(())
                });
                source.ok()?
            }
        };
        self.waits.add_buffer(surface, &end, source);
        Some(end)
    }
}

/// The surface that a surface belongs to in the end.
pub(crate) fn root(surface: &WlSurface) -> WlSurface {
    let mut root = surface.clone();
    while let Some(parent) = get_parent(&root) {
        root = parent;
    }
    root
}

/// Whether the next commit takes the picture of a surface away.
fn takes_picture_away(surface: &WlSurface) -> bool {
    with_states(surface, |states| {
        let mut attributes = states.cached_state.get::<SurfaceAttributes>();
        matches!(attributes.pending().buffer, Some(BufferAssignment::Removed))
    })
}

fn client_state(client: &Client) -> &ClientState {
    client
        .get_data()
        .expect("every client is inserted with its state")
}

/// When the user dealt with a client.
pub(crate) fn attention(client: &Client) -> &Attention {
    &client_state(client).attention
}

#[derive(Debug)]
struct ClientState {
    compositor: CompositorClientState,
    pass: Pass,
    attention: Attention,
    meter: Meter,
    /// Has one more reference for every commit that waits.
    commits: Arc<()>,
}

impl ClientData for ClientState {}

impl CompositorHandler for State {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        &client_state(client).compositor
    }

    fn new_surface(&mut self, surface: &WlSurface) {
        add_pre_commit_hook::<Self, _>(surface, |state, _, surface| {
            children::note(surface);
            state.hold(surface);
        });
    }

    fn commit(&mut self, surface: &WlSurface) {
        children::settle(surface);
        on_commit_buffer_handler::<Self>(surface);
        if is_sync_subsurface(surface) {
            return;
        }
        with_surface_tree_downward(
            surface,
            (),
            |_, _, ()| TraversalAction::DoChildren(()),
            |surface, states, ()| {
                feedback::collect(states);
                if progress::is_awaited(states) {
                    self.overlooked.add(surface);
                }
            },
            |_, _, ()| true,
        );
        let root = root(surface);
        let host = self.popups.host_of(&root).cloned();
        let host = host.unwrap_or_else(|| root.clone());
        self.greet(&root, &host);
        if root == *surface {
            self.windows.pointer = self.cursor.location().map(drag::pixel);
            self.windows.commit(surface);
            self.layers.commit(surface);
            self.commit_popup(surface);
        }
        self.cursor.committed(surface);
        if self.cursor.surfaces().any(|surface| *surface == root) {
            self.change_cursor();
        }
        self.change(&host);
    }

    fn destroyed(&mut self, surface: &WlSurface) {
        self.waits.forget(surface, &self.event_loop);
        self.change_cursor();
        self.keep(surface);
        feedback::forget(surface);
        self.forget_outputs(surface);
        self.forget_suggestion(surface);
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

impl DrmSyncobjHandler for State {
    fn drm_syncobj_state(&mut self) -> Option<&mut DrmSyncobjState> {
        self.explicit_sync.as_mut()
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
            && !self.backend.is_lost()
        {
            debug!(format = ?buffer.format(), "the memory of a client cannot be read");
            notifier.failed();
            return;
        }
        if let Backend::Displays(displays) = &self.backend {
            displays.adopt(&buffer);
        }
        if notifier.successful::<Self>().is_err() {
            debug!("a client left before its buffer was imported");
        }
    }
}

impl XdgShellHandler for State {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.shell
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        let client = surface.wl_surface().client();
        let process = client.and_then(|it| it.get_credentials(&self.display).ok());
        self.windows.add(surface, process.map(|it| it.pid));
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        self.keep(surface.wl_surface());
        self.windows.remove(&surface);
        self.dismiss_popups_of(surface.wl_surface());
    }

    fn title_changed(&mut self, surface: ToplevelSurface) {
        self.windows.renamed(&surface);
    }

    fn app_id_changed(&mut self, surface: ToplevelSurface) {
        self.windows.renamed(&surface);
    }

    fn parent_changed(&mut self, surface: ToplevelSurface) {
        self.windows.adopted(&surface);
    }

    fn maximize_request(&mut self, surface: ToplevelSurface) {
        let state = WindowState::Maximized;
        self.windows.requested(&surface, state, true, None);
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        let state = WindowState::Maximized;
        self.windows.requested(&surface, state, false, None);
    }

    fn fullscreen_request(&mut self, surface: ToplevelSurface, output: Option<WlOutput>) {
        let state = WindowState::Fullscreen;
        let output = output.as_ref().and_then(Output::from_resource);
        let mut screens = self.screens.iter();
        let screen = screens.find(|screen| Some(&screen.output) == output.as_ref());
        let output = screen.map(|screen| screen.id);
        self.windows.requested(&surface, state, true, output);
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        let state = WindowState::Fullscreen;
        self.windows.requested(&surface, state, false, None);
    }

    fn move_request(&mut self, surface: ToplevelSurface, _: WlSeat, serial: Serial) {
        self.drag_requested(&surface, DragKind::Move, serial);
    }

    fn resize_request(
        &mut self,
        surface: ToplevelSurface,
        _: WlSeat,
        serial: Serial,
        edges: xdg_toplevel::ResizeEdge,
    ) {
        let kind = DragKind::Resize(Some(drag::grips(edges)));
        self.drag_requested(&surface, kind, serial);
    }

    fn ack_configure(&mut self, surface: WlSurface, _: Configure) {
        self.windows.acknowledged(&surface);
    }

    fn client_pong(&mut self, client: ShellClient) {
        self.windows.answered(&client);
    }

    fn client_destroyed(&mut self, client: ShellClient) {
        self.windows.answered(&client);
    }

    fn new_popup(&mut self, surface: PopupSurface, _: PositionerState) {
        if let Some(parent) = surface.get_parent_surface() {
            self.add_popup(surface, parent);
        }
    }

    fn popup_destroyed(&mut self, surface: PopupSurface) {
        self.remove_popup(surface.wl_surface());
    }

    fn grab(&mut self, surface: PopupSurface, _: WlSeat, serial: Serial) {
        self.grab_popup(&surface, serial);
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        self.move_popup(&surface, positioner, token);
    }
}

impl XdgDecorationHandler for State {
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        self.windows.decorated(&toplevel, Some(None));
    }

    fn request_mode(&mut self, toplevel: ToplevelSurface, mode: Mode) {
        self.windows.decorated(&toplevel, Some(Some(mode)));
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        self.windows.decorated(&toplevel, Some(None));
    }

    fn decoration_destroyed(&mut self, toplevel: ToplevelSurface) {
        self.windows.decorated(&toplevel, None);
    }
}

impl SecurityContextHandler for State {
    fn context_created(
        &mut self,
        listener: SecurityContextListenerSource,
        context: SecurityContext,
    ) {
        let source = Source::Sandbox {
            engine: context.sandbox_engine,
            app_id: context.app_id,
        };
        info!(?source, "a sandbox can connect programs");
        if Arc::strong_count(&self.sandboxes) > MAX_SANDBOXES {
            warn!("there are too many sandboxes for another one");
            return;
        }
        let sandbox = self.sandboxes.clone();
        let result = self
            .event_loop
            .insert_source(listener, move |stream, (), compositor| {
                let _ = &sandbox;
                if let Err(error) = compositor.connect(stream, source.clone()) {
                    warn!(%error, "a program in a sandbox could not connect");
                }
            });
        if let Err(error) = result {
            warn!(%error, "a sandbox cannot connect programs");
        }
    }
}

impl<I, D> Dispatch<I, D> for State
where
    I: Resource<Request: 'static> + 'static,
    D: Dispatch2<I, Self> + 'static,
{
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &I,
        request: I::Request,
        data: &D,
        handle: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        let begins_to_listen = clipboard::begins_to_listen(&request);
        data.request(state, client, resource, request, handle, init);
        let meter = &client_state(client).meter;
        meter.note(resource, client, handle, &state.shell);
        if begins_to_listen {
            state.offer_selections_late(client);
        }
        if I::interface().name == WlSeat::interface().name {
            state.listens(client);
        }
    }

    /// Cleans up after an object. When its whole client leaves, this waits until
    /// nothing is left of it. Until then, some of its objects still look as if
    /// they could be told something, which is not so.
    fn destroyed(state: &mut Self, client: ClientId, resource: &I, data: &D) {
        let backend = state.display.backend_handle();
        if backend.get_client_data(client.clone()).is_ok() {
            data.destroyed(state, client, resource);
            return;
        }
        let object = resource.clone();
        state.remains.0.push(Box::new(move |state| {
            if let Some(data) = object.data::<D>() {
                data.destroyed(state, client, &object);
            }
        }));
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
