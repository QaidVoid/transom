//! The graphics cards and what the outputs show.

use std::path::PathBuf;

use serde::Deserialize;
use transom_core::Switch;
use transom_ipc::Turn;

/// Which graphics card draws, and which ones are left alone.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gpu {
    /// The one that draws. Without it, one with a monitor is chosen.
    pub render: Option<PathBuf>,
    /// Those that are never opened.
    pub ignored: Vec<PathBuf>,
}

/// The settings of the outputs that fit, or of a virtual one. For a monitor, at
/// least one of `connector`, `make`, `model` and `serial` is there, and all that
/// are there have to fit.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputSettings {
    /// Whether this creates an output without a monitor. Its name is that of
    /// the settings, and the next four are missing.
    #[serde(rename = "virtual")]
    pub is_virtual: bool,
    /// Its connector, such as `DP-1`.
    pub connector: Option<String>,
    /// The maker of the monitor, as it reports it.
    pub make: Option<String>,
    /// The model of the monitor.
    pub model: Option<String>,
    /// The serial number of the monitor.
    pub serial: Option<String>,
    /// The size and refresh rate. Without them, the monitor decides.
    pub mode: Option<OutputMode>,
    /// The number of physical pixels for each logical one.
    pub scale: f64,
    /// How the picture is turned.
    pub turn: Turn,
    /// The place among the other outputs. Without it, the output stands to the
    /// right of all others.
    pub position: Option<OutputPosition>,
    /// Whether it shows anything.
    pub enabled: bool,
}

impl Default for OutputSettings {
    fn default() -> Self {
        Self {
            is_virtual: false,
            connector: None,
            make: None,
            model: None,
            serial: None,
            mode: None,
            scale: 1.0,
            turn: Turn::Upright,
            position: None,
            enabled: true,
        }
    }
}

/// A change of an output that the user asks for with a bind.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OutputChange {
    /// Turns it on or off.
    Enabled(Switch),
    /// Gives it another size and refresh rate.
    Mode(OutputMode),
    /// Gives it another number of physical pixels for each logical one.
    Scale(f64),
    /// Turns its picture.
    Turn(Turn),
    /// Gives it another place.
    Position(OutputPosition),
}

impl OutputChange {
    /// Changes the settings of the output.
    pub fn apply(self, settings: &mut OutputSettings) {
        match self {
            Self::Enabled(Switch::On) => settings.enabled = true,
            Self::Enabled(Switch::Off) => settings.enabled = false,
            Self::Enabled(Switch::Toggle) => settings.enabled = !settings.enabled,
            Self::Mode(mode) => settings.mode = Some(mode),
            Self::Scale(scale) => settings.scale = scale,
            Self::Turn(turn) => settings.turn = turn,
            Self::Position(position) => settings.position = Some(position),
        }
    }
}

/// The place of the upper left corner of an output, in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputPosition {
    /// How far it is to the right.
    pub x: i32,
    /// How far it is down.
    pub y: i32,
}

/// The size of a picture and how often it changes.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputMode {
    /// The width in pixels.
    pub width: u16,
    /// The height in pixels.
    pub height: u16,
    /// How often the picture changes in a second. Without it, as often as the
    /// monitor can.
    pub refresh: Option<f64>,
}

impl OutputSettings {
    /// Whether these settings are for the monitor at this connector. The last
    /// three are what it reports.
    pub fn is_for(
        &self,
        connector: &str,
        make: Option<&str>,
        model: Option<&str>,
        serial: Option<&str>,
    ) -> bool {
        let fits = |wanted: &Option<String>, given: Option<&str>| {
            wanted.as_deref().is_none_or(|wanted| Some(wanted) == given)
        };
        !self.is_virtual
            && fits(&self.connector, Some(connector))
            && fits(&self.make, make)
            && fits(&self.model, model)
            && fits(&self.serial, serial)
    }
}
