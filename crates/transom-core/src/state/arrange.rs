//! Where the windows of a workspace go.

use std::collections::BTreeSet;

use super::{State, Window};
use crate::{
    floating::{
        FloatCommand, FloatingPlace, Limits, Spot, beside, free_place, in_order, inside, sized,
        within_reach,
    },
    geometry::{Point, Rect, Size},
    id::{WindowId, WorkspaceId},
    input::{Changes, OutputIdentity},
    layout::{Arrangement, Layout, LayoutCommand, Length, Placement, Plan, WindowInfo},
    snap::Part,
};

/// What a layout is told about its workspace.
pub(super) struct Scene {
    pub(super) area: Rect,
    gap: i32,
    windows: Vec<WindowInfo>,
    focused: Option<WindowId>,
}

impl Scene {
    pub(super) fn arrangement(&self) -> Arrangement<'_> {
        Arrangement {
            area: self.area,
            gap: self.gap,
            windows: &self.windows,
            focused: self.focused,
        }
    }
}

impl State {
    /// Writes where the windows of a workspace go. This works for every
    /// workspace, also for one that is not shown. One without an output has
    /// no space for them.
    pub fn arrange(&self, id: WorkspaceId, plan: &mut Plan) {
        plan.clear();
        if self.workspaces.contains_key(&id) {
            self.arrange_tiles(id, plan);
            let hidden = plan.placements.iter().filter(|tile| !tile.is_visible);
            let hidden: BTreeSet<_> = hidden.map(|tile| tile.window).collect();
            self.maximize_tile(id, plan);
            self.arrange_floating(id, plan);
            self.make_fullscreen(id, &hidden, plan);
        }
    }

    /// The space that a window covers with the size its program gave it. This
    /// may be less or more than what it should fill.
    pub fn covered(&self, placement: &Placement, size: Size) -> Rect {
        let window = self.windows.get(&placement.window);
        let floating = window.filter(|window| window.is_floating);
        let grips = floating.map_or_else(Default::default, |window| window.grips);
        sized(placement.rect, size, grips)
    }

    pub(super) fn arrange_tiles(&self, id: WorkspaceId, plan: &mut Plan) {
        let scene = self.scene(id);
        let layout = &self.workspaces[&id].layout;
        layout.arrange(&scene.arrangement(), plan);
    }

    /// Puts the tile that was used last above the others when it is maximized.
    fn maximize_tile(&self, id: WorkspaceId, plan: &mut Plan) {
        let last = self.last_tile(id);
        let maximized = last.filter(|window| self.windows[window].is_maximized);
        let area = self.usable(id);
        if let Some(window) = maximized.filter(|_| !area.is_empty()) {
            plan.hide_and_remove(window);
            plan.placements.push(Placement {
                window,
                rect: area,
                is_visible: true,
            });
        }
    }

    /// Adds the floating windows above the tiles. A dialog can be seen only
    /// when its parent can, or when there is no space for the parent.
    pub(super) fn arrange_floating(&self, id: WorkspaceId, plan: &mut Plan) {
        let area = self.usable(id);
        if area.is_empty() {
            return;
        }
        for window in self.stacked(id) {
            let parent = self.windows[&window].parent;
            let is_visible = parent.is_none_or(|parent| {
                let placement = plan.placement(parent);
                placement.is_none_or(|placement| placement.is_visible)
            });
            let is_maximized = self.windows[&window].is_maximized && self.is_covering(window);
            let rect = if is_maximized {
                area
            } else {
                self.floating_rect(window, area)
            };
            plan.placements.push(Placement {
                window,
                rect,
                is_visible,
            });
        }
        self.hide_covered(&mut plan.placements);
    }

    /// Hides what lies below a maximized floating window.
    fn hide_covered(&self, placements: &mut [Placement]) {
        let covers = |placement: &Placement| {
            let window = &self.windows[&placement.window];
            let covers = window.is_floating && window.is_maximized;
            covers && placement.is_visible && self.is_covering(placement.window)
        };
        let below = placements.iter().rposition(covers).unwrap_or(0);
        for placement in &mut placements[..below] {
            placement.is_visible = false;
        }
    }

    /// Puts the fullscreen window above everything except its dialogs, the
    /// floating windows that were used after it and, if the settings say so,
    /// the pinned ones. The tiles that the layout hides stay hidden.
    fn make_fullscreen(&self, id: WorkspaceId, hidden: &BTreeSet<WindowId>, plan: &mut Plan) {
        let output = self.workspaces[&id].output;
        let Some(area) = output.map(|output| self.outputs[&output].area) else {
            return;
        };
        let mut above = BTreeSet::new();
        let fullscreen = self.by_use(id).find(|window| {
            let is_it = self.windows[window].is_fullscreen;
            above.insert(*window);
            is_it
        });
        let fullscreen = fullscreen.filter(|window| self.is_covering(*window) && !area.is_empty());
        let Some(window) = fullscreen else {
            return;
        };

        above.insert(window);
        let is_above = |placement: &Placement| {
            let mut line = self.ancestors(placement.window);
            let was_used = line.any(|other| above.contains(&other));
            placement.window != window && (was_used || self.stays_above(placement.window))
        };
        let mut above: Vec<_> = plan.placements.iter().copied().filter(is_above).collect();
        plan.placements.retain(|placement| !is_above(placement));
        plan.hide_and_remove(window);
        plan.fullscreen = Some(window);
        plan.placements.push(Placement {
            window,
            rect: area,
            is_visible: true,
        });
        for index in 0..above.len() {
            let parent = self.windows[&above[index].window].parent;
            let mut below = above[..index].iter();
            let is_below_seen = parent.is_none_or(|parent| {
                parent == window || below.any(|other| other.window == parent && other.is_visible)
            });
            above[index].is_visible = is_below_seen && !hidden.contains(&above[index].window);
        }
        self.hide_covered(&mut above);
        plan.placements.append(&mut above);
    }

    /// Whether neither a tile nor a window that this one belongs to was used
    /// after it. A maximized or fullscreen one covers the others that long.
    pub(super) fn is_covering(&self, id: WindowId) -> bool {
        let mut used_after = self
            .by_use(self.windows[&id].at)
            .take_while(|other| *other != id);
        used_after.all(|other| {
            let mut line = self.ancestors(id);
            self.windows[&other].is_floating && !line.any(|window| window == other)
        })
    }

    /// The tile that was used last.
    pub(super) fn last_tile(&self, id: WorkspaceId) -> Option<WindowId> {
        self.by_use(id)
            .find(|window| !self.windows[window].is_floating)
    }

    /// The floating windows of a workspace from the lowest to the highest.
    /// Pinned ones lie above all others, unless they cover everything.
    pub(super) fn stacked(&self, id: WorkspaceId) -> Vec<WindowId> {
        let stack = self.workspaces[&id].stack.iter().copied();
        let is_here = |window: &WindowId| self.windows[window].at == id && self.is_present(*window);
        let stack: Vec<_> = stack.filter(is_here).collect();
        let mut order = in_order(&stack, |window| {
            let parents = self.ancestors(window);
            parents
                .skip(1)
                .find(|parent| self.windows[parent].is_floating)
        });
        order.sort_by_key(|window| self.is_on_top(*window));
        order
    }

    /// Whether a window lies above all that are not pinned. One that covers
    /// everything does not, and neither do those that belong with it.
    fn is_on_top(&self, id: WindowId) -> bool {
        let is_large = |window: &WindowId| {
            let window = &self.windows[window];
            window.is_maximized || window.is_fullscreen
        };
        self.pin(id).is_some() && !self.family(&[self.root(id)]).iter().any(is_large)
    }

    /// Whether a window stays above a fullscreen one that it does not belong to,
    /// because it is pinned.
    fn stays_above(&self, id: WindowId) -> bool {
        self.settings.floating.pins_over_fullscreen
            && self.windows[&id].is_floating
            && self.is_on_top(id)
    }

    pub(super) fn floating_rect(&self, id: WindowId, area: Rect) -> Rect {
        let window = &self.windows[&id];
        let spot = window.spot.unwrap_or_default();
        match window.part {
            Some(part) => self.part_rect(part, area, window.limits),
            None => spot.resolve(area, window.natural, window.limits),
        }
    }

    /// The rectangle of a part of an area, at its outer edges when the program
    /// does not accept the size.
    pub(super) fn part_rect(&self, part: Part, area: Rect, limits: Limits) -> Rect {
        let (inside, gap) = self.settings.gaps.apply(area, 2);
        let rect = part.resolve(inside, gap);
        let rect = sized(rect, limits.apply(rect.size()), part.inner_edges());
        within_reach(
            Point {
                x: rect.left(),
                y: rect.top(),
            },
            rect.size(),
            area,
        )
    }

    /// The rectangles of the floating windows on a workspace that attract
    /// another one.
    pub(super) fn attractors(&self, workspace: WorkspaceId, id: WindowId) -> Vec<Rect> {
        let mut plan = Plan::default();
        self.arrange_floating(workspace, &mut plan);
        plan.placements.retain(|other| {
            let window = &self.windows[&other.window];
            other.is_visible && !window.is_maximized && !window.is_fullscreen
        });
        self.others(id, &plan)
    }

    /// Gives every floating window a spot as soon as its size is known: a
    /// dialog above its parent, a scratchpad in the center, and any other where
    /// it covers the least.
    pub(super) fn find_spots(&mut self, changes: &mut Changes) {
        let is_lost = |window: &Window| {
            window.is_floating && window.spot.is_none() && window.natural.is_some()
        };
        let lost = self.windows().filter(|(_, window)| is_lost(window));
        let lost: Vec<_> = lost.map(|(id, _)| id).collect();
        for id in lost {
            let home = self.windows[&id].at;
            let area = self.usable(home);
            if area.is_empty() {
                continue;
            }
            self.find_spot(id, area);
            changes.windows = true;
            self.touch(home, changes);
        }
    }

    fn find_spot(&mut self, id: WindowId, area: Rect) {
        let size = self.floating_rect(id, area).size();
        let rect = self.place_for(id, area);
        let mut spot = self.windows[&id].spot.unwrap_or_default();
        if rect.size() != size {
            spot.size = Some(in_pixels(rect.size()));
        }
        let spot = Some(spot.moved_to(rect, area));
        let window = self.window_mut(id);
        (window.spot, window.found_spot, window.first_spot) = (spot, spot, spot);
    }

    /// Where a window of a known size opens.
    fn place_for(&self, id: WindowId, area: Rect) -> Rect {
        let window = &self.windows[&id];
        let rect = self.floating_rect(id, area);
        if window.scratchpad.is_some() {
            return rect;
        }
        let size = rect.size();
        let around = |middle: Point| Point {
            x: middle.x.saturating_sub(size.width / 2),
            y: middle.y.saturating_sub(size.height / 2),
        };
        let mut plan = Plan::default();
        self.arrange(window.at, &mut plan);
        let parent = window.parent;
        if let Some(parent) = parent.and_then(|parent| plan.placement(parent)) {
            let taken = self.windows[&parent.window].size;
            let covered = taken.map_or(parent.rect, |taken| self.covered(parent, taken));
            return within_reach(around(covered.center()), size, area);
        }
        let others = self.others(id, &plan);
        if let Some(mut spot) = self.remembered(id) {
            spot.size = window.spot.map_or(spot.size, |own| own.size);
            let rect = spot.resolve(area, window.natural, window.limits);
            return beside(inside(rect, area, window.limits), area, &others);
        }
        let pointer = window.pointer.filter(|at| area.contains(*at));
        match (self.settings.floating.place, pointer) {
            (FloatingPlace::Center, _) => beside(rect, area, &others),
            (FloatingPlace::Pointer, Some(pointer)) => {
                let at = around(pointer);
                let rect = Rect::new(at.x, at.y, size.width, size.height);
                beside(inside(rect, area, window.limits), area, &others)
            }
            _ => free_place(size, area, &others),
        }
    }

    /// The rectangles of the other floating windows in a plan that have a spot.
    fn others(&self, id: WindowId, plan: &Plan) -> Vec<Rect> {
        let others = plan.placements.iter().filter(|other| {
            let window = &self.windows[&other.window];
            other.window != id && window.is_floating && window.spot.is_some()
        });
        others.map(|other| other.rect).collect()
    }

    /// Where the user put the last window of the same program on the same
    /// output, if that counts for this one.
    fn remembered(&self, id: WindowId) -> Option<Spot> {
        let window = &self.windows[&id];
        let is_free = window.parent.is_none() && window.scratchpad.is_none();
        if !is_free || !self.settings.floating.remember {
            return None;
        }
        self.places.get(&self.place_key(id)?).copied()
    }

    fn place_key(&self, id: WindowId) -> Option<(String, OutputIdentity)> {
        let window = &self.windows[&id];
        let output = self.workspaces[&window.at].output?;
        Some((window.app.clone()?, self.outputs[&output].identity.clone()))
    }

    /// Gives a new floating window its place when its size is known before its
    /// program draws it, because of a rule or of the last window of that
    /// program.
    pub(super) fn place_early(&mut self, id: WindowId, [width, height]: [Option<Length>; 2]) {
        let window = &self.windows[&id];
        let chosen = window.spot;
        let area = self.usable(window.at);
        if !window.is_floating || chosen.is_some_and(|spot| spot.size.is_some()) {
            return;
        }
        if area.is_empty() {
            let size = width.zip(height).map(Spot::centered);
            self.window_mut(id).spot = chosen.or(size);
            return;
        }
        let last = self.remembered(id).and_then(|spot| spot.size);
        if width.or(height).is_none() && last.is_none() {
            return;
        }
        let other = last.unwrap_or(in_pixels(self.floating_rect(id, area).size()));
        let size = (width.unwrap_or(other.0), height.unwrap_or(other.1));
        let mut spot = chosen.unwrap_or_default();
        spot.size = Some(size);
        let window = self.window_mut(id);
        (window.spot, window.first_spot) = (Some(spot), Some(spot));
        if chosen.is_none() {
            self.find_spot(id, area);
        }
    }

    /// Remembers where the user put a window that closes now.
    pub(super) fn remember_place(&mut self, id: WindowId) {
        let Some(window) = self.windows.get(&id) else {
            return;
        };
        let is_free = window.parent.is_none() && window.scratchpad.is_none();
        if !window.is_floating || !is_free || window.spot == window.first_spot {
            return;
        }
        if let Some((key, spot)) = self.place_key(id).zip(window.spot) {
            self.places.insert(key, spot);
        }
    }

    pub(super) fn scene(&self, id: WorkspaceId) -> Scene {
        self.scene_with(id, None)
    }

    /// What the layout of a workspace would have to work with if another
    /// window were one of its tiles and had the focus.
    pub(super) fn scene_with(&self, id: WorkspaceId, other: Option<WindowId>) -> Scene {
        let info = |id: WindowId| WindowInfo {
            id,
            min: self.windows[&id].limits.min,
        };
        let tiled = self.by_use(id).filter(|id| !self.windows[id].is_floating);
        let tiled = tiled.filter(|id| Some(*id) != other).chain(other);
        let mut windows: Vec<_> = tiled.map(info).collect();
        windows.sort_unstable_by_key(|window| window.id);
        let gaps = self.settings.gaps;
        let (area, gap) = gaps.apply(self.usable(id), windows.len());
        Scene {
            area,
            gap,
            windows,
            focused: other.or_else(|| self.last_tile(id)),
        }
    }

    pub(super) fn command(
        &mut self,
        id: WorkspaceId,
        command: LayoutCommand,
        changes: &mut Changes,
    ) {
        let scene = self.scene(id);
        let layout = &mut self.workspace_mut(id).layout;
        if layout.command(&command, &scene.arrangement()) {
            self.touch(id, changes);
            changes.windows = true;
        }
    }

    /// Brings the tile that was used last into view on every workspace. When a
    /// dialog is selected, this is its parent. While a tile is dragged, the
    /// view waits for that to end. A selected floating window that a maximized
    /// one covers is raised.
    pub(super) fn bring_into_view(&mut self, changes: &mut Changes) {
        let hosted = self.workspaces.iter();
        let hosted = hosted.filter(|(_, workspace)| workspace.output.is_some());
        let hosted: Vec<_> = hosted.map(|(id, _)| *id).collect();
        for id in hosted {
            let last = self.last_tile(id);
            if let Some(window) = last.filter(|window| !self.is_led(id, *window)) {
                self.command(id, LayoutCommand::Reveal(window), changes);
            }
            let selected = self.selected_window(id);
            let floating = selected.filter(|window| self.windows[window].is_floating);
            if let Some(window) = floating {
                let mut above = self.stacked(id).into_iter().rev();
                let mut above = above.by_ref().take_while(|other| *other != window);
                let is_covered = above.any(|other| self.windows[&other].is_maximized);
                if is_covered {
                    self.float(window, FloatCommand::Raise, changes);
                }
            }
        }
    }
}

fn in_pixels(size: Size) -> (Length, Length) {
    (Length::Pixels(size.width), Length::Pixels(size.height))
}
