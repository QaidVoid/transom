//! Where the windows of a workspace go.

use super::{State, Window};
use crate::{
    floating::{Spot, free_place, in_order, sized, within_reach},
    geometry::{Point, Rect},
    id::{WindowId, WorkspaceId},
    input::Changes,
    layout::{Arrangement, Layout, LayoutCommand, Placement, Plan, WindowInfo},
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
            self.arrange_floating(id, plan);
        }
    }

    /// The space that a window covers with the size its program gave it. This
    /// may be less or more than what it should fill.
    pub fn covered(&self, placement: &Placement) -> Rect {
        let window = &self.windows[&placement.window];
        let grips = if window.is_floating {
            window.grips
        } else {
            Default::default()
        };
        match window.size {
            Some(size) => sized(placement.rect, size, grips),
            None => placement.rect,
        }
    }

    pub(super) fn arrange_tiles(&self, id: WorkspaceId, plan: &mut Plan) {
        let scene = self.scene(id);
        let layout = &self.workspaces[&id].layout;
        layout.arrange(&scene.arrangement(), plan);
    }

    /// Adds the floating windows above the tiles. A dialog can be seen only
    /// when its parent can.
    pub(super) fn arrange_floating(&self, id: WorkspaceId, plan: &mut Plan) {
        let area = self.usable(id);
        if area.is_empty() {
            return;
        }
        for window in self.stacked(id) {
            let parent = self.windows[&window].parent;
            let is_visible = parent.is_none_or(|parent| {
                let mut others = plan.placements.iter();
                others.any(|other| other.window == parent && other.is_visible)
            });
            plan.placements.push(Placement {
                window,
                rect: self.floating_rect(window, area),
                is_visible,
            });
        }
    }

    /// The floating windows of a workspace from the lowest to the highest.
    pub(super) fn stacked(&self, id: WorkspaceId) -> Vec<WindowId> {
        in_order(&self.workspaces[&id].stack, |window| {
            let parents = self.ancestors(window);
            parents
                .skip(1)
                .find(|parent| self.windows[parent].is_floating)
        })
    }

    pub(super) fn floating_rect(&self, id: WindowId, area: Rect) -> Rect {
        let window = &self.windows[&id];
        let spot = window.spot.unwrap_or_default();
        spot.resolve(area, window.natural, window.limits)
    }

    /// Gives every floating window a spot as soon as its size is known.
    pub(super) fn find_spots(&mut self, changes: &mut Changes) {
        let is_lost = |window: &Window| {
            window.is_floating && window.spot.is_none() && window.natural.is_some()
        };
        let lost = self.windows().filter(|(_, window)| is_lost(window));
        let lost: Vec<_> = lost.map(|(id, _)| id).collect();
        for id in lost {
            let home = self.windows[&id].home;
            let area = self.usable(home);
            if area.is_empty() {
                continue;
            }
            let mut plan = Plan::default();
            self.arrange(home, &mut plan);
            let rect = self.floating_rect(id, area);
            let size = rect.size();
            let parent = self.windows[&id].parent;
            let parent = parent.and_then(|parent| plan.placement(parent));
            let rect = match parent {
                Some(parent) => {
                    let middle = self.covered(parent).center();
                    let at = Point {
                        x: middle.x - size.width / 2,
                        y: middle.y - size.height / 2,
                    };
                    within_reach(at, size, area)
                }
                None => {
                    let others = plan.placements.iter().filter(|other| {
                        let window = &self.windows[&other.window];
                        window.is_floating && window.spot.is_some()
                    });
                    let others: Vec<_> = others.map(|other| other.rect).collect();
                    free_place(size, area, &others)
                }
            };
            self.window_mut(id).spot = Some(Spot::default().moved_to(rect, area));
            changes.windows = true;
            self.touch(home, changes);
        }
    }

    pub(super) fn scene(&self, id: WorkspaceId) -> Scene {
        let workspace = &self.workspaces[&id];
        let is_tiled = |id: &&WindowId| !self.windows[id].is_floating;
        let mut tiled = workspace.windows.iter().filter(is_tiled);
        let info = |id: &WindowId| WindowInfo {
            id: *id,
            min: self.windows[id].limits.min,
        };
        let mut windows: Vec<_> = tiled.clone().map(info).collect();
        windows.sort_unstable_by_key(|window| window.id);
        let gaps = self.settings.gaps;
        let (area, gap) = gaps.apply(self.usable(id), windows.len());
        Scene {
            area,
            gap,
            windows,
            focused: tiled.next_back().copied(),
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

    /// Brings the tiled window that was used last into view on every
    /// workspace. When a dialog is selected, this is its parent.
    pub(super) fn reveal_selected(&mut self, changes: &mut Changes) {
        let is_tiled = |id: &&WindowId| !self.windows[id].is_floating;
        let selected: Vec<_> = self
            .workspaces
            .iter()
            .filter(|(_, workspace)| workspace.output.is_some())
            .filter_map(|(id, workspace)| {
                let window = workspace.windows.iter().rev().find(is_tiled)?;
                Some((*id, *window))
            })
            .collect();
        for (id, window) in selected {
            self.command(id, LayoutCommand::Reveal(window), changes);
        }
    }
}
