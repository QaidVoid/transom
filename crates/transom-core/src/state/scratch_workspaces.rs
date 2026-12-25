//! Scratch workspaces, which cover the workspace of an output and go away
//! again. They take no part in switching, and what they cover stays as it is.

use super::State;
use crate::{
    id::{OutputId, WorkspaceId},
    input::{Changes, Refusal, Switch, WorkspaceRef},
    permission::Allowed,
};

impl State {
    /// Shows a scratch workspace on the active output, or hides it. It counts
    /// as shown only when it is there.
    pub(super) fn show_scratch_workspace(
        &mut self,
        name: &str,
        switch: Switch,
        allowed: &Allowed<WorkspaceId>,
        changes: &mut Changes,
    ) -> Result<(), Refusal> {
        let is_meant = |id: &WorkspaceId| self.workspaces[id].is_scratch;
        let id = self.named(name).filter(is_meant);
        let id = id.ok_or(Refusal::NoSuchWorkspace)?;
        if !allowed.contains(&id) {
            return Err(Refusal::WorkspaceNotAllowed);
        }
        let active = self.active.ok_or(Refusal::NoSuchOutput)?;
        let is_here = self.outputs[&active].strip.above == Some(id);
        match (is_here, switch.apply(is_here)) {
            (false, true) => {
                self.uncover_with(id, changes);
                self.cover(id, active, changes);
            }
            (true, false) => self.uncover(active, changes),
            _ => {}
        }
        Ok(())
    }

    /// Shows a scratch workspace where it is, or else on the active output.
    pub(super) fn show_above(&mut self, id: WorkspaceId, changes: &mut Changes) {
        if let Some(output) = self.covered_by(id) {
            self.active = Some(output);
        } else if let Some(active) = self.active {
            self.cover(id, active, changes);
        }
    }

    /// The output that a scratch workspace covers now.
    fn covered_by(&self, id: WorkspaceId) -> Option<OutputId> {
        let mut outputs = self.outputs();
        let covered = outputs.find(|(_, output)| output.strip.above == Some(id));
        covered.map(|(output, _)| output)
    }

    fn cover(&mut self, id: WorkspaceId, output: OutputId, changes: &mut Changes) {
        self.workspace_mut(id).output = Some(output);
        self.strip_mut(Some(output)).above = Some(id);
        changes.workspaces = true;
        changes.arrange.insert(output);
    }

    /// Hides the scratch workspace that covers an output, if there is one.
    pub(super) fn uncover(&mut self, output: OutputId, changes: &mut Changes) {
        if self.strip_mut(Some(output)).above.take().is_some() {
            changes.workspaces = true;
            changes.arrange.insert(output);
        }
    }

    /// Hides a scratch workspace wherever it is shown.
    fn uncover_with(&mut self, id: WorkspaceId, changes: &mut Changes) {
        if let Some(output) = self.covered_by(id) {
            self.uncover(output, changes);
        }
    }

    /// Creates the scratch workspaces of the settings. One that they do not
    /// name any more becomes an ordinary one, or goes away when it is empty.
    pub(super) fn configure_scratch_workspaces(&mut self, changes: &mut Changes) {
        let wanted = self.settings.scratch_workspaces.clone();
        for workspace in self.workspaces.values_mut() {
            let name = workspace.name.as_ref();
            let is_wanted = name.is_some_and(|name| wanted.contains_key(name));
            if is_wanted && !workspace.is_scratch {
                workspace.name = None;
            }
        }
        let former = self.workspaces.iter().filter(|(_, workspace)| {
            let name = workspace.name.as_ref();
            workspace.is_scratch && !name.is_some_and(|name| wanted.contains_key(name))
        });
        let former: Vec<_> = former.map(|(id, _)| *id).collect();
        for id in former {
            self.release(id, changes);
        }
        for name in wanted.into_keys() {
            if self.named(&name).is_none() {
                let id = self.new_workspace(0, self.active);
                let workspace = self.workspace_mut(id);
                workspace.name = Some(name);
                workspace.is_scratch = true;
                changes.workspaces = true;
            }
        }
    }

    /// Makes an ordinary workspace of a scratch one.
    fn release(&mut self, id: WorkspaceId, changes: &mut Changes) {
        self.uncover_with(id, changes);
        let number = self.next_number();
        let host = self.workspaces[&id].output;
        let place = self.end(host);
        self.strip_mut(host).order.insert(place, id);
        let workspace = self.workspace_mut(id);
        workspace.is_scratch = false;
        workspace.number = number;
        changes.workspaces = true;
    }

    /// Finds a workspace that has a place among the others.
    pub(super) fn find_ordinary(
        &self,
        reference: &WorkspaceRef,
        allowed: &Allowed<WorkspaceId>,
    ) -> Result<WorkspaceId, Refusal> {
        let id = self.find_existing(reference, allowed)?;
        if self.workspaces[&id].is_scratch {
            return Err(Refusal::ScratchWorkspace);
        }
        Ok(id)
    }

    /// Lets the scratch workspaces without an output have the active one.
    pub(super) fn settle_scratch_workspaces(&mut self) {
        let active = self.active;
        for workspace in self.workspaces.values_mut() {
            if workspace.is_scratch {
                workspace.output = workspace.output.or(active);
            }
        }
    }
}

#[cfg(test)]
#[path = "scratch_workspaces_tests.rs"]
mod tests;
