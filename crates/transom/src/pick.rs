//! Lets the user point at a window that another program asks for.

use std::time::Duration;

use smithay::input::pointer::{CursorIcon, CursorImageStatus};
use transom_core::WindowId;

use crate::compositor::State;

/// The button that picks. Every other one cancels.
const LEFT: u32 = 0x110;

/// How far the user is with picking a window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Pick {
    /// Nobody asked for one, or everybody knows the last one.
    #[default]
    Idle,
    /// The next click picks one. No client has the pointer until then.
    Open,
    /// The user picked this one, or none.
    Done(Option<WindowId>),
}

impl State {
    /// Lets the user pick a window with the next click. Returns false when the
    /// pointer is busy.
    pub(crate) fn start_pick(&mut self, now: Duration) -> bool {
        if self.pointer.pick == Pick::Open {
            return true;
        }
        let is_busy = self.pointer.drag.is_some() || self.carries() || self.ui.takes_all();
        if is_busy || !self.lock.is_open() {
            return false;
        }
        self.dismiss_grabs();
        self.free_pointer(now);
        self.pointer.pick = Pick::Open;
        self.aim(now);
        self.forget_buttons(now);
        let image = CursorImageStatus::Named(CursorIcon::Crosshair);
        self.cursor.set_image(image);
        self.change_cursor();
        true
    }

    /// Picks the window below the pointer when `button` is the left one, and
    /// none otherwise.
    pub(crate) fn pick_with(&mut self, button: Option<u32>, now: Duration) {
        let location = self.cursor.location().filter(|_| button == Some(LEFT));
        let window = location.and_then(|location| self.hit(location).1.window);
        self.pointer.pick = Pick::Done(window);
        self.cursor.set_image(CursorImageStatus::default_named());
        self.change_cursor();
        self.aim(now);
    }
}
