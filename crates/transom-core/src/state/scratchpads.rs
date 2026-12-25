//! Scratchpads, which keep a window one key away.
//!
//! The window of a scratchpad keeps its home. Opening the scratchpad brings it
//! to a workspace, and taking it out of the scratchpad lets it return.

use super::State;
use crate::{
    floating::Spot,
    id::{WindowId, WorkspaceId},
    input::{Changes, Refusal, Start, Switch},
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
                    }
                    (true, false) => self.stow(window, changes),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// Shows the scratchpad that a window is in, and selects the window.
    pub(super) fn open_scratchpad(&mut self, id: WindowId, on: WorkspaceId, changes: &mut Changes) {
        let root = self.root(id);
        self.set_scratchpad_at(root, Some(on));
        self.bring(root, on, changes);
        self.select(root, changes);
        changes.windows = true;
        self.touch(on, changes);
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

    /// Hides the scratchpads that were open on a workspace that is gone.
    pub(super) fn close_scratchpads(&mut self, id: WorkspaceId) {
        for scratchpad in self.scratchpads.values_mut() {
            if let Scratchpad::Filled { on, .. } = scratchpad {
                *on = on.filter(|on| *on != id);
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
        let before = self.window_mut(root).scratchpad.replace(name.clone());
        if let Some(before) = before {
            self.scratchpads.remove(&before);
        }
        let on = Some(self.windows[&root].at);
        self.scratchpads
            .insert(name, Scratchpad::Filled { window: root, on });
        let window = self.window_mut(root);
        if window.has_own_placement && !window.is_floating {
            window.has_own_placement = false;
            window.was_tiled = true;
        }
        self.stow(root, changes);
        self.follow_workspace(root);
        Ok(())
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
    /// opens in the center, unless somebody chose where it floats.
    pub(super) fn end_start(
        &mut self,
        name: String,
        ended: u64,
        window: Option<WindowId>,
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
        if window.is_some_and(|window| !self.windows.contains_key(&window)) {
            return Err(Refusal::NoSuchWindow);
        }
        self.scratchpads.remove(&name);
        changes.windows = true;
        if let Some(window) = window {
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
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "scratchpads_tests.rs"]
mod tests;
