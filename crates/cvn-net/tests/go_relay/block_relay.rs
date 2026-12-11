//! Translated from `block_relay_test.go`.

use std::time::{Duration, Instant};

use cvn_core::amount::Amount;
use cvn_core::network::Network;
use cvn_core::transfer::check_transfer_standalone;
use cvn_core::wallet::{SpendableCoin, build_signed_transfer};
use cvn_net::relay::{BLOCK_FETCH_PATIENCE, RECENT_BLOCKS_KEPT, Relay};

use crate::common::{
    TestNode, announcement_text, connect_to, cvn, generate_key_pair, handle_block_announcement,
    handle_block_request, mesh_of, open_line, read_relay_frame, test_address, test_hash,
    write_frame,
};

/// Go: `TestABlockIsPassedOnOnce`.
#[test]
fn a_block_is_passed_on_once() {
    let relay = Relay::new();
    assert!(
        relay.remember_block_passed_on(&test_hash("a"), "the block"),
        "the first time a block is passed on was refused"
    );
    assert!(
        !relay.remember_block_passed_on(&test_hash("a"), "the block"),
        "the same block was passed on a second time"
    );
    // Only the most recent are kept ready.
    for i in 0..RECENT_BLOCKS_KEPT {
        let hash = format!("{}{i:04}", &test_hash("b")[..60]);
        relay.remember_block_passed_on(&hash, "another");
    }
    assert!(
        relay.recent_block_payload(&test_hash("a")).is_none(),
        "an old block is still kept ready after many newer ones"
    );
}

/// A large block is announced to a node that understands announcements, and
/// sent whole to one that does not. Neither is sent it twice.
///
/// Go: `TestLargeBlocksAreAnnouncedOnlyToNodesThatUnderstand`. Go's
/// `sendOverOpenConnections` works out who is reached and sends; here the
/// table says who is reached (`over_open_connections`) and `send_to_network`
/// sends, so the test asks both.
#[test]
fn large_blocks_are_announced_only_to_nodes_that_understand() {
    let mesh = mesh_of(TestNode::with_chain(1), &[]);
    let (new_near, new_far) = open_line(&mesh);
    let (old_near, old_far) = open_line(&mesh);
    let (twice_near, twice_far) = open_line(&mesh);

    mesh.relay.register_subscriber(&new_near, "10.0.0.1");
    mesh.relay.note_connection_announces(new_near.id());
    mesh.relay.register_subscriber(&old_near, "10.0.0.2");
    // A second connection with the node at 10.0.0.2, this one opened by us.
    mesh.relay.register_uplink(&twice_near, "10.0.0.2");
    // The node there gave the same name on both, so they are known to be
    // two connections with one node.
    mesh.relay.note_identity(old_near.id(), b"the-node-at-2");
    mesh.relay.note_identity(twice_near.id(), b"the-node-at-2");

    let payload = "BLOCK_BROADCAST:the whole block";
    let announcement = "BLOCK_ANNOUNCE:the short form";
    let (reached, _) = mesh
        .relay
        .over_open_connections(payload, announcement, |host| mesh.is_refused(host));
    assert!(
        reached.len() == 2 && reached.contains("10.0.0.1") && reached.contains("10.0.0.2"),
        "addresses reached: {reached:?}"
    );
    mesh.send_to_network(payload, announcement);
    let got = read_relay_frame(&new_far, Duration::from_secs(2));
    assert_eq!(
        got.as_deref(),
        Some("BLOCK_ANNOUNCE:the short form"),
        "the node that understands announcements was sent {got:?}"
    );
    let got_old = read_relay_frame(&old_far, Duration::from_millis(500));
    let got_twice = read_relay_frame(&twice_far, Duration::from_millis(500));
    assert_ne!(
        got_old.is_some(),
        got_twice.is_some(),
        "the node with two connections should be sent the block on exactly one: {got_old:?}, {got_twice:?}"
    );
    let got = format!(
        "{}{}",
        got_old.unwrap_or_default(),
        got_twice.unwrap_or_default()
    );
    assert_eq!(
        got, "BLOCK_BROADCAST:the whole block",
        "the node that does not understand announcements was sent {got:?}"
    );

    // A transfer, and a block of ordinary size, have no short form: everyone
    // is sent the thing itself.
    mesh.send_to_network("TX_BROADCAST:a transfer", "");
    let got = read_relay_frame(&new_far, Duration::from_secs(2)).unwrap_or_default();
    assert_eq!(
        got, "TX_BROADCAST:a transfer",
        "a transfer reached the announcing node as {got:?}"
    );
    // A closed connection is forgotten.
    mesh.relay.forget_connection(twice_near.id());
    mesh.relay.unregister_subscriber(old_near.id());
    let (reached, _) = mesh
        .relay
        .over_open_connections("x", "", |host| mesh.is_refused(host));
    assert_eq!(
        reached.len(),
        1,
        "after two connections closed, addresses reached: {reached:?}"
    );
}

/// Go: `TestAnAnnouncedBlockIsAskedForAndHandedOver`. A node that holds no
/// blocks is a chain of one block.
#[test]
fn an_announced_block_is_asked_for_and_handed_over() {
    let mesh = mesh_of(TestNode::with_chain(1), &[]);
    let (near, far) = open_line(&mesh);
    let announcement = announcement_text(7, &test_hash("c"));

    // Not held: asked for, by its height and identifier.
    handle_block_announcement(&mesh, &near, "10.0.0.1", &announcement);
    let got = read_relay_frame(&far, Duration::from_secs(2));
    assert_eq!(
        got.as_deref(),
        Some(format!("BLOCK_REQUEST:{announcement}").as_str()),
        "an announced block that is not held should be asked for; sent {got:?}"
    );
    // Announced again straight away by someone else: not asked for twice at
    // once, but asked for from them if it has still not come after a moment.
    let (second, second_far) = open_line(&mesh);
    let began = Instant::now();
    handle_block_announcement(&mesh, &second, "10.0.0.2", &announcement);
    assert!(
        read_relay_frame(&second_far, Duration::from_millis(300)).is_none(),
        "the same block was asked for from two nodes at once"
    );
    let got = read_relay_frame(&second_far, BLOCK_FETCH_PATIENCE + Duration::from_secs(2));
    assert_eq!(
        got.as_deref(),
        Some(format!("BLOCK_REQUEST:{announcement}").as_str()),
        "a block that did not come should be asked for from the next node that announced it; sent {got:?}"
    );
    let waited = began.elapsed();
    assert!(
        waited >= BLOCK_FETCH_PATIENCE - Duration::from_millis(200),
        "the second node was asked after only {waited:?}"
    );

    // The other side of it: a node hands over a block it passed on lately,
    // and says nothing about one it does not have ready.
    mesh.relay
        .remember_block_passed_on(&test_hash("c"), "BLOCK_BROADCAST:block seven");
    handle_block_request(&mesh, &near, &announcement);
    let got = read_relay_frame(&far, Duration::from_secs(2));
    assert_eq!(
        got.as_deref(),
        Some("BLOCK_BROADCAST:block seven"),
        "a request for a recent block was answered with {got:?}"
    );
    let unknown = announcement_text(8, &test_hash("d"));
    handle_block_request(&mesh, &near, &unknown);
    let got = read_relay_frame(&far, Duration::from_millis(300));
    assert!(
        got.is_none(),
        "a request for a block not kept ready was answered with {got:?}"
    );
    // Once held, an announcement of it is not answered at all.
    handle_block_announcement(&mesh, &near, "10.0.0.1", &announcement);
    let got = read_relay_frame(&far, Duration::from_millis(300));
    assert!(
        got.is_none(),
        "a block already held was asked for again: {got:?}"
    );
    // Nonsense is let pass.
    let junk = [
        String::new(),
        "{}".to_string(),
        r#"{"height":3,"hash":"short"}"#.to_string(),
        format!(r#"{{"height":-1,"hash":"{}"}}"#, test_hash("e")),
        "not json".to_string(),
    ];
    for junk in &junk {
        handle_block_announcement(&mesh, &near, "10.0.0.1", junk);
        handle_block_request(&mesh, &near, junk);
    }
    let got = read_relay_frame(&far, Duration::from_millis(300));
    assert!(
        got.is_none(),
        "a malformed announcement or request was answered: {got:?}"
    );
}

/// A node that has just been sent a burst of transfers still hears about the
/// next block. Transfers and blocks used to share one allowance per address,
/// and a burst of transfers used it up.
///
/// Go: `TestABurstOfTransfersDoesNotCrowdOutABlock`. This one goes through
/// `Mesh::serve_inbound` itself, as the Go test goes through
/// `serveInboundConnection`.
#[test]
fn a_burst_of_transfers_does_not_crowd_out_a_block() {
    let mesh = mesh_of(TestNode::with_chain(1), &[]);
    let served = connect_to(&mesh);

    // Far more transfers than one address is allowed in a burst. Each is
    // sound in itself and spends a coin this node does not hold, which any
    // honest node may send and which is held against nobody. (This test used
    // to send transfers that were not transfers at all. Those now cost their
    // sender points, and five of them get it refused: see
    // peer_standing_test.go.)
    let network = Network::devnet_as_go();
    let key = generate_key_pair();
    let transfer = build_signed_transfer(
        &network,
        &key.private_key,
        &key.public_key,
        &test_address("someone"),
        cvn("10"),
        cvn("0.5"),
        &[SpendableCoin {
            tx_id: "TX_A".to_string(),
            index: 0,
            amount: Amount::from_units(cvn("50")),
            ..SpendableCoin::default()
        }],
        1_796_000_000,
    )
    .expect("the wallet builds a transfer");
    if let Err(error) = check_transfer_standalone(&network, &transfer) {
        panic!("set-up: the transfer is not sound in itself: {error}");
    }
    let encoded = transfer.to_json();
    for _ in 0..300 {
        write_frame(&served.far, &format!("TX_BROADCAST:{encoded}"));
    }
    write_frame(&served.far, "RELAY_FEATURES:announce");
    let got = read_relay_frame(&served.far, Duration::from_secs(3));
    assert_eq!(
        got.as_deref(),
        Some("RELAY_FEATURES:announce"),
        "after a burst of transfers the node no longer answered: {got:?}"
    );
    let announcement = announcement_text(9, &test_hash("f"));
    write_frame(&served.far, &format!("BLOCK_ANNOUNCE:{announcement}"));
    let got = read_relay_frame(&served.far, Duration::from_secs(3));
    assert_eq!(
        got.as_deref(),
        Some(format!("BLOCK_REQUEST:{announcement}").as_str()),
        "after a burst of transfers a block announcement went unheard: {got:?}"
    );
    // Saying it again brings no second answer.
    write_frame(&served.far, "RELAY_FEATURES:announce");
    let got = read_relay_frame(&served.far, Duration::from_millis(300));
    assert!(
        got.is_none(),
        "the features line was answered a second time: {got:?}"
    );
}

/// Once a copy of an announced block has come in, nobody else is asked for
/// it, however long checking and storing it takes. A far-away node used to
/// ask every node that had announced the block, one after another, while the
/// first copy was still being dealt with, and was sent the block six times.
///
/// Go: `TestNobodyElseIsAskedOnceACopyHasArrived`. Real time is right here:
/// the test waits for the pause a node makes before it asks the next one.
#[test]
fn nobody_else_is_asked_once_a_copy_has_arrived() {
    let mesh = mesh_of(TestNode::with_chain(1), &[]);
    let (first_near, first_far) = open_line(&mesh);
    let (second_near, second_far) = open_line(&mesh);
    let announcement = announcement_text(7, &test_hash("c"));

    assert!(
        mesh.relay
            .note_announced_block_arrived(&test_hash("c"), Instant::now())
            .is_none(),
        "a block nobody announced was taken as one that was asked for"
    );
    handle_block_announcement(&mesh, &first_near, "10.0.0.1", &announcement);
    let got = read_relay_frame(&first_far, Duration::from_secs(2));
    assert_eq!(
        got.as_deref(),
        Some(format!("BLOCK_REQUEST:{announcement}").as_str()),
        "the first node to announce was sent {got:?}"
    );
    handle_block_announcement(&mesh, &second_near, "10.0.0.2", &announcement);

    // The copy from the first node comes in. It is not stored yet.
    std::thread::sleep(Duration::from_millis(200));
    let since_asked = mesh
        .relay
        .note_announced_block_arrived(&test_hash("c"), Instant::now());
    assert!(
        since_asked.is_some_and(
            |since| since >= Duration::from_millis(150) && since <= Duration::from_secs(2)
        ),
        "the arrival of a block that was asked for was noted as asked={}, {since_asked:?} after",
        since_asked.is_some()
    );
    assert!(
        mesh.relay
            .note_announced_block_arrived(&test_hash("c"), Instant::now())
            .is_none(),
        "a second copy was counted as the arrival of a block asked for"
    );
    let got = read_relay_frame(&second_far, BLOCK_FETCH_PATIENCE + Duration::from_secs(1));
    assert!(
        got.is_none(),
        "with a copy already here, a second node was still asked: {got:?}"
    );
    // A node that announces it later still is not asked either.
    let (third_near, third_far) = open_line(&mesh);
    handle_block_announcement(&mesh, &third_near, "10.0.0.3", &announcement);
    let got = read_relay_frame(&third_far, Duration::from_millis(500));
    assert!(
        got.is_none(),
        "with a copy already here, a later announcer was asked: {got:?}"
    );
}

/// Not from the Go program, which has no such step (number 90 in
/// `PARITY.md`). When the copy that came could be neither placed nor kept,
/// the node that announced the block second is asked for it after all: it
/// will not announce the block again, so it would otherwise never be asked.
/// Both orders are tried: the copy proves no good while the wait to ask the
/// next one is still on, and after that wait has ended.
#[test]
fn the_next_to_announce_is_asked_when_the_copy_that_came_proves_no_good() {
    for checked_for in [
        Duration::from_millis(300),
        BLOCK_FETCH_PATIENCE + Duration::from_secs(1),
    ] {
        let mesh = mesh_of(TestNode::with_chain(1), &[]);
        let (first_near, first_far) = open_line(&mesh);
        let (second_near, second_far) = open_line(&mesh);
        let hash = test_hash("d");
        let announcement = announcement_text(7, &hash);
        let request = format!("BLOCK_REQUEST:{announcement}");

        handle_block_announcement(&mesh, &first_near, "10.0.0.1", &announcement);
        let got = read_relay_frame(&first_far, Duration::from_secs(2));
        assert_eq!(got.as_deref(), Some(request.as_str()));
        handle_block_announcement(&mesh, &second_near, "10.0.0.2", &announcement);

        // A copy comes, and is checked for a while.
        assert!(
            mesh.relay
                .note_announced_block_arrived(&hash, Instant::now())
                .is_some()
        );
        let got = read_relay_frame(&second_far, checked_for);
        assert!(
            got.is_none(),
            "with a copy being checked, a second node was asked: {got:?}"
        );

        // It is no good.
        mesh.forget_announced_block_arrived(&cvn_net::talk::Announcement {
            height: 7,
            hash: hash.clone(),
        });
        let got = read_relay_frame(&second_far, BLOCK_FETCH_PATIENCE + Duration::from_secs(2));
        assert_eq!(
            got.as_deref(),
            Some(request.as_str()),
            "after a copy checked for {checked_for:?} proved no good, the second node was sent {got:?}"
        );
        let got = read_relay_frame(&second_far, Duration::from_millis(300));
        assert!(got.is_none(), "it was asked a second time: {got:?}");
    }
}
