//! Gives the model random inputs of every kind.
#![no_main]

#[path = "../../crates/transom-core/tests/random/mod.rs"]
mod random;

use arbitrary::Unstructured;

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    let _ = random::run(&mut Unstructured::new(bytes));
});
