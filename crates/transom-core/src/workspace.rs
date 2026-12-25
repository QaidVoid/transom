//! Workspaces, and the order in which an output has them.

use crate::{
    builtin::{BuiltIn, LayoutKind},
    id::{OutputId, WindowId, WorkspaceId},
    input::OutputIdentity,
};

/// The largest number that a user can give to a workspace.
pub const MAX_WORKSPACE_NUMBER: u32 = 9999;

/// A set of windows that is shown together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workspace {
    /// Its number, which no other workspace has, or 0 for a scratch workspace.
    pub number: u32,
    /// Its name, which no other workspace has.
    pub name: Option<String>,
    /// Whether the settings name it, so that it always exists.
    pub fixed: bool,
    /// Whether the user keeps it although the settings do not name it.
    pub kept: bool,
    /// Whether it is a scratch workspace, which only ever covers another one.
    pub is_scratch: bool,
    /// The output it is on, or none while it waits for one. For a scratch
    /// workspace, this is the one that it covered last.
    pub output: Option<OutputId>,
    /// The output it belongs to and returns to.
    pub preferred: Option<OutputIdentity>,
    /// The windows that have a place here. The one that was used last comes
    /// last. A pinned window keeps its place while another workspace shows it.
    pub windows: Vec<WindowId>,
    /// The floating ones, in the order in which they were raised.
    pub(crate) stack: Vec<WindowId>,
    /// Whether its windows float.
    pub(crate) is_floating: bool,
    pub(crate) layout: BuiltIn,
    /// The layouts that it had before, as they were.
    pub(crate) earlier: Vec<BuiltIn>,
    /// Whether somebody chose the layout, so that the settings do not
    /// change it.
    pub(crate) has_own_layout: bool,
}

impl Workspace {
    /// The layout of its windows.
    pub fn layout(&self) -> LayoutKind {
        if self.is_floating {
            LayoutKind::Floating
        } else {
            self.layout.kind()
        }
    }
}

/// The workspaces of one output.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Strip {
    pub(crate) order: Vec<WorkspaceId>,
    /// The ones that were shown, the present one last.
    pub(crate) recent: Vec<WorkspaceId>,
    /// The scratch workspace that covers the present one.
    pub(crate) above: Option<WorkspaceId>,
}

impl Strip {
    pub(crate) fn position(&self, id: WorkspaceId) -> Option<usize> {
        self.order.iter().position(|other| *other == id)
    }

    pub(crate) fn shown(&self) -> Option<WorkspaceId> {
        self.recent.last().copied()
    }

    /// The one that the user deals with.
    pub(crate) fn front(&self) -> Option<WorkspaceId> {
        self.above.or(self.shown())
    }

    /// The one that was shown before the present one.
    pub(crate) fn previous(&self) -> Option<WorkspaceId> {
        self.recent.iter().rev().nth(1).copied()
    }

    /// Sorts the workspaces that are listed in `order` in front of the others.
    pub(crate) fn sort_like(&mut self, order: &[WorkspaceId]) {
        let place = |id: &WorkspaceId| order.iter().position(|other| other == id);
        self.order.sort_by_key(|id| place(id).unwrap_or(usize::MAX));
    }

    pub(crate) fn show(&mut self, id: WorkspaceId) -> bool {
        if self.shown() == Some(id) {
            return false;
        }
        self.recent.retain(|other| *other != id);
        self.recent.push(id);
        true
    }

    /// Removes a workspace. When it was shown, the one shown before it takes
    /// its place, or else its neighbor.
    pub(crate) fn remove(&mut self, id: WorkspaceId) {
        let Some(position) = self.position(id) else {
            return;
        };
        self.order.remove(position);
        self.recent.retain(|other| *other != id);
        if self.recent.is_empty() {
            let neighbor = position.min(self.order.len().saturating_sub(1));
            self.recent.extend(self.order.get(neighbor));
        }
    }
}
