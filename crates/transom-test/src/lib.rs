//! Runs the compositor without a display, together with scripted clients.
//!
//! Everything happens on the thread of the test and on a virtual clock, so a
//! test gives the same result every time. Clients connect through socket
//! pairs, and nothing here looks for a display, a session bus or a runtime
//! directory.

mod client;
mod harness;
mod keyboard;
mod pointer;

pub use client::{Client, Configure, GpuBuffer, GpuMemory, Popup, Position, Sighting, Window};
pub use harness::{ClientId, Harness};
pub use keyboard::{KeyEvent, KeyModifiers};
pub use pointer::{Place, PointerEvent};
pub use transom::gl::Device;
pub use transom::headless::{Counts, Picture, Scroll, ScrollAxis, ScrollSource, VirtualOutput};
pub use transom::trust::Source;
pub use transom_core::OutputId;
pub use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape;
pub use wayland_protocols::xdg::shell::client::xdg_positioner::{
    Anchor, ConstraintAdjustment, Gravity,
};
pub use wayland_protocols::xdg::shell::client::xdg_toplevel::ResizeEdge;
