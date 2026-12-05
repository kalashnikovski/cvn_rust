//! Translated from `round12_fixes_test.go`, the tests that go through the
//! rules of private and public nodes and the connections a node keeps open.
//!
//! WHAT THE OUTSIDE REVIEW OF ROUND 12 FOUND, AND WHAT WAS DONE ABOUT IT

use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use cvn_net::hosts::listed_peer_address;
use cvn_net::known::gossip_address;
use cvn_net::mesh::{MAX_PEER_MAP_CAPACITY, text_list};
use cvn_net::moment::{Moment, SECOND};
use cvn_net::private::{PEER_CALL_BACKS_AT_ONCE, PRIVATE_FALLBACK_AFTER};
use cvn_net::talk::LIST_PRIVATE_MARK;
use cvn_net::uplink::UPLINK_PING_EVERY;
use cvn_net::wire::read_frame;

use crate::common::{
    a_mesh, a_privacy, call_instead, discard, net_with, wait_for_calls_back, write_frame,
};

/// An entry of another node's list is taken only at the network's own port,
/// and written one way. A list from a stranger could name any port of any
/// machine, and the same node in four spellings, and each of those counted as
/// another node on the lists (outside review, round 12, finding 6). A name in
/// place of a number is taken only when it is a seed's.
///
/// Go: `TestAnEntryOfAnotherNodesListIsTakenOnlyAtTheNetworksPortAndWrittenOneWay`.
/// In full. (`go_standing` holds the half about the entries of a list. The
/// whole test is here, because the half about whom a node trusts is the
/// private node's.) Go sets `Params.SeedHosts` and `operatorSyncSources`; the
/// nodes the owner named are given to `set_owner_named`.
#[test]
fn an_entry_of_another_nodes_list_is_taken_only_at_the_networks_port_and_written_one_way() {
    let long_seed = format!("{}.example", "s".repeat(260));
    let net = net_with(&["203.0.113.5", "seed-two.example", long_seed.as_str()]);
    let privacy = a_privacy(&net, &[], false);
    let p = net.gossip_port.to_string();
    let sync = net.sync_port.to_string();
    let is_seed_host = |host: &str| net.seed_hosts.iter().any(|seed| seed == host);
    let listed = |text: &str| listed_peer_address(text, net.gossip_port, false, is_seed_host);

    for (text, want) in [
        (format!("198.51.100.7:{p}"), format!("198.51.100.7:{p}")),
        (format!(" 198.51.100.7:{p}\r"), format!("198.51.100.7:{p}")),
        (
            format!("[::ffff:198.51.100.7]:{p}"),
            format!("198.51.100.7:{p}"),
        ),
        (
            format!("[0:0:0:0:0:ffff:198.51.100.7]:{p}"),
            format!("198.51.100.7:{p}"),
        ),
        (format!("[2001:db8::1]:{p}"), format!("[2001:db8::1]:{p}")),
        (
            format!("[2001:0db8:0:0:0:0:0:1]:{p}"),
            format!("[2001:db8::1]:{p}"),
        ),
        (
            format!("seed-two.example:{p}"),
            format!("seed-two.example:{p}"),
        ),
    ] {
        let (got, taken) = listed(&text);
        assert!(
            taken && got == want,
            "the entry {text:?}: taken {taken} as {got:?}; want it taken as {want:?}"
        );
    }
    for text in [
        "198.51.100.7:22".to_string(),
        format!("198.51.100.7:{sync}"),
        format!("some-name.example:{p}"),
        format!("0.0.0.0:{p}"),
        format!("[::]:{p}"),
        format!("224.0.0.1:{p}"),
        format!("[fe80::1%eth0]:{p}"),
        "198.51.100.7".to_string(),
        String::new(),
        "do-not-list".to_string(),
        format!("{long_seed}:{p}"),
    ] {
        let (got, taken) = listed(&text);
        let shown: String = text.chars().take(40).collect();
        let got_shown: String = got.chars().take(40).collect();
        assert!(
            !taken,
            "the entry {shown:?} was taken as {got_shown:?}; want it refused"
        );
    }

    // A seed is trusted at the network's two ports and not at any other.
    for address in [
        format!("203.0.113.5:{p}"),
        format!("203.0.113.5:{sync}"),
        format!("http://203.0.113.5:{sync}"),
    ] {
        assert!(
            privacy.is_trusted_address(&address),
            "{address}, a seed's, is not trusted"
        );
    }
    assert!(
        !privacy.is_trusted_address("203.0.113.5:22"),
        "a seed's machine at port 22 is trusted as the seed"
    );
    // A node the owner named is trusted as written, and at the network's ports.
    let mut named: Vec<String> = net
        .seed_hosts
        .iter()
        .map(|host| gossip_address(host, net.gossip_port))
        .collect();
    named.push("198.51.100.20:9999".to_string());
    privacy.set_owner_named(named);
    assert!(
        privacy.is_trusted_address("198.51.100.20:9999")
            && privacy.is_trusted_address(&format!("198.51.100.20:{p}")),
        "a node the owner named is not trusted as written, or at the network's port"
    );
    assert!(
        !privacy.is_trusted_address("198.51.100.20:22"),
        "a named node's machine at port 22 is trusted as the node"
    );
}

/// A private node closes a connection to a node that is not a seed once the
/// seeds answer again. It opened that connection while the seeds were quiet,
/// and it used to stay open for good, so that the node at the other end went
/// on seeing this node's address and every block it found (outside review,
/// round 12).
///
/// Go: `TestAPrivateNodeClosesAConnectionToAnotherNodeOnceTheSeedsAnswerAgain`.
/// In full. The wait is the node's own, a hello every fifteen seconds, in real
/// time.
#[test]
fn a_private_node_closes_a_connection_to_another_node_once_the_seeds_answer_again() {
    let mesh = a_mesh(&["203.0.113.5"], &[], true, 1);
    let neighbours = &mesh.node.neighbours;
    neighbours
        .privacy
        .count_seed_silence_from(Moment::now().plus(-PRIVATE_FALLBACK_AFTER - SECOND));
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let (accepted, comes_to) = channel();
    let address = listener.local_addr().expect("its address").to_string();
    std::thread::spawn(move || {
        let Ok((conn, _)) = listener.accept() else {
            return;
        };
        let reading = conn.try_clone().expect("a second handle");
        let _ = accepted.send(conn);
        discard(reading);
    });
    assert!(
        neighbours.may_call(&address),
        "set-up: with the seeds quiet a private node may not call another node"
    );
    let (returned, has_returned) = channel();
    {
        let (mesh, address) = (mesh.clone(), address.clone());
        std::thread::spawn(move || {
            mesh.run_uplink(&address, "a-private-node");
            let _ = returned.send(());
        });
    }
    let conn = comes_to
        .recv_timeout(Duration::from_secs(5))
        .expect("set-up: the private node did not open a connection");
    assert!(
        has_returned.recv_timeout(Duration::from_secs(1)).is_err(),
        "the connection was closed while the seeds were still quiet"
    );

    neighbours.note_answer_from(&gossip_address("203.0.113.5", mesh.net.gossip_port));
    assert!(
        has_returned
            .recv_timeout(UPLINK_PING_EVERY + Duration::from_secs(5))
            .is_ok(),
        "a seed answered again and the connection to another node was still open a ping interval later"
    );
    drop(conn);
}

/// What a node says of itself on the screen. A public node that serves the
/// network, a seed or a pool, is not told how to hide. A public miner is. A
/// private node says it connects to the seeds and to the nodes its owner
/// named, and how to become public.
///
/// Go: `TestWhatANodeSaysOfItselfIsRightForPublicPrivateAndServing`. In full.
#[test]
fn what_a_node_says_of_itself_is_right_for_public_private_and_serving() {
    let net = net_with(&["203.0.113.5"]);
    let privacy = a_privacy(&net, &[], false);

    privacy.set_serves(true);
    let line = privacy.privacy_line();
    assert!(
        line.contains("public") && !line.contains("--private"),
        "a public node that serves the network says of itself: {line}"
    );
    privacy.set_serves(false);
    let line = privacy.privacy_line();
    assert!(
        line.contains("public") && line.contains("--private"),
        "a public node that does not serve the network says of itself: {line}"
    );
    privacy.set_private(true, Moment::now());
    let line = privacy.privacy_line();
    assert!(
        line.contains("private")
            && line.contains("--public")
            && line.contains("connects only to the seeds and to any node its owner named"),
        "a private node says of itself: {line}"
    );
}

/// A node that answers a call with a list that begins with the private mark is
/// not noted as one that answered, on a connection this node opened as on one
/// it called. What was noted of it before is forgotten.
///
/// Go: `TestAnUplinkHonoursAListThatBeginsWithThePrivateMark`. In full.
#[test]
fn an_uplink_honours_a_list_that_begins_with_the_private_mark() {
    let mesh = a_mesh(&[], &[], false, 1);
    let neighbours = &mesh.node.neighbours;
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    let served = std::thread::spawn(move || {
        let Ok((conn, _)) = listener.accept() else {
            return;
        };
        // The subscription, the features and the hello.
        let mut reader = &conn;
        for _ in 0..3 {
            if read_frame(&mut reader).is_err() {
                return;
            }
        }
        let list = text_list(&[
            LIST_PRIVATE_MARK.to_string(),
            gossip_address("203.0.113.5", 28080),
        ]);
        write_frame(&conn, &format!("PEER_LIST:{list}"));
        std::thread::sleep(Duration::from_millis(150));
    });
    neighbours.note_peer_answered(&address, &[]); // as if it had been public before
    assert!(
        neighbours
            .privacy
            .peer_has_answered(&address, Moment::now()),
        "set-up: the node is not noted as one that answered"
    );

    mesh.run_uplink(&address, "a-node");
    served.join().expect("the far end");
    assert!(
        !neighbours
            .privacy
            .peer_has_answered(&address, Moment::now()),
        "a node whose list began with the private mark is still noted as one that answered a call"
    );
}

/// At most eight calls back are under way at once, and a node never calls
/// itself back.
///
/// Go: `TestAtMostEightCallsBackAreUnderWayAtOnceAndNeverToThisNodeItself`. In
/// full. The address that is this node's own is noted in the networking's list
/// of its own addresses, as Go notes it in `ownHosts`.
#[test]
fn at_most_eight_calls_back_are_under_way_at_once_and_never_to_this_node_itself() {
    let mesh = a_mesh(&["203.0.113.5"], &[], false, 1);
    let neighbours = &mesh.node.neighbours;
    let own = gossip_address("198.51.100.250", mesh.net.gossip_port);
    mesh.own
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .note("198.51.100.250");
    let release = Arc::new(AtomicBool::new(false));
    let under_way = Arc::new(AtomicUsize::new(0));
    let most = Arc::new(AtomicUsize::new(0));
    let own_calls = Arc::new(AtomicUsize::new(0));
    {
        let (release, under_way, most, own_calls, own) = (
            release.clone(),
            under_way.clone(),
            most.clone(),
            own_calls.clone(),
            own.clone(),
        );
        call_instead(&mesh, move |address| {
            if address == own {
                own_calls.fetch_add(1, Ordering::SeqCst);
                return;
            }
            let now = under_way.fetch_add(1, Ordering::SeqCst) + 1;
            most.fetch_max(now, Ordering::SeqCst);
            while !release.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            under_way.fetch_sub(1, Ordering::SeqCst);
        });
    }

    neighbours.consider_calling_back(&own);
    for i in 1..=25 {
        neighbours.consider_calling_back(&gossip_address(
            &format!("198.51.100.{i}"),
            mesh.net.gossip_port,
        ));
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while most.load(Ordering::SeqCst) < PEER_CALL_BACKS_AT_ONCE && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(100)); // time for any call above the limit to show itself
    let got = most.load(Ordering::SeqCst);
    release.store(true, Ordering::SeqCst);
    wait_for_calls_back(neighbours);
    assert_eq!(
        got, PEER_CALL_BACKS_AT_ONCE,
        "at most {got} calls back were under way at once; want exactly {PEER_CALL_BACKS_AT_ONCE} with 25 nodes waiting"
    );
    let calls = own_calls.load(Ordering::SeqCst);
    assert_eq!(calls, 0, "this node called itself back {calls} time(s)");
}

/// The list a node passes on holds the seeds first, then the nodes that
/// answered a call from it in a fixed order, and no more of them than the list
/// of nodes heard from may hold.
///
/// Go: `TestTheListANodePassesOnIsInOrderAfterTheSeedsAndHoldsNoMoreThanTheLimit`.
/// In full. The limit is `MAX_PEER_MAP_CAPACITY` of the Go program, which is
/// what the list of nodes heard from holds.
#[test]
fn the_list_a_node_passes_on_is_in_order_after_the_seeds_and_holds_no_more_than_the_limit() {
    let net = net_with(&["203.0.113.5"]);
    let privacy = a_privacy(&net, &[], false);
    let seed = gossip_address("203.0.113.5", net.gossip_port);
    let now = Moment::now();
    let mut all: Vec<String> = Vec::new();
    for i in (1..=250).rev() {
        let address = gossip_address(&format!("198.51.{}.{}", i / 100, i % 100), net.gossip_port);
        all.push(address.clone());
        privacy.note_peer_answered(&address, now);
    }
    // Every one of them is among the nodes heard from, in the order they came.
    let heard = all.clone();
    all.sort();

    let got = privacy.peers_to_pass_on(&heard, now);
    assert!(
        got.len() == 1 + MAX_PEER_MAP_CAPACITY && got[0] == seed,
        "the list holds {} entries and begins with {:?}; want the seed and {} nodes, {} in all",
        got.len(),
        got.first(),
        MAX_PEER_MAP_CAPACITY,
        1 + MAX_PEER_MAP_CAPACITY
    );
    assert!(
        got[1..] == all[..MAX_PEER_MAP_CAPACITY],
        "the nodes after the seed are not the first two hundred in sorted order"
    );
}
