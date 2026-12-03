//! From `peers_page_test.go`: its one test, in part.

use cvn_net::known::gossip_address;

use crate::helpers::{get, pages_with_seeds, text_of};
use crate::node::start_test_node;

/// The gossip port of the development network, for writing a seed's
/// node-to-node address (Go: `Params.gossipAddress`).
const GOSSIP_PORT: u16 = 28080;

/// The web page /peers is open to anyone with a browser. It names the
/// network's seeds, which are public already, and no other node: not a miner
/// at home that this node has heard from, and not a seed's address as some
/// other node gave it. (It used to list every address heard from.)
///
/// In part. The Go test sets the table of nodes this node has heard from
/// (`ActivePeerMap`) to hold a miner, a stranger and a seed, and asks that
/// the page shows none of the first two. The Rust pages are not given the
/// nodes heard from at all: `Pages::new` takes the seeds' addresses and nothing
/// else, so there is nowhere to put a miner or a stranger, and each check
/// "the page does not show them" is made with the seeds only. What is left
/// out is that set-up (a way to tell the pages which nodes were heard from).
///
/// Go: TestThePeersPageNamesTheSeedsAndNoOtherNode
#[test]
fn the_peers_page_names_the_seeds_and_no_other_node() {
    let mined = start_test_node("devnet");
    let seeds = vec![
        gossip_address("203.0.113.5", GOSSIP_PORT),
        gossip_address("seed-two.example", GOSSIP_PORT),
    ];
    const MINER: &str = "198.51.100.77";
    const STRANGER: &str = "192.0.2.200";
    let pages = pages_with_seeds(&mined.node.keeper, seeds.clone());

    let page = |pages: &cvn_node::pages::Pages| -> (String, Vec<String>) {
        let answer = get(pages, "/peers");
        assert!(answer.status == 200, "the page answered {}", answer.status);
        let body = text_of(&answer);
        let listed: Vec<String> = serde_json::from_str(&body)
            .unwrap_or_else(|error| panic!("the page is not a list of addresses: {error}\n{body}"));
        (body, listed)
    };

    let (body, listed) = page(&pages);
    let want = vec![
        gossip_address("203.0.113.5", GOSSIP_PORT),
        gossip_address("seed-two.example", GOSSIP_PORT),
    ];
    assert!(
        listed == want,
        "the page lists {listed:?}, want the two seeds {want:?}"
    );
    for hidden in [MINER, STRANGER] {
        assert!(
            !body.contains(hidden),
            "the page shows {hidden}, a node that is not a seed:\n{body}"
        );
    }

    // With no node heard from, the same. (Nothing was ever given to the
    // pages as heard from; see above.)
    let (_, listed) = page(&pages);
    assert!(
        listed == want,
        "with no node heard from the page lists {listed:?}, want the two seeds"
    );

    // A network given no seeds has an empty list, not the nodes heard from.
    let pages = pages_with_seeds(&mined.node.keeper, Vec::new());
    let (body, listed) = page(&pages);
    assert!(
        listed.is_empty() && body.trim() == "[]",
        "with no seeds the page says {}, want an empty list",
        body.trim()
    );
}
