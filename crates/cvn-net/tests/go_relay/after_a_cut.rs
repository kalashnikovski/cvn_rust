//! Translated from `after_a_cut_test.go`.
//!
//! WHAT A MINER AND A SEED DO IN THE FIRST MINUTE AFTER A CUT
//!
//! On 30 November 2026 a private miner on the development network was cut
//! off for about eight minutes with its miner running, and found nine blocks
//! alone. The seeds ended on its chain, as they should. But they took two
//! minutes over it, and the walk for parents one at a time, which is there
//! for exactly this, did not run on any of them. The seeds' own logs showed
//! why, and these tests hold the three mends.

use std::net::Shutdown;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::channel;
use std::time::Duration;

use cvn_net::relay::{BLOCK_ANNOUNCERS_KEPT, BLOCK_FETCH_PATIENCE};
use cvn_net::talk::Announcement;

use crate::common::{
    TestNode, announcement_text, handle_block_announcement, how_many_asked, listen_as_a_node,
    made_up_chain, mesh_of, number_hash, open_line, read_and_never_answer, read_block_from,
    requests_on, wait_for_nobody_left_to_ask, write_frame,
};

/// A block asked for down a line that has since closed is asked for again
/// when the same address offers it down another line.
///
/// The miner, with no connection open, called each seed afresh, handed over
/// its newest block and hung up. The seed asked for that block's parent down
/// the same line, which was closed. A moment later the miner's own connection
/// was back and its next block came down it. The seed wanted the parent
/// again, found it had asked that address already, and asked nobody.
///
/// Go: `TestABlockAskedForDownAClosedLineIsAskedForAgainDownALiveOne`. The
/// wait is the node's own, in real time.
#[test]
fn a_block_asked_for_down_a_closed_line_is_asked_for_again_down_a_live_one() {
    // This node holds no blocks: its chain is the first block alone.
    let mesh = mesh_of(TestNode::with_chain(1), &[]);

    const MINER: &str = "10.0.0.66";
    let parent = Announcement {
        height: 5,
        hash: number_hash(77),
    };
    let body = parent.to_json();

    // The line the miner called on, and closed.
    let (dead_near, dead_far) = open_line(&mesh);
    let dead_far_again = dead_far.try_clone().expect("a second handle");
    let asked_on_dead = requests_on(dead_far);
    handle_block_announcement(&mesh, &dead_near, MINER, &body);
    let (got, _) = how_many_asked(&asked_on_dead, Duration::from_millis(300));
    assert_eq!(
        got, 1,
        "set-up: the block was asked for {got} times down the first line; want once"
    );
    dead_near.close();
    let _ = dead_far_again.shutdown(Shutdown::Both);

    // The miner's own connection, open again. The same address, another line.
    let (live_near, live_far) = open_line(&mesh);
    let asked_on_live = requests_on(live_far);
    handle_block_announcement(&mesh, &live_near, MINER, &body);
    let (got, last) = how_many_asked(
        &asked_on_live,
        BLOCK_FETCH_PATIENCE + Duration::from_secs(6),
    );
    assert!(
        got == 1 && last.is_some_and(|last| last.hash == parent.hash),
        "the block was asked for {got} times down the live line; want once. The request that went down the closed line stood in its way"
    );

    // Offering it again down the same line brings no further request. Nor
    // does a third line: an address gets one further request for a block,
    // or it could have the block followed for good by offering it down one
    // line and then another.
    handle_block_announcement(&mesh, &live_near, MINER, &body);
    let (third_near, third_far) = open_line(&mesh);
    let asked_on_third = requests_on(third_far);
    handle_block_announcement(&mesh, &third_near, MINER, &body);
    let (got, _) = how_many_asked(
        &asked_on_live,
        BLOCK_FETCH_PATIENCE + Duration::from_secs(1),
    );
    assert_eq!(
        got, 0,
        "the same block offered again down the same line was asked for {got} more times; want none"
    );
    let (got, _) = how_many_asked(&asked_on_third, Duration::from_secs(1));
    assert_eq!(
        got, 0,
        "the same block offered down a third line was asked for {got} times; want none"
    );
    wait_for_nobody_left_to_ask(&mesh);
}

/// One address holds one place among those that can be asked for a block,
/// however many lines it offers the block down. Were each line a place, a
/// node with sixteen lines open would hold every place for a block, and the
/// honest neighbour that has the block would never be asked.
///
/// Go: `TestAnAddressWithManyLinesHoldsOnePlaceForABlock`.
#[test]
fn an_address_with_many_lines_holds_one_place_for_a_block() {
    let mesh = mesh_of(TestNode::with_chain(1), &[]);

    const CROWD: &str = "10.0.0.99";
    let wanted = Announcement {
        height: 5,
        hash: number_hash(78),
    };
    let body = wanted.to_json();
    let mut lines = Vec::new();
    for _ in 0..BLOCK_ANNOUNCERS_KEPT + 4 {
        let (near, far) = open_line(&mesh);
        // Whatever is asked down these lines is never answered.
        read_and_never_answer(far);
        handle_block_announcement(&mesh, &near, CROWD, &body);
        lines.push(near);
    }
    let places = mesh
        .relay
        .followed(&wanted.hash)
        .map(|fetch| fetch.waiting.len());
    assert!(
        places.is_some_and(|places| places <= 1),
        "one address offering a block down {} lines holds {places:?} places to be asked; want at most 1",
        BLOCK_ANNOUNCERS_KEPT + 4
    );

    // An honest neighbour that offers the same block still finds a place.
    let (honest_near, honest_far) = open_line(&mesh);
    let asked_of_honest = requests_on(honest_far);
    handle_block_announcement(&mesh, &honest_near, "10.0.0.7", &body);
    let (got, _) = how_many_asked(&asked_of_honest, 3 * BLOCK_FETCH_PATIENCE);
    assert_eq!(
        got, 1,
        "the honest neighbour was asked {got} times; want once"
    );
    wait_for_nobody_left_to_ask(&mesh);
}

/// A node that calls another up to hand over a block stays on the line for
/// a moment, and hands over the blocks below it if it is asked. It used to
/// hang up at once, so the request for the parent went to nobody.
///
/// Go: `TestANodeThatCallsWithABlockStaysToHandOverItsParents`. The chain is
/// the first block and four made-up ones.
#[test]
fn a_node_that_calls_with_a_block_stays_to_hand_over_its_parents() {
    let blocks = made_up_chain(5);
    let mesh = mesh_of(TestNode::new(blocks.clone()), &[]);
    let chain = &blocks[1..];
    let newest = chain.last().expect("the newest block").clone();
    let encoded = newest.to_json();
    let (address, calls) = listen_as_a_node();

    let (done_sender, done) = channel();
    {
        let mesh = mesh.clone();
        std::thread::spawn(move || {
            mesh.call_and_send(&address, &format!("BLOCK_BROADCAST:{encoded}"), "");
            let _ = done_sender.send(());
        });
    }
    let far = calls
        .recv_timeout(Duration::from_secs(5))
        .expect("set-up: the node did not call");
    let got = read_block_from(&far, Duration::from_secs(5));
    assert!(
        got.is_some_and(|got| got.hash == newest.hash),
        "the newest block did not come down the call"
    );
    // The far end asks for each block below, one at a time, as a node does
    // that is missing them.
    for i in (0..=chain.len() - 2).rev() {
        let request = announcement_text(chain[i].height, &chain[i].hash);
        write_frame(&far, &format!("BLOCK_REQUEST:{request}"));
        let got = read_block_from(&far, Duration::from_secs(3));
        assert!(
            got.is_some_and(|got| got.hash == chain[i].hash),
            "block #{} was asked for down the call and did not come: the caller had hung up",
            chain[i].height
        );
    }
    // A block asked for a second time is not handed over again, and the
    // call ends: nobody mending a gap asks twice.
    let request = announcement_text(chain[0].height, &chain[0].hash);
    write_frame(&far, &format!("BLOCK_REQUEST:{request}"));
    assert!(
        read_block_from(&far, Duration::from_secs(2)).is_none(),
        "a block asked for twice down one call was handed over twice"
    );
    assert!(
        done.recv_timeout(Duration::from_secs(2)).is_ok(),
        "the call was still open after a block was asked for twice"
    );
}

/// The call is not kept open by a far end that only talks. Each request
/// answered earns a little more time; anything else earns none.
///
/// Go: `TestACallWithABlockIsNotKeptOpenByChatter`. The chain is the first
/// block and one made-up one.
#[test]
fn a_call_with_a_block_is_not_kept_open_by_chatter() {
    let blocks = made_up_chain(2);
    let mesh = mesh_of(TestNode::new(blocks.clone()), &[]);
    let encoded = blocks[1].to_json();
    let (address, calls) = listen_as_a_node();

    let (done_sender, done) = channel();
    {
        let mesh = mesh.clone();
        std::thread::spawn(move || {
            mesh.call_and_send(&address, &format!("BLOCK_BROADCAST:{encoded}"), "");
            let _ = done_sender.send(());
        });
    }
    let far = calls.recv().expect("the node called");
    let stop = Arc::new(AtomicBool::new(false));
    {
        let (far, stop) = (far.try_clone().expect("a second handle"), stop.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(200));
                write_frame(&far, "PEER_PING:DISCOVERY_REQUEST");
            }
        });
    }
    let limit = BLOCK_FETCH_PATIENCE + Duration::from_secs(3);
    let ended = done.recv_timeout(limit);
    stop.store(true, Ordering::SeqCst);
    assert!(
        ended.is_ok(),
        "a far end that sent a hello five times a second kept the call open past {limit:?}"
    );
}

/// A transfer is handed over and the call ends at once: there is nothing
/// below a transfer to ask for.
///
/// Go: `TestACallWithATransferEndsAtOnce`.
#[test]
fn a_call_with_a_transfer_ends_at_once() {
    let mesh = mesh_of(TestNode::with_chain(1), &[]);
    let (address, calls) = listen_as_a_node();
    let began = std::time::Instant::now();
    let (done_sender, done) = channel();
    {
        let mesh = mesh.clone();
        std::thread::spawn(move || {
            mesh.call_and_send(&address, "TX_BROADCAST:{}", "");
            let _ = done_sender.send(());
        });
    }
    let _far = calls.recv().expect("the node called");
    assert!(
        done.recv_timeout(Duration::from_secs(2)).is_ok(),
        "a call that carried a transfer was still open after {:?}",
        began.elapsed()
    );
}
