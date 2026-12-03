//! From `audit_round3_test.go`: the three tests of start-up and of a source
//! that stops answering. The other tests of that file are not of this piece
//! (the first block's answer, relief, waiting transfers, the work server).

use std::sync::atomic::Ordering;
use std::time::Duration;

use cvn_core::wire::Block;

use crate::helpers::{also_serve_on, own_node};
use crate::node::start_test_node;
use crate::support::StandIn;

/// Round 2.5 finding: at start-up the node believed the highest height any
/// remembered node claimed, and did not start mining until it got there. A
/// node claiming a height it would never deliver kept it from ever starting.
///
/// Go: TestStartUpDoesNotWaitOnAStrangersClaim
#[test]
fn start_up_does_not_wait_on_a_strangers_claim() {
    let mut node = own_node(|_| {}, 1, false);
    let ours = node.build_test_chain(6);

    let seed = StandIn::honest("seed", &ours); // an honest seed, no further on than we are
    node.as_only_seed(&seed);
    let liar = StandIn::honest("liar", &ours);
    liar.claim(1000000000, "99999999999999999999999999999999");
    let url = liar.serve();
    let port: u16 = url.rsplit(':').next().unwrap().parse().unwrap();
    if also_serve_on(&liar, "127.0.0.2", port).is_none() {
        eprintln!("this machine cannot listen on 127.0.0.2:{port}: the test is skipped");
        return;
    }
    node.hears_from("127.0.0.2", port);

    let (finished, done) = std::sync::mpsc::channel();
    let keeper = node.keeper.clone();
    std::thread::spawn(move || {
        keeper.run_initial_download();
        let _ = finished.send(());
    });
    assert!(
        done.recv_timeout(Duration::from_secs(60)).is_ok(),
        "start-up is still waiting on a node that claimed a height it will never deliver"
    );
    let tip = node.tip();
    assert!(
        tip.height == 6 && tip.hash == ours[6].hash,
        "start-up moved the chain to #{}",
        tip.height
    );
    assert!(
        !node.keeper.is_changing(),
        "start-up finished and left mining paused"
    );
}

/// Go: TestStartUpCatchesUpFromASeed
#[test]
fn start_up_catches_up_from_a_seed() {
    let mut mined = start_test_node("devnet");
    let full = mined.build_test_chain(14);
    mined.roll_back_to(4);
    mined.as_only_seed(&StandIn::honest("seed", &full));

    mined.node.keeper.run_initial_download();
    let tip = mined.tip();
    assert!(
        tip.height == 14 && tip.hash == full[14].hash,
        "after start-up the node is at #{}, want #14",
        tip.height
    );
}

/// Round 2.5 finding: a seed that failed to answer one small request was
/// treated as having a different chain, and set aside as a liar.
///
/// Go: TestASourceThatStopsAnsweringIsNotBlamed
#[test]
fn a_source_that_stops_answering_is_not_blamed() {
    let mut mined = start_test_node("devnet");
    let ours = mined.build_test_chain(6);
    let mut ahead = ours.clone();
    ahead.push(Block {
        height: 7,
        hash: "ab".repeat(32),
        ..Block::default()
    });

    let seed = StandIn::honest("seed", &ahead);
    let source = mined.as_only_seed(&seed);
    seed.silent.store(true, Ordering::SeqCst); // it reports its height, then answers nothing more

    mined.node.keeper.trigger_pass();
    assert!(
        !mined.is_set_aside(&source),
        "a seed that stopped answering was set aside as if it had lied"
    );
    assert!(
        mined.tip().hash == ours[6].hash,
        "the chain changed although the source delivered nothing"
    );
}
