//! Loads and checks the configuration, and runs the hooks and layouts written
//! in it.
//!
//! The configuration is a Stav program. Its schema, with every setting, its
//! default and its range, is the file `prelude.stav` of this crate.

mod action;
mod config;
mod load;
mod schema;

pub use config::{Config, Program, Protocol};
pub use load::{Invalid, load, load_in_background};
