//! Private and public nodes, and the connections a node keeps, at each
//! limit.
//!
//! These are not translated from Go tests, and not held to an answer of the
//! Go program. That program reads the machine's clock, so nothing can be
//! asked of it at an exact moment: its answers in `vectors/uplink.json`
//! keep clear of every limit of time. Here the moment is handed in. Every
//! figure and every comparison (`>` or `>=`) below was worked out by hand
//! from the Go code named beside it, in `private_node.go` and
//! `relay_uplink.go`, and not from the Rust.

use std::io::Write;
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_core::block::{EMPTY_UNCLE_HASH, EMPTY_UNCLE_MINER, block_hash};
use cvn_core::network::Network;
use cvn_core::wire::{Block, Transaction};
use cvn_net::chain::{Chain, Node};
use cvn_net::known::KnownNodes;
use cvn_net::line::Line;
use cvn_net::mesh::MAX_PEER_MAP_CAPACITY;
use cvn_net::mesh::Mesh;
use cvn_net::moment::{MINUTE, Moment, SECOND};
use cvn_net::params::NetParams;
use cvn_net::private::{
    Neighbours, PEER_CALL_BACK_EVERY, PEER_PROOF_LASTS, PEER_PROOFS_KEPT, PRIVATE_FALLBACK_AFTER,
    Privacy, PrivacyWatch, said_seeds_answer, said_seeds_quiet,
};
use cvn_net::room::FrameRoom;
use cvn_net::standing::Standing;
use cvn_net::talk::Announcement;
use cvn_net::uplink::{
    CANDIDATE_KEPT_FOR, MAX_UPLINKS, RETRY_A_SEED, RETRY_AFTER_FAILURE, RETRY_AT_MOST,
    SELF_REMEMBERED_FOR, UPLINK_PROVED_AFTER, Uplinks,
};
use cvn_net::wire::{MessageKey, read_frame, send_frame};

fn net_with(seeds: &[&str]) -> NetParams {
    let mut net = NetParams::devnet();
    net.seed_hosts = seeds.iter().map(|seed| seed.to_string()).collect();
    net
}

/// A public node on the development network with these seeds, and nobody
/// named by its owner but the seeds themselves.
fn privacy_with(seeds: &[&str]) -> Privacy {
    let net = net_with(seeds);
    let named = seeds.iter().map(|seed| format!("{seed}:28080")).collect();
    Privacy::new(net, "", named)
}

/// A moment that is a whole second.
fn noon() -> Moment {
    Moment::from_unix(1_800_000_000)
}

fn nobody_is_own(_address: &str) -> bool {
    false
}

// ---------------------------------------------------------------------------
// Which nodes accept connections
// ---------------------------------------------------------------------------

// Go: `peerHasAnswered` is `known && time.Since(at) <= peerProofLasts`
// (30 minutes).
#[test]
fn a_node_that_answered_is_passed_on_for_thirty_minutes_and_not_a_nanosecond_longer() {
    let privacy = privacy_with(&["198.51.100.7"]);
    let node = "203.0.113.9:28080";
    privacy.note_peer_answered(node, noon());
    assert!(privacy.peer_has_answered(node, noon()));
    assert!(
        privacy.peer_has_answered(node, noon().plus(PEER_PROOF_LASTS)),
        "thirty minutes after its answer a node is still passed on"
    );
    assert!(
        !privacy.peer_has_answered(node, noon().plus(PEER_PROOF_LASTS + 1)),
        "a nanosecond more and it is not"
    );
    assert_eq!(PEER_PROOF_LASTS, 30 * MINUTE);
    assert!(!privacy.peer_has_answered("203.0.113.10:28080", noon()));

    // And the list a node passes on goes by the same moment.
    let heard = [node.to_string()];
    assert_eq!(
        privacy.peers_to_pass_on(&heard, noon().plus(PEER_PROOF_LASTS)),
        ["198.51.100.7:28080", node]
    );
    assert_eq!(
        privacy.peers_to_pass_on(&heard, noon().plus(PEER_PROOF_LASTS + 1)),
        ["198.51.100.7:28080"]
    );
}

// Go: `considerCallingBack` returns when
// `called && time.Since(at) < peerCallBackEvery` (10 minutes), and the same
// for an address that answered.
#[test]
fn a_node_is_called_back_again_at_ten_minutes_and_not_a_nanosecond_before() {
    let privacy = privacy_with(&[]);
    let node = "203.0.113.9:28080";
    let first = privacy.consider_calling_back(node, nobody_is_own, noon());
    assert!(first.is_some(), "the first hello brings a call");
    drop(first);
    assert!(
        privacy
            .consider_calling_back(node, nobody_is_own, noon().plus(PEER_CALL_BACK_EVERY - 1))
            .is_none(),
        "a nanosecond short of ten minutes it was called again"
    );
    assert!(
        privacy
            .consider_calling_back(node, nobody_is_own, noon().plus(PEER_CALL_BACK_EVERY))
            .is_some(),
        "at ten minutes it was not called again"
    );
    assert_eq!(PEER_CALL_BACK_EVERY, 10 * MINUTE);

    // One that answered a call is left alone for the same time.
    let other = "203.0.113.10:28080";
    privacy.note_peer_answered(other, noon());
    assert!(
        privacy
            .consider_calling_back(other, nobody_is_own, noon().plus(PEER_CALL_BACK_EVERY - 1))
            .is_none(),
        "a node that answered ten minutes ago, less a nanosecond, was called"
    );
    assert!(
        privacy
            .consider_calling_back(other, nobody_is_own, noon().plus(PEER_CALL_BACK_EVERY))
            .is_some()
    );
}

// Go: `notePeerAnswered` calls `dropOldestLocked` when the address is new
// and `len(answered) >= 2*MaxPeerMapCapacity` (400). `dropOldestLocked`
// begins with `oldestAt := time.Now()` and takes an entry only if it is
// `Before` that: an entry of this very moment is never dropped.
#[test]
fn four_hundred_answers_are_kept_and_the_earliest_gives_way() {
    let privacy = privacy_with(&[]);
    let address = |number: usize| format!("203.0.{}.{}:28080", number / 200, 1 + number % 200);
    for number in 0..PEER_PROOFS_KEPT {
        // The third is the earliest of them.
        let at = if number == 2 {
            noon().plus(-SECOND)
        } else {
            noon().plus(number as i64)
        };
        privacy.note_peer_answered(&address(number), at);
    }
    assert_eq!(PEER_PROOFS_KEPT, 400);
    let later = noon().plus(MINUTE);
    let kept = |privacy: &Privacy| {
        (0..=PEER_PROOFS_KEPT)
            .filter(|number| privacy.peer_has_answered(&address(*number), later))
            .count()
    };
    assert_eq!(kept(&privacy), 400);

    // One that is known already takes nobody's place.
    privacy.note_peer_answered(&address(7), later);
    assert_eq!(kept(&privacy), 400);
    assert!(privacy.peer_has_answered(&address(2), later));

    // A new one takes the place of the earliest.
    privacy.note_peer_answered(&address(PEER_PROOFS_KEPT), later);
    assert_eq!(kept(&privacy), 400);
    assert!(
        !privacy.peer_has_answered(&address(2), later),
        "the earliest answer did not give way"
    );
    assert!(privacy.peer_has_answered(&address(PEER_PROOFS_KEPT), later));
}

// The same `dropOldestLocked`: with every entry of the very moment the new
// one comes, none is `Before` it, nothing is dropped, and the table holds
// one more than its figure.
#[test]
fn an_answer_of_this_very_moment_never_gives_way() {
    let privacy = privacy_with(&[]);
    let address = |number: usize| format!("203.0.{}.{}:28080", number / 200, 1 + number % 200);
    for number in 0..=PEER_PROOFS_KEPT {
        privacy.note_peer_answered(&address(number), noon());
    }
    let kept = (0..=PEER_PROOFS_KEPT)
        .filter(|number| privacy.peer_has_answered(&address(*number), noon()))
        .count();
    assert_eq!(kept, 401, "one of the answers of one moment was dropped");
}

// Go: `considerCallingBack` keeps how lately an address was called under
// `limitKey(host)` when that differs from the host, so the many addresses
// of one IPv6 owner are one; and its table of calls holds 400 the same way.
#[test]
fn four_hundred_calls_are_remembered_and_the_earliest_gives_way() {
    let privacy = privacy_with(&[]);
    let address = |number: usize| format!("203.0.{}.{}:28080", number / 200, 1 + number % 200);
    for number in 0..PEER_PROOFS_KEPT {
        let place = privacy.consider_calling_back(
            &address(number),
            nobody_is_own,
            noon().plus(number as i64),
        );
        assert!(place.is_some(), "node {number} was not called");
    }
    // Five minutes on, all four hundred are still left alone.
    let later = noon().plus(5 * MINUTE);
    assert!(
        privacy
            .consider_calling_back(&address(0), nobody_is_own, later)
            .is_none()
    );
    // A new one is called and takes the place of the first, which may then
    // be called again at once, though ten minutes have not passed.
    assert!(
        privacy
            .consider_calling_back(&address(PEER_PROOFS_KEPT), nobody_is_own, later)
            .is_some()
    );
    assert!(
        privacy
            .consider_calling_back(&address(0), nobody_is_own, later)
            .is_some(),
        "the earliest call was still remembered"
    );
    assert!(
        privacy
            .consider_calling_back(&address(5), nobody_is_own, later)
            .is_none(),
        "a later call was forgotten"
    );
}

// ---------------------------------------------------------------------------
// Whom a private node may call
// ---------------------------------------------------------------------------

// Go: `seedsHaveGoneQuiet` is
// `time.Since(time.Unix(lastSeedAnswer, 0)) > privateFallbackAfter` (90
// seconds), and `lastSeedAnswer` is `time.Now().Unix()`: whole seconds. So
// an answer that came late in a second counts from the start of that second,
// and the seeds are taken for quiet up to a second early (number 53 in
// `PARITY.md`). The Rust program keeps the moment as finely as the clock
// gives it, and counts the ninety seconds from the answer itself.
#[test]
fn the_seeds_are_quiet_a_nanosecond_after_ninety_seconds_counted_from_the_answer_itself() {
    let privacy = privacy_with(&["198.51.100.7"]);
    privacy.set_private(true, noon());
    let stranger = "203.0.113.9:28080";
    let seed = "198.51.100.7:28080";
    // A seed answers a nanosecond before the next second begins.
    let answered = Moment::from_unix_nanos(1_800_000_000, 999_999_999);
    privacy.note_answer_from(seed, answered);

    // Where the Go program takes the seeds for quiet: a nanosecond past
    // ninety seconds from the start of the second the answer came in,
    // which is 89 seconds and two nanoseconds after the answer.
    let early = noon().plus(PRIVATE_FALLBACK_AFTER + 1);
    assert!(
        !privacy.seeds_have_gone_quiet(early),
        "the seeds were taken for quiet 89 seconds and two nanoseconds after one answered"
    );
    assert!(!privacy.may_call(stranger, early));

    let at_ninety = answered.plus(PRIVATE_FALLBACK_AFTER);
    assert!(
        !privacy.seeds_have_gone_quiet(at_ninety),
        "ninety seconds after the answer the seeds were taken for quiet"
    );
    assert!(!privacy.may_call(stranger, at_ninety));
    let late = answered.plus(PRIVATE_FALLBACK_AFTER + 1);
    assert!(
        privacy.seeds_have_gone_quiet(late),
        "a nanosecond more and they are quiet"
    );
    assert!(privacy.may_call(stranger, late));
    assert_eq!(PRIVATE_FALLBACK_AFTER, 90 * SECOND);

    // An answer from a node that is not trusted does not count.
    privacy.note_answer_from(stranger, late);
    assert!(privacy.seeds_have_gone_quiet(late));
    // One from a seed does.
    privacy.note_answer_from(seed, late);
    assert!(!privacy.seeds_have_gone_quiet(late));

    // The count that begins when a node is made private, and the one
    // begun just before its first question, are kept as finely.
    privacy.set_private(true, answered);
    assert!(!privacy.seeds_have_gone_quiet(early));
    assert!(privacy.seeds_have_gone_quiet(late));
    privacy.count_seed_silence_from(late);
    assert!(!privacy.seeds_have_gone_quiet(late.plus(PRIVATE_FALLBACK_AFTER)));
    assert!(privacy.seeds_have_gone_quiet(late.plus(PRIVATE_FALLBACK_AFTER + 1)));
}

// Go: `runPrivacyWatch` says one sentence when a private node's seeds go
// quiet and another when one answers again, and nothing in between. A
// public node, and one with no node to keep to, are passed over.
#[test]
fn the_owner_is_told_once_when_the_seeds_go_quiet_and_once_when_one_answers() {
    let privacy = privacy_with(&["198.51.100.7"]);
    privacy.set_private(true, noon());
    let mut watch = PrivacyWatch::default();
    assert_eq!(watch.look(&privacy, noon().plus(20 * SECOND)), None);
    assert_eq!(watch.look(&privacy, noon().plus(90 * SECOND)), None);
    assert_eq!(
        watch.look(&privacy, noon().plus(100 * SECOND)),
        Some(said_seeds_quiet())
    );
    assert_eq!(watch.look(&privacy, noon().plus(120 * SECOND)), None);
    privacy.note_answer_from("198.51.100.7:28080", noon().plus(130 * SECOND));
    assert_eq!(
        watch.look(&privacy, noon().plus(140 * SECOND)),
        Some(said_seeds_answer())
    );
    assert_eq!(watch.look(&privacy, noon().plus(160 * SECOND)), None);
    assert!(said_seeds_quiet().contains("[PRIVATE] No seed has answered for a minute and a half."));
    assert!(said_seeds_answer().ends_with("This node connects to the seeds only."));

    // A public node says nothing, however quiet the seeds.
    let public = privacy_with(&["198.51.100.7"]);
    public.set_private(false, noon());
    let mut watch = PrivacyWatch::default();
    assert_eq!(watch.look(&public, noon().plus(1000 * SECOND)), None);

    // Nor a private node with no seed and no node named.
    let alone = Privacy::new(net_with(&[]), "", Vec::new());
    alone.set_private(true, noon());
    let mut watch = PrivacyWatch::default();
    assert_eq!(watch.look(&alone, noon().plus(1000 * SECOND)), None);
}

// ---------------------------------------------------------------------------
// Whom a node opens a connection to
// ---------------------------------------------------------------------------

fn addresses(numbers: std::ops::RangeInclusive<usize>) -> Vec<String> {
    numbers
        .map(|number| format!("203.0.113.{number}:28080"))
        .collect()
}

// Go: `runRelayUplinkManager` goes through the wanted addresses in order and
// stops (`break`) when `len(relayUplinks) >= relayMaxUplinks` (8).
#[test]
fn eight_connections_are_opened_and_a_ninth_only_when_one_has_ended() {
    let uplinks = Uplinks::new();
    let now = Instant::now();
    let wanted = addresses(1..=12);
    let opened = uplinks.to_open(&wanted, |_| true, |_| false, now);
    assert_eq!(opened, addresses(1..=8), "the first eight, in their order");
    assert_eq!(MAX_UPLINKS, 8);
    assert!(
        uplinks
            .to_open(&wanted, |_| true, |_| false, now)
            .is_empty(),
        "a ninth was opened"
    );

    // One ends, having been a node of this network: its place is free, and
    // the address itself may be called again at once.
    uplinks.ended(&wanted[2], true, RETRY_AFTER_FAILURE, now);
    assert_eq!(
        uplinks.to_open(&wanted, |_| true, |_| false, now),
        [wanted[2].clone()]
    );
}

// Go: the manager passes over, in this order, an empty address, this node
// itself, one already open, one the node may not call (before the wait
// after a failure is looked at, and without noting anything), one where
// `time.Now().Before(relayRetryNotUntil[address])`, and one that is shut
// out.
#[test]
fn who_is_passed_over_when_connections_are_opened() {
    let uplinks = Uplinks::new();
    let now = Instant::now();
    let wanted: Vec<String> = [
        "",
        "   ",
        " 203.0.113.1:28080 \n",
        "203.0.113.2:28080",
        "203.0.113.3:28080",
        "203.0.113.4:28080",
        "203.0.113.5:28080",
        "203.0.113.1:28080",
    ]
    .iter()
    .map(|address| address.to_string())
    .collect();
    uplinks.note_self("203.0.113.2:28080");
    uplinks.ended("203.0.113.4:28080", false, RETRY_AFTER_FAILURE, now);
    let opened = uplinks.to_open(
        &wanted,
        |address| address != "203.0.113.3:28080",
        |host| host == "203.0.113.5",
        now,
    );
    assert_eq!(
        opened,
        ["203.0.113.1:28080"],
        "blank space is taken off, and an address is opened once"
    );
    assert!(uplinks.is_self("203.0.113.2:28080"));

    // The one that failed is left alone until its moment, and called at it.
    let until = uplinks
        .retry_not_until("203.0.113.4:28080")
        .expect("a moment to leave it alone until");
    assert_eq!(until, now + RETRY_AFTER_FAILURE);
    let only = ["203.0.113.4:28080".to_string()];
    assert!(
        uplinks
            .to_open(&only, |_| true, |_| false, until - Duration::from_nanos(1))
            .is_empty(),
        "a nanosecond before its moment it was called"
    );
    assert_eq!(uplinks.to_open(&only, |_| true, |_| false, until), only);

    // One the node may not call is not noted as having failed.
    assert_eq!(uplinks.retry_not_until("203.0.113.3:28080"), None);
}

// Go: `relayRetryWait` is `relayRetryASeed` (20 seconds) for a trusted
// address and `relayRetryAfterFailure` (2 minutes) for any other, and
// `runRelayUplink` notes the wait only `if !everConnected`.
#[test]
fn a_seed_that_could_not_be_called_is_left_alone_twenty_seconds_and_a_stranger_two_minutes() {
    assert_eq!(Uplinks::retry_wait(true), Duration::from_secs(20));
    assert_eq!(Uplinks::retry_wait(false), Duration::from_secs(120));
    assert_eq!(RETRY_A_SEED, Duration::from_secs(20));
    assert_eq!(RETRY_AFTER_FAILURE, Duration::from_secs(120));

    let uplinks = Uplinks::new();
    let now = Instant::now();
    let wanted = addresses(1..=2);
    assert_eq!(uplinks.to_open(&wanted, |_| true, |_| false, now).len(), 2);
    uplinks.ended(&wanted[0], false, Uplinks::retry_wait(true), now);
    uplinks.ended(&wanted[1], true, Uplinks::retry_wait(false), now);
    assert_eq!(
        uplinks.retry_not_until(&wanted[0]),
        Some(now + Duration::from_secs(20))
    );
    assert_eq!(
        uplinks.retry_not_until(&wanted[1]),
        None,
        "a node that had connected is not left alone when its connection ends"
    );
    assert!(uplinks.open().is_empty());
}

// Go: the manager deletes a candidate when
// `time.Since(learnedAt) > 10*time.Minute`, and the candidates come after
// the wanted addresses. A list's entries become candidates only at the
// network's own port, never `127.0.0.1`, and not once
// `len(relayCandidates) >= MaxPeerMapCapacity` (200), not even to note one
// afresh. (That last is number 56 in `PARITY.md`, and is mended in the Rust
// program: see the test after this one.)
#[test]
fn a_node_another_node_named_is_one_to_call_for_ten_minutes() {
    let uplinks = Uplinks::new();
    let now = Instant::now();
    let listed: Vec<String> = [
        "203.0.113.20:28080",
        "203.0.113.21:9999",
        "127.0.0.1:28080",
        "not an address",
        "203.0.113.19:28080",
    ]
    .iter()
    .map(|entry| entry.to_string())
    .collect();
    uplinks.note_candidates(&listed, 28080, false, |_| false, now);
    assert_eq!(
        uplinks.candidates(),
        ["203.0.113.19:28080", "203.0.113.20:28080"]
    );

    // After the wanted, in the order of their names.
    let wanted = addresses(1..=1);
    let at_ten = now + CANDIDATE_KEPT_FOR;
    assert_eq!(
        uplinks.to_open(&wanted, |_| true, |_| false, at_ten),
        [
            "203.0.113.1:28080",
            "203.0.113.19:28080",
            "203.0.113.20:28080"
        ],
        "at ten minutes a node that was named is still one to call"
    );
    assert_eq!(CANDIDATE_KEPT_FOR, Duration::from_secs(600));

    let again = Uplinks::new();
    again.note_candidates(&listed, 28080, false, |_| false, now);
    assert!(
        again
            .to_open(&[], |_| true, |_| false, at_ten + Duration::from_nanos(1))
            .is_empty(),
        "a nanosecond past ten minutes it was still called"
    );
    assert!(again.candidates().is_empty());
}

// Go: `runRelayUplink` passes over every entry while 200 are noted
// (`len(relayCandidates) >= MaxPeerMapCapacity`), one that is noted already
// too, so a node stops being one to call ten
// minutes after it was first named, however often it is named (number 56 in
// `PARITY.md`). In the Rust program a node that is noted already and is
// named again has its moment made fresh. One that is not noted yet still
// finds no room.
#[test]
fn two_hundred_nodes_that_were_named_are_kept_and_one_named_again_is_noted_afresh() {
    let uplinks = Uplinks::new();
    let now = Instant::now();
    let listed: Vec<String> = (0..205)
        .map(|number| format!("203.0.{}.{}:28080", number / 200, 1 + number % 200))
        .collect();
    uplinks.note_candidates(&listed, 28080, false, |_| false, now);
    assert_eq!(uplinks.candidates().len(), 200);
    assert!(!uplinks.candidates().contains(&listed[200]));
    assert_eq!(MAX_PEER_MAP_CAPACITY, 200);

    // Nine minutes on, the first is named again, and with it one that
    // found no room. The table is full: the first is noted afresh, and
    // the other still finds no room.
    let named_again = [listed[0].clone(), listed[200].clone()];
    uplinks.note_candidates(
        &named_again,
        28080,
        false,
        |_| false,
        now + Duration::from_secs(540),
    );
    assert_eq!(uplinks.candidates().len(), 200);
    assert!(!uplinks.candidates().contains(&listed[200]));

    // Eleven minutes after the first naming the 199 others are no longer
    // ones to call. The one named again is, until ten minutes after it was
    // named again, and not a nanosecond longer.
    let opened = uplinks.to_open(&[], |_| true, |_| false, now + Duration::from_secs(660));
    assert_eq!(opened, [listed[0].clone()], "the node that was named again");
    assert_eq!(uplinks.candidates(), [listed[0].clone()]);
    uplinks.ended(&listed[0], true, Duration::ZERO, now);
    let last = now + Duration::from_secs(540) + CANDIDATE_KEPT_FOR;
    assert_eq!(
        uplinks.to_open(&[], |_| true, |_| false, last),
        [listed[0].clone()]
    );
    uplinks.ended(&listed[0], true, Duration::ZERO, now);
    assert!(
        uplinks
            .to_open(&[], |_| true, |_| false, last + Duration::from_nanos(1))
            .is_empty()
    );
}

// Go: `uplink.live = true` is set on the entry of `relayUplinks`, if there
// is one; `RelayUplinkLiveCount` counts them. The first feed is told to the
// owner as news (`CompareAndSwapInt32(&relayFeedAnnounced, 0, 1)`).
#[test]
fn only_an_open_connection_is_counted_as_live_and_the_first_feed_is_news_once() {
    let uplinks = Uplinks::new();
    let now = Instant::now();
    let wanted = addresses(1..=2);
    uplinks.note_live(&wanted[0]);
    assert_eq!(uplinks.live_count(), 0, "an address that is not open");
    uplinks.to_open(&wanted, |_| true, |_| false, now);
    assert_eq!(uplinks.live_count(), 0);
    uplinks.note_live(&wanted[0]);
    uplinks.note_live(&wanted[0]);
    assert_eq!(uplinks.live_count(), 1);
    uplinks.note_live(&wanted[1]);
    assert_eq!(uplinks.live_count(), 2);
    uplinks.ended(&wanted[0], true, RETRY_AFTER_FAILURE, now);
    assert_eq!(uplinks.live_count(), 1);

    assert!(uplinks.is_the_first_feed());
    assert!(!uplinks.is_the_first_feed());
    assert!(!uplinks.is_the_first_feed());
}

// ---------------------------------------------------------------------------
// On real connections
// ---------------------------------------------------------------------------

/// The rest of the node: a chain that is the first block alone, and the
/// node's own knowledge of the nodes around it, which is the program's.
struct TestNode {
    neighbours: Neighbours,
    /// How many blocks and transfers networking handed over.
    blocks: AtomicUsize,
    transfers: AtomicUsize,
    /// The height of the newest block. Nought is the first block alone.
    tip_height: AtomicI64,
    /// Each address networking asked to have remembered, and to have
    /// forgotten, in order.
    remembered: Mutex<Vec<String>>,
    forgotten: Mutex<Vec<String>>,
}

/// The identifier of the newest block of a node that holds more than the
/// first.
fn tip_hash() -> String {
    format!("{:064x}", 500)
}

impl Chain for TestNode {
    fn tip(&self) -> (i64, String) {
        match self.tip_height.load(Ordering::SeqCst) {
            0 => (0, String::new()),
            height => (height, tip_hash()),
        }
    }
    fn block_at(&self, _height: i64) -> Option<Block> {
        None
    }
    fn is_changing(&self) -> bool {
        false
    }
    fn work_through(&self, _height: i64) -> String {
        "1".to_string()
    }
    fn held_still(&self, read: &mut dyn FnMut()) {
        read()
    }
}

impl Node for TestNode {
    fn block_carries_bad_work(&self, _block: &Block) -> bool {
        false
    }
    fn block_arrived(&self, _block: Block, _from: &str) {
        self.blocks.fetch_add(1, Ordering::SeqCst);
    }
    fn transfer_arrived(&self, _transfer: Transaction, _from: &str) {
        self.transfers.fetch_add(1, Ordering::SeqCst);
    }
    fn is_private(&self) -> bool {
        self.neighbours.is_private()
    }
    fn may_call(&self, address: &str) -> bool {
        self.neighbours.may_call(address)
    }
    fn hello(&self) -> String {
        self.neighbours.hello()
    }
    fn consider_calling_back(&self, address: &str) {
        self.neighbours.consider_calling_back(address)
    }
    fn peers_to_pass_on(&self, heard_from: Vec<String>) -> Vec<String> {
        self.neighbours.peers_to_pass_on(heard_from)
    }
    fn note_answer_from(&self, address: &str) {
        self.neighbours.note_answer_from(address)
    }
    fn note_peer_answered(&self, address: &str, listed: &[String]) {
        self.neighbours.note_peer_answered(address, listed)
    }
    fn is_trusted_address(&self, address: &str) -> bool {
        self.neighbours.is_trusted_address(address)
    }
    fn remember_reachable_peer(&self, address: &str) {
        self.remembered
            .lock()
            .expect("the list")
            .push(address.to_string());
        self.neighbours.remember_reachable_peer(address)
    }
    fn forget_cached_peer(&self, address: &str) {
        self.forgotten
            .lock()
            .expect("the list")
            .push(address.to_string());
        self.neighbours.forget_cached_peer(address)
    }
}

/// The networking of a public node whose network's port is `port`.
fn mesh_at(port: u16) -> Arc<Mesh<TestNode>> {
    mesh_with(port, &[], None)
}

/// The same, with seeds, and with a room of the test's own size for the
/// large messages of strangers.
fn mesh_with(port: u16, seeds: &[&str], strangers_room: Option<i64>) -> Arc<Mesh<TestNode>> {
    let mut net = net_with(seeds);
    net.gossip_port = port;
    let named = seeds.iter().map(|seed| format!("{seed}:{port}")).collect();
    let node = TestNode {
        neighbours: Neighbours::new(Privacy::new(net.clone(), "", named), KnownNodes::new()),
        blocks: AtomicUsize::new(0),
        transfers: AtomicUsize::new(0),
        tip_height: AtomicI64::new(0),
        remembered: Mutex::default(),
        forgotten: Mutex::default(),
    };
    let network = Network::named_as_go("devnet").expect("the development network");
    let mut mesh = Mesh::new(net, network, Arc::new(node), Standing::new(|_| false));
    if let Some(bytes) = strangers_room {
        mesh.strangers_room = Arc::new(FrameRoom::new(bytes));
    }
    let mesh = Arc::new(mesh);
    mesh.node.neighbours.join(&mesh);
    mesh
}

/// The messages that come down a connection in the next so many
/// milliseconds.
fn heard_within(conn: &mut TcpStream, millis: u64) -> Vec<String> {
    let until = Instant::now() + Duration::from_millis(millis);
    let mut messages = Vec::new();
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return messages;
        }
        conn.set_read_timeout(Some(left)).expect("a time limit");
        match read_frame(conn) {
            Ok(frame) => messages.push(String::from_utf8_lossy(&frame.payload).into_owned()),
            Err(_) => return messages,
        }
    }
}

// Go: the manager wants `seedsAndCachedPeers()` and then every address in
// `ActivePeerMap`, and `runRelayUplink` begins by sending
// `RELAY_SUBSCRIBE:` with this node's own name, what it understands, and
// its hello. An address that is open is not opened a second time.
#[test]
fn a_node_opens_a_connection_to_each_node_it_knows_of_and_says_who_it_is() {
    let known = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let heard_from = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let known_at = known.local_addr().expect("its address").to_string();
    let heard_at = heard_from.local_addr().expect("its address").to_string();
    let mesh = mesh_at(28080);
    mesh.note_heard_from(&heard_at, Instant::now());

    let opened = mesh.open_uplinks(std::slice::from_ref(&known_at));
    assert_eq!(opened, [known_at.clone(), heard_at.clone()]);
    // The far ends are kept, so that the connections stay open.
    let mut far_ends = Vec::new();
    for listener in [&known, &heard_from] {
        let (mut far, _) = listener.accept().expect("the node calls");
        assert_eq!(
            heard_within(&mut far, 400),
            [
                format!("RELAY_SUBSCRIBE:{}", mesh.instance_id),
                // "place" is this program's own (number 173 in `PARITY.md`).
                "RELAY_FEATURES:announce,ask,place".to_string(),
                "PEER_PING:DISCOVERY_REQUEST".to_string(),
            ]
        );
        far_ends.push(far);
    }
    assert!(
        mesh.open_uplinks(std::slice::from_ref(&known_at))
            .is_empty(),
        "an address that is open was opened again"
    );
    assert_eq!(mesh.uplinks.open().len(), 2);
    drop(far_ends);
}

// Go: in `runRelayUplink` a message takes one of the address's allowance
// before anything is made of it, an empty one too (`serveInboundConnection`
// passes an empty message over before the allowance; this loop does not).
// So fifty empty messages at once use the allowance up, and what the far
// end says straight after them is passed over. That is number 54 in
// `PARITY.md`, and is mended in the Rust program: an empty message is passed
// over before the allowance on a connection of either kind.
#[test]
fn an_empty_message_uses_none_of_the_allowance_on_a_connection_a_node_opened() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    let mesh = mesh_at(28080);
    let key: MessageKey = mesh.key.clone();
    assert_eq!(mesh.open_uplinks(std::slice::from_ref(&address)).len(), 1);
    let (mut far, _) = listener.accept().expect("the node calls");
    assert_eq!(heard_within(&mut far, 300).len(), 3);

    // Eight times the fifty messages the allowance holds at once, some of
    // them nothing but blank space, which is taken off a message before
    // anything is made of it.
    for count in 0..400 {
        let empty: &[u8] = if count % 2 == 0 { b"" } else { b" \r\n" };
        send_frame(&far, &key, empty);
    }
    send_frame(&far, &key, b"RELAY_ACK:a-far-node");
    assert!(
        comes_true(|| mesh.uplinks.live_count() == 1),
        "after a burst of empty messages the next message was passed over"
    );
    assert!(
        mesh.uplinks.open().contains(&address),
        "the connection is kept"
    );
}

// Go: in `runRelayUplink` a block that cannot be read is passed over
// (`continue`), a transfer that cannot be read is let go, and a message that
// is not signed ends the connection (`return`), each without a point. In
// `serveInboundConnection` each of the three is followed by
// `flagMalformedIP(remoteIP)`. That is number 55 in `PARITY.md`, and
// is mended in the Rust program: each costs the far end of a connection
// this node opened the one point it costs whoever opened a connection to
// this node.
#[test]
fn what_cannot_be_read_and_what_is_not_signed_cost_a_point_on_a_connection_a_node_opened() {
    let (mesh, address, far) = an_open_uplink(&[], None);
    let key = mesh.key.clone();
    let points = || {
        mesh.standing
            .lock()
            .expect("the table of addresses")
            .faults()
            .get("127.0.0.1")
            .copied()
            .unwrap_or(0)
    };
    assert_eq!(points(), 0, "set-up: nothing is held against the far end");

    send_frame(&far, &key, b"BLOCK_BROADCAST:not a block");
    assert!(
        comes_true(|| points() == 1),
        "a block that cannot be read cost {} points",
        points()
    );
    send_frame(&far, &key, b"TX_BROADCAST:not a transfer");
    assert!(
        comes_true(|| points() == 2),
        "a transfer that cannot be read cost {} points more",
        points() - 1
    );
    assert_eq!(mesh.node.blocks.load(Ordering::SeqCst), 0);
    assert_eq!(mesh.node.transfers.load(Ordering::SeqCst), 0);
    assert!(
        mesh.uplinks.open().contains(&address),
        "the connection is kept after what could not be read"
    );

    // A message signed with another key ends the connection, as it did.
    send_frame(&far, &MessageKey::new(b"another network"), b"RELAY_ACK:x");
    assert!(
        comes_true(|| mesh.uplinks.open().is_empty()),
        "a message that is not signed did not end the connection"
    );
    assert_eq!(points(), 3, "and it costs a point");
    assert_eq!(mesh.uplinks.live_count(), 0, "nothing was made of it");
}

// Go: `conn.Close()` ends a read that is waiting on the connection at
// once, so the routine that serves a connection ends as soon as another
// part of the program closes it (the connection that makes way for one
// with a good record; a private node's connection when the seeds answer
// again). Shutting a connection down does not wake a waiting read on every
// system, so here the read looks whether its end was closed.
#[test]
fn a_connection_this_end_closes_is_given_up_at_once() {
    let mesh = mesh_at(28080);
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let far = TcpStream::connect(listener.local_addr().expect("its address"))
        .expect("a connection to this machine");
    let (near, remote) = listener.accept().expect("the other end");
    let line = Line::open(near, &mesh.key);
    let (ended, has_ended) = channel();
    {
        let (mesh, line) = (mesh.clone(), line.clone());
        std::thread::spawn(move || {
            mesh.serve_inbound(line, remote, false);
            let _ = ended.send(());
        });
    }
    assert!(
        has_ended.recv_timeout(Duration::from_millis(500)).is_err(),
        "set-up: the connection is served"
    );
    let closed = Instant::now();
    line.close();
    assert!(
        has_ended.recv_timeout(Duration::from_secs(2)).is_ok(),
        "two seconds after this end closed the connection it was still being served"
    );
    eprintln!(
        "the connection was given up {:?} after this end closed it",
        closed.elapsed()
    );
    let _ = far.shutdown(Shutdown::Both);
}

// Go's library sets every TCP connection to send what is written at once
// (`SetNoDelay(true)` is its default), one the program opened and one it
// took alike. Otherwise the tail of a message waits for the far end to
// acknowledge its head.
#[test]
fn a_message_goes_out_when_it_is_written_on_every_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let called = TcpStream::connect(listener.local_addr().expect("its address"))
        .expect("a connection to this machine");
    let (taken, _) = listener.accept().expect("the other end");
    let key = MessageKey::new(b"a key for this test");
    assert!(
        !called.nodelay().expect("the setting"),
        "set-up: a new connection already sends at once"
    );
    for stream in [called, taken] {
        let line = Line::open(stream, &key);
        assert!(
            line.stream().nodelay().expect("the setting"),
            "a connection holds back what is written to it"
        );
    }
}

/// A node that listens on this machine, and a connection the node under
/// test has opened to it and keeps: the node's networking, the address, and
/// the far end, which has heard the three messages a connection begins with.
fn an_open_uplink(
    seeds: &[&str],
    strangers_room: Option<i64>,
) -> (Arc<Mesh<TestNode>>, String, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    let port = listener.local_addr().expect("its address").port();
    let mesh = mesh_with(port, seeds, strangers_room);
    assert_eq!(mesh.open_uplinks(std::slice::from_ref(&address)).len(), 1);
    let (mut far, _) = listener.accept().expect("the node calls");
    assert_eq!(heard_within(&mut far, 300).len(), 3, "set-up: the opening");
    (mesh, address, far)
}

/// A block that has all the first look asks: a sound shape, an identifier
/// that is its own, and the least difficulty there is.
fn block_for_the_first_look(network: &Network, height: i64) -> Block {
    let mut block = Block {
        version: 1,
        height,
        timestamp: 1_800_000_000,
        prev_hash: format!("{:064x}", 77),
        difficulty: network.min_difficulty_at(height),
        uncle_hash: EMPTY_UNCLE_HASH.to_string(),
        uncle_miner: EMPTY_UNCLE_MINER.to_string(),
        ..Block::default()
    };
    block.hash = block_hash(network, &block);
    block
}

// Go: `runRelayUplink` ends its handling of a block with
// `go processWireBlockFrom(incomingBlock, who)`, and of a transfer with
// `queueIncomingTransfer(incomingTx, who)`.
#[test]
fn a_block_and_a_transfer_that_come_down_a_connection_a_node_opened_are_handed_to_the_node() {
    let (mesh, _address, far) = an_open_uplink(&[], None);
    let key = mesh.key.clone();
    let block = block_for_the_first_look(&mesh.network, 1);
    send_frame(
        &far,
        &key,
        format!("BLOCK_BROADCAST:{}", block.to_json()).as_bytes(),
    );
    send_frame(&far, &key, b"TX_BROADCAST:{}");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        mesh.node.blocks.load(Ordering::SeqCst),
        1,
        "the block was not handed to the node"
    );
    assert_eq!(
        mesh.node.transfers.load(Ordering::SeqCst),
        1,
        "the transfer was not handed to the node"
    );
}

// Go: `transferLimiter := GetIPRateLimiter("transfers|" + who)` in
// `runRelayUplink`, as on a connection another node opened: a burst of
// transfers does not have the next message passed over.
#[test]
fn transfers_have_an_allowance_of_their_own_on_a_connection_a_node_opened() {
    let (mesh, _address, far) = an_open_uplink(&[], None);
    let key = mesh.key.clone();
    for _ in 0..400 {
        send_frame(&far, &key, b"TX_BROADCAST:{}");
    }
    send_frame(&far, &key, b"RELAY_ACK:a-far-node");
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(
        mesh.uplinks.live_count(),
        1,
        "after a burst of transfers the next message was passed over"
    );
    let handed = mesh.node.transfers.load(Ordering::SeqCst);
    assert!(
        (50..400).contains(&handed),
        "{handed} of 400 transfers were handed to the node; the allowance is 50 at once"
    );
}

// Go: in `runRelayUplink` a large message that found no room is counted
// (`noteFrameWithoutRoom`) and the loop goes on (`continue`). Nothing counts
// them to eight and closes, as `serveInboundConnection` does.
#[test]
fn large_messages_without_room_do_not_end_a_connection_a_node_opened() {
    // A room smaller than one piece of a large message.
    let (mesh, address, far) = an_open_uplink(&[], Some(20 << 10));
    let key = mesh.key.clone();
    let large = format!("PEER_LIST:{}", "a".repeat(100 << 10));
    for _ in 0..12 {
        send_frame(&far, &key, large.as_bytes());
    }
    send_frame(&far, &key, b"RELAY_ACK:a-far-node");
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        !mesh.heard_from().contains(&address),
        "set-up: a large message was kept though there was no room for it"
    );
    assert_eq!(
        mesh.uplinks.live_count(),
        1,
        "twelve large messages without room ended the connection"
    );
}

// Go: `roomShareFor(farHost)` is the seeds' room for a seed, and for anyone
// else that address's share of the strangers' room.
#[test]
fn a_seeds_large_messages_take_the_seeds_room_on_a_connection_a_node_opened() {
    // The strangers' room is too small for any large message. A list that
    // cannot be read still shows that its sender is alive, so the far end
    // is listed as heard from exactly when the message was kept.
    let large = format!("PEER_LIST:{}", "a".repeat(100 << 10));

    let (mesh, address, far) = an_open_uplink(&["127.0.0.1"], Some(20 << 10));
    send_frame(&far, &mesh.key, large.as_bytes());
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        mesh.heard_from().contains(&address),
        "a seed's large message found no room in the seeds' own room"
    );

    let (mesh, address, far) = an_open_uplink(&[], Some(20 << 10));
    send_frame(&far, &mesh.key, large.as_bytes());
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        !mesh.heard_from().contains(&address),
        "a stranger's large message was kept without room"
    );
}

// Go: `conn.SetReadDeadline(time.Now().Add(relayReadTimeout))` (45 seconds)
// before each message in `runRelayUplink`. A far end that says nothing for
// that long is given up; the hellos this node sends up meanwhile do not
// count. This test takes those 45 seconds.
#[test]
fn a_connection_a_node_opened_is_given_up_after_forty_five_seconds_of_silence() {
    let (mesh, address, mut far) = an_open_uplink(&[], None);
    send_frame(&far, &mesh.key, b"RELAY_ACK:a-far-node");
    let began = Instant::now();
    // Whatever the node sends is read and dropped, until it hangs up.
    let mut hellos = 0;
    let ended = loop {
        far.set_read_timeout(Some(Duration::from_secs(60)))
            .expect("a time limit");
        match read_frame(&mut far) {
            Ok(_) => hellos += 1,
            Err(_) => break began.elapsed(),
        }
        if began.elapsed() > Duration::from_secs(60) {
            break began.elapsed();
        }
    };
    assert!(
        ended >= Duration::from_secs(43) && ended <= Duration::from_secs(49),
        "a far end that said nothing was given up after {ended:?}; 45 seconds is its time"
    );
    assert!(
        (2..=3).contains(&hellos),
        "{hellos} hellos came up in 45 seconds; one comes every fifteen"
    );
    std::thread::sleep(Duration::from_millis(300));
    assert!(mesh.uplinks.open().is_empty());
    // It had shown itself a node of this network, and its connection was
    // over within two minutes. It is left alone like a node that could not
    // be called. (The Go program does not leave it alone and calls it
    // again within ten seconds, so that anyone holds one of a node's eight
    // connections most of the time for the price of one message. Mended in
    // the Rust program on Nikola's word: `PORTING.md`, "Changed on
    // purpose".)
    let until = mesh
        .uplinks
        .retry_not_until(&address)
        .expect("a moment before which it is not called again");
    let left = until.saturating_duration_since(Instant::now());
    assert!(
        left > RETRY_AFTER_FAILURE - Duration::from_secs(5) && left <= RETRY_AFTER_FAILURE,
        "it is left alone for {left:?}, and a stranger that cannot be called for two minutes"
    );
    // A look at whom to call does not call it.
    assert!(mesh.open_uplinks(std::slice::from_ref(&address)).is_empty());
}

// It makes no difference how the connection ended. A far end that showed
// itself a node and hung up after a moment is left alone just the same:
// otherwise hanging up a second before the time for a message is over
// would get round the wait. (A node that is there stays connected for
// hours. One whose connection lasted two minutes or more is called again
// at the next look, as in the Go program.)
#[test]
fn a_far_end_that_showed_itself_a_node_and_hung_up_after_a_moment_is_left_alone() {
    let (mesh, address, far) = an_open_uplink(&[], None);
    send_frame(&far, &mesh.key, b"RELAY_ACK:a-far-node");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(mesh.uplinks.live_count(), 1, "set-up: the feed is open");
    drop(far);
    let ended = Instant::now() + Duration::from_secs(5);
    while !mesh.uplinks.open().is_empty() && Instant::now() < ended {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(mesh.uplinks.open().is_empty(), "the connection did not end");
    let until = mesh
        .uplinks
        .retry_not_until(&address)
        .expect("a moment before which it is not called again");
    let left = until.saturating_duration_since(Instant::now());
    assert!(
        left > RETRY_AFTER_FAILURE - Duration::from_secs(5) && left <= RETRY_AFTER_FAILURE,
        "it is left alone for {left:?}"
    );
    assert!(mesh.open_uplinks(std::slice::from_ref(&address)).is_empty());
}

// Go: `registerRelaySubscriber` says "... subscribed to live block pushes."
// when the connection was not one already, once.
#[test]
fn the_owner_is_told_once_that_a_node_asked_to_be_pushed_blocks() {
    let mesh = mesh_at(28080);
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let far = TcpStream::connect(listener.local_addr().expect("its address"))
        .expect("a connection to this machine");
    let (near, remote) = listener.accept().expect("the other end");
    let line = Line::open(near, &mesh.key);
    {
        let (mesh, line) = (mesh.clone(), line.clone());
        std::thread::spawn(move || mesh.serve_inbound(line, remote, false));
    }
    send_frame(&far, &mesh.key, b"RELAY_SUBSCRIBE:a-far-node");
    send_frame(&far, &mesh.key, b"RELAY_SUBSCRIBE:a-far-node");
    std::thread::sleep(Duration::from_millis(400));
    let said: Vec<String> = mesh
        .take_said()
        .iter()
        .map(|said| said.to_string())
        .collect();
    let dish = char::from_u32(0x1f4e1).expect("a character");
    assert_eq!(
        said,
        [format!(
            "{dish} [RELAY] 127.0.0.1 subscribed to live block pushes."
        )]
    );
}

// ---------------------------------------------------------------------------
// What a node knows of the nodes around it, put together
// ---------------------------------------------------------------------------

// Go: `rememberReachablePeer` and `forgetCachedPeer` (`peer_cache.go`), as
// `runRelayUplink` calls them; `forgetPeerAnswered` for a list that begins
// with the private mark; and `seedsAndCachedPeers`, which begins with the
// owner's own list when the settings file names one, in place of the seeds.
#[test]
fn a_node_remembers_and_forgets_the_nodes_around_it() {
    let net = net_with(&["198.51.100.7"]);
    let neighbours = Neighbours::new(
        Privacy::new(net, "", vec!["198.51.100.7:28080".to_string()]),
        KnownNodes::new(),
    );
    let node = "203.0.113.9:28080";
    neighbours.remember_reachable_peer(node);
    assert_eq!(
        neighbours.seeds_and_known(),
        ["198.51.100.7:28080", node],
        "the seeds, and then the nodes remembered"
    );
    neighbours.forget_cached_peer(node);
    assert_eq!(neighbours.seeds_and_known(), ["198.51.100.7:28080"]);

    // The owner's own list stands in place of the seeds.
    neighbours.remember_reachable_peer(node);
    neighbours.set_static_seeds(vec!["203.0.113.50:28080".to_string()]);
    assert_eq!(neighbours.seeds_and_known(), ["203.0.113.50:28080", node]);
    // With none listed, the seeds again (Go: `loadStaticMeshSeeds` reads
    // the file each time, and gives the seeds when it names nobody).
    neighbours.set_static_seeds(Vec::new());
    assert_eq!(neighbours.seeds_and_known(), ["198.51.100.7:28080", node]);

    // Everything the owner named, taken in one go. Go: `ownerNamedNodes`
    // is the list of the settings file, then `--connect`, then the
    // network's further download addresses; with no list in the file, the
    // first is the seeds.
    let connect = ["203.0.113.60:7000".to_string()];
    let extra = ["http://203.0.113.70:4000".to_string()];
    neighbours.set_owner_lists(Vec::new(), &connect, &extra);
    assert_eq!(
        neighbours.privacy.owner_named(),
        [
            "198.51.100.7:28080",
            "203.0.113.60:7000",
            "http://203.0.113.70:4000"
        ]
    );
    assert_eq!(neighbours.seeds_and_known(), ["198.51.100.7:28080", node]);
    neighbours.set_owner_lists(vec!["203.0.113.50:28080".to_string()], &connect, &extra);
    assert_eq!(
        neighbours.privacy.owner_named(),
        [
            "203.0.113.50:28080",
            "203.0.113.60:7000",
            "http://203.0.113.70:4000"
        ]
    );
    assert_eq!(neighbours.seeds_and_known(), ["203.0.113.50:28080", node]);
    assert!(neighbours.is_trusted_address("203.0.113.60:7000"));
    assert!(!neighbours.is_trusted_address("203.0.113.60:7001"));

    // A list that is an ordinary one makes its sender one to pass on, and
    // one that begins with the private mark takes that away again.
    let now = Moment::now();
    neighbours.note_peer_answered(node, &["203.0.113.10:28080".to_string()]);
    assert!(neighbours.privacy.peer_has_answered(node, now));
    neighbours.note_peer_answered(node, &["do-not-list".to_string()]);
    assert!(!neighbours.privacy.peer_has_answered(node, now));
}

// Not the Go program's. Found by the third round of outside review, part R13,
// N-10 (c): a node the owner listed in the settings file was called whatever
// its address, also one on the machine's own link (169.254.169.254:80 is where
// many clouds answer questions about the machine) and the address that means
// no address. Such a one is not called now, and the owner is told in one line.
// This machine's own addresses and private networks are called as before: a
// private network and the tests use them. And every one listed is still among
// those the owner named, and so never shut out.
#[test]
fn a_listed_node_on_the_machine_s_own_link_or_at_no_address_is_not_called_and_the_owner_is_told() {
    let net = net_with(&["198.51.100.7"]);
    let neighbours = Neighbours::new(Privacy::new(net, "", Vec::new()), KnownNodes::new());
    let listed: Vec<String> = [
        "169.254.169.254:80",
        "127.0.0.1:28080",
        "[fe80::1]:28080",
        "192.168.1.20:28080",
        "0.0.0.0:28080",
        "10.0.0.5:28080",
        "[::]:28080",
        "seed.example:28080",
        "[::ffff:169.254.1.1]:28080",
        "203.0.113.50:28080",
        "[febf::2]:28080",
        "[fec0::3]:28080",
    ]
    .iter()
    .map(|listed| listed.to_string())
    .collect();
    neighbours.set_owner_lists(listed.clone(), &[], &[]);
    assert_eq!(
        neighbours.seeds_and_known(),
        [
            "127.0.0.1:28080",
            "192.168.1.20:28080",
            "10.0.0.5:28080",
            "seed.example:28080",
            "203.0.113.50:28080",
            "[fec0::3]:28080",
        ],
        "a node on the machine's own link or at no address is called"
    );
    let passed_over = [
        "169.254.169.254:80",
        "[fe80::1]:28080",
        "0.0.0.0:28080",
        "[::]:28080",
        "[::ffff:169.254.1.1]:28080",
        "[febf::2]:28080",
    ];
    assert_eq!(neighbours.passed_over(), passed_over);
    let line = neighbours.passed_over_line().expect("the owner is told");
    assert!(!line.contains('\n'), "{line}");
    for address in passed_over {
        assert!(line.contains(address), "{line}");
    }
    assert_eq!(
        neighbours.privacy.owner_named(),
        listed,
        "a node the owner listed is no longer among those never shut out"
    );

    // With only such nodes listed nobody of them is called, and the seeds
    // do not take their place: the owner listed nodes.
    neighbours.set_owner_lists(vec!["169.254.169.254:80".to_string()], &[], &[]);
    assert_eq!(neighbours.seeds_and_known(), Vec::<String>::new());
    // With none listed, the seeds, and nothing to tell.
    neighbours.set_owner_lists(Vec::new(), &[], &[]);
    assert_eq!(neighbours.seeds_and_known(), ["198.51.100.7:28080"]);
    assert!(neighbours.passed_over().is_empty());
    assert_eq!(neighbours.passed_over_line(), None);
}

// Go: `considerCallingBack` ends in
// `inBackground(func() { defer func() { <-peerCallBackPlaces }(); callPeerBack(address) })`:
// the call is made away from the connection, and its place is given back
// when the call is over.
#[test]
fn a_node_that_said_hello_is_called_back_and_the_place_is_given_back_when_the_call_is_over() {
    let neighbours = Arc::new(Neighbours::new(
        Privacy::new(net_with(&[]), "", Vec::new()),
        KnownNodes::new(),
    ));
    let (called, was_called) = channel::<String>();
    let (go_on, may_go_on) = channel::<()>();
    let may_go_on = std::sync::Mutex::new(may_go_on);
    let called = std::sync::Mutex::new(called);
    neighbours.set_calls(
        Arc::new(|address| address == "203.0.113.50:28080"),
        Arc::new(move |address| {
            let _ = called
                .lock()
                .expect("the channel")
                .send(address.to_string());
            let _ = may_go_on.lock().expect("the channel").recv();
        }),
    );

    neighbours.consider_calling_back("203.0.113.50:28080");
    assert!(
        was_called.recv_timeout(Duration::from_millis(300)).is_err(),
        "this node called itself back"
    );
    neighbours.consider_calling_back("203.0.113.9:28080");
    assert_eq!(
        was_called.recv_timeout(Duration::from_secs(2)).as_deref(),
        Ok("203.0.113.9:28080"),
        "the node that said hello was not called back"
    );
    assert_eq!(neighbours.privacy.calls_back_under_way(), 1);
    go_on.send(()).expect("the call goes on");
    let began = Instant::now();
    while neighbours.privacy.calls_back_under_way() != 0 {
        assert!(
            began.elapsed() < Duration::from_secs(2),
            "the place of a call that was over was not given back"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

// ---------------------------------------------------------------------------
// What faults put in on purpose showed no test tried
// ---------------------------------------------------------------------------

// Go: `isTrustedAddress` begins with `host := hostOfAddress(address)` and
// `if host == "" { return false }`, before it looks at what the owner
// named. An entry of the owner's list that has no host would otherwise
// make every address without one a trusted one.
#[test]
fn an_address_with_no_host_is_never_trusted() {
    let named = vec![
        String::new(),
        "://".to_string(),
        "203.0.113.9:28080".to_string(),
    ];
    let privacy = Privacy::new(net_with(&[]), "", named);
    for address in ["", "  ", "://", "http://", ":28080"] {
        assert!(
            !privacy.is_trusted_address(address),
            "{address:?}, which has no host, is trusted"
        );
    }
    assert!(privacy.is_trusted_address("203.0.113.9:28080"));
}

// Go: `isTrustedAddress` works out `offPort` only
// `if !strings.Contains(address, "://")`, so any port of a seed's machine is
// the seed when it is written as a web address, and not when it is written
// as a host and a port. That is number 57 in `PARITY.md`, and is mended in
// the Rust program: both written forms are read one way. An address is the
// seed's when the host is the seed's and the port is one of the network's
// two; with no port written, the host alone decides, as it did.
#[test]
fn a_seeds_machine_at_another_port_is_not_the_seed_however_the_address_is_written() {
    let privacy = privacy_with(&["198.51.100.7"]);
    let net = NetParams::devnet();
    assert_eq!((net.gossip_port, net.sync_port), (28080, 28081));
    for (address, trusted) in [
        ("198.51.100.7:28080", true),
        ("198.51.100.7:28081", true),
        ("198.51.100.7:9999", false),
        ("198.51.100.7", true),
        ("http://198.51.100.7:28081", true),
        ("http://198.51.100.7:28081/blocks/batch?start=1", true),
        ("http://198.51.100.7:28080/", true),
        ("https://198.51.100.7/x", true),
        ("http://198.51.100.7", true),
        // These two are the seed to the Go program.
        ("http://198.51.100.7:9999/x", false),
        ("http://198.51.100.7:9999", false),
        ("http://203.0.113.9:28081", false),
    ] {
        assert_eq!(privacy.is_trusted_address(address), trusted, "{address}");
    }

    // A node the owner named at a port of its own is trusted exactly as
    // the owner wrote it, in either form, and at the network's own ports.
    let named = vec![
        "http://203.0.113.9:9999".to_string(),
        "203.0.113.10:7777".to_string(),
    ];
    let privacy = Privacy::new(net_with(&[]), "", named);
    for (address, trusted) in [
        ("http://203.0.113.9:9999", true),
        (" http://203.0.113.9:9999 ", true),
        ("http://203.0.113.9:28081", true),
        ("203.0.113.9:28080", true),
        ("203.0.113.10:7777", true),
        ("203.0.113.10:28080", true),
        // Another port of the same machine, in either form. The first two
        // are trusted by the Go program, which reads no port from a web
        // address.
        ("http://203.0.113.9:8888", false),
        ("http://203.0.113.9:9999/x", false),
        ("203.0.113.9:9999", false),
        ("203.0.113.10:8888", false),
    ] {
        assert_eq!(privacy.is_trusted_address(address), trusted, "{address}");
    }
}

// Go: `runRelayUplink` returns `if peerIsBanned(farHost)`, after the
// signature is checked and before anything is made of the message.
#[test]
fn a_node_shut_out_while_a_connection_to_it_is_open_is_heard_no_further() {
    let (mesh, address, far) = an_open_uplink(&[], None);
    let key = mesh.key.clone();
    send_frame(&far, &key, b"RELAY_ACK:a-far-node");
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        mesh.uplinks.live_count(),
        1,
        "set-up: the connection is live"
    );

    mesh.ban("127.0.0.1", "for the test");
    send_frame(&far, &key, b"PEER_LIST:[]");
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        !mesh.heard_from().contains(&address),
        "what a node that is shut out said was still acted on"
    );
    assert!(
        mesh.uplinks.open().is_empty(),
        "the connection to a node that is shut out was kept"
    );
}

// Go: `if strings.Contains(msg, relayFeatureAnnounce) && noteConnectionAnnounces(conn)`
// and then `announceTipDown(conn)`: the newest block is told to a far end
// that says it understands announcements, the first time it says so.
#[test]
fn the_newest_block_is_told_once_to_a_far_end_that_says_announce_and_to_no_other() {
    let (mesh, _address, mut far) = an_open_uplink(&[], None);
    let key = mesh.key.clone();
    mesh.node.tip_height.store(7, Ordering::SeqCst);

    send_frame(&far, &key, b"RELAY_FEATURES:ask");
    assert_eq!(
        heard_within(&mut far, 300),
        Vec::<String>::new(),
        "a far end that did not say announce was told of the newest block"
    );
    send_frame(&far, &key, b"RELAY_FEATURES:ask,announce");
    assert_eq!(
        heard_within(&mut far, 300),
        [format!(
            "BLOCK_ANNOUNCE:{}",
            Announcement {
                height: 7,
                hash: tip_hash()
            }
            .to_json()
        )]
    );
    send_frame(&far, &key, b"RELAY_FEATURES:announce");
    assert_eq!(
        heard_within(&mut far, 300),
        Vec::<String>::new(),
        "the newest block was told a second time"
    );
}

// Go: `handleBlockAnnouncement` lets pass an announcement unless
// `announced.Height > 0 && isLowerHex(announced.Hash, 64)`, on a connection
// the node opened as on any other.
#[test]
fn an_announcement_on_a_connection_a_node_opened_is_followed_only_if_it_names_a_block() {
    let (mesh, _address, mut far) = an_open_uplink(&[], None);
    let key = mesh.key.clone();
    let announce = |height: i64, hash: String| {
        format!("BLOCK_ANNOUNCE:{}", Announcement { height, hash }.to_json())
    };
    let good = format!("{:064x}", 0xabc);

    send_frame(&far, &key, announce(9, good.to_uppercase()).as_bytes());
    send_frame(&far, &key, announce(9, "abc".to_string()).as_bytes());
    send_frame(&far, &key, announce(0, good.clone()).as_bytes());
    send_frame(&far, &key, announce(-3, good.clone()).as_bytes());
    assert_eq!(
        heard_within(&mut far, 400),
        Vec::<String>::new(),
        "an announcement that names no block was followed"
    );
    assert!(mesh.relay.followed_blocks().is_empty());

    send_frame(&far, &key, announce(9, good.clone()).as_bytes());
    assert_eq!(
        heard_within(&mut far, 400),
        [format!(
            "BLOCK_REQUEST:{}",
            Announcement {
                height: 9,
                hash: good
            }
            .to_json()
        )]
    );
}

// Go, in `runRelayUplink`: a list that can be read and begins with the
// private mark has `forgetPeerAnswered` and `forgetCachedPeer` called; any
// other list, one that cannot be read too, has `rememberReachablePeer`
// called; and a far end that gives this node's own name back has
// `forgetCachedPeer` called. The connections of these tests are to this
// machine, which a node never remembers, so what is checked is what the
// node was asked to remember and to forget.
#[test]
fn what_comes_down_a_connection_a_node_opened_decides_whether_the_far_end_is_remembered() {
    let (mesh, address, far) = an_open_uplink(&[], None);
    let key = mesh.key.clone();
    let asked = |mesh: &Mesh<TestNode>| {
        std::thread::sleep(Duration::from_millis(300));
        (
            mesh.node.remembered.lock().expect("the list").len(),
            mesh.node.forgotten.lock().expect("the list").len(),
        )
    };

    send_frame(&far, &key, b"PEER_LIST:[]");
    assert_eq!(asked(&mesh), (1, 0), "an ordinary list");
    send_frame(&far, &key, b"PEER_LIST:nonsense");
    assert_eq!(asked(&mesh), (2, 0), "a list that cannot be read");
    send_frame(&far, &key, b"PEER_LIST:[\"do-not-list\"]");
    assert_eq!(asked(&mesh), (2, 1), "a private node's list");
    send_frame(
        &far,
        &key,
        format!("RELAY_ACK:{}", mesh.instance_id).as_bytes(),
    );
    assert_eq!(asked(&mesh), (2, 2), "this node's own name");
    for list in [&mesh.node.remembered, &mesh.node.forgotten] {
        assert!(
            list.lock()
                .expect("the list")
                .iter()
                .all(|noted| *noted == address),
            "an address other than the far end's was noted"
        );
    }
    assert!(mesh.uplinks.is_self(&address));
}

// Go: `noteAnswerFrom(address)` is called for a `RELAY_ACK` and for a
// `PEER_LIST` on a connection the node opened, and counts as a seed's
// answer `if isTrustedAddress(address)`.
#[test]
fn a_seed_that_answers_down_a_connection_a_node_opened_has_answered() {
    let long_ago = || Moment::now().plus(-200 * SECOND);
    for message in ["RELAY_ACK:a-seed", "PEER_LIST:[]"] {
        let (mesh, _address, far) = an_open_uplink(&["127.0.0.1"], None);
        let privacy = &mesh.node.neighbours.privacy;
        privacy.count_seed_silence_from(long_ago());
        assert!(privacy.seeds_have_gone_quiet(Moment::now()), "set-up");
        send_frame(&far, &mesh.key, message.as_bytes());
        std::thread::sleep(Duration::from_millis(300));
        assert!(
            !privacy.seeds_have_gone_quiet(Moment::now()),
            "{message:?} from a seed did not count as a seed's answer"
        );
    }
    // What a node that is no seed says does not.
    let (mesh, _address, far) = an_open_uplink(&["198.51.100.7"], None);
    let privacy = &mesh.node.neighbours.privacy;
    privacy.count_seed_silence_from(long_ago());
    send_frame(&far, &mesh.key, b"RELAY_ACK:a-stranger");
    send_frame(&far, &mesh.key, b"PEER_LIST:[]");
    std::thread::sleep(Duration::from_millis(300));
    assert!(privacy.seeds_have_gone_quiet(Moment::now()));
}

// Go: `defer conn.Close()` in `runRelayUplink`. The connection is closed
// when the routine ends, whoever else still names it: here the table of
// announced blocks, which keeps the connection of a node waiting to be
// asked.
#[test]
fn a_connection_a_node_opened_is_closed_when_it_ends_though_a_table_still_names_it() {
    let (mesh, _address, mut far) = an_open_uplink(&[], None);
    let key = mesh.key.clone();
    // Another node announced the block first, down a connection of its own.
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let _other_far = TcpStream::connect(listener.local_addr().expect("its address"))
        .expect("a connection to this machine");
    let (near, _) = listener.accept().expect("the other end");
    let other = Line::open(near, &key);
    let wanted = Announcement {
        height: 9,
        hash: format!("{:064x}", 900),
    };
    mesh.follow(&other, "10.0.0.1", &wanted);
    send_frame(
        &far,
        &key,
        format!("BLOCK_ANNOUNCE:{}", wanted.to_json()).as_bytes(),
    );
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        mesh.relay
            .followed(&wanted.hash)
            .expect("a block that is followed")
            .waiting
            .len(),
        1,
        "set-up: the far end waits to be asked for the block"
    );

    // A message that is not signed ends the connection.
    let mut unsigned = 3u32.to_be_bytes().to_vec();
    unsigned.extend_from_slice(&[0u8; 32]);
    unsigned.extend_from_slice(b"xyz");
    far.write_all(&unsigned).expect("sent");
    far.set_read_timeout(Some(Duration::from_secs(2)))
        .expect("a time limit");
    let hung_up = loop {
        match read_frame(&mut far) {
            Ok(_) => {}
            Err(cvn_net::wire::FrameError::Io(
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock,
                _,
            )) => break false,
            Err(_) => break true,
        }
    };
    assert!(
        hung_up,
        "two seconds after it ended, the connection was still open at the far end"
    );
}

// ---------------------------------------------------------------------------
// Mended in the Rust program: two tables that only ever grew
// ---------------------------------------------------------------------------

// The Go program keeps the moments before which an address is not called
// again for as long as it runs: each address another node's list names that
// cannot be called adds one, up to 200 names in ten minutes, and none is
// ever taken out (number 59 in `PARITY.md`). A moment that has passed keeps
// nobody from being called, so here it is forgotten at the next look. Who is
// called, and when, is the same.
#[test]
fn a_moment_before_which_an_address_is_not_called_is_forgotten_once_it_has_passed() {
    let uplinks = Uplinks::new();
    let now = Instant::now();
    for number in 0..300 {
        let address = format!("10.0.{}.{}:28080", number / 250, number % 250);
        uplinks.ended(&address, false, RETRY_AFTER_FAILURE, now);
    }
    // One is left alone for longer.
    uplinks.ended("10.9.9.9:28080", false, 2 * RETRY_AFTER_FAILURE, now);
    assert_eq!(uplinks.kept().1, 301);
    let nobody: Vec<String> = Vec::new();

    let just_before = now + RETRY_AFTER_FAILURE - Duration::from_secs(1);
    assert!(
        uplinks
            .to_open(&nobody, |_| true, |_| false, just_before)
            .is_empty()
    );
    assert_eq!(uplinks.kept().1, 301, "forgotten before its moment");
    // Still left alone until the moment, as before.
    let one = ["10.0.0.7:28080".to_string()];
    assert!(
        uplinks
            .to_open(&one, |_| true, |_| false, just_before)
            .is_empty()
    );

    // At the moment itself the address may be called again, and what kept
    // it is gone.
    let at_the_moment = now + RETRY_AFTER_FAILURE;
    assert_eq!(
        uplinks.to_open(&one, |_| true, |_| false, at_the_moment),
        one
    );
    assert_eq!(uplinks.kept().1, 1, "the moments that passed were kept");
    assert!(uplinks.retry_not_until("10.9.9.9:28080").is_some());
    assert_eq!(uplinks.retry_not_until("10.0.0.8:28080"), None);
}

// The Go program never forgets an address that turned out to be the node
// itself, and a far end that sends a node's own name back makes any address
// one. Here such an address is tried once more after an hour, and noted
// again if it still is the node; and no more than 200 are kept, the one
// noted longest ago making way.
#[test]
fn an_address_that_turned_out_to_be_this_node_is_tried_again_after_an_hour() {
    let uplinks = Uplinks::new();
    let now = Instant::now();
    let own = ["203.0.113.2:28080".to_string()];
    uplinks.note_self_at(&own[0], now);
    assert!(uplinks.is_self(&own[0]));
    assert!(uplinks.to_open(&own, |_| true, |_| false, now).is_empty());
    assert!(
        uplinks
            .to_open(&own, |_| true, |_| false, now + SELF_REMEMBERED_FOR)
            .is_empty(),
        "tried again before the hour was over"
    );
    assert!(uplinks.is_self(&own[0]));
    let later = now + SELF_REMEMBERED_FOR + Duration::from_secs(1);
    assert_eq!(uplinks.to_open(&own, |_| true, |_| false, later), own);
    assert!(!uplinks.is_self(&own[0]), "it was not forgotten");
    assert_eq!(uplinks.kept().0, 0);
}

#[test]
fn no_more_than_two_hundred_addresses_are_kept_as_this_node_s_own() {
    assert_eq!(MAX_PEER_MAP_CAPACITY, 200);
    let uplinks = Uplinks::new();
    let now = Instant::now();
    let address = |number: usize| format!("10.1.{}.{}:28080", number / 250, number % 250);
    for number in 0..200 {
        uplinks.note_self_at(&address(number), now + Duration::from_millis(number as u64));
    }
    assert_eq!(uplinks.kept().0, 200);
    // One that is noted already is noted afresh and drives nobody out.
    uplinks.note_self_at(&address(5), now + Duration::from_secs(1));
    assert_eq!(uplinks.kept().0, 200);
    assert!(
        uplinks.is_self(&address(0)),
        "noting an address again drove another out"
    );
    // A new one drives out the one noted longest ago.
    uplinks.note_self_at(&address(200), now + Duration::from_secs(2));
    assert_eq!(uplinks.kept().0, 200);
    assert!(!uplinks.is_self(&address(0)), "the oldest did not make way");
    assert!(uplinks.is_self(&address(1)));
    assert!(uplinks.is_self(&address(5)));
    assert!(uplinks.is_self(&address(200)));
    // And the next new one drives out the next oldest, not the one that
    // was noted afresh.
    uplinks.note_self_at(&address(201), now + Duration::from_secs(3));
    assert!(!uplinks.is_self(&address(1)));
    assert!(uplinks.is_self(&address(5)));
}

// ---------------------------------------------------------------------------
// Mended in the Rust program: a connection that was over early
// ---------------------------------------------------------------------------

// The table behind the mend of number 58. A stranger whose connections are
// over within two minutes, one after another, is left alone for two
// minutes, then four, then eight, and never for more than an hour. A
// connection that lasted forgets what went before. A seed, or a node the
// owner named, is left alone for its twenty seconds each time and no
// longer.
#[test]
fn a_stranger_whose_connections_keep_ending_early_is_left_alone_twice_as_long_each_time() {
    assert_eq!(UPLINK_PROVED_AFTER, Duration::from_secs(120));
    assert_eq!(RETRY_AT_MOST, Duration::from_secs(3600));
    let uplinks = Uplinks::new();
    let now = Instant::now();
    let stranger = "203.0.113.90:28080";
    let left = |uplinks: &Uplinks, at: Instant| {
        uplinks
            .retry_not_until(stranger)
            .map(|until| until.saturating_duration_since(at))
    };
    let mut at = now;
    for wait in [120u64, 240, 480, 960, 1920, 3600, 3600] {
        uplinks.ended_early(stranger, RETRY_AFTER_FAILURE, true, at);
        assert_eq!(left(&uplinks, at), Some(Duration::from_secs(wait)));
        // While it is left alone it is not called; at the moment it is.
        let wanted = [stranger.to_string()];
        let just_before = at + Duration::from_secs(wait - 1);
        assert!(
            uplinks
                .to_open(&wanted, |_| true, |_| false, just_before)
                .is_empty()
        );
        at += Duration::from_secs(wait);
        assert_eq!(uplinks.to_open(&wanted, |_| true, |_| false, at), wanted);
    }

    // A connection that lasted: the next early end counts as the first.
    uplinks.ended(stranger, true, RETRY_AFTER_FAILURE, at);
    assert_eq!(uplinks.retry_not_until(stranger), None);
    uplinks.ended_early(stranger, RETRY_AFTER_FAILURE, true, at);
    assert_eq!(left(&uplinks, at), Some(RETRY_AFTER_FAILURE));

    // A seed is left alone for its own wait each time.
    let seed = "203.0.113.91:28080";
    for _ in 0..5 {
        uplinks.ended_early(seed, RETRY_A_SEED, false, at);
        assert_eq!(
            uplinks.retry_not_until(seed),
            Some(at + RETRY_A_SEED),
            "a seed was left alone for longer"
        );
    }
}

// A node that sent a block with false work is kept away for ten minutes
// (`BAD_WORK_KEEPS_AWAY`), and its connection is over at once. The early
// end does not bring that moment nearer.
#[test]
fn an_early_end_does_not_bring_nearer_a_moment_that_is_further_off() {
    let uplinks = Uplinks::new();
    let now = Instant::now();
    let address = "203.0.113.92:28080";
    uplinks.keep_away(address, now + Duration::from_secs(600));
    uplinks.ended_early(address, RETRY_AFTER_FAILURE, true, now);
    assert_eq!(
        uplinks.retry_not_until(address),
        Some(now + Duration::from_secs(600))
    );
    // And a nearer one is moved out to the wait.
    let other = "203.0.113.93:28080";
    uplinks.keep_away(other, now + Duration::from_secs(5));
    uplinks.ended_early(other, RETRY_AFTER_FAILURE, true, now);
    assert_eq!(
        uplinks.retry_not_until(other),
        Some(now + RETRY_AFTER_FAILURE)
    );
}

// How often an address's connections were over early is kept for two hours
// after the last of them, and then forgotten, so that this table does not
// only ever grow either.
#[test]
fn how_often_an_address_ended_early_is_forgotten_two_hours_after_the_last_time() {
    let uplinks = Uplinks::new();
    let now = Instant::now();
    let address = "203.0.113.94:28080";
    let nobody: Vec<String> = Vec::new();
    uplinks.ended_early(address, RETRY_AFTER_FAILURE, true, now);
    uplinks.ended_early(address, RETRY_AFTER_FAILURE, true, now);
    // Two hours on it is still remembered: the third is eight minutes.
    let two_hours = now + 2 * RETRY_AT_MOST;
    uplinks.to_open(&nobody, |_| true, |_| false, two_hours);
    uplinks.ended_early(address, RETRY_AFTER_FAILURE, true, two_hours);
    assert_eq!(
        uplinks.retry_not_until(address),
        Some(two_hours + Duration::from_secs(480))
    );
    // A second more than two hours after that, it is forgotten: the next
    // is two minutes again.
    let later = two_hours + 2 * RETRY_AT_MOST + Duration::from_secs(1);
    uplinks.to_open(&nobody, |_| true, |_| false, later);
    uplinks.ended_early(address, RETRY_AFTER_FAILURE, true, later);
    assert_eq!(
        uplinks.retry_not_until(address),
        Some(later + RETRY_AFTER_FAILURE)
    );
}

// The doubling wait is for a far end that showed itself a node of this
// network. One that could not be called at all, or took the call and never
// showed itself, is left alone for two minutes each time, however often,
// as in the Go program (`relayRetryAfterFailure`): most addresses a node is
// told of are simply not there, and are no attack.
#[test]
fn an_address_that_cannot_be_called_is_left_alone_two_minutes_each_time_and_no_longer() {
    // An address of this machine where nothing listens.
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    let port = listener.local_addr().expect("its address").port();
    drop(listener);
    let mesh = mesh_with(port, &[], None);
    for time in 1..=3 {
        mesh.run_uplink(&address, "a-near-node");
        let until = mesh
            .uplinks
            .retry_not_until(&address)
            .expect("a moment before which it is not called again");
        let left = until.saturating_duration_since(Instant::now());
        assert!(
            left > RETRY_AFTER_FAILURE - Duration::from_secs(5) && left <= RETRY_AFTER_FAILURE,
            "after {time} calls that failed it is left alone for {left:?}"
        );
    }
}

// ---------------------------------------------------------------------------
// Odd things of the Go program that are mended in the Rust program
// ---------------------------------------------------------------------------

// Go: `runRelayUplink` notes every entry `listedPeerAddress` takes that does
// not begin "127.0.0.1", so any other loopback address another node names
// becomes one to call (number 40 in `PARITY.md`). Mended: only for a node
// that was itself given a loopback address to live at. An entry with a zone
// is one to call for neither.
#[test]
fn a_loopback_address_another_node_named_is_one_to_call_only_for_a_node_that_lives_at_one() {
    let listed: Vec<String> = [
        "127.77.3.4:28080",
        "[::1]:28080",
        "[::ffff:203.0.113.9%eth0]:28080",
        "203.0.113.20:28080",
    ]
    .iter()
    .map(|entry| entry.to_string())
    .collect();
    let now = Instant::now();

    let uplinks = Uplinks::new();
    uplinks.note_candidates(&listed, 28080, false, |_| false, now);
    assert_eq!(uplinks.candidates(), ["203.0.113.20:28080"]);

    let one_of_several = Uplinks::new();
    one_of_several.note_candidates(&listed, 28080, true, |_| false, now);
    assert_eq!(
        one_of_several.candidates(),
        ["127.77.3.4:28080", "203.0.113.20:28080", "[::1]:28080"]
    );
}

// The same mend (number 40), through a connection the node opened. The node
// of `an_open_uplink` was given no address to live at (its own host is
// empty), so it does not live at loopback, though the far end it dialled is
// on this machine. By hand: the far end answers with a list of four nodes,
// three at loopback (127.77.3.4, ::1 and 127.0.0.1, all at the network's
// port) and one at 203.0.113.20. This node is not one of several on one
// machine, so the three loopback entries are passed over and only the
// fourth is noted as one to call. That the list was read at all is shown by
// the fourth being noted.
#[test]
fn a_far_end_that_lists_loopback_nodes_gives_a_node_that_does_not_live_there_none_to_call() {
    let (mesh, address, far) = an_open_uplink(&[], None);
    let port = address.rsplit(':').next().expect("a port").to_string();
    let list = [
        format!("127.77.3.4:{port}"),
        format!("[::1]:{port}"),
        format!("127.0.0.1:{port}"),
        format!("203.0.113.20:{port}"),
    ];
    let listed = serde_json::to_string(&list).expect("a list");
    send_frame(&far, &mesh.key, format!("PEER_LIST:{listed}").as_bytes());
    assert!(
        comes_true(|| !mesh.uplinks.candidates().is_empty()),
        "the list was not read"
    );
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(mesh.uplinks.candidates(), [format!("203.0.113.20:{port}")]);
}

/// What each name stands for, for a test: a table the test may change.
type Names = Arc<Mutex<std::collections::HashMap<&'static str, Vec<&'static str>>>>;

/// A stand-in for looking a name up. It reads the table, and writes down
/// each name it is asked for. No test asks the network.
fn looked_up_in(names: &Names, asked: &Arc<Mutex<Vec<String>>>) -> cvn_net::private::LookUp {
    let (names, asked) = (names.clone(), asked.clone());
    Arc::new(move |name: &str| {
        asked
            .lock()
            .expect("the names asked")
            .push(name.to_string());
        names
            .lock()
            .expect("the table")
            .get(name)
            .map(|numbers| {
                numbers
                    .iter()
                    .map(|number| number.parse().expect("a number"))
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// Whether something comes true within ten seconds.
fn comes_true(what: impl Fn() -> bool) -> bool {
    let begun = Instant::now();
    while !what() {
        if begun.elapsed() > Duration::from_secs(10) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    true
}

// Go: `isNeverRefused` compares the name the limits keep for an address with
// the nodes the owner named, as the owner wrote them. A node named by name
// is in that list as its name, which no number matches, so it is refused
// like a stranger (number 37 in `PARITY.md`). Mended: the names are looked
// up when the owner's lists are handed over, and the numbers they stand for
// are kept, by the names the limits keep, for whoever asks.
//
// By hand. The owner names node.example (three numbers: an IPv4 address, an
// IPv6 address, and an IPv4 address in its IPv6 form), other.example (one),
// nowhere.example (which stands for nothing), and two nodes by number.
#[test]
fn the_numbers_a_name_the_owner_wrote_stands_for_are_kept_and_a_name_that_fails_changes_nothing() {
    let privacy = privacy_with(&["198.51.100.7"]);
    let names: Names = Arc::default();
    names.lock().unwrap().extend([
        (
            "node.example",
            vec!["203.0.113.80", "2001:db8:5:6::9", "::ffff:203.0.113.82"],
        ),
        ("other.example", vec!["203.0.113.81"]),
    ]);
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let look_up = looked_up_in(&names, &asked);
    let is = |key: &str| privacy.is_number_of_a_named_node(key);
    let looked_up = |privacy: &Privacy| {
        privacy
            .look_up_owner_named(look_up.clone())
            .expect("a name to look up")
            .join()
            .expect("the looking up");
    };

    // Nobody is named but the seed, by number: there is nothing to look up.
    assert!(privacy.look_up_owner_named(look_up.clone()).is_none());
    assert!(asked.lock().unwrap().is_empty());

    privacy.set_owner_named(
        [
            "node.example:28080",
            "203.0.113.50:28080",
            "http://other.example:4000",
            "nowhere.example",
            " node.example:28080 ",
            "http://[2001:db8::7]:28081",
        ]
        .map(String::from)
        .to_vec(),
    );
    looked_up(&privacy);
    // Each name is asked once, and no number is.
    assert_eq!(
        *asked.lock().unwrap(),
        ["node.example", "nowhere.example", "other.example"]
    );
    for key in [
        "203.0.113.80",
        "2001:db8:5:6::/64",
        "203.0.113.82",
        "203.0.113.81",
    ] {
        assert!(is(key), "{key} is not known as a named node's");
    }
    // Not the names themselves, not an address as it is written where the
    // limits keep its first 64 bits, not a neighbour's number, and not a
    // node the owner named by number, which is never refused as it always
    // was.
    for key in [
        "node.example",
        "nowhere.example",
        "2001:db8:5:6::9",
        "203.0.113.83",
        "203.0.113.50",
        "",
    ] {
        assert!(!is(key), "{key:?} is known as a named node's");
    }

    // The name can no longer be looked up: what was known of it is kept.
    names.lock().unwrap().remove("node.example");
    looked_up(&privacy);
    assert!(is("203.0.113.80") && is("2001:db8:5:6::/64") && is("203.0.113.82"));
    // It stands for another number now: that one, and no longer the others.
    names
        .lock()
        .unwrap()
        .insert("node.example", vec!["203.0.113.90"]);
    looked_up(&privacy);
    assert!(is("203.0.113.90"));
    assert!(!is("203.0.113.80") && !is("2001:db8:5:6::/64") && !is("203.0.113.82"));
    assert!(is("203.0.113.81"));

    // The owner no longer names it: what was known of it is let go at once,
    // before anything is looked up again.
    privacy.set_owner_named(vec!["http://other.example:4000".to_string()]);
    let looking_up = privacy
        .look_up_owner_named(look_up.clone())
        .expect("a name to look up");
    assert!(!is("203.0.113.90"));
    looking_up.join().expect("the looking up");
    assert!(is("203.0.113.81"));
    // Nobody is named by name: nothing is known, and nothing is looked up.
    privacy.set_owner_named(vec!["203.0.113.50:28080".to_string()]);
    assert!(privacy.look_up_owner_named(look_up.clone()).is_none());
    assert!(!is("203.0.113.81"));
}

// The same mend (number 37): the stand-ins above never ask the machine, so
// this asks it. By hand: "localhost" is a name every machine knows as the
// loopback number, 127.0.0.1 or ::1 (one or both, as the machine answers),
// so at least one of the two is found and every number found is a loopback
// number. No name is asked that the machine does not know by itself: such a
// question would go to a name server outside it.
#[test]
fn the_machine_is_asked_what_numbers_a_name_stands_for() {
    let found = cvn_net::private::numbers_of_a_name("localhost");
    assert!(
        found.iter().any(|number| number.is_loopback()),
        "localhost stands for a loopback number, but {found:?} was found"
    );
    assert!(found.iter().all(|number| number.is_loopback()), "{found:?}");
}

// The same mend (number 37): nobody waits while a name is looked up, and an
// answer that comes when the owner's lists have been handed over again is
// let go. The stand-in holds its answer for slow.example until the test
// lets it go. If it is not let go within ten seconds it answers all the
// same, so that a program that waited for it fails here and does not hang.
#[test]
fn nobody_waits_while_a_name_is_looked_up_and_an_answer_for_older_lists_is_let_go() {
    let (let_go, held) = channel::<()>();
    let held = Mutex::new(held);
    let look_up: cvn_net::private::LookUp = Arc::new(move |name: &str| match name {
        "slow.example" => {
            let _ = held
                .lock()
                .expect("the hold")
                .recv_timeout(Duration::from_secs(10));
            vec!["203.0.113.70".parse().expect("a number")]
        }
        "quick.example" => vec!["203.0.113.71".parse().expect("a number")],
        _ => Vec::new(),
    });
    let net = net_with(&["198.51.100.7"]);
    let privacy = Privacy::new(net.clone(), "", vec!["slow.example:28080".to_string()]);
    let is = |key: &str| privacy.is_number_of_a_named_node(key);

    let begun = Instant::now();
    let slow = privacy
        .look_up_owner_named(look_up.clone())
        .expect("a name to look up");
    assert!(
        begun.elapsed() < Duration::from_secs(5),
        "the node waited for a name to be looked up"
    );
    assert!(!is("203.0.113.70"), "the answer is in before it was given");

    // The lists are handed over again, with another name, and its answer
    // comes. Then the first answer comes, too late.
    privacy.set_owner_named(vec!["quick.example:28080".to_string()]);
    privacy
        .look_up_owner_named(look_up.clone())
        .expect("a name to look up")
        .join()
        .expect("the looking up");
    assert!(is("203.0.113.71"));
    let_go.send(()).expect("the stand-in is waiting");
    slow.join().expect("the looking up");
    assert!(
        !is("203.0.113.70"),
        "an answer for lists handed over before was put in"
    );
    assert!(is("203.0.113.71"));

    // A node is told how to look a name up once, and from then on looks up
    // the names each time the owner's lists are handed over.
    let neighbours = Neighbours::new(Privacy::new(net, "", Vec::new()), KnownNodes::new());
    let is = |key: &str| neighbours.privacy.is_number_of_a_named_node(key);
    neighbours.set_owner_lists(vec!["quick.example:28080".to_string()], &[], &[]);
    neighbours.look_names_up_with(look_up);
    assert!(
        comes_true(|| is("203.0.113.71")),
        "named before it was told how"
    );
    neighbours.set_owner_lists(Vec::new(), &["slow.example:28080".to_string()], &[]);
    assert!(!is("203.0.113.71"), "no longer named, and still known");
    let_go.send(()).expect("the stand-in is waiting");
    assert!(comes_true(|| is("203.0.113.70")), "named with --connect");
}

// Not the Go program's (see `relay_at_the_limits.rs`, "A place among those
// blocks are pushed to"). A node told that the far end has no place for it
// tells its owner, does not count that connection as one that brings it
// blocks, asks for a place again with each hello, and counts it once it is
// told a place is its own.
#[test]
fn a_node_told_it_has_no_place_says_so_and_asks_again_with_each_hello() {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    let mesh = mesh_at(28080);
    let key: MessageKey = mesh.key.clone();
    assert_eq!(mesh.open_uplinks(std::slice::from_ref(&address)).len(), 1);
    let (mut far, _) = listener.accept().expect("the node calls");
    let first = heard_within(&mut far, 300);
    assert_eq!(
        first.get(1).map(String::as_str),
        Some("RELAY_FEATURES:announce,ask,place"),
        "it does not say that it understands: {first:?}"
    );

    send_frame(&far, &key, b"RELAY_ACK:the-far-node");
    send_frame(&far, &key, b"RELAY_PLACE:none");
    assert!(
        comes_true(|| mesh.uplinks.without_place_count() == 1),
        "the node did not note that it has no place"
    );
    assert_eq!(
        mesh.uplinks.live_count(),
        0,
        "it counts a feed it is not sent"
    );
    let said: Vec<String> = mesh
        .take_said()
        .iter()
        .map(|said| said.to_string())
        .collect();
    assert!(
        said.contains(&format!(
            "📡 [RELAY] {address} has no place free among the nodes it pushes blocks to, and sends this node none. This node asks it for a place again every 15 seconds. While no other node sends it blocks, it looks for newer ones every 5 seconds."
        )),
        "{said:?}"
    );

    // With its next hello, fifteen seconds on, it asks for a place again.
    let later = heard_within(&mut far, 16_500);
    assert!(
        later.contains(&format!("RELAY_SUBSCRIBE:{}", mesh.instance_id)),
        "it did not ask again: {later:?}"
    );
    send_frame(&far, &key, b"RELAY_PLACE:held");
    assert!(
        comes_true(|| mesh.uplinks.live_count() == 1 && mesh.uplinks.without_place_count() == 0),
        "the place it was given was not noted"
    );
    let said: Vec<String> = mesh
        .take_said()
        .iter()
        .map(|said| said.to_string())
        .collect();
    assert!(
        said.contains(&format!(
            "📡 [RELAY] {address} has a place for this node now. Live block feed open through it."
        )),
        "{said:?}"
    );
    drop(far);
}

// Not the Go program's. A node hears that a feed is open only once the far
// end has had its chance to say otherwise: the line is written at the
// first message after the far end's answer, and never if that message
// says there is no place. Until 13 December 2026 it wrote "Live block
// feed open" at the answer, a line before the one that said it was not.
#[test]
fn a_node_told_at_once_that_it_has_no_place_never_says_a_feed_is_open() {
    let feed_lines = |mesh: &Mesh<TestNode>| -> Vec<String> {
        mesh.take_said()
            .iter()
            .map(|said| said.to_string())
            .filter(|line| line.contains("Live block feed open"))
            .collect()
    };

    // No place: the answer, then the word.
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    let mesh = mesh_at(28080);
    let key: MessageKey = mesh.key.clone();
    assert_eq!(mesh.open_uplinks(std::slice::from_ref(&address)).len(), 1);
    let (mut far, _) = listener.accept().expect("the node calls");
    heard_within(&mut far, 300);
    send_frame(&far, &key, b"RELAY_ACK:the-far-node");
    send_frame(&far, &key, b"RELAY_PLACE:none");
    send_frame(&far, &key, b"RELAY_FEATURES:announce");
    assert!(
        comes_true(|| mesh.uplinks.without_place_count() == 1),
        "the node did not note that it has no place"
    );
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        feed_lines(&mesh),
        Vec::<String>::new(),
        "it said a feed was open on a connection it is sent nothing on"
    );
    drop(far);

    // A place, or an older program that says nothing of places: the line
    // is written at the next message, once.
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    let mesh = mesh_at(28080);
    let key: MessageKey = mesh.key.clone();
    assert_eq!(mesh.open_uplinks(std::slice::from_ref(&address)).len(), 1);
    let (mut far, _) = listener.accept().expect("the node calls");
    heard_within(&mut far, 300);
    send_frame(&far, &key, b"RELAY_ACK:the-far-node");
    assert!(
        comes_true(|| mesh.uplinks.live_count() == 1),
        "the connection is counted from the answer on"
    );
    send_frame(&far, &key, b"RELAY_FEATURES:announce");
    let lines = Mutex::new(Vec::new());
    assert!(
        comes_true(|| {
            let mut lines = lines.lock().expect("the lines");
            lines.extend(feed_lines(&mesh));
            !lines.is_empty()
        }),
        "it never said that a feed is open"
    );
    send_frame(&far, &key, b"RELAY_FEATURES:announce");
    std::thread::sleep(Duration::from_millis(300));
    let mut lines = lines.into_inner().expect("the lines");
    lines.extend(feed_lines(&mesh));
    assert_eq!(
        lines,
        vec![format!(
            "📡 [RELAY] Live block feed open through {address} (no port forwarding needed to receive blocks)."
        )]
    );
    drop(far);
}

// Not the Go program's. Found by the third round of outside review, part
// R11, C-01. A node notes that a call it made failed or was hung up on,
// until a far end says it will push blocks to it; the node's look for
// newer blocks goes by that (`lag_watch_is_due` in the node's `run.rs`).
// A call that turned out to be to the node itself is not such a call: a
// node alone on a network of its own has lost nothing.
#[test]
fn a_call_that_failed_or_was_hung_up_on_is_noted_until_a_feed_is_open() {
    let now = Instant::now();
    let seed = "198.51.100.7:28080".to_string();
    let call = |uplinks: &Uplinks| {
        uplinks.to_open(std::slice::from_ref(&seed), |_| true, |_| false, now);
    };
    let uplinks = Uplinks::new();
    assert!(!uplinks.has_lost_a_call(), "nobody has been called");
    call(&uplinks);
    assert!(!uplinks.has_lost_a_call(), "the call is still being made");
    uplinks.ended(&seed, false, Duration::ZERO, now);
    assert!(uplinks.has_lost_a_call(), "a call that could not be made");
    call(&uplinks);
    assert!(uplinks.has_lost_a_call(), "called again, and no answer yet");
    uplinks.note_live(&seed);
    assert!(!uplinks.has_lost_a_call(), "a feed is open");
    uplinks.ended(&seed, true, Duration::ZERO, now);
    assert!(uplinks.has_lost_a_call(), "a feed that closed");

    let uplinks = Uplinks::new();
    call(&uplinks);
    uplinks.ended_early(&seed, Duration::ZERO, false, now);
    assert!(uplinks.has_lost_a_call(), "hung up on after a moment");

    let uplinks = Uplinks::new();
    call(&uplinks);
    uplinks.note_self(&seed);
    uplinks.ended_early(&seed, Duration::ZERO, false, now);
    assert!(
        !uplinks.has_lost_a_call(),
        "a call to this node itself counts as one that was lost"
    );
}

// Not the Go program's. The same over real connections, the three ways a
// seed whose 600 places are all taken meets a caller: a seed of a version
// of 15 December 2026 says `RELAY_PLACE:none` and hangs up (the fake seed
// here says it itself); a seed of any other release hangs up with nothing
// said; and a seed that is not there at all. In each
// the node has lost a call and counts no feed. Of the first it does not
// tell its owner that the seed "has no place free among the nodes it
// pushes blocks to": that line is for a connection that stays open, and
// this one is called again every 20 seconds.
#[test]
fn a_node_a_full_seed_hangs_up_on_has_lost_a_call_whether_or_not_it_was_told() {
    // Told, and hung up on.
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    let mesh = mesh_at(28080);
    let key: MessageKey = mesh.key.clone();
    assert!(!mesh.uplinks.has_lost_a_call());
    assert_eq!(mesh.open_uplinks(std::slice::from_ref(&address)).len(), 1);
    let (far, _) = listener.accept().expect("the node calls");
    send_frame(&far, &key, b"RELAY_PLACE:none");
    far.shutdown(Shutdown::Write).expect("hanging up");
    assert!(
        comes_true(|| mesh.uplinks.has_lost_a_call() && mesh.uplinks.open().is_empty()),
        "a node told there is no place and hung up on did not note the call as lost"
    );
    assert_eq!(mesh.uplinks.live_count(), 0);
    let said: Vec<String> = mesh
        .take_said()
        .iter()
        .map(|said| said.to_string())
        .collect();
    assert_eq!(
        said,
        Vec::<String>::new(),
        "the owner is told a line about a connection that is already over"
    );
    drop(far);

    // Hung up on with nothing said, as a seed of an older release does.
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    let mesh = mesh_at(28080);
    assert_eq!(mesh.open_uplinks(std::slice::from_ref(&address)).len(), 1);
    let (far, _) = listener.accept().expect("the node calls");
    drop(far);
    assert!(
        comes_true(|| mesh.uplinks.has_lost_a_call() && mesh.uplinks.open().is_empty()),
        "a node hung up on with nothing said did not note the call as lost"
    );

    // Nobody there.
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    drop(listener);
    let mesh = mesh_at(28080);
    assert_eq!(mesh.open_uplinks(std::slice::from_ref(&address)).len(), 1);
    assert!(
        comes_true(|| mesh.uplinks.has_lost_a_call() && mesh.uplinks.open().is_empty()),
        "a node whose call could not be made did not note the call as lost"
    );
}
