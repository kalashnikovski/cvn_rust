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

use cvn_net::hosts::{limit_key, listed_peer_address, looks_like_limit_key};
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

// ---------------------------------------------------------------------------
// Odd things of the Go program that are mended in the Rust program
// ---------------------------------------------------------------------------
//
// Each test below holds one mend, by its number in `PARITY.md`. What the Go
// program does is said beside it; the figures were worked out by hand.

// Go: `minerAddressKey` hands the text to `net.ParseIP`, which takes no zone,
// so `fe80::1%eth0` is kept as it is written and counted for itself, and
// `fe80::1` is counted under `fe80::/64` (number 32). Mended: the zone is
// taken off. A link-local address (`fe80::/10`) is then counted under its
// whole address, since every machine of a local network shares its first
// 64 bits; any other IPv6 address is counted under its first 64 bits, with
// every other address that shares them.
#[test]
fn an_ipv6_address_with_a_zone_is_counted_without_it_and_a_link_local_one_for_itself() {
    assert_eq!(limit_key("fe80::1"), "fe80::1");
    assert_eq!(limit_key("fe80::1%eth0"), "fe80::1");
    assert_eq!(limit_key("fe80::2:3%wlan0"), "fe80::2:3");
    assert_eq!(limit_key("FE80:0:0:0:0:0:2:3"), "fe80::2:3");
    // The whole of fe80::/10 is link-local, and nothing beside it.
    assert_eq!(limit_key("febf:1:2:3:4:5:6:7%eth0"), "febf:1:2:3:4:5:6:7");
    assert_eq!(limit_key("fe7f:1:2:3:4:5:6:7"), "fe7f:1:2:3::/64");
    assert_eq!(limit_key("fec0:1:2:3:4:5:6:7"), "fec0:1:2:3::/64");
    assert_eq!(limit_key("2001:db8:1:2:3:4:5:6%7"), "2001:db8:1:2::/64");
    // An IPv4 address in its IPv6 form is the IPv4 address, zone or no zone.
    assert_eq!(limit_key("::ffff:203.0.113.9%eth0"), "203.0.113.9");
    // What is no address is kept as it is written, as before: a nought in
    // front of a number, a zone after an IPv4 address (which takes none),
    // a zone that is empty, and a name.
    for no_address in [
        "192.168.01.1",
        "203.0.113.9%eth0",
        "fe80::1%",
        "node.example%eth0",
    ] {
        assert_eq!(limit_key(no_address), no_address);
    }
    assert!(!looks_like_limit_key("fe80::1%eth0"));
    // A link-local address written the plain way is a name the limits
    // keep, so that what is kept under it is read back from a file.
    assert!(looks_like_limit_key("fe80::1"));
    assert!(!looks_like_limit_key("FE80::1"));
    assert!(!looks_like_limit_key("2001:db8::1"));

    // So a neighbour that is refused is refused with or without its zone,
    // and on whichever link, and no other machine of the local network is
    // refused with it.
    let now = Moment::from_unix(BASE);
    let mut standing = nobody_trusted();
    standing.ban("fe80::1%eth0", "a test", now);
    let refused: Vec<&String> = standing.refusals().keys().collect();
    assert_eq!(refused, ["fe80::1"]);
    assert!(standing.is_refused("fe80::1%eth0", now));
    assert!(standing.is_refused("fe80::1", now));
    assert!(standing.is_refused("fe80::1%eth1", now));
    assert!(!standing.is_refused("fe80::9:9", now));
    assert!(!standing.is_refused("fe80::2%eth0", now));
    assert!(!standing.is_refused("fe80:0:0:1::1%eth0", now));
    // Where the first 64 bits are the owner's own, the whole of them is
    // refused still.
    standing.ban("2001:db8:1:2::1", "a test", now);
    assert!(standing.is_refused("2001:db8:1:2:9:9:9:9", now));
}

// Go: `time.Unix` wraps round, so a number more than 9,223,371,974,719,179,007
// (the largest number less the seconds from the year 1 to 1970) comes out in
// the far past. A refusal in the file that ends at such a number is passed
// over as long ended, and a good record dated at one as older than a day
// (number 35). Mended: such a moment is dated far ahead, like the number
// just below it, and cut down the same way.
#[test]
fn a_moment_in_a_file_that_is_too_large_a_number_is_dated_far_ahead_and_never_long_past() {
    const LAST: i64 = 9_223_371_974_719_179_007;
    assert_eq!(LAST, i64::MAX - 62_135_596_800);
    let now = Moment::from_unix(BASE);

    let refusal = |until: i64| {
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
    // Cut down to ten minutes, and the file written again: each of them.
    for until in [BASE + 601, LAST, LAST + 1, i64::MAX - 1, i64::MAX] {
        assert_eq!(refusal(until), (1, Some(BASE + 600), true), "{until}");
    }
    // A number far below nought is long past, as it always was.
    assert_eq!(refusal(i64::MIN), (0, None, true));

    let good_record = |at: i64| {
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
    // Dated ahead of the clock: taken as earned now, each of them.
    for at in [BASE + 1, LAST, LAST + 1, i64::MAX] {
        assert_eq!(good_record(at), (1, Some(BASE)), "{at}");
    }
    assert_eq!(good_record(i64::MIN), (0, None));

    // The list of known nodes compares the numbers themselves, and passes
    // over a node dated more than an hour ahead, in both programs.
    let mut known = KnownNodes::new();
    let text = format!(
        "[{{\"address\":\"203.0.113.5:28080\",\"last_seen\":{}}}]",
        i64::MAX
    );
    known.take(text.as_bytes(), now).expect("a list of nodes");
    assert!(known.is_empty());
}

// Go: `loadRefusedPeers` adds one for every entry it accepts, so an address
// the file names three times counts as three, and the owner is told that
// more addresses are shut out than are (number 36). Mended: each address of
// the file that is shut out once the file is read is counted once.
#[test]
fn reading_the_file_of_refusals_counts_each_address_it_shuts_out_once() {
    let now = Moment::from_unix(BASE);
    let mut standing = nobody_trusted();
    // Two addresses are refused already: one the file names for less long,
    // and one the file does not name.
    standing.set_refused_until("203.0.113.7", now.plus(500 * SECOND));
    standing.set_refused_until("203.0.113.9", now.plus(500 * SECOND));
    let entry = |address: &str, seconds: i64| {
        format!(
            "{{\"address\":\"203.0.113.{address}\",\"until\":{}}}",
            BASE + seconds
        )
    };
    let text = format!(
        "[{}]",
        [
            entry("5", 100),
            entry("5", 400),
            entry("5", 200),
            entry("7", 300),
            entry("8", 300),
        ]
        .join(",")
    );
    // Five entries, three addresses: 203.0.113.5, .7 and .8.
    assert_eq!(standing.take_refusals(text.as_bytes(), now), Some(3));
    let mut refused: Vec<(&str, i64)> = standing
        .refusals()
        .iter()
        .map(|(key, until)| (key.as_str(), until.unix() - BASE))
        .collect();
    refused.sort();
    assert_eq!(
        refused,
        [
            ("203.0.113.5", 400),
            ("203.0.113.7", 500),
            ("203.0.113.8", 300),
            ("203.0.113.9", 500),
        ]
    );
    // Read once more, it shuts out the same three.
    assert_eq!(standing.take_refusals(text.as_bytes(), now), Some(3));
    assert_eq!(standing.refusals().len(), 4);
}

// Go: `cachedPeerHTTPGateways` leaves out a host that is listed already by
// looking for `//host:` in each listed address. An IPv6 host stands in
// square brackets there and is never found, and nothing keeps a node that is
// remembered under two ports from being asked twice (number 38). Mended:
// the hosts are compared, and each is asked once.
#[test]
fn a_host_is_asked_for_blocks_once_however_it_is_listed_or_remembered() {
    let mut known = KnownNodes::new();
    for (n, address) in [
        "[2001:db8::3]:18080",
        "203.0.113.1:18080",
        "203.0.113.1:19999",
        "203.0.113.2:18080",
        "[2001:db8::4]:18080",
        "203.0.113.5:18080",
    ]
    .iter()
    .enumerate()
    {
        known.set_last_seen(address, BASE - n as i64);
    }
    // Six nodes are remembered, at five hosts: each host is asked once, in
    // the order the nodes were reached. (The Go program asks 203.0.113.1
    // twice and, having five addresses then, never asks 203.0.113.5.)
    assert_eq!(
        known.http_gateways(&[], 18081, |_| true),
        [
            "http://[2001:db8::3]:18081",
            "http://203.0.113.1:18081",
            "http://203.0.113.2:18081",
            "http://[2001:db8::4]:18081",
            "http://203.0.113.5:18081",
        ]
    );
    // Three of the hosts are listed already: an IPv6 host, the same written
    // another way, and one listed without a port. None is asked again.
    let listed = [
        "http://[2001:db8::3]:18081".to_string(),
        "http://[2001:DB8:0:0:0:0:0:4]:18081/x".to_string(),
        "http://203.0.113.2".to_string(),
    ];
    assert_eq!(
        known.http_gateways(&listed, 18081, |_| true),
        ["http://203.0.113.1:18081", "http://203.0.113.5:18081"]
    );
}

// Go: `loadPeerCache` writes each entry of the file over the last, so of one
// node written three ways the last entry is kept, also when it is the
// oldest (number 39). Mended: the newest moment is kept.
#[test]
fn of_one_node_named_more_than_once_in_the_file_the_newest_moment_is_kept() {
    let now = Moment::from_unix(BASE);
    let read = |moments: [i64; 3]| {
        let mut known = KnownNodes::new();
        let text = format!(
            "[{{\"address\":\"203.0.113.5:28080\",\"last_seen\":{}}},\
             {{\"address\":\"[::ffff:203.0.113.5]:28080\",\"last_seen\":{}}},\
             {{\"address\":\"203.0.113.5:028080\",\"last_seen\":{}}}]",
            BASE + moments[0],
            BASE + moments[1],
            BASE + moments[2]
        );
        known.take(text.as_bytes(), now).expect("a list of nodes");
        known
            .sorted()
            .into_iter()
            .map(|(address, last_seen)| (address.to_string(), last_seen - BASE))
            .collect::<Vec<_>>()
    };
    let kept = |ago: i64| vec![("203.0.113.5:28080".to_string(), ago)];
    // The newest is in the middle, and the last is the oldest.
    assert_eq!(read([-10, -5, -200]), kept(-5));
    // The newest first, and the newest last.
    assert_eq!(read([-5, -200, -10]), kept(-5));
    assert_eq!(read([-200, -10, -5]), kept(-5));

    // A node that is on the list already keeps its moment if that is the
    // newer, and is given the file's if the file's is.
    let mut known = KnownNodes::new();
    known.set_last_seen("203.0.113.5:28080", BASE - 20);
    let text = |ago: i64| {
        format!(
            "[{{\"address\":\"203.0.113.5:28080\",\"last_seen\":{}}}]",
            BASE - ago
        )
    };
    known.take(text(50).as_bytes(), now).expect("a list");
    assert_eq!(known.sorted(), [("203.0.113.5:28080", BASE - 20)]);
    known.take(text(3).as_bytes(), now).expect("a list");
    assert_eq!(known.sorted(), [("203.0.113.5:28080", BASE - 3)]);
}

// Go: `listedPeerAddress` takes an entry that names a loopback address, and
// its callers leave out only what begins "127.0.0.1"; and it drops a zone
// written after an IPv4 address in its IPv6 form, where a zone after any
// other IPv6 address refuses the entry (number 40). Mended: an entry that
// names a loopback address is passed over, unless the node was itself given
// a loopback address to live at; and an entry with a zone is refused
// whichever form its address has.
#[test]
fn an_entry_of_a_list_that_names_loopback_or_has_a_zone_is_passed_over() {
    let listed = |text: &str, lives_at_loopback: bool| {
        listed_peer_address(text, 28080, lives_at_loopback, |_| false)
    };
    let nothing = (String::new(), false);
    let taken_as = |address: &str| (address.to_string(), true);

    for (entry, written) in [
        ("127.0.0.1:28080", "127.0.0.1:28080"),
        ("127.77.3.4:28080", "127.77.3.4:28080"),
        ("127.255.255.254:28080", "127.255.255.254:28080"),
        ("[::1]:28080", "[::1]:28080"),
        ("[::ffff:127.0.0.9]:28080", "127.0.0.9:28080"),
        ("[0:0:0:0:0:0:0:1]:28080", "[::1]:28080"),
    ] {
        assert_eq!(listed(entry, false), nothing, "{entry}");
        // One of several nodes on one machine reaches the others so.
        assert_eq!(listed(entry, true), taken_as(written), "{entry}");
    }
    for lives_at_loopback in [false, true] {
        // A zone refuses the entry, whichever form the address has.
        for entry in [
            "[::ffff:203.0.113.9%eth0]:28080",
            "[::ffff:cb00:7109%1]:28080",
            "[fe80::1%eth0]:28080",
            "[::ffff:127.0.0.9%lo]:28080",
        ] {
            assert_eq!(listed(entry, lives_at_loopback), nothing, "{entry}");
        }
        // Without one each is taken, and written the one way.
        for (entry, written) in [
            ("[::ffff:203.0.113.9]:28080", "203.0.113.9:28080"),
            ("[::ffff:cb00:7109]:28080", "203.0.113.9:28080"),
            ("[fe80::1]:28080", "[fe80::1]:28080"),
            ("126.255.255.255:28080", "126.255.255.255:28080"),
            ("128.0.0.1:28080", "128.0.0.1:28080"),
            ("[::2]:28080", "[::2]:28080"),
        ] {
            assert_eq!(
                listed(entry, lives_at_loopback),
                taken_as(written),
                "{entry}"
            );
        }
    }
}

// Go: `looksLikeLimitKey` says yes to `0.0.0.0`, `127.0.0.1` and `::/64`,
// so `loadRefusedPeers` takes a refusal of each from the file (number 41).
// Mended: an entry that names one of them is passed over, and the file is
// written again without it. A node never shuts out itself, or "no address".
#[test]
fn the_file_of_refusals_shuts_out_neither_no_address_nor_this_machine() {
    let now = Moment::from_unix(BASE);
    let mut standing = nobody_trusted();
    let entry = |address: &str| format!("{{\"address\":\"{address}\",\"until\":{}}}", BASE + 300);
    let text = format!(
        "[{}]",
        ["0.0.0.0", "127.0.0.1", "::/64", "127.0.0.2", "203.0.113.5"]
            .map(entry)
            .join(",")
    );
    // Two are taken: 203.0.113.5, and 127.0.0.2, which may be another node
    // on this machine.
    assert_eq!(standing.take_refusals(text.as_bytes(), now), Some(2));
    let mut refused: Vec<&str> = standing.refusals().keys().map(String::as_str).collect();
    refused.sort();
    assert_eq!(refused, ["127.0.0.2", "203.0.113.5"]);
    assert!(
        standing.refusals_to_write(),
        "the file is not written again without the entries that were passed over"
    );
    for never in ["0.0.0.0", "127.0.0.1", "::", "::1"] {
        assert!(!standing.is_refused(never, now), "{never} is shut out");
    }

    // A file that names none of them is left as it is.
    let mut standing = nobody_trusted();
    let text = format!("[{}]", entry("203.0.113.5"));
    assert_eq!(standing.take_refusals(text.as_bytes(), now), Some(1));
    assert!(!standing.refusals_to_write());
}

// Number 94 in `PARITY.md`, mended in the Rust program. Go: `notePeerFault`
// counts what an address sends while it is refused, so its points begin
// again while it is shut out, and reaching ten again moves the end of the
// refusal on. Here nothing is counted against an address while it is
// refused. Ten points at once refuse an address for five minutes. Nine
// more a minute later, and nine more a minute after that, would be
// eighteen in Go, a second refusal, and its end four minutes later than
// the first. Here they leave no points at all and the refusal ends when it
// was to end. At the moment it ends the address is counted again, from
// nought.
#[test]
fn nothing_is_counted_against_an_address_while_it_is_refused() {
    const ADDRESS: &str = "203.0.113.5";
    let start = Moment::from_unix(BASE);
    let mut standing = nobody_trusted();
    assert!(matches!(
        standing.note_fault(ADDRESS, 10, "ten at once", start),
        Some(Said::RefusedForFaults { .. })
    ));
    let ends = start.plus(5 * MINUTE);
    assert_eq!(standing.refusals().get(ADDRESS), Some(&ends));
    assert!(standing.faults().is_empty());

    for minutes in [1, 2] {
        let said = standing.note_fault(ADDRESS, 9, "nine more", start.plus(minutes * MINUTE));
        assert_eq!(said, None, "after {minutes} minutes");
        assert!(
            standing.faults().is_empty(),
            "points were counted against an address that is refused"
        );
    }
    assert_eq!(
        standing.refusals().get(ADDRESS),
        Some(&ends),
        "the refusal was moved on"
    );
    // A malformed message is a point like any other.
    assert_eq!(
        standing.note_malformed_message(ADDRESS, ends.plus(-1)),
        None
    );
    assert!(standing.faults().is_empty());

    // Another address is counted meanwhile.
    assert_eq!(
        standing.note_fault("203.0.113.6", 9, "nine", start.plus(MINUTE)),
        None
    );
    assert_eq!(standing.faults().get("203.0.113.6"), Some(&9));

    // At the moment the refusal ends the address is counted again.
    assert!(!standing.is_refused(ADDRESS, ends));
    assert_eq!(standing.note_fault(ADDRESS, 9, "nine", ends), None);
    assert_eq!(standing.faults().get(ADDRESS), Some(&9));
    assert!(matches!(
        standing.note_fault(ADDRESS, 1, "the tenth", ends.plus(SECOND)),
        Some(Said::RefusedForFaults { .. })
    ));
    assert_eq!(
        standing.refusals().get(ADDRESS),
        Some(&ends.plus(SECOND + 5 * MINUTE))
    );
}

// Number 94 again. Go: `notePeerFault` tells the owner every time a seed,
// or a node the owner named, reaches ten points, with no ten minutes
// between. Here it is said at most once in ten minutes, counted in whole
// seconds as the sentences of `banPeer` and `holdSenderToBlock` are
// (`now-last < int64(peerBanDuration/time.Second)`). The points are
// counted all the same and begin again at ten. And this sentence keeps a
// moment of its own: it does not silence those two, nor they it.
#[test]
fn the_owner_is_told_of_a_trusted_nodes_points_once_in_ten_minutes() {
    const SEED: &str = "203.0.113.7";
    let start = Moment::from_unix(BASE);
    let mut standing = Standing::new(|key| key == SEED);
    let told = |standing: &mut Standing, at: Moment| {
        standing.note_fault(SEED, 10, "ten at once", at).is_some()
    };
    assert_eq!(
        standing.note_fault(SEED, 10, "ten at once", start),
        Some(Said::TrustedNodeFaults {
            key: SEED.to_string(),
            last: "ten at once".to_string()
        })
    );
    assert!(!standing.is_refused(SEED, start));
    assert!(standing.faults().is_empty(), "the points begin again");
    assert!(!told(&mut standing, start.plus(SECOND)), "a second later");
    assert!(
        !told(&mut standing, start.plus(10 * MINUTE - 1)),
        "a nanosecond short of ten minutes"
    );
    // The points are counted while nothing is said.
    assert_eq!(
        standing.note_fault(SEED, 4, "four", start.plus(MINUTE)),
        None
    );
    assert_eq!(standing.faults().get(SEED), Some(&4));
    assert!(
        told(&mut standing, start.plus(10 * MINUTE)),
        "ten minutes later"
    );
    assert!(standing.faults().is_empty());

    // The two other sentences about a trusted node are said when they were
    // said before, though this one was said a moment ago.
    let after = start.plus(10 * MINUTE + SECOND);
    assert!(matches!(
        standing.ban(SEED, "sent a block with false proof of work", after),
        Some(Said::TrustedNodeKept { .. })
    ));
    // And one of them, said a second ago, does not silence this one when
    // its own ten minutes are over. That sentence was last said ten
    // minutes and a second after the start, so it is said again twenty
    // minutes and a second after it; this one was last said ten minutes
    // after the start, and is said a second after that.
    let later = start.plus(20 * MINUTE + SECOND);
    assert_eq!(
        standing.ban(SEED, "did it again", later.plus(-SECOND)),
        None
    );
    assert!(matches!(
        standing.ban(SEED, "did it again", later),
        Some(Said::TrustedNodeKept { .. })
    ));
    assert!(told(&mut standing, later.plus(SECOND)));
}
