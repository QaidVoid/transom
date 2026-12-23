//! What enters the model, and what comes out of it.

use std::collections::BTreeSet;

use crate::{
    builtin::LayoutKind,
    geometry::{Direction, Rect, Size},
    id::{OutputId, WindowId, WorkspaceId},
    layout::{Gaps, Step, ViewChange, WindowCommand},
    permission::{ActionKind, Permissions},
    scroller::ScrollerSettings,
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
    /// An output went away. One that is only turned off is still there. Its
    /// workspaces move to another output and return with it.
    OutputRemoved(OutputId),
    /// The settings were loaded.
    Configured(Settings),
    /// A window opened.
    WindowOpened {
        /// Where it should be. When there is no such workspace and none can
        /// be created, it opens on the present one.
        workspace: WorkspaceRef,
        /// Whether it becomes the selected window of its workspace.
        select: bool,
        /// Who chose the workspace.
        origin: Origin,
    },
    /// The program of a window said how small it can be.
    WindowLimited {
        /// The window.
        window: WindowId,
        /// Its smallest size.
        min: Size,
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

/// Everything that a user can ask for by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Shows a workspace on its output and makes that output the active one.
    ShowWorkspace(WorkspaceRef),
    /// Sends a window to a workspace, where it becomes the selected one.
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
    Focus(Step),
    /// Changes a window in the layout of its workspace.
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

/// A way to say which output is meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputRef {
    /// The one with this id.
    Id(OutputId),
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
    /// What it is recognized by.
    pub identity: OutputIdentity,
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
    /// The space around windows.
    pub gaps: Gaps,
    /// The layout of a workspace for which nobody chose another one.
    pub layout: LayoutKind,
    /// The settings of the scroller.
    pub scroller: ScrollerSettings,
    /// The settings of the tile layout.
    pub tile: TileSettings,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            fixed: Vec::new(),
            dynamic: true,
            gaps: Gaps::default(),
            layout: LayoutKind::default(),
            scroller: ScrollerSettings::default(),
            tile: TileSettings::default(),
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
    /// Whether another window has the focus, or another output is active.
    pub focus: bool,
    /// Whether a window opened, closed or got another home, or something
    /// about the place of windows changed on any workspace.
    pub windows: bool,
    /// Whether the list of workspaces, a number, a name or a shown workspace
    /// changed.
    pub workspaces: bool,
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
}
