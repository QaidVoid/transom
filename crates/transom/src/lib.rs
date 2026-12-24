//! The compositor, as a library that the binary and the test harness share.

mod backend;
pub mod compositor;
mod feedback;
pub mod gl;
pub mod headless;
pub mod log;
mod memory;
mod nested;
mod programs;
mod render;
mod schedule;
mod screen;
pub mod session;
mod socket;
pub mod trust;
mod windows;
