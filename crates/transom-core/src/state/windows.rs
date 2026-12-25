//! What happens to windows.

use std::{collections::BTreeSet, iter};

use super::{State, Window, workspaces::Target};
use crate::{
    floating::{FloatCommand, Grip, Spot, dragged, within_reach},
    geometry::{Axis, Direction, Point, Rect},
    id::{WindowId, WorkspaceId},
    input::{Changes, NewWindow, Origin, Refusal, Switch, WindowState},
    layout::{Group, Layout, Length, Target as Place, WindowCommand},
    permission::Allowed,
    snap::Lines,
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
        let (home, at) = match parent {
            Some(parent) => (self.windows[&parent].home, self.windows[&parent].at),
            None => {
                let target = self
                    .find(&new.workspace, &Allowed::All)
                    .unwrap_or_else(|_| Target::Existing(self.current_workspace()));
                let home = self.obtain(target, changes);
                (home, home)
            }
        };
        let id = self.ids.window();
        let window = Window {
            home,
            at,
            pin: None,
            scratchpad: None,
            app: new.app,
            placed_by: new.origin,
            limits: new.limits,
            parent,
            is_modal: new.is_modal,
            accepts_focus: new.accepts_focus,
            used: None,
            urgent: None,
            is_floating: new.floating.unwrap_or(false),
            spot: new.spot,
            part: None,
            is_maximized: new.is_maximized,
            is_fullscreen: new.is_fullscreen,
            is_minimized: false,
            size: None,
            natural: new.size,
            has_own_placement: new.floating.is_some(),
            was_tiled: false,
            was_unpinned: false,
            opened_fixed: new.limits.is_fixed(),
            pointer: new.pointer,
            found_spot: None,
            first_spot: new.spot,
            grips: Default::default(),
        };
        self.windows.insert(id, window);
        self.follow_workspace(id);
        self.workspace_mut(at).windows.insert(0, id);
        self.place_early(id, new.lengths);
        if new.select && new.accepts_focus {
            self.select(id, changes);
        }
        changes.new_window = Some(id);
        changes.windows = true;
        self.touch(at, changes);
    }

    pub(super) fn close_window(
        &mut self,
        id: WindowId,
        changes: &mut Changes,
    ) -> Result<(), Refusal> {
        if !self.windows.contains_key(&id) {
            return Err(Refusal::NoSuchWindow);
        }
        self.remember_place(id);
        let heir = self.heir(&[id].into());
        let window = self.windows.remove(&id).ok_or(Refusal::NoSuchWindow)?;
        self.forget_places(id, &[]);
        if let Some(name) = &window.scratchpad {
            self.scratchpads.remove(name);
        }
        let mut orphans = Vec::new();
        for (other, child) in &mut self.windows {
            if child.parent == Some(id) {
                child.parent = window.parent;
                child.has_own_placement |= window.parent.is_none();
                child.first_spot = child.spot;
                orphans.extend(window.parent.is_none().then_some(*other));
            }
        }
        for orphan in orphans {
            self.settle_down(orphan);
        }
        if let Some(heir) = heir {
            self.select(heir, changes);
        }
        changes.windows = true;
        self.touch(window.at, changes);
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
            self.touch(before.at, changes);
        }
        Ok(())
    }

    /// Makes a window belong to another one, and brings it there with
    /// everything that belongs to it.
    pub(super) fn set_parent(
        &mut self,
        id: WindowId,
        parent: Option<WindowId>,
        is_modal: bool,
        changes: &mut Changes,
    ) -> Result<(), Refusal> {
        let window = self.windows.get(&id).ok_or(Refusal::NoSuchWindow)?;
        let (source, before) = (window.at, window.parent);
        if (before, window.is_modal) == (parent, is_modal) {
            return Ok(());
        }
        if before == parent {
            return self.update(id, changes, |window| window.is_modal = is_modal);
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
        self.window_mut(id).pin = None;
        if let Some(name) = self.window_mut(id).scratchpad.take() {
            self.scratchpads.remove(&name);
        }
        self.settle_down(id);
        let family = self.family(&[id]);
        let window = self.window_mut(id);
        window.parent = parent;
        window.is_modal = is_modal;
        match parent {
            Some(parent) => {
                let origin = window.placed_by;
                let (home, target) = (self.windows[&parent].home, self.windows[&parent].at);
                self.relocate(&family, source, target, origin, changes);
                for member in family {
                    self.window_mut(member).home = home;
                }
                if !self.windows[&id].has_own_placement {
                    self.set_floating(id, true);
                }
            }
            None => window.has_own_placement = true,
        }
        changes.windows = true;
        self.touch(source, changes);
        Ok(())
    }

    pub(super) fn send_window(
        &mut self,
        id: WindowId,
        whole_group: bool,
        target: WorkspaceId,
        origin: Origin,
        changes: &mut Changes,
    ) {
        let source = self.windows[&id].at;
        if source == target {
            self.change_home(&self.family(&[id]), target, changes);
            return;
        }
        let mut groups = self.workspaces[&source].layout.groups().into_iter();
        let is_tiled = !self.windows[&id].is_floating;
        let group = groups.find(|group| whole_group && is_tiled && group.windows.contains(&id));
        let mut windows = group.map_or(vec![id], |group| group.windows);
        windows.retain(|window| self.windows[window].at == source);
        let family = self.family(&windows);
        let heir = self.heir(&family);
        self.relocate(&family, source, target, origin, changes);
        self.select(id, changes);
        if let Some(heir) = heir {
            self.select(heir, changes);
        }
    }

    /// Moves windows to another workspace. Groups that move as a whole stay
    /// together. A pinned window also keeps its place where it was, and a place
    /// that it already has at the target is replaced.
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
        let is_moved = |window: &WindowId| moved.contains(window);
        let is_leaving = |window: &WindowId| is_moved(window) && self.pin(*window).is_none();
        let left: Vec<_> = moved.iter().copied().filter(is_leaving).collect();

        let home = &self.workspaces[&source];
        let mut layout = home.layout.clone();
        let mut groups = Vec::new();
        for group in home.layout.groups() {
            let stays = |window: &WindowId| !is_moved(window);
            let is_guest = |window: &WindowId| self.windows[window].at != source;
            let staying: Vec<_> = group.windows.iter().copied().filter(stays).collect();
            let is_whole = staying.iter().all(is_guest);
            let count = if is_whole { 1 } else { usize::MAX };
            let leaving = group.windows.iter().filter(|window| is_moved(window));
            for window in leaving.take(count) {
                let mut group = layout.take(*window, is_whole);
                if let Some(group) = &mut group {
                    group.leave_out(&staying);
                }
                groups.extend(group);
            }
        }
        let list =
            |windows: &[WindowId]| -> Vec<_> { windows.iter().copied().filter(is_moved).collect() };
        let (windows, stack) = (list(&home.windows), list(&home.stack));

        for window in &left {
            self.forget_places(*window, &[]);
        }
        for window in moved {
            self.forget_place(*window, target);
        }
        let mut near = None;
        for group in groups {
            let last = group.windows.last().copied();
            self.insert_tiles(group, target, near);
            near = last;
        }
        let home = self.workspace_mut(target);
        home.windows.extend(&windows);
        home.stack.extend(stack);
        for id in &windows {
            let window = self.window_mut(*id);
            (window.at, window.placed_by) = (target, origin);
        }
        self.change_home(moved, target, changes);
        for id in windows {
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

    /// Whether a window floats when nobody chose anything for it.
    pub(super) fn floats_by_default(&self, id: WindowId, workspace: WorkspaceId) -> bool {
        let window = &self.windows[&id];
        window.parent.is_some()
            || window.scratchpad.is_some()
            || window.opened_fixed
            || self.workspaces[&workspace].is_floating
    }

    /// Whether a window floats when it is on some workspace.
    pub(super) fn floats_on(&self, id: WindowId, workspace: WorkspaceId) -> bool {
        let window = &self.windows[&id];
        match window.has_own_placement {
            true => window.is_floating,
            false => self.floats_by_default(id, workspace),
        }
    }

    pub(super) fn follow_workspace(&mut self, id: WindowId) {
        self.set_floating(id, self.floats_on(id, self.windows[&id].at));
    }

    /// Makes a window float or tiles it. It needs a place in the layout only
    /// when it is tiled for the first time.
    pub(super) fn set_floating(&mut self, id: WindowId, floating: bool) {
        self.window_mut(id).is_floating = floating;
        let home = self.windows[&id].at;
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
        let home = self.windows[&id].at;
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
            FloatCommand::Place(spot) => {
                let window = self.window_mut(id);
                (window.spot, window.part) = (Some(spot), None);
            }
            FloatCommand::Snap(part) if is_floating && !window.is_fullscreen => {
                let is_there = window.part == Some(part) && !window.is_maximized;
                let part = (!is_there).then_some(part);
                let window = self.window_mut(id);
                (window.part, window.is_maximized) = (part, false);
            }
            FloatCommand::Push(direction) if can_move => {
                let by = self.way_to_edge(id, area, direction);
                return self.float(id, FloatCommand::MoveBy(by), changes);
            }
            FloatCommand::StretchToEdge(direction) if can_move => {
                let by = self.way_to_edge(id, area, direction);
                let [x, y] = edge(direction);
                return self.float(id, FloatCommand::ResizeBy { x, y, by }, changes);
            }
            FloatCommand::MoveBy(by) if can_move => {
                let old = self.loosened(id, area);
                let at = Point {
                    x: old.left().saturating_add(by.x),
                    y: old.top().saturating_add(by.y),
                };
                self.move_floating(id, old, within_reach(at, old.size(), area), area);
            }
            FloatCommand::ResizeBy { x, y, by } if can_move => {
                let old = self.floating_rect(id, area);
                self.window_mut(id).part = None;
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
        let home = window.at;
        let is_on = match state {
            WindowState::Maximized => window.is_maximized,
            WindowState::Fullscreen => window.is_fullscreen,
            WindowState::Minimized => self.is_minimized(id),
        };
        let turn_on = switch.apply(is_on);
        if turn_on == is_on {
            return;
        }
        match state {
            WindowState::Maximized => self.window_mut(id).is_maximized = turn_on,
            WindowState::Fullscreen => self.window_mut(id).is_fullscreen = turn_on,
            WindowState::Minimized if turn_on => {
                let all = self.windows.keys().copied();
                let belongs = |other: &WindowId| self.ancestors(*other).any(|other| other == id);
                let heir = self.heir(&all.filter(belongs).collect());
                self.window_mut(id).is_minimized = true;
                if let Some(heir) = heir {
                    self.select(heir, changes);
                }
            }
            WindowState::Minimized => {
                let line: Vec<_> = self.ancestors(id).collect();
                for window in line {
                    self.window_mut(window).is_minimized = false;
                }
                self.select(id, changes);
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

    /// Takes a window out of its part of the space, and returns the rectangle
    /// with its earlier size and the same corner.
    fn loosened(&mut self, id: WindowId, area: Rect) -> Rect {
        let part = self.floating_rect(id, area);
        if self.window_mut(id).part.take().is_none() {
            return part;
        }
        let own = self.floating_rect(id, area);
        let there = Rect::new(part.left(), part.top(), own.width(), own.height());
        self.move_floating(id, own, there, area);
        there
    }

    /// How far it is from a window to the next edge on one side.
    fn way_to_edge(&self, id: WindowId, area: Rect, direction: Direction) -> Point {
        let others = self.attractors(self.windows[&id].at, id);
        let lines = self.lines(area, &others);
        let rect = self.floating_rect(id, area);
        let [x, y] = edge(direction);
        Point {
            x: lines.next(rect, Axis::Horizontal, x),
            y: lines.next(rect, Axis::Vertical, y),
        }
    }

    /// What attracts the edges of floating windows.
    pub(super) fn lines<'a>(&self, area: Rect, others: &'a [Rect]) -> Lines<'a> {
        let (area, gap) = self.settings.gaps.apply(area, 2);
        Lines { area, gap, others }
    }

    /// What the commands for tiles do with a floating window.
    pub(super) fn change_floating(
        &mut self,
        id: WindowId,
        command: WindowCommand,
        changes: &mut Changes,
    ) {
        let area = self.usable(self.windows[&id].at);
        let rect = self.floating_rect(id, area);
        let mut spot = self.windows[&id].spot.unwrap_or_default();
        let now = (Length::Pixels(rect.width()), Length::Pixels(rect.height()));
        if self.windows[&id].part.is_some() {
            spot = spot.moved_to(rect, area);
            spot.size = Some(now);
        }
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
            WindowCommand::Center => {
                let own = self.windows[&id].spot.unwrap_or_default();
                spot = Spot {
                    size: own.size,
                    ..Spot::default()
                };
            }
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

    pub(super) fn find_window(
        &self,
        window: Option<WindowId>,
        allowed: &Allowed<WorkspaceId>,
    ) -> Result<WindowId, Refusal> {
        let id = window
            .or(self.focused_window())
            .ok_or(Refusal::NothingFocused)?;
        let window = self.windows.get(&id).ok_or(Refusal::NoSuchWindow)?;
        if !allowed.contains(&window.at) {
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

/// The edge of a window on one side.
fn edge(direction: Direction) -> [Grip; 2] {
    match direction {
        Direction::Left => [Grip::Start, Grip::None],
        Direction::Right => [Grip::End, Grip::None],
        Direction::Up => [Grip::None, Grip::Start],
        Direction::Down => [Grip::None, Grip::End],
    }
}
