//! Translated from fuzz_frame_test.go.
//!
//! Go's fuzzer (`FuzzAFrameFromAnyPeerIsReadSafely`) cannot be carried over as
//! it is: it hands the checks bytes that the Go toolchain's fuzzing engine
//! makes up, steered by what code the bytes reach, and keeps the ones that
//! failed. This is one ordinary test that runs the fuzz function's checks
//! (`check`, below: every one of them) on the seven inputs the Go test adds
//! with `f.Add`, and then on 30,000 made-up inputs from a small generator
//! written here, with a fixed starting number so that a failure repeats. The
//! generator mixes random bytes of random length (0 to 200), frames that are
//! whole, frames cut short or with bytes left over, a stated length of a few
//! bytes followed by a random tail, and a stated length that is random and
//! often over the limit. It is not steered by anything, so it finds less
//! than a fuzzer that runs for long; the inputs are not Go's.
//!
//! The bytes are read from memory (`std::io::Cursor`) and not from a
//! connection, so that the test is fast. Go hands them over a connection
//! (`readFrameFrom`); what is read is the same.

use cvn_net::wire::{FrameError, MAX_PAYLOAD_FRAME_SIZE, looks_like, read_frame};

use crate::common::{describe, in_memory, key, written};

/// A small generator (SplitMix64), written here so that the numbers are the
/// same on every machine and every run.
struct Numbers(u64);

impl Numbers {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A number from 0 to `most`, both included.
    fn up_to(&mut self, most: u64) -> u64 {
        self.next() % (most + 1)
    }

    fn bytes(&mut self, count: u64) -> Vec<u8> {
        (0..count).map(|_| self.next() as u8).collect()
    }
}

/// A made-up input. `kind` says which of several shapes it has.
fn made_up(numbers: &mut Numbers, kind: u64) -> Vec<u8> {
    match kind {
        // Random bytes of random length.
        0 => {
            let length = numbers.up_to(200);
            numbers.bytes(length)
        }
        // A whole frame, sometimes with bytes left over.
        1 => {
            let stated = numbers.up_to(100);
            let mut data = (stated as u32).to_be_bytes().to_vec();
            data.extend(numbers.bytes(32));
            data.extend(numbers.bytes(stated));
            if numbers.up_to(2) == 0 {
                let extra = numbers.up_to(10);
                data.extend(numbers.bytes(extra));
            }
            data
        }
        // A frame cut short at a random place.
        2 => {
            let stated = numbers.up_to(100);
            let mut data = (stated as u32).to_be_bytes().to_vec();
            data.extend(numbers.bytes(32));
            data.extend(numbers.bytes(stated));
            let cut = numbers.up_to(data.len() as u64);
            data.truncate(cut as usize);
            data
        }
        // A short stated length and a random tail.
        3 => {
            let stated = numbers.up_to(100);
            let mut data = (stated as u32).to_be_bytes().to_vec();
            let tail = numbers.up_to(200);
            data.extend(numbers.bytes(tail));
            data
        }
        // Any stated length, over the limit more often than not.
        _ => {
            let stated = if numbers.up_to(1) == 0 {
                MAX_PAYLOAD_FRAME_SIZE as u32 + 1 + numbers.up_to(1 << 20) as u32
            } else {
                numbers.next() as u32
            };
            let mut data = stated.to_be_bytes().to_vec();
            let tail = numbers.up_to(100);
            data.extend(numbers.bytes(tail));
            data
        }
    }
}

/// The checks of the Go fuzz function on one input. `label` says where the
/// input came from, for the failure message.
fn check(label: &str, data: &[u8]) {
    let result = read_frame(&mut in_memory(data));

    if data.len() < 4 {
        assert!(
            result.is_err(),
            "{label}: {} bytes were read as a whole frame",
            data.len()
        );
    } else {
        let stated = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
        if stated as usize > MAX_PAYLOAD_FRAME_SIZE {
            match &result {
                Err(FrameError::TooLarge { header, length }) if *length == stated => {
                    // logged for every such sender, so it must not panic either
                    let _ = looks_like(*header);
                }
                other => {
                    panic!(
                        "{label}: a stated length of {stated}, over the limit, gave {}",
                        describe(other)
                    )
                }
            }
        } else if data.len() < 36 + stated as usize {
            assert!(
                result.is_err(),
                "{label}: a frame stating {stated} bytes was accepted from {}",
                data.len()
            );
        } else {
            let frame = result.unwrap_or_else(|error| {
                panic!("{label}: a complete frame of {stated} bytes was refused: {error}")
            });
            assert!(
                frame.signature[..] == data[4..36]
                    && frame.payload == data[36..36 + stated as usize],
                "{label}: the frame read back is not the bytes that were sent"
            );
        }
    }

    // The same bytes, sent properly as a message, come back unchanged.
    if data.len() > MAX_PAYLOAD_FRAME_SIZE {
        return;
    }
    let sent = written(data);
    let frame = read_frame(&mut in_memory(&sent))
        .unwrap_or_else(|error| panic!("{label}: a frame the writer made was refused: {error}"));
    assert!(
        frame.payload == data,
        "{label}: a message did not read back as it was written"
    );
    assert!(
        key().verifies(&frame.payload, &frame.signature),
        "{label}: a message this node signed failed its own signature check"
    );
}

// FuzzAFrameFromAnyPeerIsReadSafely gives readFrame, the first thing every
// message from another node meets, whatever bytes the fuzzer can think of.
// It must never panic, must refuse a stated length over the limit before
// reading further, must refuse a frame cut short, and must hand back exactly
// the bytes that were sent. Anything writeFrame writes must read back
// unchanged and with a good signature.
/// Go: `FuzzAFrameFromAnyPeerIsReadSafely`.
#[test]
fn fuzz_a_frame_from_any_peer_is_read_safely() {
    // The seven inputs the Go test adds with `f.Add`.
    let valid = written(br#"BLOCK_ANNOUNCE:{"height":7,"hash":"00"}"#);
    let over = (MAX_PAYLOAD_FRAME_SIZE as u32 + 1).to_be_bytes().to_vec(); // one byte over the limit
    let mut at_limit = vec![0u8; 36]; // exactly at the limit, then nothing
    at_limit[..4].copy_from_slice(&(MAX_PAYLOAD_FRAME_SIZE as u32).to_be_bytes());
    let seeds: [(&str, Vec<u8>); 7] = [
        ("a valid frame", valid),
        ("nothing at all", vec![]),
        ("shorter than its length says", vec![0, 0, 0, 5, b'h']),
        (
            "a web request",
            b"GET / HTTP/1.1\r\nHost: x\r\n\r\n".to_vec(),
        ),
        ("a TLS hello", vec![0x16, 0x03, 0x01, 0x02, 0x00]),
        ("one byte over the limit", over),
        ("exactly at the limit", at_limit),
    ];
    for (name, data) in &seeds {
        check(&format!("seed ({name})"), data);
    }

    // Made-up inputs, from a fixed starting number.
    let mut numbers = Numbers(0x0c0f_fee0_1234_5678);
    for index in 0..30_000u64 {
        let data = made_up(&mut numbers, index % 5);
        check(
            &format!("made-up input {index} (kind {})", index % 5),
            &data,
        );
    }
}
