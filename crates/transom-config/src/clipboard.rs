//! How copying and pasting works.

use serde::Deserialize;

/// The settings of the clipboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clipboard {
    /// Whether text can be pasted that is only selected.
    #[serde(rename = "primary")]
    pub has_primary: bool,
    /// Whether copied content outlives the program that it came from.
    pub keep: bool,
}
