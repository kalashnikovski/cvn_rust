//! From `own_address_test.go`: the part of `TestANodeDoesNotTreatItselfAsAPeer`
//! that goes through the sources of a pass. The rest is in
//! `tests\go_standing\own_address.rs`.

use std::time::Instant;

use cvn_net::own::OwnHosts;
use cvn_net::params::NetParams;
use cvn_net::sync::Sources;

use crate::common::{Where, sync_url_of};

/// Seen on the development network (18 November 2026): every seed, started
/// with the list of all six seeds, treated its own address as a seventh node.
/// It pinged itself, sent itself blocks, and every minute or two logged that
/// it had stopped hearing from itself. A node now knows its own addresses and
/// leaves them out.
///
/// Go: `TestANodeDoesNotTreatItselfAsAPeer`. This is the part about sources:
/// `skipSeedOnThisMachine` for the node's own download address and another
/// seed's, and the walk through `syncSourceTiers()` to see that the node's own
/// address is not among the places it downloads blocks from.
/// `skipSeedOnThisMachine` is `OwnHosts::is_own_sync_url` (and Go's
/// `WindowsSelfSkipHost`, which a test sets to nothing).
#[test]
fn a_node_does_not_treat_itself_as_a_peer_the_part_about_sources() {
    let params = NetParams::devnet();
    const MINE: &str = "203.0.113.7"; // documentation addresses
    const OTHER: &str = "203.0.113.8";
    let mut own = OwnHosts::new("");
    own.note(MINE);
    let skip = |endpoint: &str| own.is_own_sync_url(endpoint, params.sync_port);

    // Given a list of seeds that includes itself, the node contacts the others only.
    assert!(
        skip(&sync_url_of(MINE)) && !skip(&sync_url_of(OTHER)),
        "the node would download blocks from itself, or would not from another seed"
    );
    let mut around = Where::new();
    around.seed_urls = vec![sync_url_of(MINE), sync_url_of(OTHER)];
    around.skip_on_this_machine = Box::new(skip);
    for tier in around.tiers(&Sources::new(), Instant::now()) {
        for endpoint in tier {
            assert!(
                !endpoint.contains(MINE),
                "the node's own address {endpoint} is among the places it downloads blocks from"
            );
        }
    }
}
