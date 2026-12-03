//! From `round12_fixes_test.go`: one test,
//! `TestTwoSeedsSettleWhatAPrivateNodeDownloaded`.
//!
//! `TestOnlySoManyBlocksAreKeptWaitingForAParent` is left out: it is of the
//! table of blocks kept for a parent (`placeAfterItsParent`, `blockRelay`,
//! `childrenKeptPerParent`), which the Rust node does not have yet. The
//! file's other tests are of blocks, lists of nodes, connections and the
//! status page, and are not of this piece.

use std::sync::atomic::Ordering;

use crate::helpers::also_serve_on;
use crate::node::start_test_node;
use crate::support::StandIn;

/// The blocks a private node took at start, from the seeds alone, were never
/// settled, since nobody but a seed held them, and the protection against
/// replacing its own blocks never came to protect it. Now two different seeds
/// holding its chain settle it. One seed does not, a seed that holds another
/// chain does not count, and for a public node nothing changes: it still waits
/// for a node that is not a seed (outside review, round 12, finding 9;
/// Nikola's decision of 30 November 2026).
///
/// Go: TestTwoSeedsSettleWhatAPrivateNodeDownloaded
#[test]
fn two_seeds_settle_what_a_private_node_downloaded() {
    let mut mined = start_test_node("devnet");
    let chain = mined.build_test_chain(12);
    mined.node.world.private.store(true, Ordering::SeqCst);
    let keeper = mined.node.keeper.clone();
    let open = || keeper.download.standing().0;

    // One seed holds this node's chain; another machine holds a shorter one.
    let same = StandIn::honest("same", &chain);
    let first_seed = mined.as_only_seed(&same);
    let other = StandIn::honest("other", &chain[..3]);
    other.serve();
    let Some(other_seed) = also_serve_on(&other, "127.0.0.3", 0) else {
        eprintln!("this machine cannot listen on 127.0.0.3: the test is skipped");
        return;
    };
    let seeds = &mined.node.world.seeds;
    *seeds.lock().unwrap() = vec![first_seed.clone()];

    keeper.download.set(1, 1, true);
    keeper.try_settle_initial_download();
    assert!(
        open(),
        "one seed alone settled what a private node downloaded"
    );
    *seeds.lock().unwrap() = vec![first_seed.clone(), other_seed.clone()];
    keeper.try_settle_initial_download();
    assert!(
        open(),
        "a seed that holds another chain was counted as holding this one"
    );
    let depth = keeper.download.counted_reorg_depth(12, 1);
    assert_eq!(
        depth, 0,
        "before it is settled, {depth} blocks count against the limit"
    );

    // A second seed that holds the same chain.
    let Some(second_seed) = also_serve_on(&same, "127.0.0.2", 0) else {
        eprintln!("this machine cannot listen on 127.0.0.2: the test is skipped");
        return;
    };
    *seeds.lock().unwrap() = vec![first_seed, other_seed, second_seed];

    // A public node still waits for a node that is not a seed.
    mined.node.world.private.store(false, Ordering::SeqCst);
    keeper.try_settle_initial_download();
    assert!(
        open(),
        "two seeds settled what a public node downloaded; it waits for a node that is not a seed"
    );
    mined.node.world.private.store(true, Ordering::SeqCst);
    keeper.try_settle_initial_download();
    assert!(
        !open(),
        "two different seeds hold the private node's chain, and its download is still not settled"
    );
    let depth = keeper.download.counted_reorg_depth(20, 1);
    assert_eq!(
        depth, 8,
        "blocks received after it was settled should count: 8 expected, {depth} counted"
    );
}
