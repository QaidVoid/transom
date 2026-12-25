//! Reads what a program could send as a request.
#![no_main]

use transom_ipc::Request;

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| {
    let Ok(request) = serde_json::from_slice::<Request>(bytes) else {
        return;
    };
    if let Request::Do { action, .. } = &request {
        let _ = action.check();
    }
    let text = serde_json::to_vec(&request).expect("a request can be written");
    let again = serde_json::from_slice(&text).expect("what was written can be read");
    assert_eq!(request, again);
});
