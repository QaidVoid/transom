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

impl Axis {
    /// The one across it.
    pub fn other(self) -> Self {
        match self {
            Self::Horizontal => Self::Vertical,
            Self::Vertical => Self::Horizontal,
        }
    }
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

    /// The width and the height.
    pub fn size(self) -> Size {
        Size {
            width: self.width(),
            height: self.height(),
        }
    }

    /// The left or the upper edge.
    pub fn start(self, axis: Axis) -> i32 {
        match axis {
            Axis::Horizontal => self.left,
            Axis::Vertical => self.top,
        }
    }

    /// The width or the height.
    pub fn length(self, axis: Axis) -> i32 {
        match axis {
            Axis::Horizontal => self.width(),
            Axis::Vertical => self.height(),
        }
    }

    /// The point in the middle.
    pub fn center(self) -> Point {
        Point {
            x: self.left + self.width() / 2,
            y: self.top + self.height() / 2,
        }
    }

    /// Whether it has no pixel.
    pub fn is_empty(self) -> bool {
        self.width() == 0 || self.height() == 0
    }

    /// Whether a point is in it.
    pub fn contains(self, point: Point) -> bool {
        (self.left..self.right).contains(&point.x) && (self.top..self.bottom).contains(&point.y)
    }

    /// How many pixels both have in common.
    pub fn common(self, other: Self) -> i64 {
        let width = self.right.min(other.right) - self.left.max(other.left);
        let height = self.bottom.min(other.bottom) - self.top.max(other.top);
        i64::from(width.max(0)) * i64::from(height.max(0))
    }

    /// Whether both have a pixel in common.
    pub fn overlaps(self, other: Self) -> bool {
        self.common(other) > 0
    }

    /// Moves every edge inward. Nothing is left when it is too small.
    pub fn shrink(self, by: i32) -> Self {
        let by = by.clamp(0, LIMIT);
        let width = (self.width() - 2 * by).max(0);
        let height = (self.height() - 2 * by).max(0);
        Self::new(self.left + by, self.top + by, width, height)
    }

    /// Divides it by weight and smallest length, with a gap between two parts. The parts and the
    /// gaps cover it exactly.
    ///
    /// When it is too short for that, the gaps are left out and every part
    /// still gets one pixel. The last ones may then lie outside.
    pub fn split(self, axis: Axis, gap: i32, shares: &[Share]) -> Split {
        let (start, length) = match axis {
            Axis::Horizontal => (self.left, self.width()),
            Axis::Vertical => (self.top, self.height()),
        };
        let count = shares.len() as i64;
        let gaps = i64::from(gap.max(0)) * (count - 1).max(0);
        let fits = i64::from(length) >= gaps + count;
        let (gap, space) = if fits {
            (gap.max(0), length - gaps as i32)
        } else {
            (0, length)
        };
        let mut from = start;
        let mut parts = Vec::with_capacity(shares.len());
        for length in divide(space, shares) {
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
        let offset = match direction {
            Direction::Left | Direction::Right => to.top - from.top,
            Direction::Up | Direction::Down => to.left - from.left,
        };
        (distance >= 0).then_some((aside >= 0, distance, aside.max(0), offset.abs()))
    };
    others
        .filter_map(|(item, rect)| Some((rank(rect)?, item)))
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, item)| item)
}

/// The rectangle whose center is closest in a direction. Unlike [`nearest`],
/// this finds one that overlaps.
pub(crate) fn nearest_center<T>(
    from: Rect,
    direction: Direction,
    others: impl Iterator<Item = (T, Rect)>,
) -> Option<T> {
    let from = from.center();
    let rank = |to: Rect| {
        let to = to.center();
        let (x, y) = (i64::from(to.x - from.x), i64::from(to.y - from.y));
        let (ahead, aside) = match direction {
            Direction::Left => (-x, y),
            Direction::Right => (x, y),
            Direction::Up => (-y, x),
            Direction::Down => (y, x),
        };
        (ahead > 0 && ahead >= aside.abs() / 2).then_some(ahead + aside.abs() * 2)
    };
    others
        .filter_map(|(item, rect)| Some((rank(rect)?, item)))
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, item)| item)
}

/// What a part gets of a length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Share {
    /// Its weight among the others.
    pub weight: u32,
    /// The length that it needs. It is ignored when there is not enough for
    /// all of them.
    pub min: Option<i32>,
}

impl From<u32> for Share {
    fn from(weight: u32) -> Self {
        Self { weight, min: None }
    }
}

/// Divides a length. Every part gets at least one, also when there is not
/// enough for that, and otherwise they add up to the whole. A part that would
/// be too short gets what it needs first, and the others share the rest again.
pub(crate) fn divide(length: i32, shares: &[Share]) -> Vec<i32> {
    let min = |share: &Share| i64::from(share.min.unwrap_or(1).max(1));
    let length = i64::from(length);
    let respects_min = shares.iter().map(min).sum::<i64>() <= length;
    let mut is_short = vec![false; shares.len()];
    loop {
        let short = shares.iter().zip(&is_short).filter(|(_, short)| **short);
        let left = length - short.map(|(share, _)| min(share)).sum::<i64>();
        let mut parts = by_weight(left, shares, |index| !is_short[index]);
        let mut is_done = true;
        for ((part, share), is_short) in parts.iter_mut().zip(shares).zip(&mut is_short) {
            if *is_short {
                *part = min(share);
            } else if respects_min && *part < min(share) {
                (*is_short, is_done) = (true, false);
            }
        }
        if is_done {
            return parts.into_iter().map(|part| part as i32).collect();
        }
    }
}

/// Divides a length among some of the parts, and gives the others nothing.
fn by_weight(length: i64, shares: &[Share], takes_part: impl Fn(usize) -> bool) -> Vec<i64> {
    let weight = |index: usize| match takes_part(index) {
        true => i128::from(shares[index].weight.max(1)),
        false => 0,
    };
    let count = (0..shares.len()).filter(|index| takes_part(*index)).count();
    let spare = i128::from((length - count as i64).max(0));
    let total: i128 = (0..shares.len()).map(weight).sum();
    let (mut before, mut given) = (0, 0);
    let parts = (0..shares.len()).map(|index| {
        if !takes_part(index) {
            return 0;
        }
        before += weight(index);
        let until = (spare * before * 2 + total) / (total * 2);
        let part = until - given + 1;
        given = until;
        part as i64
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
