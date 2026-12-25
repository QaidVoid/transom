use std::{collections::BTreeSet, fs::File, os::unix::fs::FileExt};

use wayland_client::protocol::wl_keyboard::{self, KeyState, KeymapFormat};
use xkbcommon::xkb::{self, Keycode};

use crate::Place;

/// The distance between the codes of the kernel and those of XKB.
const XKB_OFFSET: u32 = 8;

/// Something that the compositor told a client about a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyEvent {
    /// This surface got the keyboard.
    Entered(Place),
    /// The window with the keyboard lost it.
    Left,
    /// The key with this code of the kernel went down.
    Pressed(u32),
    /// The key with this code of the kernel went up.
    Released(u32),
}

/// The modifiers as a client knows them, in the bits of XKB.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyModifiers {
    /// Those that are held.
    pub held: u32,
    /// Those that stay until they are pressed again, such as Num Lock.
    pub locked: u32,
    /// The number of the active layout.
    pub layout: u32,
}

/// What a client knows about the keyboard. It panics when the compositor says
/// something that cannot be true.
#[derive(Default)]
pub(crate) struct Keyboard {
    state: Option<xkb::State>,
    pub(crate) keymap: String,
    /// How many keymaps arrived.
    pub(crate) keymaps: usize,
    pub(crate) focus: Option<Place>,
    pub(crate) held: BTreeSet<u32>,
    pub(crate) modifiers: KeyModifiers,
    pub(crate) typed: String,
    pub(crate) events: Vec<KeyEvent>,
    pub(crate) repeat: (i32, i32),
    /// The number of the last key.
    pub(crate) press: Option<u32>,
}

impl std::fmt::Debug for Keyboard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Keyboard")
            .field("focus", &self.focus)
            .field("held", &self.held)
            .field("modifiers", &self.modifiers)
            .finish_non_exhaustive()
    }
}

impl Keyboard {
    /// Notes that a surface is gone.
    pub(crate) fn forget(&mut self, place: Place) {
        if self.focus == Some(place) {
            self.leave();
        }
    }

    fn leave(&mut self) {
        self.focus = None;
        self.held.clear();
        self.modifiers = KeyModifiers::default();
    }

    /// Follows an event. `place` is the surface that it is about, if any.
    pub(crate) fn follow(&mut self, event: wl_keyboard::Event, place: Option<Place>) {
        match event {
            wl_keyboard::Event::Keymap { format, fd, size } => {
                let format = format.into_result().expect("the format is known");
                assert_eq!(format, KeymapFormat::XkbV1);
                let mut text = vec![0; usize::try_from(size).expect("a keymap is small")];
                let file = File::from(fd);
                file.read_exact_at(&mut text, 0)
                    .expect("the keymap can be read");
                assert_eq!(text.pop(), Some(0), "a keymap ends with a zero");
                let text = String::from_utf8(text).expect("a keymap is text");
                self.keymap.clone_from(&text);
                self.keymaps += 1;
                let context = xkb::Context::new(xkb::CONTEXT_NO_ENVIRONMENT_NAMES);
                let keymap = xkb::Keymap::new_from_string(
                    &context,
                    text,
                    xkb::KEYMAP_FORMAT_TEXT_V1,
                    xkb::KEYMAP_COMPILE_NO_FLAGS,
                );
                self.state = Some(xkb::State::new(&keymap.expect("the keymap is valid")));
            }
            wl_keyboard::Event::Enter { keys, .. } => {
                assert_eq!(self.focus, None, "two surfaces have the keyboard");
                let place = place.expect("the surface exists");
                self.focus = Some(place);
                self.held = keys
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|key| u32::from_ne_bytes(*key))
                    .collect();
                self.events.push(KeyEvent::Entered(place));
            }
            wl_keyboard::Event::Leave { .. } => {
                if self.focus.is_some() {
                    self.leave();
                    self.events.push(KeyEvent::Left);
                }
            }
            wl_keyboard::Event::Key {
                serial, key, state, ..
            } => {
                self.press = Some(serial);
                assert!(self.focus.is_some(), "a key came without the keyboard");
                match state.into_result().expect("the state is known") {
                    KeyState::Pressed => {
                        assert!(self.held.insert(key), "the key {key} is pressed twice");
                        self.events.push(KeyEvent::Pressed(key));
                        let code = Keycode::new(key + XKB_OFFSET);
                        let state = self.state.as_ref().expect("the keymap came before");
                        self.typed.push_str(&state.key_get_utf8(code));
                    }
                    _ => {
                        assert!(self.held.remove(&key), "the key {key} was not pressed");
                        self.events.push(KeyEvent::Released(key));
                    }
                }
            }
            wl_keyboard::Event::Modifiers {
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
                ..
            } => {
                self.modifiers = KeyModifiers {
                    held: mods_depressed,
                    locked: mods_locked,
                    layout: group,
                };
                let state = self.state.as_mut().expect("the keymap came before");
                state.update_mask(mods_depressed, mods_latched, mods_locked, 0, 0, group);
            }
            wl_keyboard::Event::RepeatInfo { rate, delay } => self.repeat = (rate, delay),
            _ => {}
        }
    }
}
