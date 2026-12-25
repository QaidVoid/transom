//! Which workspaces exist, where they are and which one is shown.

use std::{
    collections::{BTreeMap, BTreeSet},
    iter,
};

use super::State;
use crate::{
    builtin::{BuiltIn, LayoutKind},
    id::{OutputId, WorkspaceId},
    input::{Changes, FixedWorkspace, Refusal, Settings, WorkspaceRef},
    permission::Allowed,
    workspace::{MAX_WORKSPACE_NUMBER, Strip, Workspace},
};

pub(super) enum Target {
    Existing(WorkspaceId),
    New(u32),
}

impl State {
    pub(super) fn configure(
        &mut self,
        settings: Settings,
        changes: &mut Changes,
    ) -> Result<(), Refusal> {
        check(&settings)?;
        if settings == self.settings {
            return Ok(());
        }
        let old = std::mem::replace(&mut self.settings, settings);
        let new = &self.settings.scratchpads;
        self.scratchpad_places
            .retain(|(name, _), _| old.scratchpads.get(name) == new.get(name));
        changes.workspaces |=
            (&old.fixed, old.dynamic) != (&self.settings.fixed, self.settings.dynamic);
        if old.fixed != self.settings.fixed {
            self.configure_fixed(changes);
        }
        self.configure_scratch_workspaces(changes);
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
                let name = workspace.name.as_ref().filter(|_| workspace.is_scratch);
                let scratch = name.and_then(|name| self.settings.scratch_workspaces.get(name));
                let layout = fixed.map_or(scratch.copied().flatten(), |fixed| fixed.layout);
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

    pub(super) fn configure_fixed(&mut self, changes: &mut Changes) {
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
            .chain(self.absent.values_mut().map(|absent| &mut absent.strip))
            .chain([&mut self.waiting])
        {
            strip.sort_like(&order);
        }
    }

    pub(super) fn set_layout(&mut self, id: WorkspaceId, kind: LayoutKind, changes: &mut Changes) {
        let floats = kind == LayoutKind::Floating;
        let workspace = self.workspace_mut(id);
        if workspace.is_floating != floats {
            workspace.is_floating = floats;
            changes.windows = true;
            for window in workspace.windows.clone() {
                if self.windows[&window].at == id {
                    self.follow_workspace(window);
                }
            }
            self.touch(id, changes);
        }
        if floats || self.workspaces[&id].layout.kind() == kind {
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

    /// Shows a workspace and makes its output the active one. Nothing covers it
    /// then.
    pub(super) fn show(&mut self, id: WorkspaceId, changes: &mut Changes) {
        if self.workspaces[&id].is_scratch {
            return self.show_above(id, changes);
        }
        if self.workspaces[&id].output.is_none() && self.active.is_some() {
            self.host(id, self.active, changes);
        }
        let host = self.workspaces[&id].output;
        if self.strip_mut(host).show(id) {
            changes.workspaces = true;
            changes.arrange.extend(host);
        }
        if let Some(host) = host {
            self.uncover(host, changes);
        }
        self.active = host;
    }

    pub(super) fn reorder(&mut self, id: WorkspaceId, forward: bool, changes: &mut Changes) {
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

    pub(super) fn rename(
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

    /// Finds what a reference means, without changing anything. Creating a
    /// workspace needs the permission for all of them.
    pub(super) fn find(
        &self,
        reference: &WorkspaceRef,
        allowed: &Allowed<WorkspaceId>,
    ) -> Result<Target, Refusal> {
        let strip = self.strip(self.active);
        let current = self.current_workspace();
        let position = strip
            .shown()
            .and_then(|shown| strip.position(shown))
            .expect("the active output lists the workspace it shows");
        let found = match reference {
            WorkspaceRef::On(output) => self.outputs[&self.find_output(output)?].front(),
            WorkspaceRef::Current => Some(current),
            WorkspaceRef::Next => strip.order.get(position + 1).copied().or(strip.shown()),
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

    pub(super) fn find_existing(
        &self,
        reference: &WorkspaceRef,
        allowed: &Allowed<WorkspaceId>,
    ) -> Result<WorkspaceId, Refusal> {
        match self.find(reference, allowed)? {
            Target::Existing(id) => Ok(id),
            Target::New(_) => Err(Refusal::NoSuchWorkspace),
        }
    }

    pub(super) fn obtain(&mut self, target: Target, changes: &mut Changes) -> WorkspaceId {
        match target {
            Target::Existing(id) => id,
            Target::New(number) => {
                changes.workspaces = true;
                self.create(number, self.active)
            }
        }
    }

    /// Creates a dynamic workspace in front of those with a higher number.
    pub(super) fn create(&mut self, number: u32, host: Option<OutputId>) -> WorkspaceId {
        let id = self.new_workspace(number, host);
        let order = &self.strip(host).order;
        let place = order
            .iter()
            .position(|other| self.workspaces[other].number > number)
            .unwrap_or(order.len());
        self.strip_mut(host).order.insert(place, id);
        id
    }

    /// Creates a workspace that no output lists yet.
    pub(super) fn new_workspace(&mut self, number: u32, host: Option<OutputId>) -> WorkspaceId {
        let id = self.ids.workspace();
        let preferred = host.map(|host| self.outputs[&host].identity.clone());
        self.workspaces.insert(
            id,
            Workspace {
                number,
                name: None,
                fixed: false,
                kept: false,
                is_scratch: false,
                output: host,
                preferred,
                windows: Vec::new(),
                stack: Vec::new(),
                is_floating: self.settings.layout == LayoutKind::Floating,
                layout: BuiltIn::new(self.settings.layout, &self.settings),
                earlier: Vec::new(),
                has_own_layout: false,
            },
        );
        id
    }

    /// Moves a workspace to the end of another output. It belongs to the first
    /// output that it is on, unless the settings or the user said otherwise.
    pub(super) fn host(&mut self, id: WorkspaceId, host: Option<OutputId>, changes: &mut Changes) {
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
    pub(super) fn settle(&mut self, changes: &mut Changes) {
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
                    self.is_disposable(**id) && strip.shown() != Some(**id) && !is_the_empty_one
                })
                .map(|(_, id)| *id)
                .collect();
            for id in removed {
                self.strip_mut(host).remove(id);
                self.workspaces.remove(&id);
                self.forget_in_pins(id);
                self.leave_with_scratchpads(id, self.strip(host).shown());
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
        self.settle_scratch_workspaces();
        self.forget_outputs();
    }

    /// Numbers the empty workspaces that nobody looks at after all others.
    pub(super) fn number_unused(&mut self, changes: &mut Changes) {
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
    pub(super) fn create_fixed(&mut self, number: u32, changes: &mut Changes) -> WorkspaceId {
        let Some(old) = self.numbered(number) else {
            return self.create(number, self.active);
        };
        let next = self.next_number();
        let workspace = self.workspace_mut(old);
        workspace.number = next;
        let host = workspace.output;
        let is_disposable = self.is_disposable(old);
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
    pub(super) fn unused(&self) -> Vec<WorkspaceId> {
        self.hosts()
            .into_iter()
            .filter_map(|host| {
                let strip = self.strip(host);
                let last = *strip.order.get(self.end(host))?;
                (strip.shown() != Some(last)).then_some(last)
            })
            .collect()
    }

    pub(super) fn next_number(&self) -> u32 {
        let unused = self.unused();
        self.workspaces
            .iter()
            .filter(|(id, _)| !unused.contains(id))
            .map(|(_, workspace)| workspace.number)
            .max()
            .unwrap_or(0)
            + 1
    }

    /// Whether nobody would miss a workspace. One that only shows a pinned
    /// window from elsewhere is empty.
    pub(super) fn is_disposable(&self, id: WorkspaceId) -> bool {
        let workspace = &self.workspaces[&id];
        let is_empty = self.windows.values().all(|window| window.home != id);
        !workspace.fixed && !workspace.kept && is_empty
    }

    /// The place behind the last workspace that is not just an empty one at
    /// the end.
    pub(super) fn end(&self, host: Option<OutputId>) -> usize {
        let order = &self.strip(host).order;
        match order.last() {
            Some(last) if self.is_disposable(*last) => order.len() - 1,
            _ => order.len(),
        }
    }

    pub(super) fn touch(&self, id: WorkspaceId, changes: &mut Changes) {
        let host = self.workspaces[&id].output;
        if self.strip(host).shown() == Some(id) {
            changes.arrange.extend(host);
        }
    }

    pub(super) fn hosts(&self) -> Vec<Option<OutputId>> {
        iter::once(None)
            .chain(self.outputs.keys().copied().map(Some))
            .collect()
    }

    pub(super) fn strip(&self, host: Option<OutputId>) -> &Strip {
        match host {
            Some(id) => &self.outputs[&id].strip,
            None => &self.waiting,
        }
    }

    pub(super) fn strip_mut(&mut self, host: Option<OutputId>) -> &mut Strip {
        match host {
            Some(id) => {
                let output = self.outputs.get_mut(&id).expect("the output is there");
                &mut output.strip
            }
            None => &mut self.waiting,
        }
    }

    pub(super) fn workspace_mut(&mut self, id: WorkspaceId) -> &mut Workspace {
        self.workspaces
            .get_mut(&id)
            .expect("the workspace exists while something refers to it")
    }

    pub(super) fn numbered(&self, number: u32) -> Option<WorkspaceId> {
        self.find_workspace(|workspace| workspace.number == number)
    }

    pub(super) fn named(&self, name: &str) -> Option<WorkspaceId> {
        self.find_workspace(|workspace| workspace.name.as_deref() == Some(name))
    }

    pub(super) fn find_workspace(
        &self,
        is_meant: impl Fn(&Workspace) -> bool,
    ) -> Option<WorkspaceId> {
        self.workspaces
            .iter()
            .find(|(_, workspace)| is_meant(workspace))
            .map(|(id, _)| *id)
    }
}

fn check(settings: &Settings) -> Result<(), Refusal> {
    let mut numbers = BTreeSet::new();
    let mut names: BTreeSet<_> = settings.scratch_workspaces.keys().collect();
    for workspace in &settings.fixed {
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
