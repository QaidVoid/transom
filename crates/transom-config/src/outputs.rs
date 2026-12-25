//! The graphics cards and what the outputs show.

use std::path::PathBuf;

use serde::Deserialize;

/// Which graphics card draws, and which ones are left alone.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gpu {
    /// The one that draws. Without it, one with a monitor is chosen.
    pub render: Option<PathBuf>,
    /// Those that are never opened.
    pub ignored: Vec<PathBuf>,
}

/// The settings of the outputs that fit. At least one of the first four is
/// there, and all that are there have to fit.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputSettings {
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
    /// Whether these settings are for an output at this connector. The last
    /// three are what its monitor reports.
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
        fits(&self.connector, Some(connector))
            && fits(&self.make, make)
            && fits(&self.model, model)
            && fits(&self.serial, serial)
    }
}
