//! Chooses the size and refresh rate of an output.

use transom_config::OutputMode;

/// How far a refresh rate may be from the wanted one, in thousandths of a
/// hertz.
const NEAR: u32 = 1_000;

/// How often an output without a monitor shows another picture when nobody says
/// it, in thousandths of a hertz.
const USUAL_REFRESH: u32 = 60_000;

/// Something that a monitor can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Offer {
    /// The width and height in pixels.
    pub(crate) size: (u16, u16),
    /// The refresh rate in thousandths of a hertz.
    pub(crate) refresh: u32,
    /// Whether the monitor would choose this one.
    pub(crate) is_preferred: bool,
    /// Whether each refresh shows only half of the lines.
    pub(crate) is_interlaced: bool,
}

impl Offer {
    /// How many pixels it shows in a second, in thousandths.
    pub(crate) fn rate(self) -> i64 {
        i64::from(self.size.0) * i64::from(self.size.1) * i64::from(self.refresh)
    }
}

impl From<OutputMode> for Offer {
    /// The offer of an output that can show everything, at the usual rate when no
    /// other one is wanted.
    fn from(mode: OutputMode) -> Self {
        Self {
            size: (mode.width, mode.height),
            refresh: mode.refresh.map_or(USUAL_REFRESH, thousandths),
            is_preferred: true,
            is_interlaced: false,
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the configuration allows 1 to 1000 hertz"
)]
fn thousandths(hertz: f64) -> u32 {
    (hertz * 1000.0).round() as u32
}

/// The position of the wanted mode among the offers. Returns nothing when there
/// is none like it.
pub(crate) fn wanted(offers: &[Offer], mode: OutputMode) -> Option<usize> {
    let offers = of_size(offers, (mode.width, mode.height));
    let Some(refresh) = mode.refresh else {
        return offers.max_by_key(|(_, refresh)| *refresh).map(first);
    };
    let refresh = thousandths(refresh);
    offers
        .map(|(index, it)| (index, it.abs_diff(refresh)))
        .filter(|(_, distance)| *distance <= NEAR)
        .min_by_key(|(_, distance)| *distance)
        .map(first)
}

/// The position of the best mode among the offers. It has the size that the
/// monitor prefers, and the highest refresh rate at this size. Returns nothing
/// when there are no offers.
pub(crate) fn best(offers: &[Offer]) -> Option<usize> {
    let preferred = offers.iter().position(|offer| offer.is_preferred);
    let usual = preferred.or(if offers.is_empty() { None } else { Some(0) })?;
    of_size(offers, offers[usual].size)
        .max_by_key(|(_, refresh)| *refresh)
        .map(first)
        .or(Some(usual))
}

/// The positions and refresh rates of the offers with this size.
fn of_size(offers: &[Offer], size: (u16, u16)) -> impl Iterator<Item = (usize, u32)> {
    let offers = offers.iter().enumerate();
    offers
        .filter(move |(_, offer)| offer.size == size && !offer.is_interlaced)
        .map(|(index, offer)| (index, offer.refresh))
}

fn first<T>(pair: (usize, T)) -> usize {
    pair.0
}

#[cfg(test)]
#[path = "modes_tests.rs"]
mod tests;
