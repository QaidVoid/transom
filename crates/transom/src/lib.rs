//! The compositor, as a library that the binary and the test harness share.

mod backend;
pub mod compositor;
mod cursor;
mod cursor_theme;
mod drag;
mod feedback;
pub mod gl;
pub mod headless;
mod keyboard;
mod layers;
pub mod log;
mod memory;
mod nested;
mod pointer;
mod popups;
mod presses;
mod programs;
mod render;
mod scene;
mod schedule;
mod screen;
pub mod session;
mod socket;
mod targets;
mod transaction;
pub mod trust;
mod windows;
