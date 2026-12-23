//! Workspaces, and the order in which an output has them.

use crate::{
    id::{OutputId, WindowId, WorkspaceId},
    input::OutputIdentity,
};

/// The largest number that a user can give to a workspace.
pub const MAX_WORKSPACE_NUMBER: u32 = 9999;

/// A set of windows that is shown together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    /// Its number, which no other workspace has.
    pub number: u32,
    /// Its name, which no other workspace has.
    pub name: Option<String>,
    /// Whether the settings name it, so that it always exists.
    pub fixed: bool,
    /// Whether the user keeps it although the settings do not name it.
    pub kept: bool,
    /// The output it is on, or none while it waits for one.
    pub output: Option<OutputId>,
    /// The output it belongs to and returns to.
    pub preferred: Option<OutputIdentity>,
    /// The windows that have their home here. The one that was used last
    /// comes last.
    pub windows: Vec<WindowId>,
}

impl Workspace {
    /// The window that gets the focus when the workspace does.
    pub fn selected(&self) -> Option<WindowId> {
        self.windows.last().copied()
    }

    pub(crate) fn is_disposable(&self) -> bool {
        !self.fixed && !self.kept && self.windows.is_empty()
    }
}

/// The workspaces of one output in their order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Strip {
    pub(crate) order: Vec<WorkspaceId>,
    pub(crate) shown: Option<WorkspaceId>,
    pub(crate) last: Option<WorkspaceId>,
}

impl Strip {
    pub(crate) fn position(&self, id: WorkspaceId) -> Option<usize> {
        self.order.iter().position(|other| *other == id)
    }

    pub(crate) fn show(&mut self, id: WorkspaceId) -> bool {
        if self.shown == Some(id) {
            return false;
        }
        self.last = self.shown.replace(id);
        true
    }

    /// Removes a workspace. When it was shown, its neighbor takes its place.
    pub(crate) fn remove(&mut self, id: WorkspaceId) {
        let Some(position) = self.position(id) else {
            return;
        };
        self.order.remove(position);
        if self.last == Some(id) {
            self.last = None;
        }
        if self.shown == Some(id) {
            let neighbor = position.min(self.order.len().saturating_sub(1));
            self.shown = self.order.get(neighbor).copied();
            if self.last == self.shown {
                self.last = None;
            }
        }
    }
}
