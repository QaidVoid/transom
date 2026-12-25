//! Takes pictures of outputs, windows and the cursor for other programs, for
//! screenshots and recordings.
//!
//! A picture is drawn right into the memory of the program when a GPU can do that.
//! For shared memory, each program has a picture of its own for everything that
//! it looks at. Only what changed is drawn into it again before it is copied.

use std::{ops::Range, os::fd::OwnedFd, time::Duration};

use calloop::{Interest, Mode, PostAction, generic::Generic};
use smithay::{
    backend::{
        allocator::{Buffer as _, Fourcc, dmabuf::Dmabuf},
        renderer::{
            Bind, ExportMem, Frame as _, Offscreen, Renderer,
            damage::OutputDamageTracker,
            element::{
                Element as _,
                utils::{Relocate, RelocateRenderElement},
            },
            gles::{GlesMapping, GlesRenderer, GlesTexture},
            sync::SyncPoint,
            utils::Buffer,
        },
    },
    reexports::wayland_server::{
        Resource,
        backend::ClientId,
        protocol::{wl_buffer::WlBuffer, wl_shm, wl_surface::WlSurface},
    },
    utils::{Logical, Physical, Point, Rectangle, Size, Transform},
    wayland::{
        dmabuf::get_dmabuf,
        shm::{BufferData, shm_format_to_fourcc, with_buffer_contents},
    },
};
use tracing::{debug, warn};
use transom_core::{OutputId, WindowId};

use crate::{
    backend::Backend,
    compositor::{self, State},
    cursor::Visible,
    image_copy::{self, Follower, Session},
    popups::Hosts,
    progress::Signs,
    render::{self, BACKGROUND, DrawError, Element},
    screen::{self, Screen, USUAL_REFRESH},
    screencopy, shared_memory,
    viewer::{BOX, Look, Viewer},
    windows,
};

/// What is seen in the picture of a window where the window is transparent.
const TRANSPARENT: [f32; 4] = [0.0; 4];

/// The pictures that programs want.
#[derive(Debug, Default)]
pub(crate) struct Captures {
    pub(crate) frames: Vec<Frame>,
    pub(crate) sessions: Vec<Session>,
    pub(crate) followers: Vec<Follower>,
    watches: Vec<Watch>,
    /// The number of the last copy or session.
    last: u64,
    /// When there is something to do next.
    due: Option<Duration>,
}

/// A single picture that a program wants.
#[derive(Debug)]
pub(crate) struct Frame {
    pub(crate) answer: Answer,
    pub(crate) key: Key,
    pub(crate) stage: Stage,
}

/// Whom to tell about a picture.
#[derive(Debug)]
pub(crate) enum Answer {
    Screencopy(screencopy::Promise),
    Session(image_copy::Promise),
}

/// Who looks at what. The pictures with the same key follow each other, and
/// changes are counted from one to the next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Key {
    Client(ClientId, OutputId),
    Session(u64),
}

/// What a picture is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    Output(OutputId),
    Window(WindowId),
}

/// Which part of that is in the picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layer {
    Content { has_cursor: bool },
    Cursor,
}

/// What a picture shows, and how. When this changes, everything is drawn again.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Shape {
    pub(crate) target: Target,
    pub(crate) layer: Layer,
    scale: f64,
    pub(crate) transform: Transform,
    /// The part that is in the picture, as a person sees it. It is counted from
    /// the upper left corner of the target, or from the point of the cursor.
    pub(crate) part: Rectangle<i32, Physical>,
    background: [f32; 4],
}

/// What there is to see of a target.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Sight {
    /// It will never be seen again.
    Gone,
    /// There is nothing to see at present.
    Nothing,
    Shape(Shape),
}

/// Where the cursor is on a target.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Spot {
    pub(crate) shape: Shape,
    /// The place of its point.
    pub(crate) position: Point<i32, Physical>,
}

#[derive(Debug)]
pub(crate) enum Stage {
    /// The program knows what memory is needed.
    Offered,
    Wanted(Wish),
    Copying(Copying),
}

/// What a program wants from the next picture.
#[derive(Debug)]
pub(crate) struct Wish {
    pub(crate) memory: Memory,
    /// Whether the picture has to differ from the one before.
    pub(crate) waits: bool,
    /// The rows that the memory lacks, besides those that change. Without this,
    /// it lacks all.
    pub(crate) lacks: Option<Range<i32>>,
}

/// The memory of a program.
#[derive(Debug, Clone)]
pub(crate) struct Memory {
    pub(crate) buffer: WlBuffer,
    pub(crate) size: Size<i32, Physical>,
    pub(crate) format: Fourcc,
    /// Is there when it is memory of the GPU.
    gpu: Option<Dmabuf>,
}

/// A picture that the GPU works on.
#[derive(Debug)]
pub(crate) struct Copying {
    number: u64,
    buffer: WlBuffer,
    /// What still has to be written into shared memory, and which rows of it.
    mapping: Option<(GlesMapping, Range<i32>)>,
    /// What changed, in pixels of the buffer.
    pub(crate) changes: Vec<Rectangle<i32, Physical>>,
    pub(crate) transform: Transform,
    /// The buffers that it reads. While they are here, their clients do not get
    /// them back.
    _reads: Vec<Buffer>,
    /// When the picture was made.
    pub(crate) at: Duration,
}

/// Why there is no picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Failure {
    /// Something went wrong.
    Unknown,
    /// The memory does not have the right size any more.
    Memory,
    /// There will be no other pictures either.
    Over,
}

/// A picture that the GPU has begun with.
struct Taken {
    /// What changed, in pixels of the buffer.
    changes: Vec<Rectangle<i32, Physical>>,
    mapping: Option<GlesMapping>,
    sync: SyncPoint,
}

/// What a program saw last.
#[derive(Debug)]
struct Watch {
    key: Key,
    shape: Shape,
    changes: OutputDamageTracker,
    picture: Option<GlesTexture>,
    /// How often the output was drawn at that time.
    turn: Option<u64>,
    at: Option<Duration>,
}

impl Shape {
    /// The shape of a part of an output, which is given in logical pixels.
    /// Returns nothing when that part is empty.
    pub(crate) fn output(
        screen: &Screen,
        part: Option<Rectangle<f64, Logical>>,
        has_cursor: bool,
    ) -> Option<Self> {
        let (whole, scale) = render::extent(&screen.output);
        let all = Rectangle::from_size(whole);
        let part = match part {
            Some(part) => {
                let seen = Rectangle::from_size(whole.to_f64().to_logical(scale));
                let part = seen.intersection(part)?;
                part.to_physical_precise_round(scale).intersection(all)?
            }
            None => all,
        };
        let shape = Self {
            target: Target::Output(screen.id),
            layer: Layer::Content { has_cursor },
            scale,
            transform: screen.output.current_transform(),
            part,
            background: BACKGROUND,
        };
        (!part.is_empty()).then_some(shape)
    }

    /// The size of the picture in memory, where it is not turned.
    pub(crate) fn size(&self) -> Size<i32, Physical> {
        self.transform.transform_size(self.part.size)
    }

    /// The formats that a picture can have, from the best to the worst.
    pub(crate) fn formats(&self) -> &'static [Fourcc] {
        match (self.target, self.layer) {
            (Target::Output(_), Layer::Content { .. }) => &[Fourcc::Xrgb8888],
            _ => &[Fourcc::Argb8888, Fourcc::Xrgb8888],
        }
    }

    fn tracker(&self) -> OutputDamageTracker {
        OutputDamageTracker::new(self.size(), self.scale, self.transform)
    }
}

impl Watch {
    fn new(key: Key, shape: Shape) -> Self {
        Self {
            key,
            shape,
            changes: shape.tracker(),
            picture: None,
            turn: None,
            at: None,
        }
    }

    fn follow(&mut self, shape: Shape) {
        if self.shape != shape {
            self.shape = shape;
            self.changes = shape.tracker();
            self.picture = None;
            self.turn = None;
        }
    }

    /// Takes a picture. When the program waits for a change and there is none,
    /// this returns nothing.
    ///
    /// Memory of the GPU is drawn to directly. A picture for shared memory is
    /// kept, so that only its changes have to be drawn the next time.
    fn take(
        &mut self,
        renderer: &mut GlesRenderer,
        elements: &[Element<'_>],
        wish: &mut Wish,
    ) -> Result<Option<Taken>, DrawError> {
        let size = self.shape.size();
        let background = self.shape.background;
        let start = Point::default() - self.shape.part.loc;
        let moved =
            |element| RelocateRenderElement::from_element(element, start, Relocate::Relative);
        let elements: Vec<_> = elements.iter().map(moved).collect();
        let is_kept = self.picture.is_some();
        let (changes, mapping, sync) = if let Some(buffer) = &mut wish.memory.gpu {
            self.picture = None;
            let changes = self.changes.damage_output(1, &elements);
            let (changes, _) = changes.expect("the size of the picture is known");
            let changes = changes.cloned();
            if wish.waits && changes.is_none() {
                return Ok(None);
            }
            let mut target = renderer.bind(buffer)?;
            let mut tracker = self.shape.tracker();
            let drawn = tracker.render_output(renderer, &mut target, 0, &elements, background)?;
            (changes, None, drawn.sync)
        } else {
            let area = size.to_logical(1).to_buffer(1, Transform::Normal);
            let picture = match &mut self.picture {
                Some(picture) => picture,
                empty => empty.insert(renderer.create_buffer(Fourcc::Abgr8888, area)?),
            };
            let mut target = renderer.bind(picture)?;
            let age = usize::from(is_kept);
            let tracker = &mut self.changes;
            let drawn = tracker.render_output(renderer, &mut target, age, &elements, background)?;
            let changes = drawn.damage.cloned();
            if wish.waits && changes.is_none() {
                return Ok(None);
            }
            let area = Rectangle::from_size(area);
            let mapping = renderer.copy_framebuffer(&target, area, Fourcc::Argb8888)?;
            let nothing = renderer.render(&mut target, size, Transform::Normal)?;
            (changes, Some(mapping), nothing.finish()?)
        };
        let seen = self.shape.part.size;
        let back = self.shape.transform.invert();
        let changes = changes.into_iter().flatten();
        Ok(Some(Taken {
            changes: changes
                .map(|area| back.transform_rect_in(area, &seen))
                .collect(),
            mapping,
            sync,
        }))
    }
}

impl Memory {
    /// Returns nothing when no picture can be written into the buffer.
    pub(crate) fn new(buffer: WlBuffer) -> Option<Self> {
        if let Ok(gpu) = get_dmabuf(&buffer).cloned() {
            return Some(Self {
                size: (gpu.width().cast_signed(), gpu.height().cast_signed()).into(),
                format: gpu.format().code,
                gpu: Some(gpu),
                buffer,
            });
        }
        let layout: BufferData = with_buffer_contents(&buffer, |_, _, layout| layout).ok()?;
        Some(Self {
            size: (layout.width, layout.height).into(),
            format: shm_format_to_fourcc(layout.format)?,
            gpu: None,
            buffer,
        })
    }

    pub(crate) fn fits(&self, size: Size<i32, Physical>, formats: &[Fourcc]) -> bool {
        self.size == size && formats.contains(&self.format)
    }
}

/// The formats of shared memory with the same names.
pub(crate) fn shared_format(format: Fourcc) -> wl_shm::Format {
    match format {
        Fourcc::Argb8888 => wl_shm::Format::Argb8888,
        _ => wl_shm::Format::Xrgb8888,
    }
}

impl Copying {
    /// Writes what is left to write. Returns whether the memory has the picture
    /// now.
    fn write(&self, renderer: &mut GlesRenderer) -> bool {
        if !self.buffer.is_alive() {
            return false;
        }
        let Some((mapping, rows)) = &self.mapping else {
            return true;
        };
        match renderer.map_texture(mapping) {
            Ok(picture) => shared_memory::write(&self.buffer, picture, rows.clone()).is_ok(),
            Err(error) => {
                warn!(%error, "a picture for a program could not be read");
                false
            }
        }
    }
}

impl Frame {
    pub(crate) fn fail(&self, failure: Failure) {
        match &self.answer {
            Answer::Screencopy(promise) => promise.fail(),
            Answer::Session(promise) => promise.fail(failure),
        }
    }

    /// Hands a finished picture to the program.
    fn finish(&self, copying: &Copying, renderer: &mut GlesRenderer) {
        if !copying.write(renderer) {
            self.fail(Failure::Unknown);
            return;
        }
        match &self.answer {
            Answer::Screencopy(promise) => promise.fulfil(copying),
            Answer::Session(promise) => promise.fulfil(copying),
        }
    }
}

impl Captures {
    /// When there is something to do next.
    pub(crate) fn deadline(&self) -> Option<Duration> {
        self.due
    }

    /// A number that nothing had before.
    pub(crate) fn next_number(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    /// Forgets everything that the renderer made, because it is lost.
    pub(crate) fn start_over(&mut self) {
        self.watches.clear();
        self.frames.retain(|frame| {
            let is_lost = matches!(frame.stage, Stage::Copying(_));
            if is_lost {
                frame.fail(Failure::Unknown);
            }
            !is_lost
        });
    }

    fn wake_at(&mut self, time: Duration) {
        self.due = Some(self.due.map_or(time, |due| due.min(time)));
    }
}

/// The rows that an area takes.
pub(crate) fn rows(area: &Rectangle<i32, Physical>) -> Range<i32> {
    area.loc.y..area.loc.y.saturating_add(area.size.h)
}

/// The rows from the first one of both to the last one.
pub(crate) fn join(first: Range<i32>, second: Range<i32>) -> Range<i32> {
    match (first.is_empty(), second.is_empty()) {
        (true, _) => second,
        (_, true) => first,
        _ => first.start.min(second.start)..first.end.max(second.end),
    }
}

impl State {
    /// Makes the pictures that programs wait for. Every program gets at most one
    /// of each target in the time of one refresh.
    pub(crate) fn capture(&mut self, now: Duration) {
        self.captures.due = None;
        self.follow_sessions();
        let clients = self.display.backend_handle();
        let Captures {
            watches,
            sessions,
            frames,
            ..
        } = &mut self.captures;
        watches.retain(|watch| match &watch.key {
            Key::Client(client, _) => clients.get_client_data(client.clone()).is_ok(),
            Key::Session(number) => sessions.iter().any(|session| session.number == *number),
        });
        let is_wanted = |frame: &Frame| matches!(frame.stage, Stage::Wanted(_));
        if !frames.iter().any(is_wanted) {
            return;
        }
        let can_draw = !self.recovery.is_waiting() && self.backend.is_ready();
        let mut frames = std::mem::take(&mut self.captures.frames);
        frames.retain_mut(|frame| self.advance_capture(frame, can_draw, now));
        self.captures.frames = frames;
    }

    /// What there is to see of a target.
    pub(crate) fn sight(&mut self, target: Target, layer: Layer) -> Sight {
        let has_cursor = match layer {
            Layer::Content { has_cursor } => has_cursor,
            Layer::Cursor => {
                return match self.exists(target) {
                    true => self
                        .spot(target)
                        .map_or(Sight::Nothing, |spot| Sight::Shape(spot.shape)),
                    false => Sight::Gone,
                };
            }
        };
        match target {
            Target::Output(id) => {
                let screen = self.screen(id);
                let shape = screen.and_then(|screen| Shape::output(screen, None, has_cursor));
                shape.map_or(Sight::Gone, Sight::Shape)
            }
            Target::Window(id) => {
                let Some(surface) = self.windows.surface_of(id) else {
                    return Sight::Gone;
                };
                let (size, scale) = self.window_size(surface);
                let is_open = self.windows.look(id, Viewer::Stream) == Look::Open;
                let shape = Shape {
                    target,
                    layer,
                    scale,
                    transform: Transform::Normal,
                    part: Rectangle::from_size(size),
                    background: if is_open { TRANSPARENT } else { BOX },
                };
                match size.is_empty() {
                    true => Sight::Nothing,
                    false => Sight::Shape(shape),
                }
            }
        }
    }

    fn exists(&self, target: Target) -> bool {
        match target {
            Target::Output(id) => self.screen(id).is_some(),
            Target::Window(id) => self.windows.surface_of(id).is_some(),
        }
    }

    fn screen(&self, id: OutputId) -> Option<&Screen> {
        self.screens.iter().find(|screen| screen.id == id)
    }

    /// The size of the picture of a window, and the scale of its output.
    fn window_size(&self, surface: &WlSurface) -> (Size<i32, Physical>, f64) {
        let home = self.windows.home_of(surface);
        let scale = home
            .and_then(|home| self.screen(home))
            .map_or(1.0, Screen::scale);
        let size = windows::geometry(surface).size.to_f64();
        (size.to_physical(scale).to_i32_round(), scale)
    }

    /// The place of a target among the outputs while the pointer can be on it.
    fn area_of(&self, target: Target) -> Option<(Rectangle<f64, Logical>, f64)> {
        match target {
            Target::Output(id) => {
                let screen = self.screen(id)?;
                Some((screen.bounds(), screen.scale()))
            }
            Target::Window(id) => {
                let surface = self.windows.surface_of(id)?;
                let (below, _) = self.pointer.target.as_ref()?;
                if !self.lock.is_open() || self.popups.owner_of(below) != *surface {
                    return None;
                }
                let (output, at) = self.windows.place(surface)?;
                let screen = self.screen(output)?;
                let size = windows::geometry(surface).size.to_f64();
                let area = Rectangle::new(screen.bounds().loc + at.to_f64(), size);
                Some((area, screen.scale()))
            }
        }
    }

    /// Where the cursor is on a target, and how large its picture is. Returns
    /// nothing when it cannot be seen there.
    pub(crate) fn spot(&mut self, target: Target) -> Option<Spot> {
        let (area, scale) = self.area_of(target)?;
        let location = self.cursor.location()?;
        let position = (location - area.loc).to_physical(scale).to_i32_round();
        let has_shape = self.cursor_for_programs().has_shape;
        let mut elements = Vec::new();
        let renderer = self.backend.renderer();
        self.cursor.image(renderer, scale, has_shape, &mut elements);
        let areas = elements
            .iter()
            .map(|element| element.geometry(scale.into()));
        let part = areas.reduce(|all, area| all.merge(area))?;
        let whole = Rectangle::from_size(area.size.to_physical(scale).to_i32_round());
        let seen = Rectangle::new(part.loc + position, part.size);
        (!part.is_empty() && whole.overlaps(seen)).then_some(Spot {
            shape: Shape {
                target,
                layer: Layer::Cursor,
                scale,
                transform: Transform::Normal,
                part,
                background: TRANSPARENT,
            },
            position,
        })
    }

    fn cursor_for_programs(&self) -> Visible {
        let hosts = self.hosts();
        compositor::visible(
            Viewer::Stream,
            hosts,
            &self.popups,
            &self.cursor,
            &self.pointer,
        )
    }

    /// Makes one picture if its time has come. Returns whether the program still
    /// waits for it.
    fn advance_capture(&mut self, frame: &mut Frame, can_draw: bool, now: Duration) -> bool {
        let Stage::Wanted(wish) = &mut frame.stage else {
            return true;
        };
        let shape = match &frame.answer {
            Answer::Screencopy(promise) => self.promised(promise),
            Answer::Session(promise) => self.sight_of_session(promise.session),
        };
        let shape = match shape {
            Sight::Shape(shape) if wish.memory.fits(shape.size(), shape.formats()) => shape,
            Sight::Shape(_) => {
                frame.fail(Failure::Memory);
                return false;
            }
            Sight::Nothing => return true,
            Sight::Gone => {
                frame.fail(Failure::Over);
                return false;
            }
        };
        let is_covered = matches!(shape.target, Target::Window(_)) && !self.lock.is_open();
        if !can_draw || is_covered {
            return true;
        }
        let home = match shape.target {
            Target::Output(id) => Some(id),
            Target::Window(id) => {
                let surface = self.windows.surface_of(id);
                surface.and_then(|surface| self.windows.home_of(surface))
            }
        };
        let mut screens = self.screens.iter_mut();
        let screen = screens.find(|screen| Some(screen.id) == home);
        if let Some(screen) = screen {
            screen.watch(now);
        }
        let screen = home.and_then(|home| self.screen(home));
        let refresh = screen.map_or(USUAL_REFRESH, Screen::refresh);
        let is_output = matches!(
            shape,
            Shape {
                target: Target::Output(_),
                layer: Layer::Content { .. },
                ..
            }
        );
        let turn = screen.map(Screen::turn).filter(|_| is_output);
        let watches = &mut self.captures.watches;
        let known = watches.iter().position(|watch| watch.key == frame.key);
        let mut watch = match known {
            Some(place) => watches.swap_remove(place),
            None => Watch::new(frame.key.clone(), shape),
        };
        watch.follow(shape);
        let is_same = wish.waits && turn.is_some() && watch.turn == turn;
        let next = watch.at.map(|at| at + refresh).filter(|next| *next > now);
        if let Some(next) = next.filter(|_| !is_same) {
            self.captures.wake_at(next);
        }
        if is_same || next.is_some() {
            self.captures.watches.push(watch);
            return true;
        }
        let (result, reads) = self.take(&mut watch, wish, now);
        watch.turn = turn;
        let taken = match result {
            Ok(Some(taken)) => taken,
            Ok(None) => {
                self.captures.watches.push(watch);
                return true;
            }
            Err(error) => {
                warn!(%error, "a picture for a program could not be made");
                self.recovery.doubt();
                frame.fail(Failure::Unknown);
                return false;
            }
        };
        watch.at = Some(now);
        self.captures.watches.push(watch);
        if let Target::Window(id) = shape.target {
            self.let_go_on(id, now);
        }
        let all = 0..shape.size().h;
        let changed = taken.changes.iter().map(rows).reduce(join);
        let lacks = wish.lacks.clone();
        let rows = lacks.map_or(all, |lacks| join(lacks, changed.unwrap_or(0..0)));
        let copying = Copying {
            number: self.captures.next_number(),
            buffer: wish.memory.buffer.clone(),
            mapping: taken.mapping.map(|mapping| (mapping, rows)),
            changes: taken.changes,
            transform: shape.transform,
            _reads: reads,
            at: now,
        };
        let finished = match &self.backend {
            Backend::Headless(_) => None,
            _ => taken.sync.export(),
        };
        if finished.is_some_and(|finished| self.await_copy(finished, copying.number)) {
            frame.stage = Stage::Copying(copying);
            return true;
        }
        if taken.sync.wait().is_err() {
            debug!("nobody can tell when a picture for a program is finished");
        }
        frame.finish(&copying, self.backend.renderer());
        false
    }

    /// What a program was promised, if the output still looks as it did then.
    fn promised(&self, promise: &screencopy::Promise) -> Sight {
        let Target::Output(id) = promise.shape.target else {
            return Sight::Gone;
        };
        let whole = self.screen(id);
        let whole = whole.and_then(|screen| Shape::output(screen, None, false));
        match whole == Some(promise.whole) {
            true => Sight::Shape(promise.shape),
            false => Sight::Gone,
        }
    }

    /// Draws a picture. Returns it with the buffers that it reads.
    fn take(
        &mut self,
        watch: &mut Watch,
        wish: &mut Wish,
        now: Duration,
    ) -> (Result<Option<Taken>, DrawError>, Vec<Buffer>) {
        let shape = watch.shape;
        let visible = match shape.layer {
            Layer::Content { has_cursor: false } => Visible::NOTHING,
            _ => self.cursor_for_programs(),
        };
        let area = self.area_of(shape.target);
        let hosts = Hosts {
            windows: &self.windows,
            layers: &self.layers,
        };
        let renderer = self.backend.renderer();
        let mut elements = Vec::new();
        match (shape.layer, shape.target) {
            (Layer::Cursor, _) => {
                let has_shape = visible.has_shape;
                self.cursor
                    .image(renderer, shape.scale, has_shape, &mut elements);
            }
            (Layer::Content { .. }, Target::Output(id)) => {
                if self.lock.is_open() {
                    self.ui.render(id);
                }
                let mut screens = self.screens.iter();
                if let Some(screen) = screens.find(|screen| screen.id == id) {
                    elements = compositor::elements(
                        renderer,
                        screen,
                        hosts,
                        &self.popups,
                        ((&mut self.cursor, visible), &self.ui, &self.lock),
                        (Viewer::Stream, now),
                    );
                }
            }
            (Layer::Content { .. }, Target::Window(id)) => {
                let surface = self.windows.surface_of(id);
                let is_open = shape.background == TRANSPARENT;
                if let Some((area, _)) = area {
                    let cursor = &mut self.cursor;
                    cursor.elements(renderer, area, shape.scale, visible, &mut elements);
                }
                if let Some(surface) = surface.filter(|_| is_open) {
                    self.popups
                        .portrait(renderer, surface, shape.scale, &mut elements);
                }
            }
        }
        let taken = watch.take(renderer, &elements, wish);
        let elements = elements.iter();
        let reads = elements.filter_map(|element| render::shared_buffer(renderer, element));
        (taken, reads.collect())
    }

    /// Lets the client of a window draw the next picture when no output does that,
    /// because the window cannot be seen.
    fn let_go_on(&mut self, id: WindowId, now: Duration) {
        let Some(surface) = self.windows.surface_of(id) else {
            return;
        };
        if self.screens.iter().any(|screen| screen.shows(surface)) {
            return;
        }
        let popups = self.popups.surfaces();
        let popups = popups.filter(|(_, host)| *host == surface);
        let surfaces = popups.map(|(popup, _)| popup).chain([surface]);
        let mut signs = Signs::default();
        screen::for_each_surface(surfaces, |surface, states| signs.take(surface, states));
        if !signs.is_empty() {
            signs.give(now, &mut self.freed);
            self.captures.wake_at(now);
        }
    }

    /// Finishes a copy as soon as the GPU is done with it. Returns whether that
    /// is possible.
    fn await_copy(&self, finished: OwnedFd, number: u64) -> bool {
        let finished = Generic::new(finished, Interest::READ, Mode::Level);
        let source = self.event_loop.insert_source(finished, move |_, _, owner| {
            owner.state.finish_capture(number);
            Ok(PostAction::Remove)
        });
        source.is_ok()
    }

    fn finish_capture(&mut self, number: u64) {
        let frames = &mut self.captures.frames;
        let place = frames.iter().position(
            |frame| matches!(&frame.stage, Stage::Copying(copying) if copying.number == number),
        );
        let Some(frame) = place.map(|place| frames.remove(place)) else {
            return;
        };
        if let Stage::Copying(copying) = &frame.stage {
            frame.finish(copying, self.backend.renderer());
        }
    }
}
