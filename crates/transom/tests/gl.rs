//! Renderers on the processor.

use std::{hint, sync::mpsc, thread};

use transom::gl::{self, Device};

/// One renderer is given up at about the moment at which another one is asked
/// for.
#[test]
fn a_renderer_begins_while_another_one_ends() {
    for round in 0..150 {
        let (ready, begin) = mpsc::channel();
        let old = thread::spawn(move || {
            let device = Device::software().expect("software GL is installed");
            let old = gl::renderer(&device).expect("the renderer can be created");
            ready.send(()).expect("the test waits for this");
            drop(old);
        });
        begin.recv().expect("the other renderer exists");
        for _ in 0..round * 200 {
            hint::spin_loop();
        }
        let device = Device::software().expect("software GL is installed");
        if let Err(error) = gl::renderer(&device) {
            panic!("round {round}: {error}");
        }
        old.join().expect("the old renderer ended well");
    }
}
