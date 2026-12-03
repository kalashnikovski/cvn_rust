//! From `round12_fixes_test.go`: two tests,
//! `TestOnlySoManyNodesThatMerelyConnectedAreAskedInOnePass` and
//! `TestAnAnswerAboutBlocksFromANamedNodeKeepsAPrivateNodeToIt`.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use cvn_net::asks::Asks;
use cvn_net::known::{KnownNodes, gossip_address};
use cvn_net::moment::{Moment, SECOND};
use cvn_net::params::NetParams;
use cvn_net::private::{Neighbours, PRIVATE_FALLBACK_AFTER, Privacy};
use cvn_net::sync::{Asker, STRANGERS_ASKED_PER_PASS, Sources};

use crate::common::{Where, serve_body, sync_url_of};

/// Go: `TestOnlySoManyNodesThatMerelyConnectedAreAskedInOnePass`.
#[test]
fn only_so_many_nodes_that_merely_connected_are_asked_in_one_pass() {
    let net = NetParams::devnet();
    let sources = Sources::new();
    let now = Instant::now();
    // The node is public, has the one seed 203.0.113.5 and has heard from
    // sixty nodes lately.
    let mut around = Where::new();
    around.seed_urls = vec![sync_url_of("203.0.113.5")];
    for i in 1..=60 {
        around.heard.push((
            gossip_address(&format!("198.51.100.{i}"), net.gossip_port),
            now,
        ));
    }
    let answered = ["198.51.100.7", "198.51.100.33", "198.51.100.59"];
    let did_answer: HashSet<String> = answered
        .iter()
        .map(|host| gossip_address(host, net.gossip_port))
        .collect();
    around.has_answered = Box::new(move |address| did_answer.contains(address));

    let tiers = around.tiers(&sources, now);
    assert!(
        tiers.len() >= 3,
        "the sources come in {} kinds, want at least 3",
        tiers.len()
    );
    let strangers = &tiers[2];
    assert_eq!(
        strangers.len(),
        STRANGERS_ASKED_PER_PASS,
        "of 60 nodes that merely connected, {} would be asked in one pass; want {STRANGERS_ASKED_PER_PASS}",
        strangers.len()
    );
    let first = strangers[..answered.len()].join(" ");
    for host in answered {
        assert!(
            first.contains(&format!("//{host}:")),
            "a node that answered a call ({host}) is not among the first asked: {first}"
        );
    }
}

/// An answer from a node this node's owner named counts as word that the
/// nodes a private node keeps to are there, also when it is an answer about
/// blocks and not to a hello. On a network with no seeds a node named with
/// --connect is only ever asked for blocks; it was never heard to answer, and
/// after a minute and a half the private node called anyone (review of the
/// round 12 mends).
///
/// Go: `TestAnAnswerAboutBlocksFromANamedNodeKeepsAPrivateNodeToIt`. The node
/// that answers is a web server that says how high its chain is and how much
/// work it holds, as a node does, not a copy of a chain.
#[test]
fn an_answer_about_blocks_from_a_named_node_keeps_a_private_node_to_it() {
    let named = serve_body(Arc::new(
        br#"{"current_height":6,"total_work":"600"}"#.to_vec(),
    ));
    let net = NetParams::devnet(); // no seeds
    let privacy = Privacy::new(net, "", vec![named.clone()]);
    privacy.set_private(true, Moment::now());
    let neighbours = Neighbours::new(privacy, KnownNodes::new());
    const OTHER: &str = "198.51.100.7:28080";

    neighbours
        .privacy
        .count_seed_silence_from(Moment::now().plus(-PRIVATE_FALLBACK_AFTER - SECOND));
    assert!(
        neighbours.may_call(OTHER),
        "set-up: with nothing heard for a minute and a half the private node may not call another node"
    );
    let asks = Asks::new();
    let (_, work) = Asker { asks: &asks }.chain_status(&named, |gateway| {
        // Go: `noteAnswerFrom(gateway)`, which `peerChainStatus` makes.
        neighbours.note_answer_from(gateway);
    });
    assert!(work.is_some(), "set-up: the named node did not answer");
    assert!(
        !neighbours.may_call(OTHER),
        "the node its owner named answered a question about its blocks, and the private node still calls other nodes"
    );
}
