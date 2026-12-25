//! Windows that the user moves and resizes with the pointer.

use std::time::Duration;

use smithay::{
    input::pointer::{CursorIcon, CursorImageStatus},
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel::ResizeEdge, wayland_server::Resource,
    },
    utils::{Logical, Point, Serial},
    wayland::shell::xdg::ToplevelSurface,
};
use transom_core::{Drag, DragKind, Grip, Handling, Input, WindowId};

use crate::compositor::State;

impl State {
    /// Follows a bind that drags the window below the pointer for as long as
    /// this button is held.
    pub(crate) fn drag_below(&mut self, kind: DragKind, button: u32, now: Duration) {
        let hit = self.cursor.location().map(|location| self.hit(location));
        match hit.and_then(|(_, hit)| hit.window) {
            Some(window) if self.start_drag(window, kind, button, now) => {}
            _ => self.click(now),
        }
    }

    /// Follows a client that wants the user to drag its window. That has to
    /// come from a button which the user pressed on this client and still
    /// holds.
    pub(crate) fn drag_requested(
        &mut self,
        toplevel: &ToplevelSurface,
        kind: DragKind,
        serial: Serial,
    ) {
        let surface = toplevel.wl_surface();
        let button = self.pointer.held_since(serial, surface.client().as_ref());
        if let Some((window, button)) = self.windows.id_of(surface).zip(button) {
            self.start_drag(window, kind, button, self.windows.now());
        }
    }

    /// Takes hold of a window. No client has the pointer until it is let go.
    fn start_drag(&mut self, window: WindowId, kind: DragKind, button: u32, now: Duration) -> bool {
        let Some(location) = self.cursor.location() else {
            return false;
        };
        let at = pixel(location);
        let started = Input::DragStarted { window, kind, at };
        if self.pointer.drag.is_some()
            || self.carries()
            || !self.windows.start_drag(window, started)
        {
            return false;
        }
        self.dismiss_grabs();
        self.pointer.drag = Some(button);
        self.pointer.held_before = self.keyboard.shift_and_ctrl();
        self.aim(now);
        self.forget_buttons(now);
        if let Some(drag) = self.windows.model.drag() {
            self.cursor
                .set_image(CursorImageStatus::Named(cursor(drag)));
        }
        self.change_cursor();
        true
    }

    /// Moves what the pointer holds.
    pub(crate) fn follow_drag(&mut self, location: Point<f64, Logical>) {
        if self.pointer.drag.is_some() {
            self.windows.tell(Input::DragMoved(pixel(location)));
        }
    }

    /// Follows the keys that change what a drag does.
    pub(crate) fn handle_drag(&mut self) {
        if self.pointer.drag.is_none() {
            return;
        }
        let held = self.keyboard.shift_and_ctrl();
        let before = &mut self.pointer.held_before;
        let [shift, ctrl] = std::array::from_fn(|key| {
            before[key] &= held[key];
            held[key] && !before[key]
        });
        let handling = match (ctrl, shift) {
            (true, _) => Handling::Switch,
            (false, true) => Handling::Free,
            (false, false) => Handling::Usual,
        };
        self.windows.tell(Input::DragHandled(handling));
    }

    /// Lets the window go when this button held it.
    pub(crate) fn release_drag(&mut self, button: u32) {
        if self.pointer.drag == Some(button) {
            self.windows.tell(Input::DragEnded);
            self.stop_drag();
        }
    }

    /// Gives the pointer back to the clients when nothing is dragged any more,
    /// because the window closed or changed in another way.
    pub(crate) fn check_drag(&mut self) {
        if self.pointer.drag.is_some() && self.windows.model.drag().is_none() {
            self.stop_drag();
        }
    }

    fn stop_drag(&mut self) {
        self.pointer.drag = None;
        self.cursor.set_image(CursorImageStatus::default_named());
        self.change_cursor();
    }
}

/// The pixel at a place among the outputs.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the pointer is always on an output"
)]
pub(crate) fn pixel(location: Point<f64, Logical>) -> transom_core::Point {
    transom_core::Point {
        x: location.x.floor() as i32,
        y: location.y.floor() as i32,
    }
}

fn cursor(drag: &Drag) -> CursorIcon {
    match drag.grips {
        None | Some([Grip::None, Grip::None]) => CursorIcon::Grabbing,
        Some([Grip::Start, Grip::None]) => CursorIcon::WResize,
        Some([Grip::End, Grip::None]) => CursorIcon::EResize,
        Some([Grip::None, Grip::Start]) => CursorIcon::NResize,
        Some([Grip::None, Grip::End]) => CursorIcon::SResize,
        Some([Grip::Start, Grip::Start]) => CursorIcon::NwResize,
        Some([Grip::End, Grip::Start]) => CursorIcon::NeResize,
        Some([Grip::Start, Grip::End]) => CursorIcon::SwResize,
        Some([Grip::End, Grip::End]) => CursorIcon::SeResize,
    }
}

/// The edges that a client names, the left or right one first.
pub(crate) fn grips(edges: ResizeEdge) -> [Grip; 2] {
    let x = match edges {
        ResizeEdge::Left | ResizeEdge::TopLeft | ResizeEdge::BottomLeft => Grip::Start,
        ResizeEdge::Right | ResizeEdge::TopRight | ResizeEdge::BottomRight => Grip::End,
        _ => Grip::None,
    };
    let y = match edges {
        ResizeEdge::Top | ResizeEdge::TopLeft | ResizeEdge::TopRight => Grip::Start,
        ResizeEdge::Bottom | ResizeEdge::BottomLeft | ResizeEdge::BottomRight => Grip::End,
        _ => Grip::None,
    };
    [x, y]
}
