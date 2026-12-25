//! Gives keyboards, mice and other input devices their settings, and the lights
//! of keyboards their state.

use std::fmt;

use smithay::{
    input::keyboard::LedState,
    reexports::{
        input::{
            AccelProfile, ClickMethod as Click, Device, DeviceCapability, DeviceConfigError,
            DragLockState, Led, ScrollButtonLockState, ScrollMethod as Scroll, SendEventsMode,
            TapButtonMap,
        },
        udev,
    },
};
use tracing::{info, warn};
use transom_config::{
    Acceleration, ClickMethod, DeviceKind, DeviceSettings, Devices as Settings, ScrollMethod,
    TapButtons,
};
use transom_core::{OutputIdentity, OutputRef};
use transom_ipc as ipc;

use crate::control::name_of;

/// The input devices that are connected.
#[derive(Default)]
pub(crate) struct Devices {
    settings: Settings,
    known: Vec<Known>,
    lights: LedState,
}

impl fmt::Debug for Devices {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Devices")
            .field("settings", &self.settings)
            .field("lights", &self.lights)
            .finish_non_exhaustive()
    }
}

struct Known {
    device: Device,
    kind: Option<DeviceKind>,
    settings: DeviceSettings,
    output: Option<OutputRef>,
}

impl Devices {
    /// Uses other settings, also for the devices that are there already.
    pub(crate) fn configure(&mut self, settings: &Settings) {
        self.settings.clone_from(settings);
        for known in &mut self.known {
            known.settings = settings.settings_of(known.kind, &known.device.name());
            known.output = output(&known.settings);
            known.apply();
        }
    }

    /// Learns about a device that was connected.
    pub(crate) fn add(&mut self, mut device: Device) {
        let kind = kind_of(&device);
        let name = device.name().into_owned();
        info!(name, ?kind, "an input device is connected");
        device.led_update(leds(self.lights));
        let settings = self.settings.settings_of(kind, &name);
        let mut known = Known {
            device,
            kind,
            output: output(&settings),
            settings,
        };
        known.apply();
        self.known.push(known);
    }

    /// What other programs may know about the devices.
    pub(crate) fn describe(&self) -> Vec<ipc::Device> {
        let mut devices: Vec<_> = self
            .known
            .iter()
            .map(|known| ipc::Device {
                name: known.device.name().into_owned(),
                kind: known.kind.map(|kind| name_of(kind).to_owned()),
            })
            .collect();
        devices.sort_by(|a, b| a.name.cmp(&b.name));
        devices
    }

    /// Forgets a device that is gone.
    pub(crate) fn remove(&mut self, device: &Device) {
        self.known.retain(|known| known.device != *device);
    }

    /// Turns the lights of all keyboards on or off.
    pub(crate) fn set_lights(&mut self, lights: LedState) {
        self.lights = lights;
        for known in &mut self.known {
            known.device.led_update(leds(lights));
        }
    }

    /// The output that a device belongs to.
    pub(crate) fn output_of(&self, device: &Device) -> Option<&OutputRef> {
        let known = self.known.iter().find(|known| known.device == *device)?;
        known.output.as_ref()
    }
}

impl Known {
    /// Gives the device its settings. What they do not mention gets the value
    /// that is usual for the device, because it may have had another one before.
    fn apply(&mut self) {
        let Self {
            device, settings, ..
        } = self;
        let name = device.name().into_owned();
        let report = |setting: &str, is_wanted: bool, result: Result<(), DeviceConfigError>| {
            if let Err(error) = result
                && is_wanted
            {
                warn!(name, setting, ?error, "the device cannot do this");
            }
        };

        let mode = match (settings.enabled, settings.off_with_mouse) {
            (Some(false), _) => SendEventsMode::DISABLED,
            (_, Some(true)) => SendEventsMode::DISABLED_ON_EXTERNAL_MOUSE,
            _ => SendEventsMode::ENABLED,
        };
        report(
            "enabled",
            mode != SendEventsMode::ENABLED,
            device.config_send_events_set_mode(mode),
        );

        let speed = settings.speed;
        let usual = device.config_accel_default_speed();
        let result = device.config_accel_set_speed(speed.unwrap_or(usual));
        report("speed", speed.is_some(), result);

        let profile = settings.acceleration.map(|it| match it {
            Acceleration::Flat => AccelProfile::Flat,
            Acceleration::Adaptive => AccelProfile::Adaptive,
        });
        if let Some(value) = profile.or_else(|| device.config_accel_default_profile()) {
            let result = device.config_accel_set_profile(value);
            report("acceleration", profile.is_some(), result);
        }

        let natural = settings.natural_scroll;
        let usual = device.config_scroll_default_natural_scroll_enabled();
        let result = device.config_scroll_set_natural_scroll_enabled(natural.unwrap_or(usual));
        report("natural_scroll", natural.is_some(), result);

        let method = settings.scroll_method.map(|it| match it {
            ScrollMethod::Off => Scroll::NoScroll,
            ScrollMethod::TwoFingers => Scroll::TwoFinger,
            ScrollMethod::Edge => Scroll::Edge,
            ScrollMethod::Button => Scroll::OnButtonDown,
        });
        if let Some(value) = method.or_else(|| device.config_scroll_default_method()) {
            let result = device.config_scroll_set_method(value);
            report("scroll_method", method.is_some(), result);
        }

        let button = settings.scroll_button.map(|button| button.code());
        let usual = device.config_scroll_default_button();
        let result = device.config_scroll_set_button(button.unwrap_or(usual));
        report("scroll_button", button.is_some(), result);

        let lock = settings.scroll_button_lock.map(|is_on| match is_on {
            true => ScrollButtonLockState::Enabled,
            false => ScrollButtonLockState::Disabled,
        });
        let usual = device.config_scroll_default_button_lock();
        let result = device.config_scroll_set_button_lock(lock.unwrap_or(usual));
        report("scroll_button_lock", lock.is_some(), result);

        let left = settings.left_handed;
        let usual = device.config_left_handed_default();
        let result = device.config_left_handed_set(left.unwrap_or(usual));
        report("left_handed", left.is_some(), result);

        let middle = settings.middle_emulation;
        let usual = device.config_middle_emulation_default_enabled();
        let result = device.config_middle_emulation_set_enabled(middle.unwrap_or(usual));
        report("middle_emulation", middle.is_some(), result);

        let tap = settings.tap;
        let usual = device.config_tap_default_enabled();
        let result = device.config_tap_set_enabled(tap.unwrap_or(usual));
        report("tap", tap.is_some(), result);

        let buttons = settings.tap_buttons.map(|it| match it {
            TapButtons::RightMiddle => TapButtonMap::LeftRightMiddle,
            TapButtons::MiddleRight => TapButtonMap::LeftMiddleRight,
        });
        if let Some(value) = buttons.or_else(|| device.config_tap_default_button_map()) {
            let result = device.config_tap_set_button_map(value);
            report("tap_buttons", buttons.is_some(), result);
        }

        let drag = settings.tap_and_drag;
        let usual = device.config_tap_default_drag_enabled();
        let result = device.config_tap_set_drag_enabled(drag.unwrap_or(usual));
        report("tap_and_drag", drag.is_some(), result);

        let lock = settings.drag_lock.map(|is_on| match is_on {
            true => DragLockState::EnabledTimeout,
            false => DragLockState::Disabled,
        });
        let usual = device.config_tap_default_drag_lock_enabled();
        let result = device.config_tap_set_drag_lock_enabled(lock.unwrap_or(usual));
        report("drag_lock", lock.is_some(), result);

        let click = settings.click_method.map(|it| match it {
            ClickMethod::Areas => Click::ButtonAreas,
            ClickMethod::Fingers => Click::Clickfinger,
        });
        if let Some(value) = click.or_else(|| device.config_click_default_method()) {
            let result = device.config_click_set_method(value);
            report("click_method", click.is_some(), result);
        }

        let typing = settings.off_while_typing;
        let usual = device.config_dwt_default_enabled();
        let result = device.config_dwt_set_enabled(typing.unwrap_or(usual));
        report("off_while_typing", typing.is_some(), result);

        #[expect(
            clippy::cast_possible_truncation,
            reason = "the configuration allows only small numbers"
        )]
        let matrix = settings
            .calibration
            .map(|it| it.map(|number| number as f32));
        if let Some(value) = matrix.or_else(|| device.config_calibration_default_matrix()) {
            let result = device.config_calibration_set_matrix(value);
            report("calibration", matrix.is_some(), result);
        }
    }
}

/// What kind of device this is, as the system classified it. Some devices are
/// nothing of that, such as the switch of a lid.
fn kind_of(device: &Device) -> Option<DeviceKind> {
    const PROPERTIES: [(&str, DeviceKind); 5] = [
        ("ID_INPUT_TOUCHPAD", DeviceKind::Touchpad),
        ("ID_INPUT_TRACKBALL", DeviceKind::Trackball),
        ("ID_INPUT_POINTINGSTICK", DeviceKind::PointingStick),
        ("ID_INPUT_TABLET", DeviceKind::Tablet),
        ("ID_INPUT_TOUCHSCREEN", DeviceKind::Touchscreen),
    ];
    let name = device.sysname().to_owned();
    let known = udev::Device::from_subsystem_sysname("input".to_owned(), name).ok();
    let has = |property| {
        let value = known.as_ref().and_then(|it| it.property_value(property));
        value.is_some_and(|value| value == "1")
    };
    let found = PROPERTIES.iter().find(|(property, _)| has(property));
    found.map(|(_, kind)| *kind).or_else(|| {
        let kinds = [
            (DeviceCapability::Pointer, DeviceKind::Mouse),
            (DeviceCapability::Keyboard, DeviceKind::Keyboard),
        ];
        let mut kinds = kinds.iter();
        let found = kinds.find(|(capability, _)| device.has_capability(*capability));
        found.map(|(_, kind)| *kind)
    })
}

fn output(settings: &DeviceSettings) -> Option<OutputRef> {
    let name = settings.output.clone()?;
    Some(OutputRef::Identity(OutputIdentity(name)))
}

fn leds(lights: LedState) -> Led {
    let mut leds = Led::empty();
    leds.set(Led::NUMLOCK, lights.num == Some(true));
    leds.set(Led::CAPSLOCK, lights.caps == Some(true));
    leds.set(Led::SCROLLLOCK, lights.scroll == Some(true));
    leds
}
