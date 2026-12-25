//! Lets programs take pictures of outputs, for screenshots and recordings.
//!
//! A picture is drawn right into the memory of the program when a GPU can do that.
//! For shared memory, each program has a picture of its own for every output that
//! it looks at. Only what changed is drawn into it again before it is copied.

use std::{
    os::fd::OwnedFd,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

use calloop::{Interest, Mode, PostAction, generic::Generic};
use smithay::{
    backend::{
        allocator::{Buffer as _, Fourcc, dmabuf::Dmabuf},
        renderer::{
            Bind, ExportMem, Frame as _, Offscreen, Renderer,
            damage::OutputDamageTracker,
            element::utils::{Relocate, RelocateRenderElement},
            gles::{GlesMapping, GlesRenderer, GlesTexture},
            sync::SyncPoint,
            utils::Buffer,
        },
    },
    output::Output,
    reexports::{
        wayland_protocols_wlr::screencopy::v1::server::{
            zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
            zwlr_screencopy_manager_v1::{self, ZwlrScreencopyManagerV1},
        },
        wayland_server::{
            Client, DataInit, DisplayHandle, New, Resource,
            backend::ClientId,
            protocol::{wl_buffer::WlBuffer, wl_output::WlOutput, wl_shm},
        },
    },
    utils::{Logical, Physical, Point, Rectangle, Size, Transform},
    wayland::{
        Dispatch2, GlobalDispatch2,
        dmabuf::get_dmabuf,
        shm::{BufferData, with_buffer_contents},
    },
};
use tracing::{debug, warn};
use transom_core::OutputId;

use crate::{
    backend::Backend,
    compositor::{self, State},
    cursor::Visible,
    popups::Hosts,
    render::{self, BACKGROUND, DrawError},
    screen::Screen,
    shared_memory::{self, PIXEL},
    viewer::Viewer,
    virtual_input::{Listed, Offer},
};

/// The version of the protocol.
const VERSION: u32 = 3;

/// The first version that tells which memory of the GPU can be used.
const SINCE_GPU: u32 = 3;

/// The pictures that programs want.
#[derive(Debug, Default)]
pub(crate) struct Captures {
    frames: Vec<Frame>,
    watches: Vec<Watch>,
    /// The number of the last copy.
    last: u64,
    /// When the next picture can be made that only had to wait for its time.
    due: Option<Duration>,
}

/// A single picture that a program wants.
#[derive(Debug)]
struct Frame {
    object: ZwlrScreencopyFrameV1,
    client: ClientId,
    shape: Shape,
    stage: Stage,
}

/// What a picture shows, and how. A picture that was promised with one shape
/// cannot be made with another one.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Shape {
    output: OutputId,
    scale: f64,
    transform: Transform,
    /// The size of the whole output, as a person sees it.
    whole: Size<i32, Physical>,
    /// The part of the output, as a person sees it.
    part: Rectangle<i32, Physical>,
    has_cursor: bool,
}

#[derive(Debug)]
enum Stage {
    /// The program knows what memory is needed.
    Offered,
    Wanted {
        memory: Memory,
        /// Whether the picture has to differ from the one before.
        waits: bool,
    },
    Copying(Copying),
}

/// The memory of a program.
#[derive(Debug, Clone)]
enum Memory {
    Shared(WlBuffer),
    Gpu(WlBuffer, Dmabuf),
}

/// A picture that the GPU works on.
#[derive(Debug)]
struct Copying {
    number: u64,
    buffer: WlBuffer,
    /// What still has to be written into shared memory.
    mapping: Option<GlesMapping>,
    /// What changed, in pixels of the buffer, if the program wants to know that.
    changes: Vec<Rectangle<i32, Physical>>,
    /// The buffers that it reads. While they are here, their clients do not get
    /// them back.
    _reads: Vec<Buffer>,
    /// When the picture was made.
    at: Duration,
}

/// A picture that the GPU has begun with.
struct Taken {
    /// What changed, in pixels of the buffer, if the program wants to know that.
    changes: Vec<Rectangle<i32, Physical>>,
    mapping: Option<GlesMapping>,
    sync: SyncPoint,
}

/// What a program saw last of an output.
#[derive(Debug)]
struct Watch {
    client: ClientId,
    shape: Shape,
    changes: OutputDamageTracker,
    picture: Option<GlesTexture>,
    /// How often the output was drawn at that time.
    turn: Option<u64>,
    at: Option<Duration>,
}

/// Belongs to a picture that can be asked for only once.
#[derive(Debug, Default)]
pub(crate) struct Once(AtomicBool);

impl Shape {
    /// The shape of a part of an output, which is given in logical pixels.
    /// Returns nothing when that part is empty.
    fn new(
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
            output: screen.id,
            scale,
            transform: screen.output.current_transform(),
            whole,
            part,
            has_cursor,
        };
        (!part.is_empty()).then_some(shape)
    }

    /// Whether the output still looks as it did when this was made.
    fn is_present(&self, screen: &Screen) -> bool {
        let present = render::extent(&screen.output);
        present == (self.whole, self.scale) && screen.output.current_transform() == self.transform
    }

    /// The size of the picture in memory, where it is not turned.
    fn size(&self) -> Size<i32, Physical> {
        self.transform.transform_size(self.part.size)
    }

    fn tracker(&self) -> OutputDamageTracker {
        OutputDamageTracker::new(self.size(), self.scale, self.transform)
    }
}

impl Watch {
    fn new(client: ClientId, shape: Shape) -> Self {
        Self {
            client,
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

    /// Takes a picture. When the program `waits` for a change and there is none,
    /// this returns nothing.
    ///
    /// Memory of the GPU is drawn to directly. A picture for shared memory is
    /// kept, so that only its changes have to be drawn the next time.
    fn take(
        &mut self,
        renderer: &mut GlesRenderer,
        elements: &[render::Element<'_>],
        memory: &mut Memory,
        waits: bool,
    ) -> Result<Option<Taken>, DrawError> {
        let size = self.shape.size();
        let start = Point::default() - self.shape.part.loc;
        let moved =
            |element| RelocateRenderElement::from_element(element, start, Relocate::Relative);
        let elements: Vec<_> = elements.iter().map(moved).collect();
        let is_kept = self.picture.is_some();
        let (changes, mapping, sync) = match memory {
            Memory::Gpu(_, buffer) => {
                self.picture = None;
                let changes = self.changes.damage_output(1, &elements);
                let (changes, _) = changes.expect("the size of the picture is known");
                let changes = changes.cloned();
                if waits && changes.is_none() {
                    return Ok(None);
                }
                let mut target = renderer.bind(buffer)?;
                let mut tracker = self.shape.tracker();
                let drawn =
                    tracker.render_output(renderer, &mut target, 0, &elements, BACKGROUND)?;
                (changes, None, drawn.sync)
            }
            Memory::Shared(_) => {
                let area = size.to_logical(1).to_buffer(1, Transform::Normal);
                let picture = match &mut self.picture {
                    Some(picture) => picture,
                    empty => empty.insert(renderer.create_buffer(Fourcc::Abgr8888, area)?),
                };
                let mut target = renderer.bind(picture)?;
                let age = usize::from(is_kept);
                let tracker = &mut self.changes;
                let drawn =
                    tracker.render_output(renderer, &mut target, age, &elements, BACKGROUND)?;
                let changes = drawn.damage.cloned();
                if waits && changes.is_none() {
                    return Ok(None);
                }
                let area = Rectangle::from_size(area);
                let mapping = renderer.copy_framebuffer(&target, area, Fourcc::Argb8888)?;
                let nothing = renderer.render(&mut target, size, Transform::Normal)?;
                (changes, Some(mapping), nothing.finish()?)
            }
        };
        let seen = self.shape.part.size;
        let back = self.shape.transform.invert();
        let changes = changes.filter(|_| waits).into_iter().flatten();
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
    /// Returns nothing when the buffer is not the kind that was asked for.
    fn new(buffer: WlBuffer, size: Size<i32, Physical>) -> Option<Self> {
        if let Ok(gpu) = get_dmabuf(&buffer).cloned() {
            let is_right = gpu.width().cast_signed() == size.w
                && gpu.height().cast_signed() == size.h
                && gpu.format().code == Fourcc::Xrgb8888;
            return is_right.then_some(Self::Gpu(buffer, gpu));
        }
        let layout: BufferData = with_buffer_contents(&buffer, |_, _, layout| layout).ok()?;
        let is_right = (layout.width, layout.height) == (size.w, size.h)
            && layout.stride == stride(size)
            && layout.format == wl_shm::Format::Xrgb8888;
        is_right.then_some(Self::Shared(buffer))
    }

    fn buffer(&self) -> &WlBuffer {
        let (Self::Shared(buffer) | Self::Gpu(buffer, _)) = self;
        buffer
    }
}

/// The bytes of a row in shared memory.
fn stride(size: Size<i32, Physical>) -> i32 {
    size.w.saturating_mul(PIXEL as i32)
}

impl Frame {
    fn offer(&self, has_gpu: bool) {
        let size = self.shape.size();
        let (width, height) = (size.w.cast_unsigned(), size.h.cast_unsigned());
        let stride = stride(size).cast_unsigned();
        let object = &self.object;
        object.buffer(wl_shm::Format::Xrgb8888, width, height, stride);
        if object.version() >= SINCE_GPU {
            if has_gpu {
                object.linux_dmabuf(Fourcc::Xrgb8888 as u32, width, height);
            }
            object.buffer_done();
        }
    }

    /// Hands a finished picture to the program.
    fn finish(&self, copying: &Copying, renderer: &mut GlesRenderer) {
        if !copying.buffer.is_alive() {
            self.object.failed();
            return;
        }
        if let Some(mapping) = &copying.mapping {
            let written = match renderer.map_texture(mapping) {
                Ok(picture) => shared_memory::write(&copying.buffer, picture).is_ok(),
                Err(error) => {
                    warn!(%error, "a picture for a program could not be read");
                    false
                }
            };
            if !written {
                self.object.failed();
                return;
            }
        }
        let object = &self.object;
        object.flags(zwlr_screencopy_frame_v1::Flags::empty());
        for area in &copying.changes {
            let [x, y, width, height] =
                [area.loc.x, area.loc.y, area.size.w, area.size.h].map(i32::cast_unsigned);
            object.damage(x, y, width, height);
        }
        let seconds = copying.at.as_secs();
        let (high, low) = ((seconds >> 32) as u32, seconds as u32);
        object.ready(high, low, copying.at.subsec_nanos());
    }
}

impl Captures {
    /// Offers the protocol to programs that may see the session.
    pub(crate) fn new(display: &DisplayHandle) -> Self {
        display.create_global::<State, ZwlrScreencopyManagerV1, _>(VERSION, Offer);
        Self::default()
    }

    /// When the next picture can be made.
    pub(crate) fn deadline(&self) -> Option<Duration> {
        self.due
    }

    /// Forgets everything that the renderer made, because it is lost.
    pub(crate) fn start_over(&mut self) {
        self.watches.clear();
        self.frames.retain(|frame| {
            let is_lost = matches!(frame.stage, Stage::Copying(_));
            if is_lost {
                frame.object.failed();
            }
            !is_lost
        });
    }

    fn find(&mut self, object: &ZwlrScreencopyFrameV1) -> Option<&mut Frame> {
        let mut frames = self.frames.iter_mut();
        frames.find(|frame| frame.object == *object)
    }
}

impl State {
    /// Makes the pictures that programs wait for. Every program gets at most one
    /// of each output in the time of one refresh.
    pub(crate) fn capture(&mut self, now: Duration) {
        self.captures.due = None;
        let clients = self.display.backend_handle();
        let watches = &mut self.captures.watches;
        watches.retain(|watch| clients.get_client_data(watch.client.clone()).is_ok());
        let is_wanted = |frame: &Frame| matches!(frame.stage, Stage::Wanted { .. });
        if !self.captures.frames.iter().any(is_wanted) {
            return;
        }
        let can_draw = !self.recovery.is_waiting() && self.backend.is_ready();
        let mut frames = std::mem::take(&mut self.captures.frames);
        frames.retain_mut(|frame| self.advance_capture(frame, can_draw, now));
        self.captures.frames = frames;
    }

    /// Makes one picture if its time has come. Returns whether the program still
    /// waits for it.
    fn advance_capture(&mut self, frame: &mut Frame, can_draw: bool, now: Duration) -> bool {
        let Stage::Wanted { memory, waits } = &mut frame.stage else {
            return true;
        };
        let shape = frame.shape;
        let mut screens = self.screens.iter();
        let screen = screens.find(|screen| screen.id == shape.output);
        let Some(screen) = screen.filter(|screen| shape.is_present(screen)) else {
            frame.object.failed();
            return false;
        };
        if !can_draw {
            return true;
        }
        let Captures {
            watches, last, due, ..
        } = &mut self.captures;
        let known = watches
            .iter()
            .position(|watch| watch.client == frame.client && watch.shape.output == shape.output);
        let place = known.unwrap_or_else(|| {
            watches.push(Watch::new(frame.client.clone(), shape));
            watches.len() - 1
        });
        let watch = &mut watches[place];
        watch.follow(shape);
        if *waits && watch.turn == Some(screen.turn()) {
            return true;
        }
        let next = watch.at.map(|at| at + screen.refresh());
        if let Some(next) = next.filter(|next| *next > now) {
            *due = Some(due.map_or(next, |due| due.min(next)));
            return true;
        }
        let hosts = Hosts {
            windows: &self.windows,
            layers: &self.layers,
        };
        if self.lock.is_open() {
            self.ui.render(screen.id);
        }
        let viewer = Viewer::Stream;
        let visible = match shape.has_cursor {
            true => compositor::visible(viewer, hosts, &self.popups, &self.cursor, &self.pointer),
            false => Visible::NOTHING,
        };
        let elements = compositor::elements(
            self.backend.renderer(),
            screen,
            hosts,
            &self.popups,
            ((&mut self.cursor, visible), &self.ui, &self.lock),
            (viewer, now),
        );
        let renderer = self.backend.renderer();
        let result = watch.take(renderer, &elements, memory, *waits);
        watch.turn = Some(screen.turn());
        let elements = elements.iter();
        let reads = elements.filter_map(|element| render::shared_buffer(renderer, element));
        let reads = reads.collect();
        let taken = match result {
            Ok(Some(taken)) => taken,
            Ok(None) => return true,
            Err(error) => {
                warn!(%error, "a picture for a program could not be made");
                watches.swap_remove(place);
                self.recovery.doubt();
                frame.object.failed();
                return false;
            }
        };
        watch.at = Some(now);
        *last += 1;
        let copying = Copying {
            number: *last,
            buffer: memory.buffer().clone(),
            mapping: taken.mapping,
            changes: taken.changes,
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

    fn add_capture(
        &mut self,
        object: ZwlrScreencopyFrameV1,
        client: &Client,
        output: &WlOutput,
        (part, has_cursor): (Option<Rectangle<f64, Logical>>, bool),
    ) {
        let output = Output::from_resource(output);
        let mut screens = self.screens.iter();
        let screen = screens.find(|screen| Some(&screen.output) == output.as_ref());
        let shape = screen.and_then(|screen| Shape::new(screen, part, has_cursor));
        let Some(shape) = shape else {
            object.failed();
            return;
        };
        let frame = Frame {
            object,
            client: client.id(),
            shape,
            stage: Stage::Offered,
        };
        frame.offer(self.offer.is_some());
        self.captures.frames.push(frame);
    }
}

impl GlobalDispatch2<ZwlrScreencopyManagerV1, State> for Offer {
    fn bind(
        &self,
        _: &mut State,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwlrScreencopyManagerV1>,
        init: &mut DataInit<'_, State>,
    ) {
        init.init(resource, Listed);
    }
}

impl Dispatch2<ZwlrScreencopyManagerV1, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        client: &Client,
        _: &ZwlrScreencopyManagerV1,
        request: zwlr_screencopy_manager_v1::Request,
        _: &DisplayHandle,
        init: &mut DataInit<'_, State>,
    ) {
        use zwlr_screencopy_manager_v1::Request;
        match request {
            Request::CaptureOutput {
                frame,
                overlay_cursor,
                output,
            } => {
                let object = init.init(frame, Once::default());
                state.add_capture(object, client, &output, (None, overlay_cursor != 0));
            }
            Request::CaptureOutputRegion {
                frame,
                overlay_cursor,
                output,
                x,
                y,
                width,
                height,
            } => {
                let object = init.init(frame, Once::default());
                if width <= 0 || height <= 0 {
                    object.failed();
                    return;
                }
                let [x, y, width, height] = [x, y, width, height].map(f64::from);
                let part = Rectangle::new((x, y).into(), (width, height).into());
                state.add_capture(object, client, &output, (Some(part), overlay_cursor != 0));
            }
            _ => {}
        }
    }
}

impl Dispatch2<ZwlrScreencopyFrameV1, State> for Once {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        object: &ZwlrScreencopyFrameV1,
        request: zwlr_screencopy_frame_v1::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
        use zwlr_screencopy_frame_v1::{Error, Request};
        let (buffer, waits) = match request {
            Request::Copy { buffer } => (buffer, false),
            Request::CopyWithDamage { buffer } => (buffer, true),
            _ => return,
        };
        if self.0.swap(true, Ordering::Relaxed) {
            object.post_error(Error::AlreadyUsed, "the picture was asked for already");
            return;
        }
        let Some(frame) = state.captures.find(object) else {
            return;
        };
        let Some(memory) = Memory::new(buffer, frame.shape.size()) else {
            object.post_error(
                Error::InvalidBuffer,
                "the buffer is not one of those that were offered",
            );
            return;
        };
        frame.stage = Stage::Wanted { memory, waits };
    }

    fn destroyed(&self, state: &mut State, _: ClientId, object: &ZwlrScreencopyFrameV1) {
        state
            .captures
            .frames
            .retain(|frame| frame.object != *object);
    }
}
