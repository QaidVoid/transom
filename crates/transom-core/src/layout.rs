//! What every layout has in common.

use crate::{
    geometry::{Point, Rect, Size},
    id::WindowId,
};

/// Arranges the windows of one workspace.
///
/// A layout remembers every window that it was given, until it is taken out.
/// The [`Arrangement`] says which of them take part at the moment. One that
/// does not take part keeps its place and gets no space.
pub trait Layout: Clone + Eq {
    /// Whether the layout remembers the window.
    fn contains(&self, window: WindowId) -> bool;

    /// Adds windows that the layout does not remember yet. What is special
    /// about the group is kept when the layout knows such a thing. Otherwise
    /// the windows are added in their order.
    fn insert(&mut self, group: Group, target: Target, input: &Arrangement<'_>);

    /// Takes a window out, or the whole group that it is in. Returns `None`
    /// when the layout does not remember the window.
    fn take(&mut self, window: WindowId, whole_group: bool) -> Option<Group>;

    /// Carries out a command and says whether anything changed.
    fn command(&mut self, command: &LayoutCommand, input: &Arrangement<'_>) -> bool;

    /// Writes where the windows go. This changes nothing, so it can be asked
    /// at any time and also for a workspace that is not shown.
    fn arrange(&self, input: &Arrangement<'_>, plan: &mut Plan);

    /// The window that is next in a direction, by the order of the layout.
    fn neighbor(&self, plan: &Plan, from: WindowId, direction: Direction) -> Option<WindowId>;

    /// Where dragged windows would go if they were dropped at a point.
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
    /// Its width in logical pixels, if it chose one for itself.
    pub width: Option<i32>,
}

impl From<WindowId> for Group {
    fn from(window: WindowId) -> Self {
        Self {
            windows: vec![window],
            selected: window,
            tabbed: false,
            width: None,
        }
    }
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

/// A direction on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// To the left.
    Left,
    /// To the right.
    Right,
    /// Upward.
    Up,
    /// Downward.
    Down,
}

/// Something that a layout can be told to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutCommand {
    /// Brings a window into view.
    Reveal(WindowId),
    /// Moves the view without changing the focus.
    Pan(i32),
    /// Moves a [`Boundary`] of the present plan.
    MoveBoundary {
        /// Its place in [`Plan::boundaries`].
        index: usize,
        /// How far it moves to the right or down.
        by: i32,
    },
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
}

impl Plan {
    /// Removes everything and keeps the memory.
    pub fn clear(&mut self) {
        self.placements.clear();
        self.groups.clear();
        self.boundaries.clear();
        self.overflow = false;
        self.waiting = false;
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
    /// Whether any of it can be seen. One that is behind a tab or out of view
    /// cannot.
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

#[cfg(test)]
#[path = "layout_tests.rs"]
mod tests;
