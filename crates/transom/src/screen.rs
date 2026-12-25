//! An output with everything that lives as long as its frames.

use std::time::Duration;

use smithay::{
    backend::{
        SwapBuffersError,
        renderer::{
            damage::OutputDamageTracker,
            element::{Id, RenderElementStates},
        },
    },
    output::Output,
    reexports::wayland_server::{
        backend::GlobalId,
        protocol::{wl_callback::WlCallback, wl_surface::WlSurface},
    },
    utils::{Logical, Rectangle, Transform},
    wayland::compositor::{
        SurfaceAttributes, SurfaceData, TraversalAction, with_surface_tree_downward,
    },
};
use tracing::{debug, warn};
use transom_core::OutputId;

use crate::{
    backend::Backend,
    feedback::Submitted,
    render::{self, DrawError, Element},
    schedule::{End, Schedule},
    targets::Targets,
};

/// The time between two frames of an output that does not say it.
const USUAL_REFRESH: Duration = Duration::from_nanos(16_666_667);

/// How often a surface that nobody can see may draw.
const HIDDEN_REFRESH: Duration = Duration::from_secs(1);

/// What became of the frames of an output since it appeared.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// Frames that were drawn and accepted by the display.
    pub drawn: u64,
    /// Frames that were not drawn, because they would have looked the same.
    pub skipped: u64,
    /// Frames that failed or that the display did not take.
    pub refused: u64,
    /// Refreshes that passed while a finished frame should have been visible.
    pub missed: u64,
    /// Pixels in all drawn frames that were drawn again.
    pub pixels: u64,
}

#[derive(Debug)]
pub(crate) struct Screen {
    pub(crate) id: OutputId,
    pub(crate) output: Output,
    pub(crate) global: GlobalId,
    pub(crate) counts: Counts,
    schedule: Schedule,
    changes: OutputDamageTracker,
    drawing: OutputDamageTracker,
    seen: Option<RenderElementStates>,
    is_retry: bool,
    callbacks: Vec<WlCallback>,
    feedback: Vec<Submitted>,
    hidden_until: Option<Duration>,
    /// What the pointer can hit in the frame that is visible.
    targets: Targets,
    /// The same for the frame that comes next.
    coming: Targets,
    is_coming: bool,
}

impl Screen {
    pub(crate) fn new(
        id: OutputId,
        output: Output,
        global: GlobalId,
        transform: Transform,
    ) -> Self {
        let (size, scale) = render::extent(&output);
        Self {
            id,
            schedule: Schedule::new(refresh(&output)),
            changes: OutputDamageTracker::new(size, scale, Transform::Normal),
            drawing: OutputDamageTracker::new(size, scale, transform),
            output,
            global,
            counts: Counts::default(),
            seen: None,
            is_retry: false,
            callbacks: Vec::new(),
            feedback: Vec::new(),
            hidden_until: None,
            targets: Targets::default(),
            coming: Targets::default(),
            is_coming: false,
        }
    }

    /// Follows a new mode or scale of the output.
    pub(crate) fn fit(&mut self, transform: Transform) {
        let (size, scale) = render::extent(&self.output);
        self.changes = OutputDamageTracker::new(size, scale, Transform::Normal);
        self.drawing = OutputDamageTracker::new(size, scale, transform);
        self.schedule.set_refresh(refresh(&self.output));
        self.schedule.change();
    }

    /// The place among the other outputs, in logical pixels.
    pub(crate) fn bounds(&self) -> Rectangle<f64, Logical> {
        render::bounds(&self.output)
    }

    pub(crate) fn scale(&self) -> f64 {
        render::extent(&self.output).1
    }

    /// What the pointer can hit in the frame that is visible.
    pub(crate) fn targets(&self) -> &Targets {
        &self.targets
    }

    /// What the pointer can hit in the next frame. This has to be filled
    /// before every call of [`draw`](Self::draw).
    pub(crate) fn coming_targets(&mut self) -> &mut Targets {
        self.is_coming = true;
        self.coming.start(render::extent(&self.output).1);
        &mut self.coming
    }

    pub(crate) fn change(&mut self) {
        self.schedule.change();
    }

    pub(crate) fn is_due(&self) -> bool {
        self.schedule.is_due()
    }

    pub(crate) fn is_idle(&self) -> bool {
        self.schedule.is_idle()
    }

    /// Draws everything again, because the display forgot what it had.
    pub(crate) fn start_over(&mut self) {
        self.feedback.drain(..).for_each(Submitted::refused);
        self.is_retry = true;
        self.schedule.start_over();
    }

    /// The time at which [`elapse`](Self::elapse) has something to do.
    pub(crate) fn deadline(&self) -> Option<Duration> {
        let deadlines = [self.schedule.deadline(), self.hidden_until];
        deadlines.into_iter().flatten().min()
    }

    /// Draws the elements, which go from the topmost one to the lowest, and
    /// hands the frame to the display. `surfaces` are those that want to know
    /// about it, whether or not they can be seen.
    ///
    /// # Errors
    ///
    /// Fails when nothing can be drawn any more. A frame that is lost is tried
    /// again and is no error.
    pub(crate) fn draw<'a>(
        &mut self,
        backend: &mut Backend,
        elements: &[Element<'_>],
        surfaces: impl Iterator<Item = &'a WlSurface>,
        now: Duration,
    ) -> Result<(), DrawError> {
        let (changes, seen) = self
            .changes
            .damage_output(1, elements)
            .expect("the size of the output is known");
        let is_changed = changes.is_some();
        self.seen = Some(seen);
        self.collect(surfaces, now);
        if !is_changed && !self.is_retry {
            self.counts.skipped += 1;
            self.schedule.rest(now);
            return Ok(());
        }
        let time = (now, &self.schedule);
        let drawing = &mut self.drawing;
        match backend.present(&self.output, drawing, elements, self.is_retry, time) {
            Ok(frame) => {
                debug!(
                    pixels = frame.pixels,
                    output = self.output.name(),
                    "drew a frame"
                );
                self.counts.drawn += 1;
                self.counts.pixels += frame.pixels;
                self.is_retry = false;
                self.schedule.submitted(now, frame.until);
            }
            Err(error @ DrawError::Show(SwapBuffersError::ContextLost(_))) => return Err(error),
            Err(error) => {
                if !self.is_retry {
                    warn!(%error, output = self.output.name(), "a frame was lost");
                }
                self.counts.refused += 1;
                self.is_retry = true;
                self.feedback.drain(..).for_each(Submitted::refused);
                self.schedule.rest(now);
                self.schedule.change();
            }
        }
        Ok(())
    }

    /// Takes what the visible surfaces want to know about this frame.
    fn collect<'a>(&mut self, surfaces: impl Iterator<Item = &'a WlSurface>, now: Duration) {
        let Self {
            seen,
            callbacks,
            feedback,
            hidden_until,
            ..
        } = self;
        for_each_surface(surfaces, |surface, states| {
            if is_visible(seen.as_ref(), surface) {
                take_callbacks(states, callbacks);
                feedback.extend(Submitted::take(surface, states));
            } else if has_callbacks(states) {
                hidden_until.get_or_insert(now + HIDDEN_REFRESH);
            }
        });
    }

    /// Notes that the display showed the frame which was on the way.
    pub(crate) fn shown(&mut self, backend: &mut Backend, at: Duration) {
        if let Some(end) = self.schedule.shown(at) {
            self.answer(backend, end);
        }
    }

    /// Does everything whose time has come.
    pub(crate) fn elapse<'a>(
        &mut self,
        backend: &mut Backend,
        surfaces: impl Iterator<Item = &'a WlSurface>,
        now: Duration,
    ) {
        if let Some(end) = self.schedule.elapse(now) {
            self.answer(backend, end);
        }
        if self.hidden_until.is_some_and(|until| until <= now) {
            self.hidden_until = None;
            let mut callbacks = Vec::new();
            for_each_surface(surfaces, |surface, states| {
                if !is_visible(self.seen.as_ref(), surface) {
                    take_callbacks(states, &mut callbacks);
                }
            });
            send(&mut callbacks, now);
        }
    }

    fn answer(&mut self, backend: &mut Backend, end: End) {
        let at = match end {
            End::Shown { at, missed } => {
                self.counts.missed += missed;
                backend.show(&self.output);
                at
            }
            End::Rested { .. } if self.is_retry => return,
            End::Rested { at } => at,
        };
        if std::mem::take(&mut self.is_coming) {
            std::mem::swap(&mut self.targets, &mut self.coming);
        }
        let refresh = refresh(&self.output);
        for feedback in self.feedback.drain(..) {
            feedback.shown(&self.output, at, refresh);
        }
        send(&mut self.callbacks, at);
    }
}

fn refresh(output: &Output) -> Duration {
    output
        .current_mode()
        .and_then(|mode| u32::try_from(mode.refresh).ok())
        .and_then(|refresh| Duration::from_secs(1000).checked_div(refresh))
        .filter(|refresh| !refresh.is_zero())
        .unwrap_or(USUAL_REFRESH)
}

fn is_visible(seen: Option<&RenderElementStates>, surface: &WlSurface) -> bool {
    seen.is_some_and(|seen| seen.element_was_presented(Id::from_wayland_resource(surface)))
}

/// Visits the surfaces and everything that belongs to them.
fn for_each_surface<'a>(
    surfaces: impl Iterator<Item = &'a WlSurface>,
    mut action: impl FnMut(&WlSurface, &SurfaceData),
) {
    for surface in surfaces {
        with_surface_tree_downward(
            surface,
            (),
            |_, _, ()| TraversalAction::DoChildren(()),
            |surface, states, ()| action(surface, states),
            |_, _, ()| true,
        );
    }
}

fn has_callbacks(states: &SurfaceData) -> bool {
    let mut attributes = states.cached_state.get::<SurfaceAttributes>();
    !attributes.current().frame_callbacks.is_empty()
}

fn take_callbacks(states: &SurfaceData, callbacks: &mut Vec<WlCallback>) {
    let mut attributes = states.cached_state.get::<SurfaceAttributes>();
    callbacks.append(&mut attributes.current().frame_callbacks);
}

/// Tells clients that now is a good time to draw again.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the protocol counts milliseconds and starts again after 49 days"
)]
fn send(callbacks: &mut Vec<WlCallback>, now: Duration) {
    for callback in callbacks.drain(..) {
        callback.done(now.as_millis() as u32);
    }
}
