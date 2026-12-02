//! Translated from `round6_fixes_test.go`, the tests that go through the
//! relay: what was changed after the sixth review, beside the reviewer's
//! own tests.

use std::time::{Duration, Instant};

use cvn_net::chain::Chain;
use cvn_net::relay::{BLOCK_FETCHES_PER_ADDRESS, FRESH_CALL_FEATURE_WAIT};
use cvn_net::talk::Announcement;

use crate::common::{
    TestNode, announcement_text, handle_block_announcement, how_many_asked, listen_as_a_node,
    made_up_chain, mesh_of, number_hash, open_line, read_relay_frame, requests_on, test_hash,
    write_frame,
};

/// A node called up afresh that understands announcements is sent the short
/// form of a large block and the block itself only when it asks. One that says
/// nothing back, as a node of an older version does, is sent the whole block.
///
/// Go: `TestALargeBlockOnAFreshCallIsAnnouncedToANodeThatUnderstands`.
#[test]
fn a_large_block_on_a_fresh_call_is_announced_to_a_node_that_understands() {
    let mesh = mesh_of(TestNode::with_chain(1), &[]);
    let announced = announcement_text(9, &test_hash("a"));
    const WHOLE: &str = "BLOCK_BROADCAST:the whole block";
    let announcement = format!("BLOCK_ANNOUNCE:{announced}");
    mesh.relay.remember_block_passed_on(&test_hash("a"), WHOLE);
    let call = |address: String, payload: &'static str, announcement: String| {
        let mesh = mesh.clone();
        std::thread::spawn(move || mesh.call_and_send(&address, payload, &announcement));
    };

    // A node of this version.
    let (current, calls) = listen_as_a_node();
    call(current, WHOLE, announcement.clone());
    let conn = calls.recv_timeout(Duration::from_secs(5)).expect("a call");
    let got = read_relay_frame(&conn, Duration::from_secs(3));
    assert_eq!(
        got.as_deref(),
        Some("RELAY_FEATURES:announce"),
        "the call began with {got:?}"
    );
    write_frame(&conn, "RELAY_FEATURES:announce");
    let got = read_relay_frame(&conn, Duration::from_secs(3));
    assert_eq!(
        got.as_deref(),
        Some(announcement.as_str()),
        "a node that understands announcements was sent {got:?}"
    );
    write_frame(&conn, &format!("BLOCK_REQUEST:{announced}"));
    let got = read_relay_frame(&conn, Duration::from_secs(3));
    assert_eq!(
        got.as_deref(),
        Some(WHOLE),
        "the block that was asked for came as {got:?}"
    );

    // A node of an older version: it reads, and says nothing back.
    let (older, calls) = listen_as_a_node();
    let began = Instant::now();
    call(older, WHOLE, announcement.clone());
    let quiet = calls.recv_timeout(Duration::from_secs(5)).expect("a call");
    let got = read_relay_frame(&quiet, Duration::from_secs(3));
    assert_eq!(
        got.as_deref(),
        Some("RELAY_FEATURES:announce"),
        "the call began with {got:?}"
    );
    let got = read_relay_frame(&quiet, FRESH_CALL_FEATURE_WAIT + Duration::from_secs(3));
    assert_eq!(
        got.as_deref(),
        Some(WHOLE),
        "a node that does not understand announcements was sent {got:?}"
    );
    let waited = began.elapsed();
    assert!(
        waited >= FRESH_CALL_FEATURE_WAIT - Duration::from_millis(100),
        "the whole block was sent after only {waited:?}"
    );

    // A transfer, or a block of ordinary size, is simply sent.
    let (plain, calls) = listen_as_a_node();
    call(plain, "TX_BROADCAST:a transfer", String::new());
    let third = calls.recv_timeout(Duration::from_secs(5)).expect("a call");
    let got = read_relay_frame(&third, Duration::from_secs(3));
    assert_eq!(
        got.as_deref(),
        Some("TX_BROADCAST:a transfer"),
        "a transfer on a fresh call came as {got:?}"
    );
}

/// One address cannot fill the table of blocks being fetched by announcing
/// blocks that do not exist, and what it does announce does not stop another
/// address being listened to.
///
/// Go: `TestOneAddressCannotFillTheTableOfAnnouncedBlocks`.
#[test]
fn one_address_cannot_fill_the_table_of_announced_blocks() {
    // This node holds no blocks: its chain is the first block alone.
    let mesh = mesh_of(TestNode::with_chain(1), &[]);
    let (near, far) = open_line(&mesh);
    let asked = requests_on(far);
    for i in 0..500 {
        let body = announcement_text(5, &number_hash(i + 1));
        handle_block_announcement(&mesh, &near, "10.0.0.66", &body);
    }
    let (got, _) = how_many_asked(&asked, Duration::from_millis(300));
    assert_eq!(
        got, BLOCK_FETCHES_PER_ADDRESS,
        "one address announced 500 blocks that do not exist and was asked for {got} of them; the limit is {BLOCK_FETCHES_PER_ADDRESS}"
    );
    let held = mesh.relay.fetches();
    assert_eq!(
        held, BLOCK_FETCHES_PER_ADDRESS,
        "the table holds {held} entries for that address"
    );

    let (honest_near, honest_far) = open_line(&mesh);
    let body = announcement_text(5, &test_hash("b"));
    handle_block_announcement(&mesh, &honest_near, "10.0.0.7", &body);
    let got = read_relay_frame(&honest_far, Duration::from_secs(2));
    assert_eq!(
        got.as_deref(),
        Some(format!("BLOCK_REQUEST:{body}").as_str()),
        "another address announced a block and was not asked for it: {got:?}"
    );
}

/// A rival of the newest block is dealt with at once. It used to be kept
/// waiting, for up to four seconds, when its parent had been fetched after an
/// announcement a moment before.
///
/// Go: `TestARivalOfTheNewestBlockIsNotKeptWaiting`. In part. What the Go
/// `placeAfterItsParent` decides in one piece is two things here: the table
/// (`Relay::keep_until_parent`) decides whether a block is kept, and the
/// caller says whether the parent is held (`parent_is_held`). The caller is
/// the placing of a block, which is not ported, so the rule that the parent
/// is held when it is the newest block, or when the chain is as high as the
/// block, is written out in this test as Go has it, and what is checked is
/// that the table does not keep a block whose parent is held. The rule
/// itself is not checked against anything in the Rust code. Added: that the
/// same block is kept when the parent is not held, so that the answer above
/// is the rule's and not the table's.
#[test]
fn a_rival_of_the_newest_block_is_not_kept_waiting() {
    let node = TestNode::with_chain(4);
    let mesh = mesh_of(node, &[]);
    let tip = made_up_chain(4).pop().expect("the newest block");
    let (line, _far) = open_line(&mesh);

    // The parent of the newest block was fetched a moment ago.
    let now = Instant::now();
    mesh.relay.follow_announced_block(
        &line,
        "10.0.0.1",
        &Announcement {
            height: tip.height - 1,
            hash: tip.prev_hash.clone(),
        },
        false,
        now,
    );
    assert!(
        mesh.relay.followed(&tip.prev_hash).is_some(),
        "set-up: the parent is not noted as asked for"
    );

    let rival = cvn_core::wire::Block {
        version: 1,
        height: tip.height,
        prev_hash: tip.prev_hash.clone(),
        hash: test_hash("d"),
        ..cvn_core::wire::Block::default()
    };
    // Go: `parentIsHeld`.
    let parent_is_held = || {
        let (height, newest) = mesh.node.tip();
        newest == rival.prev_hash || height >= rival.height
    };
    let kept = mesh
        .relay
        .keep_until_parent(&rival.prev_hash, parent_is_held, now);
    assert!(
        kept.is_none(),
        "a rival of the newest block was kept waiting for a parent this node already holds"
    );
    // Added: were the parent not held, the table would keep the block.
    let kept = mesh
        .relay
        .keep_until_parent(&rival.prev_hash, || false, now);
    assert!(
        kept.is_some(),
        "set-up: a block whose parent is not held was not kept"
    );
    mesh.relay.done_keeping(&rival.prev_hash);
}
