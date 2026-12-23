//! Logical geometry in whole numbers.

const LIMIT: i32 = 1 << 24;

/// A place in logical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Point {
    /// The distance to the right.
    pub x: i32,
    /// The distance downward.
    pub y: i32,
}

/// A size in logical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Size {
    /// The number of columns.
    pub width: i32,
    /// The number of rows.
    pub height: i32,
}

/// The way in which things stand beside each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Axis {
    /// From left to right.
    Horizontal,
    /// From top to bottom.
    Vertical,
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

/// A rectangle in logical pixels. The right and the bottom edge are not part
/// of it, so two neighbors share an edge without sharing a pixel.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

impl Rect {
    /// Creates a rectangle. A negative size counts as none, and every edge is
    /// moved into the range that the model can calculate with, which reaches
    /// about 16 million pixels in each direction.
    pub fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        let (left, right) = edges(x, width);
        let (top, bottom) = edges(y, height);
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    /// The first column of pixels.
    pub fn left(self) -> i32 {
        self.left
    }

    /// The first row of pixels.
    pub fn top(self) -> i32 {
        self.top
    }

    /// The first column of pixels to the right of the rectangle.
    pub fn right(self) -> i32 {
        self.right
    }

    /// The first row of pixels below the rectangle.
    pub fn bottom(self) -> i32 {
        self.bottom
    }

    /// The number of columns.
    pub fn width(self) -> i32 {
        self.right - self.left
    }

    /// The number of rows.
    pub fn height(self) -> i32 {
        self.bottom - self.top
    }

    /// Whether it has no pixel.
    pub fn is_empty(self) -> bool {
        self.width() == 0 || self.height() == 0
    }

    /// Whether a point is in it.
    pub fn contains(self, point: Point) -> bool {
        (self.left..self.right).contains(&point.x) && (self.top..self.bottom).contains(&point.y)
    }

    /// Whether both have a pixel in common.
    pub fn overlaps(self, other: Self) -> bool {
        self.left.max(other.left) < self.right.min(other.right)
            && self.top.max(other.top) < self.bottom.min(other.bottom)
    }

    /// Moves every edge inward. Nothing is left when it is too small.
    pub fn shrink(self, by: i32) -> Self {
        let by = by.clamp(0, LIMIT);
        let width = (self.width() - 2 * by).max(0);
        let height = (self.height() - 2 * by).max(0);
        Self::new(self.left + by, self.top + by, width, height)
    }

    /// Divides it by weight, with a gap between two parts. The parts and the
    /// gaps cover it exactly.
    ///
    /// When it is too short for that, the gaps are left out and every part
    /// still gets one pixel. The last ones may then lie outside.
    pub fn split(self, axis: Axis, gap: i32, weights: &[u32]) -> Split {
        let (start, length) = match axis {
            Axis::Horizontal => (self.left, self.width()),
            Axis::Vertical => (self.top, self.height()),
        };
        let count = weights.len() as i64;
        let gaps = i64::from(gap.max(0)) * (count - 1).max(0);
        let fits = i64::from(length) >= gaps + count;
        let (gap, space) = if fits {
            (gap.max(0), length - gaps as i32)
        } else {
            (0, length)
        };
        let mut from = start;
        let mut parts = Vec::with_capacity(weights.len());
        for length in shares(space, weights) {
            let part = match axis {
                Axis::Horizontal => Self::new(from, self.top, length, self.height()),
                Axis::Vertical => Self::new(self.left, from, self.width(), length),
            };
            from = from.saturating_add(length).saturating_add(gap);
            parts.push(part);
        }
        Split { parts, fits }
    }
}

/// The rectangle that is closest in a direction. One that lies straight ahead
/// comes before one that does not.
pub(crate) fn nearest<T>(
    from: Rect,
    direction: Direction,
    others: impl Iterator<Item = (T, Rect)>,
) -> Option<T> {
    let rank = |to: Rect| {
        let distance = match direction {
            Direction::Left => from.left - to.right,
            Direction::Right => to.left - from.right,
            Direction::Up => from.top - to.bottom,
            Direction::Down => to.top - from.bottom,
        };
        let aside = match direction {
            Direction::Left | Direction::Right => (from.top - to.bottom).max(to.top - from.bottom),
            Direction::Up | Direction::Down => (from.left - to.right).max(to.left - from.right),
        };
        (distance >= 0).then_some((aside >= 0, distance, aside))
    };
    others
        .filter_map(|(item, rect)| Some((rank(rect)?, item)))
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, item)| item)
}

/// Divides a length by weight. Every part gets at least one, also when there
/// is not enough for that, and otherwise they add up to the whole.
pub(crate) fn shares(length: i32, weights: &[u32]) -> Vec<i32> {
    let spare = (i64::from(length) - weights.len() as i64).max(0);
    let weights = weights.iter().map(|weight| i64::from(*weight).max(1));
    let total: i64 = weights.clone().sum();
    let mut before = 0;
    let mut given = 0;
    let parts = weights.map(|weight| {
        before += weight;
        let until = (i128::from(spare) * i128::from(before) / i128::from(total)) as i64;
        let part = until - given + 1;
        given = until;
        part as i32
    });
    parts.collect()
}

/// The parts of a rectangle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Split {
    /// The parts in their order.
    pub parts: Vec<Rect>,
    /// Whether there was room for all of them with their gaps.
    pub fits: bool,
}

fn edges(start: i32, length: i32) -> (i32, i32) {
    let end = start.saturating_add(length.max(0));
    (start.clamp(-LIMIT, LIMIT), end.clamp(-LIMIT, LIMIT))
}

#[cfg(test)]
#[path = "geometry_tests.rs"]
mod tests;
