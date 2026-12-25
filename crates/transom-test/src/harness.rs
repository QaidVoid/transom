use std::{
    ops::{Index, IndexMut},
    os::unix::net::UnixStream,
    path::PathBuf,
    time::Duration,
};

use transom::{
    gl::Device,
    headless::{Counts, Fate, Headless, Picture, Scroll, Viewer, VirtualMonitor, VirtualOutput},
    trust::Source,
};
use transom_config::{Config, Invalid, Start};
use transom_core::{Action, Origin, OutputId};
use transom_ipc::{Preview, State};

use crate::{Client, Hostile};

/// Identifies a client of a [`Harness`]. Index the harness with it to reach
/// the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct ClientId(usize);

/// A compositor with its clients and a virtual clock.
///
/// Every method panics when the compositor fails or when a client is
/// disconnected, because the test cannot continue in a useful way.
#[derive(Debug)]
pub struct Harness {
    compositor: Headless,
    clients: Vec<Client>,
    output: OutputId,
    now: Duration,
    /// What a program knows that follows every event.
    known: State,
}

impl Harness {
    /// Starts a compositor with one output.
    ///
    /// # Panics
    ///
    /// Panics when software GL is not installed.
    pub fn new(output: VirtualOutput) -> Self {
        let device = Device::software().unwrap_or_else(|error| panic!("{error}"));
        Self::on_device(output, &device)
    }

    /// Starts a compositor with one output that draws with a device of the
    /// test's choice.
    ///
    /// # Panics
    ///
    /// Panics when the device cannot be used.
    pub fn on_device(output: VirtualOutput, device: &Device) -> Self {
        let mut compositor = start(device, &Config::default());
        Self {
            output: compositor.add_output(output),
            compositor,
            clients: Vec::new(),
            now: Duration::ZERO,
            known: State::default(),
        }
    }

    /// Starts a compositor that uses these monitors as the settings say. The
    /// first one that is on counts as the first output.
    ///
    /// # Panics
    ///
    /// Panics when software GL is not installed, or when no monitor is on.
    pub fn on_monitors(monitors: &[VirtualMonitor], config: &Config) -> Self {
        let device = Device::software().unwrap_or_else(|error| panic!("{error}"));
        let mut compositor = start(&device, config);
        for monitor in monitors {
            compositor.plug(monitor);
        }
        compositor
            .dispatch(Duration::ZERO)
            .expect("the compositor uses the monitors");
        let mut connectors = monitors.iter().map(|monitor| &*monitor.connector);
        let output = connectors.find_map(|connector| compositor.output_at(connector));
        Self {
            output: output.expect("a monitor is on"),
            compositor,
            clients: Vec::new(),
            now: Duration::ZERO,
            known: State::default(),
        }
    }

    /// Plugs a monitor in, in place of the one that is there.
    pub fn plug(&mut self, monitor: &VirtualMonitor) {
        self.settle();
        self.compositor.plug(monitor);
        self.settle();
    }

    /// Unplugs the monitor at this connector.
    pub fn unplug(&mut self, connector: &str) {
        self.settle();
        self.compositor.unplug(connector);
        self.settle();
    }

    /// Lets the graphics card refuse to show more pixels than this in a second
    /// on all monitors together.
    pub fn limit(&mut self, pixels: Option<u32>) {
        self.compositor.limit(pixels);
    }

    /// Lets every output refuse other colors from now on.
    pub fn keep_colors(&mut self) {
        self.compositor.keep_colors();
    }

    /// How bright an output shows each step of red, then of green and blue.
    /// Returns nothing when it shows them as they are.
    pub fn colors(&mut self, output: OutputId) -> Option<Vec<u16>> {
        self.compositor.colors(output)
    }

    /// Decides what becomes of the next changes of monitors that the graphics
    /// card did not refuse. Those after them work.
    pub fn decide(&mut self, fates: impl IntoIterator<Item = Fate>) {
        self.compositor.decide(fates);
    }

    /// The output that stands for the monitor at this connector.
    pub fn output_at(&self, connector: &str) -> Option<OutputId> {
        self.compositor.output_at(connector)
    }

    /// Whether an output shows nothing at all, not even the background.
    ///
    /// # Panics
    ///
    /// Panics when the picture cannot be read.
    pub fn is_black(&mut self, output: OutputId) -> bool {
        let picture = self.compositor.picture(output);
        picture.expect("the picture can be read").is_none()
    }

    /// The time that it is for the compositor.
    pub fn now(&self) -> Duration {
        self.now
    }

    /// The output that the compositor started with.
    pub fn first_output(&self) -> OutputId {
        self.output
    }

    /// Adds another output.
    pub fn add_output(&mut self, output: VirtualOutput) -> OutputId {
        self.compositor.add_output(output)
    }

    /// Takes an output away.
    pub fn remove_output(&mut self, output: OutputId) {
        self.compositor.remove_output(output, self.now);
    }

    /// Lets the GPU forget everything that was drawn.
    pub fn lose_gpu(&mut self) {
        self.compositor.lose_gpu(false);
    }

    /// Lets the GPU forget everything while it draws the next frame.
    pub fn lose_gpu_while_drawing(&mut self) {
        self.compositor.lose_gpu(true);
    }

    /// Lets the next attempts to get the GPU or the display back fail.
    pub fn resist(&mut self, attempts: u32) {
        self.compositor.resist(attempts);
    }

    /// Leaves the display to another session.
    pub fn pause(&mut self) {
        self.compositor.pause(self.now);
        self.settle();
    }

    /// Takes the display back.
    pub fn resume(&mut self) {
        self.compositor.resume(self.now);
        self.settle();
    }

    /// Lets an output refuse the next frames.
    pub fn refuse(&mut self, output: OutputId, frames: u32) {
        self.compositor.refuse(output, frames);
    }

    /// Lets the next frame of an output come this many refreshes too late.
    pub fn delay(&mut self, output: OutputId, refreshes: u32) {
        self.compositor.delay(output, refreshes);
    }

    /// Lets an output take this long for every frame that is drawn.
    pub fn slow_down(&mut self, output: OutputId, work: Duration) {
        self.compositor.slow_down(output, work);
    }

    /// Lets an output show the picture of a client directly when that fills it.
    /// In the next frames, as many as `objections` says, a test finds that this
    /// is not possible.
    pub fn take_pictures(&mut self, output: OutputId, objections: u32) {
        self.compositor.take_pictures(output, objections);
    }

    /// What became of the frames of an output.
    ///
    /// # Panics
    ///
    /// Panics when the output is gone.
    pub fn counts(&self, output: OutputId) -> Counts {
        self.compositor.counts(output).expect("the output exists")
    }

    /// Uses another configuration than the built-in one.
    pub fn configure(&mut self, config: &Config) {
        self.compositor.configure(config, self.now);
    }

    /// Shows what is wrong in a configuration, or takes that away.
    pub fn show_mistakes(&mut self, error: Option<&Invalid>) {
        self.compositor.show_mistakes(error, self.now);
    }

    /// Whether the user has ended the session.
    pub fn is_over(&self) -> bool {
        self.compositor.is_over()
    }

    /// Does what the user asked for with a key.
    pub fn act(&mut self, action: Action) {
        self.settle();
        self.compositor.act(action, Origin::User);
        self.settle();
    }

    /// Lets a key go down. `code` is that of the kernel.
    pub fn press(&mut self, code: u32) {
        self.settle();
        self.compositor.key(code, true, self.now);
        self.settle();
    }

    /// Lets a key go up. `code` is that of the kernel.
    pub fn release(&mut self, code: u32) {
        self.settle();
        self.compositor.key(code, false, self.now);
        self.settle();
    }

    /// Presses keys in this order and releases them in the opposite one.
    pub fn tap(&mut self, codes: &[u32]) {
        for code in codes {
            self.press(*code);
        }
        for code in codes.iter().rev() {
            self.release(*code);
        }
    }

    /// Moves the pointer to a place among the outputs, in logical pixels.
    pub fn point(&mut self, x: f64, y: f64) {
        self.settle();
        self.compositor.move_pointer(x, y, self.now);
        self.settle();
    }

    /// Moves the pointer by a distance in logical pixels, as a mouse does. Without
    /// acceleration, it would be half as far.
    pub fn push(&mut self, x: f64, y: f64) {
        self.settle();
        let raw = (x / 2.0, y / 2.0);
        self.compositor.push_pointer((x, y), raw, self.now);
        self.settle();
    }

    /// Lets a button of the mouse go down. `code` is that of the kernel.
    pub fn press_button(&mut self, code: u32) {
        self.settle();
        self.compositor.button(code, true, self.now);
        self.settle();
    }

    /// Lets a button of the mouse go up. `code` is that of the kernel.
    pub fn release_button(&mut self, code: u32) {
        self.settle();
        self.compositor.button(code, false, self.now);
        self.settle();
    }

    /// Turns a wheel, or moves fingers on a touchpad.
    pub fn scroll(&mut self, scroll: Scroll) {
        self.settle();
        self.compositor.scroll(scroll, self.now);
        self.settle();
    }

    /// Takes cursor themes from a directory instead of using the built-in
    /// cursor.
    pub fn use_cursor_themes(&mut self, directory: PathBuf) {
        self.compositor.use_cursor_themes(directory);
    }

    /// What binds and workspaces wanted to be started since the last call.
    pub fn take_starts(&mut self) -> Vec<Start> {
        self.compositor.take_starts()
    }

    /// Connects a new client, which is an ordinary program.
    ///
    /// # Panics
    ///
    /// Panics when the client cannot connect.
    pub fn connect(&mut self) -> ClientId {
        self.connect_from(Source::Ordinary)
    }

    /// Connects a new client that comes from `source`.
    ///
    /// # Panics
    ///
    /// Panics when the client cannot connect.
    pub fn connect_from(&mut self, source: Source) -> ClientId {
        let (ours, theirs) = UnixStream::pair().expect("a socket pair can be created");
        self.compositor
            .connect(theirs, source)
            .expect("the compositor accepts a client");
        self.add(ours)
    }

    /// Connects a new client of a program that was started for the workspace with
    /// this number.
    ///
    /// # Panics
    ///
    /// Panics when the client cannot connect.
    pub fn connect_for(&mut self, workspace: u32) -> ClientId {
        let (ours, theirs) = UnixStream::pair().expect("a socket pair can be created");
        self.compositor
            .connect_for(theirs, workspace)
            .expect("the compositor accepts a client");
        self.add(ours)
    }

    /// Connects a new client of the program that was started for a scratchpad.
    /// `number` is that of the start, which counts from 1.
    ///
    /// # Panics
    ///
    /// Panics when the client cannot connect.
    pub fn connect_for_scratchpad(&mut self, number: u64) -> ClientId {
        let (ours, theirs) = UnixStream::pair().expect("a socket pair can be created");
        self.compositor
            .connect_for_scratchpad(theirs, number)
            .expect("the compositor accepts a client");
        self.add(ours)
    }

    /// The token that the program got which was started for a scratchpad.
    pub fn token_for_scratchpad(&mut self, number: u64) -> String {
        self.compositor.token_for_scratchpad(number)
    }

    /// Lets the program end that was started for a scratchpad.
    pub fn end_scratchpad_program(&mut self, number: u64, is_success: bool) {
        self.compositor.scratchpad_program_ended(number, is_success);
        self.settle();
    }

    /// Connects a new client that knows the protocols for windows and panels only
    /// up to this version.
    ///
    /// # Panics
    ///
    /// Panics when the client cannot connect.
    pub fn connect_old(&mut self, version: u32) -> ClientId {
        let (ours, theirs) = UnixStream::pair().expect("a socket pair can be created");
        self.compositor
            .connect(theirs, Source::Ordinary)
            .expect("the compositor accepts a client");
        self.join(Client::new(ours, version))
    }

    /// Connects a client that may send anything. The harness does not care what
    /// becomes of it.
    ///
    /// # Panics
    ///
    /// Panics when the client cannot connect.
    pub fn connect_hostile(&mut self) -> Hostile {
        let (ours, theirs) = UnixStream::pair().expect("a socket pair can be created");
        self.compositor
            .connect(theirs, Source::Ordinary)
            .expect("the compositor accepts a client");
        let mut client = Hostile::new(ours);
        self.settle();
        client.read();
        client
    }

    /// Adds a client that has connected by itself.
    ///
    /// # Panics
    ///
    /// Panics when the client is disconnected.
    pub fn add(&mut self, stream: UnixStream) -> ClientId {
        self.join(Client::new(stream, u32::MAX))
    }

    fn join(&mut self, client: Client) -> ClientId {
        self.clients.push(client);
        self.settle();
        ClientId(self.clients.len() - 1)
    }

    /// Lets the compositor and the clients talk until nobody has anything left
    /// to say. The clock does not move.
    ///
    /// # Panics
    ///
    /// Panics when a client is disconnected.
    pub fn settle(&mut self) {
        loop {
            for client in &mut self.clients {
                client.exchange();
            }
            let requests = self
                .compositor
                .dispatch(self.now)
                .expect("the compositor handles requests");
            let events: usize = self.clients.iter_mut().map(Client::exchange).sum();
            if requests == 0 && events == 0 {
                break;
            }
        }
        let state = self.compositor.known().expect("there was a turn");
        for event in self.known.changes(state) {
            self.known.apply(event);
        }
        assert_eq!(
            self.known,
            self.compositor.describe(),
            "a program that follows the events misses something"
        );
    }

    /// What a program knows about the session that follows every event.
    pub fn known(&self) -> &State {
        &self.known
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
    pub fn start_pick(&mut self) -> Result<(), String> {
        self.settle();
        let result = self.compositor.start_pick(self.now);
        self.settle();
        result
    }

    /// The title of the window that the user picked since the last call. The
    /// outer value is missing until the user did something, and the inner one
    /// when that picked no window.
    pub fn take_pick(&mut self) -> Option<Option<String>> {
        let window = self.compositor.take_pick()?;
        Some(window.map(|window| window.title))
    }

    /// Does what another program asks for, with this window or with the focused
    /// one.
    ///
    /// # Errors
    ///
    /// Fails with the reason when this is not possible.
    pub fn ask(&mut self, action: transom_ipc::Action, window: Option<u64>) -> Result<(), String> {
        self.settle();
        let result = self.compositor.act_for_program(action, window, self.now);
        self.settle();
        result
    }

    /// Moves the clock forward and lets everything happen in its time.
    ///
    /// # Panics
    ///
    /// Panics when a client is disconnected.
    pub fn advance(&mut self, duration: Duration) {
        let end = self.now + duration;
        self.settle();
        while self.step(end) {}
        self.now = end;
    }

    /// Moves the clock forward until every output shows the latest state.
    ///
    /// # Panics
    ///
    /// Panics when an output still changes after ten seconds, or when a client
    /// is disconnected.
    pub fn show(&mut self) {
        self.settle();
        let end = self.now + Duration::from_secs(10);
        while !self.compositor.is_idle() {
            assert!(self.step(end), "an output did not come to rest");
        }
    }

    /// Moves the clock to the next event that is not later than `end`. Returns
    /// whether there was one.
    fn step(&mut self, end: Duration) -> bool {
        let Some(next) = self.compositor.deadline().filter(|next| *next <= end) else {
            return false;
        };
        assert!(next > self.now, "the compositor missed a deadline");
        self.now = next;
        self.settle();
        true
    }

    /// What the first output shows once it has come to rest.
    ///
    /// # Panics
    ///
    /// Panics under the same conditions as [`show`](Self::show).
    pub fn picture(&mut self) -> Picture {
        self.show();
        self.visible(self.output)
    }

    /// What an output shows at this moment.
    ///
    /// # Panics
    ///
    /// Panics when the output is gone or has not shown a frame yet.
    pub fn visible(&mut self, output: OutputId) -> Picture {
        self.compositor
            .picture(output)
            .expect("the picture can be read")
            .expect("the output has shown a frame")
    }

    /// The present state of an output, drawn from nothing.
    ///
    /// # Panics
    ///
    /// Panics when the output is gone or cannot be drawn.
    pub fn full_redraw(&mut self, output: OutputId) -> Picture {
        self.redraw_for(output, Viewer::Display)
    }

    /// What a viewer sees of an output at present, drawn from nothing.
    ///
    /// # Panics
    ///
    /// Panics under the same conditions as [`full_redraw`](Self::full_redraw).
    pub fn redraw_for(&mut self, output: OutputId, viewer: Viewer) -> Picture {
        self.compositor
            .full_redraw(output, viewer, self.now)
            .expect("the output can be drawn")
            .expect("the output exists")
    }
}

/// Starts a compositor without outputs.
fn start(device: &Device, config: &Config) -> Headless {
    let mut compositor = Headless::new(device)
        .unwrap_or_else(|error| panic!("the compositor did not start: {error}"));
    compositor.configure(config, Duration::ZERO);
    compositor
}

impl Index<ClientId> for Harness {
    type Output = Client;

    fn index(&self, id: ClientId) -> &Client {
        &self.clients[id.0]
    }
}

impl IndexMut<ClientId> for Harness {
    fn index_mut(&mut self, id: ClientId) -> &mut Client {
        &mut self.clients[id.0]
    }
}
