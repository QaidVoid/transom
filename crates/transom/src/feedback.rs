//! Tells clients when their content was seen.
//!
//! A client asks about the content of one commit. The question stays with that
//! content until it was shown or something newer replaced it.

use std::{cell::RefCell, time::Duration};

use smithay::{
    backend::renderer::{
        element::Id,
        utils::{CommitCounter, RendererSurfaceStateUserData},
    },
    output::Output,
    reexports::{
        wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::Kind,
        wayland_server::{Resource, Weak, protocol::wl_surface::WlSurface},
    },
    wayland::{
        compositor::{SurfaceData, with_states},
        presentation::{PresentationFeedbackCachedState, PresentationFeedbackCallback, Refresh},
    },
};

/// The questions about the present content of a surface.
#[derive(Debug, Default)]
struct Waiting {
    content: Option<CommitCounter>,
    questions: Vec<PresentationFeedbackCallback>,
}

fn discard(questions: &mut Vec<PresentationFeedbackCallback>) {
    for question in questions.drain(..) {
        question.discarded();
    }
}

fn waiting(states: &SurfaceData) -> &RefCell<Waiting> {
    states
        .data_map
        .insert_if_missing(RefCell::<Waiting>::default);
    states
        .data_map
        .get()
        .expect("it was inserted on this thread")
}

/// Takes in what a client asked with the commit that was just applied.
pub(crate) fn collect(states: &SurfaceData) {
    let content = states
        .data_map
        .get::<RendererSurfaceStateUserData>()
        .and_then(|state| state.lock().ok())
        .map(|state| state.current_commit());
    let mut waiting = waiting(states).borrow_mut();
    if waiting.content != content {
        discard(&mut waiting.questions);
        waiting.content = content;
    }
    let mut asked = states.cached_state.get::<PresentationFeedbackCachedState>();
    waiting.questions.append(&mut asked.current().callbacks);
}

/// Answers everything about a surface that is gone.
pub(crate) fn forget(surface: &WlSurface) {
    with_states(surface, |states| {
        discard(&mut waiting(states).borrow_mut().questions);
    });
}

/// How a frame became visible.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sight {
    pub(crate) at: Duration,
    /// How many refreshes the display has counted, or zero when it does not
    /// count them.
    pub(crate) sequence: u64,
    /// What is known about it.
    pub(crate) kind: Kind,
}

impl Sight {
    /// A frame for which only the time is known.
    pub(crate) fn at(at: Duration) -> Self {
        Self {
            at,
            sequence: 0,
            kind: Kind::empty(),
        }
    }
}

/// The questions about content that is on its way to a display.
///
/// Those that are still open when this is dropped learn that the content was
/// never shown.
#[derive(Debug)]
pub(crate) struct Submitted {
    surface: Weak<WlSurface>,
    questions: Vec<PresentationFeedbackCallback>,
}

impl Submitted {
    /// Takes the questions of a surface, if there are any.
    pub(crate) fn take(surface: &WlSurface, states: &SurfaceData) -> Option<Self> {
        let mut waiting = waiting(states).borrow_mut();
        if waiting.questions.is_empty() {
            return None;
        }
        Some(Self {
            surface: surface.downgrade(),
            questions: std::mem::take(&mut waiting.questions),
        })
    }

    /// The content appeared on `output`. `direct` are the elements that the
    /// display read from the buffers of clients.
    pub(crate) fn shown(mut self, output: &Output, sight: Sight, refresh: Duration, direct: &[Id]) {
        let Sight {
            at,
            sequence,
            mut kind,
        } = sight;
        if let Ok(surface) = self.surface.upgrade()
            && direct.contains(&Id::from_wayland_resource(&surface))
        {
            kind |= Kind::ZeroCopy;
        }
        for question in self.questions.drain(..) {
            question.presented(output, at, Refresh::Fixed(refresh), sequence, kind);
        }
    }

    /// The display did not take the content. The questions wait for the next
    /// try.
    pub(crate) fn refused(mut self) {
        let Ok(surface) = self.surface.upgrade() else {
            return;
        };
        with_states(&surface, |states| {
            let mut waiting = waiting(states).borrow_mut();
            waiting.questions.append(&mut self.questions);
        });
    }
}

impl Drop for Submitted {
    fn drop(&mut self) {
        discard(&mut self.questions);
    }
}
