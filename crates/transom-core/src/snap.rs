//! Halves and quarters of an output, and edges that attract floating windows.

use crate::{
    floating::Grip,
    geometry::{Axis, Point, Rect},
};

/// A half or a quarter of the space that panels and gaps leave free.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// The left half.
    Left,
    /// The right half.
    Right,
    /// The upper half.
    Upper,
    /// The lower half.
    Lower,
    /// The upper left quarter.
    UpperLeft,
    /// The upper right quarter.
    UpperRight,
    /// The lower left quarter.
    LowerLeft,
    /// The lower right quarter.
    LowerRight,
}

/// What a floating window becomes when it is dropped at the edge of an output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Zone {
    Maximized,
    Part(Part),
}

/// What attracts the edges of a window.
pub(crate) struct Lines<'a> {
    /// The space inside the gaps.
    pub(crate) area: Rect,
    /// The gap between two windows.
    pub(crate) gap: i32,
    /// The other floating windows.
    pub(crate) others: &'a [Rect],
}

impl Part {
    /// The edges at which it touches the edges of the space, the left or right
    /// one first.
    fn sides(self) -> [Grip; 2] {
        match self {
            Self::Left => [Grip::Start, Grip::None],
            Self::Right => [Grip::End, Grip::None],
            Self::Upper => [Grip::None, Grip::Start],
            Self::Lower => [Grip::None, Grip::End],
            Self::UpperLeft => [Grip::Start, Grip::Start],
            Self::UpperRight => [Grip::End, Grip::Start],
            Self::LowerLeft => [Grip::Start, Grip::End],
            Self::LowerRight => [Grip::End, Grip::End],
        }
    }

    /// The edges at which other parts begin.
    pub(crate) fn inner_edges(self) -> [Grip; 2] {
        self.sides().map(|side| match side {
            Grip::None => Grip::None,
            Grip::Start => Grip::End,
            Grip::End => Grip::Start,
        })
    }

    /// Its rectangle. Two parts that meet have the gap between them.
    pub(crate) fn resolve(self, area: Rect, gap: i32) -> Rect {
        let place = |side: Grip, axis: Axis| {
            let (start, space) = (area.start(axis), area.length(axis));
            let first = ((space - gap) / 2).max(1);
            match side {
                Grip::None => (start, space),
                Grip::Start => (start, first),
                Grip::End => {
                    let last = (space - gap - first).max(1);
                    (start + space - last, last)
                }
            }
        };
        let [x, y] = self.sides();
        let (left, width) = place(x, Axis::Horizontal);
        let (top, height) = place(y, Axis::Vertical);
        Rect::new(left, top, width, height)
    }
}

impl Zone {
    /// The one at a point of an output. The edges reach inwards by a distance.
    pub(crate) fn at(point: Point, output: Rect, distance: i32) -> Option<Self> {
        let near = |axis: Axis, at: i32, distance: i32| {
            let from_start = at.saturating_sub(output.start(axis));
            if from_start < distance {
                Grip::Start
            } else if from_start >= output.length(axis) - distance {
                Grip::End
            } else {
                Grip::None
            }
        };
        let x = near(Axis::Horizontal, point.x, distance);
        let corner = near(Axis::Vertical, point.y, output.height() / 4);
        let part = match (x, corner) {
            (Grip::Start, Grip::Start) => Part::UpperLeft,
            (Grip::Start, Grip::None) => Part::Left,
            (Grip::Start, Grip::End) => Part::LowerLeft,
            (Grip::End, Grip::Start) => Part::UpperRight,
            (Grip::End, Grip::None) => Part::Right,
            (Grip::End, Grip::End) => Part::LowerRight,
            (Grip::None, _) => match near(Axis::Vertical, point.y, distance) {
                Grip::Start => return Some(Self::Maximized),
                Grip::End => Part::Lower,
                Grip::None => return None,
            },
        };
        Some(Self::Part(part))
    }
}

impl Lines<'_> {
    /// How far a rectangle is pulled so that one of its edges on each axis
    /// meets a line that is at most `distance` away. Of a window that is
    /// resized, only the edges that are dragged count.
    pub(crate) fn pull(&self, rect: Rect, grips: Option<[Grip; 2]>, distance: i32) -> Point {
        let pull = |axis: Axis, grip: Option<Grip>| {
            let edges: &[Grip] = match grip {
                None => &[Grip::Start, Grip::End],
                Some(Grip::None) => &[],
                Some(Grip::Start) => &[Grip::Start],
                Some(Grip::End) => &[Grip::End],
            };
            let ways = edges
                .iter()
                .flat_map(|edge| self.ways(rect, axis, *edge, distance));
            let ways = ways.filter(|way| way.abs() <= distance);
            ways.min_by_key(|way| way.abs()).unwrap_or(0)
        };
        Point {
            x: pull(Axis::Horizontal, grips.map(|[x, _]| x)),
            y: pull(Axis::Vertical, grips.map(|[_, y]| y)),
        }
    }

    /// How far it is from an edge of a rectangle to the next line outside of
    /// it. This is zero when there is none.
    pub(crate) fn next(&self, rect: Rect, axis: Axis, edge: Grip) -> i32 {
        let ways = self.ways(rect, axis, edge, 0);
        let ways = ways.filter(|way| match edge {
            Grip::None => false,
            Grip::Start => *way < 0,
            Grip::End => *way > 0,
        });
        ways.min_by_key(|way| way.abs()).unwrap_or(0)
    }

    /// The ways from an edge to all lines for it: the edge of the space, and
    /// the edges of windows that are beside the rectangle or almost are.
    fn ways(&self, rect: Rect, axis: Axis, edge: Grip, distance: i32) -> impl Iterator<Item = i32> {
        let end = |rect: Rect, axis| rect.start(axis) + rect.length(axis);
        let (across, reach) = (axis.other(), distance.saturating_add(self.gap));
        let is_beside = move |other: &&Rect| {
            other.start(across) < end(rect, across).saturating_add(reach)
                && rect.start(across) < end(**other, across).saturating_add(reach)
        };
        let beside = self.others.iter().filter(is_beside);
        let (from, area, gap) = (
            if edge == Grip::Start {
                rect.start(axis)
            } else {
                end(rect, axis)
            },
            self.area,
            self.gap,
        );
        let last = if edge == Grip::Start {
            area.start(axis)
        } else {
            end(area, axis)
        };
        let lines = beside.flat_map(move |other| match edge {
            Grip::Start => [end(*other, axis).saturating_add(gap), other.start(axis)],
            _ => [other.start(axis).saturating_sub(gap), end(*other, axis)],
        });
        lines
            .chain([last])
            .map(move |line| line.saturating_sub(from))
    }
}

#[cfg(test)]
#[path = "snap_tests.rs"]
mod tests;
