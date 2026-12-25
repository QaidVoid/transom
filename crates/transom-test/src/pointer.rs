use std::collections::BTreeSet;

use transom::headless::{Scroll, ScrollSource};
use wayland_client::protocol::wl_pointer::{self, Axis, AxisRelativeDirection, AxisSource};

use crate::{Cover, Panel, Popup, Window};

/// Something of a client that can have the pointer or the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// The main surface of a window.
    Main(Window),
    /// The child of a window.
    Child(Window),
    /// A popup.
    Popup(Popup),
    /// A panel.
    Panel(Panel),
    /// What a client uses as the cursor.
    Cursor,
    /// What an input method shows next to the text.
    Suggestions,
    /// What is shown while the session is locked.
    Cover(Cover),
}

/// Something that the compositor told a client about the pointer. Positions
/// are relative to the surface that has it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointerEvent {
    /// This surface got the pointer at this position.
    Entered(Place, (f64, f64)),
    /// The surface with the pointer lost it.
    Left,
    /// The pointer moved to this position.
    Moved((f64, f64)),
    /// The button with this code of the kernel went down.
    Pressed(u32),
    /// The button with this code of the kernel went up.
    Released(u32),
    /// The user scrolled.
    Scrolled(Scroll),
}

/// What a client knows about the pointer. It panics when the compositor says
/// something that cannot be true.
#[derive(Debug, Default)]
pub(crate) struct Pointer {
    pub(crate) focus: Option<Place>,
    pub(crate) position: (f64, f64),
    pub(crate) held: BTreeSet<u32>,
    pub(crate) events: Vec<PointerEvent>,
    /// The number of the last event with which a surface got the pointer.
    pub(crate) serial: u32,
    /// The number of the last button.
    pub(crate) press: Option<u32>,
    /// The buttons that were held when the last surface lost the pointer.
    carried: BTreeSet<u32>,
    /// What came since the last frame of events.
    frame: Vec<PointerEvent>,
    scroll: Option<Scroll>,
}

impl Pointer {
    /// Notes that a surface is gone.
    pub(crate) fn forget(&mut self, place: Place) {
        if self.focus == Some(place) {
            self.focus = None;
            self.carried.append(&mut self.held);
        }
    }

    /// Follows an event. `place` is the surface that it is about, if any.
    pub(crate) fn follow(&mut self, event: wl_pointer::Event, place: Option<Place>) {
        match event {
            wl_pointer::Event::Enter {
                serial,
                surface_x,
                surface_y,
                ..
            } => {
                assert_eq!(self.focus, None, "two surfaces have the pointer");
                let place = place.expect("the surface exists");
                self.focus = Some(place);
                self.serial = serial;
                self.position = (surface_x, surface_y);
                self.frame.push(PointerEvent::Entered(place, self.position));
            }
            wl_pointer::Event::Leave { .. } => {
                if self.focus.take().is_some() {
                    self.carried.append(&mut self.held);
                    self.frame.push(PointerEvent::Left);
                }
            }
            wl_pointer::Event::Motion {
                surface_x,
                surface_y,
                ..
            } => {
                assert!(self.focus.is_some(), "a movement without the pointer");
                self.position = (surface_x, surface_y);
                self.frame.push(PointerEvent::Moved(self.position));
            }
            wl_pointer::Event::Button {
                serial,
                button,
                state,
                ..
            } => {
                assert!(self.focus.is_some(), "a button without the pointer");
                self.press = Some(serial);
                match state.into_result().expect("the state is known") {
                    wl_pointer::ButtonState::Pressed => {
                        assert!(self.held.insert(button), "{button} is pressed twice");
                        self.carried.remove(&button);
                        self.frame.push(PointerEvent::Pressed(button));
                    }
                    _ => {
                        let is_known = self.held.remove(&button) | self.carried.remove(&button);
                        assert!(is_known, "{button} was not pressed");
                        self.frame.push(PointerEvent::Released(button));
                    }
                }
            }
            wl_pointer::Event::Frame => {
                self.events.append(&mut self.frame);
                let scroll = self.scroll.take().map(PointerEvent::Scrolled);
                self.events.extend(scroll);
            }
            event => self.follow_scroll(&event),
        }
    }

    fn follow_scroll(&mut self, event: &wl_pointer::Event) {
        assert!(self.focus.is_some(), "a wheel without the pointer");
        let scroll = self.scroll.get_or_insert_default();
        let axis = match event {
            wl_pointer::Event::Axis { axis, .. }
            | wl_pointer::Event::AxisStop { axis, .. }
            | wl_pointer::Event::AxisValue120 { axis, .. }
            | wl_pointer::Event::AxisRelativeDirection { axis, .. } => {
                match axis.into_result().expect("the axis is known") {
                    Axis::HorizontalScroll => &mut scroll.x,
                    _ => &mut scroll.y,
                }
            }
            wl_pointer::Event::AxisSource { axis_source } => {
                scroll.source = match axis_source.into_result().expect("the source is known") {
                    AxisSource::Wheel => ScrollSource::Wheel,
                    AxisSource::WheelTilt => ScrollSource::WheelTilt,
                    AxisSource::Finger => ScrollSource::Finger,
                    _ => ScrollSource::Continuous,
                };
                return;
            }
            event => panic!("{event:?} is not for this version of the pointer"),
        };
        match event {
            wl_pointer::Event::Axis { value, .. } => axis.distance += value,
            wl_pointer::Event::AxisValue120 { value120, .. } => axis.turned += value120,
            wl_pointer::Event::AxisStop { .. } => axis.is_over = true,
            wl_pointer::Event::AxisRelativeDirection { direction, .. } => {
                let direction = direction.into_result().expect("the direction is known");
                axis.is_inverted = direction == AxisRelativeDirection::Inverted;
            }
            _ => {}
        }
    }
}
