//! The compositor, as a library that the binary and the test harness share.

mod backend;
pub mod compositor;
mod feedback;
pub mod gl;
pub mod headless;
mod keyboard;
pub mod log;
mod memory;
mod nested;
mod programs;
mod render;
mod scene;
mod schedule;
mod screen;
pub mod session;
mod socket;
mod transaction;
pub mod trust;
mod windows;
