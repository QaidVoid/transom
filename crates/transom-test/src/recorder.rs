//! A client that records outputs, windows and the cursor.

use std::{fs::File, os::unix::fs::FileExt};

use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop,
    protocol::{
        wl_buffer::WlBuffer,
        wl_output::{self, WlOutput},
        wl_shm,
    },
};
use wayland_protocols::ext::{
    image_capture_source::v1::client::{
        ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
        ext_image_capture_source_v1::ExtImageCaptureSourceV1,
        ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
    },
    image_copy_capture::v1::client::{
        ext_image_copy_capture_cursor_session_v1::{self, ExtImageCopyCaptureCursorSessionV1},
        ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1, FailureReason},
        ext_image_copy_capture_manager_v1::{ExtImageCopyCaptureManagerV1, Options},
        ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
    },
};

use crate::{Client, GpuBuffer, Part, client::State, shots::pixel};

/// Something that a client records.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recording(usize);

/// What a client can record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Subject {
    /// An output, by its place in the list of outputs of the client.
    Output(usize),
    /// A window, by its place in [`Client::named_windows`].
    Window(usize),
}

/// What memory the pictures of a recording need.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Terms {
    /// The size in pixels.
    pub size: (i32, i32),
    /// The formats of shared memory, from the best to the worst.
    pub formats: Vec<wl_shm::Format>,
    /// The formats of memory of the GPU with their layouts.
    pub gpu: Vec<(u32, u64)>,
}

/// What became of the last picture of a recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recorded {
    /// It is there.
    Ready {
        /// The parts that changed.
        changes: Vec<Part>,
        /// How the picture lies in the memory.
        transform: wl_output::Transform,
    },
    /// There will be none, for this reason.
    Failed(FailureReason),
}

/// A mistake that a client can make.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordingMistake {
    /// An option that does not exist.
    UnknownOption,
    /// A second picture while the first one is still there.
    TwoPictures,
    /// A picture without a buffer.
    NoBuffer,
    /// Another buffer after the picture was asked for.
    LateBuffer,
    /// The same picture twice.
    AskedTwice,
    /// A part of the buffer before its beginning.
    WrongPart,
    /// Two sessions for the picture of one cursor.
    TwoCursorSessions,
}

#[derive(Debug, Default)]
pub(crate) struct Recordings(Vec<Known>);

#[derive(Debug)]
struct Known {
    session: ExtImageCopyCaptureSessionV1,
    cursor: Option<ExtImageCopyCaptureCursorSessionV1>,
    coming: Terms,
    terms: Option<Terms>,
    is_over: bool,
    frame: Option<ExtImageCopyCaptureFrameV1>,
    memory: Option<(File, WlBuffer, (i32, i32))>,
    changes: Vec<Part>,
    transform: Option<wl_output::Transform>,
    answer: Option<Recorded>,
    is_inside: bool,
    position: (i32, i32),
    hotspot: (i32, i32),
}

/// How far the rows are apart in memory. There is a gap between them.
fn stride((width, _): (i32, i32)) -> i32 {
    width * 4 + 32
}

impl Client {
    fn source(&mut self, subject: Subject) -> ExtImageCaptureSourceV1 {
        let handle = self.handle();
        match subject {
            Subject::Output(output) => {
                let manager: ExtOutputImageCaptureSourceManagerV1 = self.bind_offer(1);
                let output: WlOutput = self.state().outputs.list[output].clone();
                manager.create_source(&output, &handle, ())
            }
            Subject::Window(window) => {
                let manager: ExtForeignToplevelImageCaptureSourceManagerV1 = self.bind_offer(1);
                let window = self.named_windows()[window].handle.clone();
                manager.create_source(&window, &handle, ())
            }
        }
    }

    fn add_recording(
        &mut self,
        session: ExtImageCopyCaptureSessionV1,
        cursor: Option<ExtImageCopyCaptureCursorSessionV1>,
    ) {
        self.state_mut().recordings.0.push(Known {
            session,
            cursor,
            coming: Terms::default(),
            terms: None,
            is_over: false,
            frame: None,
            memory: None,
            changes: Vec::new(),
            transform: None,
            answer: None,
            is_inside: false,
            position: (0, 0),
            hotspot: (0, 0),
        });
    }

    /// Begins to record something.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn record(&mut self, subject: Subject, has_cursor: bool) -> Recording {
        let source = self.source(subject);
        let manager: ExtImageCopyCaptureManagerV1 = self.bind_offer(1);
        let recording = Recording(self.state().recordings.0.len());
        let options = match has_cursor {
            true => Options::PaintCursors,
            false => Options::empty(),
        };
        let session = manager.create_session(&source, options, &self.handle(), recording);
        source.destroy();
        self.add_recording(session, None);
        recording
    }

    /// Begins to follow the cursor on something, and to record its picture.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that, or when the client has no
    /// pointer.
    pub fn record_cursor(&mut self, subject: Subject) -> Recording {
        let source = self.source(subject);
        let manager: ExtImageCopyCaptureManagerV1 = self.bind_offer(1);
        let recording = Recording(self.state().recordings.0.len());
        let handle = self.handle();
        let pointer = self.mouse().clone();
        let cursor = manager.create_pointer_cursor_session(&source, &pointer, &handle, recording);
        let session = cursor.get_capture_session(&handle, recording);
        self.add_recording(session, Some(cursor));
        recording
    }

    fn recording(&self, recording: Recording) -> &Known {
        &self.state().recordings.0[recording.0]
    }

    /// The memory that the pictures need, once that is known.
    pub fn recording_terms(&self, recording: Recording) -> Option<&Terms> {
        self.recording(recording).terms.as_ref()
    }

    /// Whether the compositor said that there will be no more pictures.
    pub fn is_recording_over(&self, recording: Recording) -> bool {
        self.recording(recording).is_over
    }

    /// Asks for the next picture. It goes into the same memory as the one before
    /// as long as that has the right size. The memory lacks what is in `stale`.
    ///
    /// # Panics
    ///
    /// Panics when it is not known yet which memory is needed.
    pub fn record_next(&mut self, recording: Recording, stale: &[Part]) {
        let known = self.recording(recording);
        let terms = known.terms.clone().expect("the terms are known");
        let is_right = |(_, _, size): &&(File, WlBuffer, _)| *size == terms.size;
        let buffer = known.memory.as_ref().filter(is_right);
        let buffer = buffer.map(|(_, buffer, _)| buffer.clone());
        let buffer = buffer.unwrap_or_else(|| {
            let (file, buffer) =
                self.picture_memory(terms.size, stride(terms.size), terms.formats[0]);
            let known = &mut self.state_mut().recordings.0[recording.0];
            known.memory = Some((file, buffer.clone(), terms.size));
            buffer
        });
        self.ask_for_picture(recording, &buffer, stale);
    }

    /// Asks for the next picture in memory of a GPU.
    ///
    /// # Panics
    ///
    /// Panics when the compositor did not accept the buffer.
    pub fn record_to_gpu(&mut self, recording: Recording, buffer: GpuBuffer) {
        let buffer = self.accepted(buffer).clone();
        self.ask_for_picture(recording, &buffer, &[]);
    }

    fn ask_for_picture(&mut self, recording: Recording, buffer: &WlBuffer, stale: &[Part]) {
        let frame = self.new_frame(recording);
        frame.attach_buffer(buffer);
        for ((x, y), (width, height)) in stale {
            frame.damage_buffer(*x, *y, *width, *height);
        }
        frame.capture();
    }

    fn new_frame(&mut self, recording: Recording) -> ExtImageCopyCaptureFrameV1 {
        let handle = self.handle();
        let known = &mut self.state_mut().recordings.0[recording.0];
        if let Some(last) = known.frame.take() {
            last.destroy();
        }
        known.answer = None;
        known.changes.clear();
        let frame = known.session.create_frame(&handle, recording);
        known.frame = Some(frame.clone());
        frame
    }

    /// What became of the last picture, or `None` as long as that is open.
    pub fn recorded(&self, recording: Recording) -> Option<&Recorded> {
        self.recording(recording).answer.as_ref()
    }

    /// A pixel in the memory of a recording, as red, green, blue and alpha.
    ///
    /// # Panics
    ///
    /// Panics when there is no such pixel.
    pub fn recorded_pixel(&self, recording: Recording, at: (i32, i32)) -> [u8; 4] {
        let memory = self.recording(recording).memory.as_ref();
        let (memory, _, size) = memory.expect("there is memory");
        pixel(memory, *size, stride(*size), at)
    }

    /// Makes everything in the memory of a recording black and transparent.
    ///
    /// # Panics
    ///
    /// Panics when there is no memory.
    pub fn spoil_recording(&mut self, recording: Recording) {
        let memory = self.recording(recording).memory.as_ref();
        let (memory, ..) = memory.expect("there is memory");
        let length = memory.metadata().expect("it has a length").len();
        let nothing = vec![0; usize::try_from(length).expect("it is small")];
        memory.write_all_at(&nothing, 0).expect("it can be written");
    }

    /// Where the point of the cursor is, and where it is in the picture of the
    /// cursor. This is `None` while the cursor is elsewhere.
    pub fn recorded_cursor(&self, recording: Recording) -> Option<((i32, i32), (i32, i32))> {
        let known = self.recording(recording);
        known.is_inside.then_some((known.position, known.hotspot))
    }

    /// Ends a recording. A picture that it was asked for can still come.
    pub fn stop_recording(&mut self, recording: Recording) {
        self.recording(recording).session.destroy();
    }

    /// Does something that the protocol forbids.
    ///
    /// # Panics
    ///
    /// Panics when the client does not record anything yet.
    pub fn misuse_recording(&mut self, recording: Recording, mistake: RecordingMistake) {
        let handle = self.handle();
        let buffer = |client: &Self| {
            let buffer = client.picture_memory((1, 1), 4, wl_shm::Format::Xrgb8888);
            buffer.1
        };
        match mistake {
            RecordingMistake::UnknownOption => {
                let source = self.source(Subject::Output(0));
                let manager: ExtImageCopyCaptureManagerV1 = self.bind_offer(1);
                let options = Options::from_bits_retain(1 << 7);
                manager.create_session(&source, options, &handle, recording);
            }
            RecordingMistake::TwoPictures => {
                self.new_frame(recording);
                let session = &self.recording(recording).session;
                session.create_frame(&handle, recording);
            }
            RecordingMistake::NoBuffer => self.new_frame(recording).capture(),
            RecordingMistake::LateBuffer => {
                let frame = self.new_frame(recording);
                frame.attach_buffer(&buffer(self));
                frame.capture();
                frame.attach_buffer(&buffer(self));
            }
            RecordingMistake::AskedTwice => {
                let frame = self.new_frame(recording);
                frame.attach_buffer(&buffer(self));
                frame.capture();
                frame.capture();
            }
            RecordingMistake::WrongPart => {
                self.new_frame(recording).damage_buffer(-1, 0, 5, 5);
            }
            RecordingMistake::TwoCursorSessions => {
                let cursor = self.recording(recording).cursor.as_ref();
                let cursor = cursor.expect("it records the cursor");
                cursor.get_capture_session(&handle, recording);
            }
        }
    }
}

delegate_noop!(State: ExtForeignToplevelImageCaptureSourceManagerV1);
delegate_noop!(State: ExtOutputImageCaptureSourceManagerV1);
delegate_noop!(State: ExtImageCaptureSourceV1);
delegate_noop!(State: ExtImageCopyCaptureManagerV1);

impl Dispatch<ExtImageCopyCaptureCursorSessionV1, Recording> for State {
    fn event(
        state: &mut Self,
        _: &ExtImageCopyCaptureCursorSessionV1,
        event: ext_image_copy_capture_cursor_session_v1::Event,
        recording: &Recording,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_cursor_session_v1::Event;
        let known = &mut state.recordings.0[recording.0];
        match event {
            Event::Enter => known.is_inside = true,
            Event::Leave => known.is_inside = false,
            Event::Position { x, y } => {
                assert!(known.is_inside, "a place comes only after the cursor");
                known.position = (x, y);
            }
            Event::Hotspot { x, y } => known.hotspot = (x, y),
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, Recording> for State {
    fn event(
        state: &mut Self,
        session: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        recording: &Recording,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_session_v1::Event;
        let mut list = state.recordings.0.iter_mut();
        let known = list.nth(recording.0);
        let Some(known) = known.filter(|known| known.session.id() == session.id()) else {
            return;
        };
        match event {
            Event::BufferSize { width, height } => {
                known.coming.size = (width.cast_signed(), height.cast_signed());
            }
            Event::ShmFormat {
                format: WEnum::Value(format),
            } => known.coming.formats.push(format),
            Event::DmabufFormat { format, modifiers } => {
                let modifiers = modifiers.as_chunks().0.iter();
                let modifiers = modifiers.map(|bytes| (format, u64::from_ne_bytes(*bytes)));
                known.coming.gpu.extend(modifiers);
            }
            Event::Done => known.terms = Some(std::mem::take(&mut known.coming)),
            Event::Stopped => known.is_over = true,
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, Recording> for State {
    fn event(
        state: &mut Self,
        frame: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        recording: &Recording,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_frame_v1::Event;
        let known = &mut state.recordings.0[recording.0];
        if known.frame.as_ref() != Some(frame) {
            return;
        }
        match event {
            Event::Transform {
                transform: WEnum::Value(transform),
            } => known.transform = Some(transform),
            Event::Damage {
                x,
                y,
                width,
                height,
            } => known.changes.push(((x, y), (width, height))),
            Event::Ready => {
                known.answer = Some(Recorded::Ready {
                    changes: std::mem::take(&mut known.changes),
                    transform: known.transform.take().expect("the transform comes first"),
                });
            }
            Event::Failed {
                reason: WEnum::Value(reason),
            } => known.answer = Some(Recorded::Failed(reason)),
            _ => {}
        }
    }
}
