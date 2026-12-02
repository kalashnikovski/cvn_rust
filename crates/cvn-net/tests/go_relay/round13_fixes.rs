//! Translated from `round13_fixes_test.go`, the tests that go through the
//! announced blocks, the sources that may be asked down a connection, and
//! the call that hands a block over.

use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::Duration;

use cvn_core::wire::Block;
use cvn_net::asks::{Asks, WIRE_SOURCES_KEPT, wire_source_name};
use cvn_net::chain::Chain;
use cvn_net::line::Line;
use cvn_net::moment::Moment;
use cvn_net::relay::{BLOCK_ANNOUNCERS_KEPT, BLOCK_FETCH_PATIENCE};
use cvn_net::room::{NEWCOMERS_ROOM_BYTES, STRANGER_SHARE_BYTES};
use cvn_net::standing::Standing;
use cvn_net::talk::Announcement;
use cvn_net::talk::{PING_PRIVATE_MARK, PING_TEXT};
use cvn_net::wire::FRAMES_WITHOUT_ROOM_AT_MOST;

use crate::common::{
    TestNode, announcement_text, connect_to, connected_pair, handle_block_announcement,
    how_many_asked, listen_as_a_node, made_up_chain, mesh_of, number_hash, open_line,
    read_and_never_answer, read_block_from, read_until_it_ends, requests_on, write_frame,
};

/// An address that has delivered a block to this node, or a seed, is asked
/// for an announced block before those that have not, and takes a place on a
/// full list. Sixteen addresses that announced a block and never sent it
/// filled the list, and the honest node that came next was never asked
/// (finding 9).
///
/// Go: `TestAnAnnouncerWithAGoodRecordIsAskedBeforeThoseWithout`. The wait is
/// the node's own, in real time.
#[test]
fn an_announcer_with_a_good_record_is_asked_before_those_without() {
    // This node holds no blocks: its chain is the first block alone.
    let mesh = mesh_of(TestNode::with_chain(1), &[]);
    let wanted = Announcement {
        height: 10,
        hash: number_hash(1309),
    };
    let body = wanted.to_json();
    // One that is asked at once and never sends, and sixteen that fill the
    // list of those waiting to be asked.
    let mut lines = Vec::new();
    for i in 0..=BLOCK_ANNOUNCERS_KEPT {
        let (near, far) = open_line(&mesh);
        read_and_never_answer(far);
        handle_block_announcement(&mesh, &near, &format!("198.51.100.{}", 100 + i), &body);
        lines.push(near);
    }
    const HONEST: &str = "203.0.113.88";
    mesh.standing
        .lock()
        .expect("standing")
        .note_good_block_from(HONEST, Moment::now());
    let (honest_near, honest_far) = open_line(&mesh);
    let asked = requests_on(honest_far);
    handle_block_announcement(&mesh, &honest_near, HONEST, &body);

    let fetch = mesh.relay.followed(&wanted.hash);
    let waiting = fetch.as_ref().map_or(0, |fetch| fetch.waiting.len());
    let first = fetch
        .as_ref()
        .and_then(|fetch| fetch.waiting.first())
        .map(|(from, _)| from.clone())
        .unwrap_or_default();
    assert!(
        waiting <= BLOCK_ANNOUNCERS_KEPT,
        "{waiting} nodes wait to be asked; want at most {BLOCK_ANNOUNCERS_KEPT}"
    );
    assert_eq!(
        first, HONEST,
        "the next to be asked is {first:?}; want the address with a good record"
    );
    let (got, _) = how_many_asked(&asked, BLOCK_FETCH_PATIENCE + Duration::from_secs(1));
    assert!(
        got != 0,
        "the address with a good record was not asked when the first one's time ran out"
    );
}

/// Only a request that is answered keeps a call open. A far end could hold a
/// call for over a minute by asking for blocks that do not exist (finding
/// 10).
///
/// Go: `TestARequestThatIsNotAnsweredEndsTheCall`. The chain is the first
/// block and one made-up one.
#[test]
fn a_request_that_is_not_answered_ends_the_call() {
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
    let _ = read_block_from(&far, Duration::from_secs(2));

    let request = announcement_text(999, &number_hash(1310));
    write_frame(&far, &format!("BLOCK_REQUEST:{request}"));
    assert!(
        done.recv_timeout(Duration::from_secs(2)).is_ok(),
        "the call stayed open after a request for a block this node does not have; want it ended at once"
    );
}

/// A miner that has delivered a block to this node is not put out of the
/// places to be asked by addresses that have not, and is asked before them.
/// A block that need not stand on this node's newest block costs nothing to
/// send, and eight of them from eight addresses put the miner out (finding
/// 3).
///
/// Go: `TestAMinerWithAGoodRecordKeepsItsPlaceToBeAsked`. A good record is
/// kept in a `Standing`, which is what the node keeps it in.
#[test]
fn a_miner_with_a_good_record_keeps_its_place_to_be_asked() {
    // The chain is the first block alone, so none of the blocks is held.
    let node = TestNode::with_chain(1);
    const MINER: &str = "203.0.113.200";
    const NEWCOMER: &str = "203.0.113.201";
    let mut standing = Standing::new(|_| false);
    standing.note_good_block_from(MINER, Moment::now());
    let not_held = |i: i64| Block {
        height: 900_000 + i,
        hash: number_hash(1303 + i),
        ..Block::default()
    };
    let mut lines: Vec<Arc<Line>> = Vec::new();

    let mut sends = |asks: &Asks, standing: &Standing, address: &str, i: i64| {
        let (near, far) = connected_pair();
        read_and_never_answer(far);
        let line = Line::open(near, &crate::common::key());
        asks.note_connection_answers_questions(line.id());
        let block = not_held(i);
        asks.note_block_sender(
            &line,
            address,
            false,
            || {
                node.block_at(block.height)
                    .map(|held| held.hash)
                    .unwrap_or_default()
                    == block.hash
            },
            |address| standing.has_good_record(address, Moment::now()),
        );
        lines.push(line);
    };

    let asks = Asks::new();
    sends(&asks, &standing, MINER, 0);
    for i in 1..=WIRE_SOURCES_KEPT as i64 + 2 {
        sends(&asks, &standing, &format!("198.51.100.{}", 150 + i), i);
    }
    let names = asks.wire_sources(|address| standing.has_good_record(address, Moment::now()));
    assert_eq!(
        names.len(),
        WIRE_SOURCES_KEPT,
        "{} sources are kept; want {WIRE_SOURCES_KEPT}",
        names.len()
    );
    assert_eq!(
        names[0],
        wire_source_name(MINER),
        "the first to be asked is {}; want the miner with a good record, {}",
        names[0],
        wire_source_name(MINER)
    );
    // With every place held by an address with a good record, a newcomer
    // without one is not kept.
    let asks = Asks::new();
    let holders: Vec<String> = (0..WIRE_SOURCES_KEPT)
        .map(|i| format!("198.51.100.{}", 170 + i))
        .collect();
    for (i, address) in holders.iter().enumerate() {
        standing.note_good_block_from(address, Moment::now());
        sends(&asks, &standing, address, 20 + i as i64);
    }
    sends(&asks, &standing, NEWCOMER, 40);
    for name in asks.wire_sources(|address| standing.has_good_record(address, Moment::now())) {
        assert!(
            name != wire_source_name(NEWCOMER),
            "a newcomer without a good record took the place of an address with one"
        );
    }
}

/// The count of large messages that found no room starts again at every
/// message that came whole. It ran over the whole life of a connection, and
/// the eighth closed it, however many good messages lay between (finding 6).
///
/// Go: `TestAConnectionIsNotClosedForLargeMessagesWithoutRoomWhenGoodOnesLieBetween`.
/// Through `serve_inbound`. The newcomers' half of the room is taken as
/// `fillTheNewcomersHalf` takes it: whole shares for addresses without a
/// good record, each of the largest message there is.
#[test]
fn a_connection_is_not_closed_for_large_messages_without_room_when_good_ones_lie_between() {
    let mesh = mesh_of(TestNode::with_chain(1), &[]);
    for i in 0..NEWCOMERS_ROOM_BYTES / STRANGER_SHARE_BYTES {
        assert!(
            mesh.strangers_room.take_for(
                &format!("198.51.100.{}", 80 + i),
                true,
                STRANGER_SHARE_BYTES
            ),
            "set-up: address {i} could not take its share of the room"
        );
    }
    let far = connect_to(&mesh);
    let large = format!("PEER_LIST:{}", "a".repeat(20 << 10));
    for _ in 0..FRAMES_WITHOUT_ROOM_AT_MOST + 2 {
        write_frame(&far.far, &format!("{PING_TEXT}{PING_PRIVATE_MARK}"));
        write_frame(&far.far, &large);
    }
    assert!(
        !read_until_it_ends(&far.far, Duration::from_secs(2)),
        "the connection was closed after {} large messages without room, each with a good message before it",
        FRAMES_WITHOUT_ROOM_AT_MOST + 2
    );
}
