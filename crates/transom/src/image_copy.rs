//! The newer protocol for pictures of outputs, windows and the cursor, which
//! recordings and shared screens use.
//!
//! A program begins a session for something that it wants to see, and then asks
//! for one picture after the other. Each one but the first comes only when
//! something has changed.

use std::ops::Range;

use smithay::{
    backend::allocator::dmabuf::Dmabuf,
    backend::{
        allocator::Fourcc,
        renderer::{Bind, ImportDma, gles::GlesRenderer},
    },
    output::Output,
    reexports::{
        wayland_protocols::ext::{
            image_capture_source::v1::server::{
                ext_foreign_toplevel_image_capture_source_manager_v1::{
                    self, ExtForeignToplevelImageCaptureSourceManagerV1,
                },
                ext_image_capture_source_v1::{self, ExtImageCaptureSourceV1},
                ext_output_image_capture_source_manager_v1::{
                    self, ExtOutputImageCaptureSourceManagerV1,
                },
            },
            image_copy_capture::v1::server::{
                ext_image_copy_capture_cursor_session_v1::{
                    self, ExtImageCopyCaptureCursorSessionV1,
                },
                ext_image_copy_capture_frame_v1::{
                    self, ExtImageCopyCaptureFrameV1, FailureReason,
                },
                ext_image_copy_capture_manager_v1::{self, ExtImageCopyCaptureManagerV1, Options},
                ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
            },
        },
        wayland_server::{
            Client, DataInit, DisplayHandle, New, Resource, WEnum, backend::ClientId,
            protocol::wl_buffer::WlBuffer,
        },
    },
    utils::{Physical, Point, Size},
    wayland::{Dispatch2, GlobalDispatch2, foreign_toplevel_list::ForeignToplevelHandle},
};

use crate::{
    captures::{
        self, Answer, Copying, Failure, Frame, Key, Layer, Memory, Sight, Stage, Target, Wish,
    },
    compositor::State,
    offers,
    screencopy::halves,
    virtual_input::{Listed, Offer},
};

/// The version of each part of the protocol.
const VERSION: u32 = 1;

/// A program that looks at something.
#[derive(Debug)]
pub(crate) struct Session {
    object: ExtImageCopyCaptureSessionV1,
    pub(crate) number: u64,
    /// Is nothing when the session is over.
    target: Option<Target>,
    layer: Layer,
    /// The memory that the program was told to use.
    told: Option<Terms>,
    /// The last picture that it asked for.
    frame: Option<ExtImageCopyCaptureFrameV1>,
}

/// What memory a picture needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Terms {
    size: Size<i32, Physical>,
    formats: &'static [Fourcc],
}

/// A program that wants to know where the cursor is.
#[derive(Debug)]
pub(crate) struct Follower {
    object: ExtImageCopyCaptureCursorSessionV1,
    target: Option<Target>,
    has_session: bool,
    /// The place of the point of the cursor, and where that is in its picture.
    told: Option<(Point<i32, Physical>, Point<i32, Physical>)>,
}

/// A picture that a session was asked for.
#[derive(Debug)]
pub(crate) struct Promise {
    object: ExtImageCopyCaptureFrameV1,
    pub(crate) session: u64,
    buffer: Option<WlBuffer>,
    /// The rows that the buffer lacks.
    lacks: Range<i32>,
}

/// What a program chose to look at. It is nothing when that was gone already.
#[derive(Debug)]
pub(crate) struct Source(Option<Target>);

/// Belongs to the session with this number.
#[derive(Debug)]
pub(crate) struct OfSession(u64);

/// Offers the protocol to programs that may see the session.
pub(crate) fn offer(display: &DisplayHandle) {
    display.create_global::<State, ExtOutputImageCaptureSourceManagerV1, _>(VERSION, Offer);
    display
        .create_global::<State, ExtForeignToplevelImageCaptureSourceManagerV1, _>(VERSION, Offer);
    display.create_global::<State, ExtImageCopyCaptureManagerV1, _>(VERSION, Offer);
}

impl Session {
    fn tell(&mut self, terms: Terms, renderer: &GlesRenderer) {
        if self.told.replace(terms) == Some(terms) {
            return;
        }
        let object = &self.object;
        let Size { w, h, .. } = terms.size;
        object.buffer_size(w.cast_unsigned(), h.cast_unsigned());
        for format in terms.formats {
            object.shm_format(captures::shared_format(*format));
        }
        if let Some(node) = offers::node(renderer) {
            object.dmabuf_device(node.dev_id().to_ne_bytes().to_vec());
            for format in terms.formats {
                let modifiers = modifiers(renderer, *format);
                if !modifiers.is_empty() {
                    object.dmabuf_format(*format as u32, modifiers);
                }
            }
        }
        object.done();
    }

    fn stop(&mut self) {
        self.target = None;
        self.object.stopped();
    }
}

/// How memory of the GPU with this format can be laid out so that a picture can
/// be drawn into it, as the protocol wants it.
fn modifiers(renderer: &GlesRenderer, format: Fourcc) -> Vec<u8> {
    let readable = renderer.dmabuf_formats();
    let formats = Bind::<Dmabuf>::supported_formats(renderer).unwrap_or_default();
    let formats = formats.iter().filter(|known| known.code == format);
    let formats = formats.filter(|known| readable.contains(known));
    formats
        .flat_map(|known| u64::from(known.modifier).to_ne_bytes())
        .collect()
}

impl Follower {
    fn tell(&mut self, place: Option<(Point<i32, Physical>, Point<i32, Physical>)>) {
        let before = std::mem::replace(&mut self.told, place);
        match (before, place) {
            (None, Some(_)) => self.object.enter(),
            (Some(_), None) => self.object.leave(),
            _ => {}
        }
        let Some((position, hotspot)) = place else {
            return;
        };
        if before.is_none_or(|(before, _)| before != position) {
            self.object.position(position.x, position.y);
        }
        if before.is_none_or(|(_, before)| before != hotspot) {
            self.object.hotspot(hotspot.x, hotspot.y);
        }
    }
}

impl Promise {
    pub(crate) fn fail(&self, failure: Failure) {
        self.object.failed(match failure {
            Failure::Unknown => FailureReason::Unknown,
            Failure::Memory => FailureReason::BufferConstraints,
            Failure::Over => FailureReason::Stopped,
        });
    }

    pub(crate) fn fulfil(&self, copying: &Copying) {
        let object = &self.object;
        object.transform(copying.transform.into());
        for area in &copying.changes {
            object.damage(area.loc.x, area.loc.y, area.size.w, area.size.h);
        }
        let (high, low) = halves(copying.at.as_secs());
        object.presentation_time(high, low, copying.at.subsec_nanos());
        object.ready();
    }
}

impl State {
    /// Tells programs what memory they need for what they look at, and where the
    /// cursor is.
    pub(crate) fn follow_sessions(&mut self) {
        let captures = &mut self.captures;
        let frames = &captures.frames;
        captures.sessions.retain(|session| {
            let key = Key::Session(session.number);
            session.object.is_alive() || frames.iter().any(|frame| frame.key == key)
        });
        let mut sessions = std::mem::take(&mut captures.sessions);
        let mut followers = std::mem::take(&mut captures.followers);
        for session in &mut sessions {
            let Some(target) = session.target else {
                continue;
            };
            let terms = match self.sight(target, session.layer) {
                Sight::Gone => {
                    session.stop();
                    continue;
                }
                Sight::Nothing if session.told.is_some() => continue,
                Sight::Nothing => Terms {
                    size: (1, 1).into(),
                    formats: &[Fourcc::Argb8888],
                },
                Sight::Shape(shape) => Terms {
                    size: shape.size(),
                    formats: shape.formats(),
                },
            };
            session.tell(terms, self.backend.renderer());
        }
        for follower in &mut followers {
            let spot = follower.target.and_then(|target| self.spot(target));
            let place = |spot: captures::Spot| {
                let origin = Point::default() - spot.shape.part.loc;
                (spot.position, origin)
            };
            follower.tell(spot.map(place));
        }
        self.captures.sessions = sessions;
        self.captures.followers = followers;
    }

    /// What a session shows at present.
    pub(crate) fn sight_of_session(&mut self, number: u64) -> Sight {
        let mut sessions = self.captures.sessions.iter();
        let session = sessions.find(|session| session.number == number);
        let seen = session.and_then(|session| Some((session.target?, session.layer)));
        seen.map_or(Sight::Gone, |(target, layer)| self.sight(target, layer))
    }

    fn add_session(
        &mut self,
        session: New<ExtImageCopyCaptureSessionV1>,
        target: Option<Target>,
        layer: Layer,
        init: &mut DataInit<'_, Self>,
    ) {
        let number = self.captures.next_number();
        let mut session = Session {
            object: init.init(session, OfSession(number)),
            number,
            target,
            layer,
            told: None,
            frame: None,
        };
        if target.is_none() {
            session.stop();
        }
        self.captures.sessions.push(session);
    }

    fn add_frame(&mut self, object: ExtImageCopyCaptureFrameV1, number: u64) {
        let mut sessions = self.captures.sessions.iter_mut();
        let Some(session) = sessions.find(|session| session.number == number) else {
            return;
        };
        if session.frame.as_ref().is_some_and(Resource::is_alive) {
            session.object.post_error(
                ext_image_copy_capture_session_v1::Error::DuplicateFrame,
                "the last picture is not destroyed yet",
            );
            return;
        }
        session.frame = Some(object.clone());
        self.captures.frames.push(Frame {
            answer: Answer::Session(Promise {
                object,
                session: number,
                buffer: None,
                lacks: 0..0,
            }),
            key: Key::Session(number),
            stage: Stage::Offered,
        });
    }
}

fn is_about(frame: &Frame, object: &ExtImageCopyCaptureFrameV1) -> bool {
    matches!(&frame.answer, Answer::Session(promise) if promise.object == *object)
}

impl GlobalDispatch2<ExtOutputImageCaptureSourceManagerV1, State> for Offer {
    fn bind(
        &self,
        _: &mut State,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ExtOutputImageCaptureSourceManagerV1>,
        init: &mut DataInit<'_, State>,
    ) {
        init.init(resource, Listed);
    }
}

impl Dispatch2<ExtOutputImageCaptureSourceManagerV1, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        _: &ExtOutputImageCaptureSourceManagerV1,
        request: ext_output_image_capture_source_manager_v1::Request,
        _: &DisplayHandle,
        init: &mut DataInit<'_, State>,
    ) {
        use ext_output_image_capture_source_manager_v1::Request;
        if let Request::CreateSource { source, output } = request {
            let output = Output::from_resource(&output);
            let mut screens = state.screens.iter();
            let screen = screens.find(|screen| Some(&screen.output) == output.as_ref());
            init.init(
                source,
                Source(screen.map(|screen| Target::Output(screen.id))),
            );
        }
    }
}

impl GlobalDispatch2<ExtForeignToplevelImageCaptureSourceManagerV1, State> for Offer {
    fn bind(
        &self,
        _: &mut State,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ExtForeignToplevelImageCaptureSourceManagerV1>,
        init: &mut DataInit<'_, State>,
    ) {
        init.init(resource, Listed);
    }
}

impl Dispatch2<ExtForeignToplevelImageCaptureSourceManagerV1, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        _: &ExtForeignToplevelImageCaptureSourceManagerV1,
        request: ext_foreign_toplevel_image_capture_source_manager_v1::Request,
        _: &DisplayHandle,
        init: &mut DataInit<'_, State>,
    ) {
        use ext_foreign_toplevel_image_capture_source_manager_v1::Request;
        if let Request::CreateSource {
            source,
            toplevel_handle,
        } = request
        {
            let entry = ForeignToplevelHandle::from_resource(&toplevel_handle);
            let window = entry.and_then(|entry| state.windows.with_entry(&entry));
            init.init(source, Source(window.map(Target::Window)));
        }
    }
}

impl Dispatch2<ExtImageCaptureSourceV1, State> for Source {
    fn request(
        &self,
        _: &mut State,
        _: &Client,
        _: &ExtImageCaptureSourceV1,
        _: ext_image_capture_source_v1::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
    }
}

impl GlobalDispatch2<ExtImageCopyCaptureManagerV1, State> for Offer {
    fn bind(
        &self,
        _: &mut State,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ExtImageCopyCaptureManagerV1>,
        init: &mut DataInit<'_, State>,
    ) {
        init.init(resource, Listed);
    }
}

impl Dispatch2<ExtImageCopyCaptureManagerV1, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        manager: &ExtImageCopyCaptureManagerV1,
        request: ext_image_copy_capture_manager_v1::Request,
        _: &DisplayHandle,
        init: &mut DataInit<'_, State>,
    ) {
        use ext_image_copy_capture_manager_v1::Request;
        let chosen = |source: &ExtImageCaptureSourceV1| source.data::<Source>()?.0;
        match request {
            Request::CreateSession {
                session,
                source,
                options,
            } => {
                let known = match options {
                    WEnum::Value(options) => Some(options),
                    WEnum::Unknown(_) => None,
                };
                let has_cursor = known.is_some_and(|it| it.contains(Options::PaintCursors));
                let layer = Layer::Content { has_cursor };
                state.add_session(session, chosen(&source), layer, init);
                if known.is_none() {
                    manager.post_error(
                        ext_image_copy_capture_manager_v1::Error::InvalidOption,
                        "there is no such option",
                    );
                }
            }
            Request::CreatePointerCursorSession {
                session, source, ..
            } => {
                let object = init.init(session, Listed);
                state.captures.followers.push(Follower {
                    object,
                    target: chosen(&source),
                    has_session: false,
                    told: None,
                });
            }
            _ => {}
        }
    }
}

impl Dispatch2<ExtImageCopyCaptureCursorSessionV1, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        object: &ExtImageCopyCaptureCursorSessionV1,
        request: ext_image_copy_capture_cursor_session_v1::Request,
        _: &DisplayHandle,
        init: &mut DataInit<'_, State>,
    ) {
        use ext_image_copy_capture_cursor_session_v1::Request;
        if let Request::GetCaptureSession { session } = request {
            let mut followers = state.captures.followers.iter_mut();
            let follower = followers.find(|follower| follower.object == *object);
            let target = follower.as_ref().and_then(|follower| follower.target);
            let is_second = follower.is_some_and(|it| std::mem::replace(&mut it.has_session, true));
            state.add_session(session, target, Layer::Cursor, init);
            if is_second {
                object.post_error(
                    ext_image_copy_capture_cursor_session_v1::Error::DuplicateSession,
                    "there is a session for the picture of this cursor already",
                );
            }
        }
    }

    fn destroyed(
        &self,
        state: &mut State,
        _: ClientId,
        object: &ExtImageCopyCaptureCursorSessionV1,
    ) {
        let followers = &mut state.captures.followers;
        followers.retain(|follower| follower.object != *object);
    }
}

impl Dispatch2<ExtImageCopyCaptureSessionV1, State> for OfSession {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        _: &ExtImageCopyCaptureSessionV1,
        request: ext_image_copy_capture_session_v1::Request,
        _: &DisplayHandle,
        init: &mut DataInit<'_, State>,
    ) {
        use ext_image_copy_capture_session_v1::Request;
        if let Request::CreateFrame { frame } = request {
            let object = init.init(frame, Listed);
            state.add_frame(object, self.0);
        }
    }
}

impl Dispatch2<ExtImageCopyCaptureFrameV1, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        object: &ExtImageCopyCaptureFrameV1,
        request: ext_image_copy_capture_frame_v1::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
        use ext_image_copy_capture_frame_v1::{Error, Request};
        if matches!(request, Request::Destroy) {
            return;
        }
        let frames = &mut state.captures.frames;
        let place = frames
            .iter()
            .position(|frame| is_about(frame, object) && matches!(frame.stage, Stage::Offered));
        let Some(place) = place else {
            object.post_error(Error::AlreadyCaptured, "the picture was asked for already");
            return;
        };
        let frame = &mut frames[place];
        let Answer::Session(promise) = &mut frame.answer else {
            return;
        };
        match request {
            Request::AttachBuffer { buffer } => promise.buffer = Some(buffer),
            Request::DamageBuffer {
                x,
                y,
                width,
                height,
            } => {
                if x < 0 || y < 0 || width <= 0 || height <= 0 {
                    object.post_error(Error::InvalidBufferDamage, "there is no such area");
                    return;
                }
                let lacks = std::mem::take(&mut promise.lacks);
                promise.lacks = captures::join(lacks, y..y.saturating_add(height));
            }
            Request::Capture => {
                let Some(buffer) = promise.buffer.take() else {
                    object.post_error(Error::NoBuffer, "the picture has no buffer");
                    return;
                };
                let lacks = std::mem::take(&mut promise.lacks);
                match Memory::new(buffer) {
                    Some(memory) => {
                        frame.stage = Stage::Wanted(Wish {
                            memory,
                            waits: true,
                            lacks: Some(lacks),
                        });
                    }
                    None => frames.remove(place).fail(Failure::Memory),
                }
            }
            _ => {}
        }
    }

    fn destroyed(&self, state: &mut State, _: ClientId, object: &ExtImageCopyCaptureFrameV1) {
        let frames = &mut state.captures.frames;
        frames.retain(|frame| !is_about(frame, object));
    }
}
