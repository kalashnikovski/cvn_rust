//! Translated from `audit_round2_test.go`: the one test about the tables of
//! addresses. The others of that file are not about them.

use std::time::{Duration, Instant};

use cvn_net::room::RateLimiters;

use crate::common::{a_standing, now};

// Round 2 finding: tables of addresses that had connected, been refused or
// been rate-limited were never emptied.
//
// Go goes through all the tables with one call (`pruneNetworkTables`). Here
// the refusals, the good records and the points are `Standing::prune`, and
// the allowances are `RateLimiters::forget_idle`, and the test calls both.
// Go puts two allowances in the table by hand, one last used two hours ago
// and one now. Here they are made by asking for them at those two moments,
// and "kept" is seen in what the table does: of the two, the one asked for
// again at the later moment is the one that was kept if the table still has
// one and does not grow when it is asked for.
/// Go: `TestOldEntriesAreForgotten`.
#[test]
fn old_entries_are_forgotten() {
    let mut standing = a_standing();
    let at = now();
    standing.set_refused_until("203.0.113.1", at.plus(-60 * cvn_net::moment::SECOND));
    standing.set_refused_until("203.0.113.2", at.plus(cvn_net::moment::HOUR));
    standing.set_faults("203.0.113.3", 4);
    let idle_since = Instant::now();
    let moment = idle_since + Duration::from_secs(2 * 60 * 60);
    let mut limiters = RateLimiters::for_messages(idle_since);
    limiters.allow("203.0.113.4", idle_since);
    limiters.allow("203.0.113.5", moment);
    assert_eq!(limiters.kept(), 2, "set-up: the table holds two allowances");

    // Go: pruneNetworkTables(now)
    standing.prune(at);
    limiters.forget_idle(moment);

    assert!(
        !standing.is_refused("203.0.113.1", at) && standing.is_refused("203.0.113.2", at),
        "an expired refusal was kept, or a current one dropped"
    );
    let expired_kept = standing.refusals().contains_key("203.0.113.1");
    let count_kept = standing.faults().contains_key("203.0.113.3");
    // The table of allowances holds one. Asking for the active one again
    // leaves the table as it is (it was kept); asking for the idle one makes
    // a new allowance (it was not).
    let kept = limiters.kept();
    limiters.allow("203.0.113.5", moment);
    let active_kept = limiters.kept() == kept;
    limiters.allow("203.0.113.4", moment);
    let idle_kept = limiters.kept() == kept;
    assert!(
        !expired_kept && !count_kept && !idle_kept && active_kept,
        "kept: expired refusal {expired_kept}, old count {count_kept}, idle limit {idle_kept}; active limit kept {active_kept}"
    );
    assert_eq!(
        kept, 1,
        "{kept} allowances were kept; want only the active one"
    );
}
