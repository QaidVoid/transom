//! Which window has the focus, and which one gets it next.

use std::{
    collections::{BTreeMap, BTreeSet},
    iter,
};

use super::{State, Window};
use crate::{
    floating::{FloatCommand, Raise},
    geometry::{Direction, nearest_center},
    id::{OutputId, WindowId, WorkspaceId},
    input::{Changes, Refusal, Switch, WindowRef, WindowState},
    layout::{Layout, LayoutCommand, Plan, Step},
};

impl State {
    /// The windows of a workspace that are not minimized, the one that was
    /// used last first.
    ///
    /// Whoever uses a window also uses the ones it belongs to, and a modal
    /// dialog is used in place of its parent. A window that does not accept the
    /// focus is only used that way, and otherwise comes last, so it never
    /// covers the window that has the focus.
    pub(super) fn by_use(&self, workspace: WorkspaceId) -> impl Iterator<Item = WindowId> {
        let modals = self.modals(workspace);
        let present = |accepts_focus| {
            let windows = self.workspaces[&workspace].windows.iter().rev().copied();
            windows.filter(move |id| {
                let window = &self.windows[id];
                let is_here = window.at == workspace && self.is_present(*id);
                window.accepts_focus == accepts_focus && is_here
            })
        };
        let used = present(true).flat_map(move |id| self.ancestors(top_modal(&modals, id)));
        let mut listed = BTreeSet::new();
        let windows = used.chain(present(false));
        windows.filter(move |id| listed.insert(*id))
    }

    /// Whether the window or one that it belongs to is minimized.
    pub(super) fn is_minimized(&self, id: WindowId) -> bool {
        self.ancestors(id).any(|id| self.windows[&id].is_minimized)
    }

    /// Whether neither the window nor one that it belongs to is minimized or in
    /// a hidden scratchpad.
    pub(super) fn is_present(&self, id: WindowId) -> bool {
        !self.is_minimized(id) && !self.is_stowed(id)
    }

    /// The modal dialog that a window waits for, or the window itself.
    pub(super) fn waits_for(&self, id: WindowId) -> WindowId {
        top_modal(&self.modals(self.windows[&id].at), id)
    }

    /// The modal dialog that was used last for each window that has one.
    fn modals(&self, workspace: WorkspaceId) -> BTreeMap<WindowId, WindowId> {
        let modal = |id: &WindowId| {
            let window = &self.windows[id];
            let is_here = window.at == workspace && self.is_present(*id);
            let is_modal = window.is_modal && window.accepts_focus && is_here;
            Some((window.parent.filter(|_| is_modal)?, *id))
        };
        let windows = self.workspaces[&workspace].windows.iter();
        windows.filter_map(modal).collect()
    }

    /// Makes a window the selected one of its workspace, or the modal dialog
    /// that it waits for. The dialog may have been selected before through its
    /// parent, and is from now on also the one that was used last.
    pub(super) fn select(&mut self, id: WindowId, changes: &mut Changes) {
        let home = self.windows[&id].at;
        let id = self.waits_for(id);
        let mut line: Vec<_> = self.ancestors(id).collect();
        line.reverse();
        let workspace = self.workspace_mut(home);
        if !workspace.windows.ends_with(&line) {
            workspace.windows.retain(|window| !line.contains(window));
            workspace.windows.extend(line);
            changes.windows = true;
        }
        if self.settings.floating.raise == Raise::OnFocus {
            self.float(id, FloatCommand::Raise, changes);
        }
    }

    /// The window that is one step away from the selected one and accepts the
    /// focus.
    pub(super) fn step(&self, id: WorkspaceId, step: Step) -> Option<WindowId> {
        let from = self.selected_window(id)?;
        let mut plan = Plan::default();
        self.arrange_tiles(id, &mut plan);
        if !self.windows[&from].is_floating {
            let layout = &self.workspaces[&id].layout;
            let next = |from: &WindowId| layout.neighbor(&plan, *from, step);
            let mut line = iter::successors(next(&from), next).take(plan.placements.len());
            let next = line.find(|next| self.windows[next].accepts_focus);
            return next.filter(|next| *next != from);
        }
        let tiles = plan.placements.len();
        self.arrange_floating(id, &mut plan);
        let rect = plan.placement(from)?.rect;
        let floating = plan.placements[tiles..].iter();
        let mut floating = floating
            .filter(|placement| placement.is_visible && placement.window != from)
            .filter(|placement| self.windows[&placement.window].accepts_focus)
            .map(|placement| (placement.window, placement.rect));
        match step {
            Step::Toward(direction) => nearest_center(rect, direction, floating),
            Step::First => floating.next().map(|(window, _)| window),
            Step::Last => floating.next_back().map(|(window, _)| window),
        }
    }

    /// Shows a window wherever it is and gives it the focus.
    pub(super) fn focus(&mut self, id: WindowId, changes: &mut Changes) {
        self.set_state(id, WindowState::Minimized, Switch::Off, changes);
        if self.is_stowed(id) {
            self.open_scratchpad(id, self.current_workspace(), changes);
            self.select(self.root(id), changes);
        }
        if self.windows[&id].accepts_focus {
            self.select(id, changes);
        }
        self.show(self.windows[&id].at, changes);
    }

    pub(super) fn find_used(&self, reference: WindowRef) -> Result<WindowId, Refusal> {
        let focused = self.focused_window();
        let others = self.windows().filter(|(id, _)| Some(*id) != focused);
        let latest = |moment: fn(&Window) -> Option<u64>| {
            let moments = others.filter_map(|(id, window)| Some((moment(window)?, id)));
            moments.max().map(|(_, id)| id)
        };
        let found = match reference {
            WindowRef::Id(id) => Some(id),
            WindowRef::Last => latest(|window| window.used),
            WindowRef::Urgent => latest(|window| window.urgent),
        };
        found.ok_or(Refusal::NoSuchWindow)
    }

    /// Remembers that a window wants attention, unless it has it.
    pub(super) fn make_urgent(
        &mut self,
        id: WindowId,
        changes: &mut Changes,
    ) -> Result<(), Refusal> {
        let window = self.windows.get(&id).ok_or(Refusal::NoSuchWindow)?;
        if window.urgent.is_none() && self.focused_window() != Some(id) {
            self.moments += 1;
            self.window_mut(id).urgent = Some(self.moments);
            changes.windows = true;
        }
        Ok(())
    }

    /// Follows the pointer. A click picks the output, and a pointer that only
    /// passes never moves the view below it. A click on a window that a scratch
    /// workspace covers hides that workspace.
    pub(super) fn point_at(
        &mut self,
        output: OutputId,
        window: Option<WindowId>,
        is_pressed: bool,
        changes: &mut Changes,
    ) -> Result<(), Refusal> {
        let shown = self.outputs.get(&output).ok_or(Refusal::NoSuchOutput)?;
        let (shown, above) = (shown.shown(), shown.above());
        if !is_pressed && !self.settings.focus_follows_pointer {
            return Ok(());
        }
        self.active = Some(output);
        if is_pressed {
            self.chosen = Some(output);
        }
        let at = window.and_then(|window| Some(self.windows.get(&window)?.at));
        let picks_covered = is_pressed && above.is_some() && at == shown;
        let front = above.filter(|_| !picks_covered).or(shown);
        let is_here = |id: &WindowId| {
            self.windows.get(id).is_some_and(|window| {
                Some(window.at) == front && window.accepts_focus && self.is_present(*id)
            })
        };
        let window = window.filter(is_here);
        if picks_covered && window.is_some() {
            self.uncover(output, changes);
        }
        let is_raised = is_pressed && self.settings.floating.raise != Raise::Never;
        if let Some(window) = window.filter(|_| is_raised) {
            self.float(window, FloatCommand::Raise, changes);
        }
        let Some(window) = window.filter(|id| self.focused_window() != Some(*id)) else {
            return Ok(());
        };
        self.select(window, changes);
        let home = self.windows[&window].at;
        if let Some(tile) = self.last_tile(home).filter(|_| !is_pressed) {
            self.command(home, LayoutCommand::Use(tile), changes);
        }
        Ok(())
    }

    /// Keeps which output was picked last. Without it, this is the active one.
    pub(super) fn choose_output(&mut self, is_picked: bool) {
        let is_there = |id: &OutputId| self.outputs.contains_key(id);
        if is_picked || !self.chosen.as_ref().is_some_and(is_there) {
            self.chosen = self.active;
        }
    }

    /// Keeps when each window had the focus.
    pub(super) fn note_focus(&mut self, before: Option<WindowId>, changes: &mut Changes) {
        let focused = self.focused_window();
        let Some(id) = focused.filter(|_| focused != before) else {
            return;
        };
        self.moments += 1;
        let moment = self.moments;
        let window = self.window_mut(id);
        window.used = Some(moment);
        if window.urgent.take().is_some() {
            changes.windows = true;
        }
    }

    /// The window that gets the focus when some go away and the selected one
    /// is among them. A dialog leaves it to its parent. A tile leaves it to the
    /// one used last among those next to it: first in its own group, then
    /// beside it. Their dialogs count as part of them.
    pub(super) fn heir(&self, leaving: &BTreeSet<WindowId>) -> Option<WindowId> {
        let home = self.windows[leaving.first()?].at;
        let selected = self.selected_window(home)?;
        if !leaving.contains(&selected) {
            return None;
        }
        let mut parents = self.ancestors(selected).skip(1);
        let is_heir = |id: &WindowId| !leaving.contains(id) && self.windows[id].accepts_focus;
        if let Some(parent) = parents.find(is_heir) {
            return Some(parent);
        }
        let tile = self.last_tile(home).filter(|id| leaving.contains(id))?;
        let layout = &self.workspaces[&home].layout;
        let groups = layout.groups().into_iter();
        let own = groups.filter(|group| group.windows.contains(&tile));
        let own: Vec<_> = own.flat_map(|group| group.windows).collect();
        let last_of = |windows: &[WindowId]| {
            let accepts = |id: &WindowId| self.windows[id].accepts_focus;
            let belongs = |id: &WindowId| {
                let mut line = self.ancestors(*id).take_while(|id| !leaving.contains(id));
                line.any(|id| windows.contains(&id))
            };
            self.by_use(home).find(|id| accepts(id) && belongs(id))
        };
        last_of(&own).or_else(|| {
            let mut plan = Plan::default();
            self.arrange_tiles(home, &mut plan);
            let directions = [
                Direction::Left,
                Direction::Right,
                Direction::Up,
                Direction::Down,
            ];
            let beside = |direction| layout.neighbor(&plan, tile, Step::Toward(direction));
            let beside: Vec<_> = directions.into_iter().filter_map(beside).collect();
            last_of(&beside)
        })
    }
}

/// Follows the modal dialogs of a window to the last one.
fn top_modal(modals: &BTreeMap<WindowId, WindowId>, id: WindowId) -> WindowId {
    let next = |id: &WindowId| modals.get(id).copied();
    iter::successors(Some(id), next).last().unwrap_or(id)
}

#[cfg(test)]
#[path = "focus_tests.rs"]
mod tests;
