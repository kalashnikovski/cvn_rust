//! Translated, in part, from `round12_fixes_test.go`: the tests about how a
//! node reads and names addresses.
//!
//! Left out whole, because they need something not ported:
//!
//! - `TestAFullListOfNodesHeardFromNeverLosesASeedAndStillTakesANewNode`: the
//!   list of nodes heard from (`ActivePeerMap`, `noteHeardFrom`) and a chain.
//! - `TestManyAddressesOfOneIPv6SubnetAreHeldToOneAddresssAnnouncedBlocks`:
//!   the handling of announced blocks (`handleBlockAnnouncement`) on a
//!   connection.
//! - `TestAtMostEightCallsBackAreUnderWayAtOnceAndNeverToThisNodeItself`: the
//!   calls back to nodes (`considerCallingBack`), and private nodes. The test
//!   notes an address as the node's own only to set the case up.
//! - `TestTheListANodePassesOnIsInOrderAfterTheSeedsAndHoldsNoMoreThanTheLimit`:
//!   the list of nodes heard from and the list a node passes on
//!   (`peersToPassOn`).
//! - `TestOnlySoManyNodesThatMerelyConnectedAreAskedInOnePass`: the sources
//!   blocks are downloaded from (`syncSourceTiers`).
//! - `TestAnAnswerAboutBlocksFromANamedNodeKeepsAPrivateNodeToIt`: private
//!   nodes and the places blocks are downloaded from.
//! - `TestTwoSeedsSettleWhatAPrivateNodeDownloaded`: private nodes and the
//!   first download of a chain.
//!
//! The others of that file are not about what a node holds against or knows
//! of addresses, and are not in this folder.

use cvn_net::hosts::{limit_key, listed_peer_address};
use cvn_net::params::NetParams;

use crate::common::{a_standing, now};

// An entry of another node's list is taken only at the network's own port,
// and written one way. A list from a stranger could name any port of any
// machine, and the same node in four spellings, and each of those counted as
// another node on the lists (outside review, round 12, finding 6). A name in
// place of a number is taken only when it is a seed's.
//
// Translated in part. Left out: what `isTrustedAddress` says of an address
// (the seeds are trusted at the network's two ports and at no other, and a
// node the owner named as the owner wrote it and at the network's port). That
// belongs to private nodes, which are not ported. The reading of a list entry
// is `listed_peer_address`; the seeds are handed to it as a function, as the
// test sets `Params.SeedHosts`.
/// Go: `TestAnEntryOfAnotherNodesListIsTakenOnlyAtTheNetworksPortAndWrittenOneWay`.
#[test]
fn an_entry_of_another_nodes_list_is_taken_only_at_the_networks_port_and_written_one_way() {
    let params = NetParams::devnet();
    let long_seed = format!("{}.example", "s".repeat(260));
    let seed_hosts = ["203.0.113.5", "seed-two.example", long_seed.as_str()];
    let is_seed_host = |host: &str| seed_hosts.contains(&host);
    let p = params.gossip_port.to_string();
    let listed = |text: &str| {
        listed_peer_address(text, params.gossip_port, false, |host| is_seed_host(host))
    };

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
        format!("198.51.100.7:{}", params.sync_port),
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

    // Go: a seed is trusted at the network's two ports and not at any other
    // (isTrustedAddress on "203.0.113.5:" + gossip port, "+ sync port",
    // "http://203.0.113.5:" + sync port, and not on "203.0.113.5:22"): needs
    // private nodes, which are not ported.
    // Go: a node the owner named is trusted as written, and at the network's
    // port, and its machine at port 22 is not (operatorSyncSources and
    // isTrustedAddress): needs the same.
}

// The limits on an address are kept by its first 64 bits when it is IPv6.
// Whoever has one such address has billions of others that share those bits,
// and each was a new address to every limit: of connections, of messages, of
// announced blocks, and of refusal (outside review, round 12, finding 8).
/// Go: `TestTheLimitsOnAnAddressAreKeptByItsFirst64BitsWhenItIsIPv6`.
#[test]
fn the_limits_on_an_address_are_kept_by_its_first_64_bits_when_it_is_ipv6() {
    for (address, want) in [
        ("198.51.100.7", "198.51.100.7"),
        ("::ffff:198.51.100.7", "198.51.100.7"),
        ("some-name.example", "some-name.example"),
    ] {
        let got = limit_key(address);
        assert_eq!(
            got, want,
            "the limits on {address} are kept by {got:?}; want {want:?}"
        );
    }
    let one = limit_key("2001:db8:1:2::7");
    let same = limit_key("2001:db8:1:2:aaaa:bbbb:cccc:dddd");
    let other = limit_key("2001:db8:1:3::7");
    assert_eq!(
        one, same,
        "two addresses of one /64 are kept by {one:?} and {same:?}; want one name"
    );
    assert_ne!(
        one, other,
        "addresses of two /64s are both kept by {one:?}; want two names"
    );

    // A refusal reaches the whole /64, and no other.
    let mut standing = a_standing();
    let now = now();
    standing.ban("2001:db8:1:2::7", "test", now);
    assert!(
        standing.is_refused("2001:db8:1:2::99", now),
        "another address of a /64 that was refused is not refused"
    );
    assert!(
        !standing.is_refused("2001:db8:1:3::7", now),
        "an address of another /64 is refused"
    );
}
