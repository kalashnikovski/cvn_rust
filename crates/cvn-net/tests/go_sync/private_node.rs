//! From `private_node_test.go`: the part of
//! `TestAPrivateNodeCallsTheSeedsAndNoOtherNodeUntilTheSeedsGoQuiet` that
//! goes through the sources of a pass. The rest is in
//! `tests\go_private\private_node.rs`. Of what that file left out, the which
//! error a refused call gave (`errPrivateNodeDoesNotCall`) is not about
//! sources, and is still left out: `Mesh::dial` gives nothing, and does not
//! say why.

use std::time::Instant;

use cvn_net::known::{KnownNodes, gossip_address};
use cvn_net::moment::{Moment, SECOND};
use cvn_net::params::NetParams;
use cvn_net::private::{Neighbours, PRIVATE_FALLBACK_AFTER, Privacy};
use cvn_net::sync::Sources;

use crate::common::{Where, sync_url_of};

/// Whether any download address of any kind of source is of a host.
fn somewhere_among(tiers: &[Vec<String>], host: &str) -> bool {
    tiers
        .iter()
        .any(|tier| tier.iter().any(|source| source.contains(host)))
}

/// A private node opens connections to the seeds and to the nodes its owner
/// named, and to no other: a node it connects to learns its address. When no
/// seed has answered for a minute and a half it may call the others too, until one
/// answers again. A seed's machine at a port that is not the network's is not
/// the seed. A public node may call anyone, and so may a private node on a
/// network with no seeds whose owner named no node; where its owner did name
/// one, it keeps to that.
///
/// Go: `TestAPrivateNodeCallsTheSeedsAndNoOtherNodeUntilTheSeedsGoQuiet`. This
/// is the part about sources: that a node heard from lately is a download
/// source for a public node only (`syncSourceTiers`, twice). The calls the Go
/// test makes between the two looks are made here, with nothing checked of
/// them (they are checked in `go_private\private_node.rs`).
#[test]
fn a_private_node_calls_the_seeds_and_no_other_node_until_the_seeds_go_quiet_the_part_about_sources()
 {
    let mut net = NetParams::devnet();
    net.seed_hosts = vec!["203.0.113.5".to_string()];
    let named = "http://198.51.100.20:28081".to_string();
    let mut owner_named: Vec<String> = net
        .seed_hosts
        .iter()
        .map(|host| gossip_address(host, net.gossip_port))
        .collect();
    owner_named.push(named.clone());
    let privacy = Privacy::new(net.clone(), "", owner_named);
    privacy.set_private(true, Moment::now());
    let neighbours = Neighbours::new(privacy, KnownNodes::new());
    const SEED: &str = "203.0.113.5:28080";
    const OTHER: &str = "198.51.100.7:28080";
    let seed_url = sync_url_of("203.0.113.5");

    // What the node would tell the choosing of sources at this moment.
    let neighbours = &neighbours;
    let tiers = |sources: &Sources, heard: &[(String, Instant)]| {
        let mut around = Where::new();
        around.operator = vec![named.clone()];
        around.seed_urls = vec![seed_url.clone()];
        around.heard = heard.to_vec();
        around.may_call = Box::new(|address| neighbours.may_call(address));
        let seeds = vec![named.clone(), seed_url.clone()];
        let sync_port = net.sync_port;
        around.known_gateways = Box::new(move |_| {
            neighbours
                .known
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .http_gateways(&seeds, sync_port, |address| neighbours.may_call(address))
        });
        around.has_answered =
            Box::new(|address| neighbours.privacy.peer_has_answered(address, Moment::now()));
        around.tiers(sources, Instant::now())
    };
    let sources = Sources::new();

    // A node heard from lately is a download source for a public node only.
    let heard = vec![(OTHER.to_string(), Instant::now())];
    let private_tiers = tiers(&sources, &heard);
    for tier in &private_tiers {
        for source in tier {
            assert!(
                !source.contains("198.51.100.7"),
                "a private node would download from {source}"
            );
        }
    }

    // Nor from a node it remembers from an earlier day, and then the seeds
    // go quiet, and an answer from another node, and from a seed.
    neighbours.remember_reachable_peer(OTHER);
    neighbours
        .privacy
        .count_seed_silence_from(Moment::now().plus(-PRIVATE_FALLBACK_AFTER - SECOND));
    neighbours.note_answer_from(OTHER);
    neighbours.note_answer_from(SEED);

    neighbours.privacy.set_private(false, Moment::now());
    let public_tiers = tiers(&sources, &heard);
    assert!(
        somewhere_among(&public_tiers, "198.51.100.7"),
        "a public node does not count a node heard from lately among its download sources"
    );
}
