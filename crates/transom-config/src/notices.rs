//! What Transom itself shows on the screen.

use serde::Deserialize;

/// The settings of what Transom shows without being asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Notices {
    /// Whether mistakes in the configuration are shown.
    pub mistakes: bool,
}
