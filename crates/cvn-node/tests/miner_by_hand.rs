//! What a miner decides, worked out by hand from the Go code.
//!
//! `miner.rs` holds `miner.rs` of the node to the answers the Go program
//! gave. Three things those answers could not reach are here: the readiness
//! check (`evaluateMiningReadiness`, which asks real nodes), the asking of the
//! nodes (`probePeerHeights`), and the worker itself (`miningWorker`), which
//! the Go program runs for ever and the Rust one can be told to stop. Each
//! expected figure and sentence is worked out from the Go source, which the
//! comment above each test names.

#[path = "../../cvn-core/tests/common/mod.rs"]
mod common;
#[path = "go_pass/node.rs"]
mod node;
mod support;

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_core::block::{block_hash, reward_transaction_id};
use cvn_core::difficulty::{HEARTBEAT_LAUNCH_BLOCKS, HEARTBEAT_STALL_AFTER_SECONDS, target_hex};
use cvn_core::wire::Block;
use cvn_node::Keeper;
use cvn_node::built_in_miner::{
    MinerSaid, MinerSwitches, NONCES_PER_TEMPLATE, mining_threads, mining_worker,
};
use cvn_node::miner::{Looked, MiningHold, probe_peer_heights};

use common::test_address;
use node::{Mined, start_test_node};
use support::{NoRandomX, StandIn};

// ---------------------------------------------------------------------------
// The sentences, built from their code points
// ---------------------------------------------------------------------------

fn character(code_point: u32) -> char {
    char::from_u32(code_point).expect("a character")
}

/// What `setMiningHold` announces when a hold begins or its reason changes:
/// the pause sign (U+23F8) and the sign for a picture (U+FE0F), then the
/// words (mining_readiness.go, line 242).
fn waiting_sentence(reason: &str) -> String {
    format!(
        "{}{} [MINER] Waiting before mining: {reason}.",
        character(0x23f8),
        character(0xfe0f)
    )
}

/// What `setMiningHold` announces when a hold ends: the play sign (U+25B6)
/// and the sign for a picture (mining_readiness.go, line 248).
fn resumed_sentence() -> String {
    format!(
        "{}{} [MINER] This node is up to date. Mining resumed.",
        character(0x25b6),
        character(0xfe0f)
    )
}

/// The reason `decideMiningHold` gives for holding behind a node that is
/// ahead (mining_readiness.go, line 150).
fn behind_reason(best: i64, tip: i64) -> String {
    format!("the network is at block #{best} and this node is at #{tip}")
}

/// The reason `decideMiningHold` gives when nobody answered (line 155).
const SILENCE_REASON: &str = "no other node could be reached to confirm this node is up to date";

// ---------------------------------------------------------------------------
// Looking at whether to hold (evaluateMiningReadiness)
// ---------------------------------------------------------------------------

/// The date of the newest block in the tests of the look.
const TIP_DATE: i64 = 1_000_000;
/// A moment at which that block is stale (500 seconds old, past the 360).
const STALE_NOW: i64 = TIP_DATE + 500;

/// One look, and whether the other nodes were asked.
fn look(
    hold: &mut MiningHold,
    catching_up: bool,
    tip_height: i64,
    now: i64,
    anyone_to_ask: bool,
    answer: (i64, bool),
) -> (Looked, bool) {
    let asked = Cell::new(false);
    let looked = hold.look(
        catching_up,
        tip_height,
        TIP_DATE,
        now,
        anyone_to_ask,
        || {
            asked.set(true);
            answer
        },
    );
    (looked, asked.get())
}

/// A hold that is active, set as the Go program's `setMiningHold(true, ...)`
/// sets it.
fn held_for(reason: &str) -> MiningHold {
    let mut hold = MiningHold::default();
    assert!(hold.set(true, reason).is_some());
    hold
}

/// `evaluateMiningReadiness`: "if atomic.LoadInt32(&IsSyncingActive) == 1 {
/// return }" is its first line, before anything is read or set.
#[test]
fn nothing_is_done_while_the_node_is_catching_up() {
    // A hold in force stays, and is not announced as lifted, even though the
    // newest block is fresh and so would lift it.
    let mut hold = held_for("a reason");
    hold.set_network_height_heard(77);
    let (looked, asked) = look(&mut hold, true, 100, TIP_DATE + 10, true, (500, true));
    assert_eq!(looked, Looked::default());
    assert!(!asked);
    assert!(hold.is_active());
    assert_eq!(hold.reason_shown(), "a reason");
    assert_eq!(hold.network_height_heard(), 77);

    // A stale newest block with others to ask sets no hold and asks nobody.
    let mut hold = MiningHold::default();
    let (looked, asked) = look(&mut hold, true, 100, STALE_NOW, true, (500, true));
    assert_eq!(looked, Looked::default());
    assert!(!asked);
    assert!(!hold.is_active());
    assert_eq!(hold.network_height_heard(), 0);

    // And nobody to ask lifts nothing: the hold in force stays.
    let mut hold = held_for("a reason");
    let (looked, asked) = look(&mut hold, true, 100, STALE_NOW, false, (0, false));
    assert_eq!(looked, Looked::default());
    assert!(!asked);
    assert!(hold.is_active());
}

/// `evaluateMiningReadiness`: "if tipAge < miningStaleTipSeconds {
/// miningHoldTrackedHeight = -1; setMiningHold(false, ""); return }" with
/// `miningStaleTipSeconds` the 360 seconds of `HeartbeatStallAfterSeconds`
/// (8 x 45). `setMiningHold(false, ...)` says "Mining resumed" only if the
/// swap of `MiningHoldActive` to 0 found it 1 (lines 247 to 249).
#[test]
fn a_newest_block_younger_than_360_seconds_lifts_a_hold_and_nobody_is_asked() {
    assert_eq!(HEARTBEAT_STALL_AFTER_SECONDS, 360);
    // 359 seconds old: fresh.
    let mut hold = held_for("a reason");
    hold.set_network_height_heard(77);
    let (looked, asked) = look(&mut hold, false, 100, TIP_DATE + 359, true, (500, true));
    assert_eq!(looked.said, vec![resumed_sentence()]);
    assert!(!looked.resync);
    assert!(!asked);
    assert!(!hold.is_active());
    assert_eq!(
        hold.network_height_heard(),
        77,
        "the height heard is left as it was"
    );
    // With no hold in force nothing is said.
    let mut hold = MiningHold::default();
    let (looked, asked) = look(&mut hold, false, 100, TIP_DATE + 359, true, (500, true));
    assert_eq!(looked, Looked::default());
    assert!(!asked);
    assert!(!hold.is_active());
    // A newest block that is new, or dated after the clock, is fresh too.
    let mut hold = held_for("a reason");
    let (looked, asked) = look(&mut hold, false, 100, TIP_DATE - 50, true, (500, true));
    assert_eq!(looked.said, vec![resumed_sentence()]);
    assert!(!asked);
    // At 360 seconds the block is stale, and the others are asked.
    let mut hold = MiningHold::default();
    let (_, asked) = look(&mut hold, false, 100, TIP_DATE + 360, true, (100, true));
    assert!(asked, "a block 360 seconds old is stale");
}

/// `evaluateMiningReadiness` sets `miningHoldTrackedHeight = -1` when the tip
/// is fresh, so that the next stale spell begins its count of seconds anew:
/// `miningHoldTrackedHeight != tip.Index` then sets `miningHoldSinceUnix =
/// now`.
#[test]
fn a_fresh_newest_block_makes_the_hold_forget_the_height_it_was_tracking() {
    let mut hold = MiningHold::default();
    let behind = |best| (best, true);
    // Stale at height 100: held, counting from 1500.
    let (looked, _) = look(&mut hold, false, 100, STALE_NOW, true, behind(150));
    assert!(hold.is_active() && looked.resync);
    // The newest block is fresh for a moment (a block arrived, and then the
    // clock of the test is moved back to show a young tip).
    let (looked, _) = look(&mut hold, false, 100, TIP_DATE + 10, true, behind(150));
    assert_eq!(looked.said, vec![resumed_sentence()]);
    // Stale at the same height 200 seconds after the first look. Had the
    // height been kept, 200 seconds would have passed and the hold would end
    // (limit 120). It begins again instead.
    let (looked, _) = look(&mut hold, false, 100, STALE_NOW + 200, true, behind(150));
    assert!(hold.is_active(), "the count began again");
    assert!(looked.resync);
    assert_eq!(
        looked.said,
        vec![waiting_sentence(&behind_reason(150, 100))]
    );
    // And it ends 120 seconds after that look, not before.
    let (_, _) = look(
        &mut hold,
        false,
        100,
        STALE_NOW + 200 + 119,
        true,
        behind(150),
    );
    assert!(hold.is_active());
    let (looked, _) = look(
        &mut hold,
        false,
        100,
        STALE_NOW + 200 + 120,
        true,
        behind(150),
    );
    assert!(!hold.is_active());
    assert_eq!(looked.said, vec![resumed_sentence()]);
}

/// `evaluateMiningReadiness`: "if len(miningReadinessGateways()) == 0 {
/// setMiningHold(false, ""); return }" comes before `probePeerHeights`.
#[test]
fn with_nobody_to_ask_a_stale_block_lifts_the_hold_and_asks_nobody() {
    let mut hold = held_for("a reason");
    let (looked, asked) = look(&mut hold, false, 100, STALE_NOW, false, (500, true));
    assert_eq!(looked.said, vec![resumed_sentence()]);
    assert!(!looked.resync);
    assert!(!asked);
    assert!(!hold.is_active());
    // With no hold in force nothing is said and none is set.
    let mut hold = MiningHold::default();
    let (looked, asked) = look(&mut hold, false, 100, STALE_NOW, false, (500, true));
    assert_eq!(looked, Looked::default());
    assert!(!asked);
    assert!(!hold.is_active());
}

/// `evaluateMiningReadiness` with `decideMiningHold` (lines 143 to 151): a
/// node ahead holds the miner, with resync, until `heldSeconds >=
/// miningHoldBehindLimit` (120), when it lets go and still asks for a resync.
/// `heldSeconds` is `now - miningHoldSinceUnix`, set when the height first
/// seen stale was seen. `setMiningHold` announces only a new hold or a new
/// reason.
#[test]
fn a_node_ahead_holds_the_miner_for_120_seconds_at_the_same_height() {
    let mut hold = MiningHold::default();
    hold.set_network_height_heard(5);
    let (looked, asked) = look(&mut hold, false, 100, STALE_NOW, true, (150, true));
    assert!(asked);
    assert_eq!(
        looked.said,
        vec![waiting_sentence(&behind_reason(150, 100))]
    );
    assert!(looked.resync);
    assert!(hold.is_active());
    assert_eq!(hold.reason_shown(), behind_reason(150, 100));
    assert_eq!(hold.network_height_heard(), 150, "the height heard is kept");

    // 119 seconds later: still held, with the same reason, so nothing said.
    let (looked, _) = look(&mut hold, false, 100, STALE_NOW + 119, true, (150, true));
    assert!(looked.said.is_empty());
    assert!(looked.resync);
    assert!(hold.is_active());

    // 120 seconds later: let go, and the node still asks for a resync.
    let (looked, _) = look(&mut hold, false, 100, STALE_NOW + 120, true, (150, true));
    assert_eq!(looked.said, vec![resumed_sentence()]);
    assert!(
        looked.resync,
        "a claim that was not made good still resyncs"
    );
    assert!(!hold.is_active());
    assert_eq!(hold.network_height_heard(), 150);
}

/// The count of seconds starts again when the newest block changes (lines
/// 217 to 220: "if miningHoldTrackedHeight != tip.Index").
#[test]
fn the_120_seconds_start_again_when_the_newest_block_changes() {
    let mut hold = MiningHold::default();
    let behind = (200, true);
    let (looked, _) = look(&mut hold, false, 100, STALE_NOW, true, behind);
    assert_eq!(
        looked.said,
        vec![waiting_sentence(&behind_reason(200, 100))]
    );
    // A block arrived 60 seconds later, but the newest block is still old.
    let (looked, _) = look(&mut hold, false, 101, STALE_NOW + 60, true, behind);
    assert!(hold.is_active() && looked.resync);
    assert_eq!(
        looked.said,
        vec![waiting_sentence(&behind_reason(200, 101))],
        "the reason names the new height, so it is said again"
    );
    // 120 seconds after the first look, 60 after the change: held.
    let (looked, _) = look(&mut hold, false, 101, STALE_NOW + 120, true, behind);
    assert!(hold.is_active() && looked.said.is_empty());
    // 119 seconds after the change: held. 120: let go.
    let (_, _) = look(&mut hold, false, 101, STALE_NOW + 60 + 119, true, behind);
    assert!(hold.is_active());
    let (looked, _) = look(&mut hold, false, 101, STALE_NOW + 60 + 120, true, behind);
    assert!(!hold.is_active());
    assert_eq!(looked.said, vec![resumed_sentence()]);
    assert!(looked.resync);
}

/// `decideMiningHold` (lines 152 to 155): nobody answered, so hold with the
/// words of line 155 until `heldSeconds >= miningHoldUnreachableLimit` (120),
/// then mine, and do not ask for a resync.
#[test]
fn when_nobody_answers_the_miner_waits_120_seconds_and_then_goes_on() {
    let mut hold = MiningHold::default();
    hold.set_network_height_heard(5);
    let (looked, asked) = look(&mut hold, false, 100, STALE_NOW, true, (0, false));
    assert!(asked);
    assert_eq!(looked.said, vec![waiting_sentence(SILENCE_REASON)]);
    assert!(!looked.resync);
    assert!(hold.is_active());
    assert_eq!(hold.reason_shown(), SILENCE_REASON);
    assert_eq!(
        hold.network_height_heard(),
        5,
        "nobody answered, so nothing was heard"
    );

    let (looked, _) = look(&mut hold, false, 100, STALE_NOW + 119, true, (0, false));
    assert!(looked.said.is_empty() && !looked.resync);
    assert!(hold.is_active());

    let (looked, _) = look(&mut hold, false, 100, STALE_NOW + 120, true, (0, false));
    assert_eq!(looked.said, vec![resumed_sentence()]);
    assert!(!looked.resync);
    assert!(!hold.is_active());
}

/// `decideMiningHold` (lines 140 to 142): below `HeartbeatLaunchBlocks` (20)
/// it returns "false, anyPeerAnswered && bestPeerHeight > tipHeight, """.
#[test]
fn the_first_20_blocks_are_never_held_and_resync_only_when_someone_is_ahead() {
    assert_eq!(HEARTBEAT_LAUNCH_BLOCKS, 20);
    for tip in [0, 1, 19] {
        // Someone answered with a higher height: no hold, but a resync.
        let mut hold = MiningHold::default();
        let (looked, asked) = look(&mut hold, false, tip, STALE_NOW, true, (tip + 50, true));
        assert!(asked, "at #{tip}");
        assert!(!hold.is_active(), "at #{tip}");
        assert!(looked.resync, "at #{tip}");
        assert!(looked.said.is_empty(), "at #{tip}");
        // Someone answered with the same height, or less: nothing.
        let mut hold = MiningHold::default();
        let (looked, _) = look(&mut hold, false, tip, STALE_NOW, true, (tip, true));
        assert!(!hold.is_active() && !looked.resync, "at #{tip}");
        let (looked, _) = look(&mut hold, false, tip, STALE_NOW, true, (0, true));
        assert!(!hold.is_active() && !looked.resync, "at #{tip}");
        // Nobody answered: nothing, however high the best height is said.
        let (looked, _) = look(&mut hold, false, tip, STALE_NOW, true, (tip + 50, false));
        assert!(!hold.is_active() && !looked.resync, "at #{tip}");
        assert!(looked.said.is_empty(), "at #{tip}");
    }
    // At #20 the rule applies.
    let mut hold = MiningHold::default();
    let (looked, _) = look(&mut hold, false, 20, STALE_NOW, true, (70, true));
    assert!(hold.is_active() && looked.resync);
}

/// `evaluateMiningReadiness`: "if answered { atomic.StoreInt64(
/// &networkHeightHeard, best) }" (lines 228 to 230).
#[test]
fn the_height_heard_is_only_written_when_someone_answered() {
    let mut hold = MiningHold::default();
    hold.set_network_height_heard(77);
    look(&mut hold, false, 100, STALE_NOW, true, (500, false));
    assert_eq!(hold.network_height_heard(), 77, "nobody answered");
    look(&mut hold, false, 100, STALE_NOW, true, (500, true));
    assert_eq!(hold.network_height_heard(), 500, "somebody did");
    // A node at block nought that answered is a height heard, too.
    look(&mut hold, false, 100, STALE_NOW, true, (0, true));
    assert_eq!(hold.network_height_heard(), 0);
    // Not written when the others are not asked at all.
    hold.set_network_height_heard(42);
    look(&mut hold, false, 100, STALE_NOW, false, (500, true));
    assert_eq!(hold.network_height_heard(), 42);
    // Nor when the newest block is fresh.
    look(&mut hold, false, 100, TIP_DATE + 5, true, (500, true));
    assert_eq!(hold.network_height_heard(), 42);
}

// ---------------------------------------------------------------------------
// Asking the other nodes (probePeerHeights)
// ---------------------------------------------------------------------------

fn gateways(names: &[&str]) -> Vec<String> {
    names.iter().map(ToString::to_string).collect()
}

/// `probePeerHeights`: "if syncSourceIsSetAside(gateway) { continue }" before
/// anything is asked; "if height <= 0 && work == nil { return }" for a node
/// that has not answered; otherwise "answered = true" and the highest height
/// is kept, from 0.
#[test]
fn a_gateway_set_aside_is_not_asked_and_the_highest_height_wins() {
    let asked = Mutex::new(Vec::new());
    let heights = |name: &str| match name {
        "a" => (40, true),
        "b" => (999, true),
        "c" => (70, true),
        _ => (55, true),
    };
    let (best, answered) = probe_peer_heights(
        &gateways(&["a", "b", "c", "d"]),
        &|name| name == "b",
        &|name| {
            asked.lock().unwrap().push(name.to_string());
            heights(name)
        },
    );
    assert_eq!((best, answered), (70, true));
    let mut asked = asked.into_inner().unwrap();
    asked.sort();
    assert_eq!(asked, gateways(&["a", "c", "d"]), "b was set aside");
}

/// `probePeerHeights`, lines 183 to 193: a node at height 0 that gave its
/// work has answered (at a launch every node is there); one at 0 or below
/// that gave none has not. A node above 0 has answered with or without work.
#[test]
fn a_node_at_height_nought_has_answered_only_if_it_stated_its_work() {
    let probe = |reply: (i64, bool)| probe_peer_heights(&gateways(&["a"]), &|_| false, &|_| reply);
    assert_eq!(
        probe((0, true)),
        (0, true),
        "at the genesis block, with work"
    );
    assert_eq!(probe((0, false)), (0, false), "nobody there");
    assert_eq!(probe((-1, false)), (0, false), "below nought, no work");
    assert_eq!(
        probe((-5, true)),
        (0, true),
        "below nought but with work counts as an answer, and is not a height"
    );
    assert_eq!(
        probe((30, false)),
        (30, true),
        "a height above nought, no work"
    );
    assert_eq!(probe((30, true)), (30, true));
    // Among several, the silent ones are skipped and the rest counted.
    let (best, answered) =
        probe_peer_heights(
            &gateways(&["a", "b", "c"]),
            &|_| false,
            &|name| match name {
                "a" => (0, false),
                "b" => (12, true),
                _ => (-3, false),
            },
        );
    assert_eq!((best, answered), (12, true));
    let (best, answered) = probe_peer_heights(&gateways(&["a", "b"]), &|_| false, &|name| {
        if name == "a" { (0, false) } else { (0, true) }
    });
    assert_eq!(
        (best, answered),
        (0, true),
        "one node at the start is enough"
    );
}

/// `probePeerHeights` with no gateways returns `best` 0 and `answered` false;
/// so it does when every one is set aside.
#[test]
fn with_no_gateways_nobody_answered_and_the_best_is_nought() {
    let counted = Mutex::new(0);
    let (best, answered) = probe_peer_heights(&[], &|_| false, &|_| {
        *counted.lock().unwrap() += 1;
        (9, true)
    });
    assert_eq!((best, answered), (0, false));
    let (best, answered) = probe_peer_heights(&gateways(&["a", "b"]), &|_| true, &|_| {
        *counted.lock().unwrap() += 1;
        (9, true)
    });
    assert_eq!((best, answered), (0, false));
    assert_eq!(*counted.lock().unwrap(), 0, "nobody was asked");
}

// ---------------------------------------------------------------------------
// How many threads mine (miningThreads)
// ---------------------------------------------------------------------------

fn threads_with(arguments: &[&str], all: usize) -> usize {
    let mut args = vec!["cvn_node".to_string()];
    args.extend(arguments.iter().map(ToString::to_string));
    mining_threads(&args, all)
}

/// `miningThreads`: "if asked, err := strconv.Atoi(argumentValue(args,
/// "--threads")); err == nil && asked >= 1 && asked < all { return asked }",
/// else all. `strconv.Atoi` is `ParseInt(s, 10, 0)`, and its documentation
/// says the string may begin with a sign, "+" or "-"; an empty string, a
/// fraction, text, or a number that does not fit is an error.
#[test]
fn threads_asked_for_are_used_when_they_are_fewer_than_all() {
    assert_eq!(threads_with(&[], 8), 8, "nothing asked: all");
    assert_eq!(threads_with(&["--threads", "3"], 8), 3);
    assert_eq!(threads_with(&["--threads=3"], 8), 3);
    assert_eq!(threads_with(&["--threads", "1"], 8), 1);
    assert_eq!(threads_with(&["--threads", "7"], 8), 7);
    assert_eq!(
        threads_with(&["--threads", "8"], 8),
        8,
        "not fewer than all, so all"
    );
    assert_eq!(threads_with(&["--threads", "9"], 8), 8);
    assert_eq!(threads_with(&["--threads", "999999"], 8), 8);
    assert_eq!(threads_with(&["--threads", "99999999999999999999"], 8), 8);
}

#[test]
fn threads_that_cannot_be_read_as_a_number_of_one_or_more_mean_all() {
    for text in [
        "0", "-1", "-3", "abc", "3.5", "", "many", "--", "+-3", "1_0", "0x3",
    ] {
        assert_eq!(
            threads_with(&["--threads", text], 8),
            8,
            "--threads {text:?}"
        );
        assert_eq!(
            threads_with(&[&format!("--threads={text}")], 8),
            8,
            "--threads={text}"
        );
    }
    // A name with no value after it.
    assert_eq!(threads_with(&["--threads"], 8), 8);
}

/// `strconv.Atoi("+3")` is 3: the documentation of `ParseInt` says "The
/// string may begin with a leading sign: "+" or "-"". Leading zeros are
/// digits. `argumentValue` trims the value of spaces, and the last one given
/// counts.
#[test]
fn a_plus_sign_and_leading_zeros_and_spaces_are_read_as_go_reads_them() {
    assert_eq!(threads_with(&["--threads", "+3"], 8), 3);
    assert_eq!(threads_with(&["--threads=+3"], 8), 3);
    assert_eq!(threads_with(&["--threads", "03"], 8), 3);
    assert_eq!(threads_with(&["--threads", " 3 "], 8), 3);
    assert_eq!(threads_with(&["--threads", "+0"], 8), 8);
    assert_eq!(threads_with(&["--threads", "2", "--threads", "5"], 8), 5);
    assert_eq!(threads_with(&["--threads=2", "--threads", "5"], 8), 5);
    assert_eq!(threads_with(&["--threads", "2", "--threads=bad"], 8), 8);
}

/// `miningThreads`: "all := runtime.NumCPU(); if all < 1 { all = 1 }".
#[test]
fn a_machine_said_to_have_no_threads_counts_as_having_one() {
    assert_eq!(threads_with(&[], 0), 1);
    assert_eq!(threads_with(&["--threads", "1"], 0), 1);
    assert_eq!(threads_with(&["--threads", "5"], 0), 1);
    assert_eq!(threads_with(&[], 1), 1);
    assert_eq!(threads_with(&["--threads", "1"], 1), 1);
}

// ---------------------------------------------------------------------------
// What a worker says (builtin_miner.go, lines 192 and 202)
// ---------------------------------------------------------------------------

const HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// Line 192: `fmt.Printf("(newline)<green square> [SUCCESS] Block #%d Mined by Worker %d | Hash:
/// %s\n", ...)`, the square being U+1F7E9. The Rust text is the same without
/// the last newline, which whoever prints it adds (as the other texts of the
/// node are printed in `anchor_wait.rs`).
#[test]
fn a_mined_block_is_printed_as_the_go_program_prints_it() {
    let said = MinerSaid::Mined {
        height: 7,
        worker: 2,
        hash: HASH.to_string(),
    };
    let wanted = format!(
        "\n{} [SUCCESS] Block #7 Mined by Worker 2 | Hash: 0123456789abcdef",
        character(0x1f7e9)
    );
    assert_eq!(said.printed("ignored", "ignored"), wanted);
}

/// Line 202: `fmt.Sprintf("[%s] <party sign> [SUCCESS] Solved valid block #%-3d | Hash:
/// %s | Performance: %s", time.Now().Format("15:04:05"), ...)`, the party
/// sign being U+1F389. `%-3d` pads the height on the right to 3 places and
/// never cuts it.
#[test]
fn a_stored_block_is_printed_as_the_go_program_lists_it() {
    let party = character(0x1f389);
    let said = MinerSaid::Stored {
        height: 7,
        hash: HASH.to_string(),
    };
    assert_eq!(
        said.printed("15:04:05", "12.5 KH/s"),
        format!(
            "[15:04:05] {party} [SUCCESS] Solved valid block #7   | Hash: 0123456789abcdef | Performance: 12.5 KH/s"
        )
    );
    for (height, shown) in [(15, "15 "), (123, "123"), (1234, "1234")] {
        let said = MinerSaid::Stored {
            height,
            hash: HASH.to_string(),
        };
        assert_eq!(
            said.printed("00:00:01", "0 H/s"),
            format!(
                "[00:00:01] {party} [SUCCESS] Solved valid block #{shown} | Hash: 0123456789abcdef | Performance: 0 H/s"
            )
        );
    }
}

// ---------------------------------------------------------------------------
// The worker (miningWorker)
// ---------------------------------------------------------------------------

/// A node with a short chain, a clock a little after its newest block, and
/// the address its miner pays.
struct Ready {
    mined: Mined,
    /// The newest block when the miner began.
    start: Block,
    address: String,
}

fn ready() -> Ready {
    let mut mined = start_test_node("devnet");
    mined.build_test_chain(6);
    let start = mined.tip();
    // A miner dates its block by the clock.
    mined.node.clock.set_unix(start.timestamp + 30);
    Ready {
        mined,
        start,
        address: test_address("a miner of the tests"),
    }
}

impl Ready {
    fn keeper(&self) -> &Keeper {
        &self.mined.node.keeper
    }
}

/// How long a test waits for something a worker is sure to do. The wait
/// ends as soon as it is done, so the length costs nothing where it is;
/// four seconds were too few on a GitHub runner of four threads with the
/// other tests running beside it.
const LONG_ENOUGH: Duration = Duration::from_secs(60);

/// Runs workers with these numbers on the node until `done` says so or the
/// time is out, ends them, and gives what they said.
fn work_until(
    keeper: &Keeper,
    switches: &MinerSwitches,
    address: &str,
    worker_ids: &[i64],
    time_out: Duration,
    done: impl Fn() -> bool,
) -> Vec<MinerSaid> {
    let said = Mutex::new(Vec::new());
    let say = |item: MinerSaid| said.lock().unwrap().push(item);
    switches.stop.store(false, Ordering::SeqCst);
    std::thread::scope(|scope| {
        for &worker_id in worker_ids {
            let say = &say;
            scope.spawn(move || {
                mining_worker(keeper, &NoRandomX, switches, address, worker_id, say);
            });
        }
        let deadline = Instant::now() + time_out;
        while !done() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        switches.stop.store(true, Ordering::SeqCst);
    });
    said.into_inner().unwrap()
}

/// The blocks the node holds above a height.
fn blocks_above(keeper: &Keeper, height: i64) -> Vec<Block> {
    (height + 1..=keeper.height())
        .map(|at| keeper.block_at(at).expect("a block of the chain"))
        .collect()
}

/// `miningWorker`: the block is built on the newest (lines 44 to 63), dated
/// by `minerBlockDate` (the clock, or one second after the block before when
/// the clock is not later), found by nonces counted up from `workerID *
/// 100000000` (lines 88 to 156), and placed through `placeOnTip` (line 200),
/// which is the check a block from another node gets. It says what lines
/// 192 and 202 print, in that order, at each height.
#[test]
fn a_worker_mines_blocks_that_the_node_stores_and_says_so_in_order() {
    let ready = ready();
    let keeper = ready.keeper();
    let switches = MinerSwitches::default();
    let said = work_until(keeper, &switches, &ready.address, &[0], LONG_ENOUGH, || {
        keeper.height() >= ready.start.height + 3
    });
    let blocks = blocks_above(keeper, ready.start.height);
    assert!(blocks.len() >= 3, "the chain grew by {}", blocks.len());
    let network = keeper.network();
    let clock = keeper.clock.unix();
    let mut before = ready.start.clone();
    let mut last_nonce = 0;
    for (place, block) in blocks.iter().enumerate() {
        let height = ready.start.height + 1 + place as i64;
        assert_eq!(block.height, height);
        // Placed through the node's own check: it is on the chain, naming the
        // block before it.
        assert_eq!(block.prev_hash, before.hash, "block #{height}");
        assert_eq!(keeper.block_at(height).as_ref(), Some(block));
        // Dated by the clock, or one second after the block before.
        assert_eq!(
            block.timestamp,
            clock.max(before.timestamp + 1),
            "block #{height}"
        );
        // The reward pays the address handed in.
        let reward = &block.transactions[0];
        assert!(
            reward.id.starts_with(&format!("TX_COINBASE_H{height}_")),
            "block #{height}: {}",
            reward.id
        );
        assert_eq!(reward.witness, ready.address);
        assert_eq!(reward.outputs.len(), 1);
        assert_eq!(reward.outputs[0].recipient, ready.address);
        let vault = keeper.with_chain(|chain| chain.vault_units_after(&before));
        let allowed = network.account_for_block(height, 0, vault);
        assert_eq!(
            reward.outputs[0].amount.units(),
            allowed.miner_allowance_units()
        );
        // The nonce and the hash fit: the hash is the block's, and it is at
        // or below the target of the difficulty the block names.
        assert_eq!(block.hash, block_hash(network, block), "block #{height}");
        assert!(
            block.hash <= target_hex(block.difficulty),
            "block #{height} does not have the work"
        );
        // The nonce counter runs on from one block to the next, from 0.
        assert!(block.nonce > last_nonce, "block #{height}: {}", block.nonce);
        last_nonce = block.nonce;
        before = block.clone();
    }
    // Said: mined, then stored, with the same hash, for each height in order.
    let mut wanted = Vec::new();
    for block in &blocks {
        wanted.push(MinerSaid::Mined {
            height: block.height,
            worker: 0,
            hash: block.hash.clone(),
        });
        wanted.push(MinerSaid::Stored {
            height: block.height,
            hash: block.hash.clone(),
        });
    }
    assert_eq!(said, wanted);
}

/// `atomic.AddUint64(&globalHashCount, 1)` for every nonce tried (line 96),
/// and `nonce++` with it: a worker 0's counter is the number of hashes.
#[test]
fn the_hash_counter_grows_while_a_worker_mines() {
    let ready = ready();
    let keeper = ready.keeper();
    let switches = MinerSwitches::default();
    assert_eq!(switches.hashes.load(Ordering::SeqCst), 0);
    let first = work_until(keeper, &switches, &ready.address, &[0], LONG_ENOUGH, || {
        keeper.height() > ready.start.height
    });
    let after_one = switches.hashes.load(Ordering::SeqCst);
    let blocks = blocks_above(keeper, ready.start.height);
    assert!(!blocks.is_empty() && !first.is_empty());
    assert!(after_one >= 1);
    assert!(
        after_one >= blocks[0].nonce as u64,
        "{after_one} hashes counted for a block found at nonce {}",
        blocks[0].nonce
    );
    // Run on: more blocks, more hashes.
    let height = keeper.height();
    work_until(keeper, &switches, &ready.address, &[0], LONG_ENOUGH, || {
        keeper.height() > height
    });
    let after_more = switches.hashes.load(Ordering::SeqCst);
    assert!(after_more > after_one, "{after_more} after {after_one}");
}

/// Line 40: the worker sleeps 100 milliseconds and looks again while
/// `IsSyncingActive`, `MiningHoldActive`, `externalMinersConnected > 0` or
/// `fastMinerActive` is set, before it reads a tip or counts a hash. It goes
/// on as soon as the switch is cleared.
fn stands_by_while(name: &str, set: fn(&MinerSwitches, bool)) {
    let ready = ready();
    let keeper = ready.keeper();
    let switches = MinerSwitches::default();
    set(&switches, true);
    // While the switch is set: nothing is mined, nothing is counted.
    let said = work_until(
        keeper,
        &switches,
        &ready.address,
        &[0],
        Duration::from_millis(500),
        || false,
    );
    assert!(said.is_empty(), "{name}: said {said:?}");
    assert_eq!(keeper.height(), ready.start.height, "{name}");
    assert_eq!(switches.hashes.load(Ordering::SeqCst), 0, "{name}");
    // Cleared: it mines again.
    set(&switches, false);
    let said = work_until(keeper, &switches, &ready.address, &[0], LONG_ENOUGH, || {
        keeper.height() > ready.start.height
    });
    assert!(keeper.height() > ready.start.height, "{name}: {said:?}");
    assert!(switches.hashes.load(Ordering::SeqCst) > 0, "{name}");
}

#[test]
fn a_worker_stands_by_while_the_hold_is_set_and_mines_when_it_is_cleared() {
    stands_by_while("hold", |switches, on| {
        switches.hold.store(on, Ordering::SeqCst);
    });
}

#[test]
fn a_worker_stands_by_while_external_miners_are_connected_and_mines_when_they_are_gone() {
    stands_by_while("external miners", |switches, on| {
        switches
            .external_miners
            .store(i32::from(on), Ordering::SeqCst);
    });
}

#[test]
fn a_worker_stands_by_while_the_fast_miner_is_expected_and_mines_when_it_is_not() {
    stands_by_while("fast miner", |switches, on| {
        switches.fast_miner.store(on, Ordering::SeqCst);
    });
}

/// The external miners switch is a count: any number above 0 holds the worker
/// back (`externalMinersConnected > 0`), and a count of 0 does not.
#[test]
fn any_number_of_external_miners_above_nought_holds_a_worker_back() {
    let ready = ready();
    let keeper = ready.keeper();
    let switches = MinerSwitches::default();
    switches.external_miners.store(3, Ordering::SeqCst);
    let said = work_until(
        keeper,
        &switches,
        &ready.address,
        &[0],
        Duration::from_millis(400),
        || false,
    );
    assert!(said.is_empty());
    assert_eq!(switches.hashes.load(Ordering::SeqCst), 0);
    assert_eq!(keeper.height(), ready.start.height);
}

/// Line 40 again, for `IsSyncingActive`: while a pass is changing the chain a
/// worker stands by. A test cannot set that from outside, so it is brought
/// about the way the node does it: a pass is run on a node that is behind a
/// seed, and the worker is let go (its hold cleared) while the pass is
/// waiting for the answer to its second request for blocks, when the node
/// is changing its chain.
#[test]
fn a_worker_stands_by_while_a_pass_is_changing_the_chain() {
    let mut mined = start_test_node("devnet");
    let full = mined.build_test_chain(12);
    mined.roll_back_to(5);
    let peer = StandIn::honest("seed", &full);
    mined.as_only_seed(&peer);
    // One block in each answer, so that there are many requests.
    *peer.batch_size.lock().unwrap() = 1;
    mined
        .node
        .clock
        .set_unix(full.last().expect("a chain").timestamp + 30);
    let keeper = Arc::clone(&mined.node.keeper);
    let address = test_address("a miner of the tests");
    let switches = Arc::new(MinerSwitches::default());
    switches.hold.store(true, Ordering::SeqCst);
    // What the hook saw: whether the node was changing, the hashes and the
    // height before and after waiting 400 milliseconds with the hold cleared.
    let seen = Arc::new(Mutex::new(None));
    {
        let (keeper, switches, seen) = (
            Arc::downgrade(&keeper),
            Arc::clone(&switches),
            Arc::clone(&seen),
        );
        peer.on_request(move |path, nth| {
            if path == "/blocks/batch" && nth == 2 {
                let keeper = keeper.upgrade().expect("the node");
                let changing = keeper.is_changing();
                switches.hold.store(false, Ordering::SeqCst);
                let before = (switches.hashes.load(Ordering::SeqCst), keeper.height());
                std::thread::sleep(Duration::from_millis(400));
                let after = (switches.hashes.load(Ordering::SeqCst), keeper.height());
                *seen.lock().unwrap() = Some((changing, before, after));
            }
        });
    }
    let say = |_: MinerSaid| {};
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            mining_worker(&keeper, &NoRandomX, &switches, &address, 0, &say);
        });
        assert!(keeper.run_one_pass());
        let seen = seen.lock().unwrap().expect("the hook ran");
        let (changing, before, after) = seen;
        assert!(changing, "the node was changing its chain");
        assert_eq!(before.0, 0, "no hash before");
        assert_eq!(after.0, 0, "no hash was counted while the chain changed");
        assert_eq!(before.1, after.1, "the chain was not mined on");
        // The pass is over; the hold is cleared, so the worker mines.
        let deadline = Instant::now() + LONG_ENOUGH;
        while switches.hashes.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        switches.stop.store(true, Ordering::SeqCst);
        worker.join().expect("the worker ended");
    });
    assert!(!keeper.is_changing());
    assert!(
        switches.hashes.load(Ordering::SeqCst) > 0,
        "the worker mined again once the pass was over"
    );
}

/// Lines 175 to 189: each worker claims a height before it stores a block, so
/// two workers on one node never store two blocks at one height, and the claim
/// ends equal to the height of the stored chain.
#[test]
fn two_workers_on_one_node_make_a_single_line_of_blocks() {
    let ready = ready();
    let keeper = ready.keeper();
    let switches = MinerSwitches::default();
    let said = work_until(
        keeper,
        &switches,
        &ready.address,
        &[0, 1],
        LONG_ENOUGH,
        || keeper.height() >= ready.start.height + 3,
    );
    let height = keeper.height();
    assert!(height > ready.start.height, "something was mined");
    assert_eq!(
        switches.claimed.load(Ordering::SeqCst),
        height as u64,
        "the claim ends at the height of the chain"
    );
    // A single line, from the tip back: each block names the one before it.
    let mut before = keeper.block_at(ready.start.height).expect("the start");
    assert_eq!(before.hash, ready.start.hash);
    for at in ready.start.height + 1..=height {
        let block = keeper.block_at(at).expect("a block of the chain");
        assert_eq!(block.height, at);
        assert_eq!(block.prev_hash, before.hash, "block #{at}");
        before = block;
    }
    // Each height was claimed, and stored, once.
    for kind in ["mined", "stored"] {
        let mut heights: Vec<i64> = said
            .iter()
            .filter_map(|item| match (item, kind) {
                (MinerSaid::Mined { height, .. }, "mined")
                | (MinerSaid::Stored { height, .. }, "stored") => Some(*height),
                _ => None,
            })
            .collect();
        heights.sort_unstable();
        let wanted: Vec<i64> = (ready.start.height + 1..=height).collect();
        assert_eq!(heights, wanted, "heights {kind} once each");
    }
}

/// A claim is of the block that stands on one newest block, and is gone when
/// that block is no longer the newest. The Go program's claim is of a height
/// alone and is never lowered (line 181), so when the newest block gives way
/// to one a block lower, as it does when a heavier branch of fewer blocks
/// takes its place, every block its workers find at the height once claimed
/// is thrown away until another node's blocks carry the chain past it (the
/// third round of outside review, part R12, F-01).
#[test]
fn the_workers_mine_on_when_the_newest_block_gives_way_to_a_lower_one() {
    let ready = ready();
    let keeper = ready.keeper();
    let switches = MinerSwitches::default();
    work_until(
        keeper,
        &switches,
        &ready.address,
        &[0, 1],
        LONG_ENOUGH,
        || keeper.height() >= ready.start.height + 2,
    );
    let reached = keeper.height();
    assert!(reached >= ready.start.height + 2, "two blocks were mined");
    // The newest block is taken off: the one below it is the newest again,
    // and the height that was claimed is free to be mined.
    {
        let _still = keeper.hold_still();
        assert_eq!(keeper.roll_back_to(reached - 1).len(), 1);
    }
    keeper.wait_for_background();
    let lower = keeper.tip();
    assert_eq!(lower.height, reached - 1);
    let said = work_until(
        keeper,
        &switches,
        &ready.address,
        &[0, 1],
        Duration::from_secs(10),
        || keeper.height() >= reached,
    );
    assert!(
        keeper.height() >= reached,
        "no block was stored at the height that had been claimed: {said:?}"
    );
    let again = keeper.block_at(reached).expect("the block mined again");
    assert_eq!(again.prev_hash, lower.hash);
    assert_eq!(
        switches.claimed.load(Ordering::SeqCst),
        keeper.height() as u64,
        "the claim ends at the height of the chain"
    );
}

/// Waits until `done` says so, and says whether it did in time.
fn in_time(time_out: Duration, done: impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + time_out;
    while !done() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
    }
    done()
}

/// Tells the workers of these switches to stop when it is let go of.
struct StopsWhenDropped<'a>(&'a MinerSwitches);

impl Drop for StopsWhenDropped<'_> {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::SeqCst);
    }
}

/// A worker whose block was not stored gives back the claim it holds itself,
/// and no other. The Go program's worker writes the height below its own
/// over the claim whatever the claim is by then (line 207): if the newest
/// block changed while it was placing, and another worker has claimed the
/// block after the new one, that claim is taken from it while it still
/// places, and a third worker claims the same block (the third round of
/// outside review, part R12, F-02).
///
/// Here the first worker is stopped between claiming and placing, a block
/// from elsewhere takes the place it was after, and the second worker is
/// stopped between claiming the block after that one and placing it. The
/// first is then let go on: its block is refused, the claim is still the
/// second worker's, and whatever the first finds next stands where the
/// second worker's block does.
#[test]
fn a_worker_whose_block_is_refused_gives_back_its_own_claim_and_no_other() {
    let ready = ready();
    let keeper = ready.keeper();
    let switches = MinerSwitches::default();
    // Somebody else's miner, with switches of its own: its block comes to
    // this node's workers as one from another node does.
    let elsewhere = MinerSwitches::default();
    let other_address = test_address("a miner somewhere else");
    let (first_has_claimed, first_may_go_on) = (AtomicBool::new(false), AtomicBool::new(false));
    let (second_has_claimed, second_may_go_on) = (AtomicBool::new(false), AtomicBool::new(false));
    let claimed_twice = AtomicBool::new(false);
    let seconds_block = Mutex::new(None);
    let wait_for = |flag: &AtomicBool| {
        in_time(LONG_ENOUGH, || {
            flag.load(Ordering::SeqCst) || switches.stop.load(Ordering::SeqCst)
        });
    };
    let first_says = |said: MinerSaid| {
        let MinerSaid::Mined { height, .. } = said else {
            return;
        };
        if !first_has_claimed.swap(true, Ordering::SeqCst) {
            wait_for(&first_may_go_on);
        } else if height == ready.start.height + 2 && !second_may_go_on.load(Ordering::SeqCst) {
            // The second worker holds this very block and has not placed it.
            claimed_twice.store(true, Ordering::SeqCst);
        }
    };
    let second_says = |said: MinerSaid| {
        if let MinerSaid::Mined { hash, .. } = said
            && !second_has_claimed.swap(true, Ordering::SeqCst)
        {
            *seconds_block.lock().unwrap() = Some(hash);
            wait_for(&second_may_go_on);
        }
    };
    std::thread::scope(|scope| {
        // Should an assertion here fail, the workers are told to stop, and
        // the scope does not wait for them for ever.
        let _stops = StopsWhenDropped(&switches);
        scope.spawn(|| {
            mining_worker(
                keeper,
                &NoRandomX,
                &switches,
                &ready.address,
                0,
                &first_says,
            )
        });
        assert!(
            in_time(LONG_ENOUGH, || first_has_claimed.load(Ordering::SeqCst)),
            "the first worker found no block"
        );
        // A block from elsewhere is stored where the first worker's would be.
        mining_worker(keeper, &NoRandomX, &elsewhere, &other_address, 5, &|said| {
            if matches!(said, MinerSaid::Stored { .. }) {
                elsewhere.stop.store(true, Ordering::SeqCst);
            }
        });
        assert_eq!(keeper.height(), ready.start.height + 1);
        scope.spawn(|| {
            mining_worker(
                keeper,
                &NoRandomX,
                &switches,
                &ready.address,
                1,
                &second_says,
            )
        });
        assert!(
            in_time(LONG_ENOUGH, || second_has_claimed.load(Ordering::SeqCst)),
            "the second worker found no block"
        );
        // The first worker's block is refused. Nothing else of this miner's
        // is hashing, so once a hash is counted the first worker is mining
        // on, on the block from elsewhere, and has given back what it gives
        // back. The second worker's claim is still there.
        let hashes = switches.hashes.load(Ordering::SeqCst);
        first_may_go_on.store(true, Ordering::SeqCst);
        assert!(
            in_time(LONG_ENOUGH, || switches.hashes.load(Ordering::SeqCst)
                > hashes),
            "the first worker did not mine on"
        );
        assert_eq!(
            switches.claimed.load(Ordering::SeqCst),
            (ready.start.height + 2) as u64,
            "the second worker's claim was taken from it"
        );
        // And the first worker, mining on for a while, finds blocks it may
        // not hand in.
        in_time(Duration::from_secs(2), || {
            claimed_twice.load(Ordering::SeqCst)
        });
        second_may_go_on.store(true, Ordering::SeqCst);
        in_time(LONG_ENOUGH, || keeper.height() >= ready.start.height + 2);
        switches.stop.store(true, Ordering::SeqCst);
    });
    assert!(
        !claimed_twice.load(Ordering::SeqCst),
        "two workers held the claim to one block at once"
    );
    // The second worker's claim stood, so its block is the one stored.
    assert_eq!(
        Some(keeper.hash_at(ready.start.height + 2)),
        *seconds_block.lock().unwrap()
    );
}

/// Line 37: `var nonce int64 = workerID * 100000000`, and line 63:
/// `buildBlockContents(parent, ..., fmt.Sprintf("%d", nonce))`, so the name
/// of the reward transaction of the first block a worker builds carries the
/// worker's starting nonce. A block that took more than 100000 tries was
/// built again with the nonce then; the name is worked out from the nonce
/// the block was found at.
#[test]
fn the_name_of_a_reward_comes_from_the_nonce_the_worker_began_at() {
    let ready = ready();
    let keeper = ready.keeper();
    for (worker_id, begins_at) in [(0_i64, 0_i64), (3, 300_000_000)] {
        let switches = MinerSwitches::default();
        let height = keeper.height();
        let said = work_until(
            keeper,
            &switches,
            &ready.address,
            &[worker_id],
            LONG_ENOUGH,
            || keeper.height() > height,
        );
        assert!(keeper.height() > height, "worker {worker_id}: {said:?}");
        let block = keeper.block_at(height + 1).expect("the block it mined");
        assert!(
            block.nonce > begins_at,
            "worker {worker_id}: nonce {}",
            block.nonce
        );
        // The template was built after so many whole templates of tries.
        let templates = (block.nonce - begins_at - 1) / NONCES_PER_TEMPLATE;
        let uniqueness = (begins_at + templates * NONCES_PER_TEMPLATE).to_string();
        assert_eq!(
            block.transactions[0].id,
            reward_transaction_id(block.height, &uniqueness),
            "worker {worker_id}, block #{}, nonce {}",
            block.height,
            block.nonce
        );
        if templates == 0 {
            // The usual case: found on the first template.
            assert_eq!(
                block.transactions[0].id,
                reward_transaction_id(block.height, &begins_at.to_string())
            );
        }
        // The first thing it said was its own block, mined and then stored.
        assert!(matches!(
            said.first(),
            Some(MinerSaid::Mined { worker, .. }) if *worker == worker_id
        ));
    }
}

/// A worker that is told to stop ends within a second, whatever it is doing:
/// trying nonces, standing by, or waiting for its clock.
fn ends_promptly_when(name: &str, set: fn(&Ready, &MinerSwitches)) {
    let ready = ready();
    let keeper = ready.keeper();
    let switches = MinerSwitches::default();
    set(&ready, &switches);
    let say = |_: MinerSaid| {};
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| {
            mining_worker(keeper, &NoRandomX, &switches, &ready.address, 0, &say);
        });
        std::thread::sleep(Duration::from_millis(300));
        let told = Instant::now();
        switches.stop.store(true, Ordering::SeqCst);
        while !worker.is_finished() && told.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            worker.is_finished() && told.elapsed() < Duration::from_secs(1),
            "{name}: the worker took {:?} to end",
            told.elapsed()
        );
    });
}

#[test]
fn a_worker_told_to_stop_while_it_mines_ends_promptly() {
    ends_promptly_when("mining", |_, _| {});
}

#[test]
fn a_worker_told_to_stop_while_it_stands_by_ends_promptly() {
    ends_promptly_when("standing by", |_, switches| {
        switches.hold.store(true, Ordering::SeqCst);
    });
}

#[test]
fn a_worker_told_to_stop_while_it_waits_for_its_clock_ends_promptly() {
    // The newest block is dated 200 seconds ahead of the clock, so the block
    // on it would be dated more than the 110 seconds a miner goes ahead
    // (mustWaitForClock).
    ends_promptly_when("waiting for its clock", |ready, _| {
        ready.mined.node.clock.set_unix(ready.start.timestamp - 200);
    });
}

/// A worker that is told to stop before it begins does nothing.
#[test]
fn a_worker_told_to_stop_before_it_begins_mines_nothing() {
    let ready = ready();
    let keeper = ready.keeper();
    let switches = MinerSwitches::default();
    switches.stop.store(true, Ordering::SeqCst);
    let said = Mutex::new(Vec::new());
    let say = |item: MinerSaid| said.lock().unwrap().push(item);
    mining_worker(keeper, &NoRandomX, &switches, &ready.address, 0, &say);
    assert!(said.lock().unwrap().is_empty());
    assert_eq!(keeper.height(), ready.start.height);
    assert_eq!(switches.hashes.load(Ordering::SeqCst), 0);
}

/// Lines 51 to 58: a worker whose block would be dated more than 110 seconds
/// (120 less the margin of 10) ahead of the clock waits, and counts nothing,
/// until the clock catches up. `mustWaitForClock`.
#[test]
fn a_worker_waits_for_a_clock_that_is_behind_the_newest_block() {
    let ready = ready();
    let keeper = ready.keeper();
    // The block on the newest would be dated one second after it, which is
    // 111 seconds ahead of this clock.
    ready.mined.node.clock.set_unix(ready.start.timestamp - 110);
    let switches = MinerSwitches::default();
    let said = work_until(
        keeper,
        &switches,
        &ready.address,
        &[0],
        Duration::from_millis(600),
        || false,
    );
    assert!(said.is_empty());
    assert_eq!(switches.hashes.load(Ordering::SeqCst), 0);
    assert_eq!(keeper.height(), ready.start.height);
    // With the clock 109 seconds behind, the block is dated 110 ahead: not
    // past the limit, so the worker goes on.
    ready.mined.node.clock.set_unix(ready.start.timestamp - 109);
    let height = keeper.height();
    work_until(keeper, &switches, &ready.address, &[0], LONG_ENOUGH, || {
        keeper.height() > height
    });
    assert!(
        keeper.height() > height,
        "the worker went on at 110 seconds"
    );
    assert_eq!(
        keeper.block_at(height + 1).expect("its block").timestamp,
        ready.start.timestamp + 1
    );
}
