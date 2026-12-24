//! How the pointer looks and when it hides.

use std::time::Duration;

use serde::Deserialize;

/// The settings of the picture that shows where the pointer is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cursor {
    /// The name of its theme. Without one, the environment decides.
    pub theme: Option<String>,
    /// Its size in logical pixels. Without one, the environment decides.
    pub size: Option<u16>,
    /// Whether it hides while a window gets keys.
    pub hide_when_typing: bool,
    /// How long it stays visible without being used, or for ever.
    pub hide_after: Option<Duration>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Source {
    theme: Option<String>,
    size: Option<u16>,
    hide_when_typing: bool,
    hide_after_ms: Option<u64>,
}

impl From<Source> for Cursor {
    fn from(source: Source) -> Self {
        Self {
            theme: source.theme,
            size: source.size,
            hide_when_typing: source.hide_when_typing,
            hide_after: source.hide_after_ms.map(Duration::from_millis),
        }
    }
}
