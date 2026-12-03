//! From `round13_fixes_test.go`: the part of
//! `TestAnAddressThatIsShutOutEarnsNothingAndIsAskedNothing` that goes
//! through the sources of a pass. The rest is in
//! `tests\go_standing\round13_fixes.rs`, except that a transfer posted to the
//! page of the sync server is answered 403 from a shut-out address, which
//! needs the server and is not translated anywhere.

use std::time::Instant;

use cvn_net::moment::Moment;
use cvn_net::params::NetParams;
use cvn_net::standing::{Standing, never_refused_keys};
use cvn_net::sync::Sources;

use crate::common::{Where, sync_url_of};

/// An address that is shut out earns no good record, is not chosen to
/// download from, and has nothing taken from it at the page that takes
/// transfers (finding 11).
///
/// Go: `TestAnAddressThatIsShutOutEarnsNothingAndIsAskedNothing`. This is the
/// part about sources: of a shut-out address and another, `notShutOut` leaves
/// the other only. In Rust that is done inside `Sources::tiers`, on the nodes
/// that delivered before: both are made so, and the kind of source they come
/// in is read.
#[test]
fn an_address_that_is_shut_out_earns_nothing_and_is_asked_nothing_the_part_about_sources() {
    const SHUT_OUT: &str = "203.0.113.181";
    const OTHER: &str = "203.0.113.182";
    let net = NetParams::devnet();
    let never_refused = never_refused_keys(&net.seed_hosts, &[]);
    let mut standing = Standing::new(move |key| never_refused.contains(key));
    let now = Moment::now();
    standing.ban(SHUT_OUT, "was shut out for this test", now);
    assert!(
        standing.is_refused(SHUT_OUT, now),
        "set-up: the address is not shut out"
    );

    let sources = Sources::new();
    let at = Instant::now();
    sources.note_delivered(&sync_url_of(SHUT_OUT), at);
    sources.note_delivered(&sync_url_of(OTHER), at);
    let mut around = Where::new();
    around.is_refused = Box::new(|host| standing.is_refused(host, now));
    let tiers = around.tiers(&sources, at);
    let kept = &tiers[1];
    assert!(
        kept.len() == 1 && kept[0] == sync_url_of(OTHER),
        "of a shut-out address and another, {kept:?} may be downloaded from; want the other only"
    );
}
