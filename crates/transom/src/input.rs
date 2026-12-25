//! Takes the input of devices and of the window in another session.

use std::time::Duration;

use smithay::backend::input::{
    AbsolutePositionEvent, ButtonState, InputBackend, InputEvent, KeyState, KeyboardKeyEvent,
    PointerButtonEvent, PointerMotionEvent,
};

use transom_core::OutputId;

use crate::{compositor::Compositor, pointer::Scroll};

/// Hands something that a user did to the compositor. `output` is the
/// one that the device belongs to.
pub(crate) fn handle<B: InputBackend>(
    event: InputEvent<B>,
    output: Option<OutputId>,
    compositor: &mut Compositor,
    now: Duration,
) {
    match event {
        InputEvent::Keyboard { event } => {
            let is_pressed = event.state() == KeyState::Pressed;
            compositor.key(event.key_code(), is_pressed, now);
        }
        InputEvent::PointerMotion { event } => {
            compositor.push_pointer(event.delta(), event.delta_unaccel(), now);
        }
        InputEvent::PointerMotionAbsolute { event } => {
            let place = (event.x_transformed(1), event.y_transformed(1));
            compositor.move_pointer_within(place, output, now);
        }
        InputEvent::PointerButton { event } => {
            let is_pressed = event.state() == ButtonState::Pressed;
            compositor.button(event.button_code(), is_pressed, now);
        }
        InputEvent::PointerAxis { event } => compositor.scroll(Scroll::from_event(&event), now),
        _ => {}
    }
}
