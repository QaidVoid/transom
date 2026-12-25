//! What shows the picture.

use std::time::Duration;

use smithay::{
    backend::renderer::{damage::OutputDamageTracker, gles::GlesRenderer},
    output::Output,
    utils::Transform,
};

use crate::{
    displays::Displays,
    memory::Memory,
    nested::Nested,
    render::{DrawError, Element},
    schedule::Schedule,
};

/// The place where the pictures go, together with the renderer that draws them.
#[derive(Debug)]
pub(crate) enum Backend {
    /// Nobody sees the pictures.
    Headless(Box<Memory>),
    /// A window in another session.
    Nested(Box<Nested>),
    /// The monitors of this machine.
    Displays(Box<Displays>),
}

/// A frame that a display accepted.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Accepted {
    /// The number of pixels that were drawn.
    pub(crate) pixels: u64,
    /// When the frame appears. Without it, the display says so later.
    pub(crate) until: Option<Duration>,
}

impl Backend {
    pub(crate) fn renderer(&mut self) -> &mut GlesRenderer {
        match self {
            Self::Headless(memory) => &mut memory.renderer,
            Self::Nested(nested) => nested.renderer(),
            Self::Displays(displays) => displays.renderer(),
        }
    }

    /// How the picture lies in the buffers.
    pub(crate) fn transform(&self) -> Transform {
        match self {
            Self::Headless(_) | Self::Displays(_) => Transform::Normal,
            Self::Nested(_) => Transform::Flipped180,
        }
    }

    /// Whether a frame can be drawn now. When it cannot, this asks the display
    /// to say when it can.
    pub(crate) fn is_ready(&self) -> bool {
        match self {
            Self::Headless(_) => true,
            Self::Nested(nested) => nested.is_ready(),
            Self::Displays(displays) => displays.is_ready(),
        }
    }

    /// Draws what changed and hands it to the display. The elements go from
    /// the topmost one to the lowest. Everything is drawn when `is_complete`.
    pub(crate) fn present(
        &mut self,
        output: &Output,
        damage: &mut OutputDamageTracker,
        elements: &[Element<'_>],
        is_complete: bool,
        (now, schedule): (Duration, &Schedule),
    ) -> Result<Accepted, DrawError> {
        match self {
            Self::Headless(memory) => {
                let (pixels, late) = memory.present(output, damage, elements, is_complete)?;
                let mut until = schedule.next_refresh(now);
                for _ in 0..late {
                    until = schedule.next_refresh(until);
                }
                Ok(Accepted {
                    pixels,
                    until: Some(until),
                })
            }
            Self::Nested(nested) => Ok(Accepted {
                pixels: nested.present(output, damage, elements, is_complete)?,
                until: None,
            }),
            Self::Displays(displays) => {
                let pixels = displays.present(output, elements, is_complete)?;
                Ok(Accepted {
                    pixels: pixels.unwrap_or(0),
                    until: pixels.is_none().then(|| schedule.next_refresh(now)),
                })
            }
        }
    }

    /// Notes that the frame which was on the way is visible.
    pub(crate) fn show(&mut self, output: &Output) {
        match self {
            Self::Headless(memory) => memory.show(output),
            Self::Nested(_) | Self::Displays(_) => {}
        }
    }
}
