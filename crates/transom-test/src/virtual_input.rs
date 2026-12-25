use std::{
    fmt::Write as _,
    fs::File,
    io::Write as _,
    os::fd::{AsFd, OwnedFd},
};

use rustix::fs::{MemfdFlags, memfd_create};
use wayland_client::{
    Proxy, QueueHandle, delegate_noop,
    protocol::{
        wl_keyboard::KeymapFormat,
        wl_pointer::{Axis, AxisSource, ButtonState},
        wl_registry::WlRegistry,
    },
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};

use crate::{Client, KeyModifiers, client::State};

/// A keyboard with which a client types into other ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VirtualKeyboard(usize);

/// A pointer that a client moves instead of the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VirtualPointer(usize);

/// What a client needs to act as the user.
#[derive(Debug, Default)]
pub(crate) struct VirtualDevices {
    keyboard_manager: Option<ZwpVirtualKeyboardManagerV1>,
    pointer_manager: Option<ZwlrVirtualPointerManagerV1>,
    keyboards: Vec<ZwpVirtualKeyboardV1>,
    pointers: Vec<ZwlrVirtualPointerV1>,
}

impl VirtualDevices {
    pub(crate) fn bind(
        &mut self,
        registry: &WlRegistry,
        (name, interface): (u32, &str),
        handle: &QueueHandle<State>,
    ) {
        if interface == ZwpVirtualKeyboardManagerV1::interface().name {
            self.keyboard_manager = Some(registry.bind(name, 1, handle, ()));
        } else if interface == ZwlrVirtualPointerManagerV1::interface().name {
            self.pointer_manager = Some(registry.bind(name, 2, handle, ()));
        }
    }
}

/// A keymap in which each of these letters has a key of its own, as programs
/// send it that type a text. The first one has the code 1.
pub fn keymap_of(letters: &str) -> String {
    let (mut codes, mut symbols) = (String::new(), String::new());
    for (code, letter) in (1..).zip(letters.chars()) {
        let letter = u32::from(letter);
        writeln!(codes, "<K{code}> = {};", code + 8).expect("a text can be written");
        writeln!(symbols, "key <K{code}> {{ [U{letter:04X}] }};").expect("a text can be written");
    }
    format!(
        "xkb_keymap {{\n\
         xkb_keycodes \"letters\" {{ minimum = 8; maximum = 255;\n{codes}}};\n\
         xkb_types \"letters\" {{ include \"complete\" }};\n\
         xkb_compatibility \"letters\" {{ include \"complete\" }};\n\
         xkb_symbols \"letters\" {{\n{symbols}}};\n}};\n"
    )
}

fn file_of(text: &str) -> OwnedFd {
    file_with(&[text.as_bytes(), &[0]].concat())
}

/// A file in memory with this content.
pub(crate) fn file_with(bytes: &[u8]) -> OwnedFd {
    let name = "transom-test";
    let file = memfd_create(name, MemfdFlags::CLOEXEC).expect("memory can be allocated");
    let mut file = File::from(file);
    file.write_all(bytes).expect("memory can be written");
    file.into()
}

impl Client {
    fn devices(&mut self) -> &mut VirtualDevices {
        &mut self.state_mut().virtual_devices
    }

    /// Makes a keyboard without a keymap.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn add_keyboard(&mut self) -> VirtualKeyboard {
        let (handle, seat) = (self.handle(), self.seat().clone());
        let devices = self.devices();
        let manager = devices.keyboard_manager.as_ref();
        let manager = manager.expect("the compositor offers virtual keyboards");
        let keyboard = manager.create_virtual_keyboard(&seat, &handle, ());
        devices.keyboards.push(keyboard);
        VirtualKeyboard(devices.keyboards.len() - 1)
    }

    /// Says what the keys of a keyboard mean. `size` is what the client says
    /// about the size of the text, if that is not the truth.
    pub fn send_keymap(&mut self, keyboard: VirtualKeyboard, text: &str, size: Option<u32>) {
        let truth = u32::try_from(text.len() + 1).expect("a keymap is small");
        let size = size.unwrap_or(truth);
        self.devices().keyboards[keyboard.0].keymap(
            KeymapFormat::XkbV1.into(),
            file_of(text).as_fd(),
            size,
        );
    }

    /// Lets a key of a keyboard go down or up. `code` is that of the kernel.
    pub fn send_key(&mut self, keyboard: VirtualKeyboard, code: u32, is_pressed: bool) {
        self.send_key_at(keyboard, code, is_pressed, 0);
    }

    /// Like [`send_key`](Self::send_key), with the time of the key.
    pub fn send_key_at(
        &mut self,
        keyboard: VirtualKeyboard,
        code: u32,
        is_pressed: bool,
        time: u32,
    ) {
        self.devices().keyboards[keyboard.0].key(time, code, is_pressed.into());
    }

    /// Says which modifiers of a keyboard are active.
    pub fn send_modifiers(&mut self, keyboard: VirtualKeyboard, modifiers: KeyModifiers) {
        let KeyModifiers {
            held,
            locked,
            layout,
        } = modifiers;
        self.devices().keyboards[keyboard.0].modifiers(held, 0, locked, layout);
    }

    /// Takes a keyboard away.
    pub fn remove_keyboard(&mut self, keyboard: VirtualKeyboard) {
        self.devices().keyboards[keyboard.0].destroy();
    }

    /// Makes a pointer that moves on one output, or on all of them. An output is
    /// given by its place in the order in which this client learned about them.
    ///
    /// # Panics
    ///
    /// Panics when the compositor does not offer that.
    pub fn add_pointer(&mut self, output: Option<usize>) -> VirtualPointer {
        let handle = self.handle();
        let output = output.map(|output| self.outputs().list[output].clone());
        let devices = self.devices();
        let manager = devices.pointer_manager.as_ref();
        let manager = manager.expect("the compositor offers virtual pointers");
        let output = output.as_ref();
        let pointer = manager.create_virtual_pointer_with_output(None, output, &handle, ());
        devices.pointers.push(pointer);
        VirtualPointer(devices.pointers.len() - 1)
    }

    /// Moves a pointer by a distance.
    pub fn send_motion(&mut self, pointer: VirtualPointer, (x, y): (f64, f64)) {
        let pointer = &self.devices().pointers[pointer.0];
        pointer.motion(0, x, y);
        pointer.frame();
    }

    /// Moves a pointer to a place in an area of this size.
    pub fn send_place(&mut self, pointer: VirtualPointer, (x, y): (u32, u32), size: (u32, u32)) {
        let pointer = &self.devices().pointers[pointer.0];
        pointer.motion_absolute(0, x, y, size.0, size.1);
        pointer.frame();
    }

    /// Lets a button of a pointer go down or up. `code` is that of the kernel.
    pub fn send_button(&mut self, pointer: VirtualPointer, code: u32, is_pressed: bool) {
        let state = match is_pressed {
            true => ButtonState::Pressed,
            false => ButtonState::Released,
        };
        let pointer = &self.devices().pointers[pointer.0];
        pointer.button(0, code, state);
        pointer.frame();
    }

    /// Turns the wheel of a pointer down by this many steps.
    pub fn send_steps(&mut self, pointer: VirtualPointer, steps: i32) {
        let pointer = &self.devices().pointers[pointer.0];
        let distance = 15.0 * f64::from(steps);
        pointer.axis_source(AxisSource::Wheel);
        pointer.axis_discrete(0, Axis::VerticalScroll, distance, steps);
        pointer.frame();
    }

    /// Takes a pointer away.
    pub fn remove_pointer(&mut self, pointer: VirtualPointer) {
        self.devices().pointers[pointer.0].destroy();
    }
}

delegate_noop!(State: ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: ZwpVirtualKeyboardV1);
delegate_noop!(State: ZwlrVirtualPointerManagerV1);
delegate_noop!(State: ZwlrVirtualPointerV1);
