//! Reads what a monitor says about itself.

/// How long the part is that every monitor has.
const LENGTH: usize = 128;

/// The bytes that this part starts with.
const HEADER: [u8; 8] = [0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00];

/// Where the four descriptions of 18 bytes start.
const DESCRIPTIONS: [usize; 4] = [54, 72, 90, 108];

/// The kind of a description that holds the serial number as text.
const SERIAL: u8 = 0xff;

/// The kind of a description that holds the name of the model.
const MODEL: u8 = 0xfc;

/// What a monitor says about itself. Many of them leave something out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Monitor {
    /// The three letters that stand for its maker.
    pub(crate) make: Option<String>,
    /// The name of the model, or its number when it has no name.
    pub(crate) model: Option<String>,
    /// The serial number, as the monitor writes it when it does.
    pub(crate) serial: Option<String>,
}

impl Monitor {
    /// Reads the data that a monitor sends. Returns nothing when it is
    /// something else.
    pub(crate) fn read(data: &[u8]) -> Option<Self> {
        let data: &[u8; LENGTH] = data.first_chunk()?;
        if !data.starts_with(&HEADER) {
            return None;
        }
        let model = u16::from_le_bytes([data[10], data[11]]);
        let serial = u32::from_le_bytes([data[12], data[13], data[14], data[15]]);
        Some(Self {
            make: make(u16::from_be_bytes([data[8], data[9]])),
            model: text(data, MODEL).or_else(|| Some(format!("{model:04X}"))),
            serial: text(data, SERIAL).or_else(|| (serial != 0).then(|| serial.to_string())),
        })
    }
}

/// The three letters of a maker, which have five bits each.
fn make(number: u16) -> Option<String> {
    let letters = [number >> 10, number >> 5, number].map(|bits| (bits & 0x1f) as u8);
    let letter = |bits: u8| (1..=26).contains(&bits).then(|| char::from(b'@' + bits));
    letters.into_iter().map(letter).collect()
}

/// The text in the first description of this kind that has any.
fn text(data: &[u8; LENGTH], kind: u8) -> Option<String> {
    DESCRIPTIONS.iter().find_map(|start| {
        let description = &data[*start..*start + 18];
        if description[..3] != [0; 3] || description[3] != kind {
            return None;
        }
        let bytes = description[5..].split(|byte| *byte == b'\n').next()?;
        let is_shown = |byte: &&u8| byte.is_ascii_graphic() || **byte == b' ';
        let text: String = bytes
            .iter()
            .filter(is_shown)
            .copied()
            .map(char::from)
            .collect();
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    })
}

#[cfg(test)]
#[path = "edid_tests.rs"]
mod tests;
