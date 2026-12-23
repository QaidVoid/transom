//! The whole model, and the one way to change it.

mod arrange;
mod outputs;
mod windows;
mod workspaces;

use std::collections::BTreeMap;

use crate::{
    floating::{Grip, Limits, Spot},
    geometry::{Rect, Size},
    id::{Ids, OutputId, WindowId, WorkspaceId},
    input::{Action, Changes, Input, Origin, OutputIdentity, Refusal, Settings, WorkspaceRef},
    layout::LayoutCommand,
    permission::Permissions,
    workspace::{Strip, Workspace},
};
/// Outputs, workspaces and windows.
///
/// The same inputs always lead to an equal state. A new state has no output,
/// and one workspace that waits for the first one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    ids: Ids,
    settings: Settings,
    outputs: BTreeMap<OutputId, Output>,
    absent: BTreeMap<OutputIdentity, Strip>,
    waiting: Strip,
    workspaces: BTreeMap<WorkspaceId, Workspace>,
    windows: BTreeMap<WindowId, Window>,
    active: Option<OutputId>,
}

/// An output that is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    /// What it is recognized by.
    pub identity: OutputIdentity,
    /// Its place among the other outputs.
    pub area: Rect,
    /// The part of it that panels leave free.
    pub usable: Rect,
    /// Whether nobody can see it, because it has no monitor.
    pub is_virtual: bool,
    strip: Strip,
}

impl Output {
    /// Its workspaces in their order. There is always at least one.
    pub fn workspaces(&self) -> &[WorkspaceId] {
        &self.strip.order
    }

    /// The workspace that it shows.
    pub fn shown(&self) -> Option<WorkspaceId> {
        self.strip.shown()
    }
}

/// A window that is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    /// The workspace it belongs to.
    pub home: WorkspaceId,
    /// Who chose the workspace.
    pub placed_by: Origin,
    /// The sizes that its program accepts.
    pub limits: Limits,
    /// The window it belongs to. Both are always on the same workspace.
    pub parent: Option<WindowId>,
    /// Whether it lies above the tiles.
    pub is_floating: bool,
    /// Where it floats, or none until its size is known.
    pub spot: Option<Spot>,
    /// The size that its program gave it.
    pub size: Option<Size>,
    /// Whether it fills the space that panels leave free.
    pub is_maximized: bool,
    /// Whether it fills its output.
    pub is_fullscreen: bool,
    /// Whether it is out of the way until somebody brings it back.
    pub is_minimized: bool,
    /// The size that its program likes when it floats.
    natural: Option<Size>,
    /// Whether it floats or not because somebody said so.
    has_own_placement: bool,
    /// The edges that were dragged last.
    grips: [Grip; 2],
}

impl Default for State {
    fn default() -> Self {
        Self::new()
    }
}

impl State {
    /// Creates a state without outputs and windows.
    pub fn new() -> Self {
        let mut state = Self {
            ids: Ids::default(),
            settings: Settings::default(),
            outputs: BTreeMap::new(),
            absent: BTreeMap::new(),
            waiting: Strip::default(),
            workspaces: BTreeMap::new(),
            windows: BTreeMap::new(),
            active: None,
        };
        state.settle(&mut Changes::default());
        state
    }

    /// Applies one input and says what has to be done about it.
    ///
    /// # Errors
    ///
    /// Returns the reason when the input cannot be applied. The state is then
    /// the same as before.
    pub fn apply(&mut self, input: Input) -> Result<Changes, Refusal> {
        let before = (self.active, self.focused_window());
        let mut changes = Changes::default();
        match input {
            Input::OutputAdded(output) => self.add_output(output, &mut changes)?,
            Input::OutputChanged {
                output,
                area,
                usable,
            } => self.change_output(output, area, usable, &mut changes)?,
            Input::OutputRemoved(output) => self.remove_output(output, &mut changes)?,
            Input::Configured(settings) => self.configure(settings, &mut changes)?,
            Input::WindowOpened(window) => self.open_window(window, &mut changes),
            Input::WindowLimited { window, limits } => {
                self.update(window, &mut changes, |window| window.limits = limits)?;
            }
            Input::WindowSized { window, size } => {
                self.update(window, &mut changes, |window| {
                    window.size = Some(size);
                    if window.is_floating && !window.is_maximized && !window.is_fullscreen {
                        window.natural = Some(size);
                    }
                })?;
            }
            Input::WindowOwned { window, parent } => {
                self.set_parent(window, parent, &mut changes)?;
            }
            Input::WindowClosed(window) => self.close_window(window, &mut changes)?,
            Input::Action {
                action,
                origin,
                permissions,
            } => self.act(action, origin, &permissions, &mut changes)?,
        }
        self.settle(&mut changes);
        self.bring_into_view(&mut changes);
        self.find_spots(&mut changes);
        changes.focus = before != (self.active, self.focused_window());
        Ok(changes)
    }

    /// The outputs in the order in which they appeared.
    pub fn outputs(&self) -> impl Iterator<Item = (OutputId, &Output)> {
        self.outputs.iter().map(|(id, output)| (*id, output))
    }

    /// One output, while it is there.
    pub fn output(&self, id: OutputId) -> Option<&Output> {
        self.outputs.get(&id)
    }

    /// The output that receives binds and new windows. There is none until
    /// one appears that a person can see.
    pub fn active_output(&self) -> Option<OutputId> {
        self.active
    }

    /// The workspaces that wait for an output, in their order.
    pub fn waiting_workspaces(&self) -> &[WorkspaceId] {
        &self.waiting.order
    }

    /// One workspace, while it exists.
    pub fn workspace(&self, id: WorkspaceId) -> Option<&Workspace> {
        self.workspaces.get(&id)
    }

    /// The workspace that receives new windows.
    pub fn current_workspace(&self) -> WorkspaceId {
        self.strip(self.active)
            .shown()
            .expect("the active output shows a workspace")
    }

    /// The windows in the order in which they opened.
    pub fn windows(&self) -> impl Iterator<Item = (WindowId, &Window)> {
        self.windows.iter().map(|(id, window)| (*id, window))
    }

    /// One window, while it is open.
    pub fn window(&self, id: WindowId) -> Option<&Window> {
        self.windows.get(&id)
    }

    /// The window that has the focus when its workspace does. Minimized ones
    /// never have it.
    pub fn selected_window(&self, id: WorkspaceId) -> Option<WindowId> {
        self.by_use(id).next()
    }

    /// The window that has the focus.
    pub fn focused_window(&self) -> Option<WindowId> {
        self.selected_window(self.current_workspace())
    }

    fn act(
        &mut self,
        action: Action,
        origin: Origin,
        permissions: &Permissions,
        changes: &mut Changes,
    ) -> Result<(), Refusal> {
        let kind = action.kind();
        if !permissions.actions.contains(&kind) {
            return Err(Refusal::ActionNotAllowed(kind));
        }
        let allowed = &permissions.workspaces;
        match action {
            Action::ShowWorkspace(workspace) => {
                let target = self.find(&workspace, allowed)?;
                let id = self.obtain(target, changes);
                self.show(id, changes);
            }
            Action::SendToWorkspace {
                window,
                whole_group,
                workspace,
                follow,
            } => {
                let window = self.find_window(window, allowed)?;
                let target = self.find(&workspace, allowed)?;
                let id = self.obtain(target, changes);
                self.send_window(window, whole_group, id, origin, changes);
                if follow {
                    self.show(id, changes);
                }
            }
            Action::ReorderWorkspace { workspace, forward } => {
                let id = self.find_existing(&workspace, allowed)?;
                self.reorder(id, forward, changes);
            }
            Action::SendWorkspaceToOutput { workspace, output } => {
                let id = self.find_existing(&workspace, allowed)?;
                let output = self.find_output(output)?;
                let identity = Some(self.outputs[&output].identity.clone());
                let workspace = self.workspace_mut(id);
                changes.workspaces |= workspace.preferred != identity;
                workspace.preferred = identity;
                self.host(id, Some(output), changes);
                self.show(id, changes);
            }
            Action::RenameWorkspace { workspace, name } => {
                let id = self.find_existing(&workspace, allowed)?;
                self.rename(id, name, changes)?;
            }
            Action::ToggleKeepWorkspace(workspace) => {
                let id = self.find_existing(&workspace, allowed)?;
                let workspace = self.workspace_mut(id);
                if !workspace.fixed {
                    workspace.kept = !workspace.kept;
                    changes.workspaces = true;
                }
            }
            Action::CloseWindow(window) => {
                changes.close.insert(self.find_window(window, allowed)?);
            }
            Action::Focus(step) => {
                let id = self.find_existing(&WorkspaceRef::Current, allowed)?;
                self.step(id, step);
            }
            Action::ChangeWindow { window, command } => {
                let window = self.find_window(window, allowed)?;
                if self.windows[&window].is_floating {
                    self.change_floating(window, command, changes);
                } else {
                    let home = self.windows[&window].home;
                    self.command(home, LayoutCommand::Window(window, command), changes);
                }
            }
            Action::Float { window, command } => {
                let window = self.find_window(window, allowed)?;
                self.float(window, command, changes);
            }
            Action::SetState {
                window,
                state,
                switch,
            } => {
                let window = self.find_window(window, allowed)?;
                self.set_state(window, state, switch, changes);
            }
            Action::FocusOtherLayer => {
                let id = self.find_existing(&WorkspaceRef::Current, allowed)?;
                let floats = |id: &WindowId| self.windows[id].is_floating;
                let now = self.selected_window(id).is_some_and(|id| floats(&id));
                let other = self.by_use(id).find(|window| floats(window) != now);
                if let Some(other) = other {
                    self.select(other);
                }
            }
            Action::MoveView { workspace, change } => {
                let id = self.find_existing(&workspace, allowed)?;
                self.command(id, LayoutCommand::View(change), changes);
            }
            Action::MoveBoundary {
                workspace,
                index,
                by,
            } => {
                let id = self.find_existing(&workspace, allowed)?;
                self.command(id, LayoutCommand::MoveBoundary { index, by }, changes);
            }
            Action::SetLayout { workspace, layout } => {
                let id = self.find_existing(&workspace, allowed)?;
                changes.windows |= !self.workspaces[&id].has_own_layout;
                self.workspace_mut(id).has_own_layout = true;
                self.set_layout(id, layout, changes);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "state_tests.rs"]
pub(crate) mod tests;
