//! What every layout has in common.

use crate::{
    floating::Grip,
    geometry::{Axis, Direction, Point, Rect, Size},
    id::WindowId,
};

/// Arranges the windows of one workspace.
///
/// A layout remembers every window that it was given, until it is taken out.
/// The [`Arrangement`] says which of them take part at the moment. One that
/// does not take part keeps its place and gets no space.
pub trait Layout: Clone + Eq {
    /// Every window that the layout remembers, in its order, with those
    /// together that would move together.
    fn groups(&self) -> Vec<Group>;

    /// Adds windows that the layout does not remember yet. What is special
    /// about the group is kept when the layout knows such a thing. Otherwise
    /// the windows are added in their order.
    fn insert(&mut self, group: Group, target: Target, input: &Arrangement<'_>);

    /// Takes a window out, or the whole group that it is in. Returns `None`
    /// when the layout does not remember the window.
    fn take(&mut self, window: WindowId, whole_group: bool) -> Option<Group>;

    /// Carries out a command and says whether anything changed.
    fn command(&mut self, command: &LayoutCommand, input: &Arrangement<'_>) -> bool;

    /// Writes where the windows go. There is always some space for them. This
    /// changes nothing, so it can be asked
    /// at any time and also for a workspace that is not shown.
    fn arrange(&self, input: &Arrangement<'_>, plan: &mut Plan);

    /// The window that is one step away, by the order of the layout.
    fn neighbor(&self, plan: &Plan, from: WindowId, step: Step) -> Option<WindowId>;

    /// Where dragged windows would go if they were dropped at a point. This is
    /// next to the nearest window, and nowhere above the dragged ones.
    fn drop_target(&self, plan: &Plan, dragged: &[WindowId], at: Point) -> Option<Target>;
}

/// What a layout has to work with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arrangement<'a> {
    /// The space for the windows. Panels and the gap at the edges are already
    /// taken off.
    pub area: Rect,
    /// The space between two windows.
    pub gap: i32,
    /// The windows that take part, in the order in which they opened.
    pub windows: &'a [WindowInfo],
    /// The window that has the focus on this workspace.
    pub focused: Option<WindowId>,
}

impl Arrangement<'_> {
    /// Whether the window takes part.
    pub fn has(&self, window: WindowId) -> bool {
        self.windows.iter().any(|info| info.id == window)
    }

    /// The smallest length of a window along an axis.
    pub(crate) fn min(&self, window: WindowId, axis: Axis) -> i32 {
        let info = self.windows.iter().find(|info| info.id == window);
        info.map_or(1, |info| match axis {
            Axis::Horizontal => info.min.width,
            Axis::Vertical => info.min.height,
        })
    }
}

/// What a layout may know about a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowInfo {
    /// The window.
    pub id: WindowId,
    /// The smallest size that it can take.
    pub min: Size,
}

/// The space around windows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Gaps {
    /// Between two windows.
    pub inner: i32,
    /// Between the windows and the edge of the output.
    pub outer: i32,
    /// Whether a window that is alone has no gaps.
    pub none_when_alone: bool,
}

impl Gaps {
    /// The space that is left for a number of windows, and the gap between
    /// them.
    pub fn apply(self, area: Rect, windows: usize) -> (Rect, i32) {
        if self.none_when_alone && windows <= 1 {
            return (area, 0);
        }
        (area.shrink(self.outer), self.inner.max(0))
    }
}

/// Windows that move together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    /// The windows in their order.
    pub windows: Vec<WindowId>,
    /// The window of the group that was used last.
    pub selected: WindowId,
    /// Whether it shows one window at a time.
    pub tabbed: bool,
    /// Its width, if it has one of its own.
    pub width: Option<Length>,
    /// Whether it fills the whole width until this is turned off again.
    pub is_full_width: bool,
    /// The heights of the windows, or nothing when they have none of their
    /// own.
    pub heights: Vec<Height>,
}

impl Group {
    /// Removes some of the windows.
    pub(crate) fn leave_out(&mut self, windows: &[WindowId]) {
        while let Some(row) = self.windows.iter().position(|own| windows.contains(own)) {
            self.windows.remove(row);
            if row < self.heights.len() {
                self.heights.remove(row);
            }
        }
        if !self.windows.contains(&self.selected)
            && let Some(first) = self.windows.first()
        {
            self.selected = *first;
        }
    }

    pub(crate) fn row(&self, window: WindowId) -> usize {
        let mut windows = self.windows.iter();
        windows
            .position(|other| *other == window)
            .expect("the group has the window")
    }

    /// The height that makes a new window as high as the others that share
    /// the space.
    pub(crate) fn usual_height(&self) -> Height {
        let weights = self.heights.iter().filter_map(|height| match height {
            Height::Auto(weight) => Some(u64::from(*weight)),
            Height::Fixed(_) => None,
        });
        let count = weights.clone().count().max(1) as u64;
        Height::Auto((weights.sum::<u64>() / count).max(1) as u32)
    }
}

impl From<WindowId> for Group {
    fn from(window: WindowId) -> Self {
        Self {
            windows: vec![window],
            selected: window,
            tabbed: false,
            width: None,
            is_full_width: false,
            heights: Vec::new(),
        }
    }
}

/// How long something is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Length {
    /// A part of the space, in millionths. Two halves and the gap between
    /// them fill it.
    Share(i32),
    /// Logical pixels.
    Pixels(i32),
}

impl Length {
    /// The number of pixels in a space, at least one.
    pub fn resolve(self, space: i32, gap: i32) -> i32 {
        match self {
            Self::Pixels(pixels) => pixels.max(1),
            Self::Share(share) => {
                let whole = i64::from(space) + i64::from(gap);
                let pixels = whole * i64::from(share) / 1_000_000 - i64::from(gap);
                pixels.clamp(1, i64::from(i32::MAX)) as i32
            }
        }
    }

    /// The share that gives a number of pixels in a space.
    pub fn share_of(pixels: i32, space: i32, gap: i32) -> Self {
        let whole = (i64::from(space) + i64::from(gap)).max(1);
        let part = (i64::from(pixels) + i64::from(gap)).max(0) * 1_000_000;
        Self::Share(((part + whole - 1) / whole).min(i64::from(i32::MAX)) as i32)
    }
}

/// How high a window in a column is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Height {
    /// It shares what the others leave, by weight.
    Auto(u32),
    /// It has a height of its own.
    Fixed(Length),
}

impl Default for Height {
    fn default() -> Self {
        Self::Auto(1)
    }
}

/// A change of a length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// To a new length.
    To(Length),
    /// Longer, or shorter with a negative length.
    By(Length),
}

/// A place in a layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// Where the layout puts new windows, next to a window if there is one.
    Default(Option<WindowId>),
    /// On one side of a window.
    Beside(WindowId, Direction),
    /// Together with a window, in its group.
    With(WindowId),
}

/// A step from one window to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// To the next one in a direction.
    Toward(Direction),
    /// To the start of the layout, such as the first column.
    First,
    /// To the end of the layout.
    Last,
}

/// Something that a layout can be told to do. A layout ignores what it does
/// not know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutCommand {
    /// Brings a window into view, because it is the selected one.
    Reveal(WindowId),
    /// Makes a window the selected one without moving the view.
    Use(WindowId),
    /// Moves the view without changing the focus.
    View(ViewChange),
    /// Changes a window or its group.
    Window(WindowId, WindowCommand),
    /// Puts a window at another place among those that it is with.
    Put(WindowId, Target),
    /// Drags edges of a window, which gives it another size. An edge that
    /// cannot move stays where it is.
    Resize {
        /// The window.
        window: WindowId,
        /// The left or right edge, and the upper or lower one.
        grips: [Grip; 2],
        /// How far the edges move to the right and down.
        by: Point,
    },
    /// Moves a [`Boundary`] of the present plan.
    MoveBoundary {
        /// Its place in [`Plan::boundaries`].
        index: usize,
        /// How far it moves to the right or down.
        by: i32,
    },
}

/// Something that moves the view directly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewChange {
    /// Somebody takes hold of the view. It does not follow the focus until it
    /// is released.
    Hold,
    /// Moves it to the right by a number of pixels.
    By(i32),
    /// Moves it like [`By`](Self::By), but not past the first or last window.
    Within(i32),
    /// Lets it go. It stays where it is until the focus changes.
    Release {
        /// Whether it returns to where it was before.
        cancel: bool,
    },
}

/// Something that a user can do with a window in a layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowCommand {
    /// Moves the window by one step. In a scroller, a window that moves
    /// sideways leaves its column, or joins the next one if it is alone.
    Move {
        /// Where to.
        direction: Direction,
        /// Whether its whole group moves sideways.
        whole_group: bool,
    },
    /// Moves the group of the window to the start or the end.
    MoveToEdge {
        /// Whether it goes to the end.
        last: bool,
    },
    /// Takes the first window of the next group into this one.
    Join,
    /// Moves the last window of the group into a new one after it.
    Expel,
    /// Changes the width of the group.
    Width(Change),
    /// Goes to the next width of the settings.
    CycleWidth {
        /// Whether it goes to the wider ones.
        forward: bool,
    },
    /// Fills the whole width, or returns to the width before.
    ToggleFullWidth,
    /// Takes the width that the groups in view leave free.
    FillWidth,
    /// Changes the height of the window.
    Height(Change),
    /// Goes to the next height of the settings.
    CycleHeight {
        /// Whether it goes to the higher ones.
        forward: bool,
    },
    /// Lets the window share the height with the others again.
    ResetHeight,
    /// Shows one window of the group at a time, or all of them.
    ToggleTabbed,
    /// Changes places with the first master, or with the first window of the
    /// stack if it is that master.
    Promote,
    /// Changes how many windows the master area has.
    MasterCount(i32),
    /// Moves the view so that the group is in the center.
    Center,
    /// Moves the view so that all groups that are wholly in view are in the
    /// center.
    CenterVisible,
}

/// Where everything goes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// The windows from the lowest to the highest.
    pub placements: Vec<Placement>,
    /// The groups that show one window at a time.
    pub groups: Vec<GroupPlacement>,
    /// The lines between windows that can be dragged.
    pub boundaries: Vec<Boundary>,
    /// Whether there was not enough space.
    pub overflow: bool,
    /// Whether a result for exactly this arrangement is still missing. The
    /// placements are the last good ones.
    pub waiting: bool,
    /// The window that is fullscreen now. It and those after it lie above the
    /// panels.
    pub fullscreen: Option<WindowId>,
}

impl Plan {
    /// Removes everything and keeps the memory.
    pub fn clear(&mut self) {
        self.placements.clear();
        self.groups.clear();
        self.boundaries.clear();
        self.overflow = false;
        self.waiting = false;
        self.fullscreen = None;
    }

    /// Takes one window out and hides all others.
    pub(crate) fn hide_and_remove(&mut self, window: WindowId) {
        self.placements
            .retain(|placement| placement.window != window);
        for placement in &mut self.placements {
            placement.is_visible = false;
        }
    }

    /// The line that an edge of a window touches.
    pub(crate) fn line_at(&self, window: WindowId, axis: Axis, grip: Grip) -> Option<usize> {
        let rect = self.placement(window)?.rect;
        let end = |rect: Rect, axis| rect.start(axis) + rect.length(axis);
        let across = axis.other();
        self.boundaries.iter().position(|line| {
            let touches = match grip {
                Grip::None => false,
                Grip::Start => end(line.rect, axis) == rect.start(axis),
                Grip::End => line.rect.start(axis) == end(rect, axis),
            };
            let is_beside = line.rect.start(across) < end(rect, across)
                && rect.start(across) < end(line.rect, across);
            touches && is_beside && line.moves_sideways == (axis == Axis::Horizontal)
        })
    }

    /// The placement of a window.
    pub fn placement(&self, window: WindowId) -> Option<&Placement> {
        self.placements
            .iter()
            .find(|placement| placement.window == window)
    }
}

/// Where a window goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    /// The window.
    pub window: WindowId,
    /// The space that it should fill.
    pub rect: Rect,
    /// Whether any of it can be seen. One that is behind a tab, out of view
    /// or below a window that covers everything cannot.
    pub is_visible: bool,
}

/// Where a group of windows goes that shows one of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupPlacement {
    /// The windows in their order.
    pub windows: Vec<WindowId>,
    /// The one that is shown.
    pub selected: WindowId,
    /// The space of the whole group.
    pub rect: Rect,
}

/// A line between windows that can be dragged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Boundary {
    /// The space between the windows. It may have no width.
    pub rect: Rect,
    /// Whether it moves to the left and right, and not up and down.
    pub moves_sideways: bool,
}

impl Boundary {
    /// The line between two rectangles that are beside each other on an axis,
    /// in any order.
    pub(crate) fn between(one: Rect, other: Rect, axis: Axis) -> Self {
        let rect = match axis {
            Axis::Horizontal => {
                let left = one.right().min(other.right());
                let width = one.left().max(other.left()) - left;
                Rect::new(left, one.top(), width, one.height())
            }
            Axis::Vertical => {
                let top = one.bottom().min(other.bottom());
                let height = one.top().max(other.top()) - top;
                Rect::new(one.left(), top, one.width(), height)
            }
        };
        Self {
            rect,
            moves_sideways: axis == Axis::Horizontal,
        }
    }
}

/// Moves the line after one of the lengths, which keeps their sum.
pub(crate) fn move_line(lengths: &mut [i32], index: usize, by: i32) {
    let both = lengths[index] + lengths[index + 1];
    lengths[index] = lengths[index]
        .saturating_add(by)
        .clamp(1, (both - 1).max(1));
    lengths[index + 1] = (both - lengths[index]).max(1);
}

/// The visible window that is nearest to a point, or none when a dragged one is
/// there.
pub(crate) fn hovered(plan: &Plan, dragged: &[WindowId], at: Point) -> Option<Placement> {
    let away = |at: i32, start: i32, end: i32| {
        let (at, start, end) = (i64::from(at), i64::from(start), i64::from(end));
        (start - at).max(at - end + 1).max(0)
    };
    let distance = |placement: &&Placement| {
        let rect = placement.rect;
        let x = away(at.x, rect.left(), rect.right());
        let y = away(at.y, rect.top(), rect.bottom());
        x.saturating_mul(x).saturating_add(y.saturating_mul(y))
    };
    let visible = plan.placements.iter().rev();
    let mut visible = visible.filter(|placement| placement.is_visible);
    let is_dragged = |placement: &&Placement| dragged.contains(&placement.window);
    let mut own = visible.clone().filter(is_dragged);
    if own.any(|placement| placement.rect.contains(at)) {
        return None;
    }
    let others = visible.by_ref().filter(|placement| !is_dragged(placement));
    others.min_by_key(distance).copied()
}

/// The side of a rectangle that a point in it is closest to, measured from
/// its center.
pub(crate) fn direction_at(rect: Rect, at: Point) -> Direction {
    let x = i64::from(at.x - rect.left()) * 2 - i64::from(rect.width());
    let y = i64::from(at.y - rect.top()) * 2 - i64::from(rect.height());
    let is_sideways = x.abs() * i64::from(rect.height()) > y.abs() * i64::from(rect.width());
    match (is_sideways, x < 0, y < 0) {
        (true, true, _) => Direction::Left,
        (true, false, _) => Direction::Right,
        (false, _, true) => Direction::Up,
        (false, _, false) => Direction::Down,
    }
}

impl Change {
    /// The new length of something that is `now` pixels long. When it has that
    /// size because of the length that is `set`, a share is added to that one,
    /// so that the opposite change restores it.
    pub(crate) fn apply(self, set: Option<Length>, now: i32, space: i32, gap: i32) -> Length {
        let set = set.filter(|set| set.resolve(space, gap) == now);
        let length = match self {
            Self::To(length) => length,
            Self::By(Length::Pixels(by)) => Length::Pixels(now.saturating_add(by)),
            Self::By(Length::Share(by)) => match (set, Length::share_of(now, space, gap)) {
                (Some(Length::Share(share)), _) | (_, Length::Share(share)) => {
                    Length::Share(share.saturating_add(by))
                }
                (_, pixels) => pixels,
            },
        };
        match length {
            Length::Share(share) => Length::Share(share.clamp(10_000, 10_000_000)),
            Length::Pixels(pixels) => Length::Pixels(pixels.max(1)),
        }
    }

    /// The new number of pixels of something that keeps only pixels. The
    /// opposite change restores it.
    pub(crate) fn apply_to_pixels(self, now: i32, space: i32, gap: i32) -> i32 {
        match self {
            Self::By(Length::Share(share)) => {
                let whole = i64::from(space) + i64::from(gap);
                let by = whole * i64::from(share) / 1_000_000;
                (i64::from(now) + by).clamp(1, i64::from(i32::MAX)) as i32
            }
            _ => self.apply(None, now, space, gap).resolve(space, gap),
        }
    }
}

#[cfg(test)]
#[path = "layout_tests.rs"]
pub(crate) mod tests;
