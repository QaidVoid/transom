//! The whole model, and the one way to change it.

use std::{
    collections::{BTreeMap, BTreeSet},
    iter,
};

use crate::{
    builtin::{BuiltIn, LayoutKind},
    geometry::{Rect, Size, nearest},
    id::{Ids, OutputId, WindowId, WorkspaceId},
    input::{
        Action, Changes, FixedWorkspace, Input, NewOutput, Origin, OutputIdentity, OutputRef,
        Refusal, Settings, WorkspaceRef,
    },
    layout::{Arrangement, Group, Layout, LayoutCommand, Plan, Step, Target as Place, WindowInfo},
    permission::{Allowed, Permissions},
    workspace::{MAX_WORKSPACE_NUMBER, Strip, Workspace},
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
    /// The smallest size that it can take.
    pub min: Size,
}

/// What a layout is told about its workspace.
struct Scene {
    area: Rect,
    gap: i32,
    windows: Vec<WindowInfo>,
    focused: Option<WindowId>,
}

impl Scene {
    fn arrangement(&self) -> Arrangement<'_> {
        Arrangement {
            area: self.area,
            gap: self.gap,
            windows: &self.windows,
            focused: self.focused,
        }
    }
}

enum Target {
    Existing(WorkspaceId),
    New(u32),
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
            Input::WindowOpened {
                workspace,
                select,
                origin,
            } => self.open_window(&workspace, select, origin, &mut changes),
            Input::WindowLimited { window, min } => self.limit(window, min, &mut changes)?,
            Input::WindowClosed(window) => self.close_window(window, &mut changes)?,
            Input::Action {
                action,
                origin,
                permissions,
            } => self.act(action, origin, &permissions, &mut changes)?,
        }
        self.settle(&mut changes);
        self.reveal_selected(&mut changes);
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

    /// The window that has the focus.
    pub fn focused_window(&self) -> Option<WindowId> {
        self.workspaces[&self.current_workspace()].selected()
    }

    /// Writes where the windows of a workspace go. This works for every
    /// workspace, also for one that is not shown. One without an output has
    /// no space for them.
    pub fn arrange(&self, id: WorkspaceId, plan: &mut Plan) {
        plan.clear();
        if let Some(workspace) = self.workspaces.get(&id) {
            let scene = self.scene(id);
            workspace.layout.arrange(&scene.arrangement(), plan);
        }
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
                let home = self.windows[&window].home;
                self.command(home, LayoutCommand::Window(window, command), changes);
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

    fn add_output(&mut self, new: NewOutput, changes: &mut Changes) -> Result<(), Refusal> {
        if self.live_output(&new.identity).is_some() {
            return Err(Refusal::OutputExists);
        }
        let id = self.ids.output();
        let identity = new.identity.clone();
        let is_visible = !new.is_virtual;
        let current = self.current_workspace();
        self.outputs.insert(
            id,
            Output {
                identity: new.identity,
                area: new.area,
                usable: new.area,
                is_virtual: new.is_virtual,
                strip: Strip::default(),
            },
        );

        let returning = |workspace: &&Workspace| workspace.preferred.as_ref() == Some(&identity);
        let is_waiting = |workspace: &&Workspace| is_visible && workspace.output.is_none();
        let arriving: Vec<_> = self
            .hosts()
            .into_iter()
            .flat_map(|host| self.strip(host).order.iter().copied())
            .filter(|id| {
                let workspace = &self.workspaces[id];
                returning(&workspace) || is_waiting(&workspace)
            })
            .collect();
        for workspace in arriving {
            self.host(workspace, Some(id), changes);
        }

        let before = self.absent.remove(&identity).unwrap_or_default();
        let brings_current = is_visible && self.workspaces[&current].output == Some(id);
        let strip = self.strip_mut(Some(id));
        strip.sort_like(&before.order);
        strip.recent = before.recent;
        strip.recent.retain(|shown| strip.order.contains(shown));
        if brings_current {
            strip.show(current);
            self.active = Some(id);
        }
        changes.new_output = Some(id);
        changes.arrange.insert(id);
        changes.workspaces = true;
        Ok(())
    }

    fn change_output(
        &mut self,
        id: OutputId,
        area: Rect,
        usable: Rect,
        changes: &mut Changes,
    ) -> Result<(), Refusal> {
        let output = self.outputs.get_mut(&id).ok_or(Refusal::NoSuchOutput)?;
        if (output.area, output.usable) != (area, usable) {
            (output.area, output.usable) = (area, usable);
            changes.arrange.insert(id);
        }
        Ok(())
    }

    fn remove_output(&mut self, id: OutputId, changes: &mut Changes) -> Result<(), Refusal> {
        let output = self.outputs.get(&id).ok_or(Refusal::NoSuchOutput)?;
        let (identity, strip) = (output.identity.clone(), output.strip.clone());
        for workspace in &strip.order {
            self.host(*workspace, self.shelter(*workspace, id), changes);
        }
        self.outputs.remove(&id);
        self.absent.insert(identity, strip.clone());
        changes.arrange.remove(&id);
        changes.workspaces = true;

        if self.active == Some(id) {
            self.active = self.visible_output(id);
            let shown = strip.shown().expect("an output shows a workspace");
            if self.workspaces[&shown].output == self.active {
                self.show(shown, changes);
            }
        }
        Ok(())
    }

    /// Where a workspace goes when its output goes away: to the output it
    /// belongs to, to the active one, or to any that a person can see.
    fn shelter(&self, id: WorkspaceId, leaving: OutputId) -> Option<OutputId> {
        let preferred = self.workspaces[&id].preferred.as_ref();
        let home = preferred.and_then(|identity| self.live_output(identity));
        let is_left = |id: &OutputId| *id != leaving;
        let is_visible = |id: &OutputId| !self.outputs[id].is_virtual;
        home.filter(is_left)
            .or(self.active.filter(is_left).filter(is_visible))
            .or_else(|| self.visible_output(leaving))
    }

    fn visible_output(&self, leaving: OutputId) -> Option<OutputId> {
        self.outputs()
            .find(|(id, output)| *id != leaving && !output.is_virtual)
            .map(|(id, _)| id)
    }

    fn configure(&mut self, settings: Settings, changes: &mut Changes) -> Result<(), Refusal> {
        check(&settings.fixed)?;
        if settings == self.settings {
            return Ok(());
        }
        let old = std::mem::replace(&mut self.settings, settings);
        changes.workspaces |=
            (&old.fixed, old.dynamic) != (&self.settings.fixed, self.settings.dynamic);
        if old.fixed != self.settings.fixed {
            self.configure_fixed(changes);
        }
        for workspace in self.workspaces.values_mut() {
            let earlier = workspace.earlier.iter_mut();
            for layout in earlier.chain([&mut workspace.layout]) {
                layout.configure(&self.settings);
            }
        }
        let usual: Vec<_> = self
            .workspaces
            .iter()
            .filter(|(_, workspace)| !workspace.has_own_layout)
            .map(|(id, workspace)| {
                let mut fixed = self.settings.fixed.iter();
                let fixed = fixed.find(|fixed| workspace.fixed && fixed.number == workspace.number);
                let layout = fixed.and_then(|fixed| fixed.layout);
                (*id, layout.unwrap_or(self.settings.layout))
            })
            .collect();
        for (id, layout) in usual {
            self.set_layout(id, layout, changes);
        }
        changes.arrange.extend(self.outputs.keys());
        changes.windows = true;
        Ok(())
    }

    fn configure_fixed(&mut self, changes: &mut Changes) {
        let fixed = &self.settings.fixed;
        for workspace in self.workspaces.values_mut() {
            let is_replaced = |new: &FixedWorkspace| {
                new.name == workspace.name || (workspace.fixed && new.number == workspace.number)
            };
            if fixed.iter().any(is_replaced) {
                workspace.name = None;
            }
        }
        let mut before: BTreeMap<_, _> = self
            .workspaces
            .iter()
            .filter(|(_, workspace)| workspace.fixed)
            .map(|(id, workspace)| (workspace.number, *id))
            .collect();

        let mut order = Vec::new();
        for fixed in self.settings.fixed.clone() {
            let id = match before.remove(&fixed.number) {
                Some(id) => id,
                None => self.create_fixed(fixed.number, changes),
            };
            let workspace = self.workspace_mut(id);
            workspace.fixed = true;
            workspace.name = fixed.name;
            if let Some(identity) = fixed.output {
                let output = self.live_output(&identity);
                self.workspace_mut(id).preferred = Some(identity);
                if output.is_some() {
                    self.host(id, output, changes);
                }
            }
            order.push(id);
        }
        for id in before.into_values() {
            self.workspace_mut(id).fixed = false;
        }
        let outputs = self.outputs.values_mut().map(|output| &mut output.strip);
        for strip in outputs
            .chain(self.absent.values_mut())
            .chain([&mut self.waiting])
        {
            strip.sort_like(&order);
        }
    }

    fn set_layout(&mut self, id: WorkspaceId, kind: LayoutKind, changes: &mut Changes) {
        if self.workspaces[&id].layout.kind() == kind {
            return;
        }
        let scene = self.scene(id);
        let new = BuiltIn::new(kind, &self.settings);
        let workspace = self.workspace_mut(id);
        let mut earlier = workspace.earlier.iter();
        let mut new = match earlier.position(|layout| layout.kind() == kind) {
            Some(place) => workspace.earlier.remove(place),
            None => new,
        };
        new.take_over(&workspace.layout, &scene.arrangement());
        let old = std::mem::replace(&mut workspace.layout, new);
        workspace.earlier.push(old);
        changes.windows = true;
        self.touch(id, changes);
    }

    fn open_window(
        &mut self,
        workspace: &WorkspaceRef,
        select: bool,
        placed_by: Origin,
        changes: &mut Changes,
    ) {
        let target = self
            .find(workspace, &Allowed::All)
            .unwrap_or_else(|_| Target::Existing(self.current_workspace()));
        let home = self.obtain(target, changes);
        let id = self.ids.window();
        self.place(id.into(), home);
        let window = Window {
            home,
            placed_by,
            min: Size::default(),
        };
        self.windows.insert(id, window);
        let windows = &mut self.workspace_mut(home).windows;
        let place = if select { windows.len() } else { 0 };
        windows.insert(place, id);
        changes.new_window = Some(id);
        changes.windows = true;
        self.touch(home, changes);
    }

    fn close_window(&mut self, id: WindowId, changes: &mut Changes) -> Result<(), Refusal> {
        let window = self.windows.remove(&id).ok_or(Refusal::NoSuchWindow)?;
        let home = self.workspace_mut(window.home);
        home.windows.retain(|other| *other != id);
        home.layout.take(id, false);
        changes.windows = true;
        self.touch(window.home, changes);
        Ok(())
    }

    fn limit(&mut self, id: WindowId, min: Size, changes: &mut Changes) -> Result<(), Refusal> {
        let window = self.windows.get_mut(&id).ok_or(Refusal::NoSuchWindow)?;
        if window.min != min {
            window.min = min;
            let home = window.home;
            changes.windows = true;
            self.touch(home, changes);
        }
        Ok(())
    }

    fn send_window(
        &mut self,
        id: WindowId,
        whole_group: bool,
        target: WorkspaceId,
        origin: Origin,
        changes: &mut Changes,
    ) {
        let source = self.windows[&id].home;
        if source == target {
            return;
        }
        let home = self.workspace_mut(source);
        let group = home
            .layout
            .take(id, whole_group)
            .expect("the layout has every window of its workspace");
        let (mut moved, left): (Vec<_>, Vec<_>) = std::mem::take(&mut home.windows)
            .into_iter()
            .partition(|window| group.windows.contains(window));
        home.windows = left;
        self.place(group, target);
        for window in &moved {
            let window = self.windows.get_mut(window).expect("the window is open");
            (window.home, window.placed_by) = (target, origin);
        }
        self.workspace_mut(target).windows.append(&mut moved);
        changes.windows = true;
        self.touch(source, changes);
        self.touch(target, changes);
    }

    /// Gives windows a place in the layout, next to the selected one.
    fn place(&mut self, group: Group, target: WorkspaceId) {
        let scene = self.scene(target);
        let near = Place::Default(scene.focused);
        let layout = &mut self.workspace_mut(target).layout;
        layout.insert(group, near, &scene.arrangement());
    }

    fn scene(&self, id: WorkspaceId) -> Scene {
        let workspace = &self.workspaces[&id];
        let info = |id: &WindowId| WindowInfo {
            id: *id,
            min: self.windows[id].min,
        };
        let mut windows: Vec<_> = workspace.windows.iter().map(info).collect();
        windows.sort_unstable_by_key(|window| window.id);
        let usable = workspace.output.map(|output| self.outputs[&output].usable);
        let (area, gap) = self
            .settings
            .gaps
            .apply(usable.unwrap_or_default(), windows.len());
        Scene {
            area,
            gap,
            windows,
            focused: workspace.selected(),
        }
    }

    fn command(&mut self, id: WorkspaceId, command: LayoutCommand, changes: &mut Changes) {
        let scene = self.scene(id);
        let layout = &mut self.workspace_mut(id).layout;
        if layout.command(&command, &scene.arrangement()) {
            self.touch(id, changes);
            changes.windows = true;
        }
    }

    fn step(&mut self, id: WorkspaceId, step: Step) {
        let scene = self.scene(id);
        let Some(from) = scene.focused else {
            return;
        };
        let mut plan = Plan::default();
        let workspace = self.workspace_mut(id);
        workspace.layout.arrange(&scene.arrangement(), &mut plan);
        if let Some(next) = workspace.layout.neighbor(&plan, from, step) {
            workspace.windows.retain(|window| *window != next);
            workspace.windows.push(next);
        }
    }

    /// Brings the selected window of every workspace into view.
    fn reveal_selected(&mut self, changes: &mut Changes) {
        let selected: Vec<_> = self
            .workspaces
            .iter()
            .filter(|(_, workspace)| workspace.output.is_some())
            .filter_map(|(id, workspace)| Some((*id, workspace.selected()?)))
            .collect();
        for (id, window) in selected {
            self.command(id, LayoutCommand::Reveal(window), changes);
        }
    }

    fn show(&mut self, id: WorkspaceId, changes: &mut Changes) {
        if self.workspaces[&id].output.is_none() && self.active.is_some() {
            self.host(id, self.active, changes);
        }
        let host = self.workspaces[&id].output;
        if self.strip_mut(host).show(id) {
            changes.workspaces = true;
            changes.arrange.extend(host);
        }
        self.active = host;
    }

    fn reorder(&mut self, id: WorkspaceId, forward: bool, changes: &mut Changes) {
        let host = self.workspaces[&id].output;
        let end = self.end(host);
        let strip = self.strip_mut(host);
        let from = strip.position(id).expect("a host lists its workspaces");
        let to = if forward {
            Some(from + 1)
        } else {
            from.checked_sub(1)
        };
        if let Some(to) = to.filter(|to| from < end && *to < end) {
            strip.order.swap(from, to);
            changes.workspaces = true;
        }
    }

    fn rename(
        &mut self,
        id: WorkspaceId,
        name: Option<String>,
        changes: &mut Changes,
    ) -> Result<(), Refusal> {
        let name = name.filter(|name| !name.is_empty());
        if self.workspaces[&id].name == name {
            return Ok(());
        }
        if let Some(name) = &name
            && self.named(name).is_some()
        {
            return Err(Refusal::NameTwice(name.clone()));
        }
        self.workspace_mut(id).name = name;
        changes.workspaces = true;
        Ok(())
    }

    fn find_window(
        &self,
        window: Option<WindowId>,
        allowed: &Allowed<WorkspaceId>,
    ) -> Result<WindowId, Refusal> {
        let id = window
            .or(self.focused_window())
            .ok_or(Refusal::NothingFocused)?;
        let window = self.windows.get(&id).ok_or(Refusal::NoSuchWindow)?;
        if !allowed.contains(&window.home) {
            return Err(Refusal::WorkspaceNotAllowed);
        }
        Ok(id)
    }

    /// Finds what a reference means, without changing anything. Creating a
    /// workspace needs the permission for all of them.
    fn find(
        &self,
        reference: &WorkspaceRef,
        allowed: &Allowed<WorkspaceId>,
    ) -> Result<Target, Refusal> {
        let strip = self.strip(self.active);
        let current = self.current_workspace();
        let position = strip
            .position(current)
            .expect("the active output lists the workspace it shows");
        let found = match reference {
            WorkspaceRef::On(output) => self.outputs[&self.find_output(*output)?].shown(),
            WorkspaceRef::Current => Some(current),
            WorkspaceRef::Next => strip.order.get(position + 1).copied().or(Some(current)),
            WorkspaceRef::Previous => Some(strip.order[position.saturating_sub(1)]),
            WorkspaceRef::Last => strip.previous(),
            WorkspaceRef::Id(id) => self.workspaces.contains_key(id).then_some(*id),
            WorkspaceRef::Name(name) => self.named(name),
            WorkspaceRef::Number(number) => {
                if !(1..=MAX_WORKSPACE_NUMBER).contains(number) {
                    return Err(Refusal::InvalidNumber(*number));
                }
                let found = self.numbered(*number);
                if found.is_none() && self.settings.dynamic && *allowed == Allowed::All {
                    return Ok(Target::New(*number));
                }
                found
            }
        };
        let found = found.ok_or(Refusal::NoSuchWorkspace)?;
        if !allowed.contains(&found) {
            return Err(Refusal::WorkspaceNotAllowed);
        }
        Ok(Target::Existing(found))
    }

    fn find_output(&self, reference: OutputRef) -> Result<OutputId, Refusal> {
        match reference {
            OutputRef::Id(id) if self.outputs.contains_key(&id) => Ok(id),
            OutputRef::Id(_) => Err(Refusal::NoSuchOutput),
            OutputRef::Toward(direction) => {
                let active = self.active.ok_or(Refusal::NoSuchOutput)?;
                let others = self.outputs();
                let others = others
                    .filter(|(id, output)| *id != active && !output.is_virtual)
                    .map(|(id, output)| (id, output.area));
                let from = self.outputs[&active].area;
                Ok(nearest(from, direction, others).unwrap_or(active))
            }
        }
    }

    fn find_existing(
        &self,
        reference: &WorkspaceRef,
        allowed: &Allowed<WorkspaceId>,
    ) -> Result<WorkspaceId, Refusal> {
        match self.find(reference, allowed)? {
            Target::Existing(id) => Ok(id),
            Target::New(_) => Err(Refusal::NoSuchWorkspace),
        }
    }

    fn obtain(&mut self, target: Target, changes: &mut Changes) -> WorkspaceId {
        match target {
            Target::Existing(id) => id,
            Target::New(number) => {
                changes.workspaces = true;
                self.create(number, self.active)
            }
        }
    }

    /// Creates a dynamic workspace in front of those with a higher number.
    fn create(&mut self, number: u32, host: Option<OutputId>) -> WorkspaceId {
        let id = self.ids.workspace();
        let preferred = host.map(|host| self.outputs[&host].identity.clone());
        let order = &self.strip(host).order;
        let place = order
            .iter()
            .position(|other| self.workspaces[other].number > number)
            .unwrap_or(order.len());
        self.strip_mut(host).order.insert(place, id);
        self.workspaces.insert(
            id,
            Workspace {
                number,
                name: None,
                fixed: false,
                kept: false,
                output: host,
                preferred,
                windows: Vec::new(),
                layout: BuiltIn::new(self.settings.layout, &self.settings),
                earlier: Vec::new(),
                has_own_layout: false,
            },
        );
        id
    }

    /// Moves a workspace to the end of another output. It belongs to the first
    /// output that it is on, unless the settings or the user said otherwise.
    fn host(&mut self, id: WorkspaceId, host: Option<OutputId>, changes: &mut Changes) {
        let source = std::mem::replace(&mut self.workspace_mut(id).output, host);
        if source == host {
            return;
        }
        if self.strip(source).shown() == Some(id) {
            changes.arrange.extend(source);
        }
        self.strip_mut(source).remove(id);
        let end = self.end(host);
        self.strip_mut(host).order.insert(end, id);
        let identity = host.map(|host| self.outputs[&host].identity.clone());
        let workspace = self.workspace_mut(id);
        workspace.preferred = workspace.preferred.take().or(identity);
        changes.workspaces = true;
    }

    /// Restores what is true about every state: which dynamic workspaces
    /// exist, their numbers, and that something is shown.
    fn settle(&mut self, changes: &mut Changes) {
        for host in self.hosts() {
            let output = host.map(|id| &self.outputs[&id]);
            let is_in_use = host == self.active || host.is_some();
            let is_visible = output.is_none_or(|output| !output.is_virtual);
            let wants_empty = self.settings.dynamic && is_in_use && is_visible;

            let strip = self.strip(host);
            let end = self.end(host);
            let removed: Vec<_> = strip
                .order
                .iter()
                .enumerate()
                .filter(|(place, id)| {
                    let workspace = &self.workspaces[id];
                    let is_the_empty_one = wants_empty && *place == end && workspace.name.is_none();
                    workspace.is_disposable() && strip.shown() != Some(**id) && !is_the_empty_one
                })
                .map(|(_, id)| *id)
                .collect();
            for id in removed {
                self.strip_mut(host).remove(id);
                self.workspaces.remove(&id);
                changes.workspaces = true;
            }

            let has_empty = self.end(host) < self.strip(host).order.len();
            let has_none = self.strip(host).order.is_empty();
            if (wants_empty && !has_empty) || (is_in_use && has_none) {
                let number = self.next_number();
                self.create(number, host);
                changes.workspaces = true;
            }
            let strip = self.strip_mut(host);
            if strip.recent.is_empty() {
                strip.recent.extend(strip.order.first());
            }
        }
        self.number_unused(changes);
        self.forget_outputs();
    }

    /// Forgets the outputs that no workspace would return to.
    fn forget_outputs(&mut self) {
        let workspaces = &self.workspaces;
        self.absent.retain(|identity, _| {
            let mut preferred = workspaces.values().map(|other| other.preferred.as_ref());
            preferred.any(|preferred| preferred == Some(identity))
        });
    }

    /// Numbers the empty workspaces that nobody looks at after all others.
    fn number_unused(&mut self, changes: &mut Changes) {
        for (number, id) in (self.next_number()..).zip(self.unused()) {
            let workspace = self.workspace_mut(id);
            if workspace.number != number {
                workspace.number = number;
                changes.workspaces = true;
            }
        }
    }

    /// Creates a workspace with a number that a dynamic one may have. That one
    /// gets another number. If it is empty and shown, the new one is shown in
    /// its place.
    fn create_fixed(&mut self, number: u32, changes: &mut Changes) -> WorkspaceId {
        let Some(old) = self.numbered(number) else {
            return self.create(number, self.active);
        };
        let next = self.next_number();
        let workspace = self.workspace_mut(old);
        workspace.number = next;
        let (host, is_disposable) = (workspace.output, workspace.is_disposable());
        let id = self.create(number, host);
        let strip = self.strip_mut(host);
        if is_disposable && strip.shown() == Some(old) {
            strip.show(id);
        }
        self.workspace_mut(id).fixed = true;
        self.number_unused(changes);
        id
    }

    /// The empty workspaces at the end that nobody looks at. Their numbers
    /// are free for others.
    fn unused(&self) -> Vec<WorkspaceId> {
        self.hosts()
            .into_iter()
            .filter_map(|host| {
                let strip = self.strip(host);
                let last = *strip.order.get(self.end(host))?;
                (strip.shown() != Some(last)).then_some(last)
            })
            .collect()
    }

    fn next_number(&self) -> u32 {
        let unused = self.unused();
        self.workspaces
            .iter()
            .filter(|(id, _)| !unused.contains(id))
            .map(|(_, workspace)| workspace.number)
            .max()
            .unwrap_or(0)
            + 1
    }

    /// The place behind the last workspace that is not just an empty one at
    /// the end.
    fn end(&self, host: Option<OutputId>) -> usize {
        let order = &self.strip(host).order;
        match order.last() {
            Some(last) if self.workspaces[last].is_disposable() => order.len() - 1,
            _ => order.len(),
        }
    }

    fn touch(&self, id: WorkspaceId, changes: &mut Changes) {
        let host = self.workspaces[&id].output;
        if self.strip(host).shown() == Some(id) {
            changes.arrange.extend(host);
        }
    }

    fn hosts(&self) -> Vec<Option<OutputId>> {
        iter::once(None)
            .chain(self.outputs.keys().copied().map(Some))
            .collect()
    }

    fn strip(&self, host: Option<OutputId>) -> &Strip {
        match host {
            Some(id) => &self.outputs[&id].strip,
            None => &self.waiting,
        }
    }

    fn strip_mut(&mut self, host: Option<OutputId>) -> &mut Strip {
        match host {
            Some(id) => {
                let output = self.outputs.get_mut(&id).expect("the output is there");
                &mut output.strip
            }
            None => &mut self.waiting,
        }
    }

    fn workspace_mut(&mut self, id: WorkspaceId) -> &mut Workspace {
        self.workspaces
            .get_mut(&id)
            .expect("the workspace exists while something refers to it")
    }

    fn live_output(&self, identity: &OutputIdentity) -> Option<OutputId> {
        self.outputs()
            .find(|(_, output)| output.identity == *identity)
            .map(|(id, _)| id)
    }

    fn numbered(&self, number: u32) -> Option<WorkspaceId> {
        self.find_workspace(|workspace| workspace.number == number)
    }

    fn named(&self, name: &str) -> Option<WorkspaceId> {
        self.find_workspace(|workspace| workspace.name.as_deref() == Some(name))
    }

    fn find_workspace(&self, is_meant: impl Fn(&Workspace) -> bool) -> Option<WorkspaceId> {
        self.workspaces
            .iter()
            .find(|(_, workspace)| is_meant(workspace))
            .map(|(id, _)| *id)
    }
}

fn check(fixed: &[FixedWorkspace]) -> Result<(), Refusal> {
    let mut numbers = BTreeSet::new();
    let mut names = BTreeSet::new();
    for workspace in fixed {
        if !(1..=MAX_WORKSPACE_NUMBER).contains(&workspace.number) {
            return Err(Refusal::InvalidNumber(workspace.number));
        }
        if !numbers.insert(workspace.number) {
            return Err(Refusal::NumberTwice(workspace.number));
        }
        if let Some(name) = &workspace.name
            && !names.insert(name)
        {
            return Err(Refusal::NameTwice(name.clone()));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;
