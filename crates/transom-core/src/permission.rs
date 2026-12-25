//! What somebody may do.

use std::collections::BTreeSet;

use crate::{
    id::{WindowId, WorkspaceId},
    input::Action,
};

/// What the origin of an action may do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Permissions {
    /// The kinds of actions.
    pub actions: Allowed<ActionKind>,
    /// The workspaces that an action may change or show, together with the
    /// windows on them.
    pub workspaces: Allowed<WorkspaceId>,
}

/// Everything, or only what is listed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Allowed<T> {
    /// Everything, also what does not exist yet.
    #[default]
    All,
    /// Only these.
    Only(BTreeSet<T>),
}

impl<T: Ord> Allowed<T> {
    /// Whether the item is allowed.
    pub fn contains(&self, item: &T) -> bool {
        match self {
            Self::All => true,
            Self::Only(items) => items.contains(item),
        }
    }
}

/// The kind of an [`Action`], without its arguments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ActionKind {
    /// [`Action::ShowWorkspace`] and [`Action::ShowScratchWorkspace`]
    ShowWorkspace,
    /// [`Action::SendToWorkspace`]
    SendToWorkspace,
    /// [`Action::ReorderWorkspace`]
    ReorderWorkspace,
    /// [`Action::SendWorkspaceToOutput`]
    SendWorkspaceToOutput,
    /// [`Action::RenameWorkspace`]
    RenameWorkspace,
    /// [`Action::ToggleKeepWorkspace`]
    ToggleKeepWorkspace,
    /// [`Action::CloseWindow`]
    CloseWindow,
    /// [`Action::Focus`]
    Focus,
    /// [`Action::ChangeWindow`]
    ChangeWindow,
    /// [`Action::MoveView`]
    MoveView,
    /// [`Action::MoveBoundary`]
    MoveBoundary,
    /// [`Action::SetLayout`]
    SetLayout,
    /// [`Action::Float`]
    Float,
    /// [`Action::FocusOtherLayer`]
    FocusOtherLayer,
    /// [`Action::SetState`]
    SetState,
    /// [`Action::FocusWindow`]
    FocusWindow,
    /// [`Action::Pin`] and [`Action::TogglePin`]
    Pin,
    /// [`Action::ShowScratchpad`]
    ShowScratchpad,
    /// [`Action::PutInScratchpad`]
    PutInScratchpad,
}

impl ActionKind {
    /// Every kind of action.
    pub const ALL: [Self; 19] = [
        Self::ShowWorkspace,
        Self::SendToWorkspace,
        Self::ReorderWorkspace,
        Self::SendWorkspaceToOutput,
        Self::RenameWorkspace,
        Self::ToggleKeepWorkspace,
        Self::CloseWindow,
        Self::Focus,
        Self::ChangeWindow,
        Self::MoveView,
        Self::MoveBoundary,
        Self::SetLayout,
        Self::Float,
        Self::FocusOtherLayer,
        Self::SetState,
        Self::FocusWindow,
        Self::Pin,
        Self::ShowScratchpad,
        Self::PutInScratchpad,
    ];
}

impl Action {
    /// The same action with another window than the focused one. Returns nothing
    /// for an action that is not about one window.
    pub fn about(mut self, id: WindowId) -> Option<Self> {
        match &mut self {
            Self::SendToWorkspace { window, .. }
            | Self::CloseWindow(window)
            | Self::ChangeWindow { window, .. }
            | Self::Float { window, .. }
            | Self::SetState { window, .. }
            | Self::Pin { window, .. }
            | Self::TogglePin { window, .. }
            | Self::PutInScratchpad { window, .. } => *window = Some(id),
            _ => return None,
        }
        Some(self)
    }

    /// The kind of this action.
    pub fn kind(&self) -> ActionKind {
        match self {
            Self::ShowWorkspace(_) | Self::ShowScratchWorkspace { .. } => ActionKind::ShowWorkspace,
            Self::SendToWorkspace { .. } => ActionKind::SendToWorkspace,
            Self::ReorderWorkspace { .. } => ActionKind::ReorderWorkspace,
            Self::SendWorkspaceToOutput { .. } => ActionKind::SendWorkspaceToOutput,
            Self::RenameWorkspace { .. } => ActionKind::RenameWorkspace,
            Self::ToggleKeepWorkspace(_) => ActionKind::ToggleKeepWorkspace,
            Self::CloseWindow(_) => ActionKind::CloseWindow,
            Self::Focus { .. } => ActionKind::Focus,
            Self::FocusWindow(_) => ActionKind::FocusWindow,
            Self::Pin { .. } | Self::TogglePin { .. } => ActionKind::Pin,
            Self::ShowScratchpad { .. } => ActionKind::ShowScratchpad,
            Self::PutInScratchpad { .. } => ActionKind::PutInScratchpad,
            Self::ChangeWindow { .. } => ActionKind::ChangeWindow,
            Self::MoveView { .. } => ActionKind::MoveView,
            Self::MoveBoundary { .. } => ActionKind::MoveBoundary,
            Self::SetLayout { .. } => ActionKind::SetLayout,
            Self::Float { .. } => ActionKind::Float,
            Self::FocusOtherLayer => ActionKind::FocusOtherLayer,
            Self::SetState { .. } => ActionKind::SetState,
        }
    }
}
