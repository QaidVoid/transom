//! Pinned windows, which take part in several workspaces.
//!
//! A window is at one workspace at a time. The others that have shown it
//! remember its place, which takes no space there.

use std::collections::BTreeSet;

use super::{Pin, State};
use crate::{
    id::{OutputId, WindowId, WorkspaceId},
    input::{Changes, PinTo, Refusal},
    layout::Layout,
    permission::Allowed,
};

impl State {
    /// Where a window is pinned to, by itself or with the one it belongs to.
    pub(super) fn pin(&self, id: WindowId) -> Option<&Pin> {
        self.windows[&self.root(id)].pin.as_ref()
    }

    /// The window that this one belongs to in the end, or itself.
    pub(super) fn root(&self, id: WindowId) -> WindowId {
        self.ancestors(id).last().unwrap_or(id)
    }

    /// Finds what a pin means. One to workspaces that are not listed needs the
    /// permission for all of them.
    pub(super) fn find_pin(
        &self,
        to: PinTo,
        allowed: &Allowed<WorkspaceId>,
    ) -> Result<Pin, Refusal> {
        let pin = match to {
            PinTo::Workspaces(listed) if listed.is_empty() => {
                return Err(Refusal::NoSuchWorkspace);
            }
            PinTo::Workspaces(listed) => {
                let listed = listed.iter().map(|id| self.find_existing(id, allowed));
                return Ok(Pin::Workspaces(listed.collect::<Result<_, _>>()?));
            }
            PinTo::Output => Pin::Output,
            PinTo::Everywhere => Pin::Everywhere,
        };
        match allowed {
            Allowed::All => Ok(pin),
            _ => Err(Refusal::WorkspaceNotAllowed),
        }
    }

    /// Pins a window with everything it belongs to, or unpins them. In a
    /// scratchpad they keep their home.
    pub(super) fn set_pin(&mut self, id: WindowId, pin: Option<Pin>, changes: &mut Changes) {
        let root = self.root(id);
        if self.windows[&root].pin == pin {
            return;
        }
        if let Some(Pin::Workspaces(listed)) = &pin {
            let window = &self.windows[&root];
            let known = [window.home, window.at].into_iter();
            let mut homes = known.chain(listed.iter().copied());
            let home = homes.find(|home| listed.contains(home));
            let family = self.family(&[root]);
            for member in family {
                let window = self.window_mut(member);
                window.home = home.unwrap_or(window.home);
            }
        }
        let window = self.window_mut(root);
        window.pin = pin;
        window.was_unpinned = false;
        let window = &self.windows[&root];
        let (home, at) = (window.home, window.at);
        match (&window.pin, &window.scratchpad) {
            (Some(_), _) => {}
            (None, None) => self.settle_down(root),
            (None, Some(_)) => {
                self.move_scratchpad(root, at, changes);
                for member in self.family(&[root]) {
                    self.forget_places(member, &[home, at]);
                }
            }
        }
        changes.windows = true;
    }

    /// Gives windows another home. A pin to a list of workspaces gets it too.
    pub(super) fn change_home(
        &mut self,
        moved: &BTreeSet<WindowId>,
        home: WorkspaceId,
        changes: &mut Changes,
    ) {
        for id in moved {
            self.move_scratchpad(*id, home, changes);
            let window = self.window_mut(*id);
            changes.windows |= window.home != home;
            window.home = home;
            if let Some(Pin::Workspaces(listed)) = &mut window.pin {
                changes.windows |= listed.insert(home);
            }
            if self.pin(*id).is_none() {
                let at = self.windows[id].at;
                self.forget_places(*id, &[home, at]);
            }
        }
    }

    /// Makes the workspace that shows a window and its dialogs the only one
    /// that knows them.
    pub(super) fn settle_down(&mut self, id: WindowId) {
        for member in self.family(&[id]) {
            let window = self.window_mut(member);
            window.home = window.at;
            let at = window.at;
            self.forget_places(member, &[at]);
        }
    }

    /// Removes the places of a window on all workspaces except some.
    pub(super) fn forget_places(&mut self, id: WindowId, kept: &[WorkspaceId]) {
        let others = self.workspaces.keys().copied();
        let others: Vec<_> = others.filter(|other| !kept.contains(other)).collect();
        for other in others {
            self.forget_place(id, other);
        }
    }

    pub(super) fn forget_place(&mut self, id: WindowId, workspace: WorkspaceId) {
        let workspace = self.workspace_mut(workspace);
        if workspace.windows.contains(&id) {
            workspace.windows.retain(|other| *other != id);
            workspace.stack.retain(|other| *other != id);
            workspace.layout.take(id, false);
        }
    }

    /// Removes a workspace that is gone from the pins that list it.
    pub(super) fn forget_in_pins(&mut self, id: WorkspaceId) {
        for window in self.windows.values_mut() {
            if let Some(Pin::Workspaces(listed)) = &mut window.pin {
                listed.remove(&id);
            }
        }
    }

    /// The workspace that shows a window. Without a pin, this is the one where
    /// its scratchpad was opened, or else its home. With one, it is the
    /// present one while somebody holds the window, the one on the chosen
    /// output, the present one, or the first. Where a scratch workspace covers
    /// another one, a tile stays below, so that nothing moves there, and any other
    /// window is above.
    pub(super) fn presenter(&self, id: WindowId) -> WorkspaceId {
        let window = &self.windows[&id];
        let base = self.scratchpad_at(id).unwrap_or(window.home);
        let Some(pin) = &window.pin else {
            return base;
        };
        let output = self.workspaces[&base].output;
        let can_be_at = |(id, workspace): &(OutputId, WorkspaceId)| match pin {
            Pin::Output => Some(*id) == output,
            Pin::Everywhere => true,
            Pin::Workspaces(listed) => listed.contains(workspace) || *workspace == base,
        };
        let shown = self.outputs().filter_map(|(output, other)| {
            let (above, shown) = (other.above(), other.shown());
            let floats = shown.is_some_and(|shown| self.floats_on(id, shown));
            let order = match floats || above == Some(base) {
                true => [above, shown],
                false => [shown, above],
            };
            let mut order = order
                .into_iter()
                .flatten()
                .map(|workspace| (output, workspace));
            order.find(can_be_at)
        });
        let shown: Vec<_> = shown.collect();
        let is_present = |id: &OutputId| self.outputs[id].has_in_view(window.at);
        let present = shown.iter().find(|(id, _)| is_present(id));
        let chosen = shown.iter().find(|(id, _)| Some(*id) == self.chosen);
        let is_held = self
            .drag
            .as_ref()
            .is_some_and(|drag| self.root(drag.window) == id);
        if let Some((id, _)) = present.filter(|_| is_held)
            && can_be_at(&(*id, window.at))
        {
            return window.at;
        }
        let presenter = chosen.or(present).or(shown.first());
        presenter.map_or(base, |(_, workspace)| *workspace)
    }

    /// Brings every window to the workspace that shows it. The `focused` one
    /// keeps the focus there, and another has it only when no other window accepts
    /// it.
    /// One that leaves for another output does not come before the windows
    /// there.
    pub(super) fn present_pins(&mut self, focused: Option<WindowId>, changes: &mut Changes) {
        let roots = self.windows().filter(|(_, window)| window.parent.is_none());
        let moves = roots.map(|(id, window)| (id, window.at, self.presenter(id)));
        let moves: Vec<_> = moves.filter(|(_, from, to)| from != to).collect();
        let current = self.current_workspace();
        for (id, _, to) in moves {
            self.bring(id, to, changes);
            let family = self.family(&[id]);
            if let Some(focused) =
                focused.filter(|focused| to == current && family.contains(focused))
            {
                self.select(focused, changes);
            }
        }
    }

    /// Shows a window and its dialogs on another workspace. They keep their
    /// place at home, and a pinned one also where it was. On the current
    /// workspace they come after the windows that were used there, so they do
    /// not take the focus. Elsewhere they return to the place they had.
    pub(super) fn bring(&mut self, id: WindowId, to: WorkspaceId, changes: &mut Changes) {
        let (from, home) = (self.windows[&id].at, self.windows[&id].home);
        if from == to {
            return;
        }
        let current = self.current_workspace();
        let leaves = self.workspaces.contains_key(&from) && from != home && self.pin(id).is_none();
        for member in self.family(&[id]) {
            self.window_mut(member).at = to;
            let workspace = self.workspace_mut(to);
            let used = workspace.windows.iter().position(|other| *other == member);
            workspace.windows.retain(|other| *other != member);
            self.set_floating(member, self.windows[&member].is_floating);
            self.follow_workspace(member);
            let place = used.filter(|_| to != current).unwrap_or(0);
            self.workspace_mut(to).windows.insert(place, member);
            if leaves {
                self.forget_place(member, from);
            }
        }
        if self.workspaces.contains_key(&from) {
            self.touch(from, changes);
        }
        self.touch(to, changes);
        changes.windows = true;
    }
}

#[cfg(test)]
#[path = "pins_tests.rs"]
mod tests;
