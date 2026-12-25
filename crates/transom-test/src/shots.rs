//! A client that takes pictures of outputs.

use std::{
    fs::File,
    os::{fd::AsFd, unix::fs::FileExt},
};

use wayland_client::{
    Connection, Dispatch, QueueHandle, WEnum, delegate_noop,
    protocol::{
        wl_buffer::{self, WlBuffer},
        wl_shm,
    },
};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
};

use crate::{Client, GpuBuffer, client::State, virtual_input::file_with};

/// How far the picture is from the start of the memory, in bytes.
const OFFSET: i32 = 64;

/// A picture that a client asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shot(usize);

/// An area of a picture, as its place and its size.
pub type Part = ((i32, i32), (i32, i32));

/// What became of a picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShotAnswer {
    /// It is there, and these parts changed.
    Ready(Vec<Part>),
    /// There will be none.
    Failed,
}

#[derive(Debug, Default)]
pub(crate) struct Shots(Vec<Known>);

#[derive(Debug)]
struct Known {
    object: ZwlrScreencopyFrameV1,
    size: Option<(i32, i32)>,
    memory: Option<File>,
    changes: Vec<Part>,
    answer: Option<ShotAnswer>,
}

impl Client {
    /// Asks for a picture of an output, given by its place in the list of outputs
    /// of the client. A part is given in logical pixels.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn take_shot(&mut self, output: usize, part: Option<Part>, has_cursor: bool) -> Shot {
        let manager: ZwlrScreencopyManagerV1 = self.bind_offer(3);
        let handle = self.handle();
        let state = self.state();
        let shot = Shot(state.shots.0.len());
        let output = &state.outputs.list[output];
        let has_cursor = has_cursor.into();
        let object = match part {
            None => manager.capture_output(has_cursor, output, &handle, shot),
            Some(((x, y), (width, height))) => manager
                .capture_output_region(has_cursor, output, x, y, width, height, &handle, shot),
        };
        self.state_mut().shots.0.push(Known {
            object,
            size: None,
            memory: None,
            changes: Vec::new(),
            answer: None,
        });
        shot
    }

    /// The size of the memory that the picture needs, once that is known.
    pub fn shot_size(&self, shot: Shot) -> Option<(i32, i32)> {
        self.state().shots.0[shot.0].size
    }

    /// Lets the compositor write the picture into new memory of the right size,
    /// at once or only when something changed.
    ///
    /// # Panics
    ///
    /// Panics when the size is not known yet.
    pub fn copy_shot(&mut self, shot: Shot, waits: bool) {
        let size = self.shot_size(shot).expect("the size is known");
        self.copy_shot_as(shot, size, wl_shm::Format::Xrgb8888, waits);
    }

    /// The same with memory that may be wrong.
    ///
    /// # Panics
    ///
    /// Panics when there is no memory.
    pub fn copy_shot_as(
        &mut self,
        shot: Shot,
        size: (i32, i32),
        format: wl_shm::Format,
        waits: bool,
    ) {
        let (file, buffer) = self.picture_memory(size, size.0 * 4, format);
        self.state_mut().shots.0[shot.0].memory = Some(file);
        self.send_copy(shot, &buffer, waits);
    }

    /// Makes memory for a picture that begins somewhere in a file.
    pub(crate) fn picture_memory(
        &self,
        (width, height): (i32, i32),
        stride: i32,
        format: wl_shm::Format,
    ) -> (File, WlBuffer) {
        let length = stride * height + OFFSET;
        let file = File::from(file_with(&vec![0; length.unsigned_abs() as usize]));
        let handle = self.handle();
        let pool = self.shm().create_pool(file.as_fd(), length, &handle, ());
        let buffer = pool.create_buffer(OFFSET, width, height, stride, format, &handle, Kept);
        pool.destroy();
        (file, buffer)
    }

    /// Lets the compositor copy the picture into memory of a GPU.
    ///
    /// # Panics
    ///
    /// Panics when the compositor did not accept the buffer.
    pub fn copy_shot_to_gpu(&mut self, shot: Shot, buffer: GpuBuffer) {
        let buffer = self.accepted(buffer).clone();
        self.send_copy(shot, &buffer, false);
    }

    fn send_copy(&mut self, shot: Shot, buffer: &WlBuffer, waits: bool) {
        let object = &self.state().shots.0[shot.0].object;
        match waits {
            false => object.copy(buffer),
            true => object.copy_with_damage(buffer),
        }
    }

    /// Makes the memory of a picture shorter than its buffer.
    ///
    /// # Panics
    ///
    /// Panics when the picture has no memory.
    pub fn shorten_shot(&mut self, shot: Shot) {
        let memory = self.state().shots.0[shot.0].memory.as_ref();
        let memory = memory.expect("the picture has memory");
        memory.set_len(0).expect("a file can become shorter");
    }

    /// What became of a picture, or `None` as long as that is open.
    pub fn shot_answer(&self, shot: Shot) -> Option<&ShotAnswer> {
        self.state().shots.0[shot.0].answer.as_ref()
    }

    /// The color of a pixel in the memory of a picture.
    ///
    /// # Panics
    ///
    /// Panics when the picture has no such pixel.
    pub fn shot_pixel(&self, shot: Shot, at: (i32, i32)) -> [u8; 3] {
        let shot = &self.state().shots.0[shot.0];
        let size = shot.size.expect("the size is known");
        let memory = shot.memory.as_ref().expect("the picture has memory");
        let [r, g, b, _] = pixel(memory, size, size.0 * 4, at);
        [r, g, b]
    }

    /// Does not want the picture any more.
    pub fn drop_shot(&mut self, shot: Shot) {
        self.state().shots.0[shot.0].object.destroy();
    }
}

/// Reads a pixel of a picture as red, green, blue and alpha.
pub(crate) fn pixel(
    memory: &File,
    (width, height): (i32, i32),
    stride: i32,
    (x, y): (i32, i32),
) -> [u8; 4] {
    assert!(x < width && y < height, "the picture is smaller");
    let start = u64::from((y * stride + x * 4 + OFFSET).unsigned_abs());
    let mut pixel = [0; 4];
    memory
        .read_exact_at(&mut pixel, start)
        .expect("the memory has the size of the picture");
    let [b, g, r, a] = pixel;
    [r, g, b, a]
}

/// Marks a buffer that stays.
#[derive(Debug)]
struct Kept;

delegate_noop!(State: ZwlrScreencopyManagerV1);

impl Dispatch<WlBuffer, Kept> for State {
    fn event(
        _: &mut Self,
        _: &WlBuffer,
        _: wl_buffer::Event,
        _: &Kept,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, Shot> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        shot: &Shot,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_screencopy_frame_v1::Event;
        let signed = |number: u32| number.cast_signed();
        let shot = &mut state.shots.0[shot.0];
        match event {
            Event::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                assert_eq!(format, WEnum::Value(wl_shm::Format::Xrgb8888));
                assert_eq!(stride, width * 4);
                shot.size = Some((signed(width), signed(height)));
            }
            Event::Damage {
                x,
                y,
                width,
                height,
            } => {
                let part = ((signed(x), signed(y)), (signed(width), signed(height)));
                shot.changes.push(part);
            }
            Event::Ready { .. } => {
                let changes = std::mem::take(&mut shot.changes);
                shot.answer = Some(ShotAnswer::Ready(changes));
            }
            Event::Failed => shot.answer = Some(ShotAnswer::Failed),
            _ => {}
        }
    }
}
