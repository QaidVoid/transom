//! Input methods, which turn keys into the text of languages that have more
//! characters than a keyboard has keys.
//!
//! A client tells about the text field that is in use. The input method gets the
//! keys for it and answers with text. It learns nothing about a field for
//! passwords, and gets no keys while there is no other field.

use std::{
    collections::VecDeque,
    fs::File,
    io::{self, Write},
    os::{
        fd::{AsFd, BorrowedFd, OwnedFd},
        unix::fs::FileExt,
    },
    time::Duration,
};

use rustix::fs::{MemfdFlags, memfd_create};
use smithay::{
    input::keyboard::{KeymapFileId, SerializedMods},
    reexports::{
        wayland_protocols::wp::text_input::zv3::server::{
            zwp_text_input_manager_v3::{self, ZwpTextInputManagerV3},
            zwp_text_input_v3::{self, ChangeCause, ContentHint, ContentPurpose, ZwpTextInputV3},
        },
        wayland_protocols_misc::zwp_input_method_v2::server::{
            zwp_input_method_keyboard_grab_v2::{self, ZwpInputMethodKeyboardGrabV2},
            zwp_input_method_manager_v2::{self, ZwpInputMethodManagerV2},
            zwp_input_method_v2::{self, ZwpInputMethodV2},
            zwp_input_popup_surface_v2::{self, ZwpInputPopupSurfaceV2},
        },
        wayland_server::{
            Client, DataInit, DisplayHandle, New, Resource,
            backend::ClientId,
            protocol::{
                wl_keyboard::{KeyState, KeymapFormat},
                wl_surface::WlSurface,
            },
        },
    },
    utils::{Logical, Rectangle, SERIAL_COUNTER},
    wayland::{Dispatch2, GlobalDispatch2, compositor},
};
use tracing::warn;

use crate::{
    compositor::State,
    keyboard::{Voice, XKB_OFFSET, input_time},
    virtual_input::{Doer, Listed, Offer},
};

/// What a surface is that an input method shows next to the text.
const POPUP_ROLE: &str = "zwp_input_popup_surface_v2";

/// The largest distance or length that a client is believed to mean.
const LARGEST: i32 = u16::MAX as i32;

/// How many keys are remembered that the input method may still hand back.
const REMEMBERED: usize = 16;

/// All text fields of clients, and the input method that writes into them.
#[derive(Debug, Default)]
pub(crate) struct Writing {
    fields: Vec<Field>,
    /// The surface with the keyboard. The fields of its client know about it
    /// while there is an input method.
    focus: Option<WlSurface>,
    method: Option<Method>,
}

/// What a client uses to tell about its text fields. It has one of them in use
/// at a time.
#[derive(Debug)]
struct Field {
    object: ZwpTextInputV3,
    commits: u32,
    /// Whether its client was told that it has the focus.
    is_entered: bool,
    /// What the client said since its last commit.
    next: Changes,
    /// The field that is in use.
    content: Option<Content>,
}

#[derive(Debug, Default)]
struct Changes {
    enable: Option<bool>,
    text: Option<Surrounding>,
    cause: Option<ChangeCause>,
    kind: Option<(ContentHint, ContentPurpose)>,
    caret: Option<Rectangle<i32, Logical>>,
}

/// The text around the caret, and the places of the caret and of the other end
/// of the selection in it.
#[derive(Debug)]
struct Surrounding(String, u32, u32);

#[derive(Debug, Default)]
struct Content {
    text: Option<Surrounding>,
    kind: Option<(ContentHint, ContentPurpose)>,
    caret: Option<Rectangle<i32, Logical>>,
}

impl Content {
    /// Whether nobody but the client may learn what is typed.
    fn is_secret(&self) -> bool {
        self.kind.is_some_and(|(hint, purpose)| {
            hint.contains(ContentHint::HiddenText)
                || matches!(purpose, ContentPurpose::Password | ContentPurpose::Pin)
        })
    }
}

#[derive(Debug)]
struct Method {
    object: ZwpInputMethodV2,
    /// How often it was told that the news are complete.
    dones: u32,
    /// The field into which it writes.
    active: Option<ZwpTextInputV3>,
    /// The number of news at which it learned about that field. What it writes
    /// with an older number is meant for another one.
    since: u32,
    /// What it wrote since its last commit.
    next: Edit,
    grab: Option<Grab>,
    /// The codes and the times of the last keys, which it may hand back.
    sent: VecDeque<(u32, u32)>,
    /// Those that were pressed while another surface had the keyboard.
    late: VecDeque<(u32, u32)>,
}

#[derive(Debug, Default)]
struct Edit {
    text: Option<String>,
    preedit: Option<(String, i32, i32)>,
    delete: Option<(u32, u32)>,
}

/// The way in which the input method gets the keys.
#[derive(Debug)]
struct Grab {
    object: ZwpInputMethodKeyboardGrabV2,
    keymap: Option<KeymapFileId>,
    modifiers: Option<SerializedMods>,
    /// The modifiers of the user that it was told about last.
    of_user: Option<SerializedMods>,
    /// The codes of the keys that it believes to be down, and who pressed them.
    down: Vec<(u32, Doer)>,
}

impl Field {
    /// Whether an input method may write into it.
    fn is_open(&self) -> bool {
        let content = self.content.as_ref();
        self.is_entered && content.is_some_and(|content| !content.is_secret())
    }

    /// Takes the text away that is not finished. Some clients show it for longer
    /// than they have the focus if they are not told.
    fn clear(&self) {
        self.object.preedit_string(None, 0, 0);
        self.object.done(self.commits);
    }
}

impl Method {
    fn done(&mut self) {
        self.object.done();
        self.dones = self.dones.wrapping_add(1);
    }

    /// Whether something that it wrote with this number is meant for the field
    /// that is in use.
    fn is_present(&self, number: u32) -> bool {
        let age = self.dones.wrapping_sub(number);
        self.active.is_some() && age <= self.dones.wrapping_sub(self.since)
    }

    fn tell(&mut self, content: &Content, cause: Option<ChangeCause>) {
        if let Some(Surrounding(text, cursor, anchor)) = &content.text {
            self.object.surrounding_text(text.clone(), *cursor, *anchor);
            let cause = cause.unwrap_or(ChangeCause::InputMethod);
            self.object.text_change_cause(cause);
        }
        if let Some((hint, purpose)) = content.kind {
            self.object.content_type(hint, purpose);
        }
        self.done();
    }
}

impl Grab {
    /// Tells what the keys mean, if the input method does not know that yet.
    fn tell(&mut self, voice: &Voice) {
        if self.keymap != Some(voice.keymap.id()) {
            let mut result = Ok(());
            let read = voice.keymap.with_fd(true, |file, size| {
                let size = u32::try_from(size).unwrap_or(u32::MAX);
                result = copy(file, size).map(|copy| {
                    self.object.keymap(KeymapFormat::XkbV1, copy.as_fd(), size);
                });
            });
            if let Err(error) = read.and(result) {
                warn!(%error, "the input method could not get a keymap");
            }
            self.keymap = Some(voice.keymap.id());
            self.modifiers = None;
        }
        let modifiers = voice.modifiers.serialized;
        if self.modifiers != Some(modifiers) {
            self.object.modifiers(
                SERIAL_COUNTER.next_serial().into(),
                modifiers.depressed,
                modifiers.latched,
                modifiers.locked,
                modifiers.layout_effective,
            );
            self.modifiers = Some(modifiers);
        }
    }

    fn send(&self, code: u32, state: KeyState, now: Duration) {
        let serial = SERIAL_COUNTER.next_serial().into();
        let time = input_time(now).millis();
        self.object.key(serial, time, code - XKB_OFFSET, state);
    }

    fn lift(&mut self, code: u32, is_it: impl Fn(&Doer) -> bool) -> bool {
        let mut down = self.down.iter();
        let index = down.position(|(it, doer)| *it == code && is_it(doer));
        index.map(|index| self.down.swap_remove(index)).is_some()
    }
}

/// Copies a keymap into memory of its own. The original cannot be changed, and
/// not every system lets a client share the memory of such a file.
fn copy(file: BorrowedFd<'_>, size: u32) -> io::Result<OwnedFd> {
    let mut text = vec![0; usize::try_from(size).unwrap_or_default()];
    File::from(file.try_clone_to_owned()?).read_exact_at(&mut text, 0)?;
    let mut copy = File::from(memfd_create("transom-keymap", MemfdFlags::CLOEXEC)?);
    copy.write_all(&text)?;
    Ok(copy.into())
}

/// Whether a text can be split at a place that a client gave.
fn is_place(text: &str, place: i32) -> bool {
    usize::try_from(place).is_ok_and(|place| text.is_char_boundary(place))
}

/// Lets clients tell about their text fields, and a program write into them.
pub(crate) fn offer(display: &DisplayHandle) {
    display.create_global::<State, ZwpTextInputManagerV3, _>(1, Offer);
    display.create_global::<State, ZwpInputMethodManagerV2, _>(1, Offer);
}

impl Writing {
    fn field(&mut self, object: &ZwpTextInputV3) -> Option<&mut Field> {
        self.fields.iter_mut().find(|field| field.object == *object)
    }

    /// The input method, if this object is it. A second one is refused, and
    /// nothing that it does counts.
    fn method(&mut self, object: &ZwpInputMethodV2) -> Option<&mut Method> {
        self.method.as_mut().filter(|it| it.object == *object)
    }

    fn grab(&mut self) -> Option<&mut Grab> {
        self.method.as_mut()?.grab.as_mut()
    }

    /// Whether the input method gets the keys that are pressed now.
    pub(crate) fn takes_keys(&self) -> bool {
        let method = self.method.as_ref();
        method.is_some_and(|method| method.active.is_some() && method.grab.is_some())
    }

    /// Whether something belongs to the client that is the input method.
    pub(crate) fn is_from_method(&self, object: &impl Resource) -> bool {
        let method = self.method.as_ref();
        method.is_some_and(|method| method.object.id().same_client_as(&object.id()))
    }

    /// Whether the input method hands a key back that was meant for a surface
    /// which has the keyboard no more.
    pub(crate) fn is_late(&self, code: u32, time: u32) -> bool {
        let method = self.method.as_ref();
        method.is_some_and(|method| method.late.contains(&(code, time)))
    }

    /// Tells the input method how held keys repeat.
    pub(crate) fn set_repeat(&mut self, delay: i32, rate: i32) {
        if let Some(grab) = self.grab() {
            grab.object.repeat_info(rate, delay);
        }
    }

    /// Tells the fields of the client with the keyboard that they have it.
    fn enter(&mut self) {
        let Some(focus) = self.focus.as_ref().filter(|_| self.method.is_some()) else {
            return;
        };
        for field in &mut self.fields {
            if !field.is_entered && field.object.id().same_client_as(&focus.id()) {
                field.object.enter(focus);
                field.is_entered = true;
            }
        }
    }

    fn leave(&mut self) {
        let focus = self.focus.as_ref().filter(|focus| focus.is_alive());
        let active = self.method.as_ref().and_then(|it| it.active.as_ref());
        for field in self.fields.iter_mut().filter(|field| field.is_entered) {
            if active == Some(&field.object) {
                field.clear();
            }
            if let Some(focus) = focus {
                field.object.leave(focus);
            }
            field.is_entered = false;
            field.content = None;
            field.next = Changes::default();
        }
    }
}

impl State {
    /// Follows the keyboard to another surface. A text that is not finished ends
    /// with that.
    pub(crate) fn follow_writing(&mut self) {
        let focus = self.keyboard.handle.current_focus();
        let focus = focus.filter(|_| self.lock.is_open());
        if self.writing.focus == focus {
            return;
        }
        self.writing.leave();
        self.writing.focus = focus;
        self.follow_field(false, None);
        if let Some(Method { sent, late, .. }) = &mut self.writing.method {
            late.append(sent);
            late.drain(..late.len().saturating_sub(REMEMBERED));
        }
        self.writing.enter();
    }

    /// Gives a key to the input method, if that is the one to get it. The voices
    /// are those before and after the key.
    pub(crate) fn compose(
        &mut self,
        doer: &Doer,
        code: u32,
        is_pressed: bool,
        [before, after]: [&Voice; 2],
        now: Duration,
    ) -> bool {
        let takes_keys = self.writing.takes_keys();
        let Some(grab) = self.writing.grab() else {
            return false;
        };
        if is_pressed {
            if !takes_keys {
                return false;
            }
            if grab.lift(code, |_| true) {
                grab.send(code, KeyState::Released, now);
            }
            grab.tell(before);
            grab.send(code, KeyState::Pressed, now);
            grab.down.push((code, doer.clone()));
            if let Some(Method { sent, .. }) = &mut self.writing.method {
                sent.push_back((code, input_time(now).millis()));
                sent.drain(..sent.len().saturating_sub(REMEMBERED));
            }
            self.presses.tick();
        } else {
            if !grab.lift(code, |it| it == doer) {
                return false;
            }
            grab.send(code, KeyState::Released, now);
        }
        if let Some(grab) = self.writing.grab() {
            grab.tell(after);
            if *doer == Doer::User {
                grab.of_user = Some(after.modifiers.serialized);
            }
        }
        true
    }

    /// Tells the input method about modifiers, if it is the one to know them.
    pub(crate) fn tell_method(&mut self, doer: &Doer, voice: &Voice) -> bool {
        if !self.writing.takes_keys() {
            return false;
        }
        if let Some(grab) = self.writing.grab() {
            let modifiers = Some(voice.modifiers.serialized);
            if *doer != Doer::User {
                grab.tell(voice);
            } else if grab.of_user != modifiers {
                grab.tell(voice);
                grab.of_user = modifiers;
            }
        }
        true
    }

    /// Lets go of every key between the user, the input method and the window,
    /// because the input method gets no more of them.
    fn end_composing(&mut self) {
        let now = self.windows.now();
        if let Some(grab) = self.writing.grab() {
            for (code, _) in std::mem::take(&mut grab.down) {
                grab.send(code, KeyState::Released, now);
            }
        }
        let handed_back = self.keyboard.keys_of(|doer| {
            let Doer::Keyboard(keyboard) = doer else {
                return false;
            };
            self.writing.is_from_method(keyboard)
        });
        for code in handed_back {
            self.free_key(code, now);
        }
        self.hear_user();
    }

    fn commit_field(&mut self, object: &ZwpTextInputV3) {
        let fields = &self.writing.fields;
        let mut others = fields.iter().filter(|field| field.object != *object);
        let is_other_used = others.any(|field| field.is_entered && field.content.is_some());
        let Some(field) = self.writing.field(object) else {
            return;
        };
        field.commits = field.commits.wrapping_add(1);
        let next = std::mem::take(&mut field.next);
        if !field.is_entered {
            return;
        }
        match next.enable {
            Some(true) if is_other_used => return,
            Some(true) => field.content = Some(Content::default()),
            Some(false) => field.content = None,
            None => {}
        }
        if let Some(content) = &mut field.content {
            content.text = next.text.or(content.text.take());
            content.kind = next.kind.or(content.kind);
            content.caret = next.caret.or(content.caret);
            self.follow_field(next.enable == Some(true), next.cause);
        } else if next.enable.is_some() {
            self.follow_field(false, None);
        }
    }

    /// Tells the input method about the field in use, or that there is none for
    /// it. `is_new` says that the client began to use it, even if it is the same
    /// one as before.
    fn follow_field(&mut self, is_new: bool, cause: Option<ChangeCause>) {
        let Writing {
            fields,
            focus,
            method,
        } = &mut self.writing;
        let Some(method) = method else {
            return;
        };
        let field = fields.iter().find(|field| field.is_open());
        let is_same = field.map(|field| &field.object) == method.active.as_ref();
        let caret = field.and_then(|field| {
            let caret = field.content.as_ref().and_then(|content| content.caret);
            Some((focus.clone()?, caret))
        });
        let is_over = method.active.is_some() && field.is_none();
        if is_new || !is_same {
            let mut fields = fields.iter();
            let old = fields.find(|field| Some(&field.object) == method.active.as_ref());
            if let Some(old) = old.filter(|old| is_over && old.content.is_some()) {
                old.clear();
            }
            method.next = Edit::default();
            method.active = field.map(|field| field.object.clone());
            if field.is_some() {
                method.object.activate();
                method.since = method.dones.wrapping_add(1);
            }
        }
        if is_over {
            method.object.deactivate();
            method.done();
        } else if let Some(content) = field.and_then(|field| field.content.as_ref()) {
            method.tell(content, cause);
        }
        self.set_caret(caret);
        if is_over {
            self.end_composing();
        }
    }

    /// Gives the client what the input method wrote, unless that was meant for
    /// another field.
    fn write(&mut self, object: &ZwpInputMethodV2, number: u32) {
        let Some(method) = self.writing.method(object) else {
            return;
        };
        let edit = std::mem::take(&mut method.next);
        if !method.is_present(number) {
            return;
        }
        let active = method.active.clone();
        let mut fields = self.writing.fields.iter();
        let Some(field) = fields.find(|field| Some(&field.object) == active.as_ref()) else {
            return;
        };
        if let Some((text, start, end)) = edit.preedit {
            field.object.preedit_string(Some(text), start, end);
        }
        if let Some((before, after)) = edit.delete {
            field.object.delete_surrounding_text(before, after);
        }
        if let Some(text) = edit.text {
            field.object.commit_string(Some(text));
        }
        field.object.done(field.commits);
    }

    fn add_method(&mut self, object: ZwpInputMethodV2) {
        if self.writing.method.is_some() {
            object.unavailable();
            return;
        }
        self.writing.method = Some(Method {
            object,
            dones: 0,
            active: None,
            since: 0,
            next: Edit::default(),
            grab: None,
            sent: VecDeque::new(),
            late: VecDeque::new(),
        });
        self.writing.enter();
    }

    fn remove_method(&mut self, object: &ZwpInputMethodV2) {
        if self.writing.method(object).is_none() {
            return;
        }
        self.writing.leave();
        self.set_caret(None);
        self.end_composing();
        self.writing.method = None;
    }

    fn add_grab(&mut self, method: &ZwpInputMethodV2, object: ZwpInputMethodKeyboardGrabV2) {
        if self.writing.method(method).is_none() {
            return;
        }
        self.end_composing();
        let (rate, delay) = self.keyboard.handle.repeat_info();
        object.repeat_info(rate, delay);
        let mut grab = Grab {
            object,
            keymap: None,
            modifiers: None,
            of_user: None,
            down: Vec::new(),
        };
        let voice = self.keyboard.voice();
        grab.tell(&voice);
        grab.of_user = Some(voice.modifiers.serialized);
        if let Some(method) = &mut self.writing.method {
            method.grab = Some(grab);
        }
    }

    fn remove_grab(&mut self, object: &ZwpInputMethodKeyboardGrabV2) {
        let grab = self.writing.grab();
        if grab.is_some_and(|grab| grab.object == *object) {
            if let Some(method) = &mut self.writing.method {
                method.grab = None;
            }
            self.end_composing();
        }
    }
}

impl GlobalDispatch2<ZwpTextInputManagerV3, State> for Offer {
    fn bind(
        &self,
        _: &mut State,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwpTextInputManagerV3>,
        init: &mut DataInit<'_, State>,
    ) {
        init.init(resource, Listed);
    }
}

impl Dispatch2<ZwpTextInputManagerV3, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        _: &ZwpTextInputManagerV3,
        request: zwp_text_input_manager_v3::Request,
        _: &DisplayHandle,
        init: &mut DataInit<'_, State>,
    ) {
        if let zwp_text_input_manager_v3::Request::GetTextInput { id, .. } = request {
            state.writing.fields.push(Field {
                object: init.init(id, Listed),
                commits: 0,
                is_entered: false,
                next: Changes::default(),
                content: None,
            });
            state.writing.enter();
        }
    }
}

impl Dispatch2<ZwpTextInputV3, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        object: &ZwpTextInputV3,
        request: zwp_text_input_v3::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
        use zwp_text_input_v3::Request;
        let Some(Field { next, .. }) = state.writing.field(object) else {
            return;
        };
        match request {
            Request::Enable => {
                *next = Changes {
                    enable: Some(true),
                    ..Changes::default()
                };
            }
            Request::Disable => next.enable = Some(false),
            Request::SetSurroundingText {
                text,
                cursor,
                anchor,
            } => {
                let places = u32::try_from(cursor).ok().zip(u32::try_from(anchor).ok());
                let is_valid = is_place(&text, cursor) && is_place(&text, anchor);
                next.text = places
                    .filter(|_| is_valid)
                    .map(|(cursor, anchor)| Surrounding(text, cursor, anchor));
            }
            Request::SetTextChangeCause { cause } => {
                next.cause = Some(cause.into_result().unwrap_or(ChangeCause::Other));
            }
            Request::SetContentType { hint, purpose } => {
                let hint = ContentHint::from_bits_truncate(hint.into());
                let purpose = purpose.into_result().unwrap_or(ContentPurpose::Normal);
                next.kind = Some((hint, purpose));
            }
            Request::SetCursorRectangle {
                x,
                y,
                width,
                height,
            } => {
                let place = |place: i32| place.clamp(-LARGEST, LARGEST);
                let length = |length: i32| length.clamp(0, LARGEST);
                next.caret = Some(Rectangle::new(
                    (place(x), place(y)).into(),
                    (length(width), length(height)).into(),
                ));
            }
            Request::Commit => state.commit_field(object),
            _ => {}
        }
    }

    fn destroyed(&self, state: &mut State, _: ClientId, object: &ZwpTextInputV3) {
        let fields = &mut state.writing.fields;
        fields.retain(|field| field.object != *object);
        state.follow_field(false, None);
    }
}

impl GlobalDispatch2<ZwpInputMethodManagerV2, State> for Offer {
    fn bind(
        &self,
        _: &mut State,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwpInputMethodManagerV2>,
        init: &mut DataInit<'_, State>,
    ) {
        init.init(resource, Listed);
    }
}

impl Dispatch2<ZwpInputMethodManagerV2, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        _: &ZwpInputMethodManagerV2,
        request: zwp_input_method_manager_v2::Request,
        _: &DisplayHandle,
        init: &mut DataInit<'_, State>,
    ) {
        if let zwp_input_method_manager_v2::Request::GetInputMethod { input_method, .. } = request {
            state.add_method(init.init(input_method, Listed));
        }
    }
}

impl Dispatch2<ZwpInputMethodV2, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        object: &ZwpInputMethodV2,
        request: zwp_input_method_v2::Request,
        _: &DisplayHandle,
        init: &mut DataInit<'_, State>,
    ) {
        use zwp_input_method_v2::Request;
        match request {
            Request::GrabKeyboard { keyboard } => {
                let grab = init.init(keyboard, Listed);
                state.add_grab(object, grab);
                return;
            }
            Request::GetInputPopupSurface { id, surface } => {
                let role = init.init(id, Listed);
                if compositor::give_role(&surface, POPUP_ROLE).is_err() {
                    object.post_error(0u32, "the surface is something else already");
                } else if state.writing.method(object).is_some() {
                    state.add_suggestions(role, surface);
                }
                return;
            }
            Request::Commit { serial } => {
                state.write(object, serial);
                return;
            }
            _ => {}
        }
        let Some(Method { next, .. }) = state.writing.method(object) else {
            return;
        };
        match request {
            Request::CommitString { text } => next.text = Some(text),
            Request::SetPreeditString {
                text,
                cursor_begin,
                cursor_end,
            } => {
                let is_valid = is_place(&text, cursor_begin) && is_place(&text, cursor_end);
                let (start, end) = match is_valid {
                    true => (cursor_begin, cursor_end),
                    false => (-1, -1),
                };
                next.preedit = Some((text, start, end));
            }
            Request::DeleteSurroundingText {
                before_length,
                after_length,
            } => next.delete = Some((before_length, after_length)),
            _ => {}
        }
    }

    fn destroyed(&self, state: &mut State, _: ClientId, object: &ZwpInputMethodV2) {
        state.remove_method(object);
    }
}

impl Dispatch2<ZwpInputMethodKeyboardGrabV2, State> for Listed {
    fn request(
        &self,
        _: &mut State,
        _: &Client,
        _: &ZwpInputMethodKeyboardGrabV2,
        _: zwp_input_method_keyboard_grab_v2::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, state: &mut State, _: ClientId, object: &ZwpInputMethodKeyboardGrabV2) {
        state.remove_grab(object);
    }
}

impl Dispatch2<ZwpInputPopupSurfaceV2, State> for Listed {
    fn request(
        &self,
        _: &mut State,
        _: &Client,
        _: &ZwpInputPopupSurfaceV2,
        _: zwp_input_popup_surface_v2::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
    }

    fn destroyed(&self, state: &mut State, _: ClientId, object: &ZwpInputPopupSurfaceV2) {
        state.remove_suggestions(object);
    }
}
