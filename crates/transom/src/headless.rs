//! A compositor without a display. It draws into memory.

use std::{io, os::unix::net::UnixStream, path::PathBuf, time::Duration};

use calloop::EventLoop;
use smithay::{
    input::keyboard::Keycode,
    output::{Mode, Output, PhysicalProperties, Scale, Subpixel},
    utils::Transform,
};

use transom_config::{Config, Invalid, Start};
use transom_core::{Action, Origin, OutputId, WindowId};
use transom_ipc::{Preview, State, Window};

use crate::{
    backend::Backend,
    compositor::Compositor,
    cursor::Defaults,
    edid::Monitor,
    gl::{CreateError, Device},
    keyboard::XKB_OFFSET,
    memory::Memory,
    modes::Offer,
    monitors::Head,
    presses::Purpose,
    trust::Source,
};

pub use crate::{
    memory::Fate,
    pointer::{Scroll, ScrollAxis, ScrollSource},
    render::{DrawError, Picture},
    screen::Counts,
    viewer::Viewer,
};
pub use smithay::reexports::wayland_server::backend::ClientId;

/// The properties of a virtual output.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VirtualOutput {
    /// The place of the top left corner among the other outputs, in logical
    /// pixels.
    pub position: (i32, i32),
    /// Width in physical pixels.
    pub width: u16,
    /// Height in physical pixels.
    pub height: u16,
    /// The number of physical pixels for each logical one.
    pub scale: f64,
    /// Refresh rate in thousandths of a hertz.
    pub refresh: u32,
}

impl VirtualOutput {
    pub(crate) fn create(self, number: u32) -> Output {
        let mode = Mode {
            size: (i32::from(self.width), i32::from(self.height)).into(),
            refresh: i32::try_from(self.refresh).unwrap_or(i32::MAX),
        };
        let output = Output::new(
            format!("HEADLESS-{number}"),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "Transom".to_owned(),
                model: "Virtual output".to_owned(),
                serial_number: number.to_string(),
            },
        );
        output.set_preferred(mode);
        output.change_current_state(
            Some(mode),
            Some(Transform::Normal),
            Some(Scale::Fractional(self.scale)),
            Some(self.position.into()),
        );
        output
    }
}

/// A monitor that is not real.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VirtualMonitor {
    /// Where it is plugged in, such as `DP-1`.
    pub connector: String,
    /// The serial number, for one that has any.
    pub serial: Option<String>,
    /// The width and height in pixels, and the refresh rate in thousandths of a
    /// hertz. The monitor prefers the first one.
    pub modes: Vec<(u16, u16, u32)>,
}

impl VirtualMonitor {
    fn head(&self) -> Head {
        let modes = self.modes.iter().enumerate();
        let offers = modes.map(|(index, (width, height, refresh))| Offer {
            size: (*width, *height),
            refresh: *refresh,
            is_preferred: index == 0,
            is_interlaced: false,
        });
        Head {
            connector: self.connector.clone(),
            monitor: Monitor {
                make: Some("ABC".to_owned()),
                model: Some("Virtual".to_owned()),
                serial: self.serial.clone(),
            },
            offers: offers.collect(),
            size: (0, 0),
            subpixel: Subpixel::Unknown,
            is_virtual: false,
        }
    }
}

/// The reasons why the headless backend can fail.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The compositor could not talk to its clients.
    #[error("the connection to the clients broke")]
    Io(#[from] io::Error),
    /// The event loop does not work.
    #[error("the event loop failed")]
    Loop(#[from] calloop::Error),
    /// There is no renderer.
    #[error(transparent)]
    Renderer(#[from] CreateError),
    /// The output could not be drawn.
    #[error(transparent)]
    Draw(#[from] DrawError),
}

/// A compositor that runs without a display, with a clock that its owner turns.
#[derive(Debug)]
pub struct Headless {
    event_loop: EventLoop<'static, Compositor>,
    compositor: Compositor,
    outputs: u32,
}

impl Headless {
    /// Starts a compositor without outputs, which draws with `device`.
    ///
    /// # Errors
    ///
    /// Fails when the device cannot be used or the compositor cannot start.
    pub fn new(device: &Device) -> Result<Self, Error> {
        let event_loop = EventLoop::try_new()?;
        let memory = Memory::new(device)?;
        let backend = Backend::Headless(Box::new(memory));
        let mut compositor = Compositor::new(backend, event_loop.handle(), Duration::ZERO)?;
        compositor.has_audience = true;
        Ok(Self {
            event_loop,
            compositor,
            outputs: 0,
        })
    }

    /// Adds an output.
    pub fn add_output(&mut self, output: VirtualOutput) -> OutputId {
        self.outputs += 1;
        self.compositor
            .add_output(output.create(self.outputs))
            .expect("every virtual output has another number")
    }

    /// Plugs a monitor in, in place of the one that is there. The compositor uses
    /// it as the settings say.
    pub fn plug(&mut self, monitor: &VirtualMonitor) {
        if let Backend::Headless(memory) = self.compositor.backend() {
            memory.connect(monitor.head());
        }
        self.compositor.look_at_monitors();
    }

    /// Unplugs the monitor at this connector.
    pub fn unplug(&mut self, connector: &str) {
        if let Backend::Headless(memory) = self.compositor.backend() {
            memory.disconnect(connector);
        }
        self.compositor.look_at_monitors();
    }

    /// Lets the graphics card refuse to show more pixels than this in a second
    /// on all monitors together.
    pub fn limit(&mut self, pixels: Option<u32>) {
        if let Backend::Headless(memory) = self.compositor.backend() {
            memory.limit(pixels.map(|pixels| i64::from(pixels) * 1000));
        }
    }

    /// Lets every output refuse other colors from now on.
    pub fn keep_colors(&mut self) {
        if let Backend::Headless(memory) = self.compositor.backend() {
            memory.keeps_colors = true;
        }
    }

    /// How bright an output shows each step of red, then of green and blue.
    /// Returns nothing when it shows them as they are.
    pub fn colors(&mut self, output: OutputId) -> Option<Vec<u16>> {
        match self.compositor.display(output)? {
            (Backend::Headless(memory), output) => memory.colors(output).map(Into::into),
            _ => None,
        }
    }

    /// Decides what becomes of the next changes of monitors that the graphics
    /// card did not refuse. Those after them work.
    pub fn decide(&mut self, fates: impl IntoIterator<Item = Fate>) {
        if let Backend::Headless(memory) = self.compositor.backend() {
            memory.decide(fates);
        }
    }

    /// The output that stands for the monitor at this connector.
    pub fn output_at(&self, connector: &str) -> Option<OutputId> {
        let mut screens = self.compositor.screens().iter();
        let screen = screens.find(|screen| screen.output.name() == connector)?;
        Some(screen.id)
    }

    /// Takes an output away at the time `now`.
    pub fn remove_output(&mut self, output: OutputId, now: Duration) {
        self.compositor.remove_output(output, now);
    }

    /// Adds the client at the other end of `stream`, which comes from `source`.
    /// Returns its name.
    ///
    /// # Errors
    ///
    /// Fails when the client cannot be registered.
    pub fn connect(&mut self, stream: UnixStream, source: Source) -> Result<ClientId, Error> {
        Ok(self.compositor.connect(stream, source)?)
    }

    /// The open window of a client whose main surface has this number in its
    /// connection.
    pub fn window_of(&self, client: &ClientId, surface: u32) -> Option<WindowId> {
        self.compositor.window_of(client, surface)
    }

    /// Adds a client like [`connect`](Self::connect), as one of a program that was
    /// started for the workspace with this name.
    ///
    /// # Errors
    ///
    /// Fails when the client cannot be registered.
    pub fn connect_for(&mut self, stream: UnixStream, workspace: &str) -> Result<ClientId, Error> {
        let source = Source::Ordinary;
        let workspace = self.compositor.workspace_named(workspace);
        Ok(self
            .compositor
            .connect_for(stream, source, workspace.map(Purpose::Workspace))?)
    }

    /// Adds a client like [`connect`](Self::connect), as one of the program that
    /// was started for a scratchpad. `number` is that of the start, which counts
    /// from 1.
    ///
    /// # Errors
    ///
    /// Fails when the client cannot be registered.
    pub fn connect_for_scratchpad(
        &mut self,
        stream: UnixStream,
        number: u64,
    ) -> Result<ClientId, Error> {
        let source = Source::Ordinary;
        Ok(self
            .compositor
            .connect_for(stream, source, Some(Purpose::Scratchpad(number)))?)
    }

    /// Makes the token that the program gets which is started for a scratchpad.
    pub fn token_for_scratchpad(&mut self, number: u64) -> String {
        self.compositor
            .make_token(Some(Purpose::Scratchpad(number)))
    }

    /// Notes that the program that was started for a scratchpad ended.
    pub fn scratchpad_program_ended(&mut self, number: u64, is_success: bool) {
        self.compositor
            .program_ended(Some(Purpose::Scratchpad(number)), is_success);
    }

    /// Uses another configuration.
    pub fn configure(&mut self, config: &Config, now: Duration) {
        self.compositor.configure(config, now);
    }

    /// Shows what is wrong in a configuration, or takes that away.
    pub fn show_mistakes(&mut self, error: Option<&Invalid>, now: Duration) {
        self.compositor.show_mistakes(error, now);
    }

    /// Whether the user has ended the session.
    pub fn is_over(&self) -> bool {
        self.compositor.is_over()
    }

    /// Lets a key go down or up at the time `now`. `code` is that of the
    /// kernel.
    pub fn key(&mut self, code: u32, is_pressed: bool, now: Duration) {
        let code = Keycode::new(code.saturating_add(XKB_OFFSET));
        self.compositor.key(code, is_pressed, now);
    }

    /// Moves the pointer at the time `now`, to a place among the outputs in
    /// logical pixels.
    pub fn move_pointer(&mut self, x: f64, y: f64, now: Duration) {
        self.compositor.move_pointer((x, y).into(), now);
    }

    /// Moves the pointer by a distance in logical pixels at the time `now`, as a
    /// mouse does. `raw` is the distance without acceleration.
    pub fn push_pointer(&mut self, distance: (f64, f64), raw: (f64, f64), now: Duration) {
        self.compositor
            .push_pointer(distance.into(), raw.into(), now);
    }

    /// Lets a button of the mouse go down or up at the time `now`. `code` is
    /// that of the kernel.
    pub fn button(&mut self, code: u32, is_pressed: bool, now: Duration) {
        self.compositor.button(code, is_pressed, now);
    }

    /// Turns a wheel, or moves fingers on a touchpad, at the time `now`.
    pub fn scroll(&mut self, scroll: Scroll, now: Duration) {
        self.compositor.scroll(scroll, now);
    }

    /// Takes cursor themes from a directory. The one with the name `default` is
    /// used when the configuration names none. Without this call, there is only
    /// the built-in cursor.
    pub fn use_cursor_themes(&mut self, directory: PathBuf) {
        self.compositor.set_cursor_defaults(Defaults {
            directories: vec![directory],
            ..Defaults::none()
        });
    }

    /// What binds and workspaces wanted to be started since the last call. Nothing
    /// starts by itself.
    pub fn take_starts(&mut self) -> Vec<Start> {
        let starts = self.compositor.take_starts().into_iter();
        starts.map(|(start, _)| start).collect()
    }

    /// Does what somebody asked for.
    pub fn act(&mut self, action: Action, origin: Origin) {
        self.compositor.act(action, origin);
    }

    /// The state that other programs know, once there was a first turn.
    pub fn known(&self) -> Option<&State> {
        self.compositor.known.as_deref()
    }

    /// The state that other programs would see if they looked now.
    pub fn describe(&self) -> State {
        self.compositor.describe()
    }

    /// Does what another program asks for, with this window or with the focused
    /// one.
    ///
    /// # Errors
    ///
    /// Fails with the reason when this is not possible. Nothing happens then.
    pub fn act_for_program(
        &mut self,
        action: transom_ipc::Action,
        window: Option<u64>,
        now: Duration,
    ) -> Result<(), String> {
        self.compositor.act_for_program(action, window, now)
    }

    /// What would change with this configuration.
    pub fn preview(&self, config: &Config) -> Preview {
        self.compositor.preview(config)
    }

    /// Lets the user pick a window with the next click, for another program.
    ///
    /// # Errors
    ///
    /// Fails with the reason when the pointer is busy.
    pub fn start_pick(&mut self, now: Duration) -> Result<(), String> {
        self.compositor.start_pick(now)
    }

    /// What the user picked since the last call: nothing yet, or no window, or
    /// this one.
    pub fn take_pick(&mut self) -> Option<Option<Window>> {
        self.compositor.take_pick()
    }

    /// Does everything there is to do at the time `now`. Returns the number of
    /// requests that were handled.
    ///
    /// # Errors
    ///
    /// Fails when the connection to the clients as a whole breaks, or when
    /// nothing can be drawn any more.
    pub fn dispatch(&mut self, now: Duration) -> Result<usize, Error> {
        self.event_loop
            .dispatch(Duration::ZERO, &mut self.compositor)?;
        let requests = self.compositor.dispatch(now)?;
        self.compositor.run(now)?;
        self.compositor.flush()?;
        Ok(requests)
    }

    /// The next time at which there is something to do without a request.
    pub fn deadline(&self) -> Option<Duration> {
        self.compositor.deadline()
    }

    /// Whether every output shows the latest state.
    pub fn is_idle(&self) -> bool {
        self.compositor.is_idle()
    }

    /// Lets the GPU forget everything that was drawn, now or during the next
    /// frame.
    pub fn lose_gpu(&mut self, is_drawing: bool) {
        if let Backend::Headless(memory) = self.compositor.backend() {
            memory.lose(is_drawing);
        }
    }

    /// Lets the next attempts to get the GPU or the display back fail.
    pub fn resist(&mut self, attempts: u32) {
        if let Backend::Headless(memory) = self.compositor.backend() {
            memory.resist(attempts);
        }
    }

    /// Leaves the display to another session at the time `now`.
    pub fn pause(&mut self, now: Duration) {
        self.compositor.pause(now);
    }

    /// Takes the display back at the time `now`.
    pub fn resume(&mut self, now: Duration) {
        self.compositor.resume(now);
    }

    /// Lets an output refuse the next frames.
    pub fn refuse(&mut self, output: OutputId, frames: u32) {
        if let Some((Backend::Headless(memory), output)) = self.compositor.display(output) {
            memory.refuse(output, frames);
        }
    }

    /// Lets the next frame of an output come this many refreshes too late.
    pub fn delay(&mut self, output: OutputId, refreshes: u32) {
        if let Some((Backend::Headless(memory), output)) = self.compositor.display(output) {
            memory.delay(output, refreshes);
        }
    }

    /// Lets an output take this long for every frame that is drawn.
    pub fn slow_down(&mut self, output: OutputId, work: Duration) {
        if let Some((Backend::Headless(memory), output)) = self.compositor.display(output) {
            memory.slow_down(output, work);
        }
    }

    /// Lets an output show the picture of a client directly when that fills it.
    /// In the next frames, as many as `objections` says, a test finds that this
    /// is not possible.
    pub fn take_pictures(&mut self, output: OutputId, objections: u32) {
        if let Some((Backend::Headless(memory), output)) = self.compositor.display(output) {
            memory.take_pictures(output, objections);
        }
    }

    /// What became of the frames of an output, or nothing when it is gone.
    pub fn counts(&self, output: OutputId) -> Option<Counts> {
        let mut screens = self.compositor.screens().iter();
        let screen = screens.find(|screen| screen.id == output)?;
        Some(screen.counts)
    }

    /// The frame that an output shows. Returns nothing when it is gone or has
    /// not shown one.
    ///
    /// # Errors
    ///
    /// Fails when a GL operation fails.
    pub fn picture(&mut self, output: OutputId) -> Result<Option<Picture>, Error> {
        match self.compositor.display(output) {
            Some((Backend::Headless(memory), output)) => Ok(memory.picture(output)?),
            _ => Ok(None),
        }
    }

    /// Draws from nothing what an output shows to a viewer at the time `now`.
    /// Returns nothing when the output is gone.
    ///
    /// # Errors
    ///
    /// Fails when a GL operation fails.
    pub fn full_redraw(
        &mut self,
        output: OutputId,
        viewer: Viewer,
        now: Duration,
    ) -> Result<Option<Picture>, Error> {
        Ok(self.compositor.picture(output, viewer, now).transpose()?)
    }
}
