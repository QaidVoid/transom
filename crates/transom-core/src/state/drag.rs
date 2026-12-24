//! Moving and resizing a window by hand.

use super::{Output, State};
use crate::{
    builtin::{BuiltIn, LayoutKind},
    floating::{FloatCommand, Grip, Spot, dragged, within_reach},
    geometry::{Direction, Point, Rect},
    id::{OutputId, WindowId, WorkspaceId},
    input::{Changes, Origin, Refusal},
    layout::{Group, Layout, LayoutCommand, Placement, Plan, Target, direction_at},
};

/// How far a maximized window is dragged before it takes its usual size.
const SLACK: u32 = 16;

/// The furthest that a dragged window can be from the middle.
const FAR: i32 = 1 << 24;

/// What somebody does with a window by hand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DragKind {
    /// Moves all of it.
    Move,
    /// Moves one or two of its edges. The first is the left or right one, and
    /// the second is the upper or lower one. Without a choice, it is the edge
    /// or the corner that is nearest to where the drag begins.
    Resize(Option<[Grip; 2]>),
}

/// A window that somebody moves or resizes by hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drag {
    /// The window.
    pub window: WindowId,
    /// The edges that move, or none when all of the window does. The first is
    /// the left or right one, and the second is the upper or lower one.
    pub grips: Option<[Grip; 2]>,
    start: Point,
    now: Point,
    /// Where the window was when the drag began.
    rect: Rect,
    was_maximized: bool,
    /// Where it floated then, and the edges that were dragged before.
    spot: Option<Spot>,
    earlier_grips: [Grip; 2],
    tiles: Option<Tiles>,
}

/// The layout that a dragged tile is in.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Tiles {
    workspace: WorkspaceId,
    /// How it was when the drag began, or when something else changed it
    /// later.
    before: BuiltIn,
    /// What the drag made of it.
    after: BuiltIn,
    /// The tile that was used last when the drag began.
    last: Option<WindowId>,
}

/// The place that a dragged tile would take if it were dropped now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Landing {
    /// The output on which the place is.
    pub output: OutputId,
    /// The place itself, or half of the window next to it when the view would
    /// move.
    pub rect: Rect,
    target: Target,
}

impl State {
    /// The window that somebody moves or resizes by hand.
    pub fn drag(&self) -> Option<&Drag> {
        self.drag.as_ref()
    }

    /// Where a floating window is while it is moved by hand. It then lies
    /// above everything on every output that it reaches, and its place on its
    /// workspace does not count.
    pub fn in_hand(&self) -> Option<Placement> {
        let drag = self.drag.as_ref().filter(|drag| drag.grips.is_none())?;
        let window = &self.windows[&drag.window];
        let is_in_hand = window.is_floating && !window.is_maximized;
        let is_in_hand = is_in_hand && !self.usable(window.at).is_empty();
        is_in_hand.then(|| Placement {
            window: drag.window,
            rect: self.held_rect(drag),
            is_visible: true,
        })
    }

    /// Where a dragged tile would go if it were dropped now. There is no such
    /// place when dropping it would change nothing.
    pub fn landing(&self) -> Option<Landing> {
        let drag = self.drag.as_ref().filter(|drag| drag.grips.is_none())?;
        let window = &self.windows[&drag.window];
        let (output, workspace) = self.shown_at(drag.now)?;
        let is_home = workspace == window.at;
        let would_float =
            !is_home && !window.has_own_placement && self.workspaces[&workspace].is_floating;
        let area = self.scene(workspace).area;
        if window.is_floating || would_float || area.is_empty() {
            return None;
        }
        let (mut whole, mut tiles) = (Plan::default(), Plan::default());
        self.arrange(workspace, &mut whole);
        self.arrange_tiles(workspace, &mut tiles);
        for tile in &mut tiles.placements {
            let seen = whole.placement(tile.window);
            tile.is_visible &= seen.is_some_and(|seen| seen.is_visible);
        }
        let layout = &self.workspaces[&workspace].layout;
        let target = layout.drop_target(&tiles, &[drag.window], drag.now);
        let target = match target {
            None if is_home => return None,
            target => target.unwrap_or(Target::Default(self.last_tile(workspace))),
        };
        let rect = |window| tiles.placement(window).map(|tile| tile.rect);
        let rect = match target {
            _ if layout.kind() != LayoutKind::Scroller => {
                self.dropped(drag.window, workspace, target)?
            }
            Target::Default(_) => area,
            Target::With(window) => rect(window)?,
            Target::Beside(window, side) => half(rect(window)?, side),
        };
        Some(Landing {
            output,
            rect,
            target,
        })
    }

    /// The rectangle that a tile would have after it was dropped.
    fn dropped(&self, id: WindowId, workspace: WorkspaceId, target: Target) -> Option<Rect> {
        let scene = self.scene_with(workspace, Some(id));
        let mut layout = self.workspaces[&workspace].layout.clone();
        if self.windows[&id].at != workspace {
            layout.insert(Group::from(id), target, &scene.arrangement());
        }
        layout.command(&LayoutCommand::Put(id, target), &scene.arrangement());
        let mut plan = Plan::default();
        layout.arrange(&scene.arrangement(), &mut plan);
        plan.placement(id).map(|tile| tile.rect)
    }

    /// The workspace that is shown at a point.
    fn shown_at(&self, at: Point) -> Option<(OutputId, WorkspaceId)> {
        let mut outputs = self.outputs();
        let (id, output) = outputs.find(|(_, output)| output.area.contains(at))?;
        Some((id, output.shown()?))
    }

    /// The rectangle that keeps the pointer on the same point of a window. When
    /// the window has another size now, this is the point at the same share of
    /// its width and height.
    fn held_rect(&self, drag: &Drag) -> Rect {
        let area = self.usable(self.windows[&drag.window].at);
        let size = self.floating_rect(drag.window, area).size();
        let place = |now: i32, start: i32, from: i32, old: i32, new: i32| {
            let inside = i64::from(start) - i64::from(from);
            let inside = inside * i64::from(new) / i64::from(old.max(1));
            (i64::from(now) - inside).clamp(i64::from(-FAR), i64::from(FAR)) as i32
        };
        let (Point { x, y }, start, old) = (drag.now, drag.start, drag.rect);
        Rect::new(
            place(x, start.x, old.left(), old.width(), size.width),
            place(y, start.y, old.top(), old.height(), size.height),
            size.width,
            size.height,
        )
    }

    /// Takes hold of a window, which gets the focus. The view of its workspace
    /// does not follow the focus until the window is let go.
    pub(super) fn start_drag(
        &mut self,
        id: WindowId,
        kind: DragKind,
        at: Point,
        changes: &mut Changes,
    ) -> Result<(), Refusal> {
        let window = self.windows.get(&id).ok_or(Refusal::NoSuchWindow)?;
        let home = window.at;
        let mut plan = Plan::default();
        self.arrange(home, &mut plan);
        let placement = plan.placement(id).filter(|it| it.is_visible);
        let is_free = match kind {
            DragKind::Move => !window.is_fullscreen,
            DragKind::Resize(grips) => {
                let moves_nothing = grips == Some([Grip::None; 2]);
                !window.is_fullscreen && !window.is_maximized && !moves_nothing
            }
        };
        let output = self.workspaces[&home].output;
        let (Some(output), Some(placement), true) = (output, placement, is_free) else {
            return Err(Refusal::NotDraggable);
        };
        if self.outputs[&output].shown() != Some(home) {
            return Err(Refusal::NotDraggable);
        }

        let grips = match kind {
            DragKind::Move => None,
            DragKind::Resize(grips) => Some(grips.unwrap_or(nearest_grips(placement.rect, at))),
        };
        let taken = window
            .size
            .filter(|_| grips.is_some() && window.is_floating);
        let mut drag = Drag {
            window: id,
            grips,
            start: at,
            now: at,
            rect: taken.map_or(placement.rect, |size| self.covered(placement, size)),
            was_maximized: window.is_maximized,
            spot: window.spot,
            earlier_grips: window.grips,
            tiles: None,
        };
        let is_floating = window.is_floating;
        self.let_go(changes);
        self.point_at(output, Some(id), true, changes)?;
        if !is_floating {
            let layout = &self.workspaces[&home].layout;
            drag.tiles = Some(Tiles {
                workspace: home,
                before: layout.clone(),
                after: layout.clone(),
                last: self.last_tile(home),
            });
        }
        self.drag = Some(drag);
        changes.windows = true;
        Ok(())
    }

    /// Follows the pointer that holds a window. Everything is computed from
    /// where the drag began, so going back undoes it.
    pub(super) fn move_drag(&mut self, to: Point, changes: &mut Changes) -> Result<(), Refusal> {
        let mut drag = self.drag.take().ok_or(Refusal::NothingDragged)?;
        let last = std::mem::replace(&mut drag.now, to);
        if last != to {
            changes.windows = true;
            match (drag.grips, &mut drag.tiles) {
                (None, _) => self.loosen(&drag, changes),
                (Some(grips), None) => self.resize_floating(&drag, grips, changes),
                (Some(grips), Some(tiles)) => {
                    let layout = &self.workspaces[&tiles.workspace].layout;
                    if *layout != tiles.after {
                        tiles.before.clone_from(layout);
                        drag.start = last;
                    }
                    let command = LayoutCommand::Resize {
                        window: drag.window,
                        grips,
                        by: between(drag.start, to),
                    };
                    let scene = self.scene(tiles.workspace);
                    tiles.after.clone_from(&tiles.before);
                    tiles.after.command(&command, &scene.arrangement());
                    let layout = &mut self.workspace_mut(tiles.workspace).layout;
                    if *layout != tiles.after {
                        layout.clone_from(&tiles.after);
                        self.touch(tiles.workspace, changes);
                    }
                }
            }
        }
        self.drag = Some(drag);
        Ok(())
    }

    /// Gives a maximized window its usual size once it is dragged away.
    fn loosen(&mut self, drag: &Drag, changes: &mut Changes) {
        let by = |start: i32, now: i32| start.abs_diff(now);
        let distance = by(drag.start.x, drag.now.x).max(by(drag.start.y, drag.now.y));
        let is_maximized = distance < SLACK;
        let window = self.window_mut(drag.window);
        if drag.was_maximized && window.is_maximized != is_maximized {
            window.is_maximized = is_maximized;
            let at = window.at;
            self.touch(at, changes);
        }
    }

    /// Whether nothing but a drag has changed the workspace of this tile since
    /// the drag began. The view then waits for its end.
    pub(super) fn is_led(&self, workspace: WorkspaceId, tile: WindowId) -> bool {
        let tiles = self.drag.as_ref().and_then(|drag| drag.tiles.as_ref());
        tiles.is_some_and(|tiles| {
            let is_it = tiles.workspace == workspace && tiles.last == Some(tile);
            is_it && self.workspaces[&workspace].layout == tiles.after
        })
    }

    fn resize_floating(&mut self, drag: &Drag, grips: [Grip; 2], changes: &mut Changes) {
        let window = self.window_mut(drag.window);
        (window.spot, window.grips) = (drag.spot, drag.earlier_grips);
        let (at, limits) = (window.at, window.limits);
        let by = between(drag.start, drag.now);
        let new = dragged(drag.rect, grips, by, limits);
        let follows = |grip, by| grip != Grip::None && by != 0;
        if new != drag.rect && (follows(grips[0], by.x) || follows(grips[1], by.y)) {
            window.grips = grips;
            let area = self.usable(at);
            let old = self.floating_rect(drag.window, area);
            self.move_floating(drag.window, old, new, area);
        }
        self.touch(at, changes);
    }

    /// Lets the window go. One that was moved goes to the workspace that is
    /// shown at the pointer. It stays below the pointer when it floats there,
    /// and otherwise takes the place in the layout.
    pub(super) fn end_drag(&mut self, changes: &mut Changes) -> Result<(), Refusal> {
        let drag = self.drag.clone().ok_or(Refusal::NothingDragged)?;
        let landing = self.landing();
        self.let_go(changes);
        let id = drag.window;
        let Some((output, workspace)) = self.shown_at(drag.now) else {
            return Ok(());
        };
        let is_sent = self.windows[&id].at != workspace;
        if drag.grips.is_some() || (!is_sent && drag.now == drag.start) {
            return Ok(());
        }
        if is_sent {
            let was_floating = self.windows[&id].is_floating;
            self.send_window(id, false, workspace, Origin::User, changes);
            if was_floating && !self.windows[&id].is_floating {
                self.window_mut(id).has_own_placement = true;
                self.set_floating(id, true);
            }
        }
        let window = &self.windows[&id];
        let area = self.usable(workspace);
        if window.is_floating && !window.is_maximized && !area.is_empty() {
            let (old, new) = (self.floating_rect(id, area), self.held_rect(&drag));
            let at = Point {
                x: new.left(),
                y: new.top(),
            };
            self.move_floating(id, old, within_reach(at, new.size(), area), area);
            self.float(id, FloatCommand::Raise, changes);
            self.touch(workspace, changes);
        } else if let Some(landing) = landing.filter(|_| !window.is_floating) {
            self.command(workspace, LayoutCommand::Put(id, landing.target), changes);
        }
        self.point_at(output, Some(id), true, changes)
    }

    /// Ends a drag without dropping the window anywhere.
    fn let_go(&mut self, changes: &mut Changes) {
        changes.windows |= self.drag.take().is_some();
    }

    /// Ends a drag that cannot go on, because the window closed, was hidden or
    /// changed in another way.
    pub(super) fn check_drag(&mut self, changes: &mut Changes) {
        let Some(drag) = &self.drag else {
            return;
        };
        let goes_on = self.windows.get(&drag.window).is_some_and(|window| {
            let workspace = self.workspaces.get(&window.at);
            let output = workspace.and_then(|workspace| self.output(workspace.output?));
            let shown = output.and_then(Output::shown);
            let is_same = match &drag.tiles {
                None => window.is_floating,
                Some(tiles) => !window.is_floating && tiles.workspace == window.at,
            };
            let can_resize = is_same && !window.is_maximized && shown == Some(window.at);
            let is_there = self.is_present(drag.window) && !window.is_fullscreen;
            is_there && (drag.grips.is_none() || can_resize)
        });
        if !goes_on {
            self.let_go(changes);
        }
    }
}

fn between(start: Point, end: Point) -> Point {
    Point {
        x: end.x.saturating_sub(start.x),
        y: end.y.saturating_sub(start.y),
    }
}

/// The half of a rectangle on one side.
fn half(rect: Rect, side: Direction) -> Rect {
    let (width, height) = (rect.width() / 2, rect.height() / 2);
    let (left, top) = (rect.left(), rect.top());
    match side {
        Direction::Left => Rect::new(left, top, width, rect.height()),
        Direction::Right => Rect::new(rect.right() - width, top, width, rect.height()),
        Direction::Up => Rect::new(left, top, rect.width(), height),
        Direction::Down => Rect::new(left, rect.bottom() - height, rect.width(), height),
    }
}

/// The edge or the corner that is nearest to a point. The middle third of each
/// side belongs to the edge, and the rest of it to the corners.
fn nearest_grips(rect: Rect, at: Point) -> [Grip; 2] {
    let grip = |at: i32, start: i32, length: i32| {
        let inside = (i64::from(at) - i64::from(start)) * 3;
        match inside {
            _ if inside < i64::from(length) => Grip::Start,
            _ if inside >= i64::from(length) * 2 => Grip::End,
            _ => Grip::None,
        }
    };
    let grips = [
        grip(at.x, rect.left(), rect.width()),
        grip(at.y, rect.top(), rect.height()),
    ];
    if grips != [Grip::None; 2] {
        return grips;
    }
    match direction_at(rect, at) {
        Direction::Left => [Grip::Start, Grip::None],
        Direction::Right => [Grip::End, Grip::None],
        Direction::Up => [Grip::None, Grip::Start],
        Direction::Down => [Grip::None, Grip::End],
    }
}

#[cfg(test)]
#[path = "drag_tests.rs"]
mod tests;
