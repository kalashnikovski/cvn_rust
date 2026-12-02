//! Translated, in part, from round13_fixes_test.go:
//! `TestTheTablesKeptForAddressesHaveALimit`.
//!
//! The Go test is about two tables kept for addresses. Only the second is
//! carried over: the table of allowances of messages (`IPTokensMap`,
//! `GetIPRateLimiter`, `ipLimitersKept` and `sharedLimiter`, which are
//! `RateLimiters` here). Left out is the first, the count of points against
//! addresses that send malformed messages (`IPMalformedTrack`,
//! `flagMalformedIP`, `faultCountsKept`): it is not ported.
//!
//! Go's `GetIPRateLimiter` hands out the allowance itself, and the test sets
//! the time of last use of each by hand and compares what it was given with
//! `sharedLimiter` by identity. `RateLimiters::allow` says only whether a
//! message is within an allowance, so:
//!
//! - time is an `Instant` the test moves by hand, in place of `time.Now()` and
//!   the times of last use that Go sets;
//! - "was given the shared allowance" is seen in what the allowance does: the
//!   table does not grow (`kept`), and addresses that came when the table was
//!   full are held to one allowance between them, which an allowance of their
//!   own would not do;
//! - "was given an allowance of its own" is seen in the table growing.

use std::time::{Duration, Instant};

use cvn_net::room::{LIMITERS_KEPT, RateLimiters};

// The count of points and the table of allowances each have a limit. They
// had none between one clearing out and the next (finding 5).
/// Go: `TestTheTablesKeptForAddressesHaveALimit`.
#[test]
fn the_tables_kept_for_addresses_have_a_limit() {
    let start = Instant::now();
    let mut limiters = RateLimiters::for_messages(start);

    for i in 0..LIMITERS_KEPT {
        limiters.allow(&format!("address-{i}"), start);
    }
    assert_eq!(
        limiters.kept(),
        LIMITERS_KEPT,
        "set-up: the table should be full"
    );
    // With the table full a new address is given the shared allowance. That
    // allowance holds fifty at once, and the table does not grow. Fifty new
    // addresses, each with a message, use it up; with an allowance of its own
    // an address would have fifty to itself.
    assert!(
        limiters.allow("one too many", start),
        "with the table full a new address was refused its first message"
    );
    for i in 1..50 {
        assert!(
            limiters.allow(&format!("too many {i}"), start),
            "the shared allowance ran out after {i} messages; want fifty"
        );
    }
    assert!(
        !limiters.allow("one more still", start),
        "with the table full a new address was given an allowance of its own; want the shared one"
    );
    let kept = limiters.kept();
    assert!(
        kept <= LIMITERS_KEPT,
        "{kept} allowances are kept; want at most {LIMITERS_KEPT}"
    );
    // Those not used for a minute give way, once the second between two
    // clearings has passed. (Go sets the time of last use two minutes back and
    // the time of the last clearing to nought; here the clock moves ahead by
    // two minutes.)
    let later = start + Duration::from_secs(120);
    assert!(
        limiters.allow("after the clearing", later),
        "with every allowance unused for two minutes a new address was refused"
    );
    assert_eq!(
        limiters.kept(),
        1,
        "with every allowance unused for two minutes a new address was still given the shared one: the table holds {} allowances, want only its own",
        limiters.kept()
    );
}
