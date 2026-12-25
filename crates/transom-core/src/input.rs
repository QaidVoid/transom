//! What enters the model, and what comes out of it.

use std::collections::BTreeMap;

use std::collections::BTreeSet;

use crate::{
    builtin::LayoutKind,
    floating::{FloatCommand, FloatingSettings, Limits, Spot},
    geometry::{Direction, Point, Rect, Size},
    id::{OutputId, WindowId, WorkspaceId},
    layout::{Gaps, Length, Step, ViewChange, WindowCommand},
    permission::{ActionKind, Permissions},
    scroller::ScrollerSettings,
    state::{DragKind, Handling},
    tile::TileSettings,
};

/// Everything that can change the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// An output appeared.
    OutputAdded(NewOutput),
    /// An output has another size or place.
    OutputChanged {
        /// The output.
        output: OutputId,
        /// Its place among the other outputs.
        area: Rect,
        /// The part of it that panels leave free.
        usable: Rect,
    },
    /// An output is called something else now, besides its identity.
    OutputRenamed {
        /// The output.
        output: OutputId,
        /// Its other names.
        other_names: Vec<OutputIdentity>,
    },
    /// An output went away. One that is only turned off is still there. Its
    /// workspaces move to another output and return with it.
    OutputRemoved(OutputId),
    /// The settings were loaded.
    Configured(Settings),
    /// A window opened.
    WindowOpened(NewWindow),
    /// The program of a window said which sizes it accepts.
    WindowLimited {
        /// The window.
        window: WindowId,
        /// The sizes.
        limits: Limits,
    },
    /// A window has a size now. It may differ from the one it should have.
    WindowSized {
        /// The window.
        window: WindowId,
        /// The size that its program gave it.
        size: Size,
    },
    /// The program of a window said which one it belongs to.
    WindowOwned {
        /// The window.
        window: WindowId,
        /// Its parent.
        parent: Option<WindowId>,
        /// Whether its parent waits for it.
        is_modal: bool,
    },
    /// A window wants attention.
    WindowUrgent(WindowId),
    /// Somebody takes hold of a window to move or resize it by hand. It gets
    /// the focus, and a pinned one stays on its output until it is let go.
    DragStarted {
        /// The window.
        window: WindowId,
        /// What happens to it.
        kind: DragKind,
        /// Where the pointer is among the outputs.
        at: Point,
    },
    /// The pointer that holds a window moved to this place among the outputs.
    DragMoved(Point),
    /// What happens when the window is let go is something else now.
    DragHandled(Handling),
    /// The window is let go where the pointer is.
    DragEnded,
    /// The start of a program for a scratchpad ended.
    ScratchpadStarted {
        /// The name of the scratchpad.
        name: String,
        /// The number of the start, from [`Changes::start`].
        number: u64,
        /// The window that it brought, or none when it failed or took too
        /// long.
        window: Option<WindowId>,
        /// Whether the window gets the focus when it is shown.
        select: bool,
    },
    /// The pointer is over something else than before, or a button was
    /// pressed.
    Pointer {
        /// The output below it.
        output: OutputId,
        /// The window below it.
        window: Option<WindowId>,
        /// Whether a button was pressed there.
        is_pressed: bool,
    },
    /// A window closed.
    WindowClosed(WindowId),
    /// Somebody asked for something.
    Action {
        /// What they asked for.
        action: Action,
        /// Who asked.
        origin: Origin,
        /// What they may do.
        permissions: Permissions,
    },
}

/// A window that opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewWindow {
    /// Where it should be. When there is no such workspace and none can be
    /// created, it opens on the present one. One with a parent opens where
    /// that is.
    pub workspace: WorkspaceRef,
    /// Whether it becomes the selected window of its workspace.
    pub select: bool,
    /// Who chose the workspace.
    pub origin: Origin,
    /// The program that it is from, if that has a name.
    pub app: Option<String>,
    /// Where the pointer is among the outputs.
    pub pointer: Option<Point>,
    /// The window it belongs to, as a dialog does.
    pub parent: Option<WindowId>,
    /// Whether its parent waits for it and gives it the focus.
    pub is_modal: bool,
    /// Whether it can have the focus.
    pub accepts_focus: bool,
    /// The sizes that its program accepts.
    pub limits: Limits,
    /// The size that its program would like, if it is known.
    pub size: Option<Size>,
    /// The width and the height that it gets when it floats. Without them it
    /// has the size that its program would like.
    pub lengths: [Option<Length>; 2],
    /// Whether it floats. Without a choice, a window with a parent or with
    /// one fixed size does, and one on a floating workspace too.
    pub floating: Option<bool>,
    /// Where it floats. Without a choice, a dialog is centered above its
    /// parent, and the settings say what happens to others.
    pub spot: Option<Spot>,
    /// Whether it is maximized.
    pub is_maximized: bool,
    /// Whether it is fullscreen.
    pub is_fullscreen: bool,
}

impl Default for NewWindow {
    fn default() -> Self {
        Self {
            workspace: WorkspaceRef::Current,
            select: true,
            origin: Origin::Default,
            app: None,
            pointer: None,
            parent: None,
            is_modal: false,
            accepts_focus: true,
            limits: Limits::default(),
            size: None,
            lengths: [None; 2],
            floating: None,
            spot: None,
            is_maximized: false,
            is_fullscreen: false,
        }
    }
}

/// Everything that a user can ask for by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Shows a workspace on its output and makes that output the active one.
    ShowWorkspace(WorkspaceRef),
    /// Lets a scratch workspace cover what the active output shows, or hides it.
    /// Showing any other workspace of the output hides it too.
    ShowScratchWorkspace {
        /// The name of the workspace.
        name: String,
        /// Whether to show it.
        switch: Switch,
    },
    /// Sends a window to a workspace, where it becomes the selected one. Its
    /// dialogs and its parent go with it.
    SendToWorkspace {
        /// The window, or the focused one.
        window: Option<WindowId>,
        /// Whether the group it is in goes with it, such as its column.
        whole_group: bool,
        /// Where it goes.
        workspace: WorkspaceRef,
        /// Whether the workspace is shown afterward.
        follow: bool,
    },
    /// Moves a workspace by one step in the order of its output. Its number
    /// stays the same.
    ReorderWorkspace {
        /// The workspace.
        workspace: WorkspaceRef,
        /// Whether it moves toward the end.
        forward: bool,
    },
    /// Moves a workspace to another output and shows it there. It belongs to
    /// that output from then on.
    SendWorkspaceToOutput {
        /// The workspace.
        workspace: WorkspaceRef,
        /// The output.
        output: OutputRef,
    },
    /// Gives a workspace a name or takes it away.
    RenameWorkspace {
        /// The workspace.
        workspace: WorkspaceRef,
        /// The new name.
        name: Option<String>,
    },
    /// Keeps a dynamic workspace also when it is empty, or stops keeping it.
    ToggleKeepWorkspace(WorkspaceRef),
    /// Asks a window to close, or the focused one.
    CloseWindow(Option<WindowId>),
    /// Gives the focus to the window that is one step away on the current
    /// workspace. Without one, it stays where it is.
    Focus {
        /// The step.
        step: Step,
        /// Whether it goes on to the next output in that direction.
        across_outputs: bool,
    },
    /// Gives the focus to a window wherever it is, and shows it.
    FocusWindow(WindowRef),
    /// Shows or hides the window of a scratchpad. When it has none, its
    /// program is started. It counts as shown when it is on the current
    /// workspace, and otherwise it is brought there.
    ShowScratchpad {
        /// The name of the scratchpad.
        name: String,
        /// Whether to show it.
        switch: Switch,
    },
    /// Puts a window with its dialogs into a scratchpad and hides it, or takes
    /// it out. It then returns to its home.
    PutInScratchpad {
        /// The window, or none for the focused one.
        window: Option<WindowId>,
        /// The name of the scratchpad, or none to take it out.
        name: Option<String>,
    },
    /// Pins a window with its dialogs, or unpins it. An unpinned window stays
    /// on the workspace that shows it.
    Pin {
        /// The window, or none for the focused one.
        window: Option<WindowId>,
        /// Where it is shown, or none to unpin it.
        to: Option<PinTo>,
    },
    /// Pins a window, or unpins it when it has this pin already.
    TogglePin {
        /// The window, or none for the focused one.
        window: Option<WindowId>,
        /// Where it is shown.
        to: PinTo,
    },
    /// Changes a window in the layout of its workspace. One that floats knows
    /// only the commands for its size, for the center and for one step.
    ChangeWindow {
        /// The window, or the focused one.
        window: Option<WindowId>,
        /// What happens to it.
        command: WindowCommand,
    },
    /// Moves the view of a workspace that is larger than its output.
    MoveView {
        /// The workspace.
        workspace: WorkspaceRef,
        /// How it moves.
        change: ViewChange,
    },
    /// Moves a line between windows, which gives one side more space.
    MoveBoundary {
        /// The workspace.
        workspace: WorkspaceRef,
        /// The place of the line in [`Plan::boundaries`](crate::Plan::boundaries).
        index: usize,
        /// How far it moves to the right or down.
        by: i32,
    },
    /// Gives a workspace another layout. One that it had before returns as it
    /// was.
    SetLayout {
        /// The workspace.
        workspace: WorkspaceRef,
        /// The layout.
        layout: LayoutKind,
    },
    /// Makes a window float, or changes one that does.
    Float {
        /// The window, or the focused one.
        window: Option<WindowId>,
        /// What happens to it.
        command: FloatCommand,
    },
    /// Turns a state of a window on or off. The states do not change each
    /// other, and none of them changes the place of the window.
    SetState {
        /// The window, or the focused one.
        window: Option<WindowId>,
        /// The state.
        state: WindowState,
        /// What happens to it.
        switch: Switch,
    },
    /// Gives the focus to the floating window that had it last, or to the
    /// tiled one if a floating one has it now.
    FocusOtherLayer,
}

/// Something that a window can be, apart from where its place is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowState {
    /// It fills the space that panels leave free. A tiled one does so while
    /// no other tile was used after it.
    Maximized,
    /// It fills its output and covers the panels, while no other tile was
    /// used after it. Floating windows that are used after it lie above it.
    Fullscreen,
    /// It is not shown and has no space, and neither do its dialogs. One that
    /// comes back is the selected window.
    Minimized,
}

/// A way to change something that is on or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    /// Turns it on.
    On,
    /// Turns it off.
    Off,
    /// Turns it on when it is off, and off when it is on.
    Toggle,
}

impl Switch {
    /// What it is afterward.
    pub(crate) fn apply(self, now: bool) -> bool {
        match self {
            Self::On => true,
            Self::Off => false,
            Self::Toggle => !now,
        }
    }
}

/// Who caused something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// The user, with a key, a button or a gesture.
    User,
    /// The program of the window.
    Client,
    /// Another program.
    Program,
    /// A rule of the configuration.
    Rule(Definition),
    /// A function of the configuration.
    Hook(Definition),
    /// Nobody chose anything, so the default applied.
    Default,
}

/// Something that the configuration defines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Definition {
    /// Its place among the others of its kind.
    pub index: u32,
    /// Which loading of the configuration it belongs to.
    pub generation: u32,
}

/// A way to say which workspace is meant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceRef {
    /// The one that the active output shows.
    Current,
    /// The one after the current one, or the current one at the end.
    Next,
    /// The one before the current one, or the current one at the start.
    Previous,
    /// The one that the active output showed before the current one.
    Last,
    /// The one with this id.
    Id(WorkspaceId),
    /// The one with this number. With dynamic workspaces, showing it or
    /// sending a window there creates it.
    Number(u32),
    /// The one with this name.
    Name(String),
    /// The one that this output shows.
    On(OutputRef),
}

impl WorkspaceRef {
    /// Whether this means the same workspace no matter which one is shown.
    pub(crate) fn is_absolute(&self) -> bool {
        matches!(self, Self::Id(_) | Self::Name(_) | Self::Number(_))
    }
}

/// The start of the program of a scratchpad.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Start {
    /// The name of the scratchpad.
    pub scratchpad: String,
    /// Its number, which no other start has.
    pub number: u64,
}

/// Where a pinned window should be shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinTo {
    /// On every workspace of its output.
    Output,
    /// On every workspace.
    Everywhere,
    /// On these workspaces.
    Workspaces(Vec<WorkspaceRef>),
}

/// A way to say which window should have the focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowRef {
    /// The one with this id.
    Id(WindowId),
    /// The one that had the focus before the present one.
    Last,
    /// The one that asked for attention last.
    Urgent,
}

/// A way to say which output is meant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputRef {
    /// The one with this id.
    Id(OutputId),
    /// The one with this identity or other name.
    Identity(OutputIdentity),
    /// The active one.
    Active,
    /// The one after the active one from left to right, and the first one
    /// after the last.
    Next,
    /// The closest one in a direction from the active one, among those that
    /// a person can see. Without one, it is the active one itself.
    Toward(Direction),
}

/// What makes an output the same one when it returns, such as its connector
/// or its serial number.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OutputIdentity(pub String);

/// An output that appears.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewOutput {
    /// What it is recognized by when it returns.
    pub identity: OutputIdentity,
    /// What else it can be called, such as its connector.
    pub other_names: Vec<OutputIdentity>,
    /// Its place among the other outputs.
    pub area: Rect,
    /// Whether nobody can see it, because it has no monitor. Workspaces never
    /// go to such an output by themselves.
    pub is_virtual: bool,
}

/// The settings of the workspaces and layouts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The workspaces that always exist, in their order.
    pub fixed: Vec<FixedWorkspace>,
    /// Whether further workspaces come and go as they are used.
    pub dynamic: bool,
    /// Whether the user goes back to the workspace before by showing the current
    /// one again.
    pub show_again_goes_back: bool,
    /// Whether the window below the pointer gets the focus without a click.
    pub focus_follows_pointer: bool,
    /// The space around windows.
    pub gaps: Gaps,
    /// The layout of a workspace for which nobody chose another one.
    pub layout: LayoutKind,
    /// The settings of the scroller.
    pub scroller: ScrollerSettings,
    /// The settings of the tile layout.
    pub tile: TileSettings,
    /// The settings of floating windows.
    pub floating: FloatingSettings,
    /// The scratch workspaces that always exist, by name, with the layout of each
    /// that has its own.
    pub scratch_workspaces: BTreeMap<String, Option<LayoutKind>>,
    /// The settings of scratchpads, by name. One without any can be used too.
    pub scratchpads: BTreeMap<String, ScratchpadSettings>,
}

/// The settings of a scratchpad.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScratchpadSettings {
    /// Whether it has a program that can be started.
    pub has_program: bool,
    /// Where its window is shown. Without one, a window that comes in keeps its
    /// place, and one that was started for it opens in the center.
    pub spot: Option<Spot>,
    /// Whether it hides when another window gets the focus.
    pub hides_without_focus: bool,
    /// Whether every workspace of its output shows it while it is open.
    pub is_everywhere: bool,
    /// The name of a group. Opening it hides the others of the same group.
    pub group: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            fixed: Vec::new(),
            dynamic: true,
            show_again_goes_back: false,
            focus_follows_pointer: false,
            gaps: Gaps::default(),
            layout: LayoutKind::default(),
            scroller: ScrollerSettings::default(),
            tile: TileSettings::default(),
            floating: FloatingSettings::default(),
            scratch_workspaces: BTreeMap::new(),
            scratchpads: BTreeMap::new(),
        }
    }
}

/// A workspace that always exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixedWorkspace {
    /// Its number, from 1 to [`MAX_WORKSPACE_NUMBER`](crate::MAX_WORKSPACE_NUMBER).
    pub number: u32,
    /// Its name.
    pub name: Option<String>,
    /// The output it belongs to.
    pub output: Option<OutputIdentity>,
    /// Its layout, if it is not the usual one.
    pub layout: Option<LayoutKind>,
}

/// What the rest of the compositor has to do after an input. It is empty when
/// the input had no effect.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    /// The id of the output that was added.
    pub new_output: Option<OutputId>,
    /// The id of the window that opened.
    pub new_window: Option<WindowId>,
    /// The windows that should be asked to close.
    pub close: BTreeSet<WindowId>,
    /// The outputs whose windows changed.
    pub arrange: BTreeSet<OutputId>,
    /// Whether another window has the focus, or another output is active or
    /// the chosen one.
    pub focus: bool,
    /// Whether a window opened, closed or got another home, or something
    /// about the place of windows changed on any workspace.
    pub windows: bool,
    /// Whether the list of workspaces, a number, a name or a shown workspace
    /// changed.
    pub workspaces: bool,
    /// The program of a scratchpad that has to be started.
    pub start: Option<Start>,
}

/// Why an input was refused. The model is the same as before.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    /// Whoever asked may not do this kind of thing.
    #[error("this needs the permission {0:?}")]
    ActionNotAllowed(ActionKind),
    /// Whoever asked may not touch this workspace or its windows.
    #[error("this workspace is out of bounds")]
    WorkspaceNotAllowed,
    /// The output is not there.
    #[error("there is no such output")]
    NoSuchOutput,
    /// An output with this identity is there already.
    #[error("an output with this identity exists already")]
    OutputExists,
    /// The workspace does not exist and cannot be created.
    #[error("there is no such workspace")]
    NoSuchWorkspace,
    /// The window does not exist.
    #[error("there is no such window")]
    NoSuchWindow,
    /// The window is not in view, or it fills too much to be moved or resized.
    #[error("this window cannot be dragged now")]
    NotDraggable,
    /// Nobody holds a window.
    #[error("no window is dragged")]
    NothingDragged,
    /// The window would belong to itself, directly or through others.
    #[error("a window cannot belong to itself")]
    OwnParent,
    /// Too many windows belong to each other in one line.
    #[error("too many windows belong to each other in one line")]
    NestedTooDeep,
    /// No window has the focus.
    #[error("no window has the focus")]
    NothingFocused,
    /// The number is not between 1 and the largest one.
    #[error("{0} cannot be the number of a workspace")]
    InvalidNumber(u32),
    /// Two workspaces would have the same number.
    #[error("two workspaces have the number {0}")]
    NumberTwice(u32),
    /// Two workspaces would have the same name.
    #[error("two workspaces have the name {0:?}")]
    NameTwice(String),
    /// A scratch workspace has no place among the others, and it keeps its name.
    #[error("this is a scratch workspace")]
    ScratchWorkspace,
    /// The scratchpad has another window.
    #[error("the scratchpad {0:?} has another window")]
    ScratchpadTaken(String),
    /// The scratchpad has no window, and no program that could bring one.
    #[error("the scratchpad {0:?} has no window and no program")]
    NothingToStart(String),
    /// The start of a program is over, or a newer one took its place.
    #[error("this start is over")]
    StartIsOver,
}
