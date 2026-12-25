//! What shows the picture.

use std::{os::fd::OwnedFd, time::Duration};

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

/// How a frame has to be made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Way {
    /// The display may put the pictures of clients together itself, as far as
    /// it can. Only what changed is drawn.
    Any,
    /// The renderer puts everything together and draws what changed.
    Drawn,
    /// The renderer draws everything again.
    Complete,
}

/// How long it takes to draw a frame.
#[derive(Debug)]
pub(crate) enum Work {
    /// Nobody knows, or nothing was drawn.
    Unknown,
    /// It is finished after this time.
    Took(Duration),
    /// It is finished when this can be read.
    Until(OwnedFd),
}

/// A frame that a display accepted.
#[derive(Debug)]
pub(crate) struct Accepted {
    /// The number of pixels that were drawn. There are none when the display
    /// took all pictures from clients or kept those it had.
    pub(crate) pixels: u64,
    pub(crate) work: Work,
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

    /// Makes a frame and hands it to the display. The elements go from the
    /// topmost one to the lowest. Returns nothing when the display shows that
    /// frame already.
    pub(crate) fn present(
        &mut self,
        output: &Output,
        damage: &mut OutputDamageTracker,
        elements: &[Element<'_>],
        way: Way,
        (now, schedule): (Duration, &Schedule),
    ) -> Result<Option<Accepted>, DrawError> {
        match self {
            Self::Headless(memory) => {
                let frame = memory.present(output, damage, elements, way)?;
                let mut until = schedule.next_refresh(now + frame.work);
                for _ in 0..frame.late {
                    until = schedule.next_refresh(until);
                }
                Ok(Some(Accepted {
                    pixels: frame.pixels,
                    work: match frame.pixels {
                        0 => Work::Unknown,
                        _ => Work::Took(frame.work),
                    },
                    until: Some(until),
                }))
            }
            Self::Nested(nested) => Ok(Some(Accepted {
                pixels: nested.present(output, damage, elements, way == Way::Complete)?,
                work: Work::Unknown,
                until: None,
            })),
            Self::Displays(displays) => displays.present(output, elements, way, now),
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
