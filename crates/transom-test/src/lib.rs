//! Runs the compositor without a display, together with scripted clients.
//!
//! Everything happens on the thread of the test and on a virtual clock, so a
//! test gives the same result every time. Clients connect through socket
//! pairs, and nothing here looks for a display, a session bus or a runtime
//! directory.

mod activation;
mod any;
mod arrangements;
mod carry;
mod client;
mod clipboard;
mod colors;
mod constraints;
mod harness;
mod hostile;
mod input_method;
mod keyboard;
mod locker;
mod outputs;
mod pointer;
mod power;
mod recorder;
mod relations;
mod shots;
mod sleeper;
mod taskbar;
mod virtual_input;

pub use any::any;
pub use arrangements::{HeadInfo, HeadWish, Plan, PlanAnswer};
pub use carry::CarryEvent;
pub use client::{
    Client, Configure, GpuBuffer, GpuMemory, MemoryOffer, Panel, PanelWish, Popup, Position,
    Sighting, Timeline, Window,
};
pub use clipboard::{Board, Copied, Pasted, Written};
pub use colors::ColorControl;
pub use constraints::{Hold, HoldKind, Movement};
pub use harness::{ClientId, Harness};
pub use hostile::{Argument, Hostile};
pub use input_method::{Field, MethodEvent};
pub use keyboard::{KeyEvent, KeyModifiers};
pub use locker::{Cover, LockAnswer};
pub use pointer::{Place, PointerEvent};
pub use power::{PowerEvent, PowerSwitch};
pub use recorder::{Recorded, Recording, RecordingMistake, Subject, Terms};
pub use relations::ForeignParent;
pub use shots::{Part, Shot, ShotAnswer};
pub use sleeper::{Inhibitor, Notice};
pub use taskbar::{ListedWindow, ListedWorkspace, NamedWindow, WorkspaceGroup};
pub use transom::gl::Device;
pub use transom::headless::{
    Counts, Fate, Picture, Scroll, ScrollAxis, ScrollSource, Viewer, VirtualMonitor, VirtualOutput,
};
pub use transom::trust::Source;
pub use transom_core::OutputId;
pub use virtual_input::{VirtualKeyboard, VirtualPointer, keymap_of};
pub use wayland_client::protocol::wl_output::Transform;
pub use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape;
pub use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::{
    ContentHint, ContentPurpose,
};
pub use wayland_protocols::xdg::shell::client::xdg_positioner::{
    Anchor, ConstraintAdjustment, Gravity,
};
pub use wayland_protocols::xdg::shell::client::xdg_toplevel::ResizeEdge;
pub use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer,
    zwlr_layer_surface_v1::{Anchor as Edges, KeyboardInteractivity},
};
