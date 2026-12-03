//! From `round7_recheck_test.go`: `TestRecheckSourcesThatWentAwayAreForgotten`.

use std::cell::RefCell;
use std::collections::HashMap;
use std::time::{Duration, Instant};

use cvn_net::sync::{Probed, SYNC_DELIVERED_KEPT, Sources};

use crate::common::{Where, claim, sync_url_of};

/// FINDING 1. A source that had once delivered a better chain was remembered
/// for good, and every remembered source is asked for its newest block at the
/// start of every pass, one after another. Eight that had gone away cost a
/// pass sixteen seconds before it looked at anyone else, and the list only
/// grew. Now the list is short, a source leaves it after a day, and one that
/// does not answer leaves it at once.
///
/// Go: `TestRecheckSourcesThatWentAwayAreForgotten`. The moment of the test
/// is handed in: it is a moment well after the start of the machine's clock,
/// so that "two days ago" can be a moment before it.
#[test]
fn recheck_sources_that_went_away_are_forgotten() {
    let sources = Sources::new();
    let seed = sync_url_of("10.9.0.1");
    let mut around = Where::new();
    around.seed_urls = vec![seed.clone()];
    let now = Instant::now() + Duration::from_secs(100 * 3600);
    let minutes = |count: u64| Duration::from_secs(60 * count);

    // Twenty nodes delivered, one a minute, the last a minute ago; one more
    // delivered two days ago; and the seed delivered just now.
    const DELIVERED: u64 = 20;
    for i in 1..=DELIVERED {
        sources.note_delivered(&sync_url_of(&format!("10.9.1.{i}")), now - minutes(i));
    }
    let long_ago = sync_url_of("10.9.2.1");
    sources.note_delivered(&long_ago, now - Duration::from_secs(48 * 3600));
    sources.note_delivered(&seed, now);

    // All of them have gone away: none answers.
    let asked: RefCell<HashMap<String, i64>> = RefCell::new(HashMap::new());
    let silent = |gateway: &str| -> Probed {
        *asked.borrow_mut().entry(gateway.to_string()).or_insert(0) += 1;
        claim(0, Duration::ZERO)
    };
    let our_work = 100 * 1000;

    let tiers = around.tiers(&sources, now);
    let (chosen, _) = sources.choose(&tiers, 100, our_work, now, silent);
    assert_eq!(chosen, "", "{chosen:?} was chosen, and no node answered");
    let times = |asked: &RefCell<HashMap<String, i64>>, source: &str| {
        asked.borrow().get(source).copied().unwrap_or(0)
    };
    assert_eq!(
        times(&asked, &seed),
        1,
        "the seed was asked {} times, want once",
        times(&asked, &seed)
    );
    assert_eq!(
        times(&asked, &long_ago),
        0,
        "a source that last delivered two days ago was still asked"
    );
    let others = asked.borrow().len() - 1;
    assert!(
        others <= SYNC_DELIVERED_KEPT,
        "{others} remembered sources were asked in one pass; no more than {SYNC_DELIVERED_KEPT} are kept"
    );
    for i in 1..=SYNC_DELIVERED_KEPT {
        let recent = sync_url_of(&format!("10.9.1.{i}"));
        assert_eq!(
            times(&asked, &recent),
            1,
            "{recent}, among the {SYNC_DELIVERED_KEPT} that delivered most recently, was asked {} times, want once",
            times(&asked, &recent)
        );
    }

    // None answered, so none is asked again. The seed always is.
    asked.borrow_mut().clear();
    let tiers = around.tiers(&sources, now);
    sources.choose(&tiers, 100, our_work, now, silent);
    assert!(
        asked.borrow().len() == 1 && times(&asked, &seed) == 1,
        "on the next pass {} sources were asked ({:?}); only the seed should be, the others did not answer last time",
        asked.borrow().len(),
        asked.borrow()
    );
    let remembered = sources.remembered_for_delivering().len();
    assert_eq!(
        remembered, 0,
        "{remembered} sources that did not answer are still remembered"
    );

    // One that does answer stays, though it has nothing new this time.
    let stays = sync_url_of("10.9.3.1");
    sources.note_delivered(&stays, now);
    let answers_but_has_nothing_new = |gateway: &str| -> Probed {
        if gateway == stays {
            claim(100, Duration::ZERO)
        } else {
            claim(0, Duration::ZERO)
        }
    };
    let tiers = around.tiers(&sources, now);
    sources.choose(&tiers, 100, our_work, now, answers_but_has_nothing_new);
    assert!(
        sources.remembered_for_delivering().contains(&stays),
        "a source that answered, with nothing new, was forgotten"
    );
}
