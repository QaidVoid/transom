//! The older protocol for pictures of outputs, which most screenshot tools use.

use std::sync::atomic::{AtomicBool, Ordering};

use smithay::{
    backend::allocator::Fourcc,
    output::Output,
    reexports::{
        wayland_protocols_wlr::screencopy::v1::server::{
            zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
            zwlr_screencopy_manager_v1::{self, ZwlrScreencopyManagerV1},
        },
        wayland_server::{
            Client, DataInit, DisplayHandle, New, Resource,
            backend::ClientId,
            protocol::{wl_output::WlOutput, wl_shm},
        },
    },
    utils::{Logical, Rectangle},
    wayland::{Dispatch2, GlobalDispatch2},
};

use crate::{
    captures::{Answer, Copying, Frame, Key, Memory, Shape, Stage, Wish},
    compositor::State,
    shared_memory::PIXEL,
    virtual_input::{Listed, Offer},
};

/// The version of the protocol.
const VERSION: u32 = 3;

/// The first version that tells which memory of the GPU can be used.
const SINCE_GPU: u32 = 3;

/// A picture that was promised with one shape. It cannot be made with another.
#[derive(Debug)]
pub(crate) struct Promise {
    object: ZwlrScreencopyFrameV1,
    pub(crate) shape: Shape,
    /// The whole output at that time.
    pub(crate) whole: Shape,
    /// Whether the program wants to know what changed.
    is_curious: bool,
}

/// Belongs to a picture that can be asked for only once.
#[derive(Debug, Default)]
pub(crate) struct Once(AtomicBool);

/// Offers the protocol to programs that may see the session.
pub(crate) fn offer(display: &DisplayHandle) {
    display.create_global::<State, ZwlrScreencopyManagerV1, _>(VERSION, Offer);
}

impl Promise {
    fn offer(&self, has_gpu: bool) {
        let size = self.shape.size();
        let (width, height) = (size.w.cast_unsigned(), size.h.cast_unsigned());
        let stride = width.saturating_mul(PIXEL as u32);
        let object = &self.object;
        object.buffer(wl_shm::Format::Xrgb8888, width, height, stride);
        if object.version() >= SINCE_GPU {
            if has_gpu {
                object.linux_dmabuf(Fourcc::Xrgb8888 as u32, width, height);
            }
            object.buffer_done();
        }
    }

    pub(crate) fn fail(&self) {
        self.object.failed();
    }

    pub(crate) fn fulfil(&self, copying: &Copying) {
        let object = &self.object;
        object.flags(zwlr_screencopy_frame_v1::Flags::empty());
        for area in copying.changes.iter().filter(|_| self.is_curious) {
            let [x, y, width, height] =
                [area.loc.x, area.loc.y, area.size.w, area.size.h].map(i32::cast_unsigned);
            object.damage(x, y, width, height);
        }
        let (high, low) = halves(copying.at.as_secs());
        object.ready(high, low, copying.at.subsec_nanos());
    }
}

/// The upper and the lower half of a number.
pub(crate) fn halves(number: u64) -> (u32, u32) {
    ((number >> 32) as u32, number as u32)
}

impl State {
    fn add_screencopy(
        &mut self,
        object: ZwlrScreencopyFrameV1,
        client: &Client,
        output: &WlOutput,
        (part, has_cursor): (Option<Rectangle<f64, Logical>>, bool),
    ) {
        let output = Output::from_resource(output);
        let mut screens = self.screens.iter();
        let screen = screens.find(|screen| Some(&screen.output) == output.as_ref());
        let shape = screen.and_then(|screen| {
            let shape = Shape::output(screen, part, has_cursor)?;
            Some((shape, Shape::output(screen, None, false)?, screen.id))
        });
        let Some((shape, whole, output)) = shape else {
            object.failed();
            return;
        };
        let promise = Promise {
            object,
            shape,
            whole,
            is_curious: false,
        };
        promise.offer(self.offer.is_some());
        self.captures.frames.push(Frame {
            answer: Answer::Screencopy(promise),
            key: Key::Client(client.id(), output),
            stage: Stage::Offered,
        });
    }
}

fn is_about(frame: &Frame, object: &ZwlrScreencopyFrameV1) -> bool {
    matches!(&frame.answer, Answer::Screencopy(promise) if promise.object == *object)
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
                state.add_screencopy(object, client, &output, (None, overlay_cursor != 0));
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
                state.add_screencopy(object, client, &output, (Some(part), overlay_cursor != 0));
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
        let mut frames = state.captures.frames.iter_mut();
        let Some(frame) = frames.find(|frame| is_about(frame, object)) else {
            return;
        };
        let Answer::Screencopy(promise) = &mut frame.answer else {
            return;
        };
        let shape = promise.shape;
        let memory = Memory::new(buffer);
        let memory = memory.filter(|memory| memory.fits(shape.size(), shape.formats()));
        let Some(memory) = memory else {
            object.post_error(
                Error::InvalidBuffer,
                "the buffer is not one of those that were offered",
            );
            return;
        };
        promise.is_curious = waits;
        frame.stage = Stage::Wanted(Wish {
            memory,
            waits,
            lacks: None,
        });
    }

    fn destroyed(&self, state: &mut State, _: ClientId, object: &ZwlrScreencopyFrameV1) {
        let frames = &mut state.captures.frames;
        frames.retain(|frame| !is_about(frame, object));
    }
}
