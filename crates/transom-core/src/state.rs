//! The whole model, and the one way to change it.

use std::{
    collections::{BTreeMap, BTreeSet},
    iter,
};

use crate::{
    geometry::Rect,
    id::{Ids, OutputId, WindowId, WorkspaceId},
    input::{
        Action, Changes, FixedWorkspace, Input, NewOutput, OutputIdentity, Refusal, Settings,
        WorkspaceRef,
    },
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
        self.strip.shown
    }
}

/// A window that is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    /// The workspace it belongs to.
    pub home: WorkspaceId,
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
            Input::Configured(settings) => self.configure(settings, &mut changes)?,
            Input::WindowOpened { workspace, select } => {
                self.open_window(&workspace, select, &mut changes);
            }
            Input::WindowClosed(window) => self.close_window(window, &mut changes)?,
            Input::Action(action) => self.act(action, &mut changes)?,
        }
        self.settle(&mut changes);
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
            .shown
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

    fn act(&mut self, action: Action, changes: &mut Changes) -> Result<(), Refusal> {
        match action {
            Action::ShowWorkspace(workspace) => {
                let target = self.find(&workspace)?;
                let id = self.obtain(target, changes);
                self.show(id, changes);
            }
            Action::SendToWorkspace {
                window,
                workspace,
                follow,
            } => {
                let window = match window {
                    Some(window) if self.windows.contains_key(&window) => window,
                    Some(_) => return Err(Refusal::NoSuchWindow),
                    None => self.focused_window().ok_or(Refusal::NothingFocused)?,
                };
                let target = self.find(&workspace)?;
                let id = self.obtain(target, changes);
                self.send_window(window, id, changes);
                if follow {
                    self.show(id, changes);
                }
            }
            Action::ReorderWorkspace { workspace, forward } => {
                let id = self.find_existing(&workspace)?;
                self.reorder(id, forward, changes);
            }
            Action::SendWorkspaceToOutput { workspace, output } => {
                let id = self.find_existing(&workspace)?;
                let target = self.outputs.get(&output).ok_or(Refusal::NoSuchOutput)?;
                let identity = Some(target.identity.clone());
                let workspace = self.workspace_mut(id);
                changes.workspaces |= workspace.preferred != identity;
                workspace.preferred = identity;
                self.host(id, Some(output), changes);
                self.show(id, changes);
            }
            Action::RenameWorkspace { workspace, name } => {
                let id = self.find_existing(&workspace)?;
                self.rename(id, name, changes)?;
            }
            Action::ToggleKeepWorkspace(workspace) => {
                let id = self.find_existing(&workspace)?;
                let workspace = self.workspace_mut(id);
                if !workspace.fixed {
                    workspace.kept = !workspace.kept;
                    changes.workspaces = true;
                }
            }
        }
        Ok(())
    }

    fn add_output(&mut self, new: NewOutput, changes: &mut Changes) -> Result<(), Refusal> {
        if self.live_output(&new.identity).is_some() {
            return Err(Refusal::OutputExists);
        }
        let id = self.ids.output();
        let takes_waiting = !new.is_virtual;
        let shown = self.waiting.shown;
        let identity = new.identity.clone();
        self.outputs.insert(
            id,
            Output {
                identity: new.identity,
                area: new.area,
                is_virtual: new.is_virtual,
                strip: Strip::default(),
            },
        );

        let waiting = self.waiting.order.iter().copied();
        let others = self.outputs.values().flat_map(|output| &output.strip.order);
        let moving: Vec<_> = waiting
            .filter(|_| takes_waiting)
            .chain(
                others
                    .copied()
                    .chain(self.waiting.order.iter().copied())
                    .filter(|workspace| {
                        self.workspaces[workspace].preferred.as_ref() == Some(&identity)
                    }),
            )
            .collect();
        for workspace in moving {
            self.host(workspace, Some(id), changes);
        }

        let strip = self.strip_mut(Some(id));
        strip.last = None;
        strip.shown = shown
            .filter(|shown| strip.order.contains(shown))
            .or(strip.order.first().copied());
        if self.active.is_none() && takes_waiting {
            self.active = Some(id);
        }
        changes.new_output = Some(id);
        changes.arrange.insert(id);
        changes.workspaces = true;
        Ok(())
    }

    fn configure(&mut self, settings: Settings, changes: &mut Changes) -> Result<(), Refusal> {
        check(&settings.fixed)?;
        if settings == self.settings {
            return Ok(());
        }
        let old = std::mem::replace(&mut self.settings, settings);
        changes.workspaces = true;
        if old.fixed == self.settings.fixed {
            return Ok(());
        }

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
        for host in self.hosts() {
            let place = |id: &WorkspaceId| order.iter().position(|fixed| fixed == id);
            self.strip_mut(host)
                .order
                .sort_by_key(|id| place(id).unwrap_or(usize::MAX));
        }
        Ok(())
    }

    fn open_window(&mut self, workspace: &WorkspaceRef, select: bool, changes: &mut Changes) {
        let target = self
            .find(workspace)
            .unwrap_or_else(|_| Target::Existing(self.current_workspace()));
        let home = self.obtain(target, changes);
        let id = self.ids.window();
        self.windows.insert(id, Window { home });
        let windows = &mut self.workspace_mut(home).windows;
        let place = if select { windows.len() } else { 0 };
        windows.insert(place, id);
        changes.new_window = Some(id);
        changes.windows = true;
        self.touch(home, changes);
    }

    fn close_window(&mut self, id: WindowId, changes: &mut Changes) -> Result<(), Refusal> {
        let window = self.windows.remove(&id).ok_or(Refusal::NoSuchWindow)?;
        self.workspace_mut(window.home)
            .windows
            .retain(|other| *other != id);
        changes.windows = true;
        self.touch(window.home, changes);
        Ok(())
    }

    fn send_window(&mut self, id: WindowId, target: WorkspaceId, changes: &mut Changes) {
        let window = self.windows.get_mut(&id).expect("the window is open");
        let source = std::mem::replace(&mut window.home, target);
        if source == target {
            return;
        }
        self.workspace_mut(source)
            .windows
            .retain(|other| *other != id);
        self.workspace_mut(target).windows.push(id);
        changes.windows = true;
        self.touch(source, changes);
        self.touch(target, changes);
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

    /// Finds what a reference means, without changing anything.
    fn find(&self, reference: &WorkspaceRef) -> Result<Target, Refusal> {
        let strip = self.strip(self.active);
        let current = self.current_workspace();
        let position = strip
            .position(current)
            .expect("the active output lists the workspace it shows");
        let found = match reference {
            WorkspaceRef::Current => Some(current),
            WorkspaceRef::Next => strip.order.get(position + 1).copied().or(Some(current)),
            WorkspaceRef::Previous => Some(strip.order[position.saturating_sub(1)]),
            WorkspaceRef::Last => strip.last,
            WorkspaceRef::Id(id) => self.workspaces.contains_key(id).then_some(*id),
            WorkspaceRef::Name(name) => self.named(name),
            WorkspaceRef::Number(number) => {
                if !(1..=MAX_WORKSPACE_NUMBER).contains(number) {
                    return Err(Refusal::InvalidNumber(*number));
                }
                let found = self.numbered(*number);
                if found.is_none() && self.settings.dynamic {
                    return Ok(Target::New(*number));
                }
                found
            }
        };
        found.map(Target::Existing).ok_or(Refusal::NoSuchWorkspace)
    }

    fn find_existing(&self, reference: &WorkspaceRef) -> Result<WorkspaceId, Refusal> {
        match self.find(reference)? {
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
        if self.strip(source).shown == Some(id) {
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
                    workspace.is_disposable() && strip.shown != Some(**id) && !is_the_empty_one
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
            strip.shown = strip.shown.or(strip.order.first().copied());
        }
        self.number_unused(changes);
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
        if is_disposable && strip.shown == Some(old) {
            strip.shown = Some(id);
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
                (strip.shown != Some(last)).then_some(last)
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
        if self.strip(host).shown == Some(id) {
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
