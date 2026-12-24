//! Runs the compositor without a display, together with scripted clients.
//!
//! Everything happens on the thread of the test and on a virtual clock, so a
//! test gives the same result every time. Clients connect through socket
//! pairs, and nothing here looks for a display, a session bus or a runtime
//! directory.

mod client;
mod harness;
mod keyboard;

pub use client::{Client, Configure, GpuBuffer, GpuMemory, Sighting, Window};
pub use harness::{ClientId, Harness};
pub use keyboard::{KeyEvent, KeyModifiers};
pub use transom::gl::Device;
pub use transom::headless::{Counts, Picture, VirtualOutput};
pub use transom::trust::Source;
pub use transom_core::OutputId;
