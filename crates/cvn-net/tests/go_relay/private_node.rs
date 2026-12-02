//! Translated from `private_node_test.go`, the two tests that go through a
//! connection a node serves and a call it makes to ask for other nodes.
//!
//! A NODE IS PRIVATE OR PUBLIC. Whether a node is private is its own part
//! of the program (`private_node.go`), which is not ported: the node is
//! `TestNode`, and what it makes of a hello and of the list it is answered
//! with is a stand-in.

use std::net::TcpListener;
use std::sync::Arc;
use std::time::{Duration, Instant};

use cvn_net::chain::Node;
use cvn_net::known::read_peer_list;
use cvn_net::mesh::{Mesh, text_list};
use cvn_net::talk::LIST_PRIVATE_MARK;
use cvn_net::wire::read_frame;

use crate::common::{TestNode, connect_to, mesh_of, read_relay_frame, write_frame};

/// Whether the node has noted that an address accepts connections: the Go
/// `peerHasAnswered`. The rule is the node's and is not ported: an address
/// that answered a call is noted unless its list says it is a private node
/// that happened to be within reach. It is written out here as the Go
/// program has it, and as `tests\mesh.rs` has it, from what networking told
/// the node.
fn noted_as_answering(node: &TestNode, address: &str) -> bool {
    node.answered
        .lock()
        .expect("the list")
        .iter()
        .rev()
        .find(|(other, _)| other == address)
        .is_some_and(|(_, listed)| {
            listed.first().map(|first| first.trim()) != Some(LIST_PRIVATE_MARK)
        })
}

/// A listener whose connections are let in as a node lets them in. Go:
/// `serveHellos`.
fn serve_hellos(mesh: &Arc<Mesh<TestNode>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    let mesh = mesh.clone();
    std::thread::spawn(move || mesh.listen(listener));
    address
}

/// When a node is called and answers with a list signed for this network, it
/// accepts connections, and that is noted. If its list carries the private
/// mark it is a private node that happened to be within reach: it is not
/// noted, and anything noted of it before is dropped.
///
/// Go: `TestANodeThatAnswersACallIsNotedUnlessItIsPrivate`. In part. What the
/// node notes of an address is its own part (`peerHasAnswered`); what is
/// checked is what networking tells the node (the address, and the list it
/// answered with), and `noted_as_answering` states the rule the Go node
/// follows. Left out: that this rule is the node's.
#[test]
fn a_node_that_answers_a_call_is_noted_unless_it_is_private() {
    let asker = mesh_of(TestNode::with_chain(1), &[]);
    let server = mesh_of(TestNode::with_chain(1), &[]);
    let public = serve_hellos(&server);
    let answered = asker.ask_peer(&public);
    assert!(
        answered.is_some() && noted_as_answering(&asker.node, &public),
        "a node that answered the call: answered {}, noted {}; want both",
        answered.is_some(),
        noted_as_answering(&asker.node, &public)
    );

    // A private node's answer, as a node of this version gives it.
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let private = listener.local_addr().expect("its address").to_string();
    std::thread::spawn(move || {
        while let Ok((conn, _)) = listener.accept() {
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
    asker.node.note_peer_answered(&private, &[]); // as if it had been public before
    let listed = asker.ask_peer(&private);
    assert!(
        listed
            .as_ref()
            .is_some_and(|listed| listed.first().map(String::as_str) == Some(LIST_PRIVATE_MARK)),
        "set-up: the private node answered {} with {listed:?}",
        listed.is_some()
    );
    assert!(
        !noted_as_answering(&asker.node, &private),
        "a private node that was called and answered is noted as one to pass on"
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
/// Go: `TestAHelloFromAPrivateNodeMakesNoNoteOfIt`. In part. The list a node
/// is answered with, and whether it has "answered" a call, are the node's
/// own (`peersToPassOn`, `peerHasAnswered`, `considerCallingBack`), not
/// ported; so left out are: that the caller is not named in the list the
/// node answers with, that it is not noted as having answered, that the
/// public node at the same address is still passed on, and that the plain
/// hello's sender is not called back on this machine. What is checked is
/// what networking does: the address is noted as heard from or not, and
/// the node is asked to consider calling back or not. Added: that a hello
/// that asks not to be listed is not handed to `consider_calling_back`, and
/// that the plain one is, which is where the Go node decides about a call.
/// There is no way to strike an address off the list of nodes heard from
/// but to wait for it to be forgotten, so the moment is handed in.
#[test]
fn a_hello_from_a_private_node_makes_no_note_of_it() {
    let mesh = mesh_of(TestNode::with_chain(1), &["203.0.113.5"]);
    // The node at the other end of a hello is known by where it came from,
    // at the network's port.
    let caller = mesh.gossip_address("127.0.0.1");
    let heard_of = || mesh.heard_from().contains(&caller);
    let private_hello = format!(
        "{}{}",
        cvn_net::talk::PING_TEXT,
        cvn_net::talk::PING_PRIVATE_MARK
    );

    // Nothing is known of the address, and nothing is noted.
    say_hello(&mesh, &private_hello);
    assert!(
        !heard_of(),
        "after a hello that asked not to be listed: heard from {}; want none",
        heard_of()
    );
    assert!(
        mesh.node.called_back.lock().expect("the list").is_empty(),
        "a node whose hello asked not to be listed was to be considered for a call back"
    );

    // A public node at the same address is known. The private node's hello
    // leaves that as it is.
    mesh.note_heard_from(&caller, Instant::now());
    say_hello(&mesh, &private_hello);
    assert!(
        heard_of(),
        "a hello that asked not to be listed struck out the public node at the same address (heard from {})",
        heard_of()
    );
    let gone = mesh.forget_the_silent(Instant::now() + Duration::from_secs(91));
    assert_eq!(
        gone,
        vec![caller.clone()],
        "set-up: the public node was not forgotten"
    );

    // The plain hello: noted.
    say_hello(&mesh, cvn_net::talk::PING_TEXT);
    assert!(
        heard_of(),
        "a node that said the plain hello was not noted as heard from"
    );
    assert_eq!(
        *mesh.node.called_back.lock().expect("the list"),
        vec![caller.clone()],
        "a node that said the plain hello was not handed to the node to consider calling back"
    );
}
