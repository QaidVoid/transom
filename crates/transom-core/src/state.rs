//! The whole model, and the one way to change it.

mod arrange;
mod drag;
mod focus;
mod outputs;
mod pins;
mod scratch_workspaces;
mod scratchpads;
mod windows;
mod workspaces;

use std::collections::{BTreeMap, BTreeSet};

pub use self::drag::{Drag, DragKind, Handling, Landing};

use crate::{
    floating::{Grip, Limits, Spot},
    geometry::{Point, Rect, Size},
    id::{Ids, OutputId, WindowId, WorkspaceId},
    input::{
        Action, Changes, Input, Origin, OutputIdentity, OutputRef, Refusal, Settings, WorkspaceRef,
    },
    layout::{LayoutCommand, Step},
    permission::Permissions,
    snap::Part,
    state::scratchpads::Scratchpad,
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
    absent: BTreeMap<OutputIdentity, Absent>,
    waiting: Strip,
    workspaces: BTreeMap<WorkspaceId, Workspace>,
    windows: BTreeMap<WindowId, Window>,
    active: Option<OutputId>,
    chosen: Option<OutputId>,
    drag: Option<Drag>,
    /// Where the user put floating windows that closed, by their program and
    /// their output.
    places: BTreeMap<(String, OutputIdentity), Spot>,
    /// The same for scratchpads, by their names.
    scratchpad_places: BTreeMap<(String, OutputIdentity), Spot>,
    /// The scratchpads that have a window or wait for one, by name.
    scratchpads: BTreeMap<String, Scratchpad>,
    /// How many programs were started for scratchpads.
    starts: u64,
    /// Counts the changes of the focus and the calls for attention.
    moments: u64,
}

/// An output that is there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    /// What it is recognized by when it returns.
    pub identity: OutputIdentity,
    /// What else it can be called, such as its connector.
    pub other_names: Vec<OutputIdentity>,
    /// Its place among the other outputs.
    pub area: Rect,
    /// The part of it that panels leave free.
    pub usable: Rect,
    /// Whether nobody can see it, because it has no monitor.
    pub is_virtual: bool,
    strip: Strip,
}

/// What is remembered of an output that went away.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Absent {
    other_names: Vec<OutputIdentity>,
    strip: Strip,
}

impl Output {
    /// Whether this is its identity or another name of it.
    pub fn is_called(&self, name: &OutputIdentity) -> bool {
        self.identity == *name || self.other_names.contains(name)
    }

    /// Its workspaces in their order. There is always at least one.
    pub fn workspaces(&self) -> &[WorkspaceId] {
        &self.strip.order
    }

    /// The workspace that it shows, also when a scratch workspace covers it.
    pub fn shown(&self) -> Option<WorkspaceId> {
        self.strip.shown()
    }

    /// The scratch workspace that covers the shown one, if there is one.
    pub fn above(&self) -> Option<WorkspaceId> {
        self.strip.above
    }

    /// The workspace that the user deals with on it: the one above, or else the
    /// shown one.
    pub fn front(&self) -> Option<WorkspaceId> {
        self.strip.front()
    }

    /// The workspaces that can be seen on it, from the lowest.
    pub fn in_view(&self) -> impl Iterator<Item = WorkspaceId> + use<> {
        [self.shown(), self.above()].into_iter().flatten()
    }

    fn has_in_view(&self, id: WorkspaceId) -> bool {
        self.in_view().any(|shown| shown == id)
    }
}

/// A window that is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    /// The workspace it belongs to.
    pub home: WorkspaceId,
    /// The workspace that shows it when it is shown. This is its home unless
    /// it is pinned.
    pub at: WorkspaceId,
    /// Where it is pinned to. Dialogs follow their parent instead.
    pub pin: Option<Pin>,
    /// The name of the scratchpad it is in. Dialogs follow their parent
    /// instead.
    pub scratchpad: Option<String>,
    /// The program that it is from, if that has a name.
    pub app: Option<String>,
    /// Who chose the workspace.
    pub placed_by: Origin,
    /// The sizes that its program accepts.
    pub limits: Limits,
    /// The window it belongs to. Both are always on the same workspace.
    pub parent: Option<WindowId>,
    /// Whether it lies above the tiles.
    pub is_floating: bool,
    /// Whether its parent waits for it and gives it the focus.
    pub is_modal: bool,
    /// Whether it can have the focus.
    pub accepts_focus: bool,
    /// When it had the focus last, compared with other windows.
    pub used: Option<u64>,
    /// When it asked for attention, until it gets the focus.
    pub urgent: Option<u64>,
    /// Where it floats, or none until its size is known.
    pub spot: Option<Spot>,
    /// The part of the space that it has while it floats, in place of its spot.
    pub part: Option<Part>,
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
    /// Whether somebody tiled it before it came into a scratchpad.
    was_tiled: bool,
    /// Whether only its scratchpad pinned it.
    was_unpinned: bool,
    /// Whether it opened with a fixed size, so that it floats by default.
    /// Later limits do not make it float or tile it.
    opened_fixed: bool,
    /// Where the pointer was when it opened.
    pointer: Option<Point>,
    /// The spot that was found for it because nobody gave it one.
    found_spot: Option<Spot>,
    /// Its first spot, no matter who chose it.
    first_spot: Option<Spot>,
    /// The edges that were dragged last.
    grips: [Grip; 2],
}

/// The workspaces that a pinned window is shown on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pin {
    /// Those on the output of its home.
    Output,
    /// All of them.
    Everywhere,
    /// These. Its home is one of them.
    Workspaces(BTreeSet<WorkspaceId>),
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
            chosen: None,
            drag: None,
            places: BTreeMap::new(),
            scratchpad_places: BTreeMap::new(),
            scratchpads: BTreeMap::new(),
            starts: 0,
            moments: 0,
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
        let before = (self.active, self.chosen, self.focused_window());
        let is_for_user = matches!(
            input,
            Input::Action {
                origin: Origin::User | Origin::Program | Origin::Hook(_),
                ..
            }
        );
        let picks_window = matches!(
            input,
            Input::Action {
                action: Action::FocusWindow(_),
                ..
            } | Input::Pointer {
                window: Some(_),
                is_pressed: true,
                ..
            }
        );
        let mut changes = Changes::default();
        match input {
            Input::OutputAdded(output) => self.add_output(output, &mut changes)?,
            Input::OutputChanged {
                output,
                area,
                usable,
            } => self.change_output(output, area, usable, &mut changes)?,
            Input::OutputRenamed {
                output,
                other_names,
            } => self.rename_output(output, other_names, &mut changes)?,
            Input::OutputRemoved(output) => self.remove_output(output, &mut changes)?,
            Input::Configured(settings) => self.configure(settings, &mut changes)?,
            Input::WindowOpened(window) => self.open_window(window, &mut changes),
            Input::WindowLimited { window, limits } => {
                self.update(window, &mut changes, |window| window.limits = limits)?;
            }
            Input::WindowSized { window, size } => {
                let drag = self.drag.as_ref().filter(|drag| drag.window == window);
                let is_dragged = drag.is_some_and(|drag| drag.grips.is_some());
                self.update(window, &mut changes, |window| {
                    window.size = Some(size);
                    let is_filling =
                        window.is_maximized || window.is_fullscreen || window.part.is_some();
                    if window.is_floating && !is_filling && !is_dragged {
                        window.natural = Some(size);
                    }
                })?;
            }
            Input::WindowOwned {
                window,
                parent,
                is_modal,
            } => self.set_parent(window, parent, is_modal, &mut changes)?,
            Input::WindowUrgent(window) => self.make_urgent(window, &mut changes)?,
            Input::DragStarted { window, kind, at } => {
                self.start_drag(window, kind, at, &mut changes)?;
            }
            Input::DragMoved(to) => self.move_drag(to, &mut changes)?,
            Input::DragHandled(handling) => self.handle_drag(handling, &mut changes)?,
            Input::DragEnded => self.end_drag(&mut changes)?,
            Input::ScratchpadStarted {
                name,
                number,
                window,
                select,
            } => self.end_start(name, number, window.map(|id| (id, select)), &mut changes)?,
            Input::Pointer {
                output,
                window,
                is_pressed,
            } => self.point_at(output, window, is_pressed, &mut changes)?,
            Input::WindowClosed(window) => self.close_window(window, &mut changes)?,
            Input::Action {
                action,
                origin,
                permissions,
            } => self.act(action, origin, &permissions, &mut changes)?,
        }
        self.settle(&mut changes);
        self.check_drag(&mut changes);
        let after = (self.active, self.focused_window());
        self.choose_output(is_for_user && after != (before.0, before.2));
        let follower = before.2.filter(|_| !picks_window);
        self.present_pins(follower, &mut changes);
        self.hide_scratchpad_without_focus(before.2, &mut changes);
        self.bring_into_view(&mut changes);
        self.find_spots(&mut changes);
        self.note_focus(before.2, &mut changes);
        self.remember_scratchpads();
        changes.focus = before != (self.active, self.chosen, self.focused_window());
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

    /// The output that the user picked last with an action or a click. Another
    /// program and a function of the configuration act for the user. A rule, the
    /// program of a window and a pointer that passes over an output can make it
    /// the active one but do not pick it.
    pub fn chosen_output(&self) -> Option<OutputId> {
        self.chosen
    }

    /// The workspaces that wait for an output, in their order.
    pub fn waiting_workspaces(&self) -> &[WorkspaceId] {
        &self.waiting.order
    }

    /// All workspaces, also the scratch ones and those that wait for an output,
    /// in the order in which they were created.
    pub fn workspaces(&self) -> impl Iterator<Item = (WorkspaceId, &Workspace)> {
        self.workspaces
            .iter()
            .map(|(id, workspace)| (*id, workspace))
    }

    /// One workspace, while it exists.
    pub fn workspace(&self, id: WorkspaceId) -> Option<&Workspace> {
        self.workspaces.get(&id)
    }

    /// The workspace that receives new windows.
    pub fn current_workspace(&self) -> WorkspaceId {
        self.strip(self.active)
            .front()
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
    /// and those that do not accept the focus never have it.
    pub fn selected_window(&self, id: WorkspaceId) -> Option<WindowId> {
        self.by_use(id).find(|id| self.windows[id].accepts_focus)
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
                let mut id = self.obtain(target, changes);
                let goes_back = self.settings.show_again_goes_back && origin == Origin::User;
                if goes_back && id == self.current_workspace() && workspace.is_absolute() {
                    let strip = self.strip(self.active);
                    let earlier = match strip.above {
                        Some(_) => strip.shown(),
                        None => strip.previous(),
                    };
                    id = earlier.unwrap_or(id);
                }
                self.show(id, changes);
            }
            Action::ShowScratchWorkspace { name, switch } => {
                self.show_scratch_workspace(&name, switch, allowed, changes)?;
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
                let id = self.find_ordinary(&workspace, allowed)?;
                self.reorder(id, forward, changes);
            }
            Action::SendWorkspaceToOutput { workspace, output } => {
                let id = self.find_ordinary(&workspace, allowed)?;
                let output = self.find_output(&output)?;
                let identity = Some(self.outputs[&output].identity.clone());
                let workspace = self.workspace_mut(id);
                changes.workspaces |= workspace.preferred != identity;
                workspace.preferred = identity;
                self.host(id, Some(output), changes);
                self.show(id, changes);
            }
            Action::RenameWorkspace { workspace, name } => {
                let id = self.find_ordinary(&workspace, allowed)?;
                self.rename(id, name, changes)?;
            }
            Action::ToggleKeepWorkspace(workspace) => {
                let id = self.find_ordinary(&workspace, allowed)?;
                let workspace = self.workspace_mut(id);
                if !workspace.fixed {
                    workspace.kept = !workspace.kept;
                    changes.workspaces = true;
                }
            }
            Action::CloseWindow(window) => {
                changes.close.insert(self.find_window(window, allowed)?);
            }
            Action::Focus {
                step,
                across_outputs,
            } => {
                let id = self.find_existing(&WorkspaceRef::Current, allowed)?;
                match (self.step(id, step), step) {
                    (Some(next), _) => self.select(next, changes),
                    (None, Step::Toward(direction)) if across_outputs => {
                        let output = WorkspaceRef::On(OutputRef::Toward(direction));
                        let next = self.find_existing(&output, allowed)?;
                        self.show(next, changes);
                    }
                    _ => {}
                }
            }
            Action::ShowScratchpad { name, switch } => {
                self.find_existing(&WorkspaceRef::Current, allowed)?;
                self.show_scratchpad(name, switch, allowed, changes)?;
            }
            Action::PutInScratchpad { window, name } => {
                let window = self.find_window(window, allowed)?;
                match name {
                    Some(name) => self.put_in_scratchpad(window, name, changes)?,
                    None => self.take_out(window, changes),
                }
            }
            Action::Pin { window, to } => {
                let window = self.find_window(window, allowed)?;
                let pin = to.map(|to| self.find_pin(to, allowed)).transpose()?;
                self.set_pin(window, pin, changes);
            }
            Action::TogglePin { window, to } => {
                let window = self.find_window(window, allowed)?;
                let pin = self.find_pin(to, allowed)?;
                let has_it = self.pin(window) == Some(&pin);
                self.set_pin(window, (!has_it).then_some(pin), changes);
            }
            Action::FocusWindow(window) => {
                let window = self.find_used(window)?;
                let window = self.find_window(Some(window), allowed)?;
                self.focus(window, changes);
            }
            Action::ChangeWindow { window, command } => {
                let window = self.find_window(window, allowed)?;
                if self.windows[&window].is_floating {
                    self.change_floating(window, command, changes);
                } else {
                    let home = self.windows[&window].at;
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
                let accepts = |id: &WindowId| self.windows[id].accepts_focus;
                let is_free = |id: &WindowId| accepts(id) && self.waits_for(*id) == *id;
                let is_other = |id: &WindowId| is_free(id) && floats(id) != now;
                let other = self.by_use(id).find(is_other);
                if let Some(other) = other {
                    self.select(other, changes);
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
