//! From `audit_fairlaunch_test.go`: the four tests of the catch-up pass.
//!
//! The other tests of that file are not of this piece (mining holds, the
//! genesis warning, network names, mining addresses, anchors, difficulty
//! dates, `--connect` lists) and are left to the pieces that hold them.

use cvn_core::network::{PowAlgorithm, PowEra};
use cvn_net::sync::operator_sources_from;

use crate::common::{sum_block_work, test_address};
use crate::helpers::{also_serve_on, own_node};
use crate::node::start_test_node_with;
use crate::support::StandIn;

/// Finding: a seed could hand a newcomer a chain of its own making, and the
/// rule against replacing many of one's own blocks then kept the newcomer off
/// the real chain for good. Blocks downloaded at start-up came from one node
/// and are not protected by that rule while the program runs.
///
/// Go: TestANewcomerIsNotLockedOntoASeedsChain
#[test]
fn a_newcomer_is_not_locked_onto_a_seeds_chain() {
    let mut node = own_node(|network| network.economics.reorg_limit_blocks = 3, 1, false);

    // Two chains that share their first four blocks. The seed's is shorter.
    let mut timestamp = node.network().genesis_timestamp + 100;
    for _ in 0..4 {
        timestamp += 45;
        node.extend_test_chain(timestamp, &test_address("miner"), &[]);
    }
    let mut timestamp = node.tip().timestamp;
    for _ in 0..6 {
        timestamp += 45;
        node.extend_test_chain(timestamp, &test_address("the seed's own miner"), &[]);
    }
    let seed_chain = node.local_chain();
    node.roll_back_to(4);
    let mut timestamp = node.tip().timestamp;
    for _ in 0..12 {
        timestamp += 45;
        node.extend_test_chain(timestamp, &test_address("everyone else"), &[]);
    }
    let real_chain = node.local_chain();
    assert!(
        sum_block_work(&real_chain) > sum_block_work(&seed_chain),
        "the test's real chain should hold more work than the seed's"
    );

    // A newcomer with nothing, who knows only the seed.
    node.roll_back_to(0);
    node.as_only_seed(&StandIn::honest("seed", &seed_chain));
    node.keeper.run_initial_download();
    let tip = node.tip();
    assert_eq!(
        tip.hash,
        seed_chain[seed_chain.len() - 1].hash,
        "the newcomer should first have what the seed gave it; it is at #{}",
        tip.height
    );

    // It then meets a node on the real chain, which parts from the seed's six
    // blocks back: twice the limit.
    let real = StandIn::honest("real", &real_chain);
    let url = real.serve();
    let port: u16 = url.rsplit(':').next().unwrap().parse().unwrap();
    if also_serve_on(&real, "127.0.0.2", port).is_none() {
        eprintln!("this machine cannot listen on 127.0.0.2:{port}: the test is skipped");
        return;
    }
    node.hears_from("127.0.0.2", port);
    node.keeper.trigger_pass();
    node.keeper.wait_for_background();
    let tip = node.tip();
    assert_eq!(
        tip.hash,
        real_chain[real_chain.len() - 1].hash,
        "the newcomer stayed on the seed's chain at #{} although another node proved more work",
        tip.height
    );
}

/// The limit still protects blocks that were in the database when the program
/// started and blocks that arrived afterwards.
///
/// Go: TestTheReorgLimitStillCountsBlocksThatWereNotJustDownloaded
#[test]
fn the_reorg_limit_still_counts_blocks_that_were_not_just_downloaded() {
    let mined = start_test_node_with("devnet", |network| {
        network.economics.reorg_limit_blocks = 100;
    });
    let keeper = &mined.node.keeper;
    let limit = mined.network().economics.reorg_limit_blocks;

    // Nothing downloaded: every block counts.
    let depth = keeper.download.counted_reorg_depth(500, 380);
    assert_eq!(
        depth, 120,
        "with nothing downloaded, 120 blocks counted as {depth}"
    );
    let lowest = keeper.download.lowest_replaceable_ancestor(500, limit);
    assert_eq!(
        lowest, 400,
        "with nothing downloaded the furthest back is #400, got #{lowest}"
    );
    // A node that had 200 blocks, downloaded up to 450, was then confirmed
    // by a node that is not a seed, and has since received 50 more.
    keeper.download.set(200, 450, false);
    for (ancestor, want) in [
        (480, 20),  // only blocks received since
        (450, 50),  // all of those
        (300, 50),  // into the downloaded blocks: they do not count
        (200, 50),  // all of the downloaded blocks
        (150, 100), // 50 since, and 50 it already had
        (149, 101),
    ] {
        let got = keeper.download.counted_reorg_depth(500, ancestor);
        assert_eq!(
            got, want,
            "parting at #{ancestor} counts {got} blocks, want {want}"
        );
    }
    let lowest = keeper.download.lowest_replaceable_ancestor(500, limit);
    assert_eq!(lowest, 150, "the furthest back is #150, got #{lowest}");
    // Once more than the limit has arrived since, the downloaded blocks are
    // out of reach again.
    let lowest = keeper.download.lowest_replaceable_ancestor(600, limit);
    assert_eq!(
        lowest, 500,
        "150 blocks after the download the furthest back is #500, got #{lowest}"
    );
    keeper.download.set(0, 0, false);
}

/// Second review: the freedom from the reorganisation limit lasted only while
/// the program ran and only for the blocks downloaded at start. A newcomer
/// kept on a seed's chain for an hour, or restarted, was locked in again.
///
/// Go: TestANewcomerStaysFreeUntilSomeoneOtherThanASeedAgrees
#[test]
fn a_newcomer_stays_free_until_someone_other_than_a_seed_agrees() {
    let mut mined = start_test_node_with("devnet", |network| {
        network.economics.reorg_limit_blocks = 3;
    });
    let chain = mined.build_test_chain(12);
    mined.roll_back_to(0);
    mined.as_only_seed(&StandIn::honest("seed", &chain[..9]));
    let keeper = mined.node.keeper.clone();

    keeper.run_initial_download();
    assert_eq!(
        mined.tip().height,
        8,
        "the newcomer should be at #8, is at #{}",
        mined.tip().height
    );
    // Blocks that arrive afterwards do not start the limit either: nobody
    // but the seed has vouched for any of this yet.
    for block in &chain[9..] {
        mined.node.hold(block);
    }
    let depth = keeper.download.counted_reorg_depth(12, 1);
    assert_eq!(
        depth, 0,
        "before anyone but a seed agrees, {depth} blocks count against the limit"
    );
    // Stopped and started again: still free, from the same height.
    keeper.download.set(0, 0, false);
    keeper.begin_initial_download();
    let depth = keeper.download.counted_reorg_depth(12, 1);
    assert_eq!(
        depth, 0,
        "after a restart, {depth} blocks count against the limit"
    );
    // A node that is not a seed, holding the same chain, settles it.
    let other = StandIn::honest("other", &chain);
    let url = other.serve();
    let port: u16 = url.rsplit(':').next().unwrap().parse().unwrap();
    if also_serve_on(&other, "127.0.0.2", port).is_none() {
        eprintln!("this machine cannot listen on 127.0.0.2:{port}: the test is skipped");
        return;
    }
    *mined.node.world.operator.lock().unwrap() = operator_sources_from("127.0.0.2", port);
    keeper.try_settle_initial_download();
    let depth = keeper.download.counted_reorg_depth(12, 1);
    assert_eq!(
        depth, 0,
        "the blocks held when it was settled should stay uncounted, {depth} count"
    );
    let depth = keeper.download.counted_reorg_depth(20, 1);
    assert_eq!(
        depth, 8,
        "blocks received after it was settled should count: 8 expected, {depth} counted"
    );
    // And that survives a restart: every block now in the database counts.
    keeper.download.set(0, 0, false);
    keeper.begin_initial_download();
    let depth = keeper.download.counted_reorg_depth(12, 1);
    assert_eq!(
        depth, 11,
        "after settling and a restart all 11 blocks should count, {depth} do"
    );
}

/// Third review: a rival branch was checked with RandomX keys read from the
/// node's own chain. For a newcomer, which is not held back by the
/// reorganisation limit, the two chains can part below a key block; every
/// block of the real chain that depends on that key then failed, and the
/// newcomer stayed on the seed's chain however much heavier the real one was.
///
/// Go: TestARivalBranchIsCheckedWithItsOwnRandomXKeys
#[test]
fn a_rival_branch_is_checked_with_its_own_random_x_keys() {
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
            network.economics.reorg_limit_blocks = 2;
        },
        1,
        true,
    );
    let mut timestamp = node.network().genesis_timestamp + 100;

    // The key changes every 4 blocks and trails by 2. Both chains share
    // blocks 1 to 3. The seed's runs to block 9, the real one to block 15,
    // so each has key blocks (4 and 8) that the other does not.
    for _ in 0..3 {
        timestamp += 45;
        node.extend_test_chain(timestamp, &test_address("shared"), &[]);
    }
    let fork_time = timestamp;
    for _ in 0..6 {
        timestamp += 45;
        node.extend_test_chain(timestamp, &test_address("the seed's own miner"), &[]);
    }
    let seed_chain = node.local_chain();
    node.roll_back_to(3);
    timestamp = fork_time;
    for _ in 0..12 {
        timestamp += 45;
        node.extend_test_chain(timestamp, &test_address("everyone else"), &[]);
    }
    let real_chain = node.local_chain();
    assert!(
        sum_block_work(&real_chain) > sum_block_work(&seed_chain),
        "the test's real chain should hold more work than the seed's"
    );
    assert!(
        seed_chain[4].hash != real_chain[4].hash && node.network().pow_key_height(7) == 4,
        "the test needs the two chains to differ at a block that is a RandomX key"
    );

    node.roll_back_to(0);
    node.as_only_seed(&StandIn::honest("seed", &seed_chain));
    node.keeper.run_initial_download();
    let tip = node.tip();
    assert_eq!(
        tip.hash,
        seed_chain[seed_chain.len() - 1].hash,
        "the newcomer should first have what the seed gave it; it is at #{}",
        tip.height
    );

    let real = StandIn::honest("real", &real_chain);
    let url = real.serve();
    let port: u16 = url.rsplit(':').next().unwrap().parse().unwrap();
    if also_serve_on(&real, "127.0.0.2", port).is_none() {
        eprintln!("this machine cannot listen on 127.0.0.2:{port}: the test is skipped");
        return;
    }
    node.hears_from("127.0.0.2", port);
    node.keeper.trigger_pass();
    node.keeper.wait_for_background();
    let tip = node.tip();
    assert_eq!(
        tip.hash,
        real_chain[real_chain.len() - 1].hash,
        "the newcomer stayed on the seed's chain at #{}: the real chain's blocks were checked with the wrong RandomX keys",
        tip.height
    );

    // A branch whose blocks were mined under some other key is still refused.
    let mut forged: Vec<_> = real_chain[4..].to_vec();
    forged[0].hash = "ab".repeat(32);
    let (work, wins) = node.keeper.with_chain(|chain| {
        chain.measure_candidate_branch(
            &mut |start| {
                forged
                    .iter()
                    .filter(|block| block.height >= start)
                    .cloned()
                    .collect()
            },
            3,
            &real_chain[3].hash,
            15,
            0,
            &node.keeper.proofs,
        )
    });
    assert!(
        !wins && work == 0,
        "a branch that does not prove its work was measured as having some"
    );
}
