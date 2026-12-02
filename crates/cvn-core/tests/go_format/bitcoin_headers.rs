//! The Go program's tests of following Bitcoin's headers
//! (bitcoin_headers_test.go), translated.

use crate::common::network;
use cvn_core::bitcoin::{
    BITCOIN_START_HEIGHT, compact_from_target, compact_target, next_bitcoin_bits,
};
use cvn_core::network::Network;

/// The rule for a new target, against the cases Bitcoin's own software is
/// tested with (pow_tests.cpp): an ordinary change, the easiest target never
/// being passed, and the two limits of a factor of four.
///
/// Go: TestBitcoinTargetChangesAsBitcoinsDoes
#[test]
fn bitcoin_target_changes_as_bitcoins_does() {
    // Name, the last target, the dates of the period's first and last
    // blocks, the target Bitcoin gives, and which blocks they were.
    let cases: [(&str, u32, i64, i64, u32, &str); 4] = [
        (
            "an ordinary change",
            0x1d00ffff,
            1261130161,
            1262152739,
            0x1d00d86a,
            "blocks 30,240 to 32,255",
        ),
        (
            "never easier than the easiest",
            0x1d00ffff,
            1231006505,
            1233061996,
            0x1d00ffff,
            "blocks 0 to 2,015",
        ),
        (
            "at most four times harder",
            0x1c05a3f4,
            1279008237,
            1279297671,
            0x1c0168fd,
            "blocks 66,528 to 68,543",
        ),
        (
            "at most four times easier",
            0x1c387f6f,
            1263163443,
            1269211443,
            0x1d00e1fd,
            "blocks 44,352 to 46,367",
        ),
    ];
    for (name, last_bits, first, last, expected, first_height_note) in cases {
        let got = next_bitcoin_bits(last_bits, first, last);
        assert_eq!(
            got, expected,
            "{name} ({first_height_note}): got {got:08x}, Bitcoin gives {expected:08x}"
        );
    }
    // Writing a target compactly and reading it back gives the same thing.
    for bits in [
        0x1d00ffff_u32,
        0x1701e5ac,
        0x17021673,
        0x1b0404cb,
        0x207fffff,
        0x1c05a3f4,
    ] {
        let target = compact_target(bits);
        assert!(
            target
                .as_ref()
                .is_some_and(|target| compact_from_target(target) == bits),
            "{bits:08x} does not survive being read and written"
        );
    }
}

/// A launch network must be anchored after the block fixed in the software,
/// or its nodes could not count up to the height and would fall back on
/// asking block explorers.
///
/// Go: TestScheduledNetworksStartAfterTheFixedBitcoinBlock
#[test]
fn scheduled_networks_start_after_the_fixed_bitcoin_block() {
    // The Go test clears CVN_DEVNET_ANCHOR_HEIGHT first; the Rust code reads
    // no settings from the environment, so there is nothing to clear.
    for name in Network::known_names() {
        let height = network(name).anchor.bitcoin_height;
        assert!(
            !(height > 0 && height <= BITCOIN_START_HEIGHT),
            "{name} starts from Bitcoin block {height}, which is not after the fixed block {BITCOIN_START_HEIGHT}: move the fixed block back or the start forward"
        );
    }
}
