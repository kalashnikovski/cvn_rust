//! What a node remembers of addresses, exactly at each limit.
//!
//! These are not translated from Go tests, and not held to an answer of the
//! Go program. That program reads the machine's clock, so nothing can be
//! asked of it at an exact moment: its answers in `vectors/standing.json`
//! keep five seconds clear of every limit. Here the moment is handed in, so
//! each limit is tried to the nanosecond, or to the second where the Go
//! program counts in seconds. Every figure below was worked out by hand
//! from the Go code named beside it.

use std::time::{Duration, Instant};

use cvn_net::known::KnownNodes;
use cvn_net::moment::{HOUR, MINUTE, Moment, SECOND};
use cvn_net::places::{Places, Taken};
use cvn_net::room::RateLimiters;
use cvn_net::standing::{REFUSALS_KEPT, Said, Standing};

const BASE: i64 = 1_796_000_000;
const DAY: i64 = 24 * HOUR;

fn nobody_trusted() -> Standing {
    Standing::new(|_| false)
}

// Go: `peerIsBanned` asks `time.Now().Before(until)`, and
// `pruneNetworkTables` lets a refusal go when `now.After(until)`.
#[test]
fn a_refusal_ends_at_its_moment_and_is_forgotten_just_after() {
    let start = Moment::from_unix(BASE);
    let mut standing = nobody_trusted();
    standing.refuse("203.0.113.5", 5 * MINUTE, start);
    let ends = start.plus(5 * MINUTE);

    assert!(
        standing.is_refused("203.0.113.5", ends.plus(-1)),
        "a nanosecond before it ends"
    );
    assert!(
        !standing.is_refused("203.0.113.5", ends),
        "at the moment it ends"
    );

    standing.set_to_write(false, false);
    standing.prune(ends);
    assert_eq!(
        standing.refusals().len(),
        1,
        "gone through at the very moment it ends, it is kept"
    );
    assert!(!standing.refusals_to_write());
    standing.prune(ends.plus(1));
    assert!(
        standing.refusals().is_empty(),
        "gone through a nanosecond later, it is let go"
    );
    assert!(
        standing.refusals_to_write(),
        "the file is written again without it"
    );
}

// Go: `peerHasGoodRecord` asks `time.Since(at) < goodRecordLasts`, and
// `pruneGoodRecords` lets a record go when `now.Sub(at) >= goodRecordLasts`.
#[test]
fn a_good_record_lasts_a_day_less_a_moment() {
    let start = Moment::from_unix(BASE);
    let mut standing = nobody_trusted();
    standing.note_good_block_from("203.0.113.5", start);

    assert!(standing.has_good_record("203.0.113.5", start.plus(DAY - 1)));
    assert!(
        !standing.has_good_record("203.0.113.5", start.plus(DAY)),
        "a day later to the nanosecond"
    );

    standing.set_to_write(false, false);
    standing.prune(start.plus(DAY - 1));
    assert_eq!(standing.good_records().len(), 1);
    assert!(!standing.good_records_to_write());
    standing.prune(start.plus(DAY));
    assert!(standing.good_records().is_empty());
    assert!(standing.good_records_to_write());
}

// Go: `sayTrustedNodeKept` keeps silent while `now-last < 600`, both in
// whole seconds since 1970.
#[test]
fn the_owner_is_told_of_a_trusted_node_once_in_ten_minutes_to_the_second() {
    let start = Moment::from_unix(BASE);
    let mut standing = Standing::new(|_| true);
    let told =
        |standing: &mut Standing, at: Moment| standing.ban("207.148.67.11", "did something", at);

    assert!(matches!(
        told(&mut standing, start),
        Some(Said::TrustedNodeKept { .. })
    ));
    assert_eq!(told(&mut standing, start.plus(599 * SECOND)), None);
    // A nanosecond short of ten minutes is still the 599th second.
    assert_eq!(told(&mut standing, start.plus(600 * SECOND - 1)), None);
    assert!(
        told(&mut standing, start.plus(600 * SECOND)).is_some(),
        "ten minutes later to the second"
    );
    // And the ten minutes are counted afresh from there.
    assert_eq!(told(&mut standing, start.plus(1199 * SECOND)), None);
    assert!(told(&mut standing, start.plus(1200 * SECOND)).is_some());
    assert!(
        standing.refusals().is_empty(),
        "a trusted node is never refused"
    );
}

// Go: `loadRefusedPeers` passes over an entry unless `until.After(now)`, and
// cuts one down only if `until.After(longest)`, where longest is ten
// minutes from now.
#[test]
fn a_refusal_in_the_file_is_taken_from_the_second_after_now_to_ten_minutes_on() {
    let now = Moment::from_unix(BASE);
    let read = |until: i64| {
        let mut standing = nobody_trusted();
        let text = format!("[{{\"address\":\"203.0.113.5\",\"until\":{until}}}]");
        let taken = standing
            .take_refusals(text.as_bytes(), now)
            .expect("a list of refusals");
        let kept = standing
            .refusals()
            .get("203.0.113.5")
            .map(|until| until.unix());
        (taken, kept, standing.refusals_to_write())
    };
    // Ending at this very moment: passed over, and the file written again.
    assert_eq!(read(BASE), (0, None, true));
    // Ending a second from now: taken as it is, and the file left alone.
    assert_eq!(read(BASE + 1), (1, Some(BASE + 1), false));
    // Ending exactly ten minutes from now: taken as it is.
    assert_eq!(read(BASE + 600), (1, Some(BASE + 600), false));
    // A second more: cut down to ten minutes, and the file written again.
    assert_eq!(read(BASE + 601), (1, Some(BASE + 600), true));
}

// Go: `loadGoodRecords` takes a record dated ahead of the clock as earned
// now, and passes over one for which `now.Sub(at) >= goodRecordLasts`.
#[test]
fn a_good_record_in_the_file_is_taken_until_it_is_a_day_old() {
    let now = Moment::from_unix(BASE);
    let read = |at: i64| {
        let mut standing = nobody_trusted();
        let text = format!("[{{\"address\":\"203.0.113.5\",\"at\":{at}}}]");
        let taken = standing.take_good_records(text.as_bytes(), now);
        (
            taken,
            standing
                .good_records()
                .get("203.0.113.5")
                .map(|at| at.unix()),
        )
    };
    assert_eq!(read(BASE), (1, Some(BASE)));
    assert_eq!(
        read(BASE + 1),
        (1, Some(BASE)),
        "dated a second ahead: taken as earned now"
    );
    assert_eq!(read(BASE - 86_399), (1, Some(BASE - 86_399)));
    assert_eq!(read(BASE - 86_400), (0, None), "a day old to the second");
}

// Go: `loadPeerCache` passes over a node if `LastSeen > now+3600`, or if
// `now.Sub(lastSeen) > 30 days`; `rememberReachablePeer` writes a node's
// moment again only if `now-previous > 600`.
#[test]
fn a_known_node_is_kept_and_refreshed_at_the_limits_the_go_program_has() {
    let now = Moment::from_unix(BASE);
    const THIRTY_DAYS: i64 = 30 * 86_400;
    let read = |last_seen: i64| {
        let mut known = KnownNodes::new();
        let text = format!("[{{\"address\":\"203.0.113.5:28080\",\"last_seen\":{last_seen}}}]");
        known.take(text.as_bytes(), now).expect("a list of nodes");
        known.len()
    };
    assert_eq!(read(BASE + 3600), 1, "dated exactly an hour ahead");
    assert_eq!(
        read(BASE + 3601),
        0,
        "dated a second more than an hour ahead"
    );
    assert_eq!(
        read(BASE - THIRTY_DAYS),
        1,
        "reached exactly thirty days ago"
    );
    assert_eq!(
        read(BASE - THIRTY_DAYS - 1),
        0,
        "reached a second more than thirty days ago"
    );

    let remembered = |ago: i64| {
        let mut known = KnownNodes::new();
        known.set_last_seen("203.0.113.5:28080", BASE - ago);
        known.remember_reachable("203.0.113.5:28080", now);
        (known.sorted()[0].1, known.to_write())
    };
    assert_eq!(
        remembered(600),
        (BASE - 600, false),
        "reached exactly ten minutes ago: left as it is"
    );
    assert_eq!(
        remembered(601),
        (BASE, true),
        "a second more: written again"
    );
}

// Go: `takePooledPlace` turns an address away while
// `time.Since(tookAt[who]) < placeTakingEvery`, and forgets who took a
// place once `time.Since(at) >= placeTakingEvery`.
#[test]
fn an_address_may_take_anothers_place_again_two_minutes_later_to_the_nanosecond() {
    let now = Moment::from_unix(BASE);
    let has_record = |address: &str| address == "203.0.113.9";
    let full = |took_ago: i64| {
        let mut places: Places<u32> = Places::new(1);
        assert_eq!(
            places.take(1, "203.0.113.1", now.plus(-HOUR), has_record, |_| 0),
            Taken::Free
        );
        places.set_took_at("203.0.113.9", now.plus(-took_ago));
        places
    };

    let mut places = full(2 * MINUTE - 1);
    assert_eq!(
        places.take(2, "203.0.113.9", now, has_record, |_| 0),
        Taken::TurnedAway
    );

    let mut places = full(2 * MINUTE);
    places.set_took_at("203.0.113.7", now.plus(-2 * MINUTE));
    places.set_took_at("203.0.113.6", now.plus(-(2 * MINUTE - 1)));
    assert!(matches!(
        places.take(2, "203.0.113.9", now, has_record, |_| 0),
        Taken::InPlaceOf { connection: 1, .. }
    ));
    assert_eq!(
        places.took_lately(),
        ["203.0.113.6", "203.0.113.9"],
        "the one written down exactly two minutes ago is forgotten, the one a nanosecond less is kept"
    );
}

// Go: `pruneNetworkTables` lets an allowance go when
// `now.Sub(limiter.lastRefill) > 30*time.Minute`.
#[test]
fn an_allowance_unused_for_more_than_half_an_hour_is_let_go_when_the_tables_are_gone_through() {
    let start = Instant::now();
    let mut limiters = RateLimiters::for_messages(start);
    assert!(limiters.allow("203.0.113.5", start));
    assert!(limiters.allow("203.0.113.6", start + Duration::from_secs(60)));

    limiters.forget_idle(start + Duration::from_secs(30 * 60));
    assert_eq!(limiters.kept(), 2, "unused for exactly half an hour: kept");
    limiters.forget_idle(start + Duration::from_secs(30 * 60) + Duration::from_nanos(1));
    assert_eq!(
        limiters.kept(),
        1,
        "a nanosecond more: let go, and the other kept"
    );
}

// When the table of refusals is full, the one that ends soonest gives way.
// Where several end at the very same moment the Go program lets go of
// whichever its table happens to give first, which differs from run to
// run. Here it is always the one whose name comes first, so that a node
// does the same thing each time.
#[test]
fn of_refusals_that_end_at_the_same_moment_the_first_by_name_gives_way() {
    let now = Moment::from_unix(BASE);
    let mut standing = nobody_trusted();
    for n in 0..REFUSALS_KEPT {
        standing.set_refused_until(
            &format!("10.0.{}.{}", n >> 8, n & 255),
            now.plus(5 * MINUTE),
        );
    }
    standing.refuse("203.0.113.5", 10 * MINUTE, now);
    assert_eq!(standing.refusals().len(), REFUSALS_KEPT);
    assert!(!standing.refusals().contains_key("10.0.0.0"));
    assert!(standing.refusals().contains_key("10.0.0.1"));
    assert!(standing.is_refused("203.0.113.5", now));
}

// A private node asks nothing of a node that is not a seed: whoever it asks
// sees its address. Which addresses it may call is decided elsewhere and
// handed in. The Go answers were all given by a public node, which may call
// anyone, so this is tried here.
// Go: `cachedPeerHTTPGateways`, the lines about `mayCall`.
#[test]
fn a_node_asks_for_blocks_only_where_it_may_call() {
    let mut known = KnownNodes::new();
    for (n, address) in [
        "203.0.113.1:18080",
        "203.0.113.2:18080",
        "203.0.113.3:18080",
    ]
    .iter()
    .enumerate()
    {
        known.set_last_seen(address, BASE - n as i64);
    }
    assert_eq!(
        known.http_gateways(&[], 18081, |address| address != "203.0.113.2:18080"),
        ["http://203.0.113.1:18081", "http://203.0.113.3:18081"]
    );
    assert!(known.http_gateways(&[], 18081, |_| false).is_empty());
}
