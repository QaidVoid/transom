//! Keyboards and pointers that programs move instead of the user, for remote
//! control, on-screen keyboards and input methods.

use std::{
    fmt,
    fs::File,
    os::{fd::OwnedFd, unix::fs::FileExt},
};

use smithay::{
    backend::input::{
        AbsolutePositionEvent, ButtonState, Event, InputEvent, PointerButtonEvent,
        PointerMotionEvent,
    },
    input::keyboard::{KeymapFile, ModifiersState, SerializedMods, xkb},
    reexports::{
        wayland_protocols_misc::zwp_virtual_keyboard_v1::server::{
            zwp_virtual_keyboard_manager_v1::{self, ZwpVirtualKeyboardManagerV1},
            zwp_virtual_keyboard_v1::{self, ZwpVirtualKeyboardV1},
        },
        wayland_server::{
            Client, DataInit, DisplayHandle, New, Resource, backend::ClientId,
            protocol::wl_keyboard::KeymapFormat,
        },
    },
    utils::{Logical, Point, Rectangle},
    wayland::{
        Dispatch2, GlobalDispatch2,
        virtual_pointer::{
            VirtualPointerBackend, VirtualPointerDevice, VirtualPointerHandler,
            VirtualPointerManagerState,
        },
    },
};
use tracing::debug;
use transom_config::Answer;

use crate::{
    compositor::State,
    keyboard::{Voice, XKB_OFFSET, modifiers},
    pointer::Scroll,
    render, ui,
};

/// The largest keymap in bytes that a program may send.
const LARGEST_KEYMAP: usize = 1 << 20;

/// The largest code of a key.
const LARGEST_CODE: u32 = u16::MAX as u32;

/// Who pressed or moved something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Doer {
    User,
    /// A program, through this keyboard.
    Keyboard(ZwpVirtualKeyboardV1),
    /// A program, through this pointer.
    Pointer(VirtualPointerDevice),
}

/// All keyboards that programs have.
#[derive(Debug, Default)]
pub(crate) struct VirtualKeyboards {
    list: Vec<VirtualKeyboard>,
    /// The number of the last one.
    last: u16,
}

impl VirtualKeyboards {
    fn find(&mut self, object: &ZwpVirtualKeyboardV1) -> Option<&mut VirtualKeyboard> {
        let mut list = self.list.iter_mut();
        list.find(|keyboard| keyboard.object == *object)
    }
}

/// The keyboard of a program. It has a keymap and modifiers of its own.
#[derive(Debug)]
struct VirtualKeyboard {
    object: ZwpVirtualKeyboardV1,
    /// Tells its keys apart from those of other keyboards, because they can have
    /// the same codes.
    number: u16,
    keymap: Option<Keymap>,
    modifiers: ModifiersState,
    /// Whether the program says itself which modifiers are held. Then they do
    /// not follow from its keys.
    has_modifiers: bool,
    /// The codes of the keys that are down.
    pressed: Vec<u32>,
}

struct Keymap {
    file: KeymapFile,
    state: xkb::State,
}

impl fmt::Debug for Keymap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { file, .. } = self;
        f.debug_tuple("Keymap").field(&file.id()).finish()
    }
}

impl VirtualKeyboard {
    fn held(&self, code: u32) -> u32 {
        u32::from(self.number) << 16 | code
    }

    fn voice(&self) -> Option<Voice> {
        Some(Voice {
            keymap: self.keymap.as_ref()?.file.clone(),
            modifiers: self.modifiers,
        })
    }
}

/// Offers something to clients that needs no data.
#[derive(Debug)]
pub(crate) struct Offer;

/// Marks an object about which everything else is in the [`State`].
#[derive(Debug)]
pub(crate) struct Listed;

/// Reads a keymap that a client sent. Nothing maps the memory of the client,
/// which could become smaller at any time.
fn read_keymap(file: OwnedFd, size: u32) -> Option<xkb::Keymap> {
    let size = usize::try_from(size).ok();
    let size = size.filter(|size| (1..=LARGEST_KEYMAP).contains(size))?;
    let mut text = vec![0; size];
    File::from(file).read_exact_at(&mut text, 0).ok()?;
    let end = text.iter().position(|byte| *byte == 0);
    text.truncate(end.unwrap_or(size));
    let context = xkb::Context::new(xkb::CONTEXT_NO_ENVIRONMENT_NAMES);
    xkb::Keymap::new_from_string(
        &context,
        String::from_utf8(text).ok()?,
        xkb::KEYMAP_FORMAT_TEXT_V1,
        xkb::KEYMAP_COMPILE_NO_FLAGS,
    )
}

/// Lets programs have keyboards and pointers.
pub(crate) fn offer(display: &DisplayHandle) {
    display.create_global::<State, ZwpVirtualKeyboardManagerV1, _>(1, Offer);
    VirtualPointerManagerState::new::<State, _>(display, |_| true);
}

impl State {
    fn add_virtual_keyboard(&mut self, object: ZwpVirtualKeyboardV1) {
        let keyboards = &mut self.virtual_keyboards;
        keyboards.last = keyboards.last.checked_add(1).unwrap_or(1);
        keyboards.list.push(VirtualKeyboard {
            object,
            number: keyboards.last,
            keymap: None,
            modifiers: ModifiersState::default(),
            has_modifiers: false,
            pressed: Vec::new(),
        });
    }

    fn use_keymap(&mut self, object: &ZwpVirtualKeyboardV1, keymap: &xkb::Keymap) {
        self.release_virtual_keys(object);
        if let Some(keyboard) = self.virtual_keyboards.find(object) {
            keyboard.modifiers = ModifiersState::default();
            keyboard.keymap = Some(Keymap {
                file: KeymapFile::new(keymap),
                state: xkb::State::new(keymap),
            });
        }
    }

    /// Handles a key of a program. `key` has the code of the kernel.
    fn virtual_key(
        &mut self,
        object: &ZwpVirtualKeyboardV1,
        key: u32,
        is_pressed: bool,
        time: u32,
    ) {
        let now = self.windows.now();
        self.idle.note(now);
        self.focus_keyboard();
        self.repeat_binds(now);
        let code = key.checked_add(XKB_OFFSET);
        let code = code.filter(|code| *code <= LARGEST_CODE);
        let Some((keyboard, code)) = self.virtual_keyboards.find(object).zip(code) else {
            return;
        };
        if keyboard.pressed.contains(&code) == is_pressed {
            return;
        }
        let Some(before) = keyboard.voice() else {
            return;
        };
        let Some(Keymap { file, state }) = &mut keyboard.keymap else {
            return;
        };
        let direction = match is_pressed {
            true => xkb::KeyDirection::Down,
            false => xkb::KeyDirection::Up,
        };
        if is_pressed {
            keyboard.pressed.push(code);
        } else {
            keyboard.pressed.retain(|pressed| *pressed != code);
        }
        if !keyboard.has_modifiers {
            state.update_key(code.into(), direction);
            keyboard.modifiers.update_with(state);
        }
        let after = Voice {
            keymap: file.clone(),
            modifiers: keyboard.modifiers,
        };
        let layout = state.key_get_layout(code.into());
        let map = state.get_keymap();
        let symbols = map.key_get_syms_by_level(code.into(), layout, 0);
        let symbol = state.key_get_one_sym(code.into());
        let held = keyboard.held(code);
        let modifiers = [&before, &after].map(|voice| modifiers(&voice.modifiers, false));
        let is_handed_back = self.writing.is_from_method(object);
        if is_handed_back && is_pressed && self.writing.is_late(code, time) {
            return;
        }
        if is_pressed && !is_handed_back && self.ui.takes_all() {
            self.keyboard.take_key(held);
            self.key_for_view(ui::key_event(symbol, &after.modifiers), now);
            return;
        }
        let answer = match is_handed_back {
            true => Answer::Pass,
            false => {
                let keyboard = &mut self.keyboard;
                let answer = keyboard.decide_for_program(held, is_pressed, symbols, modifiers, now);
                match is_pressed {
                    true => self.end_list(held, symbol, answer, now),
                    false => answer,
                }
            }
        };
        match answer {
            Answer::Pass => {
                let doer = Doer::Keyboard(object.clone());
                let voices = [&before, &after];
                if is_handed_back || !self.compose(&doer, code, is_pressed, voices, now) {
                    self.speak(&doer, code, is_pressed, voices, now);
                }
                if is_pressed && !is_handed_back {
                    self.typed();
                }
            }
            Answer::Take => {}
            Answer::Run(commands) => self.run(&commands),
        }
        self.focus_keyboard();
        self.tell_modifiers();
    }

    fn set_virtual_modifiers(&mut self, object: &ZwpVirtualKeyboardV1, given: SerializedMods) {
        self.focus_keyboard();
        let Some(keyboard) = self.virtual_keyboards.find(object) else {
            return;
        };
        let Some(Keymap { state, .. }) = &mut keyboard.keymap else {
            return;
        };
        let (held, latched, locked) = (given.depressed, given.latched, given.locked);
        state.update_mask(held, latched, locked, 0, 0, given.layout_effective);
        keyboard.modifiers.update_with(state);
        keyboard.has_modifiers = true;
        let Some(voice) = keyboard.voice() else {
            return;
        };
        let doer = Doer::Keyboard(object.clone());
        if self.writing.is_from_method(object) || !self.tell_method(&doer, &voice) {
            self.tell_voice(&voice);
        }
    }

    fn release_virtual_keys(&mut self, object: &ZwpVirtualKeyboardV1) {
        let keyboard = self.virtual_keyboards.find(object);
        let pressed = keyboard.map(|keyboard| keyboard.pressed.clone());
        for code in pressed.unwrap_or_default().into_iter().rev() {
            self.virtual_key(object, code - XKB_OFFSET, false, 0);
        }
    }

    fn remove_virtual_keyboard(&mut self, object: &ZwpVirtualKeyboardV1) {
        self.release_virtual_keys(object);
        let list = &mut self.virtual_keyboards.list;
        list.retain(|keyboard| keyboard.object != *object);
        self.resume();
    }

    /// The outputs on which a pointer of a program moves.
    fn reach(&self, device: &VirtualPointerDevice) -> Option<Rectangle<f64, Logical>> {
        if let Some(output) = device.output() {
            return Some(render::bounds(&output));
        }
        let areas = self.screens.iter().map(|screen| screen.bounds());
        areas.reduce(Rectangle::merge)
    }
}

impl GlobalDispatch2<ZwpVirtualKeyboardManagerV1, State> for Offer {
    fn bind(
        &self,
        _: &mut State,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwpVirtualKeyboardManagerV1>,
        init: &mut DataInit<'_, State>,
    ) {
        init.init(resource, Listed);
    }
}

impl Dispatch2<ZwpVirtualKeyboardManagerV1, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        _: &ZwpVirtualKeyboardManagerV1,
        request: zwp_virtual_keyboard_manager_v1::Request,
        _: &DisplayHandle,
        init: &mut DataInit<'_, State>,
    ) {
        if let zwp_virtual_keyboard_manager_v1::Request::CreateVirtualKeyboard { id, .. } = request
        {
            state.add_virtual_keyboard(init.init(id, Listed));
        }
    }
}

impl Dispatch2<ZwpVirtualKeyboardV1, State> for Listed {
    fn request(
        &self,
        state: &mut State,
        _: &Client,
        object: &ZwpVirtualKeyboardV1,
        request: zwp_virtual_keyboard_v1::Request,
        _: &DisplayHandle,
        _: &mut DataInit<'_, State>,
    ) {
        use zwp_virtual_keyboard_v1::Request;
        if let Request::Keymap { format, fd, size } = request {
            let is_known = format == u32::from(KeymapFormat::XkbV1);
            match read_keymap(fd, size).filter(|_| is_known) {
                Some(keymap) => state.use_keymap(object, &keymap),
                None => debug!("a program sent a keymap that cannot be used"),
            }
            return;
        }
        let keyboard = state.virtual_keyboards.find(object);
        let has_keymap = keyboard.is_some_and(|keyboard| keyboard.keymap.is_some());
        let needs_keymap = matches!(request, Request::Key { .. } | Request::Modifiers { .. });
        if needs_keymap && !has_keymap {
            object.post_error(
                zwp_virtual_keyboard_v1::Error::NoKeymap,
                "a keyboard needs a valid keymap before its first key",
            );
            return;
        }
        match request {
            Request::Key {
                time,
                key,
                state: it,
            } => state.virtual_key(object, key, it != 0, time),
            Request::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
            } => {
                let given = SerializedMods {
                    depressed: mods_depressed,
                    latched: mods_latched,
                    locked: mods_locked,
                    layout_effective: group,
                };
                state.set_virtual_modifiers(object, given);
            }
            _ => {}
        }
    }

    fn destroyed(&self, state: &mut State, _: ClientId, object: &ZwpVirtualKeyboardV1) {
        state.remove_virtual_keyboard(object);
    }
}

impl VirtualPointerHandler for State {
    fn process_virtual_pointer_event(&mut self, event: InputEvent<VirtualPointerBackend>) {
        let now = self.windows.now();
        match event {
            InputEvent::PointerMotion { event } => {
                self.push_pointer(event.delta(), event.delta_unaccel(), now);
            }
            InputEvent::PointerMotionAbsolute { event } => {
                if let Some(area) = self.reach(&event.device()) {
                    let place = (event.x() * area.size.w, event.y() * area.size.h);
                    self.move_pointer(area.loc + Point::from(place), now);
                }
            }
            InputEvent::PointerButton { event } => {
                let doer = Doer::Pointer(event.device());
                let is_pressed = event.state() == ButtonState::Pressed;
                self.button(event.button_code(), is_pressed, &doer, now);
            }
            InputEvent::PointerAxis { event } => {
                let doer = Doer::Pointer(event.device());
                self.scroll(Scroll::from_event(&event), &doer, now);
            }
            _ => {}
        }
    }
}
