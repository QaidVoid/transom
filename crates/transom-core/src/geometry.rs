//! Logical geometry in whole numbers.

const LIMIT: i32 = 1 << 24;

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
}

fn edges(start: i32, length: i32) -> (i32, i32) {
    let end = start.saturating_add(length.max(0));
    (start.clamp(-LIMIT, LIMIT), end.clamp(-LIMIT, LIMIT))
}

#[cfg(test)]
#[path = "geometry_tests.rs"]
mod tests;
