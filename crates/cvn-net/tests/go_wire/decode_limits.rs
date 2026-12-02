//! Translated from decode_limits_test.go: one test, the one about a frame that
//! never arrives. The others of that file are about decoding JSON and are not
//! about the wire.

use std::io::Write;
use std::net::Shutdown;
use std::thread;

use cvn_net::wire::{MAX_PAYLOAD_FRAME_SIZE, read_frame};

use crate::common::{allocated_while, pipe, read_frame_from, read_within, written};

// A frame's stated size used to be set aside in full before any of it
// arrived: 36 bytes from a stranger held 2 MB for up to 30 seconds. Now the
// space grows with what arrives.
//
// The Go test reads what the whole program allocated (`runtime.MemStats`).
// Here the allocations of the reading thread are counted (`allocated_while`,
// in `common.rs`): the reading is done on that thread, so it is the same
// reading, without the allocations of other threads.
/// Go: `TestAFrameThatNeverArrivesHoldsLittle`.
#[test]
fn a_frame_that_never_arrives_holds_little() {
    let mut header = vec![0u8; 36];
    header[..4].copy_from_slice(&(MAX_PAYLOAD_FRAME_SIZE as u32).to_be_bytes());
    let (mut far, near) = pipe();
    let writer = thread::spawn(move || {
        let mut near = near;
        let _ = near.write_all(&header);
        let _ = near.shutdown(Shutdown::Both);
    });
    read_within(&far, 5);
    let mut result = None;
    let used = allocated_while(|| result = Some(read_frame(&mut far)));
    assert!(
        result.expect("the frame was read").is_err(),
        "a frame that never arrived was read"
    );
    assert!(
        used <= 256 << 10,
        "a frame stating {MAX_PAYLOAD_FRAME_SIZE} bytes and sending none allocated {} KB",
        used >> 10
    );
    drop(far);
    writer.join().expect("the writer ends");

    // A frame that does arrive in full still reads back exactly.
    let sent = written(&vec![b'x'; MAX_PAYLOAD_FRAME_SIZE]);
    let frame = read_frame_from(sent).unwrap_or_else(|error| {
        panic!("a frame at the limit did not read back: {error}");
    });
    assert_eq!(
        frame.payload.len(),
        MAX_PAYLOAD_FRAME_SIZE,
        "a frame at the limit read back as {} bytes",
        frame.payload.len()
    );
}
