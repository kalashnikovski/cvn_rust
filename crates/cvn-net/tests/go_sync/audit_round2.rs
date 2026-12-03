//! From `audit_round2_test.go`: `TestSeedsAreAskedBeforeStrangers`.

use std::time::{Duration, Instant};

use cvn_net::known::gossip_address;
use cvn_net::params::NetParams;
use cvn_net::sync::{Probed, Sources};

use crate::common::{Where, claim, sync_url_of};

/// Round 2 finding: strangers who had merely connected were asked before the
/// seeds. A few of them, each claiming enormous work, could take turns being
/// asked and keep a node from ever asking a seed.
///
/// Go: `TestSeedsAreAskedBeforeStrangers`.
#[test]
fn seeds_are_asked_before_strangers() {
    let net = NetParams::devnet();
    let sources = Sources::new();
    let now = Instant::now();
    let seed = sync_url_of("10.0.0.1");
    let stranger = sync_url_of("10.0.0.9");
    let mut around = Where::new();
    around.seed_urls = vec![seed.clone()];
    around.heard = vec![(gossip_address("10.0.0.9", net.gossip_port), now)];

    let claims = std::cell::RefCell::new(std::collections::HashMap::from([
        (seed.clone(), 110i64),
        (stranger.clone(), 900000i64),
    ]));
    let probe = |gateway: &str| -> Probed {
        match claims.borrow().get(gateway) {
            Some(height) => claim(*height, Duration::ZERO),
            None => claim(0, Duration::ZERO),
        }
    };
    let our_work = 100 * 1000;

    let tiers = around.tiers(&sources, now);
    let (chosen, height) = sources.choose(&tiers, 100, our_work, now, probe);
    assert!(
        chosen == seed && height == 110,
        "with a seed ahead of us, the node chose {chosen:?} (claiming #{height}); want the seed"
    );
    // Only when no seed claims anything better is a stranger asked.
    claims.borrow_mut().insert(seed.clone(), 100);
    let tiers = around.tiers(&sources, now);
    let (chosen, _) = sources.choose(&tiers, 100, our_work, now, probe);
    assert_eq!(
        chosen, stranger,
        "with the seed no further on than us, the node chose {chosen:?}; want the stranger"
    );
    // And once it has been set aside, nobody.
    sources.set_aside(&stranger, "test", now);
    let tiers = around.tiers(&sources, now);
    let (chosen, _) = sources.choose(&tiers, 100, our_work, now, probe);
    assert_eq!(
        chosen, "",
        "with the stranger set aside, the node still chose {chosen:?}"
    );
}
