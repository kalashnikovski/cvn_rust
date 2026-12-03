//! Translated from `after_a_cut_test.go`, the test about how long a node that
//! could not be called is left alone.

use std::time::Duration;

use cvn_net::known::gossip_address;
use cvn_net::uplink::{RETRY_A_SEED, RETRY_AFTER_FAILURE, Uplinks};

use crate::common::{a_privacy, net_with};

/// A seed that could not be called is tried again after twenty seconds. A
/// stranger that could not be called is most likely behind a router and is
/// left alone for two minutes. The seeds used to wait the two minutes too:
/// a miner whose line had been down sat out the rest of them after the line
/// came back, with no connection to any seed.
///
/// Go: `TestASeedThatCouldNotBeCalledIsTriedAgainSoonerThanAStranger`. In
/// full. Go's `relayRetryWait(address)` is the wait for the answer to whether
/// the address is a seed's or one the owner named; here that is
/// `Uplinks::retry_wait` handed the node's own `is_trusted_address`, which is
/// how `Mesh::run_uplink` makes it.
#[test]
fn a_seed_that_could_not_be_called_is_tried_again_sooner_than_a_stranger() {
    let net = net_with(&["203.0.113.5"]);
    let privacy = a_privacy(&net, &[], false);
    let wait_for = |address: &str| Uplinks::retry_wait(privacy.is_trusted_address(address));
    let seed = gossip_address("203.0.113.5", net.gossip_port);
    let got = wait_for(&seed);
    assert_eq!(
        got, RETRY_A_SEED,
        "a seed that could not be called is tried again after {got:?}; want {RETRY_A_SEED:?}"
    );
    let got = wait_for(&format!("198.51.100.9:{}", net.gossip_port));
    assert_eq!(
        got, RETRY_AFTER_FAILURE,
        "a stranger that could not be called is tried again after {got:?}; want {RETRY_AFTER_FAILURE:?}"
    );
    // A seed's machine at another port is not the seed.
    let got = wait_for("203.0.113.5:1");
    assert_eq!(
        got, RETRY_AFTER_FAILURE,
        "another port of a seed's machine is tried again after {got:?}; want {RETRY_AFTER_FAILURE:?}"
    );
    assert!(
        RETRY_A_SEED < RETRY_AFTER_FAILURE && RETRY_A_SEED >= Duration::from_secs(10),
        "the wait for a seed is {RETRY_A_SEED:?}; want well under {RETRY_AFTER_FAILURE:?} and no shorter than the manager's own round of 10s"
    );
}
