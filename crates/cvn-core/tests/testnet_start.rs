//! When the CVN Testnet starts.
//!
//! Its first block is tied to Bitcoin block 982,000, and the header of
//! that block must carry a date of 20 December 2026 or later: the day the
//! height was written into this program. A header is not tied to its
//! height by anything else, so the date is what keeps a block mined before
//! the height was named from being passed off as the start.
//!
//! The Go program never named a start. What is held to its answers keeps
//! the network without one.

use cvn_core::genesis::AnchorError;
use cvn_core::network::{Anchor, Network};

/// The Bitcoin block the CVN Testnet starts from.
const START: i64 = 981_390;
/// 20 December 2026, 00:00 UTC, in seconds since 1970.
const EARLIEST: i64 = 1_797_724_800;

/// Bitcoin block 980,840, mined on 19 December 2026 at 20:17:49 UTC: the
/// last evening before the height was named.
const HEADER_OF_THE_DAY_BEFORE: &str = "0080b7231a7eacdf965995f5f9a5fe04cb10646bfc0558051983010000000000000000002d919cb8024e8467eaac98024a9efe6a5f68bf72a80fedad6b80443d61124a736de6266b091702175973ddb3";
/// Bitcoin block 980,867, mined on 20 December 2026 at 02:55:29 UTC.
const HEADER_OF_THE_DAY: &str = "0020172857bb32a79c7ecda1422bbabc00d91513d9571c02b74d01000000000000000000c9f9f9501b0f6c4cbca21593ef6c08051435c252da87a764df643b7ad65cbbc8a143276b09170217692611e3";
const DATE_OF_THE_DAY: i64 = 1_797_735_329;

#[test]
fn the_cvn_testnet_starts_from_bitcoin_block_982000_and_no_earlier_than_20_december_2026() {
    let want = Anchor {
        bitcoin_height: START,
        not_before: EARLIEST,
        ..Anchor::default()
    };
    assert_eq!(Network::cvn_testnet().anchor, want);
    // With no network named it is the CVN Testnet, under every name.
    for name in ["", "cvn_testnet", "cvn-testnet", "CVN Testnet"] {
        assert_eq!(
            Network::named(name).expect("a network").anchor,
            want,
            "{name:?}"
        );
    }
    // The date is a whole day, and the day is the 20th of December 2026.
    assert_eq!(EARLIEST % 86_400, 0);
    assert_eq!(EARLIEST / 86_400, 20_807);
}

#[test]
fn the_cvn_testnet_has_no_first_block_until_the_bitcoin_block_is_known() {
    let network = Network::cvn_testnet();
    assert!(network.anchor.is_required());
    assert!(network.anchor.bitcoin_header.is_empty());
    assert!(network.anchor.bitcoin_hash.is_empty());
    assert_eq!(network.genesis_timestamp, 0);
}

#[test]
fn a_bitcoin_block_of_the_day_before_the_height_was_named_cannot_start_the_cvn_testnet() {
    let mut network = Network::cvn_testnet();
    let refused = network
        .use_anchor_header(HEADER_OF_THE_DAY_BEFORE)
        .expect_err("a block mined before the height was named");
    assert_eq!(
        refused,
        AnchorError::BeforeTheAnnouncement {
            height: START,
            hash: "0000000000000000000094f7aa0e30e516a201fffb568c3874c33f2d7c2ee2f7".to_string(),
        }
    );
    // Nothing of it is kept.
    assert_eq!(network, Network::cvn_testnet());
}

#[test]
fn a_bitcoin_block_of_the_day_the_height_was_named_dates_the_first_block_two_hours_before_it() {
    let mut network = Network::cvn_testnet();
    network
        .use_anchor_header(HEADER_OF_THE_DAY)
        .expect("a block mined after the height was named");
    assert_eq!(
        network.anchor.bitcoin_hash,
        "000000000000000000020b8aedf8b9ccd2de146a35c16041ded4895e474305e8"
    );
    assert_eq!(network.genesis_timestamp, DATE_OF_THE_DAY - 7_200);
    assert_eq!(
        network.genesis_statement(),
        "CVN genesis | network cvn_testnet | Bitcoin block 981390 | 000000000000000000020b8aedf8b9ccd2de146a35c16041ded4895e474305e8"
    );
}

#[test]
fn what_is_held_to_the_go_program_keeps_the_cvn_testnet_without_a_start() {
    let unscheduled = Anchor {
        unscheduled: true,
        ..Anchor::default()
    };
    assert_eq!(Network::cvn_testnet_as_go().anchor, unscheduled);
    assert_eq!(
        Network::named_as_go("cvn_testnet")
            .expect("a network")
            .anchor,
        unscheduled
    );
    // The development network is as it was either way.
    assert_eq!(Network::devnet().anchor, Network::devnet_as_go().anchor);
}

#[test]
fn the_rules_of_the_cvn_testnet_are_on_from_its_first_block_as_before() {
    let network = Network::cvn_testnet();
    assert_eq!(network.initial_difficulty, 2_500_000);
    assert_eq!(network.plain_sizes_from, Some(1));
    assert_eq!(network.published_randomx_from, Some(1));
    assert_eq!(network.transactions_root_from, Some(1));
    assert_eq!(network.shared_addresses_from, Some(1));
}
