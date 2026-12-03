//! From `round13_fixes_test.go`: five tests, three of them in part. The
//! file's other tests are of the bad-work check, shutting nodes out, the
//! tables kept for addresses, connections and the seed script, and are not of
//! this piece.
//!
//! Two things the Go tests ask of the node are not in the Rust node, and are
//! left out of the tests that ask them, each named where it stood:
//! `blockCarriesBadWork` (and with it `placeWireBlock` and `peerIsBanned`,
//! the way a block from another node is handled and the table of nodes shut
//! out), and `difficultyRecordsReadable`, which the Rust rules ask of a
//! history that a test cannot make from the node's file.

use std::sync::atomic::Ordering;

use cvn_core::chain::Verdict;
use cvn_core::difficulty::HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS;
use cvn_core::network::{PowAlgorithm, PowEra};
use cvn_core::pow::judge_proof;
use cvn_core::records::height_key;
use cvn_net::known::sync_url;
use cvn_net::sync::seeds_that_hold;
use cvn_node::Clock;
use cvn_node::Others;
use cvn_node::own_damage::block_dated_just_ahead;
use cvn_store::Table;

use crate::common::test_address;
use crate::helpers::{mock_sync_peer, own_node};
use crate::node::start_test_node;
use crate::support::StandIn;

/// A proof of work that cannot be worked out on this node is not a false
/// proof. The block whose identifier is the key for a height is in this
/// node's own file; when it cannot be read, no proof at that height can be
/// checked. That used to count as bad work, and whoever sent the next block
/// was shut out for ten minutes, a seed like anyone else (finding 1).
///
/// In part: the Go test also asks `blockCarriesBadWork` three times (it must
/// say no before and after the damage) and `peerIsBanned` (the sender must
/// not be shut out). Neither is in the Rust node, so those four checks are
/// left out where they stood. `forgetProofs` has no counterpart either: the
/// node's checking engine remembers the answers it worked out and a test
/// cannot empty it. The key of a proof is read from the file, so with the key
/// block unreadable no remembered answer is looked for.
///
/// Go: TestAProofThatCannotBeCheckedIsHeldAgainstNobody
#[test]
fn a_proof_that_cannot_be_checked_is_held_against_nobody() {
    let mut node = own_node(
        |network| {
            network.pow_schedule = vec![PowEra {
                from_height: 1,
                algorithm: PowAlgorithm::RandomX,
                min_difficulty: 4,
                start_difficulty: 0,
            }];
            network.initial_difficulty = 4;
            network.key_epoch_blocks = 4;
            network.key_lag_blocks = 2;
        },
        1,
        true,
    );
    let keeper = node.keeper.clone();
    let mut ts = node.network().genesis_timestamp + 100;
    for _ in 1..=6 {
        ts += 45;
        node.extend_test_chain(ts, &test_address("miner"), &[]);
    }
    let sound = node.mine_test_block(ts + 45, &test_address("miner"), &[], 0);
    let got = keeper.judge(&sound);
    assert_eq!(
        got,
        Verdict::Sound,
        "set-up: the block is judged {got:?} before anything is damaged; want sound"
    );
    // Left out: `blockCarriesBadWork(sound)` must be false here.
    let key_height = node.network().pow_key_height(sound.height);
    assert!(
        key_height > 0,
        "set-up: the key for block #{} is the first block; this test needs a later one",
        sound.height
    );
    keeper
        .with_file(|chain| {
            chain.raw_set(
                Table::Blocks,
                height_key(key_height).as_bytes(),
                Some(b"{cannot be read"),
            )
        })
        .expect("the file can be written");

    // What the node can say of the proof, with the key block read from its
    // own file as it now stands (Go: `blockProofJudged(sound, difficulty, "")`).
    let key_block = keeper
        .block_at(key_height)
        .map_or(String::new(), |b| b.hash);
    let verdict = judge_proof(
        node.network(),
        &sound,
        sound.difficulty,
        &key_block,
        &keeper.proofs,
    );
    assert!(
        !verdict.valid && !verdict.checked,
        "with the key block unreadable the proof is said to be valid={}, checked={}; want neither",
        verdict.valid,
        verdict.checked
    );
    assert!(
        !verdict.valid,
        "a proof that cannot be checked is said to be valid; a block must still not be accepted on it"
    );
    // Left out: `blockCarriesBadWork(sound)` must be false here, "a block
    // whose proof could not be checked here is said to carry bad work; want
    // nobody blamed".
    let got = keeper.judge(&sound);
    assert_eq!(
        got,
        Verdict::OwnDamage,
        "the block is judged {got:?}; want this node's own damage ({:?})",
        Verdict::OwnDamage
    );
    let tip = node.tip();
    // Go: `placeWireBlock(sound, sender)`.
    keeper.place_on_tip(&sound);
    // Left out: `peerIsBanned(sender)` must be false.
    let got = node.tip();
    assert!(
        got.hash == tip.hash,
        "a block that could not be checked was placed: the newest block is #{}, want #{} still",
        got.height,
        tip.height
    );
    assert!(
        keeper
            .own_damage
            .block_check_held_off(&tip.hash, node.clock.instant()),
        "the node did not note its own trouble; want it to hold off comparing chains"
    );
}

/// The difficulty rule reads blocks below the one a new block stands on.
/// Where one of them is not in this node's file it goes on with a figure of
/// its own, and a sound block then looks as if it claimed the wrong
/// difficulty. That is this node's damage. It was read as a block that
/// breaks a rule, and its sender was shut out (finding 2).
///
/// In part: the Go test also asks `difficultyRecordsReadable(parent)` before
/// and after the damage, `blockCarriesBadWork(sound)`, and `peerIsBanned`.
/// None is in the Rust node (the first reads a history a test cannot make
/// from the node's file), and those checks are left out where they stood.
///
/// Go: TestABlockMeasuredWithoutABlockTheDifficultyRuleReadsIsHeldAgainstNobody
#[test]
fn a_block_measured_without_a_block_the_difficulty_rule_reads_is_held_against_nobody() {
    let mut mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    let mut ts = mined.network().genesis_timestamp + 100;
    for _ in 1..=11 {
        ts += 45;
        mined.extend_test_chain(ts, &test_address("miner"), &[]);
    }
    // Block #12 comes fast, so that what #13 must carry depends on the date
    // of #11.
    ts += 5;
    let parent = mined.extend_test_chain(ts, &test_address("miner"), &[]);
    let sound = mined.mine_test_block(ts + 45, &test_address("miner"), &[], 0);
    let got = keeper.judge(&sound);
    assert_eq!(
        got,
        Verdict::Sound,
        "set-up: block #{} is judged {got:?} before anything is damaged; want sound",
        sound.height
    );
    // Left out: `difficultyRecordsReadable(parent)` must be true here.
    keeper
        .with_file(|chain| {
            chain.raw_set(
                Table::Blocks,
                height_key(parent.height - 1).as_bytes(),
                Some(b"{cannot be read"),
            )
        })
        .expect("the file can be written");
    // Left out: `difficultyRecordsReadable(parent)` must now be false.
    let now_demanded = keeper.with_chain(|chain| chain.next_difficulty(sound.timestamp));
    assert!(
        now_demanded != Some(sound.difficulty),
        "set-up: the rule gives the same figure without block #11; the test shows nothing"
    );

    let tip = mined.tip();
    let got = keeper.judge(&sound);
    assert_eq!(
        got,
        Verdict::OwnDamage,
        "the block is judged {got:?}; want this node's own damage ({:?})",
        Verdict::OwnDamage
    );
    // Left out: `blockCarriesBadWork(sound)` must be false here.
    // Go: `placeWireBlock(sound, sender)`.
    keeper.place_on_tip(&sound);
    // Left out: `peerIsBanned(sender)` must be false.
    assert!(
        keeper
            .own_damage
            .block_check_held_off(&tip.hash, mined.node.clock.instant()),
        "the node did not note its own trouble"
    );
}

/// A block dated a little further ahead than this node's clock allows is
/// good a few seconds later, and was rightly taken by a node whose clock runs
/// a few seconds ahead. A miner dates a late block close to the limit on
/// purpose. The source that passed it on used to be set aside for ten minutes
/// (finding 4).
///
/// Go: TestASourceIsNotSetAsideForABlockDatedALittleAheadOfTheClock
#[test]
fn a_source_is_not_set_aside_for_a_block_dated_a_little_ahead_of_the_clock() {
    let mut mined = start_test_node("devnet");
    let keeper = mined.node.keeper.clone();
    let ts = mined.network().genesis_timestamp + 100;
    mined.extend_test_chain(ts, &test_address("shared"), &[]);
    let tip_before = mined.tip();
    let now = mined.node.clock.unix();

    let ahead = mined.mine_test_block(
        now + HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS + 5,
        &test_address("miner"),
        &[],
        0,
    );
    let got = keeper.judge(&ahead);
    assert_eq!(
        got,
        Verdict::NotJudged,
        "set-up: the block dated ahead is judged {got:?}; want not judged"
    );
    assert!(
        block_dated_just_ahead(ahead.timestamp, now),
        "set-up: the block is not counted as dated just ahead"
    );
    let mut far_ahead = ahead.clone();
    far_ahead.timestamp = now + 2 * HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS + 60;
    let mut on_time = ahead.clone();
    on_time.timestamp = now;
    assert!(
        !(block_dated_just_ahead(far_ahead.timestamp, now)
            || block_dated_just_ahead(on_time.timestamp, now)),
        "a block dated far ahead, or not ahead at all, is counted as dated just ahead"
    );

    let first = keeper.block_at(0).expect("the first block");
    let source = mined.as_only_seed(&mock_sync_peer(&[first, tip_before.clone(), ahead]));

    keeper.trigger_pass();
    assert!(
        !mined.is_set_aside(&source),
        "the source was set aside for a block dated a few seconds ahead of this node's clock"
    );
    let got = mined.tip();
    assert!(
        got.hash == tip_before.hash,
        "the block dated ahead was taken: the newest block is #{}",
        got.height
    );
}

/// Two spellings of one seed are one seed, and a download in which blocks of
/// this node's own were replaced is not settled as if nothing had been
/// downloaded (finding 7).
///
/// Go: TestOneSeedWrittenTwoWaysDoesNotSettleAPrivateNodesDownload
#[test]
fn one_seed_written_two_ways_does_not_settle_a_private_nodes_download() {
    let mut mined = start_test_node("devnet");
    let chain = mined.build_test_chain(12);
    mined.node.world.private.store(true, Ordering::SeqCst);
    let keeper = mined.node.keeper.clone();
    let is_open = || keeper.download.standing().0;

    let only_seed = StandIn::honest("only", &chain);
    let seed = mined.as_only_seed(&only_seed);
    let port: u16 = seed.rsplit(':').next().unwrap().parse().unwrap();
    // "127.0.0.1" and "::ffff:127.0.0.1"
    let seeds = vec![seed, sync_url("::ffff:127.0.0.1", port)];
    *mined.node.world.seeds.lock().unwrap() = seeds.clone();
    let got = seeds_that_hold(
        &seeds,
        10,
        &chain[10].hash,
        |_| false,
        |seed, height| mined.node.world.block_hash(seed, height),
    );
    assert_eq!(
        got, 1,
        "one seed written two ways is counted as {got} seeds; want 1"
    );
    keeper.download.set(1, 1, true);
    keeper.try_settle_initial_download();
    assert!(
        is_open(),
        "one seed written two ways settled a private node's download; want it left open"
    );
}

/// Go: TestADownloadInWhichBlocksWereReplacedIsNotSettledAsIfNothingCame
#[test]
fn a_download_in_which_blocks_were_replaced_is_not_settled_as_if_nothing_came() {
    let mut mined = start_test_node("devnet");
    mined.build_test_chain(12);
    mined.node.world.private.store(true, Ordering::SeqCst);
    // No seeds and no other node are asked: the world has none.
    let keeper = mined.node.keeper.clone();
    let is_open = || keeper.download.standing().0;
    let above = mined.tip().height + 8;

    // Nothing came and nothing was replaced: there is nothing taken on
    // anybody's word, and the download is settled.
    keeper.download.set(above, above, true);
    keeper.try_settle_initial_download();
    assert!(
        !is_open(),
        "a node that downloaded nothing and replaced nothing was left unsettled"
    );
    // The node stands no higher than it began, but a pass took blocks of
    // its own off for another chain. Nobody else is there to hold that
    // chain, so it stays open.
    keeper.download.set(above, above, true);
    keeper.download.note_replaced_blocks();
    keeper.try_settle_initial_download();
    assert!(
        is_open(),
        "a download in which blocks were replaced was settled with nobody else holding the chain"
    );
    // Once settled, a later replacing of blocks is not noted.
    keeper.download.set(above, above, false);
    keeper.download.note_replaced_blocks();
    let (_, _, noted) = keeper.download.standing();
    assert!(
        !noted,
        "blocks replaced after the download was settled were noted against it"
    );
}
