//! Translated from `peer_standing_test.go`.
//!
//! These tests are of what a node holds against the addresses it deals with,
//! and what it lets an address earn (`standing.rs` and `places.rs`). None of
//! it is a rule of the chain. What matters is that a sender is blamed only
//! for what no honest node sends.
//!
//! Left out whole, because they need something not ported:
//!
//! - `TestABlockThatCarriesItsWorkAndBreaksARuleGetsItsSenderRefused`: mines a
//!   block that pays too large a reward on a chain and has the node place it
//!   (`placeWireBlock`), then reads the newest block and the sender's record.
//! - `TestABlockFromAnotherBranchOrDatedAheadOfTheClockIsHeldAgainstNobody`:
//!   builds branches of a chain, rolls it back, and has the node place
//!   blocks (`placeWireBlock`, `placeOnTipJudged`, `judgeBlock`).
//! - `TestAConnectionOpenWhenItsAddressIsRefusedIsClosedAtItsNextMessage`:
//!   serves a real connection (`aConnectionToThisNode`, `readFrame`).
//! - `TestTransfersNoNodeWouldPassOnSentDownAConnectionGetItsAddressRefused`:
//!   sends transfers down a real connection to a serving node.
//!
//! Where a Go test has the node place a block (`placeWireBlock`), the Rust
//! test hands `hold_sender_to_block` what placing it would have given
//! (`placed`, and a verdict): the part that is a rule of standing, and not of
//! the chain, is what is translated.

use cvn_core::amount::Amount;
use cvn_core::chain::Verdict;
use cvn_core::network::Network;
use cvn_core::signature::sign;
use cvn_core::transfer::check_transfer_standalone;
use cvn_core::wallet::{SpendableCoin, build_signed_transfer};
use cvn_core::wire::Transaction;
use cvn_net::hosts::limit_key;
use cvn_net::moment::{MINUTE, Moment, SECOND};
use cvn_net::places::{PLACE_TAKING_EVERY, Places, Taken};
use cvn_net::standing::{
    GOOD_RECORD_LASTS, REFUSAL_LASTS, STANDING_FILE_LIMIT, Standing, refusals_file,
};

use crate::common::{
    BASE, Scratch, a_standing, cvn, generate_key_pair, now, standing_with_seeds, test_address,
};

/// Delivering a block that this node places on its chain earns an address a
/// good record for a day. Being refused takes it away. An old record counts
/// for nothing.
///
/// Translated in part. Left out: the chain, the mining of the block and its
/// placing (`aChainOfBlocks`, `mineTestBlock`, `placeWireBlock`), and the two
/// checks of the newest block that the block was stored (both marked
/// "set-up" in the Go test). The block is taken to have been placed.
/// Go: `TestTheFirstToDeliverABlockHasAGoodRecordAndARefusalTakesItAway`.
#[test]
fn the_first_to_deliver_a_block_has_a_good_record_and_a_refusal_takes_it_away() {
    const SENDER: &str = "203.0.113.26";
    let mut standing = a_standing();
    let now = now();
    assert!(
        !standing.has_good_record(SENDER, now),
        "set-up: the address has a good record before it delivered anything"
    );

    // Go: placeWireBlock(block, sender), with a block on a chain of one block.
    // The node placed it, and its sender is told so.
    standing.hold_sender_to_block(SENDER, 2, true, Verdict::Sound, now);

    // Go: set-up: the newest block is not the block (needs the chain).
    assert!(
        standing.has_good_record(SENDER, now),
        "the address that delivered a block that was stored has no good record; want one"
    );
    standing.ban(SENDER, "test", now);
    assert!(
        !standing.has_good_record(SENDER, now),
        "an address that was refused still has a good record; want it taken away"
    );

    // While it is shut out it earns none (round 13, finding 11).
    standing.note_good_block_from(SENDER, now);
    assert!(
        !standing.has_good_record(SENDER, now),
        "an address that is shut out was given a good record"
    );

    // A record from before the day it lasts is over counts for nothing.
    // Go: forgetSenderStanding(sender)
    let mut standing = a_standing();
    standing.note_good_block_from(SENDER, now);
    assert!(
        standing.has_good_record(SENDER, now),
        "set-up: a record that was just made does not count"
    );
    standing.set_good_record_at(&limit_key(SENDER), now.plus(-GOOD_RECORD_LASTS - MINUTE));
    assert!(
        !standing.has_good_record(SENDER, now),
        "a record older than a day still counts; want it to count for nothing"
    );
}

/// Points are given only for a transfer that fails the checks every node makes
/// before it passes a transfer on. A transfer that spends a coin this node does
/// not know is sound in itself and can come from any honest node.
/// Go: `TestTransfersNoNodeWouldPassOnAddUpToARefusalAndOthersDoNot`.
#[test]
fn transfers_no_node_would_pass_on_add_up_to_a_refusal_and_others_do_not() {
    const SPOILER: &str = "203.0.113.30";
    const HONEST: &str = "203.0.113.31";
    const KNOWN: &str = "203.0.113.33";
    let mut standing = a_standing();
    let now = now();
    let network = Network::devnet_as_go();
    let key = generate_key_pair();
    let sound = build_signed_transfer(
        &network,
        &key.private_key,
        &key.public_key,
        &test_address("someone"),
        cvn("10"),
        cvn("0.5"),
        &[SpendableCoin {
            tx_id: "TX_A".to_string(),
            index: 0,
            amount: Amount::from_units(cvn("50")),
            ..SpendableCoin::default()
        }],
        BASE,
    )
    .expect("the wallet builds a transfer");
    if let Err(error) = check_transfer_standalone(&network, &sound) {
        panic!(
            "set-up: the wallet's own transfer fails the checks that need nothing else: {error}"
        );
    }
    // The same transfer, with a signature made for something else.
    let mut spoiled = sound.clone();
    let (r, s) = sign(&key.private_key, "not this transfer").expect("a key signs");
    spoiled.signature = format!("{r}|{s}");
    assert!(
        check_transfer_standalone(&network, &spoiled).is_err(),
        "set-up: the transfer with a spoiled signature passes the checks"
    );
    // Whether a transfer is sound in itself: the checks that need nothing
    // but the transfer. Go: CheckTransferStandalone.
    let sound_in_itself = |tx: &Transaction| check_transfer_standalone(&network, tx).is_ok();

    for i in 1..=5 {
        assert!(
            !standing.is_refused(SPOILER, now),
            "the address was refused after {} spoiled transfers; want it refused at the fifth (two points each, ten in all)",
            i - 1
        );
        standing.hold_sender_to_transfer(
            SPOILER,
            Some("signature does not match the sender's key"),
            || sound_in_itself(&spoiled),
            now,
        );
    }
    assert!(
        standing.is_refused(SPOILER, now),
        "an address that sent five transfers with spoiled signatures was not refused; want it refused"
    );

    for _ in 0..50 {
        standing.hold_sender_to_transfer(
            HONEST,
            Some("coin does not exist"),
            || sound_in_itself(&sound),
            now,
        );
    }
    assert!(
        !standing.is_refused(HONEST, now),
        "an address was refused for fifty transfers that are sound in themselves; want nobody blamed"
    );
    for _ in 0..50 {
        standing.hold_sender_to_transfer(
            KNOWN,
            Some("already known"),
            || sound_in_itself(&spoiled),
            now,
        );
        standing.hold_sender_to_transfer(KNOWN, None, || sound_in_itself(&spoiled), now);
    }
    assert!(
        !standing.is_refused(KNOWN, now),
        "an address was refused for transfers this node already held; want nothing counted"
    );
    let points = standing
        .faults()
        .get(&limit_key(KNOWN))
        .copied()
        .unwrap_or(0);
    assert_eq!(
        points, 0,
        "transfers already known gave {points} points; want 0"
    );
}

/// One malformed message can be an accident of the network. Ten are not, and
/// the address is then shut out for five minutes.
/// Go: `TestTenMalformedMessagesGetAnAddressRefusedForFiveMinutesAndNineDoNot`.
#[test]
fn ten_malformed_messages_get_an_address_refused_for_five_minutes_and_nine_do_not() {
    const SENDER: &str = "203.0.113.34";
    let mut standing = a_standing();
    let now = now();

    for _ in 1..=9 {
        standing.note_malformed_message(SENDER, now);
    }
    assert!(
        !standing.is_refused(SENDER, now),
        "an address was refused after nine malformed messages; want it refused at the tenth"
    );
    standing.note_malformed_message(SENDER, now);
    assert!(
        standing.is_refused(SENDER, now),
        "an address was not refused after ten malformed messages; want it refused"
    );
    let until = *standing
        .refusals()
        .get(&limit_key(SENDER))
        .expect("the refusal is in the table");
    let left = until.since(now);
    assert!(
        (4 * MINUTE..=6 * MINUTE).contains(&left),
        "the refusal lasts {} seconds from now; want about five minutes (between 4 and 6)",
        left / SECOND
    );
}

/// A refusal is kept in a file, so that stopping and starting a node does not
/// let back in at once whoever it had just shut out. What is read back from
/// the file is read with care: no refusal is longer than the longest this
/// program gives, and nothing is taken from a file that is not what it wrote.
/// Go: `TestARefusalOutlastsARestartAndIsNeverLongerThanTenMinutes`.
#[test]
fn a_refusal_outlasts_a_restart_and_is_never_longer_than_ten_minutes() {
    let scratch = Scratch::new("outlasts");
    let path = refusals_file(&scratch.path("peers.json")).expect("a file of refusals");
    assert!(
        path.ends_with("peers_refused.json"),
        "the file of refusals is {path:?}; want it named after the list of known nodes, with _refused"
    );
    let now = now();
    let write = |text: &str| std::fs::write(&path, text).expect("the file is written");
    let is_in_the_table = |standing: &Standing, name: &str| standing.refusals().get(name).copied();

    // A refusal that is saved comes back.
    let mut standing = a_standing();
    standing.ban("198.51.100.1", "test", now);
    standing.save_refusals(&path, now);
    // Go: clearTheTable()
    let mut standing = a_standing();
    assert!(
        !standing.is_refused("198.51.100.1", now),
        "set-up: the address is still refused after the table was cleared"
    );
    let taken = standing.load_refusals(&path, now).taken;
    assert!(
        taken >= 1 && standing.is_refused("198.51.100.1", now),
        "a refusal that was saved is not back after the file is read; want it refused again"
    );

    // A file written by hand: only what is sound and still running is taken.
    // (Go: ten years from now is a calendar date; 3652 days is the same.)
    let entry = |address: &str, until: i64| format!(r#"{{"address":"{address}","until":{until}}}"#);
    let at = now.unix();
    write(&format!(
        "[{}]",
        [
            entry("198.51.100.1", at + 3652 * 24 * 3600),
            entry("198.51.100.2", at - 3600),
            entry("not-an-address", at + 300),
            entry("2001:db8::1", at + 300),
            entry("2001:db8::5/64", at + 300),
            entry("2001:db8::/64", at + 300),
        ]
        .join(",")
    ));
    let mut standing = a_standing();
    let taken = standing.load_refusals(&path, now).taken;
    let longest = now.plus(REFUSAL_LASTS);
    let until = is_in_the_table(&standing, "198.51.100.1");
    assert!(
        matches!(until, Some(until) if until.after(now) && !until.after(longest)),
        "an entry ending ten years from now gave {:?} (found {}); want it taken, ending no later than {} seconds after the epoch",
        until.map(Moment::unix),
        until.is_some(),
        longest.unix()
    );
    assert!(
        is_in_the_table(&standing, "198.51.100.2").is_none(),
        "an entry that ended an hour ago was taken; want it left out"
    );
    for name in ["not-an-address", "2001:db8::1", "2001:db8::5/64"] {
        assert!(
            is_in_the_table(&standing, name).is_none(),
            "an entry named {name:?} was taken; want only names that limitKey gives"
        );
    }
    assert!(
        is_in_the_table(&standing, "2001:db8::/64").is_some(),
        "an entry named 2001:db8::/64 was left out; want it taken"
    );
    assert_eq!(taken, 2, "{taken} entries were taken; want 2");

    // A file that is not a list of refusals gives nothing.
    write("this is not a list of refusals");
    let mut standing = a_standing();
    let taken = standing.load_refusals(&path, now).taken;
    assert!(
        taken == 0 && !standing.is_refused("198.51.100.1", now),
        "a file of garbage gave {taken} refusals; want none"
    );

    // A file larger than this program ever writes gives nothing, even though
    // what is in it is sound.
    let sound = format!("[{}]", entry("198.51.100.3", at + 300));
    let size = STANDING_FILE_LIMIT as usize;
    write(&format!("{sound}{}", " ".repeat(size + 1 - sound.len())));
    let mut standing = a_standing();
    let taken = standing.load_refusals(&path, now).taken;
    assert!(
        taken == 0 && !standing.is_refused("198.51.100.3", now),
        "a file larger than {size} bytes gave {taken} refusals; want none"
    );
}

/// When every shared place for a node that connects is taken, an address with
/// a good record is given the place of one without. Which one is drawn by lot
/// (see `the_holder_that_makes_way_is_chosen_by_lot`); here the lot is set to
/// fall on the one that connected last. An address without a record can never
/// push anyone out.
///
/// Translated whole. Go closes the connection that makes way and then reads
/// the far end of each connection to see whether it ended; here
/// `Taken::InPlaceOf` names the connection the caller would close, and "still
/// open" is that no such answer named it. The pool of places (`len` of
/// `MaxMeshConnectionPool`) is the places taken, which is how many there are
/// less `free()`. Connections are numbered where Go has a pair of sockets.
/// Go: `TestWhenEveryPlaceIsTakenAnAddressWithAGoodRecordIsGivenThePlaceOfOneWithout`.
#[test]
fn when_every_place_is_taken_an_address_with_a_good_record_is_given_the_place_of_one_without() {
    let addresses = [
        "198.51.100.11",
        "198.51.100.12",
        "198.51.100.13",
        "198.51.100.14",
        "198.51.100.15",
        "198.51.100.16",
        "198.51.100.17",
    ];
    let mut standing = a_standing();
    let now = now();
    // Go: choosePlaceToTake = func(n int) int { return n - 1 }
    let last = |among: usize| among as i64 - 1;
    let mut places: Places<i64> = Places::new(2);
    let taken_now = |places: &Places<i64>| 2 - places.free();
    let (one, two, three, good) = (1, 2, 3, 4);

    let given = places.take(
        one,
        addresses[0],
        now,
        |address| standing.has_good_record(address, now),
        last,
    );
    assert!(
        given.given(),
        "the first address was given no place while there were two free"
    );
    // Go: time.Sleep(10ms), so that one connected last, beyond doubt
    let later = now.plus(10_000_000);
    let given = places.take(
        two,
        addresses[1],
        later,
        |address| standing.has_good_record(address, later),
        last,
    );
    assert!(
        given.given(),
        "the second address was given no place while there was one free"
    );
    let given = places.take(
        three,
        addresses[2],
        later,
        |address| standing.has_good_record(address, later),
        last,
    );
    assert!(
        !given.given(),
        "a third address with no good record was given a place when all were taken; want it turned away"
    );
    assert!(
        taken_now(&places) == 2 && places.holders().len() == 2,
        "with two places taken the pool holds {} and {} connections are listed; want 2 and 2",
        taken_now(&places),
        places.holders().len()
    );

    standing.note_good_block_from(addresses[3], later);
    let given = places.take(
        good,
        addresses[3],
        later,
        |address| standing.has_good_record(address, later),
        last,
    );
    assert!(
        given.given(),
        "an address with a good record was turned away; want it given the place of one without"
    );
    // Go: the far end of the second connection is read until it ends, and the
    // far end of the first is read to see that it is still open.
    let closed = match &given {
        Taken::InPlaceOf { connection, .. } => Some(*connection),
        _ => None,
    };
    assert_eq!(
        closed,
        Some(two),
        "the connection that connected last was not closed to make way; want it closed"
    );
    assert_ne!(
        closed,
        Some(one),
        "the connection that connected first was closed; want only the last one to make way"
    );
    assert!(
        taken_now(&places) == 2 && places.holders().len() == 2,
        "after the change of places the pool holds {} and {} connections are listed; want 2 and 2",
        taken_now(&places),
        places.holders().len()
    );

    // The connection that made way ends, and has no place to give back.
    places.give_back(&two);
    assert!(
        taken_now(&places) == 2 && places.holders().len() == 2,
        "the connection that made way gave back a place it no longer held: the pool holds {}, {} listed; want 2 and 2",
        taken_now(&places),
        places.holders().len()
    );
    // A holder that ends gives its place back.
    places.give_back(&one);
    assert!(
        taken_now(&places) == 1 && places.holders().len() == 1,
        "a holder ended: the pool holds {}, {} listed; want 1 and 1",
        taken_now(&places),
        places.holders().len()
    );
    places.give_back(&good);
    assert!(
        taken_now(&places) == 0 && places.holders().is_empty(),
        "every holder ended: the pool holds {}, {} listed; want 0 and 0",
        taken_now(&places),
        places.holders().len()
    );

    // When every holder has a good record, nobody is pushed out.
    let (a, b, new) = (5, 6, 7);
    standing.note_good_block_from(addresses[4], later);
    standing.note_good_block_from(addresses[5], later);
    standing.note_good_block_from(addresses[6], later);
    let first = places.take(
        a,
        addresses[4],
        later,
        |address| standing.has_good_record(address, later),
        last,
    );
    let second = places.take(
        b,
        addresses[5],
        later,
        |address| standing.has_good_record(address, later),
        last,
    );
    assert!(
        first.given() && second.given(),
        "two addresses with good records were not given the two free places"
    );
    let newcomer = places.take(
        new,
        addresses[6],
        later,
        |address| standing.has_good_record(address, later),
        last,
    );
    assert!(
        !newcomer.given(),
        "a newcomer with a good record was given the place of a holder that also has one; want it turned away"
    );
    // Go: both far ends are read to see that they are still open. Nobody was
    // named to be closed: not by the newcomer's turn, nor by the two before.
    assert!(
        matches!(newcomer, Taken::TurnedAway)
            && matches!(first, Taken::Free)
            && matches!(second, Taken::Free),
        "a holder with a good record was closed to make way; want both left open"
    );
    places.give_back(&a);
    places.give_back(&b);
}

/// An address with a good record is given another's place once, and not again
/// for a while. Otherwise it could come and go, and push out whoever connected
/// last each time it came back (found by a reviewer of this change).
/// Go: `TestAnAddressIsGivenAnothersPlaceOnlyOnceInAWhile`.
#[test]
fn an_address_is_given_anothers_place_only_once_in_a_while() {
    const FIRST: &str = "198.51.100.21";
    const GOOD: &str = "198.51.100.22";
    const SECOND_COMER: &str = "198.51.100.23";
    let mut standing = a_standing();
    let now = now();
    // Go: aSmallPoolOfPlaces(t, 1), and the lot as it is drawn by default;
    // there is one holder without a record, so the lot has one place to fall
    // on.
    let draw = |_among: usize| 0;
    let mut places: Places<i64> = Places::new(1);
    let (near_first, near_good, near_second, near_good_again) = (1, 2, 3, 4);
    standing.note_good_block_from(GOOD, now);

    let given = places.take(
        near_first,
        FIRST,
        now,
        |address| standing.has_good_record(address, now),
        draw,
    );
    assert!(given.given(), "set-up: the one free place was not given");
    let given = places.take(
        near_good,
        GOOD,
        now,
        |address| standing.has_good_record(address, now),
        draw,
    );
    assert!(
        given.given(),
        "an address with a good record was not given the place of one without"
    );
    // The connection that made way ends; it holds nothing.
    places.give_back(&near_first);
    // The address with the record goes away.
    places.give_back(&near_good);
    let given = places.take(
        near_second,
        SECOND_COMER,
        now,
        |address| standing.has_good_record(address, now),
        draw,
    );
    assert!(
        given.given(),
        "set-up: the place that came free was not given"
    );

    let given = places.take(
        near_good_again,
        GOOD,
        now,
        |address| standing.has_good_record(address, now),
        draw,
    );
    assert!(
        !given.given(),
        "an address that was given another's place a moment ago was given one again; want it turned away until some time has passed"
    );
    // Once that time has passed, it is given a place again.
    places.set_took_at(GOOD, now.plus(-PLACE_TAKING_EVERY - SECOND));
    let given = places.take(
        near_good_again,
        GOOD,
        now,
        |address| standing.has_good_record(address, now),
        draw,
    );
    assert!(
        given.given(),
        "an address with a good record was turned away although its wait was over; want it given the place of one without"
    );
    // It made way; it holds nothing.
    places.give_back(&near_second);
    places.give_back(&near_good_again);
    let held = 1 - places.free();
    assert_eq!(
        held, 0,
        "with every connection ended the pool still holds {held}; want 0"
    );
}

/// A seed is not shut out for what gets a stranger shut out. A seed passes on
/// only what it has checked, so when this node reads a seed's block as breaking
/// a rule, the likelier reason is that this node runs another release. A miner
/// that shut out its seeds would have nobody left to talk to. Its owner is told
/// instead, once and not at every block.
///
/// Translated whole. What Go reads from the lines kept for the screen
/// (`liveTerminalEventLogs`) is what the node says that stays on the screen
/// (`Said::stays_on_the_screen`).
/// Go: `TestASeedIsNotShutOutForWhatGetsAStrangerShutOut`.
#[test]
fn a_seed_is_not_shut_out_for_what_gets_a_stranger_shut_out() {
    const SEED: &str = "203.0.113.40";
    const STRANGER: &str = "203.0.113.41";
    let mut standing = standing_with_seeds(&[SEED]);
    let now = now();
    // Go: block := Block{Index: 7}

    standing.hold_sender_to_block(STRANGER, 7, false, Verdict::BreaksARule, now);
    assert!(
        standing.is_refused(STRANGER, now),
        "set-up: a stranger that sent a block which breaks a rule was not refused"
    );
    let mut told = Vec::new();
    for _ in 0..2 {
        told.extend(
            standing
                .hold_sender_to_block(SEED, 7, false, Verdict::BreaksARule, now)
                .filter(|said| said.stays_on_the_screen())
                .map(|said| said.to_string()),
        );
    }
    assert!(
        !standing.is_refused(SEED, now),
        "a seed was shut out for a block this node reads as breaking a rule; want it left in and the owner told"
    );
    assert!(
        told.len() == 1 && told[0].contains("release"),
        "the owner was told {} times ({told:?}); want once, with a word about which release the node runs",
        told.len()
    );

    for _ in 0..3 * cvn_net::standing::FAULTS_BEFORE_REFUSAL {
        standing.note_malformed_message(SEED, now);
    }
    assert!(
        !standing.is_refused(SEED, now),
        "a seed was shut out for malformed messages; want it left in"
    );
}
