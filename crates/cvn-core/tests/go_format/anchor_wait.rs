//! The Go program's test of the work an anchor header must carry
//! (anchor_wait_test.go), translated.

use cvn_core::bitcoin::{
    BITCOIN_ANCHOR_EASIEST_BITS, parse_bitcoin_header, parse_bitcoin_header_with_limit,
};

/// Bitcoin block 800,000, mined 24 July 2023.
const TEST_HEADER_A: &str = "00601d3455bb9fbd966b3ea2dc42d0c22722e4c0c1729fad17210100000000000000000055087fab0c8f3f89f8bcfd4df26c504d81b0a88e04907161838c0c53001af09135edbd64943805175e955e06";

/// A header must carry about as much work as a current Bitcoin block: one
/// that merely meets an easy target it states itself is not a Bitcoin block.
///
/// Go: TestAnchorHeaderMustCarryBitcoinsWork
#[test]
fn anchor_header_must_carry_bitcoins_work() {
    assert_eq!(
        BITCOIN_ANCHOR_EASIEST_BITS, 0x170859cc,
        "the easiest accepted Bitcoin target changed: {BITCOIN_ANCHOR_EASIEST_BITS:#x}"
    );
    // The test header is a real Bitcoin block of July 2023, within the limit.
    let read = parse_bitcoin_header(TEST_HEADER_A);
    assert!(
        read.is_ok(),
        "a real Bitcoin header was refused: {:?}",
        read.err()
    );
    // With the limit set where Bitcoin stood later, the same header states a
    // target that is too easy, exactly as a smaller chain's header would.
    // (The Go test puts the later limit in a shared variable for the length
    // of the test; here it is handed to the check.)
    let read = parse_bitcoin_header_with_limit(TEST_HEADER_A, 0x17021673);
    assert!(
        read.as_ref()
            .is_err_and(|error| error.to_string().contains("far less work")),
        "a header stating too easy a target was accepted: {read:?}"
    );
}
