//! Pinned windows, which take part in several workspaces.
//!
//! A window is at one workspace at a time. The others that have shown it
//! remember its place, which takes no space there.

use std::collections::BTreeSet;

use super::{Pin, State};
use crate::{
    id::{WindowId, WorkspaceId},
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
    fn root(&self, id: WindowId) -> WindowId {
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

    /// Pins a window with everything it belongs to, or unpins them.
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
        let is_pinned = pin.is_some();
        self.window_mut(root).pin = pin;
        if !is_pinned {
            self.settle_down(root);
        }
        changes.windows = true;
    }

    /// Keeps which window is dragged or resized.
    pub(super) fn hold(
        &mut self,
        window: Option<WindowId>,
        changes: &mut Changes,
    ) -> Result<(), Refusal> {
        if window.is_some_and(|window| !self.windows.contains_key(&window)) {
            return Err(Refusal::NoSuchWindow);
        }
        changes.windows |= self.held != window;
        self.held = window;
        Ok(())
    }

    /// Gives windows another home. A pin to a list of workspaces gets it too.
    pub(super) fn change_home(
        &mut self,
        moved: &BTreeSet<WindowId>,
        home: WorkspaceId,
        changes: &mut Changes,
    ) {
        for id in moved {
            let window = self.window_mut(*id);
            changes.windows |= window.home != home;
            window.home = home;
            if let Some(Pin::Workspaces(listed)) = &mut window.pin {
                changes.windows |= listed.insert(home);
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
            self.forget_places(member, Some(at));
        }
    }

    /// Removes the places of a window on all workspaces except one.
    pub(super) fn forget_places(&mut self, id: WindowId, kept: Option<WorkspaceId>) {
        let others = self.workspaces.keys().copied();
        let others: Vec<_> = others.filter(|other| Some(*other) != kept).collect();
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

    /// The workspace that shows a pinned window: the present one while
    /// somebody holds it, the one on the chosen output, the present one, or
    /// the first. When none can show it, this is its home.
    fn presenter(&self, id: WindowId, pin: &Pin) -> WorkspaceId {
        let window = &self.windows[&id];
        let output = self.workspaces[&window.home].output;
        let shown = self
            .outputs()
            .filter_map(|(id, other)| Some((id, other.shown()?)));
        let shown: Vec<_> = shown
            .filter(|(id, workspace)| match pin {
                Pin::Output => Some(*id) == output,
                Pin::Everywhere => true,
                Pin::Workspaces(listed) => listed.contains(workspace),
            })
            .collect();
        let present = shown.iter().find(|(_, workspace)| *workspace == window.at);
        let chosen = shown.iter().find(|(id, _)| Some(*id) == self.chosen);
        let is_held = self.held.is_some_and(|held| self.root(held) == id);
        let held = present.filter(|_| is_held);
        let presenter = held.or(chosen).or(present).or(shown.first());
        presenter.map_or(window.home, |(_, workspace)| *workspace)
    }

    /// Brings every pinned window to the workspace that shows it. There it has
    /// the focus only when it had it before, or when no other window accepts
    /// it. On a workspace that is not the current one, it returns to the place
    /// it had, and does not come before the windows there.
    pub(super) fn present_pins(&mut self, focused: Option<WindowId>, changes: &mut Changes) {
        let pinned = self.windows().filter_map(|(id, window)| {
            let to = self.presenter(id, window.pin.as_ref()?);
            (to != window.at).then_some((id, window.at, to))
        });
        let pinned: Vec<_> = pinned.collect();
        let current = self.current_workspace();
        for (id, from, to) in pinned {
            let family = self.family(&[id]);
            for member in &family {
                self.window_mut(*member).at = to;
                let workspace = self.workspace_mut(to);
                let used = workspace.windows.iter().position(|other| other == member);
                workspace.windows.retain(|other| other != member);
                self.set_floating(*member, self.windows[member].is_floating);
                self.follow_workspace(*member);
                let place = used.filter(|_| to != current).unwrap_or(0);
                self.workspace_mut(to).windows.insert(place, *member);
            }
            if let Some(focused) =
                focused.filter(|focused| to == current && family.contains(focused))
            {
                self.select(focused);
            }
            if self.workspaces.contains_key(&from) {
                self.touch(from, changes);
            }
            self.touch(to, changes);
            changes.windows = true;
        }
    }
}

#[cfg(test)]
#[path = "pins_tests.rs"]
mod tests;
