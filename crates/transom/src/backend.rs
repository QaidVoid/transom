//! What shows the picture.

use std::{os::fd::OwnedFd, time::Duration};

use smithay::{
    backend::{
        drm::DrmError,
        renderer::{damage::OutputDamageTracker, element::Id, gles::GlesRenderer},
    },
    output::Output,
    utils::Transform,
    wayland::dmabuf::DmabufFeedback,
};

use crate::{
    displays::Displays,
    gl::CreateError,
    memory::Memory,
    monitors::{Head, Lit},
    nested::Nested,
    render::{DrawError, Element},
    schedule::Schedule,
    switching::Pictures,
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
    /// It is as long as the GPU works on it.
    Measured,
}

/// A frame that a display accepted.
#[derive(Debug)]
pub(crate) struct Accepted {
    /// The number of pixels that were drawn. There are none when the display
    /// took all pictures from clients or kept those it had.
    pub(crate) pixels: u64,
    pub(crate) work: Work,
    /// This can be read once the GPU is done with the frame. Until then it reads
    /// the buffers of clients. When this is missing, it is done.
    pub(crate) finished: Option<OwnedFd>,
    /// The elements that the display reads from the buffers of clients.
    pub(crate) direct: Vec<Id>,
    /// When the frame appears. Without it, the display says so later.
    pub(crate) until: Option<Duration>,
}

/// The reasons why nothing can be shown yet.
#[derive(Debug, thiserror::Error)]
pub(crate) enum RecoverError {
    /// There is no new renderer.
    #[error("there is no new renderer")]
    Renderer(#[from] CreateError),
    /// The monitors do not listen to this session.
    #[error("the graphics card cannot be used")]
    Card(#[from] DrmError),
    /// The simulated display is not ready.
    #[error("the display is not ready")]
    NotReady,
}

impl Backend {
    /// What a client that fills an output should know about memory. There is
    /// nothing when the output reads none itself.
    pub(crate) fn offer(&self, output: &Output) -> Option<&DmabufFeedback> {
        match self {
            Self::Headless(memory) => memory.offer(output),
            Self::Nested(_) => None,
            Self::Displays(displays) => displays.offer(output),
        }
    }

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

    /// The monitors that are connected, when they can be changed now. Otherwise
    /// this returns nothing. A window of another session is no monitor.
    pub(crate) fn heads(&mut self) -> Option<Vec<Head>> {
        match self {
            Self::Headless(memory) => memory.is_ready().then(|| memory.heads()),
            Self::Nested(_) => Some(Vec::new()),
            Self::Displays(displays) => displays.is_ready().then(|| displays.heads()),
        }
    }

    /// Whether exactly these monitors can show something at the same time. This
    /// changes nothing.
    pub(crate) fn test(&mut self, wanted: &[Lit]) -> bool {
        match self {
            Self::Headless(memory) => memory.test(wanted),
            Self::Nested(_) => false,
            Self::Displays(displays) => displays.test(wanted),
        }
    }

    /// Lets a monitor show something. Returns whether that worked.
    pub(crate) fn turn_on(&mut self, output: &Output, lit: &Lit, pictures: &Pictures<'_>) -> bool {
        match self {
            Self::Headless(memory) => memory.turn_on(output, lit),
            Self::Nested(_) => false,
            Self::Displays(displays) => displays.turn_on(output, lit, pictures),
        }
    }

    /// Gives a monitor another mode. Returns whether that worked. If not, it has
    /// the mode before.
    pub(crate) fn set_mode(&mut self, output: &Output, lit: &Lit, pictures: &Pictures<'_>) -> bool {
        match self {
            Self::Headless(memory) => memory.set_mode(output, lit),
            Self::Nested(_) => false,
            Self::Displays(displays) => displays.set_mode(output, lit, pictures),
        }
    }

    /// Lets a monitor show nothing any more.
    pub(crate) fn turn_off(&mut self, output: &Output, pictures: &Pictures<'_>) {
        match self {
            Self::Headless(memory) => memory.remove(output),
            Self::Nested(_) => {}
            Self::Displays(displays) => displays.turn_off(output, pictures),
        }
    }

    /// Whether an output can sleep. A window of another session cannot.
    pub(crate) fn can_darken(&self) -> bool {
        !matches!(self, Self::Nested(_))
    }

    /// Lets a monitor sleep until its next frame.
    pub(crate) fn darken(&mut self, output: &Output) {
        match self {
            Self::Headless(memory) => memory.darken(output),
            Self::Nested(_) => {}
            Self::Displays(displays) => displays.darken(output),
        }
    }

    /// How many steps from dark to bright an output has. A window of another
    /// session has no colors of its own.
    pub(crate) fn color_steps(&mut self, output: &Output) -> Option<u32> {
        match self {
            Self::Headless(memory) => memory.color_steps(output),
            Self::Nested(_) => None,
            Self::Displays(displays) => displays.color_steps(output),
        }
    }

    /// Changes how bright an output shows every step of red, green and blue.
    /// Without a table it shows them as they are. Returns whether that worked.
    pub(crate) fn set_colors(&mut self, output: &Output, table: Option<&[u16]>) -> bool {
        match self {
            Self::Headless(memory) => memory.set_colors(output, table),
            Self::Nested(_) => table.is_none(),
            Self::Displays(displays) => displays.set_colors(output, table),
        }
    }

    /// Leaves the display to another session.
    pub(crate) fn pause(&mut self) {
        match self {
            Self::Headless(memory) => memory.pause(),
            Self::Nested(_) => {}
            Self::Displays(displays) => displays.pause(),
        }
    }

    /// Whether the GPU forgot what the renderer made. A window in another
    /// session cannot get that back, so its session ends.
    pub(crate) fn is_lost(&mut self) -> bool {
        match self {
            Self::Headless(memory) => memory.is_lost(),
            Self::Nested(_) => false,
            Self::Displays(displays) => displays.is_lost(),
        }
    }

    /// Takes the display back and makes a new renderer if the old one is lost.
    /// Every output is black until its next frame then.
    ///
    /// # Errors
    ///
    /// Fails when this does not work yet.
    pub(crate) fn recover(&mut self) -> Result<(), RecoverError> {
        match self {
            Self::Headless(memory) => memory.recover(),
            Self::Nested(_) => Ok(()),
            Self::Displays(displays) => displays.recover(),
        }
    }

    /// Repairs the connection to monitors that lost it.
    pub(crate) fn mend(&mut self) {
        if let Self::Displays(displays) = self {
            displays.mend();
        }
    }

    /// Whether a person can see the outputs, unless the monitors sleep. A window
    /// that takes no frame at present still shows the last one.
    pub(crate) fn is_seen(&self) -> bool {
        match self {
            Self::Headless(memory) => memory.is_ready(),
            Self::Nested(_) => true,
            Self::Displays(displays) => displays.is_ready(),
        }
    }

    /// Whether a frame can be drawn now. When it cannot, this asks the display
    /// to say when it can.
    pub(crate) fn is_ready(&self) -> bool {
        match self {
            Self::Headless(memory) => memory.is_ready(),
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
                    finished: frame.finished,
                    direct: frame.direct,
                    until: Some(until),
                }))
            }
            Self::Nested(nested) => {
                let is_complete = way == Way::Complete;
                let (pixels, finished) = nested.present(output, damage, elements, is_complete)?;
                Ok(Some(Accepted {
                    pixels,
                    work: Work::Unknown,
                    finished,
                    direct: Vec::new(),
                    until: None,
                }))
            }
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
