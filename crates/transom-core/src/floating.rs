//! Windows that are not part of a layout and lie above the tiles.

use std::collections::BTreeMap;

use crate::{
    geometry::{Axis, Direction, Point, Rect, Size},
    id::WindowId,
    input::Switch,
    layout::Length,
    snap::Part,
};

/// The place of a floating window on whatever output it is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Spot {
    /// Where it is from left to right.
    pub x: Anchor,
    /// Where it is from top to bottom.
    pub y: Anchor,
    /// Its width and height, or none for the size that its program likes.
    pub size: Option<(Length, Length)>,
}

/// What a floating window keeps its distance to on one axis when the size of
/// the output changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Anchor {
    /// The left or upper edge, and how far away from it the window is.
    Start(i32),
    /// The center, and how far the window is to the right of it or below it.
    Center(i32),
    /// The right or lower edge, and how far away from it the window is.
    End(i32),
}

impl Default for Anchor {
    fn default() -> Self {
        Self::Center(0)
    }
}

impl Anchor {
    /// The one that is closest to a window.
    fn closest(rect: Rect, area: Rect, axis: Axis) -> Self {
        let (from, length) = (rect.start(axis), rect.length(axis));
        let (start, space) = (area.start(axis), area.length(axis));
        let from_start = from - start;
        let from_center = from_start - (space - length) / 2;
        let from_end = space - length - from_start;
        let anchors = [
            (from_start, Self::Start(from_start)),
            (from_center, Self::Center(from_center)),
            (from_end, Self::End(from_end)),
        ];
        let closest = anchors
            .into_iter()
            .min_by_key(|(distance, _)| distance.abs());
        closest.map_or(Self::default(), |(_, anchor)| anchor)
    }

    fn resolve(self, area: Rect, length: i32, axis: Axis) -> i32 {
        let (start, space) = (i64::from(area.start(axis)), i64::from(area.length(axis)));
        let length = i64::from(length);
        let place = match self {
            Self::Start(distance) => start + i64::from(distance),
            Self::Center(distance) => start + (space - length) / 2 + i64::from(distance),
            Self::End(distance) => start + space - length - i64::from(distance),
        };
        place.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    }
}

/// The settings of floating windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FloatingSettings {
    /// Where a window opens for which nobody chose a place.
    pub place: FloatingPlace,
    /// Whether a window returns to where the user put the last one of the same
    /// program on the same output.
    pub remember: bool,
    /// When a window comes to the front.
    pub raise: Raise,
    /// From how far away edges attract a window that is moved or resized by
    /// hand, and how far those of an output reach inwards. With zero, they do
    /// neither.
    pub snap: i32,
    /// Whether a tile floats after it was moved by hand.
    pub drag_out: bool,
    /// Whether pinned windows stay above a fullscreen one.
    pub pins_over_fullscreen: bool,
}

impl Default for FloatingSettings {
    fn default() -> Self {
        Self {
            place: FloatingPlace::default(),
            remember: true,
            raise: Raise::default(),
            snap: 12,
            drag_out: false,
            pins_over_fullscreen: true,
        }
    }
}

/// Where a floating window opens. A dialog always opens above its parent.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FloatingPlace {
    /// Where it covers the least.
    #[default]
    Free,
    /// In the center.
    Center,
    /// Around the pointer, or where it covers the least when the pointer is on
    /// another output.
    Pointer,
}

/// When a floating window comes to the front by itself.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Raise {
    /// Never.
    Never,
    /// When the user clicks on it.
    #[default]
    OnClick,
    /// When it gets the focus in any way.
    OnFocus,
}

/// The sizes that the program of a window accepts. Zero means that it did not
/// say.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Limits {
    /// The smallest size.
    pub min: Size,
    /// The largest size.
    pub max: Size,
}

impl Limits {
    /// Whether there is only one size that it accepts.
    pub(crate) fn is_fixed(self) -> bool {
        self.min == self.max && self.min.width > 0 && self.min.height > 0
    }

    pub(crate) fn apply(self, size: Size) -> Size {
        let apply = |length: i32, min: i32, max: i32| {
            let max = if max > 0 { max } else { i32::MAX };
            length.min(max).max(min).max(1)
        };
        Size {
            width: apply(size.width, self.min.width, self.max.width),
            height: apply(size.height, self.min.height, self.max.height),
        }
    }
}

/// Something that happens to a floating window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FloatCommand {
    /// Makes a window float, or tiles it. It keeps its place in the layout
    /// while it floats, and its spot while it is tiled.
    Set(Switch),
    /// Gives it a new spot.
    Place(Spot),
    /// Moves it to the right and down.
    MoveBy(Point),
    /// Drags one or two of its edges. The others stay where they are.
    ResizeBy {
        /// The left or right edge.
        x: Grip,
        /// The upper or lower edge.
        y: Grip,
        /// How far the edges move to the right and down.
        by: Point,
    },
    /// Makes it a part of the space that panels leave free, or gives it its
    /// earlier spot when it is that part already.
    Snap(Part),
    /// Moves it to the next edge of another window or of the space.
    Push(Direction),
    /// Moves one of its edges to the next one of another window or of the
    /// space.
    StretchToEdge(Direction),
    /// Puts it above the other floating windows, together with its dialogs and
    /// the windows it belongs to.
    Raise,
    /// Puts it below the other floating windows, together with its dialogs and
    /// the windows it belongs to.
    Lower,
}

/// Which edge is dragged on one axis.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Grip {
    /// Neither of them.
    #[default]
    None,
    /// The left or upper one.
    Start,
    /// The right or lower one.
    End,
}

/// How much of a window stays in reach.
const REACH: Size = Size {
    width: 48,
    height: 24,
};

/// How many windows count when a free place is looked for.
const NEIGHBORS: usize = 16;

/// How far a window is moved so that it does not hide another one.
const CASCADE: i32 = 32;

impl Spot {
    pub(crate) fn centered(size: (Length, Length)) -> Self {
        Self {
            size: Some(size),
            ..Self::default()
        }
    }

    /// The rectangle on an area. Some of it is always inside.
    pub(crate) fn resolve(self, area: Rect, natural: Option<Size>, limits: Limits) -> Rect {
        let size = match (self.size, natural) {
            (Some((width, height)), _) => Size {
                width: width.resolve(area.width(), 0),
                height: height.resolve(area.height(), 0),
            },
            (None, Some(natural)) => natural,
            (None, None) => Size {
                width: area.width() / 2,
                height: area.height() / 2,
            },
        };
        let size = limits.apply(size);
        let x = self.x.resolve(area, size.width, Axis::Horizontal);
        let y = self.y.resolve(area, size.height, Axis::Vertical);
        within_reach(Point { x, y }, size, area)
    }

    /// The same size at the place of a rectangle.
    pub(crate) fn moved_to(self, rect: Rect, area: Rect) -> Self {
        Self {
            x: Anchor::closest(rect, area, Axis::Horizontal),
            y: Anchor::closest(rect, area, Axis::Vertical),
            ..self
        }
    }
}

/// The rectangle of a size at a place, moved as far as it takes to keep a part
/// of it in the area.
pub(crate) fn within_reach(at: Point, size: Size, area: Rect) -> Rect {
    let place = |axis: Axis, at: i32, length: i32, reach: i32| {
        let reach = reach.min(length).min(area.length(axis));
        let least = area
            .start(axis)
            .saturating_add(reach)
            .saturating_sub(length);
        let most = area.start(axis) + area.length(axis) - reach;
        at.clamp(least, most.max(least))
    };
    let x = place(Axis::Horizontal, at.x, size.width, REACH.width);
    let y = place(Axis::Vertical, at.y, size.height, REACH.height);
    Rect::new(x, y, size.width, size.height)
}

/// Drags the edges of a rectangle, as far as the program accepts the size.
pub(crate) fn dragged(rect: Rect, grips: [Grip; 2], by: Point, limits: Limits) -> Rect {
    let length = |length: i32, grip, by: i32| match grip {
        Grip::None => length,
        Grip::Start => length.saturating_sub(by),
        Grip::End => length.saturating_add(by),
    };
    let wanted = limits.apply(Size {
        width: length(rect.width(), grips[0], by.x),
        height: length(rect.height(), grips[1], by.y),
    });
    let size = Size {
        width: if grips[0] == Grip::None {
            rect.width()
        } else {
            wanted.width
        },
        height: if grips[1] == Grip::None {
            rect.height()
        } else {
            wanted.height
        },
    };
    sized(rect, size, grips)
}

/// The rectangle with another size. The edge that was dragged moves, and the
/// one across from it stays.
pub(crate) fn sized(rect: Rect, size: Size, grips: [Grip; 2]) -> Rect {
    let place = |start: i32, end: i32, length: i32, grip| match grip {
        Grip::Start => end.saturating_sub(length),
        Grip::None | Grip::End => start,
    };
    let x = place(rect.left(), rect.right(), size.width, grips[0]);
    let y = place(rect.top(), rect.bottom(), size.height, grips[1]);
    Rect::new(x, y, size.width, size.height)
}

/// Puts a rectangle where it covers the others the least, and as close to the
/// center as that allows.
pub(crate) fn free_place(size: Size, area: Rect, others: &[Rect]) -> Rect {
    let others = &others[others.len().saturating_sub(NEIGHBORS)..];
    let places = |axis: Axis, length: i32| -> Vec<i32> {
        let (start, space) = (area.start(axis), area.length(axis));
        let last = start + (space - length).max(0);
        let beside = others.iter().flat_map(|other| {
            let end = other.start(axis) + other.length(axis);
            [end, other.start(axis).saturating_sub(length)]
        });
        beside
            .chain([start, start + (last - start) / 2, last])
            .filter(|place| (start..=last).contains(place))
            .collect()
    };
    let rows = places(Axis::Vertical, size.height);
    let center = area.center();
    let rank = |rect: &Rect| {
        let covered: i64 = others.iter().map(|other| rect.common(*other)).sum();
        let middle = rect.center();
        let (x, y) = (
            i64::from(middle.x - center.x),
            i64::from(middle.y - center.y),
        );
        (covered, x * x + y * y)
    };
    let best = places(Axis::Horizontal, size.width)
        .into_iter()
        .flat_map(|x| {
            rows.iter()
                .map(move |y| Rect::new(x, *y, size.width, size.height))
        })
        .min_by_key(rank);
    beside(best.unwrap_or(area), area, others)
}

/// Moves a rectangle a little when it would hide another one exactly.
pub(crate) fn beside(rect: Rect, area: Rect, others: &[Rect]) -> Rect {
    let mut at = Point {
        x: rect.left(),
        y: rect.top(),
    };
    let hides = |at: Point| {
        let mut corners = others.iter().map(|other| (other.left(), other.top()));
        corners.any(|corner| corner == (at.x, at.y))
    };
    for _ in 0..others.len() {
        if hides(at) {
            at = Point {
                x: at.x + CASCADE,
                y: at.y + CASCADE,
            };
        }
    }
    within_reach(at, rect.size(), area)
}

/// The rectangle, moved and made smaller as far as it takes to have all of it in
/// the area. The program may not accept a size that is small enough.
pub(crate) fn inside(rect: Rect, area: Rect, limits: Limits) -> Rect {
    let size = limits.apply(Size {
        width: rect.width().min(area.width()),
        height: rect.height().min(area.height()),
    });
    let place = |axis: Axis, at: i32, length: i32| {
        let start = area.start(axis);
        let last = start + (area.length(axis) - length).max(0);
        at.clamp(start, last)
    };
    let x = place(Axis::Horizontal, rect.left(), size.width);
    let y = place(Axis::Vertical, rect.top(), size.height);
    Rect::new(x, y, size.width, size.height)
}

/// Sorts windows from the lowest to the highest, with each one directly below
/// those that belong to it.
pub(crate) fn in_order(
    stack: &[WindowId],
    owner: impl Fn(WindowId) -> Option<WindowId>,
) -> Vec<WindowId> {
    let mut owned: BTreeMap<Option<WindowId>, Vec<WindowId>> = BTreeMap::new();
    for window in stack.iter().rev() {
        owned.entry(owner(*window)).or_default().push(*window);
    }
    let mut order = Vec::with_capacity(stack.len());
    let mut open = owned.remove(&None).unwrap_or_default();
    while let Some(window) = open.pop() {
        order.push(window);
        open.extend(owned.remove(&Some(window)).unwrap_or_default());
    }
    order
}

#[cfg(test)]
#[path = "floating_tests.rs"]
mod tests;
