//! The Go program's tests of the first block and its anchor (genesis_test.go),
//! translated.

use crate::common::network;
use cvn_core::bitcoin::parse_bitcoin_header;
use cvn_core::block::block_hash;
use cvn_core::difficulty::BITCOIN_CLOCK_ALLOWANCE;
use cvn_core::network::{Anchor, Network};

// Two real Bitcoin block headers, used as examples of an anchor.

/// Bitcoin block 800,000, mined 24 July 2023.
const TEST_HEADER_A: &str = "00601d3455bb9fbd966b3ea2dc42d0c22722e4c0c1729fad17210100000000000000000055087fab0c8f3f89f8bcfd4df26c504d81b0a88e04907161838c0c53001af09135edbd64943805175e955e06";
const TEST_HEADER_HASH: &str = "00000000000000000002a7c4c1e48d76c5a37902165a270156b7a8d72728a054";
const TEST_HEADER_TIME: i64 = 1_690_168_629;
/// The genesis block is dated two hours before its Bitcoin block.
const TEST_GENESIS_TIME: i64 = TEST_HEADER_TIME - BITCOIN_CLOCK_ALLOWANCE;
/// Bitcoin block 800,001.
const TEST_HEADER_B: &str = "00a0012054a02827d7a8b75601275a160279a3c5768de4c1c4a702000000000000000000394ddc6a5de035874cfa22167bfe923953187b5a19fbb84e186dea3c78fd871c9bedbd6494380517f5c93c8c";
const TEST_HEADER_B_HASH: &str = "00000000000000000000e26b239cf19ec7ace5edd9694d51a3f6933247720947";
/// Bitcoin's very first block: a real header, but with almost no work by the
/// standard of any recent block.
const BITCOIN_FIRST_HEADER: &str = "0100000000000000000000000000000000000000000000000000000000000000000000003ba3edfd7a7b12b27ac72c3e67768f617fc81bc3888a51323a9fb8aa4b1e5e4a29ab5f49ffff001d1dac2b7c";

/// Turns the settings into a network that, like a real launch, names a
/// Bitcoin block whose header is not known yet (Go: `asLaunchNetwork`).
fn as_launch_network(network: &mut Network) {
    network.name = "launch-test".to_string();
    network.anchor = Anchor {
        bitcoin_height: 800_000,
        ..Anchor::default()
    };
    network.genesis_timestamp = 0;
}

/// Go: TestBitcoinHeaderIsCheckedAndRead
#[test]
fn bitcoin_header_is_checked_and_read() {
    let read = parse_bitcoin_header(TEST_HEADER_A);
    assert_eq!(
        read.as_ref().map(|(hash, time)| (hash.as_str(), *time)),
        Ok((TEST_HEADER_HASH, TEST_HEADER_TIME)),
        "block 800,000 was not read as hash {TEST_HEADER_HASH}, time {TEST_HEADER_TIME}"
    );
    let read = parse_bitcoin_header(&format!("  {}\r\n", TEST_HEADER_B.to_uppercase()));
    assert_eq!(
        read.as_ref().map(|(hash, _)| hash.as_str()),
        Ok(TEST_HEADER_B_HASH),
        "a header in capitals with stray spaces should be read the same"
    );
    let mut one_digit_changed = format!("{}f{}", &TEST_HEADER_A[..100], &TEST_HEADER_A[101..]);
    if TEST_HEADER_A.as_bytes()[100] == b'f' {
        one_digit_changed = format!("{}e{}", &TEST_HEADER_A[..100], &TEST_HEADER_A[101..]);
    }
    let bad = [
        ("with one digit changed", one_digit_changed),
        ("too short", TEST_HEADER_A[..159].to_string()),
        ("too long", format!("{TEST_HEADER_A}0")),
        ("not hex", format!("{}g", &TEST_HEADER_A[..159])),
        ("empty", String::new()),
        ("a block hash", TEST_HEADER_HASH.to_string()),
        ("the first Bitcoin block", BITCOIN_FIRST_HEADER.to_string()),
        ("all zeros", "0".repeat(160)),
    ];
    for (name, value) in bad {
        let read = parse_bitcoin_header(&value);
        assert!(
            read.is_err(),
            "a header {name} was accepted (hash {:?})",
            read.map(|(hash, _)| hash)
        );
    }
}

/// The anchor decides the genesis block, and the genesis block decides the
/// RandomX key for the first blocks. So before the anchor exists, nobody can
/// build the genesis block, mine on it, or even prepare to.
///
/// Go: TestAnchorDecidesTheGenesisBlockAndTheFirstKey
#[test]
fn anchor_decides_the_genesis_block_and_the_first_key() {
    let mut network = network("devnet");
    as_launch_network(&mut network);

    network
        .use_anchor_header(TEST_HEADER_A)
        .expect("the first anchor is taken");
    let genesis_a = network.genesis_block();
    network
        .use_anchor_header(TEST_HEADER_B)
        .expect("the second anchor is taken");
    let genesis_b = network.genesis_block();

    assert_ne!(
        genesis_a.hash, genesis_b.hash,
        "two different anchors gave the same genesis block"
    );
    assert!(
        genesis_a.guard_matrix.contains(TEST_HEADER_HASH)
            && genesis_a.guard_matrix.contains("Bitcoin block 800000"),
        "the anchor is not written in the genesis header: {:?}",
        genesis_a.guard_matrix
    );
    // The genesis block is dated by the Bitcoin block, not by the software.
    assert!(
        genesis_a.timestamp == TEST_GENESIS_TIME
            && genesis_a.transactions[0].timestamp == TEST_GENESIS_TIME,
        "the genesis block is dated {}; the anchor block less two hours is {TEST_GENESIS_TIME}",
        genesis_a.timestamp
    );
    assert_eq!(
        genesis_a.hash,
        block_hash(&network, &genesis_a),
        "the genesis identifier does not cover its header"
    );
    let mut altered = genesis_a.clone();
    altered.guard_matrix = altered
        .guard_matrix
        .replacen(TEST_HEADER_HASH, TEST_HEADER_B_HASH, 1);
    assert_ne!(
        block_hash(&network, &altered),
        genesis_a.hash,
        "the anchor can be changed without changing the genesis identifier"
    );
    let mut redated = genesis_a.clone();
    redated.timestamp += 1;
    assert_ne!(
        block_hash(&network, &redated),
        genesis_a.hash,
        "the genesis date can be changed without changing the genesis identifier"
    );
    for genesis in [&genesis_a, &genesis_b] {
        for output in genesis.transactions[0].outputs.iter() {
            assert_eq!(
                output.amount.units(),
                0,
                "the genesis block pays {} units; it must pay nothing",
                output.amount.units()
            );
        }
    }
    assert!(
        network.pow_key_height(1) == 0 && network.pow_key_height(network.key_lag_blocks + 1) == 0,
        "the first blocks must be keyed by the genesis block"
    );
}
