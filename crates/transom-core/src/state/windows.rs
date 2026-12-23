//! What happens to windows.

use std::{collections::BTreeSet, iter};

use super::{State, Window, workspaces::Target};
use crate::{
    floating::{FloatCommand, dragged, within_reach},
    geometry::{Direction, Point, Rect, nearest_center},
    id::{WindowId, WorkspaceId},
    input::{Changes, NewWindow, Origin, Refusal, Switch, WindowState},
    layout::{Group, Layout, Length, Plan, Step, Target as Place, WindowCommand},
    permission::Allowed,
};

/// How far a floating window moves in one step.
const STEP: i32 = 50;

/// How many windows can belong to each other in one line.
const MAX_NESTING: usize = 32;

impl State {
    /// The window, its parent, the parent of that and so on.
    pub(super) fn ancestors(&self, id: WindowId) -> impl Iterator<Item = WindowId> {
        iter::successors(Some(id), |id| self.windows[id].parent)
    }

    /// The windows, everything they belong to, and everything that belongs to
    /// any of these.
    pub(super) fn family(&self, windows: &[WindowId]) -> BTreeSet<WindowId> {
        let root = |id: WindowId| self.ancestors(id).last();
        let roots: BTreeSet<_> = windows.iter().map(|id| root(*id)).collect();
        let all = self.windows.keys().copied();
        all.filter(|id| roots.contains(&root(*id))).collect()
    }

    pub(super) fn open_window(&mut self, new: NewWindow, changes: &mut Changes) {
        let parent = new.parent.filter(|parent| {
            self.windows.contains_key(parent) && self.ancestors(*parent).count() < MAX_NESTING
        });
        let home = match parent {
            Some(parent) => self.windows[&parent].home,
            None => {
                let target = self
                    .find(&new.workspace, &Allowed::All)
                    .unwrap_or_else(|_| Target::Existing(self.current_workspace()));
                self.obtain(target, changes)
            }
        };
        let id = self.ids.window();
        let window = Window {
            home,
            placed_by: new.origin,
            limits: new.limits,
            parent,
            is_floating: false,
            spot: new.spot,
            is_maximized: new.is_maximized,
            is_fullscreen: new.is_fullscreen,
            is_minimized: false,
            size: None,
            natural: new.size,
            has_own_placement: new.floating.is_some(),
            grips: Default::default(),
        };
        self.windows.insert(id, window);
        self.set_floating(id, new.floating.unwrap_or(self.floats_by_default(id)));
        self.workspace_mut(home).windows.insert(0, id);
        if new.select {
            self.select(id);
        }
        changes.new_window = Some(id);
        changes.windows = true;
        self.touch(home, changes);
    }

    pub(super) fn close_window(
        &mut self,
        id: WindowId,
        changes: &mut Changes,
    ) -> Result<(), Refusal> {
        let window = self.windows.remove(&id).ok_or(Refusal::NoSuchWindow)?;
        let home = self.workspace_mut(window.home);
        home.windows.retain(|other| *other != id);
        home.stack.retain(|other| *other != id);
        home.layout.take(id, false);
        for child in self.windows.values_mut() {
            if child.parent == Some(id) {
                child.parent = window.parent;
                child.has_own_placement |= window.parent.is_none();
            }
        }
        changes.windows = true;
        self.touch(window.home, changes);
        Ok(())
    }

    pub(super) fn update(
        &mut self,
        id: WindowId,
        changes: &mut Changes,
        change: impl FnOnce(&mut Window),
    ) -> Result<(), Refusal> {
        let window = self.windows.get_mut(&id).ok_or(Refusal::NoSuchWindow)?;
        let before = window.clone();
        change(window);
        if *window != before {
            changes.windows = true;
            self.touch(before.home, changes);
        }
        Ok(())
    }

    /// Makes a window belong to another one, and brings it there with
    /// everything that belongs to it.
    pub(super) fn set_parent(
        &mut self,
        id: WindowId,
        parent: Option<WindowId>,
        changes: &mut Changes,
    ) -> Result<(), Refusal> {
        let window = self.windows.get(&id).ok_or(Refusal::NoSuchWindow)?;
        let (home, before) = (window.home, window.parent);
        if before == parent {
            return Ok(());
        }
        if let Some(parent) = parent {
            if !self.windows.contains_key(&parent) {
                return Err(Refusal::NoSuchWindow);
            }
            if self.ancestors(parent).any(|ancestor| ancestor == id) {
                return Err(Refusal::OwnParent);
            }
            let all = self.windows.keys();
            let depth = |other: &WindowId| self.ancestors(*other).position(|other| other == id);
            let below = all.filter_map(depth).max().unwrap_or(0) + 1;
            if self.ancestors(parent).count() + below > MAX_NESTING {
                return Err(Refusal::NestedTooDeep);
            }
        }

        self.window_mut(id).parent = None;
        let family = self.family(&[id]);
        let window = self.window_mut(id);
        window.parent = parent;
        match parent {
            Some(parent) => {
                let origin = window.placed_by;
                let target = self.windows[&parent].home;
                self.relocate(&family, home, target, origin, changes);
                if !self.windows[&id].has_own_placement {
                    self.set_floating(id, true);
                }
                self.use_parents(&family, target);
            }
            None => window.has_own_placement = true,
        }
        changes.windows = true;
        self.touch(home, changes);
        Ok(())
    }

    /// Makes a window the selected one of its workspace. The ones it belongs
    /// to come right after it.
    pub(super) fn select(&mut self, id: WindowId) {
        let mut line: Vec<_> = self.ancestors(id).collect();
        line.reverse();
        let home = self.windows[&id].home;
        let workspace = self.workspace_mut(home);
        workspace.windows.retain(|window| !line.contains(window));
        workspace.windows.extend(line);
    }

    /// Restores that whoever used a window also used the ones it belongs to.
    fn use_parents(&mut self, windows: &BTreeSet<WindowId>, home: WorkspaceId) {
        let order = self.workspaces[&home].windows.clone();
        for id in order.iter().filter(|id| windows.contains(id)) {
            let mut line: Vec<_> = self.ancestors(*id).skip(1).collect();
            line.reverse();
            let used = &mut self.workspace_mut(home).windows;
            let place = |used: &[WindowId], id| used.iter().position(|other| *other == id);
            line.retain(|parent| place(used, *parent) < place(used, *id));
            used.retain(|window| !line.contains(window));
            let at = place(used, *id).unwrap_or(used.len());
            used.splice(at..at, line);
        }
    }

    pub(super) fn send_window(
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
        let mut groups = self.workspaces[&source].layout.groups().into_iter();
        let is_tiled = !self.windows[&id].is_floating;
        let group = groups.find(|group| whole_group && is_tiled && group.windows.contains(&id));
        let windows = group.map_or(vec![id], |group| group.windows);
        self.relocate(&self.family(&windows), source, target, origin, changes);
        self.select(id);
    }

    /// Moves windows to another workspace. Groups that move as a whole stay
    /// together.
    pub(super) fn relocate(
        &mut self,
        moved: &BTreeSet<WindowId>,
        source: WorkspaceId,
        target: WorkspaceId,
        origin: Origin,
        changes: &mut Changes,
    ) {
        if source == target {
            return;
        }
        let home = self.workspace_mut(source);
        let mut groups = Vec::new();
        for group in home.layout.groups() {
            let is_whole = group.windows.iter().all(|window| moved.contains(window));
            let leaving = group.windows.iter().filter(|window| moved.contains(window));
            let count = if is_whole { 1 } else { usize::MAX };
            for window in leaving.take(count) {
                groups.extend(home.layout.take(*window, is_whole));
            }
        }
        let split = |windows: &mut Vec<WindowId>| -> Vec<_> {
            let is_moved = |window: &WindowId| moved.contains(window);
            let (moved, left) = std::mem::take(windows).into_iter().partition(is_moved);
            *windows = left;
            moved
        };
        let (windows, stack) = (split(&mut home.windows), split(&mut home.stack));

        let mut near = None;
        for group in groups {
            let last = group.windows.last().copied();
            self.insert_tiles(group, target, near);
            near = last;
        }
        let home = self.workspace_mut(target);
        home.windows.extend(&windows);
        home.stack.extend(stack);
        for id in windows {
            let window = self.window_mut(id);
            (window.home, window.placed_by) = (target, origin);
            self.follow_workspace(id);
        }
        changes.windows = true;
        self.touch(source, changes);
        self.touch(target, changes);
    }

    /// Gives windows a place in the layout, next to one of them or else to
    /// the tiled one that was used last.
    pub(super) fn insert_tiles(
        &mut self,
        group: Group,
        target: WorkspaceId,
        near: Option<WindowId>,
    ) {
        let scene = self.scene(target);
        let last = self
            .by_use(target)
            .find(|id| !self.windows[id].is_floating && !group.windows.contains(id));
        let near = Place::Default(near.or(last));
        let layout = &mut self.workspace_mut(target).layout;
        layout.insert(group, near, &scene.arrangement());
    }

    /// The windows of a workspace that are not minimized, the one that was
    /// used last first.
    pub(super) fn by_use(&self, id: WorkspaceId) -> impl Iterator<Item = WindowId> {
        let windows = self.workspaces[&id].windows.iter().rev();
        windows.copied().filter(|id| self.is_present(*id))
    }

    /// Whether neither the window nor one that it belongs to is minimized.
    pub(super) fn is_present(&self, id: WindowId) -> bool {
        self.ancestors(id).all(|id| !self.windows[&id].is_minimized)
    }

    /// Whether a window floats when nobody chose anything for it.
    pub(super) fn floats_by_default(&self, id: WindowId) -> bool {
        let window = &self.windows[&id];
        window.parent.is_some()
            || window.limits.is_fixed()
            || self.workspaces[&window.home].is_floating
    }

    pub(super) fn follow_workspace(&mut self, id: WindowId) {
        if !self.windows[&id].has_own_placement {
            self.set_floating(id, self.floats_by_default(id));
        }
    }

    /// Makes a window float or tiles it. It needs a place in the layout only
    /// when it is tiled for the first time.
    pub(super) fn set_floating(&mut self, id: WindowId, floating: bool) {
        self.window_mut(id).is_floating = floating;
        let home = self.windows[&id].home;
        let workspace = self.workspace_mut(home);
        let is_stacked = workspace.stack.contains(&id);
        if floating && !is_stacked {
            workspace.stack.push(id);
        } else if !floating {
            workspace.stack.retain(|window| *window != id);
            let groups = workspace.layout.groups();
            if !groups.iter().any(|group| group.windows.contains(&id)) {
                self.insert_tiles(id.into(), home, None);
            }
        }
    }

    pub(super) fn float(&mut self, id: WindowId, command: FloatCommand, changes: &mut Changes) {
        let is_floating = self.windows[&id].is_floating;
        let home = self.windows[&id].home;
        let area = self.usable(home);
        let window = self.windows[&id].clone();
        let is_free = !window.is_maximized && !window.is_fullscreen;
        let can_move = is_floating && is_free && !area.is_empty();
        let stack_before = self.workspaces[&home].stack.clone();
        match command {
            FloatCommand::Set(switch) => {
                self.window_mut(id).has_own_placement = true;
                self.set_floating(id, switch.apply(is_floating));
            }
            FloatCommand::Place(spot) => self.window_mut(id).spot = Some(spot),
            FloatCommand::MoveBy(by) if can_move => {
                let old = self.floating_rect(id, area);
                let at = Point {
                    x: old.left().saturating_add(by.x),
                    y: old.top().saturating_add(by.y),
                };
                self.move_floating(id, old, within_reach(at, old.size(), area), area);
            }
            FloatCommand::ResizeBy { x, y, by } if can_move => {
                let old = self.floating_rect(id, area);
                let new = dragged(old, [x, y], by, self.windows[&id].limits);
                self.window_mut(id).grips = [x, y];
                self.move_floating(id, old, new, area);
            }
            FloatCommand::Raise | FloatCommand::Lower if is_floating => {
                let order = self.stacked(home);
                let mut line: Vec<_> = self.ancestors(id).collect();
                line.reverse();
                line.retain(|window| self.windows[window].is_floating);
                let stack = &mut self.workspace_mut(home).stack;
                stack.retain(|window| !line.contains(window));
                let place = if command == FloatCommand::Raise {
                    stack.len()
                } else {
                    0
                };
                stack.splice(place..place, line);
                if self.stacked(home) == order {
                    self.workspace_mut(home).stack.clone_from(&stack_before);
                }
            }
            _ => {}
        }
        if self.windows[&id] == window && self.workspaces[&home].stack == stack_before {
            return;
        }
        changes.windows = true;
        self.touch(home, changes);
    }

    pub(super) fn set_state(
        &mut self,
        id: WindowId,
        state: WindowState,
        switch: Switch,
        changes: &mut Changes,
    ) {
        let window = &self.windows[&id];
        let home = window.home;
        let is_on = match state {
            WindowState::Maximized => window.is_maximized,
            WindowState::Fullscreen => window.is_fullscreen,
            WindowState::Minimized => !self.is_present(id),
        };
        let turn_on = switch.apply(is_on);
        if turn_on == is_on {
            return;
        }
        match state {
            WindowState::Maximized => self.window_mut(id).is_maximized = turn_on,
            WindowState::Fullscreen => self.window_mut(id).is_fullscreen = turn_on,
            WindowState::Minimized if turn_on => self.window_mut(id).is_minimized = true,
            WindowState::Minimized => {
                let line: Vec<_> = self.ancestors(id).collect();
                for window in line {
                    self.window_mut(window).is_minimized = false;
                }
                self.select(id);
            }
        }
        changes.windows = true;
        self.touch(home, changes);
    }

    pub(super) fn move_floating(&mut self, id: WindowId, old: Rect, new: Rect, area: Rect) {
        if old == new {
            return;
        }
        let window = self.window_mut(id);
        let mut spot = window.spot.unwrap_or_default().moved_to(new, area);
        if old.size() != new.size() {
            spot.size = Some((Length::Pixels(new.width()), Length::Pixels(new.height())));
        }
        window.spot = Some(spot);
    }

    /// What the commands for tiles do with a floating window.
    pub(super) fn change_floating(
        &mut self,
        id: WindowId,
        command: WindowCommand,
        changes: &mut Changes,
    ) {
        let area = self.usable(self.windows[&id].home);
        let rect = self.floating_rect(id, area);
        let mut spot = self.windows[&id].spot.unwrap_or_default();
        let now = (Length::Pixels(rect.width()), Length::Pixels(rect.height()));
        let (width, height) = spot.size.unwrap_or(now);
        match command {
            WindowCommand::Width(change) => {
                let width = change.apply(Some(width), rect.width(), area.width(), 0);
                spot.size = Some((width, height));
            }
            WindowCommand::Height(change) => {
                let height = change.apply(Some(height), rect.height(), area.height(), 0);
                spot.size = Some((width, height));
            }
            WindowCommand::Center => (spot.x, spot.y) = Default::default(),
            WindowCommand::Move { direction, .. } => {
                let (x, y) = match direction {
                    Direction::Left => (-STEP, 0),
                    Direction::Right => (STEP, 0),
                    Direction::Up => (0, -STEP),
                    Direction::Down => (0, STEP),
                };
                return self.float(id, FloatCommand::MoveBy(Point { x, y }), changes);
            }
            _ => return,
        }
        self.float(id, FloatCommand::Place(spot), changes);
    }

    pub(super) fn step(&mut self, id: WorkspaceId, step: Step) {
        let Some(from) = self.selected_window(id) else {
            return;
        };
        let mut plan = Plan::default();
        let next = if self.windows[&from].is_floating {
            self.arrange_tiles(id, &mut plan);
            let tiles = plan.placements.len();
            self.arrange_floating(id, &mut plan);
            let from = plan.placement(from).map(|placement| placement.rect);
            let floating = plan.placements[tiles..].iter();
            let mut floating = floating
                .filter(|placement| placement.is_visible)
                .map(|placement| (placement.window, placement.rect));
            match step {
                Step::Toward(direction) => {
                    from.and_then(|from| nearest_center(from, direction, floating))
                }
                Step::First => floating.next().map(|(window, _)| window),
                Step::Last => floating.next_back().map(|(window, _)| window),
            }
        } else {
            self.arrange_tiles(id, &mut plan);
            self.workspaces[&id].layout.neighbor(&plan, from, step)
        };
        if let Some(next) = next.filter(|next| *next != from) {
            self.select(next);
        }
    }

    pub(super) fn find_window(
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

    pub(super) fn window_mut(&mut self, id: WindowId) -> &mut Window {
        self.windows
            .get_mut(&id)
            .expect("the window is open while something refers to it")
    }
}
