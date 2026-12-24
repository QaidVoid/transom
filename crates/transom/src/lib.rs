//! The compositor, as a library that the binary and the test harness share.

mod backend;
pub mod compositor;
pub mod gl;
pub mod headless;
pub mod log;
mod nested;
mod programs;
mod render;
pub mod session;
mod socket;
