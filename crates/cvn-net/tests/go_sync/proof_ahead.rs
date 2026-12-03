//! From `proof_ahead_test.go`: `TestTheSeedThatAnswersSoonestIsChosen`.

use std::time::{Duration, Instant};

use cvn_net::sync::{Probed, Sources};

use crate::common::{Where, claim, sync_url_of};

/// From the Linux check on a server in London: every seed held the same
/// chain, and the node downloaded all of it from Singapore, the first in the
/// list, both times. Among seeds that claim the same work the one that
/// answers soonest is chosen. A seed with more work is still chosen over a
/// nearer one with less.
///
/// Go: `TestTheSeedThatAnswersSoonestIsChosen`.
#[test]
fn the_seed_that_answers_soonest_is_chosen() {
    let sources = Sources::new();
    let (far, near, middling) = (
        sync_url_of("10.0.0.1"),
        sync_url_of("10.0.0.2"),
        sync_url_of("10.0.0.3"),
    );
    let mut around = Where::new();
    around.seed_urls = vec![far.clone(), near.clone(), middling.clone()];

    let takes = std::collections::HashMap::from([
        (far.clone(), Duration::from_millis(120)),
        (near.clone(), Duration::from_millis(5)),
        (middling.clone(), Duration::from_millis(50)),
    ]);
    let claims = std::cell::RefCell::new(std::collections::HashMap::from([
        (far.clone(), 110i64),
        (near.clone(), 110),
        (middling.clone(), 110),
    ]));
    // The answer takes as long as the node takes to give it, and the choice
    // is told how long that was.
    let probe = |gateway: &str| -> Probed {
        let Some(height) = claims.borrow().get(gateway).copied() else {
            return claim(0, Duration::ZERO);
        };
        let began = Instant::now();
        std::thread::sleep(takes[gateway]);
        claim(height, began.elapsed())
    };
    let our_work = 100 * 1000;
    let choose = || {
        let now = Instant::now();
        let tiers = around.tiers(&sources, now);
        sources.choose(&tiers, 100, our_work, now, probe)
    };

    let (chosen, height) = choose();
    assert!(
        chosen == near && height == 110,
        "with three seeds on the same chain the node chose {chosen:?}; want the one that answered soonest, {near:?}"
    );
    // The far one is a block ahead: more work wins, however slow.
    claims.borrow_mut().insert(far.clone(), 111);
    let (chosen, height) = choose();
    assert!(
        chosen == far && height == 111,
        "with the far seed ahead the node chose {chosen:?} (claiming #{height}); want the far seed"
    );
    // The near one has nothing better than ours: it is not chosen for being near.
    claims.borrow_mut().insert(far.clone(), 110);
    claims.borrow_mut().insert(near.clone(), 100);
    let (chosen, _) = choose();
    assert_eq!(
        chosen, middling,
        "with the nearest seed no further on than us the node chose {chosen:?}; want {middling:?}"
    );
}
