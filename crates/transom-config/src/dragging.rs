//! What happens while something is dragged out of a window.

use std::time::Duration;

use serde::Deserialize;

/// The settings for dragging things from one window to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dragging {
    /// How far the edges of an output reach inwards, in logical pixels.
    pub edge: u16,
    /// How long the pointer stays at the left or right edge before the view
    /// moves.
    pub scroll_after: Duration,
    /// How far the view moves in a second at most, in logical pixels.
    pub scroll_speed: u16,
    /// How long the pointer stays at the upper or lower edge before each change
    /// of the workspace.
    pub switch_after: Duration,
    /// How long the pointer stays over a window before that one comes to the
    /// front.
    pub raise_after: Option<Duration>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Source {
    edge: u16,
    scroll_after_ms: u64,
    scroll_speed: u16,
    switch_after_ms: u64,
    raise_after_ms: Option<u64>,
}

impl From<Source> for Dragging {
    fn from(source: Source) -> Self {
        Self {
            edge: source.edge,
            scroll_after: Duration::from_millis(source.scroll_after_ms),
            scroll_speed: source.scroll_speed,
            switch_after: Duration::from_millis(source.switch_after_ms),
            raise_after: source.raise_after_ms.map(Duration::from_millis),
        }
    }
}
