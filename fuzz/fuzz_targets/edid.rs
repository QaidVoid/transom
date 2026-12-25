//! Reads what a monitor could say about itself.
#![no_main]

#[path = "../../crates/transom/src/edid.rs"]
mod edid;

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    if let Some(monitor) = edid::Monitor::read(bytes) {
        let texts = [monitor.make, monitor.model, monitor.serial];
        for text in texts.iter().flatten() {
            assert!(!text.is_empty() && !text.contains(|it: char| it.is_control()));
        }
    }
});
