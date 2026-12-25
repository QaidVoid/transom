//! For whom a picture of the session is made, and what these may see.

use transom_config::{HideAs, HideFrom, Privacy};

/// Who looks at a picture of an output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Viewer {
    /// The user in front of the monitor.
    Display,
    /// A program that gets pictures. Nobody knows what it does with them.
    Stream,
    /// The user who takes a picture with Transom itself.
    Screenshot,
}

/// How something looks for a viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Look {
    /// As it is.
    Open,
    /// As a plain area of the same size.
    Boxed,
    /// As if it was not there.
    Missing,
}

/// The color of a plain area that hides something.
pub(crate) const BOX: [f32; 4] = [0.12, 0.12, 0.14, 1.0];

impl Viewer {
    pub(crate) fn look(self, privacy: Privacy) -> Look {
        let is_hidden = match self {
            Self::Display => false,
            Self::Stream => privacy.hide_from != HideFrom::Nobody,
            Self::Screenshot => privacy.hide_from == HideFrom::Captures,
        };
        match (is_hidden, privacy.hide_as) {
            (false, _) => Look::Open,
            (true, HideAs::Box) => Look::Boxed,
            (true, HideAs::Nothing) => Look::Missing,
        }
    }
}
