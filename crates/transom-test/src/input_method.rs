use std::{fs::File, os::unix::fs::FileExt};

use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum, delegate_noop,
    protocol::{wl_keyboard::KeyState, wl_registry::WlRegistry, wl_surface::WlSurface},
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{self, ContentHint, ContentPurpose, ZwpTextInputV3},
};
use wayland_protocols_misc::zwp_input_method_v2::client::{
    zwp_input_method_keyboard_grab_v2::{self, ZwpInputMethodKeyboardGrabV2},
    zwp_input_method_manager_v2::ZwpInputMethodManagerV2,
    zwp_input_method_v2::{self, ZwpInputMethodV2},
    zwp_input_popup_surface_v2::{self, ZwpInputPopupSurfaceV2},
};

use crate::{Client, KeyModifiers, client::State};

/// The place of something and its size.
type Area = ((i32, i32), (i32, i32));

/// What a client says about the text field that is in use.
#[derive(Debug, Clone, Copy, Default)]
pub struct Field<'a> {
    /// The text around the caret, and the place of the caret in it.
    pub text: Option<(&'a str, i32)>,
    /// What the text is.
    pub purpose: Option<ContentPurpose>,
    /// More about the text.
    pub hint: Option<ContentHint>,
    /// Where the caret is on the surface.
    pub caret: Option<Area>,
}

/// Something that an input method learned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MethodEvent {
    /// A text field is in use now.
    Activated,
    /// No text field is in use any more.
    Deactivated,
    /// The text around the caret and the place of the caret.
    Text(String, u32),
    /// What the text is.
    Purpose(ContentPurpose),
    /// A key with this code of the kernel went down, at this time.
    Pressed(u32, u32),
    /// A key with this code of the kernel went up.
    Released(u32),
}

/// What a client writes into a text field and what an input method learns.
#[derive(Debug, Default)]
pub(crate) struct Texts {
    fields_manager: Option<ZwpTextInputManagerV3>,
    method_manager: Option<ZwpInputMethodManagerV2>,
    field: FieldState,
    method: MethodState,
}

/// The text field of a client, which applies what it is told as the protocol
/// wants it.
#[derive(Debug, Default)]
struct FieldState {
    object: Option<ZwpTextInputV3>,
    has_focus: bool,
    commits: u32,
    written: String,
    preedit: String,
    next_text: Option<String>,
    next_preedit: Option<String>,
    next_delete: (u32, u32),
}

#[derive(Debug, Default)]
struct MethodState {
    object: Option<ZwpInputMethodV2>,
    grab: Option<ZwpInputMethodKeyboardGrabV2>,
    popup: Option<(ZwpInputPopupSurfaceV2, WlSurface)>,
    is_refused: bool,
    dones: u32,
    events: Vec<MethodEvent>,
    keymap: String,
    modifiers: KeyModifiers,
    repeat: Option<(i32, i32)>,
    caret: Option<Area>,
}

impl Texts {
    pub(crate) fn bind(
        &mut self,
        registry: &WlRegistry,
        (name, interface): (u32, &str),
        handle: &QueueHandle<State>,
    ) {
        if interface == ZwpTextInputManagerV3::interface().name {
            self.fields_manager = Some(registry.bind(name, 1, handle, ()));
        } else if interface == ZwpInputMethodManagerV2::interface().name {
            self.method_manager = Some(registry.bind(name, 1, handle, ()));
        }
    }

    /// The surface next to the text.
    pub(crate) fn suggestions(&self) -> Option<&WlSurface> {
        self.method.popup.as_ref().map(|(_, surface)| surface)
    }

    fn field(&self) -> &ZwpTextInputV3 {
        self.field.object.as_ref().expect("the client has fields")
    }

    fn method(&self) -> &ZwpInputMethodV2 {
        self.method.object.as_ref().expect("it is an input method")
    }
}

impl Client {
    fn texts(&mut self) -> &mut Texts {
        &mut self.state_mut().texts
    }

    /// Prepares the client to tell about its text fields.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn add_fields(&mut self) {
        let (handle, seat) = (self.handle(), self.seat().clone());
        let texts = self.texts();
        let manager = texts.fields_manager.as_ref();
        let manager = manager.expect("the compositor offers text fields");
        texts.field = FieldState {
            object: Some(manager.get_text_input(&seat, &handle, ())),
            ..FieldState::default()
        };
    }

    /// Forgets the text fields of the client.
    pub fn remove_fields(&mut self) {
        self.texts().field().destroy();
        self.texts().field = FieldState::default();
    }

    /// Tells that a text field is in use now.
    pub fn use_field(&mut self, field: Field<'_>) {
        self.texts().field().enable();
        self.change_field(field);
    }

    /// Tells something new about the text field in use.
    pub fn change_field(&mut self, field: Field<'_>) {
        let texts = self.texts();
        let object = texts.field();
        if let Some((text, cursor)) = field.text {
            object.set_surrounding_text(text.to_owned(), cursor, cursor);
        }
        if field.purpose.is_some() || field.hint.is_some() {
            let hint = field.hint.unwrap_or(ContentHint::None);
            object.set_content_type(hint, field.purpose.unwrap_or(ContentPurpose::Normal));
        }
        if let Some(((x, y), (width, height))) = field.caret {
            object.set_cursor_rectangle(x, y, width, height);
        }
        object.commit();
        texts.field.commits += 1;
    }

    /// Tells that no text field is in use.
    pub fn leave_field(&mut self) {
        let texts = self.texts();
        texts.field().disable();
        texts.field().commit();
        texts.field.commits += 1;
    }

    /// Whether the client may tell about its text fields.
    pub fn has_field_focus(&mut self) -> bool {
        self.texts().field.has_focus
    }

    /// The text that an input method wrote so far, and what it has not finished.
    pub fn written(&mut self) -> (&str, &str) {
        let field = &self.texts().field;
        (&field.written, &field.preedit)
    }

    /// Becomes the input method.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn become_method(&mut self) {
        let (handle, seat) = (self.handle(), self.seat().clone());
        let texts = self.texts();
        let manager = texts.method_manager.as_ref();
        let manager = manager.expect("the compositor offers input methods");
        texts.method = MethodState {
            object: Some(manager.get_input_method(&seat, &handle, ())),
            ..MethodState::default()
        };
    }

    /// Whether there was an input method already.
    pub fn is_method_refused(&mut self) -> bool {
        self.texts().method.is_refused
    }

    /// Stops being the input method.
    pub fn end_method(&mut self) {
        self.release_keys();
        self.texts().method().destroy();
        self.texts().method = MethodState::default();
    }

    /// Asks for the keys.
    pub fn grab_keys(&mut self) {
        let handle = self.handle();
        let grab = self.texts().method().grab_keyboard(&handle, ());
        self.texts().method.grab = Some(grab);
    }

    /// Wants the keys no more.
    pub fn release_keys(&mut self) {
        if let Some(grab) = self.texts().method.grab.take() {
            grab.release();
        }
    }

    /// Writes into the text field in use: what is not finished yet and what is.
    /// `age` is how many of the last news the input method has not seen.
    pub fn write(&mut self, preedit: &str, text: Option<&str>, age: u32) {
        let texts = self.texts();
        let method = texts.method();
        if !preedit.is_empty() {
            let end = i32::try_from(preedit.len()).expect("the text is short");
            method.set_preedit_string(preedit.to_owned(), end, end);
        }
        if let Some(text) = text {
            method.commit_string(text.to_owned());
        }
        method.commit(texts.method.dones - age);
    }

    /// Takes this many bytes before the caret away.
    pub fn erase(&mut self, bytes: u32) {
        let texts = self.texts();
        texts.method().delete_surrounding_text(bytes, 0);
        texts.method().commit(texts.method.dones);
    }

    /// Shows a square of one color next to the text.
    pub fn suggest(&mut self, side: i32, color: [u8; 3]) {
        let handle = self.handle();
        let surface = self.create_surface();
        let method = self.texts().method();
        let role = method.get_input_popup_surface(&surface, &handle, ());
        self.fill(&surface, side, color, (0, 0));
        self.texts().method.popup = Some((role, surface));
    }

    /// Takes the surface next to the text away, but not what it is for.
    ///
    /// # Panics
    ///
    /// Panics when there is nothing.
    pub fn drop_suggestions(&mut self) {
        let popup = self.texts().method.popup.as_ref();
        popup.expect("there is something").1.destroy();
    }

    /// Takes away what lies next to the text.
    ///
    /// # Panics
    ///
    /// Panics when there is nothing.
    pub fn end_suggestions(&mut self) {
        let popup = self.texts().method.popup.take();
        let (role, surface) = popup.expect("there is something");
        role.destroy();
        surface.destroy();
    }

    /// Where the caret is on the surface that lies next to it.
    pub fn suggestion_caret(&mut self) -> Option<Area> {
        self.texts().method.caret
    }

    /// What the input method learned since the last call.
    pub fn take_method_events(&mut self) -> Vec<MethodEvent> {
        std::mem::take(&mut self.texts().method.events)
    }

    /// The keymap that the input method knows, and the modifiers.
    pub fn method_keyboard(&mut self) -> (&str, KeyModifiers) {
        let method = &self.texts().method;
        (&method.keymap, method.modifiers)
    }

    /// How often a second a held key should repeat for the input method, and
    /// after how many milliseconds.
    pub fn method_repeat(&mut self) -> Option<(i32, i32)> {
        self.texts().method.repeat
    }
}

impl Dispatch<ZwpTextInputV3, ()> for State {
    fn event(
        state: &mut Self,
        object: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_text_input_v3::Event;
        let field = &mut state.texts.field;
        if field.object.as_ref() != Some(object) {
            return;
        }
        match event {
            Event::Enter { .. } => {
                assert!(!field.has_focus, "the fields have the focus already");
                field.has_focus = true;
            }
            Event::Leave { .. } => {
                assert!(field.has_focus, "the fields do not have the focus");
                field.has_focus = false;
            }
            Event::PreeditString { text, .. } => {
                field.next_preedit = Some(text.unwrap_or_default());
            }
            Event::CommitString { text } => field.next_text = text,
            Event::DeleteSurroundingText {
                before_length,
                after_length,
            } => field.next_delete = (before_length, after_length),
            Event::Done { serial } => {
                assert!(serial <= field.commits, "nothing was said so often");
                let (before, _) = std::mem::take(&mut field.next_delete);
                let before = usize::try_from(before).expect("the text is short");
                let rest = field.written.len().saturating_sub(before);
                field.written.truncate(rest);
                field
                    .written
                    .push_str(&field.next_text.take().unwrap_or_default());
                field.preedit = field.next_preedit.take().unwrap_or_default();
            }
            _ => {}
        }
    }
}

impl Dispatch<ZwpInputMethodV2, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwpInputMethodV2,
        event: zwp_input_method_v2::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_input_method_v2::Event;
        let method = &mut state.texts.method;
        let event = match event {
            Event::Activate => MethodEvent::Activated,
            Event::Deactivate => MethodEvent::Deactivated,
            Event::SurroundingText { text, cursor, .. } => MethodEvent::Text(text, cursor),
            Event::ContentType {
                purpose: WEnum::Value(purpose),
                ..
            } => MethodEvent::Purpose(purpose),
            Event::Done => {
                method.dones += 1;
                return;
            }
            Event::Unavailable => {
                method.is_refused = true;
                return;
            }
            _ => return,
        };
        method.events.push(event);
    }
}

impl Dispatch<ZwpInputMethodKeyboardGrabV2, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwpInputMethodKeyboardGrabV2,
        event: zwp_input_method_keyboard_grab_v2::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_input_method_keyboard_grab_v2::Event;
        let method = &mut state.texts.method;
        match event {
            Event::Keymap { fd, size, .. } => {
                let mut text = vec![0; usize::try_from(size).expect("a keymap is small")];
                let read = File::from(fd).read_exact_at(&mut text, 0);
                read.expect("the keymap can be read");
                assert_eq!(text.pop(), Some(0), "a keymap ends with a zero");
                method.keymap = String::from_utf8(text).expect("a keymap is text");
                method.modifiers = KeyModifiers::default();
            }
            Event::Key {
                time, key, state, ..
            } => {
                assert!(!method.keymap.is_empty(), "the keymap comes first");
                assert!(method.repeat.is_some(), "the pace comes first");
                let event = match state {
                    WEnum::Value(KeyState::Pressed) => MethodEvent::Pressed(key, time),
                    _ => MethodEvent::Released(key),
                };
                method.events.push(event);
            }
            Event::Modifiers {
                mods_depressed,
                mods_locked,
                group,
                ..
            } => {
                method.modifiers = KeyModifiers {
                    held: mods_depressed,
                    locked: mods_locked,
                    layout: group,
                };
            }
            Event::RepeatInfo { rate, delay } => method.repeat = Some((rate, delay)),
            _ => {}
        }
    }
}

impl Dispatch<ZwpInputPopupSurfaceV2, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwpInputPopupSurfaceV2,
        event: zwp_input_popup_surface_v2::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_input_popup_surface_v2::Event::TextInputRectangle {
            x,
            y,
            width,
            height,
        } = event
        {
            let caret = Some(((x, y), (width, height)));
            let known = std::mem::replace(&mut state.texts.method.caret, caret);
            assert_ne!(known, caret, "it knows this place already");
        }
    }
}

delegate_noop!(State: ZwpTextInputManagerV3);
delegate_noop!(State: ZwpInputMethodManagerV2);
