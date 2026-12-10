//! The pass at its limits, worked out by hand from the Go code.
//!
//! The Go program's answers (`pass.rs`) and its own tests (`go_pass`) say
//! what a pass does in the cases they play. These say where the lines are
//! drawn: the ten minutes a node waits after trouble with its own file, to
//! the nanosecond; a block dated just ahead of the clock, to the second;
//! the time a pass may take; and that only one pass runs at a time. Each
//! figure is worked out from the Go source, which the comments name.

#[path = "../../cvn-core/tests/common/mod.rs"]
mod common;
#[path = "go_pass/node.rs"]
mod node;
mod support;

use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_core::chain::Verdict;
use cvn_core::records::{height_key, work_json};
use cvn_core::wire::Block;
use cvn_node::keeper::SAID_KEPT;
use cvn_node::own_damage::{
    OWN_DAMAGE_RETRY, OwnDamage, block_dated_just_ahead, block_trouble, own_damage_sentence,
    rollback_trouble,
};
use cvn_node::said::progress_bar;
use cvn_node::{Clock, Keeper, Others, Said};
use cvn_store::{StoredChain, Table};
use num_bigint::BigUint;

use common::test_address;
use node::{Mined, start_test_node};
use support::{Batch, NoRandomX, SetClock, StandIn, work_of};

const NANOSECOND: Duration = Duration::from_nanos(1);

// ---------------------------------------------------------------------------
// The waits after trouble with the node's own file (own_damage.go)
// ---------------------------------------------------------------------------

/// `blockCheckHeldOff`: the tip is the one noted, it is not empty, and less
/// than ten minutes have passed.
#[test]
fn checking_blocks_is_held_off_for_ten_minutes_less_a_nanosecond() {
    let table = OwnDamage::new();
    let t0 = Instant::now();
    assert!(!table.block_check_held_off("aa", t0), "nothing was noted");
    table.note_block_not_checkable("aa", t0);
    assert!(table.block_check_held_off("aa", t0));
    assert!(table.block_check_held_off("aa", t0 + OWN_DAMAGE_RETRY - NANOSECOND));
    assert!(
        !table.block_check_held_off("aa", t0 + OWN_DAMAGE_RETRY),
        "at ten minutes exactly the wait is over"
    );
    assert!(
        !table.block_check_held_off("bb", t0),
        "another newest block is not held off"
    );
}

/// `blockCheckHeldOff` asks for a tip that is written: a node whose newest
/// block cannot be read is not held off on "no block".
#[test]
fn a_newest_block_with_no_identifier_is_never_held_off() {
    let table = OwnDamage::new();
    let t0 = Instant::now();
    table.note_block_not_checkable("", t0);
    assert!(!table.block_check_held_off("", t0));
}

/// `noteBlockNotCheckable`: "The time is not moved on by a second block
/// that meets the same trouble, or the next try would never come."
#[test]
fn a_second_block_with_the_same_trouble_does_not_move_the_wait_on() {
    let table = OwnDamage::new();
    let t0 = Instant::now();
    let minute = Duration::from_secs(60);
    table.note_block_not_checkable("aa", t0);
    table.note_block_not_checkable("aa", t0 + 9 * minute);
    assert!(
        !table.block_check_held_off("aa", t0 + OWN_DAMAGE_RETRY),
        "the wait is counted from the first block, not the second"
    );
    // Once the ten minutes are over, the same trouble starts them again.
    table.note_block_not_checkable("aa", t0 + OWN_DAMAGE_RETRY);
    assert!(table.block_check_held_off("aa", t0 + 2 * OWN_DAMAGE_RETRY - NANOSECOND));
    assert!(!table.block_check_held_off("aa", t0 + 2 * OWN_DAMAGE_RETRY));
    // Trouble on another newest block takes the place of the first at once.
    table.note_block_not_checkable("bb", t0 + 2 * OWN_DAMAGE_RETRY + minute);
    assert!(table.block_check_held_off("bb", t0 + 2 * OWN_DAMAGE_RETRY + minute));
    assert!(!table.block_check_held_off("aa", t0 + 2 * OWN_DAMAGE_RETRY + minute));
}

/// `noteBlockNotCheckable`: "ownDamage.blockTip == tipHash && time.Since(
/// ownDamage.blockAt) < ownDamageRetry" leaves things as they are only for
/// trouble on the same newest block. Trouble on another newest block, even
/// a minute after the first, takes the place of it at once: the wait that
/// counts is the one for the block the node has on top now.
#[test]
fn trouble_on_another_newest_block_takes_the_place_of_the_first_within_the_ten_minutes() {
    let table = OwnDamage::new();
    let t0 = Instant::now();
    let minute = Duration::from_secs(60);
    table.note_block_not_checkable("aa", t0);
    table.note_block_not_checkable("bb", t0 + minute);
    assert!(
        table.block_check_held_off("bb", t0 + minute),
        "the newest block of the second trouble is held off"
    );
    assert!(
        !table.block_check_held_off("aa", t0 + minute),
        "the newest block of the first trouble is not, once another took its place"
    );
    assert!(
        table.block_check_held_off("bb", t0 + minute + OWN_DAMAGE_RETRY - NANOSECOND),
        "and the wait is counted from the second trouble"
    );
    assert!(!table.block_check_held_off("bb", t0 + minute + OWN_DAMAGE_RETRY));
}

/// `rollbackHeldOff(to)`: lately, and `to <= rollbackTo`. Going back
/// further passes the same damage again; a switch that needs fewer blocks
/// taken off is still tried.
#[test]
fn going_back_is_held_off_to_the_block_that_was_refused_and_below() {
    let table = OwnDamage::new();
    let t0 = Instant::now();
    assert!(!table.rollback_held_off(0, t0), "nothing was noted");
    table.note_rollback_refused(12, t0);
    assert!(table.rollback_held_off(12, t0));
    assert!(table.rollback_held_off(11, t0));
    assert!(table.rollback_held_off(0, t0));
    assert!(
        !table.rollback_held_off(13, t0),
        "a shallower switch is tried"
    );
    assert!(table.rollback_held_off(12, t0 + OWN_DAMAGE_RETRY - NANOSECOND));
    assert!(!table.rollback_held_off(12, t0 + OWN_DAMAGE_RETRY));
}

/// `noteRollbackRefused(to)`: within the ten minutes, a refusal no higher
/// than the one remembered changes nothing; a higher one takes its place,
/// with a wait of its own.
#[test]
fn a_refused_rollback_is_remembered_by_its_highest_block() {
    let table = OwnDamage::new();
    let t0 = Instant::now();
    let minute = Duration::from_secs(60);
    table.note_rollback_refused(12, t0);
    table.note_rollback_refused(10, t0 + minute);
    assert!(
        table.rollback_held_off(12, t0 + minute),
        "a deeper refusal does not lower what is held off"
    );
    assert!(
        !table.rollback_held_off(12, t0 + OWN_DAMAGE_RETRY),
        "nor does it move the wait on"
    );
    table.note_rollback_refused(12, t0 + 2 * minute);
    assert!(
        !table.rollback_held_off(12, t0 + OWN_DAMAGE_RETRY),
        "the same refusal again does not move the wait on"
    );

    let table = OwnDamage::new();
    table.note_rollback_refused(12, t0);
    table.note_rollback_refused(15, t0 + minute);
    assert!(table.rollback_held_off(15, t0 + minute));
    assert!(
        table.rollback_held_off(15, t0 + minute + OWN_DAMAGE_RETRY - NANOSECOND),
        "a higher refusal is waited on from its own moment"
    );
    assert!(!table.rollback_held_off(15, t0 + minute + OWN_DAMAGE_RETRY));
    // After the wait, a deeper refusal is noted as it comes.
    table.note_rollback_refused(5, t0 + minute + OWN_DAMAGE_RETRY);
    assert!(table.rollback_held_off(5, t0 + minute + OWN_DAMAGE_RETRY));
    assert!(!table.rollback_held_off(6, t0 + minute + OWN_DAMAGE_RETRY));
}

/// `sayOwnDamage`: at most once in ten minutes for each kind of trouble.
#[test]
fn each_kind_of_trouble_is_said_once_in_ten_minutes() {
    let table = OwnDamage::new();
    let t0 = Instant::now();
    assert!(table.may_say("block", t0));
    assert!(!table.may_say("block", t0));
    assert!(
        table.may_say("rollback", t0),
        "another kind is said for itself"
    );
    assert!(!table.may_say("block", t0 + OWN_DAMAGE_RETRY - NANOSECOND));
    assert!(table.may_say("block", t0 + OWN_DAMAGE_RETRY));
    assert!(
        !table.may_say("block", t0 + OWN_DAMAGE_RETRY + NANOSECOND),
        "saying it again counts as said"
    );
}

#[test]
fn forgetting_clears_all_of_it() {
    let table = OwnDamage::new();
    let t0 = Instant::now();
    table.note_block_not_checkable("aa", t0);
    table.note_rollback_refused(12, t0);
    assert!(table.may_say("block", t0));
    table.forget();
    assert!(!table.block_check_held_off("aa", t0));
    assert!(!table.rollback_held_off(12, t0));
    assert!(table.may_say("block", t0));
}

/// `blockDatedJustAhead`: further ahead than a block may be (120 seconds),
/// and by no more than as much again.
#[test]
fn a_block_is_dated_just_ahead_from_121_to_240_seconds() {
    let now = 1_800_000_000;
    for (ahead, just) in [
        (-1, false),
        (0, false),
        (120, false),
        (121, true),
        (240, true),
        (241, false),
        (100_000, false),
    ] {
        assert_eq!(
            block_dated_just_ahead(now + ahead, now),
            just,
            "a block dated {ahead} seconds ahead"
        );
    }
    // The Go program takes one date from the other in 64 bits, and a
    // difference too large to hold wraps round.
    assert!(!block_dated_just_ahead(i64::MIN, now));
    assert!(block_dated_just_ahead(i64::MIN + 200, i64::MAX));
}

#[test]
fn the_sentences_of_a_damaged_file_are_the_go_programs() {
    assert_eq!(
        own_damage_sentence(&block_trouble(7), "cvn_devnet.db"),
        "\u{1f6a8} [DATABASE] This node could not check or store block #7: something in its own file is missing or cannot be read, or its disk is full (the line above says what). No other node is at fault, and this node keeps its chain. It tries again in 10 minutes and will fall behind until this is put right. If its disk is full, make room and it carries on by itself. If not, its file is damaged: stop the node, then put back a backup (--restore-backup), or move cvn_devnet.db away and start it again to download the chain."
    );
    assert_eq!(
        rollback_trouble(12),
        "This node could not take its own blocks above #12 off to follow a chain with more work: a record it needs for that is missing or cannot be read (the line above says which)"
    );
}

/// `progressBar(done, total, width)`.
#[test]
fn the_bar_is_drawn_as_the_go_program_draws_it() {
    assert_eq!(progress_bar(0, 10, 10), "[..........]");
    assert_eq!(progress_bar(5, 10, 10), "[#####.....]");
    assert_eq!(progress_bar(10, 10, 10), "[##########]");
    assert_eq!(progress_bar(99, 10, 10), "[##########]", "never over full");
    assert_eq!(
        progress_bar(5, 0, 10),
        "[..........]",
        "nothing to divide by"
    );
    assert_eq!(progress_bar(-5, 10, 10), "[..........]");
    assert_eq!(progress_bar(19, 20, 10), "[#########.]", "rounded down");
    assert_eq!(
        Said::Progress {
            height: 5,
            target: 5
        }
        .to_string(),
        "\u{23f3} [SYNC] Now at block #5."
    );
    assert_eq!(
        Said::Progress {
            height: 5,
            target: 20
        }
        .to_string(),
        "\u{23f3} [SYNC] Block #5 of #20 [#######.......................] 25%"
    );
    assert_eq!(
        Said::CatchingUp.to_string(),
        "\u{1f680} Catching up with the network..."
    );
    assert_eq!(
        Said::StartingAt { height: 9 }.to_string(),
        "\u{2705} [SYNC] Starting at block #9."
    );
}

// ---------------------------------------------------------------------------
// The pass
// ---------------------------------------------------------------------------

/// A node five blocks into a chain of `length`, and one seed that holds
/// all of it.
fn behind_a_seed(length: usize) -> (Mined, Vec<Block>, Arc<StandIn>, String) {
    let mut mined = start_test_node("devnet");
    let full = mined.build_test_chain(length);
    mined.roll_back_to(5);
    let peer = StandIn::honest("seed", &full);
    let source = mined.as_only_seed(&peer);
    (mined, full, peer, source)
}

/// The pass, where a block fails the check (`TriggerActiveReSyncPass`):
/// "not judged" and dated just ahead ends the pass without blame; dated
/// further ahead it is "not valid" and the source is set aside; and a block
/// dated no further ahead than a block may be is simply taken.
#[test]
fn a_block_dated_ahead_of_the_clock_is_excused_from_121_to_240_seconds() {
    for (ahead, taken, excused) in [
        (120, true, true),
        (121, false, true),
        (240, false, true),
        (241, false, false),
    ] {
        let (mined, full, _peer, source) = behind_a_seed(6);
        let keeper = &mined.node.keeper;
        mined.node.clock.set_unix(full[6].timestamp - ahead);
        assert!(keeper.run_one_pass());
        let said: Vec<String> = keeper.take_said().iter().map(Said::to_string).collect();
        assert_eq!(
            mined.tip().height,
            if taken { 6 } else { 5 },
            "a block dated {ahead} seconds ahead: {said:?}"
        );
        assert_eq!(
            !mined.is_set_aside(&source),
            excused,
            "a block dated {ahead} seconds ahead: {said:?}"
        );
        let dated_ahead = format!(
            "\u{1f552} [SYNC] Block #6 from {source} is dated ahead of this node's clock and cannot be taken yet. Ending this pass. {source} is not at fault."
        );
        assert_eq!(
            said.contains(&dated_ahead),
            !taken && excused,
            "a block dated {ahead} seconds ahead: {said:?}"
        );
        assert!(!keeper.is_changing());
    }
}

/// `syncPassLimit`: "for time.Now().Before(deadline)", the deadline being
/// five minutes after the source was chosen. A pass that is out of time
/// asks for no more blocks, keeps what it stored, and blames nobody.
#[test]
fn a_pass_asks_for_no_more_blocks_once_five_minutes_are_up() {
    for (minutes, asked_for_blocks, ends_at) in [(4, 5, 10), (5, 3, 8)] {
        let (mined, _full, peer, source) = behind_a_seed(12);
        // One block in each answer, so that there are many requests.
        *peer.batch_size.lock().unwrap() = 1;
        *peer.batches.lock().unwrap() = vec![Batch::Blocks];
        let clock = Arc::clone(&mined.node.clock);
        peer.on_request(move |path, nth| {
            if path == "/blocks/batch" && nth == 3 {
                clock.move_on(Duration::from_secs(60 * minutes));
            }
            if path == "/blocks/batch" && nth == 5 {
                // Far past any limit: the pass stops here if it has not.
                clock.move_on(Duration::from_secs(3600));
            }
        });
        let keeper = &mined.node.keeper;
        assert!(keeper.run_one_pass());
        assert_eq!(
            peer.asked("/blocks/batch"),
            asked_for_blocks,
            "after {minutes} minutes"
        );
        assert_eq!(mined.tip().height, ends_at, "after {minutes} minutes");
        assert!(
            !mined.is_set_aside(&source),
            "a source that was delivering when the time ran out is not set aside"
        );
        assert!(!keeper.is_changing());
    }
}

/// `chooseSyncSource` looks at the clock at each node it comes to
/// (`syncSourceIsSetAside` reads `time.Now()`). A node that is not there
/// takes seconds to be asked, so a source whose ten minutes end while the
/// nodes before it are asked is asked in this very pass.
#[test]
fn a_source_whose_ten_minutes_end_while_others_are_asked_is_asked_in_the_same_pass() {
    let (mined, full, _peer, source) = behind_a_seed(12);
    let keeper = &mined.node.keeper;
    // Another seed, asked first, which is no further on than this node and
    // takes two seconds to say so.
    let first = StandIn::honest("first", &full[..6]);
    let first_url = first.serve();
    *mined.node.world.seeds.lock().unwrap() = vec![first_url, source.clone()];
    let clock = Arc::clone(&mined.node.clock);
    first.on_request(move |path, _| {
        if path == "/tip" {
            clock.move_on(Duration::from_secs(2));
        }
    });
    // The seed that is ahead has one second of its ten minutes left.
    keeper.sources.set_aside(
        &source,
        "was set aside by the test",
        mined.node.clock.instant(),
    );
    mined
        .node
        .clock
        .move_on(cvn_net::sync::SYNC_SOURCE_COOLDOWN - Duration::from_secs(1));
    assert!(mined.is_set_aside(&source));

    assert!(keeper.run_one_pass());
    assert_eq!(
        mined.tip().height,
        12,
        "the seed that is ahead was free again by the time it was come to"
    );
}

/// `syncPassRunning`: "only one runs at a time", and
/// `requestSyncPassForBlock`: a request that finds a pass running is used
/// up, and the block is noted as missed.
#[test]
fn only_one_pass_runs_at_a_time() {
    let (mined, _full, peer, _source) = behind_a_seed(12);
    let keeper = Arc::clone(&mined.node.keeper);
    let (reached, wait_until_reached) = mpsc::channel::<()>();
    let (go_on, wait_to_go_on) = mpsc::channel::<()>();
    let wait_to_go_on = Mutex::new(wait_to_go_on);
    let reached = Mutex::new(reached);
    peer.on_request(move |path, nth| {
        if path == "/blocks/batch" && nth == 1 {
            let _ = reached.lock().unwrap().send(());
            let _ = wait_to_go_on.lock().unwrap().recv();
        }
    });
    let first = {
        let keeper = Arc::clone(&keeper);
        std::thread::spawn(move || keeper.run_one_pass())
    };
    wait_until_reached
        .recv_timeout(Duration::from_secs(20))
        .expect("the first pass asks for blocks");
    assert!(keeper.requests.is_running());
    assert!(
        !keeper.run_one_pass(),
        "a second pass ran while the first was running"
    );
    assert!(
        keeper.requests.is_running(),
        "the second pass, which never ran, gave back what the first holds"
    );
    // A block that fits nowhere asks for a pass: none starts, the request
    // is used up, and the block is noted as missed.
    assert!(!keeper.requests.has_missed());
    keeper.request_pass_for_block();
    keeper.wait_for_background();
    assert!(keeper.requests.has_missed());
    go_on.send(()).unwrap();
    assert!(first.join().expect("the first pass ends"));
    assert!(!keeper.requests.is_running());
    assert!(!keeper.is_changing());
    assert_eq!(mined.tip().height, 12);
}

/// `requestSyncPassForBlock`: a block that fits nowhere starts a pass,
/// "unless one was started that way a moment ago": once in thirty seconds,
/// counted in whole seconds.
#[test]
fn a_block_that_fits_nowhere_starts_a_pass_and_no_other_for_thirty_seconds() {
    let (mined, _full, peer, _source) = behind_a_seed(6);
    let keeper = Arc::clone(&mined.node.keeper);
    keeper.request_pass_for_block();
    keeper.wait_for_background();
    assert_eq!(mined.tip().height, 6, "the pass ran, and fetched the block");
    let passes = || peer.asked("/tip");
    assert_eq!(passes(), 1);
    keeper.request_pass_for_block();
    keeper.wait_for_background();
    assert_eq!(passes(), 1, "a second request at once starts nothing");
    mined.node.clock.set_unix(support::NOW + 29);
    keeper.request_pass_for_block();
    keeper.wait_for_background();
    assert_eq!(passes(), 1, "nor does one 29 seconds later");
    mined.node.clock.set_unix(support::NOW + 30);
    keeper.request_pass_for_block();
    keeper.wait_for_background();
    assert_eq!(passes(), 2, "30 seconds later a pass is started again");
}

/// `catchUpAfterMissedBlock`: a block dropped during a pass is followed by
/// a pass at once; a second such pass waits until three seconds after the
/// first began; and when that wait is over, the next may wait in its turn.
#[test]
fn a_missed_block_is_followed_at_once_and_the_next_three_seconds_later() {
    // A seed that holds what this node holds: each pass asks it once how
    // high its chain is, and no more.
    let (mined, full, _peer, _source) = behind_a_seed(6);
    let same = StandIn::honest("same", &full[..6]);
    mined.as_only_seed(&same);
    let keeper = Arc::clone(&mined.node.keeper);
    let passes = || same.asked("/tip");

    keeper.requests.note_missed();
    let began = Instant::now();
    keeper.catch_up_after_missed_block();
    keeper.wait_for_background();
    assert_eq!(passes(), 1, "the first follows at once");
    assert!(!keeper.requests.has_missed());

    keeper.requests.note_missed();
    keeper.catch_up_after_missed_block();
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(passes(), 1, "the second does not follow at once");
    assert!(keeper.requests.has_missed(), "and is not forgotten");
    keeper.wait_for_background();
    assert_eq!(passes(), 2, "it follows when the three seconds are over");
    assert!(
        began.elapsed() >= Duration::from_millis(2900),
        "the second pass began {:?} after the first",
        began.elapsed()
    );

    // The wait that is over makes room for the next one.
    keeper.requests.note_missed();
    keeper.catch_up_after_missed_block();
    keeper.wait_for_background();
    assert_eq!(passes(), 3, "a third is waited for and started in its turn");
}

/// `TriggerActiveReSyncPass` ends with `catchUpAfterMissedBlock`: a pass
/// that leaves a block to be fetched is followed by another without anyone
/// asking. Here a seed refuses to send its blocks: it is excused once,
/// the pass that follows at once asks it again, and then it is set aside.
#[test]
fn a_pass_that_leaves_something_to_fetch_is_followed_by_another() {
    let (mined, _full, peer, source) = behind_a_seed(8);
    *peer.batches.lock().unwrap() = vec![Batch::Refuse];
    let keeper = Arc::clone(&mined.node.keeper);
    keeper.trigger_pass();
    keeper.wait_for_background();
    assert_eq!(peer.asked("/blocks/batch"), 2, "asked in two passes");
    assert!(mined.is_set_aside(&source));
    assert!(!keeper.requests.has_missed());
    assert!(!keeper.requests.is_running());
}

/// The rest of the node, as a test tells it to be: one node to ask, which
/// holds a list of blocks.
struct OneNode {
    blocks: Vec<Block>,
    asked_for_blocks: AtomicUsize,
    /// What it does when asked for blocks the second time.
    then: Then,
}

enum Then {
    Blocks,
    Panic,
}

impl Others for OneNode {
    fn tiers(&self) -> Vec<Vec<String>> {
        vec![vec!["the one node".to_string()]]
    }

    fn chain_status(&self, _source: &str) -> (i64, Option<BigUint>) {
        (
            self.blocks.len() as i64 - 1,
            work_of(&self.blocks).parse().ok(),
        )
    }

    fn block_hash(&self, _source: &str, height: i64) -> Option<String> {
        Some(
            self.blocks
                .get(height as usize)
                .map_or_else(|| "none".to_string(), |block| block.hash.clone()),
        )
    }

    fn block_batch(&self, _source: &str, start: i64) -> (Vec<Block>, bool) {
        let nth = self.asked_for_blocks.fetch_add(1, Ordering::SeqCst) + 1;
        if nth == 2 && matches!(self.then, Then::Panic) {
            panic!("the rest of the node came to a sudden end");
        }
        // One block in each answer.
        let batch = self
            .blocks
            .get(start as usize)
            .map(|block| vec![block.clone()])
            .unwrap_or_default();
        (batch, true)
    }
}

/// A node at block 5 of these blocks, with nothing but `others` around it.
fn node_with(others: Arc<OneNode>) -> (Arc<Keeper>, tempfile::TempDir) {
    let mined = start_test_node("devnet");
    let folder = tempfile::tempdir().unwrap();
    let chain = StoredChain::open(folder.path().join("chain.redb"), mined.network().clone())
        .expect("a new chain file");
    let keeper = Arc::new(Keeper::new(
        chain,
        Box::new(NoRandomX),
        1,
        Arc::new(SetClock::new()),
        others.clone(),
        "cvn_devnet.db",
    ));
    for block in &others.blocks[1..=5] {
        keeper
            .with_file(|chain| chain.store(block.clone(), &NoRandomX))
            .expect("a block of the chain");
    }
    (keeper, folder)
}

/// A pass holds two things for the whole node: "a pass is running" and
/// "the chain is being changed". If it came to a sudden end and kept them,
/// no pass would ever run again and the miner would never start again. It
/// gives both back however it ends. (In the Go program a sudden end stops
/// the whole program.)
#[test]
fn a_pass_that_comes_to_a_sudden_end_gives_back_what_it_holds() {
    let mut mined = start_test_node("devnet");
    let full = mined.build_test_chain(12);
    let others = Arc::new(OneNode {
        blocks: full.clone(),
        asked_for_blocks: AtomicUsize::new(0),
        then: Then::Panic,
    });
    let (keeper, _folder) = node_with(others);
    let ended = {
        let keeper = Arc::clone(&keeper);
        std::thread::spawn(move || keeper.run_one_pass()).join()
    };
    assert!(ended.is_err(), "the pass was to come to a sudden end");
    assert_eq!(keeper.height(), 6, "one block was stored before the end");
    assert_eq!(keeper.pauses(), 1, "the node was standing still");
    assert!(!keeper.is_changing(), "the node was left standing still");
    assert!(
        !keeper.requests.is_running(),
        "a pass that is over is still said to be running"
    );
    // And the next pass runs.
    let others = Arc::new(OneNode {
        blocks: full,
        asked_for_blocks: AtomicUsize::new(0),
        then: Then::Blocks,
    });
    let (keeper, _folder) = node_with(others);
    assert!(keeper.run_one_pass());
    assert_eq!(keeper.height(), 12);
}

/// One node that is asked down its own connection, as a test tells it to
/// be, with what the pass told the rest of the node about it.
struct Wired {
    source: String,
    blocks: Vec<Block>,
    /// Whether it sends its blocks when asked.
    sends: bool,
    /// Whether some question put down its connection got no answer.
    gave_no_answer: bool,
    /// A block a neighbour hands this node while the source is asked for
    /// blocks, and the node it is handed to.
    meanwhile: Mutex<Option<(Block, std::sync::Weak<Keeper>)>>,
    chosen: Mutex<Vec<String>>,
    good_records: Mutex<Vec<String>>,
}

impl Others for Wired {
    fn tiers(&self) -> Vec<Vec<String>> {
        vec![vec![self.source.clone()]]
    }

    fn chain_status(&self, _source: &str) -> (i64, Option<BigUint>) {
        (
            self.blocks.len() as i64 - 1,
            work_of(&self.blocks).parse().ok(),
        )
    }

    fn block_hash(&self, _source: &str, height: i64) -> Option<String> {
        self.blocks
            .get(height as usize)
            .map(|block| block.hash.clone())
    }

    fn block_batch(&self, _source: &str, start: i64) -> (Vec<Block>, bool) {
        if let Some((block, keeper)) = self.meanwhile.lock().unwrap().take() {
            assert!(keeper.upgrade().unwrap().place_on_tip(&block));
        }
        if !self.sends {
            return (Vec::new(), false);
        }
        (
            self.blocks.iter().skip(start as usize).cloned().collect(),
            true,
        )
    }

    fn note_wire_source_chosen(&self, source: &str) {
        self.chosen.lock().unwrap().push(source.to_string());
    }

    fn wire_source_gave_no_answer(&self, source: &str) -> bool {
        assert_eq!(source, self.source);
        self.gave_no_answer
    }

    fn note_good_block_from(&self, host: &str) {
        self.good_records.lock().unwrap().push(host.to_string());
    }
}

/// A node at block 5 of a chain of eight, with one node to ask, named as
/// a test names it.
fn beside_a_wired_node(
    source: &str,
    sends: bool,
    gave_no_answer: bool,
) -> (Arc<Keeper>, Arc<Wired>, Vec<Block>, tempfile::TempDir) {
    beside_a_wired_node_that_sends(source, sends, gave_no_answer, |_| {})
}

/// The same, with the blocks the node asked sends spoilt as a test spoils
/// them. The chain that is given back is the chain as it was mined.
fn beside_a_wired_node_that_sends(
    source: &str,
    sends: bool,
    gave_no_answer: bool,
    spoil: impl FnOnce(&mut Vec<Block>),
) -> (Arc<Keeper>, Arc<Wired>, Vec<Block>, tempfile::TempDir) {
    let mut mined = start_test_node("devnet");
    let full = mined.build_test_chain(8);
    let mut sent = full.clone();
    spoil(&mut sent);
    let wired = Arc::new(Wired {
        source: source.to_string(),
        blocks: sent,
        sends,
        gave_no_answer,
        meanwhile: Mutex::new(None),
        chosen: Mutex::new(Vec::new()),
        good_records: Mutex::new(Vec::new()),
    });
    let folder = tempfile::tempdir().unwrap();
    let chain = StoredChain::open(folder.path().join("chain.redb"), mined.network().clone())
        .expect("a new chain file");
    let keeper = Arc::new(Keeper::new(
        chain,
        Box::new(NoRandomX),
        1,
        Arc::new(SetClock::new()),
        wired.clone(),
        "cvn_devnet.db",
    ));
    for block in &full[1..=5] {
        keeper
            .with_file(|chain| chain.store(block.clone(), &NoRandomX))
            .expect("a block of the chain");
    }
    (keeper, wired, full, folder)
}

/// `noteWireSourceChosen(source)`, and in the verdict "if storedFromSource
/// && isWireSource(source) { noteGoodBlockFrom(strings.Trim(
/// strings.TrimPrefix(source, wireSourcePrefix), "[]")) }": a node asked
/// down its own connection has had its turn once a pass chose it, and its
/// address earns a good record for blocks fetched from it and stored. The
/// address is the source's name without "wire://" and without brackets. A
/// node that was called earns none here.
#[test]
fn a_node_asked_down_its_connection_has_its_turn_and_earns_a_good_record() {
    for (source, good) in [
        ("wire://203.0.113.9", vec!["203.0.113.9"]),
        ("wire://[2001:db8::7]", vec!["2001:db8::7"]),
        ("http://203.0.113.9:28081", vec![]),
    ] {
        let (keeper, wired, _full, _folder) = beside_a_wired_node(source, true, false);
        assert!(keeper.run_one_pass());
        assert_eq!(keeper.height(), 8, "{source}");
        assert_eq!(*wired.chosen.lock().unwrap(), vec![source.to_string()]);
        assert_eq!(*wired.good_records.lock().unwrap(), good, "{source}");
        assert_eq!(
            keeper.sources.remembered_for_delivering(),
            vec![source.to_string()]
        );
    }
}

/// "case wireSourceGaveNoAnswer(source)": a node that gave no answer to
/// some question put down its connection is not set aside and not excused.
/// It was busy, or an answer was lost; it has had its turn.
#[test]
fn a_node_that_gave_no_answer_down_its_connection_is_not_set_aside() {
    let source = "wire://203.0.113.9";
    let (keeper, wired, _full, _folder) = beside_a_wired_node(source, false, true);
    assert!(keeper.run_one_pass());
    assert_eq!(keeper.height(), 5);
    let now = keeper.clock.instant();
    assert!(!keeper.sources.is_set_aside(source, now));
    assert!(
        keeper.sources.excused().is_empty(),
        "it is not excused either"
    );
    assert!(!keeper.requests.has_missed());
    assert!(wired.good_records.lock().unwrap().is_empty());
    let said: Vec<String> = keeper.take_said().iter().map(Said::to_string).collect();
    assert_eq!(
        said.last().map(String::as_str),
        Some(
            "\u{1f50c} [SYNC] wire://203.0.113.9 did not answer every question put down its connection. It is asked again when its turn comes."
        ),
        "{said:?}"
    );

    // The same node, when every question was answered: it sent no blocks,
    // and is excused once like any other.
    let (keeper, _wired, _full, _folder) = beside_a_wired_node(source, false, false);
    assert!(keeper.run_one_pass());
    assert_eq!(keeper.sources.excused(), vec![source.to_string()]);
    assert!(keeper.requests.has_missed());
}

/// "Only for a block that was fetched from it and stored. That the chain
/// grew while it had its turn is not enough: the block may have come from
/// a neighbour meanwhile, and a good record would then cost nothing but a
/// claim to hold a better chain."
#[test]
fn a_chain_that_grew_from_a_neighbour_earns_the_node_asked_no_good_record() {
    let source = "wire://203.0.113.9";
    let (keeper, wired, full, _folder) = beside_a_wired_node(source, false, false);
    *wired.meanwhile.lock().unwrap() = Some((full[6].clone(), Arc::downgrade(&keeper)));
    assert!(keeper.run_one_pass());
    assert_eq!(keeper.height(), 6, "the neighbour's block");
    assert!(
        wired.good_records.lock().unwrap().is_empty(),
        "nothing was fetched from the node that was asked"
    );
    // Nor is it remembered for delivering. (The Go program remembers it
    // whenever the chain grew, whoever the blocks came from: number 63 in
    // `PARITY.md`, mended in the Rust program.)
    assert!(
        keeper.sources.remembered_for_delivering().is_empty(),
        "it sent nothing, and is not remembered as having delivered"
    );
    // The chain grew, so it is not held to the chain it claimed either.
    assert!(!keeper.sources.is_set_aside(source, keeper.clock.instant()));
    assert!(keeper.sources.excused().is_empty());
    // (A source whose blocks were fetched and stored is remembered: see
    // `a_node_asked_down_its_connection_has_its_turn_and_earns_a_good_record`.)
}

/// "case TotalChainWork().Cmp(startWork) > 0": the Go program settles a
/// pass by whether the chain holds more work than when it began. A source
/// that sends one sound block and then one that is not valid has made the
/// chain grow, so it "delivered"; it is chosen again at the next pass,
/// sends the bad block first, and only then is set aside. That is number
/// 64 in `PARITY.md`, and is mended in the Rust program: the pass that
/// finds the bad block sets the source aside. The address of a node asked
/// down its own connection keeps the good record of the block that was
/// fetched from it and stored, as in the Go program.
#[test]
fn a_source_whose_chain_breaks_a_rule_part_way_is_set_aside_in_the_pass_that_finds_it_out() {
    for (source, good) in [
        ("wire://203.0.113.9", vec!["203.0.113.9"]),
        ("http://203.0.113.9:28081", vec![]),
    ] {
        // Block 7 is altered after it was mined: the identifier it carries
        // is no longer its own.
        let (keeper, wired, full, _folder) =
            beside_a_wired_node_that_sends(source, true, false, |blocks| {
                blocks[7].timestamp += 1;
            });
        keeper
            .sources
            .note_delivered(source, keeper.clock.instant());
        assert!(keeper.run_one_pass());
        assert_eq!(
            keeper.tip().hash,
            full[6].hash,
            "{source}: the sound block before the bad one is stored"
        );
        let said: Vec<String> = keeper.take_said().iter().map(Said::to_string).collect();
        assert!(
            said.iter().any(|sentence| sentence.ends_with(&format!(
                "[SYNC] Block #7 from {source} is not valid. Ending this pass."
            ))),
            "{said:?}"
        );
        assert!(
            keeper.sources.is_set_aside(source, keeper.clock.instant()),
            "{source}: it is chosen again at the next pass: {said:?}"
        );
        assert!(
            said.iter().any(|sentence| sentence.ends_with(&format!(
                "[SYNC] {source} claimed a better chain and did not deliver one. Not asking it again for 10 minutes."
            ))),
            "{said:?}"
        );
        assert!(
            keeper.sources.remembered_for_delivering().is_empty(),
            "{source}: set aside, it is not remembered as having delivered"
        );
        assert_eq!(*wired.good_records.lock().unwrap(), good, "{source}");
    }
}

/// Number 64 in `PARITY.md` again, where the mend stops. A source is held to
/// a block of its own only if that block breaks a rule while it stands on
/// the block this node holds below it. A block that is "not judged" because
/// it names another block below it says nothing against the source: an
/// honest node that replaced its newest blocks between two answers sends
/// just that. The pass is then settled as the Go program settles it, by
/// whether the chain grew ("case TotalChainWork().Cmp(startWork) > 0").
///
/// The node holds blocks 0 to 3. The seed holds 0 to 8 and answers with two
/// blocks at a time. Blocks 4 and 5 are fetched and stored. Before it
/// answers again the seed has replaced its blocks 5 to 8 by another branch,
/// 5 to 10, so its block 6 names a block 5 this node does not hold. The
/// pass ends there; the chain grew from the seed, which is remembered as
/// having delivered and is not set aside. The next pass finds block 4 as
/// the last block the two chains share and takes the seed's new branch.
#[test]
fn a_source_that_replaced_its_newest_blocks_between_two_answers_is_not_set_aside() {
    let mut mined = start_test_node("devnet");
    let first = mined.build_test_chain(8);
    mined.roll_back_to(4);
    mined.mined_after(first[4].timestamp, 6, "another-miner");
    let second = mined.local_chain();
    assert_eq!(second.len(), 11, "set-up: the other branch");
    assert_eq!(second[4].hash, first[4].hash, "set-up: block 4 is shared");
    assert_ne!(second[5].hash, first[5].hash, "set-up: block 5 is not");
    mined.roll_back_to(3);

    let peer = StandIn::honest("seed", &first);
    *peer.batch_size.lock().unwrap() = 2;
    let source = mined.as_only_seed(&peer);
    {
        let seed = Arc::downgrade(&peer);
        let second = second.clone();
        peer.on_request(move |path, nth| {
            if path != "/blocks/batch" || nth != 2 {
                return;
            }
            // The seed's newest blocks are replaced before it answers.
            let seed = seed.upgrade().expect("the seed");
            *seed.blocks.lock().unwrap() = second.iter().map(Block::to_json).collect();
            *seed.hashes.lock().unwrap() = second.iter().map(|b| b.hash.clone()).collect();
            seed.claim(second.len() as i64 - 1, &support::work_of(&second));
        });
    }
    let keeper = &mined.node.keeper;
    keeper.take_said();

    assert!(keeper.run_one_pass());
    assert_eq!(peer.asked("/blocks/batch"), 2);
    assert_eq!(
        keeper.tip().hash,
        first[5].hash,
        "blocks 4 and 5 of the first branch are stored"
    );
    let said: Vec<String> = keeper.take_said().iter().map(Said::to_string).collect();
    assert!(
        said.iter().any(|sentence| sentence.ends_with(&format!(
            "[SYNC] Block #6 from {source} is not valid. Ending this pass."
        ))),
        "{said:?}"
    );
    assert!(
        !mined.is_set_aside(&source),
        "a source that replaced its newest blocks was set aside: {said:?}"
    );
    assert_eq!(
        keeper.sources.remembered_for_delivering(),
        vec![source.clone()],
        "the chain grew from it"
    );

    // The next pass finds where the chains part now and takes the branch.
    assert!(keeper.run_one_pass());
    let said: Vec<String> = keeper.take_said().iter().map(Said::to_string).collect();
    assert_eq!(
        keeper.tip().hash,
        second[10].hash,
        "the new branch was not taken: {said:?}"
    );
    assert_eq!(keeper.hash_at(5), second[5].hash);
    assert!(!mined.is_set_aside(&source));
}

/// "if GetBlockByHeightFromDB(block.Index).Hash == block.Hash { continue }":
/// a block that fails the check is passed over if this node holds the very
/// same block. At a height where the node holds no block the Go program
/// reads an empty identifier, and a block that carries none equals it: the
/// block is passed over as one already held, and nothing is said of it.
/// That is number 65 in `PARITY.md`, and is mended in the Rust program: a
/// block with no identifier is a block that fails.
#[test]
fn a_block_with_no_identifier_is_a_block_that_fails_and_not_one_already_held() {
    let source = "wire://203.0.113.9";
    let (keeper, wired, full, _folder) =
        beside_a_wired_node_that_sends(source, true, false, |blocks| {
            blocks[6].hash = String::new();
        });
    assert!(keeper.run_one_pass());
    assert_eq!(keeper.tip().hash, full[5].hash, "nothing was stored");
    let said: Vec<String> = keeper.take_said().iter().map(Said::to_string).collect();
    assert!(
        said.iter().any(|sentence| sentence
            .ends_with("[SYNC] Block #6 from wire://203.0.113.9 is not valid. Ending this pass.")),
        "the block was passed over as one already held: {said:?}"
    );
    assert!(keeper.sources.is_set_aside(source, keeper.clock.instant()));
    assert!(wired.good_records.lock().unwrap().is_empty());
}

/// "default: forgetSyncDelivery(source); markSyncSourceBad(source, ...)": a
/// source that is set aside is no longer remembered as one that delivered,
/// however lately it did.
#[test]
fn a_source_set_aside_is_forgotten_as_one_that_delivered() {
    let source = "wire://203.0.113.9";
    let (keeper, _wired, _full, _folder) = beside_a_wired_node(source, false, false);
    keeper
        .sources
        .note_delivered(source, keeper.clock.instant());
    assert!(keeper.run_one_pass());
    assert_eq!(keeper.sources.excused(), vec![source.to_string()]);
    assert_eq!(
        keeper.sources.remembered_for_delivering(),
        vec![source.to_string()],
        "an excuse leaves it remembered"
    );
    assert!(keeper.run_one_pass());
    assert!(keeper.sources.is_set_aside(source, keeper.clock.instant()));
    assert!(
        keeper.sources.remembered_for_delivering().is_empty(),
        "set aside, it is forgotten"
    );
}

/// The hooks of `Others`: the blocks taken off are handed over oldest
/// first (their transfers go back to waiting), and every block stored is
/// handed over as it is stored.
#[test]
fn the_rest_of_the_node_is_told_of_blocks_taken_off_and_stored() {
    let mut mined = start_test_node("devnet");
    mined.build_test_chain(5);
    let shared = mined.local_chain();
    let mut at = shared[5].timestamp;
    for _ in 0..3 {
        at += 45;
        mined.extend_test_chain(at, &test_address("ours"), &[]);
    }
    let ours = mined.roll_back_to(5);
    let mut at = shared[5].timestamp;
    for _ in 0..8 {
        at += 1;
        mined.extend_test_chain(at, &test_address("theirs"), &[]);
    }
    let theirs = mined.local_chain();
    mined.put_branch_in_place(5, &ours);
    assert!(
        work_of(&theirs).parse::<u128>().unwrap() > work_of(&mined.local_chain()).parse().unwrap(),
        "set-up: the other branch must hold more work"
    );
    let peer = StandIn::honest("seed", &theirs);
    mined.as_only_seed(&peer);
    mined.node.world.removed.lock().unwrap().clear();
    mined.node.world.stored.lock().unwrap().clear();

    assert!(mined.node.keeper.run_one_pass());
    assert_eq!(mined.tip().hash, theirs[13].hash);
    // The blocks taken off are handed over on a thread of their own.
    mined.node.keeper.wait_for_background();
    let removed = mined.node.world.removed.lock().unwrap().clone();
    assert_eq!(removed, vec![ours], "the blocks taken off, oldest first");
    let stored = mined.node.world.stored.lock().unwrap().clone();
    assert_eq!(stored, theirs[6..].to_vec(), "the blocks stored, in order");
}

/// `ourBranchWork := new(big.Int).Sub(ourTipWork, ourAncestorWork)`: the
/// work of this node's own branch is what its records say of its newest
/// block less what they say of the shared block. If the records ran
/// backwards that is below nought, and the Go program then takes any
/// branch for more: `total.Cmp(workToBeat) > 0` holds for a branch of any
/// work at all. The node takes its own blocks off, and puts them back if
/// it finds nothing better. That is number 66 in `PARITY.md`, and is mended
/// in the Rust program: records that run backwards are this node's own
/// damage. The other branch does not win by them, no block is taken off,
/// the owner is told once, and the other node is not held to it.
#[test]
fn records_of_work_that_run_backwards_are_this_node_s_own_damage_and_no_branch_wins_by_them() {
    let mut mined = start_test_node("devnet");
    mined.build_test_chain(5);
    let shared = mined.local_chain();
    // The other branch: one block.
    mined.extend_test_chain(shared[5].timestamp + 1, &test_address("theirs"), &[]);
    let theirs = mined.local_chain();
    mined.roll_back_to(5);
    // This node's own: three blocks, which hold more work than that one.
    let mut at = shared[5].timestamp;
    for _ in 0..3 {
        at += 45;
        mined.extend_test_chain(at, &test_address("ours"), &[]);
    }
    let ours = mined.local_chain();
    let work = |blocks: &[Block]| work_of(blocks).parse::<u128>().unwrap();
    assert!(
        work(&ours[6..]) > work(&theirs[6..]),
        "set-up: this node's branch must hold the more work"
    );

    // Played as it stands, the node keeps its chain.
    let peer = StandIn::honest("seed", &theirs);
    peer.claim(6, &(work(&ours) + 1).to_string());
    let source = mined.as_only_seed(&peer);
    let keeper = &mined.node.keeper;
    assert!(keeper.run_one_pass());
    assert_eq!(mined.tip().hash, ours[8].hash);
    assert!(mined.is_set_aside(&source));

    // The same again, with the record of the work through the newest
    // block spoilt: one less than through the shared block.
    let mined = start_test_node("devnet");
    for block in &ours[1..] {
        mined.node.hold(block);
    }
    let keeper = &mined.node.keeper;
    let through_shared = keeper.with_chain(|chain| chain.work_through(5)).unwrap();
    keeper.with_file(|chain| {
        chain
            .raw_set(
                Table::Work,
                height_key(8).as_bytes(),
                Some(work_json(&ours[8].hash, through_shared - 1).as_bytes()),
            )
            .unwrap()
    });
    assert_eq!(keeper.total_work(), through_shared - 1);
    let peer = StandIn::honest("seed", &theirs);
    let source = mined.as_only_seed(&peer);
    mined.node.world.removed.lock().unwrap().clear();
    keeper.take_said();
    assert!(keeper.run_one_pass());
    keeper.wait_for_background();
    let said: Vec<String> = keeper.take_said().iter().map(Said::to_string).collect();
    assert_eq!(
        mined.tip().hash,
        ours[8].hash,
        "the branch of one block won by records that run backwards: {said:?}"
    );
    assert!(
        mined.node.world.removed.lock().unwrap().is_empty(),
        "blocks of this node's own were taken off: {said:?}"
    );
    assert_eq!(
        keeper.total_work(),
        through_shared - 1,
        "the records are as they were"
    );
    assert!(
        !mined.is_set_aside(&source),
        "the other node is not at fault"
    );
    // The owner is told once, in the words a pass has for records of work
    // it cannot go by. Nothing is said of changing to the other branch, or
    // of putting blocks back.
    let of_work: Vec<&str> = said
        .iter()
        .filter_map(|sentence| sentence.split_once("[CHAIN WORK] "))
        .map(|(_, sentence)| sentence)
        .collect();
    assert_eq!(
        of_work,
        [format!(
            "Keeping our chain and not comparing it with the branch from {source}: this node's records give less work through its newest block, #8, than through block #5 below it: this node's database is damaged. Stop this node and put back a backup."
        )],
        "{said:?}"
    );
}

// ---------------------------------------------------------------------------
// Placing one block
// ---------------------------------------------------------------------------

/// `placeOnTipJudged`: "The verdict is blockNotJudged whenever the block
/// was not checked at all: the chain was being changed, or the block does
/// not stand on the newest block." A block that comes while the chain is
/// being changed is noted as missed.
#[test]
fn a_block_is_placed_only_on_the_newest_block_and_only_while_the_chain_stands_still() {
    let mut mined = start_test_node("devnet");
    let chain = mined.build_test_chain(6);
    mined.roll_back_to(4);
    let keeper = Arc::clone(&mined.node.keeper);
    assert_eq!(
        keeper.place_on_tip_judged(&chain[6]),
        (false, Verdict::NotJudged),
        "a block two above the newest"
    );
    assert_eq!(
        keeper.place_on_tip_judged(&chain[4]),
        (false, Verdict::NotJudged),
        "the newest block itself"
    );
    let mut other_parent = chain[5].clone();
    other_parent.prev_hash = chain[3].hash.clone();
    assert_eq!(
        keeper.place_on_tip_judged(&other_parent),
        (false, Verdict::NotJudged),
        "a block that stands on another block"
    );
    assert!(!keeper.requests.has_missed());
    assert_eq!(
        keeper.place_on_tip_judged(&chain[5]),
        (true, Verdict::Sound)
    );
    assert_eq!(mined.tip().hash, chain[5].hash);
    assert!(keeper.place_on_tip(&chain[6]));
    assert_eq!(mined.tip().hash, chain[6].hash);
}

/// What the owner is to be told is kept until somebody takes it, and no
/// more than `SAID_KEPT` sentences of it: the oldest is let go. (The Go
/// program writes each line out at once and keeps none.)
#[test]
fn no_more_than_so_many_sentences_are_kept_for_the_owner() {
    let mined = start_test_node("devnet");
    let keeper = &mined.node.keeper;
    assert_eq!(SAID_KEPT, 1024);
    // Each kind of trouble is said once in ten minutes, so the clock is
    // moved on between them.
    for number in 0..SAID_KEPT + 3 {
        keeper.say_own_damage("block", &number.to_string());
        mined.node.clock.move_on(OWN_DAMAGE_RETRY);
    }
    let said = keeper.take_said();
    assert_eq!(said.len(), SAID_KEPT);
    assert_eq!(
        said[0],
        Said::OwnDamage(own_damage_sentence("3", "cvn_devnet.db")),
        "the three oldest were let go"
    );
    assert_eq!(
        said[SAID_KEPT - 1],
        Said::OwnDamage(own_damage_sentence(
            &(SAID_KEPT + 2).to_string(),
            "cvn_devnet.db"
        ))
    );
    assert!(keeper.take_said().is_empty(), "what was taken is gone");
}

// ---------------------------------------------------------------------------
// The chain as networking sees it
// ---------------------------------------------------------------------------

#[test]
fn networking_is_answered_from_the_chain_the_node_keeps() {
    let mut mined = start_test_node("devnet");
    let chain = mined.build_test_chain(4);
    let keeper = &mined.node.keeper;
    assert_eq!(keeper.as_chain().tip(), (4, chain[4].hash.clone()));
    assert_eq!(keeper.as_chain().block_at(2), Some(chain[2].clone()));
    assert_eq!(keeper.as_chain().block_at(5), None);
    assert!(!keeper.as_chain().is_changing());
    assert_eq!(keeper.as_chain().work_through(4), work_of(&chain));
    assert_eq!(keeper.as_chain().work_through(2), work_of(&chain[..3]));
    let mut ran = 0;
    keeper.as_chain().held_still(&mut || ran += 1);
    assert_eq!(
        ran, 1,
        "what is asked with the chain held still is asked once"
    );
}

trait AsChain {
    fn as_chain(&self) -> &dyn cvn_net::chain::Chain;
}

impl AsChain for Arc<Keeper> {
    fn as_chain(&self) -> &dyn cvn_net::chain::Chain {
        self.as_ref()
    }
}

// ---------------------------------------------------------------------------
// The download at the start, and the look for a node that is ahead
// ---------------------------------------------------------------------------

/// `beginInitialDownload`: "If an earlier run ended before its download was
/// settled, the height that run started from still stands", when it is
/// lower and not below nought. The height is kept in the file either way.
#[test]
fn a_download_begins_from_the_height_an_earlier_run_left_if_that_is_lower() {
    for (left, begins_from) in [
        (None, 6),
        (Some("3"), 3),
        (Some("0"), 0),
        (Some("6"), 6),
        (Some("9"), 6),
        (Some("-1"), 6),
        (Some("three"), 6),
        (Some(""), 6),
    ] {
        let mut mined = start_test_node("devnet");
        mined.build_test_chain(6);
        let keeper = &mined.node.keeper;
        if let Some(left) = left {
            keeper.with_file(|chain| {
                chain
                    .raw_set(
                        Table::Meta,
                        b"unsettled_download_from",
                        Some(left.as_bytes()),
                    )
                    .unwrap()
            });
        }
        keeper.begin_initial_download();
        assert_eq!(
            keeper.download.standing(),
            (true, begins_from, false),
            "an earlier run left {left:?}"
        );
        assert_eq!(keeper.download.bounds(), (begins_from, begins_from));
        assert_eq!(
            keeper.with_chain(|chain| chain.unsettled_download_from()),
            Some(begins_from.to_string().into_bytes()),
            "an earlier run left {left:?}"
        );
    }
}

/// `runChainLagWatchdog`: a pass is started for a node three blocks ahead,
/// or for one that is no higher and holds more work. A node one or two
/// blocks ahead is ordinary. Nothing is looked for while the chain is
/// being changed, and the first node that gives cause ends the look.
#[test]
fn a_node_three_blocks_ahead_or_with_more_work_starts_a_pass() {
    let mut mined = start_test_node("devnet");
    let full = mined.build_test_chain(12);
    mined.roll_back_to(5);
    let keeper = Arc::clone(&mined.node.keeper);
    let our_work: u128 = work_of(&full[..6]).parse().unwrap();
    let peer = StandIn::honest("node", &full[..6]);
    let url = peer.serve();
    let look = |height: i64, work: &str| -> (bool, Vec<String>) {
        peer.claim(height, work);
        let started = keeper.look_for_lag(std::slice::from_ref(&url));
        keeper.wait_for_background();
        let said = keeper
            .take_said()
            .iter()
            .map(Said::to_string)
            .filter(|line| line.contains("[LAG WATCHDOG]"))
            .collect();
        (started, said)
    };
    let same = our_work.to_string();
    let more = (our_work + 1).to_string();
    assert_eq!(look(5, &same), (false, vec![]));
    assert_eq!(
        look(7, &more),
        (false, vec![]),
        "two blocks ahead is ordinary"
    );
    assert_eq!(
        look(8, &same),
        (
            true,
            vec![format!(
                "\u{1fa7a} [LAG WATCHDOG] {url} is at height #8, we are at #5. Starting catch-up."
            )]
        )
    );
    assert_eq!(
        look(5, &more),
        (
            true,
            vec![format!(
                "\u{1fa7a} [LAG WATCHDOG] {url} holds more total work at height #5 than our chain at #5. Comparing chains."
            )]
        )
    );
    assert!(
        look(3, &more).0,
        "a lower chain with more work gives cause too"
    );
    assert_eq!(
        look(0, &more),
        (false, vec![]),
        "a node at no height did not answer"
    );
    assert_eq!(
        look(5, ""),
        (false, vec![]),
        "a node that does not say its work"
    );
    assert_eq!(look(6, ""), (false, vec![]));

    // The first node that gives cause ends the look.
    peer.claim(8, &same);
    let before = peer.asked("/tip");
    assert!(keeper.look_for_lag(&[url.clone(), url.clone()]));
    keeper.wait_for_background();
    keeper.take_said();
    // (The pass it started asks the node once more.)
    assert!(peer.asked("/tip") - before <= 2);
}

/// `trustedSourceClaimsBetter`: only the seeds and the nodes the owner
/// named are asked, and one that is set aside is passed over.
#[test]
fn only_a_seed_that_is_not_set_aside_keeps_a_download_going() {
    let (mined, full, peer, source) = behind_a_seed(12);
    let keeper = &mined.node.keeper;
    assert!(keeper.trusted_source_claims_better());
    keeper.sources.set_aside(
        &source,
        "was set aside by the test",
        mined.node.clock.instant(),
    );
    let before = peer.asked("/tip");
    assert!(!keeper.trusted_source_claims_better());
    assert_eq!(peer.asked("/tip"), before, "a seed set aside is not asked");

    // A node that merely delivered before is not asked at all.
    let (mined, _full, _peer, _source) = behind_a_seed(6);
    let keeper = &mined.node.keeper;
    let other = StandIn::honest("other", &full);
    let other_url = other.serve();
    keeper
        .sources
        .note_delivered(&other_url, mined.node.clock.instant());
    // The seed holds six blocks and this node five of them.
    assert!(keeper.trusted_source_claims_better());
    mined.node.keeper.trigger_pass();
    mined.node.keeper.wait_for_background();
    assert_eq!(
        mined.tip().height,
        6,
        "the seed was caught up from first, though another node claims more"
    );
    let before = other.asked("/tip");
    assert!(
        !keeper.trusted_source_claims_better(),
        "no seed claims better now"
    );
    assert_eq!(other.asked("/tip"), before);
}

/// `nodesThatAreNotSeeds`: the nodes the owner named and every node a pass
/// may ask, each once, without the seeds.
#[test]
fn the_nodes_that_are_not_seeds_are_the_owners_and_the_remembered() {
    let mut mined = start_test_node("devnet");
    mined.build_test_chain(3);
    let keeper = &mined.node.keeper;
    let world = &mined.node.world;
    let seed = "http://10.0.0.1:28081".to_string();
    let named = "http://10.0.0.2:28081".to_string();
    let both = "http://10.0.0.3:28081".to_string();
    let delivered = "http://10.0.0.4:28081".to_string();
    *world.seeds.lock().unwrap() = vec![seed.clone(), both.clone()];
    *world.operator.lock().unwrap() = vec![named.clone(), both.clone()];
    keeper
        .sources
        .note_delivered(&delivered, mined.node.clock.instant());
    assert_eq!(
        keeper.nodes_that_are_not_seeds(),
        vec![named, delivered],
        "a seed the owner also named is still a seed"
    );
}

/// "if tries >= chainComparisonsPerPass { ... blameless = true;
/// noteSyncMissed(); return }": when this node's newest block is another
/// one after each of three comparisons, the pass gives up, another is asked
/// for, and the source is not blamed. Here the newest block changes because
/// blocks are taken off while the source is asked, so the chain holds less
/// work at the end than at the start and the source has plainly delivered
/// nothing: it is neither set aside nor excused.
#[test]
fn a_newest_block_that_keeps_changing_is_not_held_against_the_source() {
    let mut mined = start_test_node("devnet");
    mined.build_test_chain(12);
    let theirs = mined.local_chain();
    mined.roll_back_to(8);
    let peer = StandIn::honest("seed", &theirs);
    let source = mined.as_only_seed(&peer);
    let keeper = Arc::downgrade(&mined.node.keeper);
    // A comparison asks the source twice when the chains agree: for its
    // block at the lowest height looked at, and for its block at the
    // height of this node's newest. A block is taken off at the second.
    peer.on_request(move |path, nth| {
        if path == "/blockhash" && nth % 2 == 0 {
            let keeper = keeper.upgrade().expect("the node");
            let _still = keeper.hold_still();
            let height = keeper.height();
            assert_eq!(keeper.roll_back_to(height - 1).len(), 1);
        }
    });
    let keeper = &mined.node.keeper;
    keeper.take_said();
    assert!(keeper.run_one_pass());
    // Two questions for each of three comparisons, and a block gone at each.
    assert_eq!(peer.asked("/blockhash"), 6);
    assert_eq!(keeper.height(), 5);
    let said: Vec<String> = keeper.take_said().iter().map(Said::to_string).collect();
    assert!(
        said.iter().any(|sentence| sentence
            == &format!(
                "\u{1f501} [SYNC] Our newest block kept changing while our chain was compared with {source}. Comparing again shortly."
            )),
        "{said:?}"
    );
    assert!(!mined.is_set_aside(&source), "the source was set aside");
    assert!(
        keeper.sources.excused().is_empty(),
        "the source was excused"
    );
    assert!(keeper.requests.has_missed(), "another pass is asked for");
}

/// "if depth := countedReorgDepth(tip.Index, ancestor); !reorgDepthAllowed(
/// depth)": the limit on replacing blocks is held to once more with the
/// chain held still, after the chains were compared. How far back the
/// comparing looks is worked out before it, from the bookkeeping of a
/// download as it then stood. Here a download that is open lets the
/// comparing look all the way back, and is found to have been no download
/// at all while the source is asked. With the chain held still, the three
/// blocks this node would lose count against a limit of two, and it keeps
/// its chain.
#[test]
fn the_limit_on_replacing_blocks_is_held_to_again_once_the_chain_stands_still() {
    let mut mined =
        node::start_test_node_with("devnet", |network| network.economics.reorg_limit_blocks = 2);
    mined.build_test_chain(5);
    let shared = mined.local_chain();
    let mut at = shared[5].timestamp;
    for _ in 0..3 {
        at += 45;
        mined.extend_test_chain(at, &test_address("ours"), &[]);
    }
    let ours = mined.roll_back_to(5);
    let mut at = shared[5].timestamp;
    for _ in 0..8 {
        at += 1;
        mined.extend_test_chain(at, &test_address("theirs"), &[]);
    }
    let theirs = mined.local_chain();
    mined.put_branch_in_place(5, &ours);
    let our_newest = mined.tip().hash;
    let peer = StandIn::honest("seed", &theirs);
    let source = mined.as_only_seed(&peer);
    // A download from the first block on that is still open: none of this
    // node's blocks counts against the limit.
    mined.node.keeper.download.set(0, 0, true);
    assert_eq!(mined.node.keeper.download.counted_reorg_depth(8, 5), 0);
    let keeper = Arc::downgrade(&mined.node.keeper);
    peer.on_request(move |path, _nth| {
        if path == "/blockhash" {
            // No download after all: every block counts.
            keeper
                .upgrade()
                .expect("the node")
                .download
                .set(0, 0, false);
        }
    });
    let keeper = &mined.node.keeper;
    assert_eq!(keeper.download.counted_reorg_depth(8, 5), 0, "set-up");
    keeper.take_said();
    assert!(keeper.run_one_pass());
    assert_eq!(mined.tip().hash, our_newest, "the node replaced its blocks");
    let said: Vec<String> = keeper.take_said().iter().map(Said::to_string).collect();
    assert!(
        said.iter().any(|sentence| sentence
            == &format!(
                "\u{1f6d1} [REORG LIMIT] {source} offers a chain that parts from ours 3 blocks back. This node does not replace more than 2 of its own blocks, so it keeps its chain."
            )),
        "{said:?}"
    );
}

// ---------------------------------------------------------------------------
// What the tests above let through
//
// Small faults were put into the code one at a time, and each of the tests
// below was written for one that nothing noticed. Each says which line of
// the Go program it was worked out from.
// ---------------------------------------------------------------------------

/// A keeper on a file of its own, with these other nodes and this clock,
/// that holds the miner's chain from block 1 up to block `upto`.
fn keeper_of(
    mined: &Mined,
    others: Arc<dyn Others>,
    clock: Arc<dyn Clock>,
    upto: usize,
) -> (Arc<Keeper>, tempfile::TempDir) {
    let folder = tempfile::tempdir().unwrap();
    let chain = StoredChain::open(folder.path().join("chain.redb"), mined.network().clone())
        .expect("a new chain file");
    let keeper = Arc::new(Keeper::new(
        chain,
        Box::new(NoRandomX),
        1,
        clock,
        others,
        "cvn_devnet.db",
    ));
    hold_blocks(&keeper, &mined.local_chain()[1..][..upto]);
    (keeper, folder)
}

/// Stores these blocks in the keeper's file, one after another.
fn hold_blocks(keeper: &Keeper, blocks: &[Block]) {
    for block in blocks {
        keeper
            .with_file(|chain| chain.store(block.clone(), &NoRandomX))
            .expect("a block of the chain");
    }
}

/// What a test does at the moment a node is first asked something.
type Whenever = Box<dyn FnOnce() + Send>;

/// The rest of the node, as the settling of a download asks of it: which
/// nodes there are, and what any of them says it holds at a height.
#[derive(Default)]
struct Vouching {
    /// What a pass may ask.
    tiers: Vec<Vec<String>>,
    /// The nodes the owner named.
    operator: Vec<String>,
    /// The seeds' download addresses.
    seeds: Vec<String>,
    /// Those of the seeds that are on this machine.
    on_this_machine: Vec<String>,
    private: bool,
    /// The identifier every node gives for the block it is asked about.
    holds: Mutex<String>,
    /// Done when a node is first asked for a block's identifier, with
    /// nothing held.
    first_asked: Mutex<Option<Whenever>>,
    /// The nodes asked for a block's identifier, in order.
    asked: Mutex<Vec<String>>,
}

impl Others for Vouching {
    fn tiers(&self) -> Vec<Vec<String>> {
        self.tiers.clone()
    }

    fn chain_status(&self, _source: &str) -> (i64, Option<BigUint>) {
        (0, None)
    }

    fn block_hash(&self, source: &str, _height: i64) -> Option<String> {
        self.asked.lock().unwrap().push(source.to_string());
        let first = self.first_asked.lock().unwrap().take();
        if let Some(first) = first {
            first();
        }
        Some(self.holds.lock().unwrap().clone())
    }

    fn block_batch(&self, _source: &str, _start: i64) -> (Vec<Block>, bool) {
        (Vec::new(), false)
    }

    fn operator_sources(&self) -> Vec<String> {
        self.operator.clone()
    }

    fn seed_urls(&self) -> Vec<String> {
        self.seeds.clone()
    }

    fn skip_seed_on_this_machine(&self, seed: &str) -> bool {
        self.on_this_machine.iter().any(|skipped| skipped == seed)
    }

    fn is_private(&self) -> bool {
        self.private
    }
}

/// A clock that goes by the machine's time, can be moved on by a test, and
/// counts how often it was asked for the moment in nanoseconds.
struct CountedClock {
    started: Instant,
    moved_on: AtomicI64,
    asked_nanos: AtomicUsize,
}

impl CountedClock {
    fn new() -> Self {
        CountedClock {
            started: Instant::now(),
            moved_on: AtomicI64::new(0),
            asked_nanos: AtomicUsize::new(0),
        }
    }

    fn move_on(&self, by: Duration) {
        self.moved_on
            .fetch_add(by.as_nanos() as i64, Ordering::SeqCst);
    }

    fn times_asked(&self) -> usize {
        self.asked_nanos.load(Ordering::SeqCst)
    }
}

impl Clock for CountedClock {
    fn unix(&self) -> i64 {
        support::NOW
    }

    fn unix_nanos(&self) -> i64 {
        self.asked_nanos.fetch_add(1, Ordering::SeqCst);
        support::NOW * 1_000_000_000
            + self.started.elapsed().as_nanos() as i64
            + self.moved_on.load(Ordering::SeqCst)
    }

    fn instant(&self) -> Instant {
        Instant::now()
    }
}

/// `catchUpAfterMissedBlock`: "time.AfterFunc(wait, ...)". The pass for a
/// missed block that came too soon after the last is waited for, asleep, and
/// then started. A node that did not sleep but asked the time again and again
/// until the three seconds were over would take a core for them.
#[test]
fn a_pass_for_a_missed_block_waits_out_the_spacing_asleep() {
    let mined = start_test_node("devnet");
    let clock = Arc::new(CountedClock::new());
    let (keeper, _folder) = keeper_of(
        &mined,
        Arc::new(Vouching::default()),
        Arc::clone(&clock) as Arc<dyn Clock>,
        0,
    );
    keeper.requests.note_missed();
    // The three seconds are counted from the moment this first pass is
    // asked for, by a clock that goes with the machine's. So the wait is
    // measured from here: measured from the second asking it came out
    // short by however long the first pass took, and on a busy machine
    // that was sometimes more than the test allowed.
    let first_asked = Instant::now();
    keeper.catch_up_after_missed_block();
    keeper.wait_for_background();
    assert!(!keeper.requests.has_missed(), "the first follows at once");

    // By the clock 2.7 of the 3 seconds have gone by: 0.3 are left.
    clock.move_on(Duration::from_millis(2700));
    keeper.requests.note_missed();
    let asked_before = clock.times_asked();
    keeper.catch_up_after_missed_block();
    keeper.wait_for_background();
    assert!(
        !keeper.requests.has_missed(),
        "the pass for the missed block was started when the wait was over"
    );
    assert!(
        first_asked.elapsed() >= Duration::from_millis(290),
        "the 0.3 seconds left of the three were over {:?} after the first pass was asked for",
        first_asked.elapsed()
    );
    let asked = clock.times_asked() - asked_before;
    assert!(
        asked <= 6,
        "the clock was asked {asked} times while the node waited; it should be asked when the wait is asked for, when it is over, and when the pass ends, and be left alone between"
    );
}

/// `TriggerActiveReSyncPass`, "if heightNow, _ := probeChain(source);
/// heightNow >= next": a source that answered with no blocks from a height
/// it had reported, and still reports that very height, is asked once more.
/// One that no longer reports it has "answered = false" and is excused once.
#[test]
fn an_empty_answer_is_asked_for_again_when_the_source_still_reports_the_height() {
    // It reports block 6 still, which is the block asked for: asked again.
    let (mined, _full, peer, source) = behind_a_seed(6);
    *peer.batches.lock().unwrap() = vec![Batch::None, Batch::Blocks];
    let keeper = &mined.node.keeper;
    assert!(keeper.run_one_pass());
    assert_eq!(peer.asked("/blocks/batch"), 2, "asked a second time");
    assert_eq!(mined.tip().height, 6, "and the second answer was taken");
    assert!(!mined.is_set_aside(&source));
    assert!(keeper.sources.excused().is_empty());

    // It reports block 6 when chosen and block 5 when asked again: it no
    // longer holds the block asked for. Not asked again, and excused once.
    let (mined, full, peer, source) = behind_a_seed(6);
    *peer.batches.lock().unwrap() = vec![Batch::None, Batch::Blocks];
    *peer.claims.lock().unwrap() = vec![
        support::Claim {
            height: 6,
            work: work_of(&full),
        },
        support::Claim {
            height: 5,
            work: work_of(&full[..6]),
        },
    ];
    let keeper = &mined.node.keeper;
    assert!(keeper.run_one_pass());
    assert_eq!(peer.asked("/blocks/batch"), 1, "not asked a second time");
    assert_eq!(mined.tip().height, 5);
    assert!(!mined.is_set_aside(&source));
    assert_eq!(keeper.sources.excused(), vec![source]);
}

/// `TriggerActiveReSyncPass`: "if claimedHeight-next > 100": the bar is
/// drawn when more than a hundred blocks are still to come, as the first
/// blocks of the answer arrive, and not before. The source claims height 106
/// (a hundred to come from block 6) or 107 (a hundred and one).
#[test]
fn the_bar_is_drawn_only_when_more_than_a_hundred_blocks_are_still_to_come() {
    for (claimed, drawn) in [(106, false), (107, true)] {
        let (mined, full, peer, _source) = behind_a_seed(8);
        peer.claim(claimed, &work_of(&full));
        let keeper = &mined.node.keeper;
        keeper.take_said();
        assert!(keeper.run_one_pass());
        assert_eq!(mined.tip().height, 8, "claiming {claimed}");
        let said = keeper.take_said();
        assert_eq!(
            said.iter()
                .any(|line| matches!(line, Said::Downloading { .. })),
            drawn,
            "claiming block {claimed}: {said:?}"
        );
        if drawn {
            assert!(
                said.contains(&Said::Downloading {
                    next: 6,
                    claimed: 107
                }),
                "{said:?}"
            );
        }
    }
}

/// A network that sweeps every third block, so that a block at height 6 or
/// more needs the record of what the sweep of the block three below it
/// touched.
fn every_third_block_sweeps(network: &mut cvn_core::network::Network) {
    network.economics.sweep_interval_blocks = 3;
}

/// The record of what the sweep of one block touched is gone from the
/// node's file. A block at that height plus three can be judged but not
/// stored.
fn lose_the_sweep_record(mined: &Mined, height: i64) {
    mined
        .node
        .keeper
        .with_file(|chain| chain.raw_set(Table::Sweeps, height_key(height).as_bytes(), None))
        .expect("the file can be written");
}

/// `TriggerActiveReSyncPass`: "verdict := judgeBlock(block); if verdict ==
/// blockSound && !SaveBlockToStorageInternal(block) { verdict =
/// blockOwnDamage }". A block found sound that this node cannot store is
/// this node's own trouble: the pass ends without blaming the source, says
/// so, remembers it for ten minutes, and counts nothing as fetched.
#[test]
fn a_block_found_sound_that_cannot_be_stored_is_not_the_sources_fault() {
    let (mut mined, full) = {
        let mut mined = node::start_test_node_with("devnet", every_third_block_sweeps);
        let full = mined.build_test_chain(7);
        (mined, full)
    };
    mined.roll_back_to(5);
    // Block 6 sweeps what block 3 made, and the record of that is gone.
    lose_the_sweep_record(&mined, 3);
    let keeper = Arc::clone(&mined.node.keeper);
    assert_eq!(
        keeper.judge(&full[6]),
        Verdict::Sound,
        "set-up: the block is found sound"
    );
    let tip = mined.tip();
    let peer = StandIn::honest("seed", &full);
    let source = mined.as_only_seed(&peer);
    keeper.take_said();

    assert!(keeper.run_one_pass());
    let said = keeper.take_said();
    assert_eq!(mined.tip().hash, tip.hash, "{said:?}");
    assert!(
        said.contains(&Said::OwnFileInTheWay {
            height: 6,
            source: source.clone()
        }),
        "{said:?}"
    );
    assert!(
        said.contains(&Said::OwnDamage(own_damage_sentence(
            &block_trouble(6),
            "cvn_devnet.db"
        ))),
        "the owner is told: {said:?}"
    );
    assert!(
        !mined.is_set_aside(&source),
        "the source was set aside: {said:?}"
    );
    assert!(keeper.sources.excused().is_empty());
    assert!(
        keeper.sources.remembered_for_delivering().is_empty(),
        "nothing was delivered"
    );
    let now = keeper.clock.instant();
    assert!(
        keeper.own_damage.block_check_held_off(&tip.hash, now),
        "the next try on the same newest block is held off"
    );
    // The trouble was said under the kind "block", and so a trouble of the
    // kind "rollback" is still to be said. (`sayOwnDamage("block", ...)`)
    assert!(
        !keeper.own_damage.may_say("block", now),
        "the trouble with a block was not said as the kind it is"
    );
    assert!(keeper.own_damage.may_say("rollback", now));
}

/// `placeOnTipJudged` ends with "if verdict == blockOwnDamage {
/// ownTroubleWithBlock(block, tip.Hash) }": the owner is told, and the next
/// pass on the same newest block is held off for ten minutes.
#[test]
fn a_block_placed_on_the_newest_that_cannot_be_stored_is_said_and_holds_a_pass_off() {
    let mut mined = node::start_test_node_with("devnet", every_third_block_sweeps);
    let full = mined.build_test_chain(6);
    mined.roll_back_to(5);
    lose_the_sweep_record(&mined, 3);
    let keeper = Arc::clone(&mined.node.keeper);
    let tip = mined.tip();
    keeper.take_said();

    assert_eq!(
        keeper.place_on_tip_judged(&full[6]),
        (false, Verdict::OwnDamage)
    );
    assert_eq!(mined.tip().hash, tip.hash);
    let said = keeper.take_said();
    assert!(
        said.contains(&Said::OwnDamage(own_damage_sentence(
            &block_trouble(6),
            "cvn_devnet.db"
        ))),
        "the owner is told: {said:?}"
    );
    assert!(
        keeper
            .own_damage
            .block_check_held_off(&tip.hash, keeper.clock.instant()),
        "a pass on the same newest block is held off"
    );
    // The same trouble a minute later is not said again.
    mined.node.clock.move_on(Duration::from_secs(60));
    assert_eq!(
        keeper.place_on_tip_judged(&full[6]),
        (false, Verdict::OwnDamage)
    );
    assert!(
        !keeper
            .take_said()
            .iter()
            .any(|line| matches!(line, Said::OwnDamage(_))),
        "said again within ten minutes"
    );
}

/// `TriggerActiveReSyncPass`: "restoreChainLocked(ancestor, removed);
/// putBack = GetLatestBlockInternal().Hash == tip.Hash", and "if ownTrouble
/// && putBack { noteBlockNotCheckable(...) }". This node gave up two blocks
/// for a branch of three. The third block of that branch could not be
/// stored (this node's own file), the branch ended with less work than the
/// two, and they were to be put back; but the record that the second of them
/// needs is gone too. So only the first is put back, and that is said. The
/// wait before the next try is counted against the block the node ended on
/// only if it is its own newest block again; here it is not, and nothing is
/// held off: the next pass is what recovers.
#[test]
fn blocks_that_could_not_all_be_put_back_are_said_and_nothing_is_held_off() {
    let mut mined = node::start_test_node_with("devnet", every_third_block_sweeps);
    mined.build_test_chain(5);
    let shared = mined.local_chain();
    let mut at = shared[5].timestamp;
    for _ in 0..2 {
        at += 45;
        mined.extend_test_chain(at, &test_address("ours"), &[]);
    }
    let ours = mined.roll_back_to(5);
    assert_eq!(ours.len(), 2);
    let mut at = shared[5].timestamp;
    for _ in 0..3 {
        at += 1;
        mined.extend_test_chain(at, &test_address("theirs"), &[]);
    }
    let theirs = mined.local_chain();
    mined.put_branch_in_place(5, &ours);
    let work = |blocks: &[Block]| work_of(blocks).parse::<u128>().unwrap();
    assert!(
        work(&theirs) > work(&mined.local_chain()),
        "set-up: the other branch must hold more work"
    );
    assert_eq!(mined.tip().hash, ours[1].hash, "set-up");
    // Block 7 sweeps what block 4 made, and the record of that is gone: no
    // block at height 7 can be stored, theirs or ours.
    lose_the_sweep_record(&mined, 4);
    let peer = StandIn::honest("seed", &theirs);
    let source = mined.as_only_seed(&peer);
    let keeper = Arc::clone(&mined.node.keeper);
    keeper.take_said();

    assert!(keeper.run_one_pass());
    let said = keeper.take_said();
    assert!(
        said.contains(&Said::Restoring {
            count: 2,
            ancestor: 5
        }),
        "the pass went as far as putting the blocks back: {said:?}"
    );
    assert_eq!(
        mined.tip().hash,
        ours[0].hash,
        "only the first of the two was put back: {said:?}"
    );
    assert!(
        said.contains(&Said::CouldNotPutBack { height: 7 }),
        "the owner is told which block was not put back: {said:?}"
    );
    assert!(!mined.is_set_aside(&source), "{said:?}");
    assert!(
        !keeper
            .own_damage
            .block_check_held_off(&mined.tip().hash, keeper.clock.instant()),
        "something was held off on a block that is not the newest this node had"
    );
}

/// `TriggerActiveReSyncPass`: "if GetBlockByHeightFromDB(block.Index).Hash
/// == block.Hash { continue }". A block that fails because this node holds
/// that very block is no fault of the source, and nothing is said of it. Here
/// block 6 is in the node's file but the node's height still says 5 (what a
/// write that ended half way, or a neighbour's block taken another way,
/// leaves): the source's block 6 is found sound, cannot be stored because it
/// is stored, and is let pass.
#[test]
fn a_block_this_node_holds_already_is_not_called_invalid_nor_blamed() {
    let mut mined = start_test_node("devnet");
    let full = mined.build_test_chain(8);
    mined.roll_back_to(5);
    let held = full[6].to_json();
    mined
        .node
        .keeper
        .with_file(|chain| {
            chain.raw_set(
                Table::Blocks,
                height_key(6).as_bytes(),
                Some(held.as_bytes()),
            )
        })
        .expect("the file can be written");
    let peer = StandIn::honest("seed", &full);
    mined.as_only_seed(&peer);
    let keeper = &mined.node.keeper;
    assert_eq!(keeper.height(), 5, "set-up");
    assert_eq!(keeper.hash_at(6), full[6].hash, "set-up");
    keeper.take_said();

    assert!(keeper.run_one_pass());
    let said = keeper.take_said();
    assert!(
        said.iter()
            .any(|line| matches!(line, Said::Comparing { .. })),
        "set-up: the pass chose a source: {said:?}"
    );
    assert!(
        peer.asked("/blocks/batch") >= 1,
        "set-up: and asked it for blocks: {said:?}"
    );
    assert!(
        !said.iter().any(|line| matches!(
            line,
            Said::NotValid { .. } | Said::OwnFileInTheWay { .. } | Said::DatedAhead { .. }
        )),
        "a block this node holds was held against the source: {said:?}"
    );
}

/// `TriggerActiveReSyncPass`: "else if verdict == blockNotJudged &&
/// blockDatedJustAhead(block)". Only a block that was not judged is let off
/// for its date. A block that breaks a rule is not valid whatever its date:
/// here block 6 carries a version the chain does not use, and is dated 130
/// seconds ahead of the clock.
#[test]
fn a_block_that_breaks_a_rule_is_not_excused_for_being_dated_just_ahead() {
    let (mined, mut full, peer_of_full, _source) = behind_a_seed(6);
    drop(peer_of_full);
    full[6].version = 2;
    let peer = StandIn::honest("seed", &full);
    let source = mined.as_only_seed(&peer);
    let keeper = &mined.node.keeper;
    mined.node.clock.set_unix(full[6].timestamp - 130);
    assert_eq!(keeper.judge(&full[6]), Verdict::BreaksARule, "set-up");
    keeper.take_said();

    assert!(keeper.run_one_pass());
    let said = keeper.take_said();
    assert_eq!(mined.tip().height, 5, "{said:?}");
    assert!(
        said.contains(&Said::NotValid {
            height: 6,
            source: source.clone()
        }),
        "{said:?}"
    );
    assert!(
        !said
            .iter()
            .any(|line| matches!(line, Said::DatedAhead { .. })),
        "{said:?}"
    );
    assert!(
        mined.is_set_aside(&source),
        "a source that sent a block that breaks a rule is set aside"
    );
}

/// `IsSyncingActive` is what networking reads to know that a pass is changing
/// the chain. It is not set while chains are compared, and is set from the
/// first blocks that are to be added until the pass is over.
#[test]
fn networking_is_told_that_the_chain_is_changing_while_a_pass_changes_it() {
    let (mined, _full, peer, _source) = behind_a_seed(12);
    // One block in each answer, so that there are many requests.
    *peer.batch_size.lock().unwrap() = 1;
    let keeper = Arc::clone(&mined.node.keeper);
    let seen = Arc::new(Mutex::new(Vec::new()));
    {
        let (keeper, seen) = (Arc::downgrade(&keeper), Arc::clone(&seen));
        peer.on_request(move |path, nth| {
            if path == "/blocks/batch" {
                let keeper = keeper.upgrade().expect("the node");
                seen.lock()
                    .unwrap()
                    .push((nth, keeper.as_chain().is_changing()));
            }
        });
    }
    assert!(!keeper.as_chain().is_changing());
    assert!(keeper.run_one_pass());
    assert_eq!(mined.tip().height, 12);
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 7, "one request for each of blocks 6 to 12");
    assert_eq!(
        seen[0],
        (1, false),
        "nothing is changing before the first blocks are in hand"
    );
    assert!(
        seen[1..].iter().all(|(_, changing)| *changing),
        "the chain is changing once blocks are being added: {seen:?}"
    );
    assert!(!keeper.as_chain().is_changing(), "and not when it is over");
}

/// `runChainLagWatchdog`: "if atomic.LoadInt32(&IsSyncingActive) == 1 {
/// continue }" (a pass is changing the chain; the look waits for the next
/// minute). A look taken while a pass is between two answers of blocks asks
/// nobody and starts nothing.
#[test]
fn no_look_for_a_lag_is_taken_while_a_pass_is_changing_the_chain() {
    let (mined, full, peer, _source) = behind_a_seed(12);
    *peer.batch_size.lock().unwrap() = 1;
    let ahead = StandIn::honest("ahead", &full);
    ahead.claim(100, &work_of(&full));
    let ahead_url = ahead.serve();
    let keeper = Arc::clone(&mined.node.keeper);
    let looked = Arc::new(Mutex::new(None));
    {
        let (keeper, looked) = (Arc::downgrade(&keeper), Arc::clone(&looked));
        peer.on_request(move |path, nth| {
            if path == "/blocks/batch" && nth == 3 {
                let keeper = keeper.upgrade().expect("the node");
                *looked.lock().unwrap() =
                    Some(keeper.look_for_lag(std::slice::from_ref(&ahead_url)));
            }
        });
    }
    assert!(keeper.run_one_pass());
    assert_eq!(
        *looked.lock().unwrap(),
        Some(false),
        "a look taken while the chain was changing started a pass"
    );
    assert_eq!(
        ahead.asked("/tip"),
        0,
        "a look taken while the chain was changing asked a node"
    );
}

/// `runChainLagWatchdog`: "go TriggerActiveReSyncPass()". The look that
/// finds a node three blocks ahead starts a pass, and the pass fetches the
/// blocks.
#[test]
fn a_look_that_finds_a_node_far_ahead_has_the_blocks_fetched() {
    let (mined, _full, _peer, source) = behind_a_seed(12);
    let keeper = Arc::clone(&mined.node.keeper);
    assert_eq!(mined.tip().height, 5);
    assert!(keeper.look_for_lag(&[source]));
    keeper.wait_for_background();
    assert_eq!(mined.tip().height, 12);
}

/// The claims of a chain's node, one for each question it is asked about
/// its height: the height and the work of the chain up to that height.
fn claims_of(chain: &[Block], heights: &[i64]) -> Vec<support::Claim> {
    heights
        .iter()
        .map(|&height| support::Claim {
            height,
            work: work_of(&chain[..=height as usize]),
        })
        .collect()
}

/// `runInitialDownload`: "for pass := 0; pass < initialDownloadMaxPasses;
/// pass++ { ...TriggerActiveReSyncPass(); if no more work { break };
/// printDownloadProgress(); if !trustedSourceClaimsBetter() { break } }". A
/// download is as many passes as it takes while a seed claims better, and
/// each brings blocks. The seed here gives one block in each answer and
/// claims one block more each time it is asked, so that every pass brings
/// one block, and the question whether it still claims better is asked
/// between them. The first question put to it is by the first pass, the
/// second by the question after it, and so on.
#[test]
fn a_download_is_pass_after_pass_while_a_seed_claims_better() {
    let mut mined = start_test_node("devnet");
    let full = mined.build_test_chain(12);
    mined.roll_back_to(5);
    let peer = StandIn::honest("seed", &full);
    *peer.batch_size.lock().unwrap() = 1;
    *peer.claims.lock().unwrap() = claims_of(&full, &[6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11]);
    mined.as_only_seed(&peer);
    let keeper = Arc::clone(&mined.node.keeper);

    keeper.run_initial_download();
    keeper.wait_for_background();
    assert_eq!(
        mined.tip().height,
        11,
        "six passes brought a block each: {:?}",
        keeper.take_said()
    );
}

/// `runInitialDownload`: "for pass := 0; pass < initialDownloadOtherPasses;
/// pass++". Once the seeds have nothing more, the other nodes are given up to
/// three passes and no more. A seed that holds what this node holds, and
/// another node that claims one block more each time it is asked, so that
/// each pass brings a block: the first pass is the one of the seeds' turn,
/// and three follow.
#[test]
fn the_other_nodes_are_given_three_passes_after_the_seeds() {
    let mut mined = start_test_node("devnet");
    let full = mined.build_test_chain(20);
    mined.roll_back_to(5);
    let seed = StandIn::honest("seed", &full[..6]);
    mined.as_only_seed(&seed);
    let other = StandIn::honest("other", &full);
    *other.batch_size.lock().unwrap() = 1;
    *other.claims.lock().unwrap() = claims_of(&full, &[6, 7, 8, 9, 10, 11, 12, 13]);
    let other_url = other.serve();
    let keeper = Arc::clone(&mined.node.keeper);
    keeper
        .sources
        .note_delivered(&other_url, mined.node.clock.instant());

    keeper.run_initial_download();
    keeper.wait_for_background();
    assert_eq!(
        mined.tip().height,
        9,
        "one pass with the seeds' turn, three with the others: {:?}",
        keeper.take_said()
    );
    assert_eq!(other.asked("/tip"), 4);
}

/// `settleInitialDownload`: "wasOpen := initialDownload.open ... if wasOpen
/// { log.Printf(...) }". Two looks that settle the download at the same
/// moment say so once. The second look is made while the first waits for
/// the answer of a node.
#[test]
fn a_download_is_said_to_be_settled_once_when_two_looks_settle_it_together() {
    let mut mined = start_test_node("devnet");
    let full = mined.build_test_chain(6);
    let others = Arc::new(Vouching {
        operator: vec!["http://10.0.0.2:28081".to_string()],
        ..Vouching::default()
    });
    let (keeper, _folder) = keeper_of(&mined, others.clone(), Arc::new(SetClock::new()), 3);
    keeper.begin_initial_download();
    hold_blocks(&keeper, &full[4..=6]);
    // The block asked about is the one two below the newest, #4.
    *others.holds.lock().unwrap() = full[4].hash.clone();
    let again = Arc::downgrade(&keeper);
    *others.first_asked.lock().unwrap() = Some(Box::new(move || {
        again
            .upgrade()
            .expect("the node")
            .try_settle_initial_download();
    }));
    keeper.take_said();

    keeper.try_settle_initial_download();
    assert!(!keeper.download.standing().0, "settled");
    let said = keeper.take_said();
    assert_eq!(
        said.iter()
            .filter(|line| matches!(line, Said::Settled { .. }))
            .count(),
        1,
        "{said:?}"
    );
}

/// `nodesThatAreNotSeeds`: "append([][]string{operatorSyncSources},
/// tiers...)". The nodes the owner named are asked to vouch for the chain
/// whether or not the tiers a pass may ask list them.
#[test]
fn the_nodes_the_owner_named_are_asked_to_vouch_though_no_pass_lists_them() {
    let mut mined = start_test_node("devnet");
    let full = mined.build_test_chain(6);
    let named = "http://10.0.0.2:28081".to_string();
    let others = Arc::new(Vouching {
        operator: vec![named.clone()],
        ..Vouching::default()
    });
    let (keeper, _folder) = keeper_of(&mined, others.clone(), Arc::new(SetClock::new()), 3);
    keeper.begin_initial_download();
    hold_blocks(&keeper, &full[4..=6]);
    *others.holds.lock().unwrap() = full[4].hash.clone();
    keeper.take_said();

    keeper.try_settle_initial_download();
    assert_eq!(*others.asked.lock().unwrap(), vec![named]);
    assert!(!keeper.download.standing().0, "settled");
    assert!(keeper.take_said().contains(&Said::Settled {
        vouched_by: "A node that is not a seed holds".to_string(),
        tip: 6
    }));
}

/// `trySettleInitialDownload`: "seedsThatHold(height, ours) >= 2", and in
/// `seedsThatHold` "skipSeedOnThisMachine(seed)". A private node is settled
/// by two seeds that hold the block; a seed on this machine is not asked
/// and does not count.
#[test]
fn a_seed_on_this_machine_is_not_asked_to_vouch_for_a_private_node() {
    let near = "http://10.0.0.1:28081".to_string();
    let far = "http://10.0.0.2:28081".to_string();
    for (on_this_machine, settled, asked) in [
        (vec![near.clone()], false, vec![far.clone()]),
        (vec![], true, vec![near.clone(), far.clone()]),
    ] {
        let mut mined = start_test_node("devnet");
        let full = mined.build_test_chain(6);
        let others = Arc::new(Vouching {
            seeds: vec![near.clone(), far.clone()],
            on_this_machine: on_this_machine.clone(),
            private: true,
            ..Vouching::default()
        });
        let (keeper, _folder) = keeper_of(&mined, others.clone(), Arc::new(SetClock::new()), 3);
        keeper.begin_initial_download();
        hold_blocks(&keeper, &full[4..=6]);
        *others.holds.lock().unwrap() = full[4].hash.clone();

        keeper.try_settle_initial_download();
        assert_eq!(
            !keeper.download.standing().0,
            settled,
            "seeds on this machine: {on_this_machine:?}"
        );
        assert_eq!(
            *others.asked.lock().unwrap(),
            asked,
            "seeds on this machine: {on_this_machine:?}"
        );
    }
}

/// `trySettleInitialDownload`: "if !open { return }". A download that is
/// settled stays settled at the height it was settled at, however many
/// blocks come after, and however many nodes then vouch for them: what
/// came after is counted against the limit on replacing blocks.
#[test]
fn a_settled_download_is_not_settled_again_at_a_higher_block() {
    let mut mined = start_test_node("devnet");
    let full = mined.build_test_chain(6);
    let named = "http://10.0.0.2:28081".to_string();
    let others = Arc::new(Vouching {
        operator: vec![named],
        ..Vouching::default()
    });
    let (keeper, _folder) = keeper_of(&mined, others.clone(), Arc::new(SetClock::new()), 3);
    keeper.begin_initial_download();
    // Nothing was downloaded: settled at once, at block 3.
    keeper.try_settle_initial_download();
    assert!(!keeper.download.standing().0, "set-up: settled");
    assert_eq!(keeper.download.bounds(), (3, 3));

    hold_blocks(&keeper, &full[4..=6]);
    *others.holds.lock().unwrap() = full[4].hash.clone();
    keeper.try_settle_initial_download();
    assert_eq!(
        keeper.download.bounds(),
        (3, 3),
        "settled again at the newest block"
    );
    assert_eq!(
        keeper.download.counted_reorg_depth(6, 3),
        3,
        "the blocks that came after the download count"
    );
    assert!(
        others.asked.lock().unwrap().is_empty(),
        "nobody was asked about a download that is settled"
    );
}
