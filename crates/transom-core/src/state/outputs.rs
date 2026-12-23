//! Outputs that appear, change and go away.

use super::{Output, State};
use crate::{
    geometry::{Rect, nearest},
    id::{OutputId, WorkspaceId},
    input::{Changes, NewOutput, OutputIdentity, OutputRef, Refusal},
    workspace::{Strip, Workspace},
};

impl State {
    /// The part of its output that a workspace can use.
    pub(super) fn usable(&self, id: WorkspaceId) -> Rect {
        let output = self.workspaces[&id].output;
        output.map_or(Rect::default(), |output| self.outputs[&output].usable)
    }

    pub(super) fn add_output(
        &mut self,
        new: NewOutput,
        changes: &mut Changes,
    ) -> Result<(), Refusal> {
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
            if self.chosen == self.active {
                self.chosen = Some(id);
            }
            self.active = Some(id);
        }
        changes.new_output = Some(id);
        changes.arrange.insert(id);
        changes.workspaces = true;
        Ok(())
    }

    pub(super) fn change_output(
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

    pub(super) fn remove_output(
        &mut self,
        id: OutputId,
        changes: &mut Changes,
    ) -> Result<(), Refusal> {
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
    pub(super) fn shelter(&self, id: WorkspaceId, leaving: OutputId) -> Option<OutputId> {
        let preferred = self.workspaces[&id].preferred.as_ref();
        let home = preferred.and_then(|identity| self.live_output(identity));
        let is_left = |id: &OutputId| *id != leaving;
        let is_visible = |id: &OutputId| !self.outputs[id].is_virtual;
        home.filter(is_left)
            .or(self.active.filter(is_left).filter(is_visible))
            .or_else(|| self.visible_output(leaving))
    }

    pub(super) fn visible_output(&self, leaving: OutputId) -> Option<OutputId> {
        self.outputs()
            .find(|(id, output)| *id != leaving && !output.is_virtual)
            .map(|(id, _)| id)
    }

    pub(super) fn find_output(&self, reference: &OutputRef) -> Result<OutputId, Refusal> {
        match reference {
            OutputRef::Id(id) if self.outputs.contains_key(id) => Ok(*id),
            OutputRef::Id(_) => Err(Refusal::NoSuchOutput),
            OutputRef::Identity(identity) => {
                self.live_output(identity).ok_or(Refusal::NoSuchOutput)
            }
            OutputRef::Next => {
                let active = self.active.ok_or(Refusal::NoSuchOutput)?;
                let visible = self.outputs().filter(|(_, output)| !output.is_virtual);
                let place = |id| {
                    let area = self.outputs[&id].area;
                    (area.left(), area.top(), id)
                };
                let mut order: Vec<_> = visible.map(|(id, _)| place(id)).collect();
                order.sort_unstable();
                let next = order.iter().find(|other| **other > place(active));
                Ok(next.or(order.first()).map_or(active, |(.., id)| *id))
            }
            OutputRef::Toward(direction) => {
                let active = self.active.ok_or(Refusal::NoSuchOutput)?;
                let others = self.outputs();
                let others = others
                    .filter(|(id, output)| *id != active && !output.is_virtual)
                    .map(|(id, output)| (id, output.area));
                let from = self.outputs[&active].area;
                Ok(nearest(from, *direction, others).unwrap_or(active))
            }
        }
    }

    /// Forgets the outputs that no workspace would return to.
    pub(super) fn forget_outputs(&mut self) {
        let workspaces = &self.workspaces;
        self.absent.retain(|identity, _| {
            let mut preferred = workspaces.values().map(|other| other.preferred.as_ref());
            preferred.any(|preferred| preferred == Some(identity))
        });
    }

    pub(super) fn live_output(&self, identity: &OutputIdentity) -> Option<OutputId> {
        self.outputs()
            .find(|(_, output)| output.identity == *identity)
            .map(|(id, _)| id)
    }
}
