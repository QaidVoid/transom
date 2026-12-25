//! Loads and checks the configuration, and runs the hooks and layouts written
//! in it.
//!
//! The configuration is a Stav program. Its schema, with every setting, its
//! default and its range, is the file `prelude.stav` of this crate.

mod action;
mod binds;
mod clipboard;
mod config;
mod cursor;
mod describe;
mod devices;
mod dragging;
mod keyboard;
mod keys;
mod load;
mod matcher;
mod notices;
mod outputs;
mod privacy;
mod rules;
mod schema;
mod starter;
mod written;

pub use binds::{Bind, Binds, Command, Mode, Start};
pub use clipboard::Clipboard;
pub use config::{Config, Program, Protocol, SandboxGrant};
pub use cursor::Cursor;
pub use describe::Topic;
pub use devices::{
    Acceleration, ClickMethod, DeviceKind, DeviceKinds, DeviceSettings, Devices, MouseButton,
    ScrollMethod, TapButtons,
};
pub use dragging::Dragging;
pub use keyboard::{Keyboard, KeyboardLayout, LayoutChoice};
pub use keys::{Modifiers, Stroke, Trigger};
pub use load::{Invalid, Mistake, action, interface, load, load_with};
pub use matcher::{Answer, Held, Matcher, Press, Repeat};
pub use notices::Notices;
pub use outputs::{Gpu, OutputChange, OutputMode, OutputPosition, OutputSettings};
pub use privacy::{HideAs, HideFrom, PanelRules, Privacy};
pub use rules::{Decorations, FocusRequests, Identity, Live, Matching, Opening, Rules, Situation};
pub use starter::starter;
pub use transom_ipc::Turn;
pub use written::Written;
pub use xkbcommon::xkb::Keysym;
