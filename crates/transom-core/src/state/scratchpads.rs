//! Scratchpads, which keep a window one key away.
//!
//! The window of a scratchpad keeps its home. Opening the scratchpad brings it
//! to a workspace, and taking it out of the scratchpad lets it return.

use super::{Pin, State};
use crate::{
    floating::Spot,
    id::{WindowId, WorkspaceId},
    input::{Changes, OutputIdentity, Refusal, Start, Switch},
    permission::Allowed,
};

/// A scratchpad that is not empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Scratchpad {
    /// Its program was started and has no window yet.
    Starting {
        number: u64,
        /// Whether its window will be shown, and where.
        is_wanted: bool,
        on: WorkspaceId,
    },
    /// It has a window, which is hidden or on a workspace.
    Filled {
        window: WindowId,
        on: Option<WorkspaceId>,
    },
}

impl State {
    /// The workspace on which the scratchpad of a window is open.
    pub(super) fn scratchpad_at(&self, id: WindowId) -> Option<WorkspaceId> {
        let name = self.windows[&self.root(id)].scratchpad.as_ref()?;
        match self.scratchpads.get(name) {
            Some(Scratchpad::Filled { on, .. }) => *on,
            _ => None,
        }
    }

    /// Whether a window is in a hidden scratchpad.
    pub(super) fn is_stowed(&self, id: WindowId) -> bool {
        let is_inside = self.windows[&self.root(id)].scratchpad.is_some();
        is_inside && self.scratchpad_at(id).is_none()
    }

    pub(super) fn show_scratchpad(
        &mut self,
        name: String,
        switch: Switch,
        allowed: &Allowed<WorkspaceId>,
        changes: &mut Changes,
    ) -> Result<(), Refusal> {
        let current = self.current_workspace();
        match self.scratchpads.get_mut(&name) {
            None if switch.apply(false) => {
                let settings = self.settings.scratchpads.get(&name);
                if !settings.is_some_and(|settings| settings.has_program) {
                    return Err(Refusal::NothingToStart(name));
                }
                self.starts += 1;
                let start = Scratchpad::Starting {
                    number: self.starts,
                    is_wanted: true,
                    on: current,
                };
                self.scratchpads.insert(name.clone(), start);
                changes.start = Some(Start {
                    scratchpad: name,
                    number: self.starts,
                });
            }
            None => {}
            Some(Scratchpad::Starting { is_wanted, on, .. }) => {
                let wanted = (switch.apply(*is_wanted), current);
                changes.windows |= wanted != (*is_wanted, *on);
                (*is_wanted, *on) = wanted;
            }
            Some(Scratchpad::Filled { window, .. }) => {
                let window = *window;
                self.find_window(Some(window), allowed)?;
                let is_here = self.windows[&window].at == current && self.is_present(window);
                match (is_here, switch.apply(is_here)) {
                    (false, true) => {
                        self.window_mut(window).is_minimized = false;
                        self.open_scratchpad(window, current, changes);
                        self.select(window, changes);
                    }
                    (true, false) => self.stow(window, changes),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// Shows the scratchpad that a window is in.
    pub(super) fn open_scratchpad(&mut self, id: WindowId, on: WorkspaceId, changes: &mut Changes) {
        let root = self.root(id);
        self.hide_group(root, changes);
        self.set_scratchpad_at(root, Some(on));
        self.bring(root, self.presenter(root), changes);
        self.place_scratchpad(root);
        changes.windows = true;
        self.touch(on, changes);
    }

    /// Hides the other scratchpads of the group that a window is in, also those
    /// that still wait for their window.
    fn hide_group(&mut self, root: WindowId, changes: &mut Changes) {
        let own = self.windows[&root].scratchpad.as_ref();
        let settings = &self.settings.scratchpads;
        let group = |name| settings.get(name)?.group.as_ref();
        let Some(wanted) = own.and_then(group) else {
            return;
        };
        let mut open = Vec::new();
        for (name, scratchpad) in &mut self.scratchpads {
            if Some(name) == own || group(name) != Some(wanted) {
                continue;
            }
            match scratchpad {
                Scratchpad::Starting { is_wanted, .. } => *is_wanted = false,
                Scratchpad::Filled { window, on } => open.extend(on.map(|_| *window)),
            }
        }
        for window in open {
            self.stow(window, changes);
        }
    }

    /// Puts the window of a scratchpad where the user had it on this output,
    /// or where the settings say.
    fn place_scratchpad(&mut self, root: WindowId) {
        let Some(key) = self.scratchpad_key(root) else {
            return;
        };
        let settings = self.settings.scratchpads.get(&key.0);
        let known = self.scratchpad_places.get(&key).copied();
        let known = known.or_else(|| settings?.spot);
        let window = self.window_mut(root);
        window.spot = known.or(window.spot);
        window.first_spot = window.spot;
    }

    /// The name of the scratchpad of a window, and the output that shows it.
    fn scratchpad_key(&self, root: WindowId) -> Option<(String, OutputIdentity)> {
        let window = &self.windows[&root];
        let output = self.output(self.workspaces[&window.at].output?)?;
        Some((window.scratchpad.clone()?, output.identity.clone()))
    }

    /// Remembers where the user put the windows of open scratchpads. During a drag
    /// this waits, because every movement would count as a change.
    pub(super) fn remember_scratchpads(&mut self) {
        if self.drag.is_some() {
            return;
        }
        let open = self
            .scratchpads
            .values()
            .filter_map(|scratchpad| match scratchpad {
                Scratchpad::Filled {
                    window,
                    on: Some(_),
                } => Some(*window),
                _ => None,
            });
        let is_changed = |id: &WindowId| {
            let window = &self.windows[id];
            window.is_floating && window.spot != window.first_spot
        };
        let changed: Vec<_> = open.filter(is_changed).collect();
        for id in changed {
            let spot = self.windows[&id].spot;
            if let Some((key, spot)) = self.scratchpad_key(id).zip(spot) {
                self.scratchpad_places.insert(key, spot);
            }
            self.window_mut(id).first_spot = spot;
        }
    }

    /// Hides the scratchpad that had the focus `before`, when it is one that
    /// does not stay without it.
    pub(super) fn hide_scratchpad_without_focus(
        &mut self,
        before: Option<WindowId>,
        changes: &mut Changes,
    ) {
        let Some(id) = before.filter(|id| self.windows.contains_key(id)) else {
            return;
        };
        let root = self.root(id);
        let settings = self.windows[&root]
            .scratchpad
            .as_ref()
            .and_then(|name| self.settings.scratchpads.get(name));
        let has_focus = self
            .focused_window()
            .is_some_and(|focused| self.root(focused) == root);
        if settings.is_some_and(|settings| settings.hides_without_focus)
            && !has_focus
            && self.scratchpad_at(root).is_some()
        {
            self.stow(root, changes);
        }
    }

    /// Hides the scratchpad that a window is in.
    fn stow(&mut self, root: WindowId, changes: &mut Changes) {
        let heir = self.heir(&self.family(&[root]));
        self.touch(self.windows[&root].at, changes);
        self.set_scratchpad_at(root, None);
        self.bring(root, self.presenter(root), changes);
        if let Some(heir) = heir {
            self.select(heir, changes);
        }
        changes.windows = true;
    }

    fn set_scratchpad_at(&mut self, root: WindowId, place: Option<WorkspaceId>) {
        let name = self.windows[&root].scratchpad.as_ref();
        let scratchpad = name.and_then(|name| self.scratchpads.get_mut(name));
        if let Some(Scratchpad::Filled { on, .. }) = scratchpad {
            *on = place;
        }
    }

    /// Notes that the window of an open scratchpad was sent elsewhere.
    pub(super) fn move_scratchpad(
        &mut self,
        root: WindowId,
        to: WorkspaceId,
        changes: &mut Changes,
    ) {
        let is_open = self.windows[&root].scratchpad.is_some() && !self.is_stowed(root);
        if is_open && self.scratchpad_at(root) != Some(to) {
            self.set_scratchpad_at(root, Some(to));
            changes.windows = true;
        }
    }

    /// Hides the scratchpads that were open on a workspace that is gone. Pinned
    /// ones are open on the `next` one of its output from now on.
    pub(super) fn leave_with_scratchpads(&mut self, id: WorkspaceId, next: Option<WorkspaceId>) {
        for scratchpad in self.scratchpads.values_mut() {
            if let Scratchpad::Filled { window, on } = scratchpad
                && *on == Some(id)
            {
                let pin = &self.windows[window].pin;
                let is_pinned = matches!(pin, Some(Pin::Output | Pin::Everywhere));
                *on = next.filter(|_| is_pinned);
            }
        }
    }

    /// Puts a window and its dialogs into a scratchpad and hides it. It floats
    /// there unless somebody says otherwise.
    pub(super) fn put_in_scratchpad(
        &mut self,
        id: WindowId,
        name: String,
        changes: &mut Changes,
    ) -> Result<(), Refusal> {
        let root = self.root(id);
        if let Some(Scratchpad::Filled { window, .. }) = self.scratchpads.get(&name) {
            if *window != root {
                return Err(Refusal::ScratchpadTaken(name));
            }
            if !self.is_stowed(root) {
                self.stow(root, changes);
            }
            return Ok(());
        }
        self.unpin_from_scratchpad(root, changes);
        let before = self.window_mut(root).scratchpad.replace(name.clone());
        if let Some(before) = before {
            self.scratchpads.remove(&before);
        }
        let settings = self.settings.scratchpads.get(&name);
        let is_everywhere = settings.is_some_and(|settings| settings.is_everywhere);
        let on = Some(self.windows[&root].at);
        self.scratchpads
            .insert(name, Scratchpad::Filled { window: root, on });
        if is_everywhere && self.windows[&root].pin.is_none() {
            self.set_pin(root, Some(Pin::Output), changes);
            self.window_mut(root).was_unpinned = true;
        }
        let window = self.window_mut(root);
        if window.has_own_placement && !window.is_floating {
            window.has_own_placement = false;
            window.was_tiled = true;
        }
        self.stow(root, changes);
        self.follow_workspace(root);
        Ok(())
    }

    /// Takes the pin away that a window has only from its scratchpad.
    fn unpin_from_scratchpad(&mut self, root: WindowId, changes: &mut Changes) {
        if self.windows[&root].was_unpinned {
            self.set_pin(root, None, changes);
        }
    }

    /// Takes a window out of its scratchpad. It returns to its home, tiled or
    /// floating as before unless somebody changed that in between.
    pub(super) fn take_out(&mut self, id: WindowId, changes: &mut Changes) {
        let root = self.root(id);
        let Some(name) = self.windows[&root].scratchpad.clone() else {
            return;
        };
        let at = self.windows[&root].at;
        let heir = self.heir(&self.family(&[root]));
        self.unpin_from_scratchpad(root, changes);
        self.scratchpads.remove(&name);
        let window = self.window_mut(root);
        window.scratchpad = None;
        let was_tiled = std::mem::take(&mut window.was_tiled) && !window.has_own_placement;
        window.has_own_placement |= was_tiled;
        self.bring(root, self.presenter(root), changes);
        if was_tiled {
            self.set_floating(root, false);
        }
        self.follow_workspace(root);
        if let Some(heir) = heir.filter(|_| self.windows[&root].at != at) {
            self.select(heir, changes);
        }
        changes.windows = true;
        self.touch(self.windows[&root].at, changes);
    }

    /// Ends the start of a program, with its window or without one. The window
    /// opens in the center, unless somebody chose where it floats. With it comes
    /// whether it gets the focus when it is shown.
    pub(super) fn end_start(
        &mut self,
        name: String,
        ended: u64,
        window: Option<(WindowId, bool)>,
        changes: &mut Changes,
    ) -> Result<(), Refusal> {
        let (is_wanted, on) = match self.scratchpads.get(&name) {
            Some(Scratchpad::Starting {
                number,
                is_wanted,
                on,
            }) if *number == ended => (*is_wanted, *on),
            _ => return Err(Refusal::StartIsOver),
        };
        if window.is_some_and(|(window, _)| !self.windows.contains_key(&window)) {
            return Err(Refusal::NoSuchWindow);
        }
        self.scratchpads.remove(&name);
        changes.windows = true;
        if let Some((window, select)) = window {
            self.put_in_scratchpad(window, name, changes)?;
            let root = self.root(window);
            let window = self.window_mut(root);
            if window.spot == window.found_spot {
                let size = window.spot.and_then(|spot| spot.size);
                window.spot = size.map(Spot::centered);
            }
            if is_wanted {
                let is_there = self.workspaces.contains_key(&on);
                let on = if is_there {
                    on
                } else {
                    self.current_workspace()
                };
                self.open_scratchpad(root, on, changes);
                if select {
                    self.select(root, changes);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "scratchpads_tests.rs"]
mod tests;
