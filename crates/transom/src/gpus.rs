//! Finds the graphics cards and chooses one, without opening any.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use smithay::backend::udev;
use tracing::warn;
use transom_config::Gpu as Settings;

/// Where the system describes its graphics cards.
const DESCRIPTIONS: &str = "/sys/class/drm";

/// A graphics card, as the system describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Gpu {
    /// The file that controls the monitors.
    pub(crate) card: PathBuf,
    /// The file that only draws, when there is one.
    pub(crate) render: Option<PathBuf>,
    /// Whether a monitor is connected to it.
    pub(crate) has_monitor: bool,
    /// Whether the firmware used it to show something.
    pub(crate) is_first: bool,
}

/// The reasons why there is no graphics card to use.
#[derive(Debug, thiserror::Error)]
pub enum Missing {
    /// The system does not say which ones it has.
    #[error("the graphics cards could not be listed")]
    List(#[from] io::Error),
    /// There is none, or the configuration ignores all of them.
    #[error("there is no graphics card that may be used")]
    Usable,
}

/// The graphics card of a seat to use according to the settings.
pub(crate) fn find(seat: &str, settings: &Settings) -> Result<Gpu, Missing> {
    let cards = udev::all_gpus(seat)?.into_iter();
    let gpus: Vec<_> = cards
        .filter_map(|card| Gpu::describe(card, Path::new(DESCRIPTIONS)))
        .collect();
    choose(gpus, settings).ok_or(Missing::Usable)
}

/// Chooses the wanted card, or else one with a monitor, and among those the one
/// that the firmware used.
fn choose(mut gpus: Vec<Gpu>, settings: &Settings) -> Option<Gpu> {
    for ignored in &settings.ignored {
        let count = gpus.len();
        gpus.retain(|gpu| !gpu.is_at(ignored));
        if gpus.len() == count {
            warn!(path = %ignored.display(), "there is no graphics card to ignore");
        }
    }
    if let Some(wanted) = &settings.render {
        if let Some(index) = gpus.iter().position(|gpu| gpu.is_at(wanted)) {
            return Some(gpus.swap_remove(index));
        }
        warn!(path = %wanted.display(), "the wanted graphics card is not there");
    }
    gpus.into_iter()
        .min_by_key(|gpu| (!gpu.has_monitor, !gpu.is_first))
}

impl Gpu {
    /// Reads what the system says about a card below `descriptions`.
    fn describe(card: PathBuf, descriptions: &Path) -> Option<Self> {
        let name = card.file_name()?.to_str()?;
        let description = descriptions.join(name);
        let device = description.join("device");
        let is_connected = |connector: &String| {
            let status = fs::read_to_string(description.join(connector).join("status"));
            status.is_ok_and(|status| status.trim() == "connected")
        };
        let render = names(&device.join("drm"))
            .into_iter()
            .find(|name| name.starts_with("renderD"))
            .map(|name| card.with_file_name(name));
        let first = fs::read_to_string(device.join("boot_vga"));
        Some(Self {
            has_monitor: names(&description).iter().any(is_connected),
            is_first: first.is_ok_and(|first| first.trim() == "1"),
            render,
            card,
        })
    }

    /// Whether a path leads to this card, also through links.
    fn is_at(&self, path: &Path) -> bool {
        let real = |path: &Path| fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
        let files = [Some(&self.card), self.render.as_ref()];
        let wanted = real(path);
        files.into_iter().flatten().any(|file| real(file) == wanted)
    }
}

/// The names in a directory, in order. There are none when it cannot be read.
fn names(directory: &Path) -> Vec<String> {
    let entries = fs::read_dir(directory).into_iter().flatten().flatten();
    let mut names: Vec<_> = entries
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

#[cfg(test)]
#[path = "gpus_tests.rs"]
mod tests;
