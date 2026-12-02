//! Translated from `own_address_test.go`.

use cvn_net::hosts::join_host_port;
use cvn_net::known::{KnownNodes, gossip_address, sync_url};
use cvn_net::own::OwnHosts;
use cvn_net::params::NetParams;

// Seen on the development network (18 November 2026): every seed, started
// with the list of all six seeds, treated its own address as a seventh node.
// It pinged itself, sent itself blocks, and every minute or two logged that
// it had stopped hearing from itself. A node now knows its own addresses and
// leaves them out.
//
// Translated in part. Left out, because they need something not ported (the
// places a node downloads blocks from, and the choice of them in tiers):
// `skipSeedOnThisMachine` for the node's own download address and another
// seed's, and the walk through `syncSourceTiers()` to see that the node's own
// address is not among the places it downloads blocks from.
/// Go: `TestANodeDoesNotTreatItselfAsAPeer`.
#[test]
fn a_node_does_not_treat_itself_as_a_peer() {
    let params = NetParams::devnet();
    const MINE: &str = "203.0.113.7"; // documentation addresses
    const OTHER: &str = "203.0.113.8";
    let mut own = OwnHosts::new("");
    own.note(MINE);

    assert!(
        own.is_own_host(MINE) && !own.is_own_host(OTHER),
        "the machine's own address was not told apart from another's"
    );
    let gossip = |host: &str| gossip_address(host, params.gossip_port);
    assert!(
        own.is_own_gossip_address(&gossip(MINE), params.gossip_port)
            && !own.is_own_gossip_address(&gossip(OTHER), params.gossip_port),
        "the node's own address for other nodes was not recognised"
    );
    // Another program on the same machine, on another port, is not this node.
    assert!(
        !own.is_own_gossip_address(&join_host_port(MINE, "9"), params.gossip_port),
        "a different port on this machine was taken for this node"
    );
    assert!(
        own.is_own_sync_url(&sync_url(MINE, params.sync_port), params.sync_port)
            && !own.is_own_sync_url(&sync_url(OTHER, params.sync_port), params.sync_port),
        "the node's own block-download address was not recognised"
    );
    // The loopback address is never counted: tests and other local programs use it.
    own.note("127.0.0.1");
    assert!(
        !own.is_own_host("127.0.0.1")
            && !own.is_own_sync_url(
                &format!("http://127.0.0.1:{}", params.sync_port),
                params.sync_port
            ),
        "the loopback address was counted as this node"
    );
    for nonsense in ["", "not an address", "example.org:28080"] {
        assert!(
            !own.is_own_host(nonsense)
                && !own.is_own_gossip_address(nonsense, params.gossip_port)
                && !own.is_own_sync_url(nonsense, params.sync_port),
            "{nonsense:?} was taken for this node"
        );
    }

    // Given a list of seeds that includes itself, the node contacts the others only.
    // (Go: Params.SeedHosts = []string{mine, other}; the seeds are called on
    // the port nodes call each other on.)
    let seeds = vec![gossip(MINE), gossip(OTHER)];
    let contacted = KnownNodes::new()
        .seeds_and_known(&seeds, |address| {
            own.is_own_gossip_address(address, params.gossip_port)
        })
        .join(" ");
    assert!(
        !contacted.contains(MINE) && contacted.contains(OTHER),
        "nodes to contact: {contacted:?}; want the other seed and not this node"
    );
    // Go: skipSeedOnThisMachine(syncURL(mine)) and (syncURL(other)): needs
    // the places a node downloads blocks from, which are not ported.
    // Go: for every tier of syncSourceTiers(), no endpoint holds `mine`:
    // needs the same.
}

// The addresses of the machine's own network interfaces count without
// anyone having to say so: that is the case of a server with a public address.
//
// Go reads the interfaces with `net.InterfaceAddrs`, the first time the node
// is asked. The Rust node reads them when it is told to
// (`note_interface_addresses`), and the test lists them again with the same
// library the node uses (`netdev`), which is the only way to list them that
// Rust has. Go skips the test where the machine has no address but loopback
// and where the interfaces cannot be listed; so does this one.
/// Go: `TestInterfaceAddressesAreOwn`.
#[test]
fn interface_addresses_are_own() {
    let mut own = OwnHosts::new("");
    own.note_interface_addresses();
    let mut found = false;
    for interface in netdev::get_interfaces() {
        let addresses = interface
            .ipv4
            .iter()
            .map(|net| std::net::IpAddr::V4(net.addr()))
            .chain(
                interface
                    .ipv6
                    .iter()
                    .map(|net| std::net::IpAddr::V6(net.addr())),
            );
        for ip in addresses {
            if ip.is_loopback() || ip.is_unspecified() {
                continue;
            }
            found = true;
            assert!(
                own.is_own_host(&ip.to_string()),
                "interface address {ip} was not recognised as this machine's own"
            );
        }
    }
    if !found {
        eprintln!("skipped: this machine has no address other than loopback");
    }
}
