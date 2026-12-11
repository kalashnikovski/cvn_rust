//! Translated from `relay_repairs_test.go`: three things a private miner
//! needs of the relay. A private miner accepts no connections, so nobody can
//! download a block from it. Everything of its that reaches the network goes
//! up the connections it opened itself.

use std::time::{Duration, Instant};

use cvn_core::network::Network;
use cvn_core::wire::{Block, decode_block_from_peer};
use cvn_net::relay::{
    BLOCK_FETCHES_KEPT, BLOCK_FETCHES_PER_ADDRESS, MISSING_PARENT_REACH, MISSING_PARENT_WALK,
};

use crate::common::{
    TestNode, announcement_text, ask_for_missing_parent, connect_to, handle_block_announcement,
    how_many_asked, made_up_chain, mesh_of, number_hash, open_line, read_relay_frame, requests_on,
    test_hash, write_frame,
};

/// One address may have eight announced blocks on their way at once, because
/// announcing a block that does not exist costs nothing. Blocks that came do
/// not count: their sender did what it said. A miner that finds more than
/// eight large blocks in half a minute is asked for every one of them. (They
/// used to count, and every node it told passed the ninth over.)
///
/// Go: `TestAnAddressIsHeldOnlyToAnnouncedBlocksThatHaveNotCome`.
#[test]
fn an_address_is_held_only_to_announced_blocks_that_have_not_come() {
    // This node holds no blocks: its chain is the first block alone.
    let mesh = mesh_of(TestNode::with_chain(1), &[]);
    let (near, far) = open_line(&mesh);
    let asked = requests_on(far);
    const MINER: &str = "10.0.0.66";
    let hash_of = |i: i64| number_hash(i + 1);
    let announce = |i: i64| {
        handle_block_announcement(&mesh, &near, MINER, &announcement_text(5, &hash_of(i)));
    };

    for i in 0..BLOCK_FETCHES_PER_ADDRESS as i64 + 3 {
        announce(i);
    }
    let (got, _) = how_many_asked(&asked, Duration::from_millis(300));
    assert_eq!(
        got,
        BLOCK_FETCHES_PER_ADDRESS,
        "of {} blocks announced and not yet come, {got} were asked for; the limit is {}",
        BLOCK_FETCHES_PER_ADDRESS + 3,
        BLOCK_FETCHES_PER_ADDRESS
    );
    // The eight come, and so does every block announced after them.
    for i in 0..BLOCK_FETCHES_PER_ADDRESS as i64 {
        assert!(
            mesh.relay
                .note_announced_block_arrived(&hash_of(i), Instant::now())
                .is_some(),
            "set-up: block {i} was not one that had been asked for"
        );
    }
    const MORE: usize = 20;
    for i in 100..100 + MORE as i64 {
        announce(i);
        mesh.relay
            .note_announced_block_arrived(&hash_of(i), Instant::now());
    }
    let (got, _) = how_many_asked(&asked, Duration::from_millis(300));
    assert_eq!(
        got, MORE,
        "a miner that delivered every block was asked for {got} of its next {MORE}; want all of them"
    );
    // And one that stops delivering is held to eight again.
    for i in 200..230 {
        announce(i);
    }
    let (got, _) = how_many_asked(&asked, Duration::from_millis(300));
    assert_eq!(
        got, BLOCK_FETCHES_PER_ADDRESS,
        "of 30 more blocks that did not come, {got} were asked for; the limit is {BLOCK_FETCHES_PER_ADDRESS}"
    );
}

/// A block that comes down a connection without the block it stands on is
/// taken as word that its sender has that one, and it is asked for down the
/// same connection. Not for the next block (nothing is missing), not for a
/// block at or below this node's own height (that is another branch), and
/// not for one further ahead than a gap is mended this way.
///
/// Go: `TestABlockWithoutItsParentHasTheParentAskedForDownTheSameConnection`.
/// The chain is the first block and three made-up ones, so the newest is
/// block 3.
#[test]
fn a_block_without_its_parent_has_the_parent_asked_for_down_the_same_connection() {
    let mesh = mesh_of(TestNode::with_chain(4), &[]);
    let tip = made_up_chain(4).pop().expect("the newest block");
    let (near, far) = open_line(&mesh);
    let asked = requests_on(far);
    const SENDER: &str = "10.0.0.7";

    let cases = [
        // the next block
        Block {
            height: 4,
            prev_hash: tip.hash.clone(),
            hash: test_hash("a"),
            ..Block::default()
        },
        // a rival of the newest
        Block {
            height: 3,
            prev_hash: test_hash("b"),
            hash: test_hash("c"),
            ..Block::default()
        },
        // below it
        Block {
            height: 2,
            prev_hash: test_hash("b"),
            hash: test_hash("c"),
            ..Block::default()
        },
        // too far ahead
        Block {
            height: 3 + 2 + MISSING_PARENT_WALK,
            prev_hash: test_hash("d"),
            hash: test_hash("e"),
            ..Block::default()
        },
        Block {
            height: 5,
            prev_hash: "not an identifier".to_string(),
            hash: test_hash("f"),
            ..Block::default()
        },
    ];
    for block in &cases {
        ask_for_missing_parent(&mesh, &near, SENDER, block);
    }
    let (got, last) = how_many_asked(&asked, Duration::from_millis(300));
    assert_eq!(
        got,
        0,
        "blocks that are not just ahead of this node led to {got} request(s), the last for block {:?}",
        last.map(|last| last.height)
    );

    // Two ahead: block 4 is missing.
    let child = Block {
        height: 5,
        prev_hash: test_hash("9"),
        hash: test_hash("8"),
        ..Block::default()
    };
    ask_for_missing_parent(&mesh, &near, SENDER, &child);
    let (got, last) = how_many_asked(&asked, Duration::from_millis(300));
    let last = last.unwrap_or_default();
    assert!(
        got == 1 && last.height == 4 && last.hash == child.prev_hash,
        "a block two ahead led to {got} request(s), the last for block {} {}; want one for block 4, its parent",
        last.height,
        last.hash
    );
    // The parent is on its way, which is what keeps the child (placeAfterItsParent).
    assert!(
        mesh.relay.followed(&child.prev_hash).is_some(),
        "the parent is not noted as asked for, so the child would not be kept for it"
    );
    // The same child again: its parent is not asked for twice.
    ask_for_missing_parent(&mesh, &near, SENDER, &child);
    let (got, _) = how_many_asked(&asked, Duration::from_millis(300));
    assert_eq!(got, 0, "the same parent was asked for {got} more time(s)");
    // As far ahead as a gap is mended this way.
    let farthest = Block {
        height: 3 + 1 + MISSING_PARENT_WALK,
        prev_hash: test_hash("7"),
        hash: test_hash("6"),
        ..Block::default()
    };
    ask_for_missing_parent(&mesh, &near, SENDER, &farthest);
    let (got, last) = how_many_asked(&asked, Duration::from_millis(300));
    let last = last.unwrap_or_default();
    assert!(
        got == 1 && last.height == farthest.height - 1,
        "a block {} ahead led to {got} request(s), the last for block {}; want one for its parent",
        MISSING_PARENT_WALK + 1,
        last.height
    );
}

/// A node hands over a block of its own chain when it is asked for it by
/// height and identifier: any of its newest hundred, and no other. A wrong
/// identifier, the first block, a height above its own and a block further
/// back are not answered.
///
/// Go: `TestANodeHandsOverABlockOfItsOwnChainWhenAskedByItsIdentifier`. The
/// requests go down a connection the node serves, as a node's are.
#[test]
fn a_node_hands_over_a_block_of_its_own_chain_when_asked_by_its_identifier() {
    const HEIGHT: i64 = MISSING_PARENT_REACH + 5;
    let blocks = made_up_chain(HEIGHT + 1);
    let mesh = mesh_of(TestNode::new(blocks.clone()), &[]);
    assert_eq!(
        blocks.last().map(|tip| tip.height),
        Some(HEIGHT),
        "set-up: the chain is not at block {HEIGHT}"
    );
    let served = connect_to(&mesh);
    let network = Network::devnet_as_go();
    let ask = |wanted_height: i64, hash: &str| -> Option<Block> {
        write_frame(
            &served.far,
            &format!("BLOCK_REQUEST:{}", announcement_text(wanted_height, hash)),
        );
        let payload = read_relay_frame(&served.far, Duration::from_millis(400))?;
        let body = payload.strip_prefix("BLOCK_BROADCAST:")?;
        decode_block_from_peer(body.as_bytes(), &network).ok()
    };

    let oldest = HEIGHT - MISSING_PARENT_REACH;
    for wanted in [HEIGHT, HEIGHT - 1, HEIGHT - 50, oldest] {
        let hash = &blocks[wanted as usize].hash;
        let got = ask(wanted, hash);
        let answered = got.is_some();
        let got = got.unwrap_or_default();
        assert!(
            answered && got.hash == *hash && got.height == wanted,
            "asked for block {wanted} by its identifier: answered {answered} with block {} {}",
            got.height,
            got.hash
        );
    }
    let cases = [
        (
            "a block with another identifier at that height",
            HEIGHT - 1,
            test_hash("a"),
        ),
        (
            "a block one further back than is handed over",
            oldest - 1,
            blocks[(oldest - 1) as usize].hash.clone(),
        ),
        ("the first block", 0, blocks[0].hash.clone()),
        ("a height above this node's own", HEIGHT + 1, test_hash("b")),
        (
            "a block's identifier at the wrong height",
            50,
            blocks[49].hash.clone(),
        ),
    ];
    for (name, height, hash) in &cases {
        if let Some(got) = ask(*height, hash) {
            panic!(
                "asked for {name}, the node handed over block {}",
                got.height
            );
        }
    }
}

/// When the table of announced blocks is full of blocks that have come, a new
/// block is still asked for: one that came gives up its place. (Blocks that
/// came do not count against the address that announced them, so without this
/// a full table would have had nobody to take a place from.)
///
/// Go: `TestATableFullOfBlocksThatCameStillTakesANewOne`.
#[test]
fn a_table_full_of_blocks_that_came_still_takes_a_new_one() {
    let mesh = mesh_of(TestNode::with_chain(1), &[]);
    let (near, far) = open_line(&mesh);
    let asked = requests_on(far);
    let hash_of = |i: i64| number_hash(i + 1);
    let announce = |i: i64, from: &str| {
        handle_block_announcement(&mesh, &near, from, &announcement_text(5, &hash_of(i)));
    };
    let table_holds = |hash: &str| -> (bool, usize) {
        (mesh.relay.followed(hash).is_some(), mesh.relay.fetches())
    };

    // Every place taken by a block that came, each announced by another address.
    for i in 0..BLOCK_FETCHES_KEPT as i64 {
        announce(i, &format!("10.1.{}.{}", i / 200, i % 200));
        mesh.relay
            .note_announced_block_arrived(&hash_of(i), Instant::now());
    }
    let (got, _) = how_many_asked(&asked, Duration::from_millis(500));
    assert_eq!(
        got, BLOCK_FETCHES_KEPT,
        "set-up: {got} of {BLOCK_FETCHES_KEPT} blocks were asked for"
    );
    let (_, size) = table_holds(&hash_of(0));
    assert_eq!(
        size, BLOCK_FETCHES_KEPT,
        "set-up: the table holds {size} entries, want it full at {BLOCK_FETCHES_KEPT}"
    );

    announce(1000, "10.9.9.9");
    let (got, last) = how_many_asked(&asked, Duration::from_millis(300));
    assert!(
        got == 1 && last.is_some_and(|last| last.hash == hash_of(1000)),
        "a new block announced to a full table led to {got} request(s); want it asked for"
    );
    let (held, size) = table_holds(&hash_of(1000));
    assert!(
        held && size == BLOCK_FETCHES_KEPT,
        "the new block is in the table: {held}; the table holds {size} entries, want {BLOCK_FETCHES_KEPT}"
    );
}
