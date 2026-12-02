//! Translated, in whole or in part, from `round13_fixes_test.go`: the tests
//! about what a node holds against addresses, the places for nodes that
//! connect, and the files of refusals and of good records.
//!
//! `TestTheTablesKeptForAddressesHaveALimit` is also in `go_wire\limiters.rs`,
//! which has the part about the table of allowances. Here is the part about
//! the points counted against addresses. The Go test has nothing about the
//! tables of refusals or of good records.
//!
//! Left out whole, because they need something not ported:
//!
//! - `TestAProofThatCannotBeCheckedIsHeldAgainstNobody`,
//!   `TestTheBadWorkCheckWaitsWhileTheChainIsHeld`,
//!   `TestABlockMeasuredWithoutABlockTheDifficultyRuleReadsIsHeldAgainstNobody`:
//!   a chain, the check of a block's work, and placing blocks.
//! - `TestASourceIsNotSetAsideForABlockDatedALittleAheadOfTheClock`: the
//!   sources blocks are downloaded from.
//! - `TestANodeThatDoesNotMineClearsOutItsTablesToo`: reads `main.go`, the
//!   program's start, which is not ported.
//! - `TestAnAnswerThisNodeAskedForIsNotHeldToTheNewcomersHalf` and
//!   `TestAConnectionIsNotClosedForLargeMessagesWithoutRoomWhenGoodOnesLieBetween`:
//!   the room for large messages and a chain asking another node (they are
//!   about `room_share`, and use a good record only to set the case up).
//! - `TestOneSeedWrittenTwoWaysDoesNotSettleAPrivateNodesDownload`,
//!   `TestADownloadInWhichBlocksWereReplacedIsNotSettledAsIfNothingCame`:
//!   private nodes and the first download.
//! - `TestAnAnnouncerWithAGoodRecordIsAskedBeforeThoseWithout`: announced
//!   blocks (`handleBlockAnnouncement`, `blockRelay`).
//! - `TestARequestThatIsNotAnsweredEndsTheCall`,
//!   `TestAFarEndThatTakesTheCallAndSaysNothingIsNotCalledAgainAtOnce`: calls
//!   between nodes.
//! - `TestAMinerWithAGoodRecordKeepsItsPlaceToBeAsked`: the list of sources
//!   to be asked for blocks (`wireSources`).
//! - `TestTheSeedUpdateScriptStartsTheSeedsAgainIfItFailsAfterStoppingThem`:
//!   a script, not the node.

use cvn_net::hosts::limit_key;
use cvn_net::moment::{HOUR, MINUTE, Moment};
use cvn_net::places::{Places, Taken};
use cvn_net::standing::{
    FAULT_COUNTS_KEPT, GOOD_RECORD_LASTS, REFUSAL_LASTS, good_records_file, refusals_file,
};

use crate::common::{Scratch, a_standing, now, standing_with_seeds};

// A seed, or a node the owner named, is shut out on no path, and from no
// file. One path did not look: a block said to carry bad work shut out
// whoever sent it. Every seed passes on the same block, so a miner could
// lose all of them at once (finding 1).
/// Go: `TestASeedIsShutOutOnNoPathAndFromNoFile`.
#[test]
fn a_seed_is_shut_out_on_no_path_and_from_no_file() {
    const SEED: &str = "198.51.100.71";
    const STRANGER: &str = "198.51.100.72";
    const IN_THE_FILE: &str = "198.51.100.73";
    let scratch = Scratch::new("seed_file");
    let mut standing = standing_with_seeds(&[SEED]);
    let now = now();

    standing.ban(SEED, "sent a block with invalid proof of work", now);
    standing.refuse(&limit_key(SEED), MINUTE, now);
    assert!(
        !standing.is_refused(SEED, now),
        "a seed was shut out; want it never shut out, whatever it is said to have sent"
    );
    standing.ban(STRANGER, "sent a block with invalid proof of work", now);
    assert!(
        standing.is_refused(STRANGER, now),
        "an address that is not a seed was not shut out for the same thing"
    );

    let until = now.plus(5 * MINUTE).unix();
    let file = format!(
        r#"[{{"address":"{SEED}","until":{until}}},{{"address":"{IN_THE_FILE}","until":{until}}}]"#
    );
    let path = refusals_file(&scratch.path("peers.json")).expect("a file of refusals");
    std::fs::write(&path, file).expect("the file is written");
    // Go: atomic.StoreInt32(&refusedPeersChanged, 0)
    standing.set_to_write(false, false);
    let taken = standing.load_refusals(&path, now).taken;
    assert_eq!(
        taken, 1,
        "{taken} refusals were taken from the file; want 1, the one that is not a seed's"
    );
    assert!(
        !standing.is_refused(SEED, now),
        "a seed was shut out from the file of refusals"
    );
    assert!(
        standing.is_refused(IN_THE_FILE, now),
        "the other address in the file was not shut out"
    );
    assert!(
        standing.refusals_to_write(),
        "an entry of the file was passed over and the file is not marked to be written again"
    );
}

// The count of points and the table of allowances each have a limit. They
// had none between one clearing out and the next (finding 5).
//
// Translated in part: the count of points only. The table of allowances is in
// `go_wire\limiters.rs`.
/// Go: `TestTheTablesKeptForAddressesHaveALimit`.
#[test]
fn the_tables_kept_for_addresses_have_a_limit() {
    let mut standing = a_standing();
    let now = now();

    for i in 0..2 * FAULT_COUNTS_KEPT + 10 {
        standing
            .note_malformed_message(&format!("2001:db8:{:x}:{:x}::1", i / 256 + 1, i % 256), now);
    }
    let counted = standing.faults().len();
    assert!(
        counted <= FAULT_COUNTS_KEPT,
        "points are counted against {counted} addresses; want at most {FAULT_COUNTS_KEPT}"
    );

    // Go: the table of allowances (GetIPRateLimiter, ipLimitersKept,
    // sharedLimiter): in `go_wire\limiters.rs`.
}

// A refusal read from the file that is dated further ahead than a refusal
// ever lasts is cut down to ten minutes, and the file is written again
// without it. It was cut down in memory only, and shut its address out for
// ten minutes more at every start (finding 5).
/// Go: `TestARefusalCutDownOnReadingIsWrittenBack`.
#[test]
fn a_refusal_cut_down_on_reading_is_written_back() {
    const ADDRESS: &str = "198.51.100.199";
    let scratch = Scratch::new("cut_down");
    let path = refusals_file(&scratch.path("peers.json")).expect("a file of refusals");
    let mut standing = a_standing();
    let now = now();
    let file = format!(
        r#"[{{"address":"{ADDRESS}","until":{}}}]"#,
        now.plus(365 * 24 * HOUR).unix()
    );
    std::fs::write(&path, file).expect("the file is written");
    // Go: atomic.StoreInt32(&refusedPeersChanged, 0)
    standing.set_to_write(false, false);
    let taken = standing.load_refusals(&path, now).taken;
    assert_eq!(taken, 1, "{taken} refusals were taken; want 1");
    assert!(
        standing.refusals_to_write(),
        "a refusal was cut down to ten minutes and the file is not marked to be written again"
    );
    assert!(
        standing.save_refusals(&path, now),
        "the file could not be written"
    );
    let raw = std::fs::read_to_string(&path).expect("the file is read");
    let stored: Vec<serde_json::Value> = serde_json::from_str(&raw)
        .ok()
        .filter(|stored: &Vec<serde_json::Value>| stored.len() == 1)
        .unwrap_or_else(|| panic!("the file written back holds {raw:?}; want the one refusal"));
    let until = stored[0]["until"].as_i64().expect("a moment in the file");
    let latest = now.plus(REFUSAL_LASTS + MINUTE).unix();
    assert!(
        until <= latest,
        "the file written back still shuts the address out for {} minutes; want ten at most",
        (until - now.unix()) / 60
    );
}

// When every place is taken, the holder that makes way for an address with a
// good record is chosen by lot among those without one. It was always the
// one that connected last, so whoever filled the places first was never
// touched (finding 8).
//
// Translated in part. Left out: the last check, that the lot the program
// draws when no test sets it falls on more than one holder in 200 draws
// among three (`savedLot(3)`). The Rust `Places::take` is handed the lot
// instead of drawing it, so that draw is the caller's and not here.
/// Go: `TestTheHolderThatMakesWayIsChosenByLot`.
#[test]
fn the_holder_that_makes_way_is_chosen_by_lot() {
    let addresses = [
        "198.51.100.31",
        "198.51.100.32",
        "198.51.100.33",
        "198.51.100.34",
        "198.51.100.35",
    ];
    let mut standing = a_standing();
    let now = now();
    let mut places: Places<i64> = Places::new(3);

    for (i, address) in addresses.iter().take(3).enumerate() {
        // Go: time.Sleep(10ms), so that the order they came in is beyond doubt
        let at = now.plus(i as i64 * 10_000_000);
        let given = places.take(
            i as i64,
            address,
            at,
            |address| standing.has_good_record(address, at),
            // Nobody is turned away or put out here, so no lot is drawn.
            |_| 0,
        );
        assert!(given.given(), "set-up: address {i} was given no place");
    }
    // The lot falls on the first that came.
    let mut asked = 0;
    let later = now.plus(100_000_000);
    standing.note_good_block_from(addresses[3], later);
    let given = places.take(
        3,
        addresses[3],
        later,
        |address| standing.has_good_record(address, later),
        |among| {
            asked = among;
            0
        },
    );
    assert!(
        given.given(),
        "an address with a good record was turned away with three holders without one"
    );
    assert_eq!(asked, 3, "the lot was drawn among {asked} holders; want 3");
    assert!(
        matches!(given, Taken::InPlaceOf { connection: 0, .. }),
        "the lot fell on the holder that came first, and it was not closed: {given:?}"
    );
    // Go: the lot is drawn by chance when no test sets it: over many draws it
    // falls on more than one holder (200 draws among three): the draw is the
    // caller's here, not the places'.
}

// The count of places and the list of who holds them never differ. A place
// used to be struck off the list before it was counted as free, and a
// newcomer in between found every place taken and put out a holder for
// nothing (finding 8).
//
// Translated in part. Go runs four goroutines that take a place and give it
// back as fast as they can, and reads the two figures from another while
// they do. A Rust `Places` is changed by one caller at a time (`&mut self`),
// so two changes can never overlap and the figures can never be seen between
// them. What is kept is the comparison: the places taken (how many there are
// less `free()`) and the holders listed, read after every single change, for
// four callers that take a place and give it back in turn, in many orders.
/// Go: `TestTheCountOfPlacesAndTheListOfHoldersNeverDiffer`.
#[test]
fn the_count_of_places_and_the_list_of_holders_never_differ() {
    let mut places: Places<i64> = Places::new(4);
    let now = now();
    let mut differed = 0;
    let mut check = |places: &Places<i64>| {
        if 4 - places.free() != places.holders().len() {
            differed += 1;
        }
    };
    for round in 0..500 {
        // The workers each take a place and give it back; here the rounds
        // take them in turn, each time in another order.
        let order: Vec<i64> = (0..4).map(|worker| (worker + round) % 4).collect();
        for &worker in &order {
            let address = format!("198.51.100.{}", 40 + worker);
            if places.take(worker, &address, now, |_| false, |_| 0).given() {
                check(&places);
            }
            check(&places);
        }
        for &worker in order.iter().rev() {
            places.give_back(&worker);
            check(&places);
        }
    }
    assert_eq!(
        differed, 0,
        "the count of places and the list of holders differed {differed} times while places were taken and given back"
    );
    let taken = 4 - places.free();
    assert_eq!(
        taken, 0,
        "with every holder gone the pool still counts {taken} places taken"
    );
}

// An address that is shut out earns no good record, is not chosen to
// download from, and has nothing taken from it at the page that takes
// transfers (finding 11).
//
// Translated in part. Left out: that a shut-out address is not chosen to
// download from (`notShutOut` on the download addresses), and that a
// transfer posted to the page of the sync server from a shut-out address is
// answered 403 and one from another address is not (`syncAPI()`): neither the
// choice of sources nor the server is ported.
/// Go: `TestAnAddressThatIsShutOutEarnsNothingAndIsAskedNothing`.
#[test]
fn an_address_that_is_shut_out_earns_nothing_and_is_asked_nothing() {
    const SHUT_OUT: &str = "203.0.113.181";
    let mut standing = a_standing();
    let now = now();
    standing.ban(SHUT_OUT, "was shut out for this test", now);
    assert!(
        standing.is_refused(SHUT_OUT, now),
        "set-up: the address is not shut out"
    );
    standing.note_good_block_from(SHUT_OUT, now);
    assert!(
        !standing.has_good_record(SHUT_OUT, now),
        "an address that is shut out was given a good record"
    );
}

// Good records are kept over a restart, and read back as carefully as the
// refusals: none dated ahead of the clock, none older than a record lasts,
// none for an address that is shut out, none that is not an address
// (findings 3 and 6).
/// Go: `TestGoodRecordsAreKeptOverARestart`.
#[test]
fn good_records_are_kept_over_a_restart() {
    const GOOD: &str = "198.51.100.210";
    const AHEAD: &str = "198.51.100.211";
    const OLD: &str = "198.51.100.212";
    const SHUT_OUT: &str = "198.51.100.213";
    let scratch = Scratch::new("good_kept");
    let path = good_records_file(&scratch.path("peers.json")).expect("a file of good records");
    let mut standing = a_standing();
    let now = now();

    standing.note_good_block_from(GOOD, now);
    assert!(
        standing.save_good_records(&path, now),
        "the file of good records could not be written"
    );
    // Go: forgetGoodRecord(good), as if the node had been stopped
    standing.forget_good_record(GOOD);
    assert!(
        !standing.has_good_record(GOOD, now),
        "set-up: the record is still held"
    );
    let taken = standing.load_good_records(&path, now);
    assert!(
        taken >= 1,
        "{taken} records were read back; want the one that was written"
    );
    assert!(
        standing.has_good_record(GOOD, now),
        "an address with a good record when the node stopped has none when it starts"
    );

    standing.forget_good_record(GOOD);
    standing.ban(SHUT_OUT, "was shut out for this test", now);
    let file = format!(
        r#"[{{"address":"{AHEAD}","at":{}}},{{"address":"{OLD}","at":{}}},{{"address":"{SHUT_OUT}","at":{}}},{{"address":"not an address","at":{}}}]"#,
        now.plus(HOUR).unix(),
        now.plus(-GOOD_RECORD_LASTS - HOUR).unix(),
        now.unix(),
        now.unix()
    );
    std::fs::write(&path, file).expect("the file is written");
    let taken = standing.load_good_records(&path, now);
    assert_eq!(taken, 1, "{taken} records were read from the file; want 1");
    assert!(
        !standing.has_good_record(OLD, now) && !standing.has_good_record(SHUT_OUT, now),
        "a record that had run out, or one for an address that is shut out, was read back"
    );
    let at = standing.good_records().get(&limit_key(AHEAD)).copied();
    assert!(
        matches!(at, Some(at) if at != Moment::NEVER && !at.after(now)),
        "a record dated an hour ahead was read back as {:?} seconds; want it counted from now",
        at.map(|at| at.unix())
    );
}
