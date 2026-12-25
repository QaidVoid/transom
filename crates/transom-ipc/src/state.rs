//! What a session looks like at a moment, and the events that lead from one
//! moment to the next.

use serde::{Deserialize, Serialize};

use crate::action::{LayoutName, Turn};

/// Everything that programs can know about a session.
///
/// The lists are sorted by the numbers of what is in them. A number belongs to
/// the same thing for the whole session and is never used again.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    /// The outputs, and the monitors that are connected but off.
    pub outputs: Vec<Output>,
    /// The workspaces.
    pub workspaces: Vec<Workspace>,
    /// The windows that can be shown.
    pub windows: Vec<Window>,
    /// The panels, wallpapers and other surfaces outside of windows.
    pub panels: Vec<Panel>,
    /// The keyboards, mice and other input devices.
    pub devices: Vec<Device>,
    /// What the keyboard does.
    pub keyboard: Keyboard,
    /// What became of the configuration.
    pub configuration: Configuration,
}

/// Something that shows a part of the desktop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Output {
    /// Its connector, such as `DP-1`. No other output has it.
    pub connector: String,
    /// What it is recognized by when it returns. The configuration can use this
    /// name in every place that takes an output.
    pub name: String,
    /// The maker of the monitor.
    pub make: Option<String>,
    /// The model of the monitor.
    pub model: Option<String>,
    /// The serial number of the monitor.
    pub serial: Option<String>,
    /// What it shows, or nothing while it is off.
    pub mode: Option<Mode>,
    /// Everything that it can show.
    pub modes: Vec<Mode>,
    /// How many of its pixels one logical pixel takes in each direction.
    pub scale: f64,
    /// How its picture is turned.
    pub turn: Turn,
    /// Its place among the outputs, in logical pixels.
    pub area: Area,
    /// Whether it receives binds and new windows.
    pub is_focused: bool,
    /// Whether it has no monitor, so only programs can see it.
    pub is_virtual: bool,
}

/// The size of a picture and how often it changes.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Mode {
    /// The width in pixels.
    pub width: u16,
    /// The height in pixels.
    pub height: u16,
    /// The refresh rate in hertz.
    pub refresh: f64,
}

/// A rectangle in logical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Area {
    /// The left edge.
    pub x: i32,
    /// The upper edge.
    pub y: i32,
    /// The width.
    pub width: i32,
    /// The height.
    pub height: i32,
}

/// A set of windows that is shown at once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    /// What tells it apart for the whole session.
    pub id: u64,
    /// Its number in actions and in the order. It can change. A scratch
    /// workspace has none, which is 0 here.
    pub number: u32,
    /// Its name, if it has one.
    pub name: Option<String>,
    /// The connector of its output, or nothing while there is none.
    pub output: Option<String>,
    /// Its place among the workspaces of its output, from zero on.
    pub place: usize,
    /// How its windows are arranged.
    pub layout: LayoutName,
    /// Whether its output shows it, maybe below a scratch workspace.
    pub is_shown: bool,
    /// Whether it receives binds and new windows.
    pub is_focused: bool,
    /// Whether it stays when it is empty.
    pub is_kept: bool,
    /// Whether it is a scratch workspace, which covers another one while it is
    /// shown.
    pub is_scratch: bool,
    /// The window that has the focus when the workspace does.
    pub window: Option<u64>,
}

/// A window of a program.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "they do not depend on each other"
)]
pub struct Window {
    /// What tells it apart for the whole session.
    pub id: u64,
    /// The title that its program gave it.
    pub title: String,
    /// The name of its program.
    pub app_id: String,
    /// The number of the process that connected to the compositor.
    pub pid: Option<i32>,
    /// The number of the workspace on which it is. A pinned window is on the one
    /// that shows it.
    pub workspace: u64,
    /// The window that it belongs to.
    pub parent: Option<u64>,
    /// Where it is among the outputs, while one of them shows it.
    pub area: Option<Area>,
    /// Whether it has the focus.
    pub is_focused: bool,
    /// Whether it asked for attention.
    pub is_urgent: bool,
    /// Whether it lies above the tiled ones.
    pub is_floating: bool,
    /// Whether it fills the space that panels leave free.
    pub is_maximized: bool,
    /// Whether it fills its output.
    pub is_fullscreen: bool,
    /// Whether it is out of the way.
    pub is_minimized: bool,
    /// The name of its scratchpad.
    pub scratchpad: Option<String>,
    /// Where it is pinned to.
    pub pin: Option<Pin>,
}

/// The workspaces on which a pinned window is shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pin {
    /// Those of its output.
    Output,
    /// All of them.
    Everywhere,
    /// These, by what tells them apart.
    Workspaces(Vec<u64>),
}

/// A surface outside of windows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Panel {
    /// The name that its program gave it.
    pub name: String,
    /// The connector of its output.
    pub output: String,
    /// Where it lies.
    pub layer: Layer,
}

/// Where a panel lies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    /// Below everything.
    Background,
    /// Below the windows.
    Bottom,
    /// Above the windows, but not above one in fullscreen.
    Top,
    /// Above everything.
    Overlay,
}

/// A keyboard, a mouse or another input device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    /// Its name, which the configuration uses in `device`.
    pub name: String,
    /// The setting of `input` that is about its kind, or `keyboard`. Nothing for
    /// other devices, such as the switch of a lid.
    pub kind: Option<String>,
}

/// What the keyboard does.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keyboard {
    /// The names of its layouts, as in the configuration.
    pub layouts: Vec<String>,
    /// The place of the active one in this list.
    pub active: usize,
    /// The name of the active mode of binds.
    pub mode: Option<String>,
}

/// What became of the configuration.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Configuration {
    /// How often it was loaded.
    pub generation: u32,
    /// What is wrong in the files as they are now. The session uses the
    /// settings from before then.
    pub mistakes: Option<String>,
}

/// A change of the session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    /// The whole state. This is the first event.
    State(Box<State>),
    /// All outputs, because one of them changed.
    Outputs(Vec<Output>),
    /// A workspace that is new or that changed.
    Workspace(Workspace),
    /// A workspace that does not exist any more.
    WorkspaceGone {
        /// What told it apart.
        id: u64,
    },
    /// A window that is new or that changed.
    Window(Window),
    /// A window that does not exist any more.
    WindowGone {
        /// What told it apart.
        id: u64,
    },
    /// All panels, because one of them changed.
    Panels(Vec<Panel>),
    /// All input devices, because one of them came or went.
    Devices(Vec<Device>),
    /// The keyboard changed.
    Keyboard(Keyboard),
    /// The configuration was loaded, or it has other mistakes.
    Configuration(Configuration),
}

impl State {
    /// The events that lead from this state to the other one. After each of
    /// them, what is mentioned somewhere also exists.
    pub fn changes(&self, next: &Self) -> Vec<Event> {
        let mut events = Vec::new();
        if self.outputs != next.outputs {
            events.push(Event::Outputs(next.outputs.clone()));
        }
        let changed = |new: &&Workspace| find(&self.workspaces, new.id) != Some(new);
        let workspaces = next.workspaces.iter().filter(changed);
        events.extend(workspaces.cloned().map(Event::Workspace));
        let changed = |new: &&Window| find(&self.windows, new.id) != Some(new);
        let windows = next.windows.iter().filter(changed);
        events.extend(windows.cloned().map(Event::Window));
        let gone = |old: &&Window| find(&next.windows, old.id).is_none();
        let windows = self.windows.iter().filter(gone);
        events.extend(windows.map(|old| Event::WindowGone { id: old.id }));
        let gone = |old: &&Workspace| find(&next.workspaces, old.id).is_none();
        let workspaces = self.workspaces.iter().filter(gone);
        events.extend(workspaces.map(|old| Event::WorkspaceGone { id: old.id }));
        if self.panels != next.panels {
            events.push(Event::Panels(next.panels.clone()));
        }
        if self.devices != next.devices {
            events.push(Event::Devices(next.devices.clone()));
        }
        if self.keyboard != next.keyboard {
            events.push(Event::Keyboard(next.keyboard.clone()));
        }
        if self.configuration != next.configuration {
            events.push(Event::Configuration(next.configuration.clone()));
        }
        events
    }

    /// Follows an event. A program that does this with every event always has
    /// the present state.
    pub fn apply(&mut self, event: Event) {
        match event {
            Event::State(state) => *self = *state,
            Event::Outputs(outputs) => self.outputs = outputs,
            Event::Workspace(workspace) => put(&mut self.workspaces, workspace),
            Event::WorkspaceGone { id } => self.workspaces.retain(|it| it.id != id),
            Event::Window(window) => put(&mut self.windows, window),
            Event::WindowGone { id } => self.windows.retain(|it| it.id != id),
            Event::Panels(panels) => self.panels = panels,
            Event::Devices(devices) => self.devices = devices,
            Event::Keyboard(keyboard) => self.keyboard = keyboard,
            Event::Configuration(configuration) => self.configuration = configuration,
        }
    }
}

/// Something that has a number for the whole session.
trait Numbered {
    fn id(&self) -> u64;
}

impl Numbered for Workspace {
    fn id(&self) -> u64 {
        self.id
    }
}

impl Numbered for Window {
    fn id(&self) -> u64 {
        self.id
    }
}

fn find<T: Numbered>(list: &[T], id: u64) -> Option<&T> {
    let index = list.binary_search_by_key(&id, T::id).ok()?;
    list.get(index)
}

fn put<T: Numbered>(list: &mut Vec<T>, item: T) {
    match list.binary_search_by_key(&item.id(), T::id) {
        Ok(index) => list[index] = item,
        Err(index) => list.insert(index, item),
    }
}
