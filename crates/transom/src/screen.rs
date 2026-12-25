//! An output with everything that lives as long as its frames.

use std::{collections::VecDeque, os::fd::OwnedFd, time::Duration};

use smithay::{
    backend::{
        SwapBuffersError,
        renderer::{
            damage::OutputDamageTracker,
            element::{Element as _, Id, RenderElementStates},
            utils::Buffer,
        },
    },
    output::Output,
    reexports::wayland_server::{
        Client, Resource, Weak, backend::GlobalId, protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Rectangle, Transform},
    wayland::{
        compositor::{SurfaceData, TraversalAction, with_surface_tree_downward},
        dmabuf::DmabufFeedback,
    },
};
use tracing::{debug, warn};
use transom_core::OutputId;

use crate::{
    backend::{Accepted, Backend, Way, Work},
    feedback::{Sight, Submitted},
    offers,
    progress::{PATIENCE, Signs},
    render::{self, DrawError, Element},
    scene::Pictures,
    schedule::{End, Schedule},
    targets::Targets,
};

/// The time between two frames of an output that does not say it.
pub(crate) const USUAL_REFRESH: Duration = Duration::from_nanos(16_666_667);

/// How long the display gets only finished pictures after it refused a frame.
const CAUTION: Duration = Duration::from_secs(1);

/// How long clients go on as if somebody saw a virtual output after a program
/// took a picture of it or waited for one.
const ATTENTION: Duration = Duration::from_secs(1);

/// What became of the frames of an output since it appeared.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    /// Frames that were drawn and accepted by the display.
    pub drawn: u64,
    /// Frames that were accepted without drawing, because the display put the
    /// pictures of clients and the cursor together itself.
    pub direct: u64,
    /// Frames that were not drawn, because they would have looked the same.
    pub skipped: u64,
    /// Frames that failed or that the display did not take.
    pub refused: u64,
    /// Refreshes that passed while a finished frame should have been visible.
    pub missed: u64,
    /// Pixels in all drawn frames that were drawn again.
    pub pixels: u64,
}

/// A frame that the GPU works on.
#[derive(Debug)]
struct Unfinished {
    start: Duration,
    /// Whether the time that this takes says how early the next one has to
    /// start.
    is_measured: bool,
    /// The buffers that it reads. While they are here, their clients do not get
    /// them back.
    buffers: Vec<Buffer>,
}

#[derive(Debug)]
pub(crate) struct Screen {
    pub(crate) id: OutputId,
    pub(crate) output: Output,
    pub(crate) global: GlobalId,
    pub(crate) counts: Counts,
    /// Whether there is no display. Nothing is drawn then, and only programs can
    /// take pictures of what there is to see.
    pub(crate) is_virtual: bool,
    /// Until when somebody looks at a virtual output.
    watched_until: Duration,
    /// How often it was looked at what there is to see.
    turn: u64,
    /// The turn whose picture is visible.
    visible_turn: u64,
    schedule: Schedule,
    changes: OutputDamageTracker,
    drawing: OutputDamageTracker,
    seen: Option<RenderElementStates>,
    is_retry: bool,
    /// Until this time, the display gets only finished pictures.
    careful_until: Duration,
    /// When the frame was started that is finished since the last turn.
    finished: Option<Duration>,
    /// The frames that the GPU works on, from the oldest to the newest.
    unfinished: VecDeque<Unfinished>,
    /// An empty list for the next one of them.
    spare: Vec<Buffer>,
    /// What the clients in the next frame wait for, and how long they do that at
    /// most.
    signs: Signs,
    signs_until: Option<Duration>,
    feedback: Vec<Submitted>,
    /// What the display reads from the buffers of clients.
    direct: Vec<Id>,
    /// What the pointer can hit in the frame that is visible.
    targets: Targets,
    /// The same for the frame that comes next.
    coming: Targets,
    is_coming: bool,
    /// Whether the monitor sleeps, so it shows nothing and takes no frame.
    pub(crate) is_dark: bool,
    /// Whether the display has to be told its colors.
    needs_colors: bool,
    /// Whether the frame that is visible hides the session.
    is_hiding: bool,
    /// The same for the frame that is on the way, if there is one.
    will_hide: Option<bool>,
    /// What clients usually learn about the memory they may share.
    offer: Option<DmabufFeedback>,
    /// The surface that fills the output. Its client learns which memory the
    /// display can read.
    filler: Option<Weak<WlSurface>>,
}

impl Screen {
    pub(crate) fn new(
        id: OutputId,
        output: Output,
        global: GlobalId,
        transform: Transform,
        offer: Option<DmabufFeedback>,
        is_virtual: bool,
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
            is_virtual,
            watched_until: Duration::ZERO,
            turn: 0,
            visible_turn: 0,
            seen: None,
            is_retry: false,
            careful_until: Duration::ZERO,
            finished: None,
            unfinished: VecDeque::new(),
            spare: Vec::new(),
            signs: Signs::default(),
            signs_until: None,
            feedback: Vec::new(),
            direct: Vec::new(),
            targets: Targets::default(),
            coming: Targets::default(),
            is_coming: false,
            is_dark: false,
            needs_colors: true,
            is_hiding: false,
            will_hide: None,
            offer,
            filler: None,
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

    /// The time between two frames.
    pub(crate) fn refresh(&self) -> Duration {
        refresh(&self.output)
    }

    /// How often it was looked at what there is to see. As long as this stays the
    /// same, nothing visible has changed.
    pub(crate) fn turn(&self) -> u64 {
        self.turn
    }

    /// Which of its pictures was drawn last and which is visible, unless the
    /// monitor sleeps. Nobody waits for those of a virtual output.
    pub(crate) fn pictures(&self) -> Option<Pictures> {
        (!self.is_dark && !self.is_virtual).then_some(Pictures {
            drawn: self.turn,
            visible: self.visible_turn,
        })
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

    /// Lets the pointer hit nothing until the next frame is visible.
    pub(crate) fn forget_targets(&mut self) {
        self.is_coming = false;
        self.targets.start(self.scale());
    }

    /// Whether nothing of the session can be seen here, now and with the frame
    /// that is on the way.
    pub(crate) fn hides_session(&self) -> bool {
        self.is_virtual || self.is_dark || (self.is_hiding && self.will_hide != Some(false))
    }

    pub(crate) fn change(&mut self) {
        self.schedule.change();
    }

    /// Notes that a program wants to see this output now. The clients on a
    /// virtual one can draw as often as on any other for a while.
    pub(crate) fn watch(&mut self, now: Duration) {
        if self.is_virtual {
            self.watched_until = now + ATTENTION;
            self.schedule.hurry(now);
        }
    }

    /// Whether it is time to draw the next frame.
    pub(crate) fn is_due(&mut self, now: Duration) -> bool {
        self.schedule.is_due(now)
    }

    /// Notes that the display takes no frame at present.
    pub(crate) fn hold(&mut self) {
        self.schedule.hold();
    }

    /// Notes that the GPU is done just now with the frame that was started at
    /// `start`. The clients can have the buffers back that only it used.
    pub(crate) fn finished(&mut self, start: Duration) {
        let is_finished = |frame: &Unfinished| frame.start <= start;
        while self.unfinished.front().is_some_and(is_finished)
            && let Some(mut frame) = self.unfinished.pop_front()
        {
            if frame.is_measured {
                self.finished = Some(frame.start);
            }
            frame.buffers.clear();
            self.spare = frame.buffers;
        }
    }

    pub(crate) fn is_idle(&self) -> bool {
        self.is_dark || self.schedule.is_idle()
    }

    /// Draws everything again, because the display forgot what it had.
    pub(crate) fn start_over(&mut self) {
        self.feedback.drain(..).for_each(Submitted::refused);
        self.is_retry = true;
        self.needs_colors = true;
        self.is_hiding = false;
        self.will_hide = None;
        self.schedule.start_over();
    }

    /// Notes that other colors are wanted. The display learns them right before
    /// the next frame, because it would have to wait for one that is on the way.
    pub(crate) fn recolor(&mut self) {
        self.needs_colors = true;
        self.change();
    }

    /// Whether the display has to be told its colors before this frame.
    pub(crate) fn takes_colors(&mut self) -> bool {
        std::mem::take(&mut self.needs_colors)
    }

    /// Notes that the monitor does not sleep any more.
    pub(crate) fn light(&mut self) {
        self.is_dark = false;
        self.start_over();
    }

    /// The time at which [`elapse`](Self::elapse) has something to do.
    pub(crate) fn deadline(&self) -> Option<Duration> {
        let deadlines = [self.schedule.deadline(), self.signs_until];
        deadlines.into_iter().flatten().min()
    }

    /// Draws the elements, which go from the topmost one to the lowest, and
    /// hands the frame to the display. For a virtual output, this only notes what
    /// there is to see. `surfaces` are those that want to know
    /// about it, whether or not they can be seen, and `hides` says whether the
    /// elements hide the session. The result can be read once the frame is
    /// finished, if that is not known yet.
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
        hides: bool,
        now: Duration,
    ) -> Result<Option<OwnedFd>, DrawError> {
        self.turn += 1;
        let (changes, seen) = self
            .changes
            .damage_output(1, elements)
            .expect("the size of the output is known");
        let is_changed = changes.is_some();
        let filler = render::filler(elements, &seen, &self.output);
        let filler = filler.map(|(element, _)| element.id().clone());
        self.seen = Some(seen);
        let filler = self.collect(surfaces, filler.as_ref(), now);
        if self.is_virtual {
            self.schedule.pretend(match now < self.watched_until {
                true => self.schedule.next_refresh(now),
                false => now + PATIENCE,
            });
            return Ok(None);
        }
        self.fill(filler.as_ref(), backend.offer(&self.output));
        if !is_changed && !self.is_retry {
            self.counts.skipped += 1;
            self.schedule.rest(now);
            return Ok(None);
        }
        let way = match self.is_retry {
            true => Way::Complete,
            false if now < self.careful_until => Way::Drawn,
            false => Way::Any,
        };
        let mut result = self.present(backend, elements, way, now);
        if let Err(error) = &result
            && way != Way::Complete
            && !is_fatal(error)
        {
            warn!(%error, output = self.output.name(), "a frame was refused");
            self.counts.refused += 1;
            self.careful_until = now + CAUTION;
            result = self.present(backend, elements, Way::Complete, now);
        }
        match result {
            Ok(frame) => {
                self.will_hide = frame.as_ref().map(|_| hides);
                Ok(self.accepted(frame, backend, elements, now))
            }
            Err(error) if is_fatal(&error) => Err(error),
            Err(error) => {
                if !self.is_retry {
                    warn!(%error, output = self.output.name(), "a frame was lost");
                }
                self.counts.refused += 1;
                self.is_retry = true;
                self.feedback.drain(..).for_each(Submitted::refused);
                self.schedule.rest(now);
                self.schedule.change();
                Ok(None)
            }
        }
    }

    fn present(
        &mut self,
        backend: &mut Backend,
        elements: &[Element<'_>],
        way: Way,
        now: Duration,
    ) -> Result<Option<Accepted>, DrawError> {
        let time = (now, &self.schedule);
        backend.present(&self.output, &mut self.drawing, elements, way, time)
    }

    /// Notes what the display does with a frame. Returns what can be read once
    /// it is finished.
    fn accepted(
        &mut self,
        frame: Option<Accepted>,
        backend: &mut Backend,
        elements: &[Element<'_>],
        now: Duration,
    ) -> Option<OwnedFd> {
        self.is_retry = false;
        let Some(frame) = frame else {
            self.counts.skipped += 1;
            self.schedule.rest(now);
            return None;
        };
        let (output, pixels) = (self.output.name(), frame.pixels);
        debug!(pixels, output, "made a frame");
        match pixels {
            0 => self.counts.direct += 1,
            _ => self.counts.drawn += 1,
        }
        self.counts.pixels += pixels;
        self.direct = frame.direct;
        self.schedule.submitted(now, frame.until);
        if let Work::Took(work) = frame.work {
            self.schedule.took(work);
        }
        let finished = frame.finished?;
        let mut buffers = std::mem::take(&mut self.spare);
        let used = elements
            .iter()
            .filter_map(|element| render::shared_buffer(backend.renderer(), element));
        buffers.extend(used);
        self.unfinished.push_back(Unfinished {
            start: now,
            is_measured: matches!(frame.work, Work::Measured),
            buffers,
        });
        Some(finished)
    }

    /// Notes which surface fills the output now. `direct` is what its client
    /// should know about the memory that the display can read.
    pub(crate) fn fill(&mut self, surface: Option<&WlSurface>, direct: Option<&DmabufFeedback>) {
        let known = self.filler.as_ref().and_then(|known| known.upgrade().ok());
        if known.as_ref() != surface {
            if let Some((known, offer)) = known.zip(self.offer.as_ref()) {
                offers::tell(&known, offer);
            }
            self.filler = surface.map(Resource::downgrade);
        }
        if let Some((surface, direct)) = surface.zip(direct) {
            offers::tell(surface, direct);
        }
    }

    /// Takes what the visible surfaces want to know about this frame. Returns the
    /// one that belongs to the element `filler`.
    fn collect<'a>(
        &mut self,
        surfaces: impl Iterator<Item = &'a WlSurface>,
        filler: Option<&Id>,
        now: Duration,
    ) -> Option<WlSurface> {
        let mut found = None;
        let Self {
            seen,
            signs,
            feedback,
            ..
        } = self;
        for_each_surface(surfaces, |surface, states| {
            if is_visible(seen.as_ref(), surface) {
                signs.take(surface, states);
                feedback.extend(Submitted::take(surface, states));
                if filler.is_some_and(|filler| *filler == Id::from_wayland_resource(surface)) {
                    found = Some(surface.clone());
                }
            }
        });
        if !self.signs.is_empty() {
            self.signs_until.get_or_insert(now + PATIENCE);
        }
        found
    }

    /// Notes that the display showed the frame which was on the way.
    /// Clients with commits that waited for it are added to `freed`.
    pub(crate) fn shown(&mut self, backend: &mut Backend, sight: Sight, freed: &mut Vec<Client>) {
        if let Some(end) = self.schedule.shown(sight.at) {
            self.answer(backend, end, sight, freed);
        }
    }

    /// Does everything whose time has come. Clients with commits that waited for
    /// it are added to `freed`.
    pub(crate) fn elapse(&mut self, backend: &mut Backend, now: Duration, freed: &mut Vec<Client>) {
        if let Some(start) = self.finished.take() {
            self.schedule.took(now.saturating_sub(start));
        }
        if let Some(end) = self.schedule.elapse(now) {
            let (End::Shown { at, .. } | End::Rested { at }) = end;
            self.answer(backend, end, Sight::at(at), freed);
        }
        if self.signs_until.is_some_and(|until| until <= now) {
            self.let_go(now, freed);
        }
    }

    /// Lets the clients go on that wait for the next frame, whether or not it
    /// ever comes. Those with commits that waited are added to `freed`.
    pub(crate) fn let_go(&mut self, now: Duration, freed: &mut Vec<Client>) {
        self.signs_until = None;
        self.signs.give(now, freed);
    }

    /// Whether something of a surface can be seen here in the latest picture.
    pub(crate) fn shows(&self, surface: &WlSurface) -> bool {
        !self.is_dark && is_visible(self.seen.as_ref(), surface)
    }

    /// When content of a surface can be taken in that must not be seen before
    /// `time`. Returns nothing when the surface cannot be seen here.
    pub(crate) fn opening(&self, surface: &WlSurface, time: Duration) -> Option<Duration> {
        is_visible(self.seen.as_ref(), surface).then(|| self.schedule.opening(time))
    }

    fn answer(&mut self, backend: &mut Backend, end: End, sight: Sight, freed: &mut Vec<Client>) {
        match end {
            End::Shown { missed, .. } => {
                self.counts.missed += missed;
                self.is_hiding = self.will_hide.take().unwrap_or(false);
                if !self.is_virtual {
                    backend.show(&self.output);
                }
            }
            End::Rested { .. } if self.is_retry => return,
            End::Rested { .. } => {}
        }
        self.visible_turn = self.turn;
        if std::mem::take(&mut self.is_coming) {
            std::mem::swap(&mut self.targets, &mut self.coming);
        }
        let refresh = refresh(&self.output);
        for feedback in self.feedback.drain(..) {
            feedback.shown(&self.output, sight, refresh, &self.direct);
        }
        self.let_go(sight.at, freed);
    }
}

/// Whether nothing can be drawn any more after an error.
fn is_fatal(error: &DrawError) -> bool {
    matches!(error, DrawError::Show(SwapBuffersError::ContextLost(_)))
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
pub(crate) fn for_each_surface<'a>(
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
