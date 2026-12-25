//! How keyboards, mice and other input devices behave.

use std::collections::BTreeMap;

use serde::Deserialize;

/// The settings of all input devices.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Devices {
    /// The settings of each kind of device.
    pub kinds: DeviceKinds,
    /// The settings of single devices, by the name that a device reports.
    pub named: BTreeMap<String, DeviceSettings>,
}

/// The settings of each kind of device.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceKinds {
    /// Those of mice.
    pub mouse: DeviceSettings,
    /// Those of touchpads.
    pub touchpad: DeviceSettings,
    /// Those of trackballs.
    pub trackball: DeviceSettings,
    /// Those of the small sticks between the keys of some laptops.
    pub pointing_stick: DeviceSettings,
    /// Those of drawing tablets.
    pub tablet: DeviceSettings,
    /// Those of touchscreens.
    pub touchscreen: DeviceSettings,
}

/// What kind of device something is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    /// Something with keys. It has settings only by its name.
    Keyboard,
    /// A mouse.
    Mouse,
    /// A touchpad.
    Touchpad,
    /// A trackball.
    Trackball,
    /// A small stick between the keys of a laptop.
    PointingStick,
    /// A drawing tablet.
    Tablet,
    /// A touchscreen.
    Touchscreen,
}

/// How an input device behaves. What is not there is as usual for the device.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceSettings {
    /// Whether the device does anything.
    pub enabled: Option<bool>,
    /// Whether it does nothing while a mouse is connected.
    pub off_with_mouse: Option<bool>,
    /// How fast the pointer is, from -1 to 1.
    pub speed: Option<f64>,
    /// Whether fast movements go further.
    pub acceleration: Option<Acceleration>,
    /// Whether the content follows the fingers.
    pub natural_scroll: Option<bool>,
    /// What scrolls.
    pub scroll_method: Option<ScrollMethod>,
    /// The button that scrolls while it is held.
    pub scroll_button: Option<MouseButton>,
    /// Whether that button stays held until it is pressed again.
    pub scroll_button_lock: Option<bool>,
    /// Whether the left and the right button change places.
    pub left_handed: Option<bool>,
    /// Whether both buttons together are the middle one.
    pub middle_emulation: Option<bool>,
    /// Whether a tap is a click.
    pub tap: Option<bool>,
    /// Which buttons taps with two and three fingers are.
    pub tap_buttons: Option<TapButtons>,
    /// Whether a tap and a movement right after it drag something.
    pub tap_and_drag: Option<bool>,
    /// Whether a drag goes on for a moment without a finger.
    pub drag_lock: Option<bool>,
    /// Which button a click of the whole touchpad is.
    pub click_method: Option<ClickMethod>,
    /// Whether the touchpad does nothing while keys are pressed.
    pub off_while_typing: Option<bool>,
    /// The first two rows of the matrix that corrects places.
    pub calibration: Option<[f64; 6]>,
    /// The output that a device with places of its own belongs to.
    pub output: Option<String>,
}

/// How far the pointer goes with a movement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Acceleration {
    /// Always equally far.
    Flat,
    /// Further when the movement is fast.
    Adaptive,
}

/// What scrolls, beside a wheel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScrollMethod {
    /// Nothing.
    Off,
    /// Two fingers.
    TwoFingers,
    /// One finger at the edge.
    Edge,
    /// Moving the device while a button is held.
    Button,
}

/// Which button a click of a touchpad is that is a single button.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClickMethod {
    /// The place of the finger decides.
    Areas,
    /// The number of fingers decides.
    Fingers,
}

/// Which buttons taps with two and three fingers are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TapButtons {
    /// Two are the right one and three the middle one.
    RightMiddle,
    /// Two are the middle one and three the right one.
    MiddleRight,
}

/// A button of a mouse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum MouseButton {
    /// The left one.
    Left,
    /// The right one.
    Right,
    /// The middle one, or the wheel.
    Middle,
    /// The one that goes back.
    Back,
    /// The one that goes forward.
    Forward,
    /// Another one, by its code in the kernel.
    Other {
        /// The code.
        code: u32,
    },
}

impl MouseButton {
    /// Its code in the kernel.
    pub fn code(self) -> u32 {
        match self {
            Self::Left => 0x110,
            Self::Right => 0x111,
            Self::Middle => 0x112,
            Self::Back => 0x113,
            Self::Forward => 0x114,
            Self::Other { code } => code,
        }
    }
}

impl Devices {
    /// The settings of a device. Those for its name count more than those for
    /// its kind.
    pub fn settings_of(&self, kind: Option<DeviceKind>, name: &str) -> DeviceSettings {
        let kinds = &self.kinds;
        let of_kind = kind.and_then(|kind| match kind {
            DeviceKind::Keyboard => None,
            DeviceKind::Mouse => Some(&kinds.mouse),
            DeviceKind::Touchpad => Some(&kinds.touchpad),
            DeviceKind::Trackball => Some(&kinds.trackball),
            DeviceKind::PointingStick => Some(&kinds.pointing_stick),
            DeviceKind::Tablet => Some(&kinds.tablet),
            DeviceKind::Touchscreen => Some(&kinds.touchscreen),
        });
        let of_kind = of_kind.cloned().unwrap_or_default();
        match self.named.get(name) {
            Some(named) => named.clone().or(of_kind),
            None => of_kind,
        }
    }
}

impl DeviceSettings {
    /// These settings, with the others in place of those that are not there.
    fn or(self, other: Self) -> Self {
        Self {
            enabled: self.enabled.or(other.enabled),
            off_with_mouse: self.off_with_mouse.or(other.off_with_mouse),
            speed: self.speed.or(other.speed),
            acceleration: self.acceleration.or(other.acceleration),
            natural_scroll: self.natural_scroll.or(other.natural_scroll),
            scroll_method: self.scroll_method.or(other.scroll_method),
            scroll_button: self.scroll_button.or(other.scroll_button),
            scroll_button_lock: self.scroll_button_lock.or(other.scroll_button_lock),
            left_handed: self.left_handed.or(other.left_handed),
            middle_emulation: self.middle_emulation.or(other.middle_emulation),
            tap: self.tap.or(other.tap),
            tap_buttons: self.tap_buttons.or(other.tap_buttons),
            tap_and_drag: self.tap_and_drag.or(other.tap_and_drag),
            drag_lock: self.drag_lock.or(other.drag_lock),
            click_method: self.click_method.or(other.click_method),
            off_while_typing: self.off_while_typing.or(other.off_while_typing),
            calibration: self.calibration.or(other.calibration),
            output: self.output.or(other.output),
        }
    }
}
