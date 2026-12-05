//! Translated from `private_node_test.go`: all seven tests.
//!
//! A NODE IS PRIVATE OR PUBLIC (`private_node.go`, the Rust `private.rs`).
//!
//! The Go tests make the node private or public with `asAPrivateNode`, which
//! also clears what is known of which nodes answered a call and the list of
//! nodes heard from. Here each test makes its own node, so each starts clear.
//! Where a test calls the Go functions with no clock to hand in (the call
//! that reads the clock is `Neighbours`), the test goes through `Neighbours`
//! and the real clock; where the Go test puts a clock back by hand, the
//! moment is handed in to `Privacy` instead.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use cvn_net::hosts::listed_peer_address;
use cvn_net::known::{gossip_address, read_peer_list};
use cvn_net::mesh::{Mesh, text_list};
use cvn_net::moment::{Moment, SECOND};
use cvn_net::private::{
    PEER_CALL_BACK_EVERY, PEER_PROOF_LASTS, PRIVATE_FALLBACK_AFTER, list_asks_not_to_be_listed,
    ping_asks_not_to_be_listed, privacy_requested,
};
use cvn_net::talk::{LIST_PRIVATE_MARK, PING_PRIVATE_MARK, PING_TEXT};
use cvn_net::wire::read_frame;

use crate::common::{
    TestNode, a_mesh, a_neighbourhood, a_privacy, call_instead, connect_to, contains, net_with,
    read_relay_frame, serve_hellos, wait_for_calls_back, write_frame,
};

/// A miner is private unless it is started with --public. A node that serves
/// the network, a seed or a pool, is public unless it is started with
/// --private. Both at once is refused.
///
/// Go: `TestAMinerIsPrivateAndASeedIsPublicUnlessToldOtherwise`. In full.
#[test]
fn a_miner_is_private_and_a_seed_is_public_unless_told_otherwise() {
    // The name, the arguments, whether it serves the network, whether it
    // should be private, and whether it should be refused.
    let cases: [(&str, &[&str], bool, bool, bool); 7] = [
        ("a miner", &["cvn_miner"], false, true, false),
        (
            "a miner started with --public",
            &["cvn_miner", "--public"],
            false,
            false,
            false,
        ),
        (
            "a miner started with --private",
            &["cvn_miner", "--private"],
            false,
            true,
            false,
        ),
        (
            "a seed or a pool",
            &["cvn_node", "--no-mining"],
            true,
            false,
            false,
        ),
        (
            "a seed started with --private",
            &["cvn_node", "--no-mining", "--private"],
            true,
            true,
            false,
        ),
        (
            "a seed started with --public",
            &["cvn_node", "--no-mining", "--public"],
            true,
            false,
            false,
        ),
        (
            "both given",
            &["cvn_miner", "--public", "--private"],
            false,
            false,
            true,
        ),
    ];
    for (name, args, serves, private, refused) in cases {
        let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
        let result = privacy_requested(&args, serves);
        assert_eq!(
            result.is_err(),
            refused,
            "{name}: refused {} ({:?}), want refused {refused}",
            result.is_err(),
            result.as_ref().err()
        );
        if let Ok(got) = result {
            assert_eq!(got, private, "{name}: private {got}, want {private}");
        }
    }
}

/// A private node says in every hello that it is not to be passed on, and a
/// node of an older version still reads that hello as a hello. If it is
/// called, the list it answers with says the same and names the seeds only.
/// It does not ask its router to open ports. A public node does none of this.
///
/// Go: `TestAPrivateNodeSaysSoInItsHelloAndItsList`. In full.
#[test]
fn a_private_node_says_so_in_its_hello_and_its_list() {
    let net = net_with(&["203.0.113.5", "seed-two.example"]);
    let seeds = [
        gossip_address("203.0.113.5", net.gossip_port),
        gossip_address("seed-two.example", net.gossip_port),
    ];
    let is_seed_host = |host: &str| net.seed_hosts.iter().any(|seed| seed == host);
    let privacy = a_privacy(&net, &[], true);
    let now = Moment::now();

    let hello = privacy.peer_ping();
    assert!(
        ping_asks_not_to_be_listed(hello.as_bytes()) && hello.starts_with("PEER_PING:"),
        "a private node's hello is {hello:?}; want one that asks not to be listed and that an older node reads as a hello"
    );
    assert!(
        !privacy.asks_its_router(),
        "a private node asks its router to open ports"
    );
    let heard = vec!["198.51.100.7:28080".to_string()];
    privacy.note_peer_answered("198.51.100.7:28080", now);
    let list = privacy.peers_to_pass_on(&heard, now);
    assert!(
        list_asks_not_to_be_listed(&list) && list[1..] == seeds[..],
        "a private node answers a hello with {list:?}; want the mark and the seeds only"
    );
    let (_, taken) = listed_peer_address(&list[0], net.gossip_port, false, is_seed_host);
    assert!(
        !taken,
        "the mark {:?} reads as an address; an older node would try to call it",
        list[0]
    );
    let line = privacy.privacy_line();
    assert!(
        line.contains("private") && line.contains("--public"),
        "a private node says of itself: {line}"
    );

    privacy.set_private(false, now);
    let hello = privacy.peer_ping();
    assert!(
        !ping_asks_not_to_be_listed(hello.as_bytes()) && hello == "PEER_PING:DISCOVERY_REQUEST",
        "a public node's hello is {hello:?}, want the plain one"
    );
    assert!(
        privacy.asks_its_router(),
        "a public node does not ask its router to open ports"
    );
    let list = privacy.peers_to_pass_on(&heard, now);
    assert!(
        !list_asks_not_to_be_listed(&list),
        "a public node's list carries the private mark: {list:?}"
    );
    let line = privacy.privacy_line();
    assert!(
        line.contains("public") && line.contains("--private"),
        "a public node says of itself: {line}"
    );
}

/// A node passes on the seeds, and of the nodes it has heard from only those
/// that answered a call from it lately. A node that only said hello, one
/// whose answer is old, and one no longer heard from are not passed on.
///
/// Go: `TestANodePassesOnOnlySeedsAndNodesThatAnsweredACall`. In full. Go puts
/// the old answer into its table with the clock put back; here the moment of
/// that answer is handed to `note_peer_answered`.
#[test]
fn a_node_passes_on_only_seeds_and_nodes_that_answered_a_call() {
    let net = net_with(&["203.0.113.5"]);
    let privacy = a_privacy(&net, &[], false);
    let seed = gossip_address("203.0.113.5", net.gossip_port);
    const ANSWERS: &str = "198.51.100.7:28080";
    const ONLY_SAID_HELLO: &str = "198.51.100.8:28080";
    const ANSWERED_LONG_AGO: &str = "198.51.100.9:28080";
    const GONE: &str = "198.51.100.10:28080";
    let now = Moment::now();

    let heard: Vec<String> = [seed.as_str(), ANSWERS, ONLY_SAID_HELLO, ANSWERED_LONG_AGO]
        .iter()
        .map(|address| address.to_string())
        .collect();
    privacy.note_peer_answered(ANSWERS, now);
    privacy.note_peer_answered(GONE, now); // answered, but is not among the nodes heard from
    privacy.note_peer_answered(ANSWERED_LONG_AGO, now.plus(-PEER_PROOF_LASTS - 60 * SECOND));

    let got = privacy.peers_to_pass_on(&heard, now);
    let want = vec![seed.clone(), ANSWERS.to_string()];
    assert_eq!(got, want, "the node passes on {got:?}, want {want:?}");
    // One that asks not to be listed after all is dropped.
    privacy.forget_peer_answered(ANSWERS);
    let got = privacy.peers_to_pass_on(&heard, now);
    let want = vec![seed.clone()];
    assert_eq!(
        got, want,
        "after it asked not to be listed the node passes on {got:?}, want {want:?}"
    );
}

/// Sends one hello and gives the list that comes back. Go: `sayHello`.
fn say_hello(mesh: &Arc<Mesh<TestNode>>, hello: &str) -> Vec<String> {
    let served = connect_to(mesh);
    write_frame(&served.far, hello);
    let answer = read_relay_frame(&served.far, Duration::from_secs(5)).unwrap_or_default();
    let body = answer
        .strip_prefix("PEER_LIST:")
        .unwrap_or_else(|| panic!("a hello was answered with {answer:?}; want a signed peer list"));
    let listed = read_peer_list(body.as_bytes()).expect("a list of nodes");
    served.end();
    listed
}

/// A node makes no note of a node whose hello asks not to be listed, and names
/// it to nobody. What it already knew of that address it keeps: two nodes can
/// share one address, a public node and a private miner in one house, and the
/// miner's hello used to take the public node off the list for ten minutes at
/// a time (outside review, round 12, finding 7). A node whose hello is the
/// plain one is noted, but is not passed on until it has answered a call; and
/// a program on this same machine is never called.
///
/// Go: `TestAHelloFromAPrivateNodeMakesNoNoteOfIt`. In full. The Go test says
/// each hello to a listener it serves (`serveHellos`); here each hello goes to
/// a connection the node serves as it serves one another node opened
/// (`connect_to`), which is what the listener does for each call. There is no
/// way to strike an address off the list of nodes heard from but to wait for
/// it to be forgotten, so the moment is handed to `forget_the_silent`.
#[test]
fn a_hello_from_a_private_node_makes_no_note_of_it() {
    let mesh = a_mesh(&["203.0.113.5"], &[], false, 1);
    let calls = Arc::new(AtomicUsize::new(0));
    {
        let calls = calls.clone();
        call_instead(&mesh, move |_| {
            calls.fetch_add(1, Ordering::SeqCst);
        });
    }
    let neighbours = &mesh.node.neighbours;
    // The node at the other end of a hello is known by where it came from, at
    // the network's port.
    let caller = mesh.gossip_address("127.0.0.1");
    let heard_of = || mesh.heard_from().contains(&caller);
    let answered = || neighbours.privacy.peer_has_answered(&caller, Moment::now());
    let private_hello = format!("{PING_TEXT}{PING_PRIVATE_MARK}");

    // Nothing is known of the address, and nothing is noted.
    let list = say_hello(&mesh, &private_hello);
    assert!(
        !(contains(&list, &caller) || heard_of() || answered()),
        "after a hello that asked not to be listed: named in the answer {}, heard from {}, answered {}; want none of the three",
        contains(&list, &caller),
        heard_of(),
        answered()
    );

    // A public node at the same address is known, and passed on. The private
    // node's hello leaves that as it is.
    mesh.note_heard_from(&caller, Instant::now());
    neighbours.note_peer_answered(&caller, &[]);
    say_hello(&mesh, &private_hello);
    let passed_on = || neighbours.peers_to_pass_on(mesh.heard_from());
    assert!(
        heard_of() && answered() && contains(&passed_on(), &caller),
        "a hello that asked not to be listed struck out the public node at the same address (heard from {}, answered {}, passed on {})",
        heard_of(),
        answered(),
        contains(&passed_on(), &caller)
    );
    let gone = mesh.forget_the_silent(Instant::now() + Duration::from_secs(91));
    assert_eq!(
        gone,
        vec![caller.clone()],
        "set-up: the public node was not forgotten"
    );
    neighbours.privacy.forget_peer_answered(&caller);

    // The plain hello: noted, not passed on, and not called on this machine.
    let list = say_hello(&mesh, PING_TEXT);
    assert!(
        heard_of(),
        "a node that said the plain hello was not noted as heard from"
    );
    assert!(
        !(contains(&list, &caller) || contains(&passed_on(), &caller)),
        "a node that only said hello is passed on before it answered a call: {list:?}"
    );
    wait_for_calls_back(neighbours);
    let got = calls.load(Ordering::SeqCst);
    assert_eq!(
        got, 0,
        "a program on this same machine was called back {got} time(s)"
    );
}

/// A node that said hello is called back to see whether it accepts
/// connections: once, and not again for ten minutes. A seed is not called
/// (it is passed on in any case), and a private node calls nobody back.
///
/// Go: `TestANodeThatSaidHelloIsCalledBackOnceInAWhile`. In full. The first
/// calls go through `Neighbours` and the real clock, the call on a thread of
/// its own as in a node. Go then puts the clock back by ten minutes; here the
/// moment ten minutes on is handed to `Privacy::consider_calling_back`, and
/// the test makes the call itself and notes the answer, as `callPeerBack` does.
#[test]
fn a_node_that_said_hello_is_called_back_once_in_a_while() {
    let net = net_with(&["203.0.113.5"]);
    let neighbours = Arc::new(a_neighbourhood(&net, &[], false));
    let called: Arc<Mutex<Vec<String>>> = Arc::default();
    {
        // Its call: the node answered.
        let (called, kept) = (called.clone(), Arc::downgrade(&neighbours));
        neighbours.set_calls(
            Arc::new(|_| false),
            Arc::new(move |address| {
                called
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(address.to_string());
                if let Some(neighbours) = kept.upgrade() {
                    neighbours
                        .privacy
                        .note_peer_answered(address, Moment::now());
                }
            }),
        );
    }
    let calls = || {
        wait_for_calls_back(&neighbours);
        called
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    };
    const NODE: &str = "198.51.100.7:28080";
    let heard = vec![NODE.to_string()];

    neighbours.consider_calling_back(NODE);
    let got = calls();
    assert_eq!(
        got,
        vec![NODE.to_string()],
        "after its hello the node was called {got:?}, want once"
    );
    let list = neighbours.peers_to_pass_on(heard.clone());
    assert!(
        contains(&list, NODE),
        "a node that answered the call is not passed on: {list:?}"
    );
    for _ in 0..5 {
        neighbours.consider_calling_back(NODE);
    }
    neighbours.consider_calling_back(&gossip_address("203.0.113.5", net.gossip_port));
    let got = calls();
    assert_eq!(
        got.len(),
        1,
        "more hellos, and one from a seed, led to the calls {got:?}; want the one call"
    );

    // Ten minutes later it is called again. The call is made here, on the
    // moment handed in, and what Go's `callPeerBack` does is done by the
    // test: the call is noted, and the node answers or does not.
    let later = Moment::now().plus(PEER_CALL_BACK_EVERY + SECOND);
    let call_back_at = |address: &str, now: Moment, answers: bool| {
        let place = neighbours
            .privacy
            .consider_calling_back(address, |_| false, now);
        if place.is_some() {
            called
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(address.to_string());
            if answers {
                neighbours.privacy.note_peer_answered(address, now);
            }
        }
    };
    call_back_at(NODE, later, true);
    let got = calls();
    assert_eq!(
        got.len(),
        2,
        "ten minutes on the calls are {got:?}; want a second call"
    );
    // A node that does not answer is not called again at once either.
    const SILENT: &str = "198.51.100.8:28080";
    call_back_at(SILENT, later, false);
    call_back_at(SILENT, later, false);
    let got = calls();
    let list = neighbours.privacy.peers_to_pass_on(&heard, later);
    assert!(
        got.len() == 3 && !contains(&list, SILENT),
        "a node that does not answer: calls {got:?}, passed on {list:?}; want one call and not passed on"
    );

    neighbours.privacy.set_private(true, later);
    call_back_at("198.51.100.9:28080", later, true);
    let got = calls();
    assert_eq!(got.len(), 3, "a private node called a node back: {got:?}");
}

/// When a node is called and answers with a list signed for this network, it
/// accepts connections, and that is noted. If its list carries the private
/// mark it is a private node that happened to be within reach: it is not
/// noted, and anything noted of it before is dropped.
///
/// Go: `TestANodeThatAnswersACallIsNotedUnlessItIsPrivate`. In full: the node
/// that asks and the node that answers are each a `Mesh` with the program's own
/// `Neighbours`, and what is noted is the program's.
#[test]
fn a_node_that_answers_a_call_is_noted_unless_it_is_private() {
    let asker = a_mesh(&[], &[], false, 1);
    let server = a_mesh(&[], &[], false, 1);
    let public = serve_hellos(&server);
    let neighbours = &asker.node.neighbours;
    let answered = asker.ask_peer(&public);
    let noted = neighbours.privacy.peer_has_answered(&public, Moment::now());
    assert!(
        answered.is_some() && noted,
        "a node that answered the call: answered {}, noted {noted}; want both",
        answered.is_some()
    );

    // A private node's answer, as a node of this version gives it.
    let (private, calls) = crate::common::listen_here();
    std::thread::spawn(move || {
        while let Ok(conn) = calls.recv() {
            let mut reader = &conn;
            if read_frame(&mut reader).is_ok() {
                let list = text_list(&[
                    LIST_PRIVATE_MARK.to_string(),
                    "203.0.113.5:28080".to_string(),
                ]);
                write_frame(&conn, &format!("PEER_LIST:{list}"));
            }
        }
    });
    neighbours.note_peer_answered(&private, &[]); // as if it had been public before
    let listed = asker.ask_peer(&private);
    assert!(
        listed
            .as_ref()
            .is_some_and(|listed| list_asks_not_to_be_listed(listed)),
        "set-up: the private node answered {} with {listed:?}",
        listed.is_some()
    );
    assert!(
        !neighbours
            .privacy
            .peer_has_answered(&private, Moment::now()),
        "a private node that was called and answered is noted as one to pass on"
    );
}

/// A private node opens connections to the seeds and to the nodes its owner
/// named, and to no other: a node it connects to learns its address. When no
/// seed has answered for a minute and a half it may call the others too, until one
/// answers again. A seed's machine at a port that is not the network's is not
/// the seed. A public node may call anyone, and so may a private node on a
/// network with no seeds whose owner named no node; where its owner did name
/// one, it keeps to that.
///
/// Go: `TestAPrivateNodeCallsTheSeedsAndNoOtherNodeUntilTheSeedsGoQuiet`. In
/// part. Left out: that a node heard from lately is a download source for a
/// public node and not for a private one (`syncSourceTiers`, twice), which is
/// the sync pass and is not ported. Of the call that is refused before
/// anything is sent, only that no connection is made can be seen: `dial` gives
/// nothing, and does not say whether the node refused or the node did not
/// answer (Go: `errPrivateNodeDoesNotCall`). Settings changed part-way: Go sets
/// `Params.SeedHosts` to none later in the test. A `Privacy` keeps its network,
/// so the second half goes on a `Privacy` made for a network with no seeds, put in
/// the same state (private, a seed just answered). The remembered nodes to ask
/// for blocks (`cachedPeerHTTPGateways`) are `KnownNodes::http_gateways` with
/// the node's own `may_call`, as Go's function does it.
#[test]
fn a_private_node_calls_the_seeds_and_no_other_node_until_the_seeds_go_quiet() {
    let mesh = a_mesh(&["203.0.113.5"], &["http://198.51.100.20:28081"], true, 1);
    let neighbours = &mesh.node.neighbours;
    let privacy = &neighbours.privacy;
    let sync_port = mesh.net.sync_port;
    const SEED: &str = "203.0.113.5:28080";
    const NAMED: &str = "198.51.100.20:28080";
    const OTHER: &str = "198.51.100.7:28080";
    let now = Moment::now();

    assert!(
        neighbours.may_call(SEED) && neighbours.may_call("http://203.0.113.5:28081"),
        "a private node may not call a seed"
    );
    assert!(
        neighbours.may_call(NAMED),
        "a private node may not call a node its owner named with --connect"
    );
    assert!(
        !(neighbours.may_call(OTHER) || neighbours.may_call("http://198.51.100.7:28081")),
        "a private node may call a node that is neither a seed nor named by its owner"
    );
    // The call is refused before anything is sent.
    assert!(
        mesh.dial(OTHER, Duration::from_secs(1)).is_none(),
        "a private node's call to another node gave a connection, want it refused"
    );
    let list: Vec<String> = [
        "http://203.0.113.5:28081",
        "http://198.51.100.7:28081",
        "http://198.51.100.20:28081",
    ]
    .iter()
    .map(|address| address.to_string())
    .collect();
    let got = privacy.only_those_this_node_may_call(&list, now);
    let want = vec![
        "http://203.0.113.5:28081".to_string(),
        "http://198.51.100.20:28081".to_string(),
    ];
    assert_eq!(
        got, want,
        "of three download addresses a private node keeps {got:?}; want the seed and the named one"
    );
    // A node heard from lately is a download source for a public node only.
    // (Left out: `syncSourceTiers`, the sync pass.)

    // Nor from a node it remembers from an earlier day. Once a minute a node
    // asks a few remembered nodes for their height; a private node that once
    // turned to a public node must not go on asking it after the seeds are back.
    neighbours.remember_reachable_peer(OTHER);
    let gateways = |neighbours: &cvn_net::private::Neighbours| {
        neighbours
            .known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .http_gateways(&[], sync_port, |address| neighbours.may_call(address))
    };
    let got = gateways(neighbours);
    assert!(
        got.is_empty(),
        "a private node would ask a remembered node that is not a seed for its height: {got:?}"
    );

    // The seeds go quiet.
    privacy.count_seed_silence_from(Moment::now().plus(-PRIVATE_FALLBACK_AFTER - SECOND));
    let got = gateways(neighbours);
    assert!(
        got.len() == 1 && got[0].contains("198.51.100.7"),
        "with the seeds quiet a private node's remembered nodes to ask are {got:?}; want the one it remembers"
    );
    assert!(
        neighbours.may_call(OTHER),
        "with no seed heard from for a minute and a half a private node still may not call another node"
    );
    // An answer from a node that is not a seed does not count as a seed's.
    neighbours.note_answer_from(OTHER);
    assert!(
        neighbours.may_call(OTHER),
        "an answer from another node was taken for a seed's"
    );
    neighbours.note_answer_from(SEED);
    assert!(
        !neighbours.may_call(OTHER),
        "a seed answered again and the private node still calls other nodes"
    );

    privacy.set_private(false, Moment::now());
    assert!(
        neighbours.may_call(OTHER),
        "a public node may not call another node"
    );
    // (Left out: that a public node counts a node heard from lately among its
    // download sources, `syncSourceTiers`.)
    let got = gateways(neighbours);
    assert_eq!(
        got.len(),
        1,
        "a public node's remembered nodes to ask are {got:?}; want the one it remembers"
    );
    // A seed's machine, or a named node's, at a port that is not the network's
    // is somebody else (outside review, round 12, finding 6).
    privacy.set_private(true, Moment::now());
    neighbours.note_answer_from(SEED);
    assert!(
        !(neighbours.may_call("203.0.113.5:22") || neighbours.may_call("198.51.100.20:8443")),
        "a private node may call a seed's machine, or a named node's, at a port that is not the network's"
    );

    // On a network with no seeds it keeps to the nodes its owner named, while
    // one of them answers (outside review, round 12, finding 5). A network
    // with no seeds is a new `Privacy`, in the state this one is in.
    let bare_net = net_with(&[]);
    let bare = a_privacy(&bare_net, &[], true);
    bare.set_owner_named(vec!["http://198.51.100.20:28081".to_string()]);
    bare.note_answer_from(NAMED, Moment::now());
    let (may_named, may_other) = (
        bare.may_call(NAMED, Moment::now()),
        bare.may_call(OTHER, Moment::now()),
    );
    assert!(
        may_named && !may_other,
        "on a network with no seeds, with a node its owner named: may call that node {may_named}, may call another {may_other}; want true and false"
    );
    let line = bare.privacy_line();
    assert!(
        line.contains("any node its owner named"),
        "it says of itself: {line}"
    );
    // With no seeds and nobody named there is nobody to keep to.
    bare.set_owner_named(Vec::new());
    assert!(
        bare.may_call(OTHER, Moment::now()),
        "on a network with no seeds and no node named, a private node may call nobody"
    );
    let line = bare.privacy_line();
    assert!(
        line.contains("whichever nodes it knows of"),
        "it says of itself: {line}"
    );
}
