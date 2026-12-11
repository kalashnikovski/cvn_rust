//! Translated from `round12_fixes_test.go`, the tests that go through the
//! relay, the list of nodes heard from, and the sending of a block or a
//! transfer.
//!
//! WHAT THE OUTSIDE REVIEW OF ROUND 12 FOUND, AND WHAT WAS DONE ABOUT IT
//!
//! The reviewer wrote tests that failed on the code as it was. Most of the
//! tests here are those turned round, so that they pass on the code as it is
//! and would fail with the mend taken out.

use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::{Duration, Instant};

use cvn_core::wire::Block;
use cvn_net::chain::Chain;
use cvn_net::mesh::MAX_PEER_MAP_CAPACITY;
use cvn_net::params::NetParams;
use cvn_net::relay::{BLOCK_FETCHES_PER_ADDRESS, CHILDREN_KEPT_IN_ALL, CHILDREN_KEPT_PER_PARENT};
use cvn_net::room::address_key;
use cvn_net::talk::Announcement;

use crate::common::{
    TestNode, announcement_text, connect_to, handle_block_announcement, how_many_asked,
    made_up_chain, mesh_of, mesh_on, number_hash, open_line, read_relay_frame, requests_on,
    write_frame,
};

/// Only so many blocks are kept waiting for a parent that has not come: two
/// for one parent, and sixty-four in all. A stranger could send any number
/// of them, each naming a parent that never came, and a node held every one
/// in memory until the wait ran out (outside review, round 12, finding 2).
/// One that finds no place is dealt with at once, and the places are given
/// back when the wait is over.
///
/// Go: `TestOnlySoManyBlocksAreKeptWaitingForAParent`. In part. In Go,
/// `placeAfterItsParent` keeps the block and starts the wait that ends by
/// itself and gives the place back. In Rust the table (`Relay::keep_until_parent`)
/// keeps the place and says when the wait runs out; whoever placed the block
/// gives the place back (`done_keeping`). That whoever is the placing of a
/// block, which is not ported. So what is checked here is the count of
/// places taken, two for a parent and sixty-four in all, and that every place
/// comes back when it is given back; left out is that they are given back by
/// themselves when the wait runs out. The rule that a parent is held when it
/// is the newest block, or the chain is as high as the block, is written out
/// here as Go has it (see `a_rival_of_the_newest_block_is_not_kept_waiting`).
#[test]
fn only_so_many_blocks_are_kept_waiting_for_a_parent() {
    // The chain is at block 0, so a block 2 is two ahead of it.
    let mesh = mesh_of(TestNode::with_chain(1), &[]);
    let (line, _far) = open_line(&mesh);
    let five_seconds_ago = Instant::now()
        .checked_sub(Duration::from_secs(5))
        .expect("the machine has been on for five seconds");

    // A parent that was asked for five seconds ago: the wait, which is twice
    // four seconds, ends about three seconds from now. Go puts the entry
    // into its table by hand, under one address. Here the table is asked, and
    // it holds each address to eight blocks begun, so each parent is
    // announced by an address of its own.
    let asked = |parent: &str, number: i64| {
        mesh.relay.follow_announced_block(
            &line,
            &format!("198.51.100.{number}"),
            &Announcement {
                height: 1,
                hash: parent.to_string(),
            },
            false,
            five_seconds_ago,
        );
    };
    let child = |parent: &str, which: i64| Block {
        height: 2,
        prev_hash: parent.to_string(),
        hash: number_hash(1_000_000 + which),
        ..Block::default()
    };
    // Whether a block is kept, and the parent it is kept for.
    let mut kept: Vec<String> = Vec::new();
    let mut place_after_its_parent = |block: Block| -> bool {
        let held = || {
            let (height, newest) = mesh.node.tip();
            newest == block.prev_hash || height >= block.height
        };
        let took = mesh
            .relay
            .keep_until_parent(&block.prev_hash, held, Instant::now())
            .is_some();
        if took {
            kept.push(block.prev_hash.clone());
        }
        took
    };

    let parent = number_hash(1);
    asked(&parent, 1);
    for i in 0..3 {
        let got = place_after_its_parent(child(&parent, i));
        let want = (i as usize) < CHILDREN_KEPT_PER_PARENT;
        assert_eq!(
            got,
            want,
            "child {} of one parent: kept {got}, want {want} (two are kept for one parent)",
            i + 1
        );
    }

    // Many parents, two children each.
    let mut taken = CHILDREN_KEPT_PER_PARENT; // the first parent's
    for p in 2..=2 + CHILDREN_KEPT_IN_ALL as i64 {
        let parent = number_hash(p);
        asked(&parent, p);
        for i in 0..CHILDREN_KEPT_PER_PARENT as i64 {
            if place_after_its_parent(child(&parent, p * 10 + i)) {
                taken += 1;
            }
        }
    }
    let in_all = mesh.relay.kept_in_all();
    assert!(
        taken == CHILDREN_KEPT_IN_ALL && in_all == CHILDREN_KEPT_IN_ALL,
        "of the blocks offered, {taken} were kept and {in_all} are counted as waiting; the most that may wait is {CHILDREN_KEPT_IN_ALL}"
    );

    // The wait runs out, and every place is given back (by whoever placed
    // the block, here).
    for parent in &kept {
        mesh.relay.done_keeping(parent);
    }
    let left = mesh.relay.kept_in_all();
    assert_eq!(
        left, 0,
        "when the wait was over, {left} block(s) were still counted as waiting; want none"
    );
}

/// A full list of nodes heard from never loses a seed, and still takes a node
/// that answered. The node heard from longest ago gave way, seed or not, and
/// two hundred hellos from strangers could leave a node without its seeds
/// (outside review, round 12, finding 7).
///
/// Go: `TestAFullListOfNodesHeardFromNeverLosesASeedAndStillTakesANewNode`.
/// Go puts the moments into the list by hand; here they are handed to
/// `note_heard_from`, counted from an hour and a bit ahead of now so that no
/// moment is before the machine started.
#[test]
fn a_full_list_of_nodes_heard_from_never_loses_a_seed_and_still_takes_a_new_node() {
    let mesh = mesh_of(TestNode::with_chain(1), &["203.0.113.5"]);
    let seed = mesh.gossip_address("203.0.113.5");
    let oldest_stranger = mesh.gossip_address("198.51.100.1");
    let newcomer = mesh.gossip_address("198.51.100.250");
    let now = Instant::now() + Duration::from_secs(2 * 3600);

    mesh.note_heard_from(&seed, now - Duration::from_secs(3600));
    mesh.note_heard_from(&oldest_stranger, now - Duration::from_secs(50 * 60));
    let mut i = 2;
    while mesh.heard_from().len() < MAX_PEER_MAP_CAPACITY {
        mesh.note_heard_from(
            &mesh.gossip_address(&format!("198.51.100.{i}")),
            now - Duration::from_secs(i),
        );
        i += 1;
    }
    let listed = |address: &str| mesh.heard_from().iter().any(|other| other == address);
    let size = || mesh.heard_from().len();

    mesh.note_heard_from(&newcomer, now);
    assert_eq!(
        size(),
        MAX_PEER_MAP_CAPACITY,
        "after a new node was noted, the list holds {} nodes; want {MAX_PEER_MAP_CAPACITY}",
        size()
    );
    assert!(
        listed(&seed),
        "the seed, heard from longest ago, was struck off the full list"
    );
    assert!(
        !listed(&oldest_stranger),
        "the stranger heard from longest ago was kept, and something else was struck off"
    );
    assert!(
        listed(&newcomer),
        "the new node was not put on the full list"
    );

    // A node that is on the list already takes nobody's place.
    mesh.note_heard_from(&newcomer, now);
    mesh.note_heard_from(&seed, now);
    assert!(
        size() == MAX_PEER_MAP_CAPACITY && listed(&seed) && listed(&newcomer),
        "noting nodes that were on the list already left {} nodes, seed listed {}, new node listed {}",
        size(),
        listed(&seed),
        listed(&newcomer)
    );
}

/// One /64 is held to the announced blocks of one address: eight on their way
/// at once, however many addresses of the /64 announce them.
///
/// Go: `TestManyAddressesOfOneIPv6SubnetAreHeldToOneAddresssAnnouncedBlocks`.
#[test]
fn many_addresses_of_one_ipv6_subnet_are_held_to_one_addresss_announced_blocks() {
    // This node holds no blocks: its chain is the first block alone.
    let mesh = mesh_of(TestNode::with_chain(1), &[]);
    let (near, far) = open_line(&mesh);
    let asked = requests_on(far);

    for i in 0..BLOCK_FETCHES_PER_ADDRESS as i64 + 4 {
        let address = format!("2001:db8:1:2::{:x}", i + 1);
        let body = announcement_text(5, &number_hash(i + 1));
        // The name a node passes on a connection's behalf (see limitKey).
        handle_block_announcement(&mesh, &near, &address_key(&address), &body);
    }
    let (got, _) = how_many_asked(&asked, Duration::from_millis(300));
    assert_eq!(
        got,
        BLOCK_FETCHES_PER_ADDRESS,
        "of {} blocks announced from {} addresses of one /64, {got} were asked for; the limit for one address is {BLOCK_FETCHES_PER_ADDRESS}",
        BLOCK_FETCHES_PER_ADDRESS + 4,
        BLOCK_FETCHES_PER_ADDRESS + 4
    );
}

/// A node hands no block of its chain over while it is changing its chain.
/// What it holds at that moment is half one chain and half another, and a
/// block of a branch it is about to give up again was handed over as one of
/// its own (outside review, round 12, finding 11).
///
/// Go: `TestANodeHandsNoBlockOfItsChainOverWhileItIsChangingItsChain`. The
/// request goes down a connection the node serves.
#[test]
fn a_node_hands_no_block_of_its_chain_over_while_it_is_changing_its_chain() {
    const HEIGHT: i64 = 20;
    let mesh = mesh_of(TestNode::new(made_up_chain(HEIGHT + 1)), &[]);
    let wanted = mesh
        .node
        .block_at(HEIGHT - 5)
        .expect("a block of the chain");
    let served = connect_to(&mesh);
    let ask = || -> bool {
        let body = announcement_text(wanted.height, &wanted.hash);
        write_frame(&served.far, &format!("BLOCK_REQUEST:{body}"));
        let Some(payload) = read_relay_frame(&served.far, Duration::from_millis(400)) else {
            return false;
        };
        payload
            .strip_prefix("BLOCK_BROADCAST:")
            .and_then(|body| {
                cvn_core::wire::decode_block_from_peer(
                    body.as_bytes(),
                    &cvn_core::network::Network::devnet_as_go(),
                )
                .ok()
            })
            .is_some_and(|block| block.hash == wanted.hash)
    };

    mesh.node.is_changing_its_chain(false);
    assert!(
        ask(),
        "set-up: a block of the chain was not handed over when the node was not changing its chain"
    );
    mesh.node.is_changing_its_chain(true);
    assert!(
        !ask(),
        "a block of the chain was handed over while the node was changing it"
    );
    mesh.node.is_changing_its_chain(false);
    assert!(
        ask(),
        "a block of the chain was not handed over after the node had finished changing it"
    );
}

/// A private node's block is offered to the seeds even when it knows two
/// hundred other nodes. It chose eight of the nodes it knew of, seeds or not,
/// and was then refused the call to every one that was not a seed, so that
/// its block went to nobody when no connection was open (outside review,
/// round 12, finding 12).
///
/// Go: `TestAPrivateNodesBlockIsOfferedToTheSeedsWhenItKnowsTwoHundredOtherNodes`.
/// In part. Whether a private node may call an address is the Go `mayCall`,
/// which is not ported; the test's `TestNode` stands in for it with the one
/// rule the Go test lives on: a private node may call its seeds and no other
/// node. Left out: that the seeds are "not quiet" (`noteAnswerFrom`), which
/// is the other half of `mayCall`; and the setting of `CVN_BYPASS_SEED_IP`
/// to nothing, which Rust reads from the environment and the test leaves as
/// it finds it. Go waits for the sends begun in the background to end after
/// each block; Rust's go on by themselves, so the test waits at the end, as
/// Go does, for the seed to have been called the right number of times.
#[test]
fn a_private_nodes_block_is_offered_to_the_seeds_when_it_knows_two_hundred_other_nodes() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let port = listener.local_addr().expect("its address").port();
    let connections = Arc::new(AtomicI64::new(0));
    {
        let connections = connections.clone();
        std::thread::spawn(move || {
            while let Ok((conn, _)) = listener.accept() {
                connections.fetch_add(1, Ordering::SeqCst);
                std::thread::spawn(move || {
                    let _ = conn.set_read_timeout(Some(Duration::from_secs(3)));
                    let mut reader = &conn;
                    let _ = std::io::copy(&mut reader, &mut std::io::sink());
                });
            }
        });
    }
    let mut node = TestNode::with_chain(1);
    node.private = true;
    node.seeds = vec!["127.0.0.1".to_string()];
    let mut net = NetParams::devnet();
    net.seed_hosts = vec!["127.0.0.1".to_string()];
    net.gossip_port = port;
    let mesh = mesh_on(node, net);
    for i in 0..MAX_PEER_MAP_CAPACITY - 1 {
        let address = if i < 100 {
            format!("198.51.100.{}", i + 1)
        } else {
            format!("203.0.113.{}", i - 99)
        };
        mesh.note_heard_from(&mesh.gossip_address(&address), Instant::now());
    }

    const BLOCKS: i64 = 5;
    for _ in 0..BLOCKS {
        mesh.send_to_network("TX_BROADCAST:{}", "");
    }
    let deadline = Instant::now() + Duration::from_secs(1);
    while connections.load(Ordering::SeqCst) < BLOCKS && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let got = connections.load(Ordering::SeqCst);
    assert_eq!(
        got, BLOCKS,
        "the seed was called {got} times for {BLOCKS} blocks; want once for each"
    );
}
