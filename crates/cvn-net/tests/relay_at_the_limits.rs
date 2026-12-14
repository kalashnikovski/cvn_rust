//! How a block travels, and how one node asks another about its chain,
//! exactly at each limit.
//!
//! These are not translated from Go tests, and not held to an answer of the
//! Go program. That program reads the machine's clock, so nothing can be
//! asked of it at an exact moment: its answers in `vectors/relay.json` keep
//! clear of every limit. Here the moment is handed in, so each limit is tried
//! to the nanosecond. Every figure and every comparison (`>` or `>=`) below
//! was worked out by hand from the Go code named beside it, in
//! `block_relay.go` and `chain_ask.go`, and not from the Rust.

use std::collections::HashSet;
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;
use std::sync::{Arc, mpsc::RecvTimeoutError};
use std::time::{Duration, Instant};

use cvn_core::wire::Block;
use cvn_net::asks::{
    Asks, Question, blocks_for_wire, read_question, wire_source_name, work_figure,
};
use cvn_net::chain::Chain;
use cvn_net::line::{Line, LineId};
use cvn_net::relay::{
    BLOCK_ANNOUNCERS_KEPT, BLOCK_FETCH_LIFE, BLOCK_FETCH_PATIENCE, Follow, MAX_SUBSCRIBERS, Next,
    Relay, SUBSCRIBER_PLACE_TAKING_EVERY, Subscription, parent_to_ask_for, tip_announcement,
};
use cvn_net::room::address_key;
use cvn_net::talk::{Announcement, PLACE_HELD, PLACE_NONE};
use cvn_net::wire::{MessageKey, read_frame};

// ---------------------------------------------------------------------------
// What the tests share
// ---------------------------------------------------------------------------

/// Two ends of a real connection on this machine.
fn connected_pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let near = TcpStream::connect(listener.local_addr().expect("its address"))
        .expect("a connection to this machine");
    let (far, _) = listener.accept().expect("the other end");
    (near, far)
}

fn key() -> MessageKey {
    MessageKey::new(b"a key for these tests")
}

/// One open connection, and its far end, which is kept so that the
/// connection stays open.
fn one_line() -> (Arc<Line>, TcpStream) {
    let (near, far) = connected_pair();
    (Line::open(near, &key()), far)
}

fn secs(count: u64) -> Duration {
    Duration::from_secs(count)
}

fn nanos(count: u64) -> Duration {
    Duration::from_nanos(count)
}

/// The identifier of the block that stands for a number: 64 small hex digits.
fn hash(number: u64) -> String {
    format!("{number:064x}")
}

fn announced(number: u64) -> Announcement {
    Announcement {
        height: 1000 + number as i64,
        hash: hash(number),
    }
}

/// An announcement of a block, from an address that is not preferred.
fn follow(relay: &Relay, line: &Arc<Line>, from: &str, number: u64, now: Instant) -> Follow {
    relay.follow_announced_block(line, from, &announced(number), false, now)
}

/// A block that is taken, and asked for at once.
fn begin(relay: &Relay, line: &Arc<Line>, from: &str, number: u64, now: Instant) {
    let outcome = follow(relay, line, from, number, now);
    assert_eq!(
        outcome,
        Follow::AskNow,
        "block {number} from {from} was not taken"
    );
}

/// A chain made from a list of blocks. Each block is at the place in the list
/// that its height says.
struct ListChain {
    blocks: Vec<Block>,
}

impl Chain for ListChain {
    fn tip(&self) -> (i64, String) {
        let newest = self.blocks.last().expect("a chain has a first block");
        (newest.height, newest.hash.clone())
    }
    fn block_at(&self, height: i64) -> Option<Block> {
        usize::try_from(height)
            .ok()
            .and_then(|at| self.blocks.get(at))
            .cloned()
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

/// A block of a made-up chain: only its height and its identifier are set.
fn bare_block(height: usize) -> Block {
    Block {
        height: height as i64,
        hash: hash(height as u64 + 1),
        ..Block::default()
    }
}

/// A chain of `count` blocks, the first at height 0.
fn small_chain(count: usize) -> ListChain {
    ListChain {
        blocks: (0..count).map(bare_block).collect(),
    }
}

/// How many blocks a list of blocks, as it is sent, holds.
fn blocks_in(list: &str) -> usize {
    list.matches("\"block_hash\"").count()
}

/// A chain of `count` blocks, each of them `each` bytes as it is sent. They
/// are made long by a text in the header, which is written as it stands.
/// Heights are one digit, so that every block is as long as the next.
fn blocks_of_length(each: usize, count: usize) -> ListChain {
    assert!(count <= 10, "heights must stay one digit");
    let bare = bare_block(0).to_json().len();
    assert!(each >= bare, "a block is at least {bare} bytes");
    let blocks: Vec<Block> = (0..count)
        .map(|at| Block {
            guard_matrix: "a".repeat(each - bare),
            ..bare_block(at)
        })
        .collect();
    for block in &blocks {
        assert_eq!(block.to_json().len(), each, "the length of a block");
    }
    ListChain { blocks }
}

// ---------------------------------------------------------------------------
// Announced blocks
// ---------------------------------------------------------------------------

// Go: `followAnnouncedBlock` lets an entry go when
// `time.Since(fetch.lastAsked) > blockFetchKept`, and blockFetchKept is 30
// seconds. Exactly 30 seconds is not more.
#[test]
fn a_block_asked_for_thirty_seconds_ago_is_still_followed_and_a_nanosecond_more_ends_it() {
    let (line, _far) = one_line();
    let (other, _other_far) = one_line();
    let base = Instant::now();

    let relay = Relay::new();
    begin(&relay, &line, "a", 1, base);
    let outcome = follow(&relay, &other, "b", 1, base + secs(30));
    let held = relay.followed(&hash(1));
    assert_eq!(
        outcome,
        Follow::AskLater,
        "a second announcement at exactly 30 seconds joins the one being followed"
    );
    let held = held.expect("still followed at exactly 30 seconds");
    assert_eq!(held.first, "a", "the first announcer is kept");
    assert_eq!(held.waiting, vec![("b".to_string(), other.id())]);

    let relay = Relay::new();
    begin(&relay, &line, "a", 1, base);
    let outcome = follow(&relay, &other, "b", 1, base + secs(30) + nanos(1));
    assert_eq!(
        outcome,
        Follow::AskNow,
        "a nanosecond past 30 seconds the block is followed no longer, and the second announcement begins it afresh"
    );
    let held = relay.followed(&hash(1)).expect("followed afresh");
    assert_eq!(held.first, "b", "the second announcer now holds it");
    assert!(held.waiting.is_empty(), "nobody is waiting yet");
    assert_eq!(relay.fetches(), 1);
}

// Go: the same `time.Since(other.lastAsked) > blockFetchKept` in the sweep of
// `followAnnouncedBlock`, run when a block nobody has announced arrives.
#[test]
fn the_sweep_keeps_an_entry_asked_for_thirty_seconds_ago_and_drops_one_a_nanosecond_older() {
    let (line, _far) = one_line();
    let base = Instant::now();
    let both = vec![hash(2), hash(3)];
    let all_three = vec![hash(1), hash(2), hash(3)];
    let setup = || {
        let relay = Relay::new();
        begin(&relay, &line, "a", 1, base);
        begin(&relay, &line, "b", 2, base + nanos(1));
        relay
    };

    let relay = setup();
    begin(&relay, &line, "c", 3, base + secs(30));
    assert_eq!(
        relay.followed_blocks(),
        all_three,
        "at exactly 30 seconds nothing is dropped"
    );
    assert_eq!(relay.fetches(), 3);

    let relay = setup();
    begin(&relay, &line, "c", 3, base + secs(30) + nanos(1));
    assert_eq!(
        relay.followed_blocks(),
        both,
        "a nanosecond later only the one asked for first is dropped"
    );
    assert_eq!(relay.fetches(), 2);
}

// Go: `askNextAnnouncer` waits `blockFetchPatience - time.Since(lastAsked)`
// (4 seconds) and goes on only if `time.Since(lastAsked) < blockFetchPatience`
// is false, so at exactly 4 seconds the next is asked.
#[test]
fn the_next_in_turn_is_asked_at_four_seconds_and_not_a_nanosecond_before() {
    let (line, _far) = one_line();
    let (other, _other_far) = one_line();
    let base = Instant::now();
    let relay = Relay::new();
    begin(&relay, &line, "a", 1, base);
    assert_eq!(follow(&relay, &other, "b", 1, base), Follow::AskLater);
    let block = hash(1);
    let short = base + secs(4) - nanos(1);

    assert_eq!(
        relay.patience_left(&block, short),
        Some(nanos(1)),
        "a nanosecond of patience is left"
    );
    assert_eq!(
        relay.patience_left(&block, base + secs(4)),
        Some(Duration::ZERO)
    );
    assert!(
        matches!(relay.next_to_ask(&block, false, short), Next::NotYet),
        "a nanosecond short of four seconds nobody is asked"
    );
    assert_eq!(
        relay.followed(&block).expect("followed").waiting.len(),
        1,
        "the one waiting stays waiting"
    );

    match relay.next_to_ask(&block, false, base + secs(4)) {
        Next::Ask(asked, from) => {
            assert_eq!(from, "b", "the next in turn is asked");
            assert_eq!(
                asked.id(),
                other.id(),
                "down the connection it announced on"
            );
        }
        _ => panic!("at exactly four seconds the next in turn was not asked"),
    }
    assert_eq!(
        relay.patience_left(&block, base + secs(4)),
        Some(secs(4)),
        "the four seconds begin again from the request"
    );
}

// Go: `begun[from] >= blockFetchesPerAddress` (8) passes over the announcement,
// and only blocks with `arrived.IsZero()` are counted in `begun`.
#[test]
fn one_address_may_begin_eight_blocks_that_have_not_come_and_the_ninth_is_not_taken() {
    let (line, _far) = one_line();
    let base = Instant::now();
    let relay = Relay::new();
    for number in 0..8 {
        begin(&relay, &line, "a", number, base);
    }
    assert_eq!(
        follow(&relay, &line, "a", 8, base),
        Follow::Nothing,
        "the ninth block of one address"
    );
    assert_eq!(relay.fetches(), 8);
    assert!(relay.followed(&hash(8)).is_none());

    assert!(
        relay
            .note_announced_block_arrived(&hash(3), base + nanos(1))
            .is_some()
    );
    assert_eq!(
        follow(&relay, &line, "a", 8, base + nanos(2)),
        Follow::AskNow,
        "after one of the eight has come the next is taken"
    );
    assert_eq!(relay.fetches(), 9, "the one that came is still held");
}

// Go: `len(fetch.waiting) < blockAnnouncersKept` (16) for an announcer that is
// not preferred; for a preferred one `append([]blockAnnouncer{...}, waiting...)`
// cut to 16; and an address already in `heard` on the same line is not added.
#[test]
fn sixteen_announcers_are_remembered_for_one_block_and_a_preferred_one_makes_the_last_give_way() {
    let (line, _far) = one_line();
    let (other, _other_far) = one_line();
    let base = Instant::now();
    let relay = Relay::new();
    let block = hash(1);
    begin(&relay, &line, "first", 1, base);

    for at in 0..16 {
        let from = format!("a{at:02}");
        let outcome = follow(&relay, &line, &from, 1, base);
        let expected = if at == 0 {
            Follow::AskLater
        } else {
            Follow::Nothing
        };
        assert_eq!(outcome, expected, "announcer {from}");
    }
    let held = relay.followed(&block).expect("followed");
    assert_eq!(held.waiting.len(), 16, "the 16th further announcer is kept");
    assert_eq!(held.waiting[15].0, "a15");

    assert_eq!(follow(&relay, &line, "a16", 1, base), Follow::Nothing);
    let held = relay.followed(&block).expect("followed");
    assert_eq!(held.waiting.len(), 16, "the 17th is not kept");
    assert!(
        !held.waiting.iter().any(|(from, _)| from == "a16"),
        "the 17th is not waiting"
    );
    assert!(
        !held.heard.iter().any(|(from, _)| from == "a16"),
        "the 17th is not remembered as having announced"
    );

    let preferred = relay.follow_announced_block(&line, "p", &announced(1), true, base);
    assert_eq!(
        preferred,
        Follow::Nothing,
        "somebody is waiting to ask already"
    );
    let held = relay.followed(&block).expect("followed");
    assert_eq!(held.waiting.len(), 16, "the list stays 16 long");
    assert_eq!(held.waiting[0].0, "p", "a preferred one goes to the front");
    assert!(
        !held.waiting.iter().any(|(from, _)| from == "a15"),
        "the last gives way"
    );
    assert_eq!(held.waiting[15].0, "a14");
    // Go: the one that gave way stays in `heard`, so nothing it announces
    // later puts it back on the list (number 49 in `PARITY.md`). In the
    // Rust program it is noted no longer, and its next announcement is a
    // first one, taken by the same rule as any first announcement.
    assert!(
        !held.heard.iter().any(|(from, _)| from == "a15"),
        "the one that gave way is still noted as having announced"
    );

    // With the list full there is no room for it, down either connection,
    // as there was none for the 17th; and it is not noted.
    for connection in [&line, &other] {
        follow(&relay, connection, "a15", 1, base);
        let after = relay.followed(&block).expect("followed");
        assert_eq!(after.waiting, held.waiting, "the list is full");
        assert!(!after.heard.iter().any(|(from, _)| from == "a15"));
        assert!(after.again.is_empty());
    }

    // Four seconds on the first in turn is asked, and a place is free. The
    // one that gave way announces again down the same connection, and is
    // put at the end of the list like any other.
    let later = base + secs(4);
    match relay.next_to_ask(&block, false, later) {
        Next::Ask(_, from) => assert_eq!(from, "p"),
        _ => panic!("the first in turn was not asked"),
    }
    assert_eq!(follow(&relay, &line, "a15", 1, later), Follow::Nothing);
    let after = relay.followed(&block).expect("followed");
    assert_eq!(after.waiting.len(), 16);
    assert_eq!(
        after.waiting[15],
        ("a15".to_string(), line.id()),
        "with a place free, the one that gave way is put back when it announces again"
    );
    assert!(after.heard.contains(&("a15".to_string(), line.id())));

    // One with a good record that gave way takes a place again by the
    // rule for a first announcement: it goes to the front, and the last
    // gives way. Here "a15" makes way once more, for a seed, and comes
    // back with a good record.
    relay.follow_announced_block(&line, "seed", &announced(1), true, later);
    let after = relay.followed(&block).expect("followed");
    assert_eq!(after.waiting[0].0, "seed");
    assert_eq!(after.waiting[15].0, "a14", "a15 gave way again");
    relay.follow_announced_block(&line, "a15", &announced(1), true, later);
    let after = relay.followed(&block).expect("followed");
    assert_eq!(after.waiting.len(), 16);
    assert_eq!(after.waiting[0].0, "a15", "it goes to the front");
    assert_eq!(after.waiting[1].0, "seed");
    assert!(
        !after.waiting.iter().any(|(from, _)| from == "a14"),
        "the last gives way"
    );
    assert!(!after.heard.iter().any(|(from, _)| from == "a14"));
    // Nobody is on the list twice.
    let mut names: Vec<&String> = after.waiting.iter().map(|(from, _)| from).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), 16);
}

/// Blocks begun, one address after another: `shares` says how many each
/// address begins. Numbers run on from 0, and each block is asked for a
/// nanosecond after the one before. Nothing may give way meanwhile.
fn fill(relay: &Relay, line: &Arc<Line>, base: Instant, shares: &[(String, usize)]) {
    let mut number = 0u64;
    for (address, count) in shares {
        for _ in 0..*count {
            begin(relay, line, address, number, base + nanos(number));
            assert_eq!(
                relay.fetches() as u64,
                number + 1,
                "something gave way when block {number} came"
            );
            number += 1;
        }
    }
}

fn eight_each(addresses: usize) -> Vec<(String, usize)> {
    (0..addresses).map(|at| (format!("a{at:02}"), 8)).collect()
}

fn numbers(range: std::ops::RangeInclusive<u64>) -> Vec<String> {
    range.map(hash).collect()
}

// Go: `len(blockRelay.fetching) >= blockFetchesKept` (256) is what makes room;
// with 255 held, the 256th is taken, and nothing is removed for it.
// The 257th removes the oldest block begun by the address with the most
// (`most`, and between equals the address that sorts first).
#[test]
fn the_table_holds_256_and_the_257th_block_makes_the_oldest_of_the_fullest_address_give_way() {
    let (line, _far) = one_line();
    let base = Instant::now();
    let relay = Relay::new();
    fill(&relay, &line, base, &eight_each(32));
    assert_eq!(relay.fetches(), 256, "256 blocks are held");
    assert_eq!(relay.followed_blocks(), numbers(0..=255));

    begin(&relay, &line, "zzz", 256, base + nanos(256));
    assert_eq!(relay.fetches(), 256, "the table does not grow");
    assert_eq!(
        relay.followed_blocks(),
        numbers(1..=256),
        "the oldest block of a00, the first address of those with eight, gave way and no other"
    );
}

// Go: `begun[most] < begun[from]+2` returns without taking the block. The
// address that gives way must still hold as many as the newcomer afterwards.
#[test]
fn a_block_is_refused_when_the_address_that_would_give_way_would_hold_fewer_than_the_newcomer() {
    let (line, _far) = one_line();
    let base = Instant::now();
    let relay = Relay::new();
    // x holds 7, thirty-one addresses hold 8 each, and b holds 1: 256.
    let mut shares = vec![("x".to_string(), 7)];
    shares.extend(eight_each(31));
    shares.push(("b".to_string(), 1));
    fill(&relay, &line, base, &shares);
    assert_eq!(relay.fetches(), 256);

    let outcome = follow(&relay, &line, "x", 256, base + nanos(256));
    assert_eq!(
        outcome,
        Follow::Nothing,
        "8 places for the fullest address, 7 for x: 8 < 7 + 2"
    );
    assert_eq!(relay.fetches(), 256);
    assert!(
        relay.followed(&hash(256)).is_none(),
        "the newcomer was not taken"
    );
    assert_eq!(
        relay.followed_blocks(),
        numbers(0..=255),
        "nothing gave way"
    );
}

// Go: the same `begun[most] < begun[from]+2`; with 8 and 6 it is 8 < 8, which
// is false, so the block is taken at the cost of the fullest address's oldest.
#[test]
fn a_block_is_taken_when_the_address_that_gives_way_would_be_left_level_with_the_newcomer() {
    let (line, _far) = one_line();
    let base = Instant::now();
    let relay = Relay::new();
    // x holds 6, thirty-one addresses hold 8 each, and b holds 2: 256.
    let mut shares = vec![("x".to_string(), 6)];
    shares.extend(eight_each(31));
    shares.push(("b".to_string(), 2));
    fill(&relay, &line, base, &shares);
    assert_eq!(relay.fetches(), 256);

    begin(&relay, &line, "x", 256, base + nanos(256));
    assert_eq!(relay.fetches(), 256);
    // The first eight-block address is a00, whose blocks are numbers 6 to 13.
    let mut expected = numbers(0..=255);
    expected.remove(6);
    expected.push(hash(256));
    assert_eq!(
        relay.followed_blocks(),
        expected,
        "the oldest block of a00 (number 6) gave way and no other"
    );
}

// Go: with the table full, the block with the earliest `arrived` goes first
// (`other.arrived.Before(...)`), before any address is made to give a place.
#[test]
fn a_block_that_has_come_gives_way_first_the_one_that_came_longest_ago() {
    let (line, _far) = one_line();
    let base = Instant::now();
    let relay = Relay::new();
    fill(&relay, &line, base, &eight_each(32));
    assert!(
        relay
            .note_announced_block_arrived(&hash(100), base + secs(2))
            .is_some()
    );
    assert!(
        relay
            .note_announced_block_arrived(&hash(200), base + secs(1))
            .is_some()
    );

    begin(&relay, &line, "zzz", 256, base + secs(3));
    assert_eq!(relay.fetches(), 256);
    let mut expected = numbers(0..=256);
    expected.remove(200);
    assert_eq!(
        relay.followed_blocks(),
        expected,
        "block 200 came first, so it gave way; block 100 and block 0 stay"
    );
}

/// The name the limits of one of 256 networks of one /56 are kept by.
fn one_of_a_56(at: u64) -> String {
    address_key(&format!("2001:db8:0:ab{at:02x}::1"))
}

// Not the Go program's. Found by the third round of outside review, part R13,
// N-01: the 256 /64 networks of one /56 each announced one block that does
// not exist and filled the table. Nobody gave way to an address holding none,
// as nobody held two, and a seed was refused like any other: a large block
// was asked of nobody. Now a seed, or an address with a good record, is always
// given the place of a block begun by one that is neither. And a block that
// everyone who announced it has been asked for, and had their time, gives
// way to whoever comes, so that the false announcers hold their places four
// seconds; an address whose block gave way so is not given another place in
// a full table for thirty seconds, so that they cannot take them back.
#[test]
fn a_table_filled_by_the_networks_of_one_56_makes_room_for_a_seed_and_soon_for_anyone() {
    let (line, _far) = one_line();
    let base = Instant::now();
    let relay = Relay::new();
    for at in 0..256 {
        begin(&relay, &line, &one_of_a_56(at), at, base + nanos(at));
    }
    assert_eq!(relay.fetches(), 256);
    assert_eq!(
        one_of_a_56(0),
        "2001:db8:0:ab00::/64",
        "each is a network of its own"
    );

    // A second on, an address with no good record is refused, as the Go
    // program refuses it: every block is being asked for.
    let second = base + secs(1);
    assert_eq!(
        follow(&relay, &line, "198.51.100.1", 1000, second),
        Follow::Nothing
    );
    // A seed is not.
    assert_eq!(
        relay.follow_announced_block(&line, "203.0.113.9", &announced(1001), true, second),
        Follow::AskNow,
        "a seed's block found no room in a table filled by the networks of one /56"
    );
    assert_eq!(relay.fetches(), 256, "the table does not grow");
    assert!(
        relay.followed(&hash(0)).is_none(),
        "the oldest of the false announcers' blocks gave way"
    );
    // Nor is one seed after another, as long as any block in the table was
    // begun by an address that is neither a seed nor has a good record.
    for at in 0..8 {
        let seed = format!("203.0.113.{}", 10 + at);
        assert_eq!(
            relay.follow_announced_block(&line, &seed, &announced(1002 + at), true, second),
            Follow::AskNow,
            "seed {seed}"
        );
    }
    assert_eq!(relay.fetches(), 256);

    // Four seconds after they were last asked, the false announcers have
    // had their time, and nobody else said they hold those blocks. The
    // first that comes is given the place of the one asked for longest ago.
    let later = base + secs(5);
    assert_eq!(
        follow(&relay, &line, "198.51.100.1", 1000, later),
        Follow::AskNow,
        "an honest announcer found no room four seconds on"
    );
    assert!(relay.followed(&hash(9)).is_none(), "block 9 gave way");
    assert_eq!(relay.fetches(), 256);
    // The false announcers announce afresh. The address whose block gave
    // way is given no place in the full table. One whose block is still
    // held takes the place of a block that came to nothing (its own, the
    // one asked for longest ago now), and is then held back in its turn.
    assert_eq!(
        follow(&relay, &line, &one_of_a_56(9), 2009, later),
        Follow::Nothing,
        "an address whose block came to nothing took another place at once"
    );
    for at in 10..20 {
        begin(&relay, &line, &one_of_a_56(at), 2000 + at, later);
        assert!(
            relay.followed(&hash(at)).is_none(),
            "{at}'s own block gave way"
        );
        assert_eq!(
            follow(&relay, &line, &one_of_a_56(at), 3000 + at, later),
            Follow::Nothing,
            "{at} took a place back a second time"
        );
    }
    assert_eq!(relay.fetches(), 256);
    // A seed still finds room, at the cost of a false announcer's block
    // that came to nothing, and not of another seed's.
    assert_eq!(
        relay.follow_announced_block(&line, "203.0.113.30", &announced(5000), true, later),
        Follow::AskNow
    );
    for at in 0..9 {
        let seed = 1001 + at;
        assert!(relay.followed(&hash(seed)).is_some(), "seed block {seed}");
    }
}

// Not the Go program's. Found by the third round of outside review, part R13,
// N-11: a block that was announced ran out only thirty seconds after it was
// last asked for, and each node asked was kept on the list of those that had
// announced it. Callers that came one after another, each announcing it a
// moment before the last one's time was over, kept it, and the thread that
// waits to ask the next, for ever, and the list grew by one every four
// seconds. Now it runs out three minutes after it was first asked for, which
// an honest block never comes near: sixteen are waiting at most, and each is
// given four seconds.
#[test]
fn callers_in_turn_cannot_keep_a_block_followed_past_three_minutes_or_grow_its_lists() {
    let (line, _far) = one_line();
    let base = Instant::now();
    let relay = Relay::new();
    let block = hash(1);
    begin(&relay, &line, "first", 1, base);
    assert_eq!(BLOCK_FETCH_LIFE, secs(180));
    // Each one asked was given its four seconds: a list no longer than the
    // first, the sixteen waiting and one for every four seconds since.
    let longest = 1
        + BLOCK_ANNOUNCERS_KEPT
        + (BLOCK_FETCH_LIFE.as_secs() / BLOCK_FETCH_PATIENCE.as_secs()) as usize;
    let mut asked = 0;
    let mut gone_at = None;
    for turn in 0..150u64 {
        let now = base + secs(4 * turn + 3);
        let from = format!("caller{turn:03}");
        follow(&relay, &line, &from, 1, now);
        let at_its_time = base + secs(4 * (turn + 1));
        if let Some(held) = relay.followed(&block) {
            assert!(
                held.heard.len() <= longest && held.again.len() <= longest,
                "{} have announced the block, {} again, after {} seconds",
                held.heard.len(),
                held.again.len(),
                4 * turn + 3
            );
            // The one who waits is never told to sleep past the end.
            let left = relay
                .patience_left(&block, at_its_time - secs(1))
                .expect("still followed");
            assert!(base + BLOCK_FETCH_LIFE >= at_its_time - secs(1) + left);
        }
        match relay.next_to_ask(&block, false, at_its_time) {
            Next::Ask(..) => asked += 1,
            Next::Gone => {
                gone_at = Some(at_its_time);
                break;
            }
            Next::Done | Next::NotYet => panic!("turn {turn}: somebody was waiting"),
        }
    }
    let gone_at = gone_at.expect("the block was still followed after ten minutes");
    assert_eq!(
        gone_at,
        base + BLOCK_FETCH_LIFE,
        "it ran out at three minutes"
    );
    assert_eq!(asked, 44, "one asked every four seconds until then");
    assert!(relay.followed(&block).is_none(), "it is followed no longer");
    assert_eq!(relay.patience_left(&block, gone_at), None, "the wait ends");
    // A block that has come is not touched by this: it is kept as long as
    // ever, so that whoever announces it is not asked for it.
    let relay = Relay::new();
    begin(&relay, &line, "first", 1, base);
    for turn in 0..44u64 {
        follow(
            &relay,
            &line,
            &format!("caller{turn:03}"),
            1,
            base + secs(4 * turn + 3),
        );
        assert!(matches!(
            relay.next_to_ask(&block, false, base + secs(4 * (turn + 1))),
            Next::Ask(..)
        ));
    }
    assert!(
        relay
            .note_announced_block_arrived(&block, base + secs(177))
            .is_some()
    );
    assert_eq!(
        follow(&relay, &line, "late", 1, base + secs(190)),
        Follow::Nothing,
        "a block that came was asked for again"
    );
    // And one that runs out unanswered is begun afresh by the next to
    // announce it, with its lists begun afresh too.
    let relay = Relay::new();
    begin(&relay, &line, "first", 1, base);
    assert_eq!(
        follow(&relay, &line, "late", 1, base + BLOCK_FETCH_LIFE),
        Follow::AskNow
    );
    let held = relay.followed(&block).expect("begun afresh");
    assert_eq!(held.first, "late");
    assert_eq!(held.heard.len(), 1);
}

// Go: `placeAfterItsParentFrom` reads `until := asked.Add(2 * blockFetchPatience)`
// and refuses when `time.Now().After(until)`: at exactly 8 seconds it is not
// after. It refuses too when the parent is held, and when it is not followed.
#[test]
fn a_child_is_kept_until_eight_seconds_after_the_parent_was_asked_for_and_not_a_nanosecond_longer()
{
    let (line, _far) = one_line();
    let (other, _other_far) = one_line();
    let base = Instant::now();
    let parent = hash(1);
    let setup = || {
        let relay = Relay::new();
        begin(&relay, &line, "a", 1, base);
        relay
    };

    let relay = setup();
    assert_eq!(
        relay.keep_until_parent(&parent, || false, base + secs(8)),
        Some(base + secs(8)),
        "at exactly 8 seconds the child is kept, until that moment"
    );
    let relay = setup();
    assert_eq!(
        relay.keep_until_parent(&parent, || false, base + secs(8) + nanos(1)),
        None,
        "a nanosecond later it is not"
    );
    assert_eq!(relay.kept_in_all(), 0);

    let relay = setup();
    assert_eq!(
        relay.keep_until_parent(&parent, || true, base),
        None,
        "not while the parent is held"
    );
    assert_eq!(
        relay.keep_until_parent(&hash(2), || false, base),
        None,
        "not for a parent that is not being asked for"
    );

    // Asking another node renews the time: asked again at 4 seconds, the
    // wait runs to 12.
    let relay = setup();
    assert_eq!(follow(&relay, &other, "b", 1, base), Follow::AskLater);
    assert!(matches!(
        relay.next_to_ask(&parent, false, base + secs(4)),
        Next::Ask(..)
    ));
    assert_eq!(
        relay.keep_until_parent(&parent, || false, base + secs(12)),
        Some(base + secs(12))
    );
    let relay2 = Relay::new();
    begin(&relay2, &line, "a", 1, base);
    assert_eq!(follow(&relay2, &other, "b", 1, base), Follow::AskLater);
    assert!(matches!(
        relay2.next_to_ask(&parent, false, base + secs(4)),
        Next::Ask(..)
    ));
    assert_eq!(
        relay2.keep_until_parent(&parent, || false, base + secs(12) + nanos(1)),
        None
    );
}

// Go: `kept[block.PrevHash] >= childrenKeptPerParent` (2) and
// `keptInAll >= childrenKeptInAll` (64) refuse a child; `placeAfterItsParent`
// gives the place back by decrementing both when the wait is over.
#[test]
fn two_children_are_kept_for_one_parent_and_the_third_is_not_until_a_place_is_given_back() {
    let (line, _far) = one_line();
    let base = Instant::now();
    let relay = Relay::new();
    begin(&relay, &line, "a", 1, base);
    let parent = hash(1);

    assert!(relay.keep_until_parent(&parent, || false, base).is_some());
    assert!(relay.keep_until_parent(&parent, || false, base).is_some());
    assert_eq!(
        relay.keep_until_parent(&parent, || false, base),
        None,
        "the third child of one parent"
    );
    assert_eq!(relay.kept_in_all(), 2);

    relay.done_keeping(&parent);
    assert_eq!(relay.kept_in_all(), 1);
    assert!(
        relay.keep_until_parent(&parent, || false, base).is_some(),
        "a place given back is taken again"
    );
    assert_eq!(relay.kept_in_all(), 2);
}

#[test]
fn sixty_four_children_are_kept_in_all_and_the_sixty_fifth_is_not_until_a_place_is_given_back() {
    let (line, _far) = one_line();
    let base = Instant::now();
    let relay = Relay::new();
    // 33 parents, each from an address of its own.
    for number in 1..=33 {
        begin(&relay, &line, &format!("p{number}"), number, base);
    }
    for number in 1..=32 {
        for _ in 0..2 {
            assert!(
                relay
                    .keep_until_parent(&hash(number), || false, base)
                    .is_some(),
                "a child of parent {number}"
            );
        }
    }
    assert_eq!(relay.kept_in_all(), 64);
    assert_eq!(
        relay.keep_until_parent(&hash(33), || false, base),
        None,
        "the 65th child, of a parent that holds none"
    );

    relay.done_keeping(&hash(1));
    assert_eq!(relay.kept_in_all(), 63);
    assert!(
        relay.keep_until_parent(&hash(33), || false, base).is_some(),
        "with a place given back the 65th is kept"
    );
    assert_eq!(relay.kept_in_all(), 64);
    assert_eq!(
        relay.keep_until_parent(&hash(33), || false, base),
        None,
        "and the next is not"
    );
}

// Go: `askForMissingParent` returns unless
// `block.Index >= height+2 && block.Index <= height+1+missingParentWalk` (16)
// and `isLowerHex(block.PrevHash, 64)`.
#[test]
fn a_parent_is_asked_for_only_from_two_above_the_tip_to_seventeen_above_it() {
    let prev = hash(7);
    let asked = |height: i64, prev_hash: &str| parent_to_ask_for(height, prev_hash, 100);

    assert_eq!(
        asked(101, &prev),
        None,
        "a block just above the tip has its parent"
    );
    assert_eq!(
        asked(102, &prev),
        Some(Announcement {
            height: 101,
            hash: prev.clone()
        })
    );
    assert_eq!(
        asked(117, &prev),
        Some(Announcement {
            height: 116,
            hash: prev.clone()
        })
    );
    assert_eq!(asked(118, &prev), None, "17 above the tip is too far");
    assert_eq!(asked(100, &prev), None);
    assert_eq!(asked(0, &prev), None);

    let upper = format!("{:064X}", 255);
    let not_hex = format!("g{}", &prev[1..]);
    for (what, bad) in [
        ("63 digits", prev[1..].to_string()),
        ("65 digits", format!("0{prev}")),
        ("capital letters", upper),
        ("a letter that is not a hex digit", not_hex),
        ("nothing", String::new()),
    ] {
        assert_eq!(asked(105, &bad), None, "an identifier of {what}");
    }
}

// Go: `rememberBlockPassedOn` drops the oldest when
// `len(recentOrder) > recentBlocksKept` (32), and returns false, changing
// nothing, for a hash it already holds.
#[test]
fn thirty_two_blocks_are_kept_ready_and_the_33rd_makes_the_first_go() {
    let relay = Relay::new();
    for number in 0..=32 {
        assert!(
            relay.remember_block_passed_on(&hash(number), &format!("payload {number}")),
            "block {number} is new"
        );
    }
    assert_eq!(
        relay.recent_block_payload(&hash(0)),
        None,
        "the first is gone after 32 more"
    );
    for number in 1..=32 {
        assert_eq!(
            relay.recent_block_payload(&hash(number)),
            Some(format!("payload {number}")),
            "block {number} is kept"
        );
    }
}

#[test]
fn a_block_remembered_twice_is_not_the_first_time_and_is_not_moved() {
    let relay = Relay::new();
    for number in 0..32 {
        assert!(relay.remember_block_passed_on(&hash(number), &format!("payload {number}")));
    }
    assert!(
        !relay.remember_block_passed_on(&hash(0), "another payload"),
        "the second time"
    );
    assert_eq!(
        relay.recent_block_payload(&hash(0)),
        Some("payload 0".to_string()),
        "what was kept is not replaced"
    );
    assert!(relay.remember_block_passed_on(&hash(32), "payload 32"));
    assert_eq!(
        relay.recent_block_payload(&hash(0)),
        None,
        "it was not moved to the back, so it is the first to go"
    );
    assert!(relay.recent_block_payload(&hash(1)).is_some());
}

/// The connections a block goes down, by number.
fn sent_to(relay: &Relay) -> HashSet<LineId> {
    let (_reached, to_send) = relay.over_open_connections("a block", "", |_| false);
    to_send.iter().map(|sending| sending.line.id()).collect()
}

// Go: `registerRelaySubscriber` notes a connection when
// `already || len(relaySubscribers) < relayMaxSubscribers` (256). It logs the
// subscription whether it noted it or not, and again each time one it did
// not note asks (number 60 in `PARITY.md`). In the Rust program a connection
// is news only when it was taken, once.
#[test]
fn two_hundred_fifty_six_connections_may_subscribe_and_the_257th_is_not_noted() {
    let relay = Relay::new();
    let mut lines = Vec::new();
    let mut far_ends = Vec::new();
    for _ in 0..257 {
        let (line, far) = one_line();
        lines.push(line);
        far_ends.push(far);
    }
    for (at, line) in lines.iter().take(256).enumerate() {
        assert!(
            relay.register_subscriber(line, &format!("10.1.{}.{}", at / 256, at % 256)),
            "connection {at} is news"
        );
    }
    let ids: HashSet<LineId> = lines.iter().map(|line| line.id()).collect();
    assert_eq!(ids.len(), 257);
    let sent = sent_to(&relay);
    assert_eq!(sent.len(), 256, "the 256th is noted");
    assert!(sent.contains(&lines[255].id()));

    for asking in 1..=2 {
        assert!(
            !relay.register_subscriber(&lines[256], "10.1.2.0"),
            "the 257th was not taken, and is no news (asking {asking})"
        );
    }
    let sent = sent_to(&relay);
    assert_eq!(sent.len(), 256, "the 257th is not noted");
    assert!(
        !sent.contains(&lines[256].id()),
        "a block is not sent down the 257th"
    );

    assert!(
        !relay.register_subscriber(&lines[3], "10.1.0.3"),
        "one already noted is not news"
    );
    let sent = sent_to(&relay);
    assert_eq!(
        sent.len(),
        256,
        "one already noted may be noted again when full"
    );
    assert!(sent.contains(&lines[3].id()));

    relay.unregister_subscriber(lines[0].id());
    assert!(
        relay.register_subscriber(&lines[256], "10.1.2.0"),
        "with a place free the 257th is taken, and that is news"
    );
    assert!(
        !relay.register_subscriber(&lines[256], "10.1.2.0"),
        "and it is news once"
    );
    let sent = sent_to(&relay);
    assert_eq!(sent.len(), 256);
    assert!(
        sent.contains(&lines[256].id()),
        "with a place free the 257th is noted"
    );
    assert!(!sent.contains(&lines[0].id()));
}

// Go: `noteRelayIdentity` keeps a name only when `identity != "" &&
// len(identity) <= 64`, and `sendOverOpenConnections` sends once per
// `host|identity` for the connections that have a name.
#[test]
fn a_name_of_sixty_four_bytes_is_kept_for_a_connection_and_one_of_sixty_five_is_not() {
    let blocks_sent = |identity: usize| {
        let relay = Relay::new();
        let (first, _first_far) = one_line();
        let (second, _second_far) = one_line();
        for line in [&first, &second] {
            relay.register_uplink(line, "10.2.2.2");
            relay.note_identity(line.id(), &vec![b'n'; identity]);
        }
        sent_to(&relay).len()
    };
    assert_eq!(
        blocks_sent(64),
        1,
        "the same address and the same 64-byte name: one node, sent a block once"
    );
    assert_eq!(
        blocks_sent(65),
        2,
        "with a 65-byte name nothing is kept, and the block goes down both"
    );
    assert_eq!(blocks_sent(1), 1);
}

// Go: `handleBlockRequest` hands a block over when
// `wanted.Height >= 1 && wanted.Height <= height && wanted.Height >= height-missingParentReach`
// (100) and the identifier matches.
#[test]
fn a_block_is_handed_over_from_a_hundred_below_the_tip_and_not_from_a_hundred_and_one() {
    let relay = Relay::new();
    let chain = small_chain(301);
    let tip = 300;
    let handed = |chain: &ListChain, height: i64| {
        let hash = chain
            .block_at(height)
            .map_or_else(|| hash(999_999), |block| block.hash);
        let body = Announcement { height, hash }.to_json();
        relay.block_to_hand_over(body.as_bytes(), chain)
    };

    let wanted = chain.block_at(tip - 100).expect("a block");
    assert_eq!(
        handed(&chain, tip - 100),
        Some(format!("BLOCK_BROADCAST:{}", wanted.to_json())),
        "100 below the tip"
    );
    assert_eq!(handed(&chain, tip - 101), None, "101 below the tip");
    assert!(handed(&chain, tip).is_some(), "the tip itself");
    assert_eq!(handed(&chain, tip + 1), None, "above the tip");

    // With the tip at 50, nought is within reach, and is still not handed
    // over: the Go program asks for a height of 1 or more.
    let short = small_chain(51);
    assert_eq!(handed(&short, 0), None, "height 0");
    assert!(handed(&short, 1).is_some(), "height 1");
    assert!(handed(&short, 50).is_some());
}

// ---------------------------------------------------------------------------
// Questions down a connection
// ---------------------------------------------------------------------------

// Go: `answerChainQuestion` returns when `len(body) > wireQuestionBytes` (64),
// when `len(parts[0]) == 0 || len(parts[0]) > 20`, and when
// `strconv.ParseUint(parts[0], 10, 64)` fails.
#[test]
fn a_question_of_sixty_four_bytes_is_read_and_one_of_sixty_five_is_not() {
    let tip = format!("7:tip:{}", "x".repeat(58));
    assert_eq!(tip.len(), 64);
    assert_eq!(read_question(tip.as_bytes()), Some(("7", Question::Tip)));
    let tip = format!("7:tip:{}", "x".repeat(59));
    assert_eq!(tip.len(), 65);
    assert_eq!(read_question(tip.as_bytes()), None);

    let blocks = format!("1:blocks:{}5", "0".repeat(54));
    assert_eq!(blocks.len(), 64);
    assert_eq!(
        read_question(blocks.as_bytes()),
        Some(("1", Question::Blocks(5)))
    );
    let blocks = format!("1:blocks:{}5", "0".repeat(55));
    assert_eq!(blocks.len(), 65);
    assert_eq!(read_question(blocks.as_bytes()), None);
}

#[test]
fn a_question_number_of_twenty_digits_is_read_and_one_of_twenty_one_is_not() {
    assert_eq!(
        read_question(b"00000000000000000001:tip"),
        Some(("00000000000000000001", Question::Tip)),
        "20 digits"
    );
    assert_eq!(
        read_question(b"000000000000000000001:tip"),
        None,
        "21 digits"
    );
    assert_eq!(
        read_question(b"18446744073709551615:tip"),
        Some(("18446744073709551615", Question::Tip)),
        "the greatest number of 64 bits"
    );
    assert_eq!(
        read_question(b"18446744073709551616:tip"),
        None,
        "one more than that, 20 digits"
    );
}

// Go: `blocksForWire` stops at `count < syncBatchMaxBlocks` (512), and breaks
// when `count > 0 && list.Len()+len(encoded) > wireBlocksAnswerBytes`
// (524,288). The comma is not counted in that sum, and always at least one
// block is written.
#[test]
fn an_answer_never_holds_more_than_512_blocks() {
    for (count, expected) in [(511, 511), (512, 512), (513, 512), (600, 512)] {
        let chain = small_chain(count);
        let answer = blocks_for_wire(&chain, 0, count as i64 - 1);
        assert!(
            answer.len() < 512 * 1024,
            "the blocks are small enough that only the count can stop the list"
        );
        assert_eq!(blocks_in(&answer), expected, "{count} blocks to send");
    }
}

#[test]
fn an_answer_stops_before_the_list_would_pass_524288_bytes() {
    // The list is "[", the blocks, and a comma between each two. The check is
    // made before the comma: 1 + n*E + (n-1) + E > 524,288 stops the list.
    // With E = 174,762 the third block makes 524,288 exactly, and is held.
    let fits = blocks_of_length(174_762, 5);
    let answer = blocks_for_wire(&fits, 0, 4);
    assert_eq!(
        blocks_in(&answer),
        3,
        "3 blocks of 174,762 bytes make exactly 524,288 before the closing bracket"
    );
    assert_eq!(answer.len(), 3 * 174_762 + 4, "the list as it is written");

    // One byte more to each block, and the third would make 524,291.
    let too_long = blocks_of_length(174_763, 5);
    let answer = blocks_for_wire(&too_long, 0, 4);
    assert_eq!(blocks_in(&answer), 2, "blocks of 174,763 bytes");
    assert_eq!(answer.len(), 2 * 174_763 + 3);
}

#[test]
fn an_answer_holds_at_least_one_block_even_when_that_block_is_larger_than_the_limit() {
    let mut chain = small_chain(3);
    chain.blocks[0].guard_matrix = "a".repeat(600_000);
    assert!(chain.blocks[0].to_json().len() > 524_288);
    let answer = blocks_for_wire(&chain, 0, 2);
    assert_eq!(blocks_in(&answer), 1, "the one large block, and no more");
    assert!(answer.len() > 600_000);

    // The first block is small and the second is the large one.
    let mut chain = small_chain(3);
    chain.blocks[1].guard_matrix = "a".repeat(600_000);
    let answer = blocks_for_wire(&chain, 0, 2);
    assert_eq!(
        blocks_in(&answer),
        1,
        "the large block after the first does not fit"
    );
    // Asked from the large block itself, it is the one that is held.
    let answer = blocks_for_wire(&chain, 1, 2);
    assert_eq!(blocks_in(&answer), 1);
    assert!(answer.len() > 600_000);
}

// Go: `wireBlocksPlaces` is a channel of `wireBlocksAtOnce` (2); a third
// `select` finds it full and replies `wireBusy`.
#[test]
fn two_answers_full_of_blocks_may_be_in_hand_and_a_third_is_told_busy() {
    let asks = Asks::new();
    let chain = small_chain(3);
    let first = asks
        .chain_answer(1, b"1:blocks:0", &chain)
        .expect("an answer");
    let second = asks
        .chain_answer(2, b"2:blocks:0", &chain)
        .expect("an answer");
    assert!(first.message.starts_with("CHAIN_ANSWER:1:["));
    assert!(second.message.starts_with("CHAIN_ANSWER:2:["));

    let third = asks
        .chain_answer(3, b"3:blocks:0", &chain)
        .expect("an answer");
    assert_eq!(third.message, "CHAIN_ANSWER:3:busy");

    drop(first);
    let again = asks
        .chain_answer(3, b"4:blocks:0", &chain)
        .expect("an answer");
    assert!(
        again.message.starts_with("CHAIN_ANSWER:4:["),
        "with a place given back the blocks are sent: {:.40}",
        again.message
    );
    drop(second);
    drop(again);
}

// Go: `wait := wireBlocksEvery - time.Since(chainAsks.lastBlocks[conn])` and
// the sleep when `wait > 0`; the time is kept per connection.
#[test]
fn a_second_answer_full_of_blocks_comes_no_sooner_than_250_milliseconds_after_the_first() {
    let asks = Asks::new();
    let chain = small_chain(3);
    let began = Instant::now();
    drop(
        asks.chain_answer(1, b"1:blocks:0", &chain)
            .expect("an answer"),
    );
    let second = asks
        .chain_answer(1, b"2:blocks:0", &chain)
        .expect("an answer");
    let taken = began.elapsed();
    assert!(
        taken >= Duration::from_millis(250),
        "two answers full of blocks down one connection took {taken:?}"
    );
    assert!(second.message.starts_with("CHAIN_ANSWER:2:["));
}

#[test]
fn an_answer_full_of_blocks_down_another_connection_does_not_wait() {
    let asks = Asks::new();
    let chain = small_chain(3);
    drop(
        asks.chain_answer(1, b"1:blocks:0", &chain)
            .expect("an answer"),
    );
    let began = Instant::now();
    let other = asks
        .chain_answer(2, b"2:blocks:0", &chain)
        .expect("an answer");
    let taken = began.elapsed();
    assert!(
        taken < Duration::from_millis(150),
        "an answer down another connection took {taken:?}"
    );
    assert!(other.message.starts_with("CHAIN_ANSWER:2:["));
}

/// A node that answers questions down a connection, noted as a source that
/// may be asked, with nothing held against it.
fn note_sender(asks: &Asks, line: &Arc<Line>, host: &str, good: &HashSet<String>) {
    asks.note_block_sender(
        line,
        host,
        false,
        || false,
        |address| good.contains(address),
    );
}

fn host(number: usize) -> String {
    format!("10.0.0.{number}")
}

fn source_of(host: &str) -> String {
    wire_source_name(&address_key(host))
}

fn sources_of(numbers: &[usize]) -> Vec<String> {
    numbers
        .iter()
        .map(|&number| source_of(&host(number)))
        .collect()
}

// Go: `for len(chainAsks.order) >= wireSourcesKept` (8) makes room; the one
// who makes way is the first in `order` without a good record, and when all
// have one only a newcomer with one (`hasRecord`) takes the oldest's place.
#[test]
fn eight_sources_are_remembered_and_the_ninth_puts_out_the_oldest_without_a_good_record() {
    let (line, _far) = one_line();
    let asks = Asks::new();
    asks.note_connection_answers_questions(line.id());
    let nobody = HashSet::new();
    for number in 1..=8 {
        note_sender(&asks, &line, &host(number), &nobody);
    }
    assert_eq!(
        asks.sources_in_order(),
        sources_of(&[1, 2, 3, 4, 5, 6, 7, 8])
    );
    note_sender(&asks, &line, &host(9), &nobody);
    assert_eq!(
        asks.sources_in_order(),
        sources_of(&[2, 3, 4, 5, 6, 7, 8, 9]),
        "the oldest gave way"
    );

    // The oldest has a good record, and the next does not: the next gives way.
    let (line, _far) = one_line();
    let asks = Asks::new();
    asks.note_connection_answers_questions(line.id());
    let first_good = HashSet::from([host(1)]);
    for number in 1..=8 {
        note_sender(&asks, &line, &host(number), &first_good);
    }
    note_sender(&asks, &line, &host(9), &first_good);
    assert_eq!(
        asks.sources_in_order(),
        sources_of(&[1, 3, 4, 5, 6, 7, 8, 9]),
        "the one with the record stays, and the oldest without one gave way"
    );
}

#[test]
fn when_all_eight_sources_have_a_good_record_a_newcomer_without_one_is_not_taken() {
    let (line, _far) = one_line();
    let asks = Asks::new();
    asks.note_connection_answers_questions(line.id());
    let all_good: HashSet<String> = (1..=8).map(host).collect();
    for number in 1..=8 {
        note_sender(&asks, &line, &host(number), &all_good);
    }
    note_sender(&asks, &line, &host(9), &all_good);
    assert_eq!(
        asks.sources_in_order(),
        sources_of(&[1, 2, 3, 4, 5, 6, 7, 8]),
        "a newcomer with no record is not taken"
    );

    let all_and_newcomer: HashSet<String> = (1..=9).map(host).collect();
    note_sender(&asks, &line, &host(9), &all_and_newcomer);
    assert_eq!(
        asks.sources_in_order(),
        sources_of(&[2, 3, 4, 5, 6, 7, 8, 9]),
        "a newcomer with a record takes the place of the oldest"
    );
}

// Go: `noteWireUnanswered` starts the map afresh when
// `len(chainAsks.unanswered) > 8*wireSourcesKept`, that is more than 64.
#[test]
fn the_list_of_sources_that_gave_no_answer_is_emptied_once_it_holds_more_than_64() {
    let asks = Asks::new();
    let name = |number: usize| format!("wire://10.0.1.{number}");
    for number in 1..=65 {
        asks.note_wire_unanswered(&name(number));
    }
    for number in 1..=65 {
        assert!(
            asks.wire_source_gave_no_answer(&name(number)),
            "with 65 names noted, name {number} is still there"
        );
    }
    asks.note_wire_unanswered(&name(66));
    let left: Vec<usize> = (1..=66)
        .filter(|&number| asks.wire_source_gave_no_answer(&name(number)))
        .collect();
    assert_eq!(left, vec![66], "the 66th name noted is the only one left");
}

// Go: `wireChainStatus` reads the work only when
// `len(text) > 0 && len(text) <= 80` and `parsed.Sign() > 0`; `big.Int`
// `SetString` in base 10 takes a leading sign and no underscore.
#[test]
fn a_figure_of_work_of_eighty_characters_is_read_and_one_of_eighty_one_is_not() {
    let eighty = format!("1{}", "0".repeat(79));
    assert_eq!(eighty.len(), 80);
    assert_eq!(
        work_figure(&eighty).map(|work| work.to_string()),
        Some(eighty.clone()),
        "80 digits"
    );
    let eighty_one = format!("1{}", "0".repeat(80));
    assert_eq!(eighty_one.len(), 81);
    assert_eq!(work_figure(&eighty_one), None, "81 digits");

    let plus_and_79 = format!("+{}", &eighty[..79]);
    assert_eq!(plus_and_79.len(), 80);
    assert_eq!(
        work_figure(&plus_and_79).map(|work| work.to_string()),
        Some(eighty[..79].to_string()),
        "a plus sign and 79 digits"
    );
    let plus_and_80 = format!("+{eighty}");
    assert_eq!(work_figure(&plus_and_80), None, "a plus sign and 80 digits");

    for (what, text) in [
        ("minus five", "-5"),
        ("nought", "0"),
        ("plus nought", "+0"),
        ("nothing", ""),
        ("an underscore", "1_000"),
        ("a plus sign alone", "+"),
        ("a space", " 5"),
        ("a letter", "5a"),
    ] {
        assert_eq!(work_figure(text), None, "{what}: {text:?}");
    }
    assert_eq!(
        work_figure("5").map(|work| work.to_string()),
        Some("5".to_string())
    );
}

/// Puts a question to a source on a thread of its own, and gives the place
/// where what it finds will come.
fn ask_in_background(asks: &Arc<Asks>, source: &str) -> mpsc::Receiver<Option<Vec<u8>>> {
    let (tell, hear) = mpsc::channel();
    let (asks, source) = (asks.clone(), source.to_string());
    std::thread::spawn(move || {
        let answer = asks.ask_down_connection(&source, "tip", secs(5));
        let _ = tell.send(answer);
    });
    hear
}

/// The number the far end finds in the question that was put down the
/// connection.
fn number_asked(far: &mut TcpStream) -> String {
    far.set_read_timeout(Some(secs(5))).expect("a time limit");
    let frame = read_frame(far).expect("the question");
    let rest = frame
        .payload
        .strip_prefix(b"CHAIN_ASK:")
        .expect("a question");
    let number = rest.split(|byte| *byte == b':').next().expect("a number");
    String::from_utf8(number.to_vec()).expect("a number")
}

/// A source with a question put to it, and nothing delivered yet.
struct InFlight {
    asks: Arc<Asks>,
    line: Arc<Line>,
    far: TcpStream,
    hear: mpsc::Receiver<Option<Vec<u8>>>,
    number: String,
}

fn question_in_flight() -> InFlight {
    let asks = Arc::new(Asks::new());
    let (line, mut far) = one_line();
    asks.note_connection_answers_questions(line.id());
    note_sender(&asks, &line, "10.9.9.9", &HashSet::new());
    let hear = ask_in_background(&asks, "wire://10.9.9.9");
    let number = number_asked(&mut far);
    InFlight {
        asks,
        line,
        far,
        hear,
        number,
    }
}

// Go: `deliverChainAnswer` lets go an answer when `ask.conn != conn`.
#[test]
fn an_answer_is_taken_only_from_the_connection_the_question_went_down() {
    let question = question_in_flight();
    let _keep_open = &question.far;
    let body = format!("{}:hello", question.number);

    question
        .asks
        .deliver_chain_answer(question.line.id() + 1, body.as_bytes());
    assert_eq!(
        question.hear.recv_timeout(Duration::from_millis(300)),
        Err(RecvTimeoutError::Timeout),
        "an answer that came down another connection was taken"
    );
    assert_eq!(question.asks.waiting(), 1, "the question still waits");

    question
        .asks
        .deliver_chain_answer(question.line.id(), body.as_bytes());
    assert_eq!(
        question.hear.recv_timeout(secs(5)),
        Ok(Some(b"hello".to_vec())),
        "the answer from the right connection"
    );
}

// Go: `deliverChainAnswer` returns when `cut <= 0 || cut > 20`.
#[test]
fn an_answer_number_of_twenty_characters_before_the_colon_is_read_and_one_of_twenty_one_is_not() {
    let question = question_in_flight();
    let _keep_open = &question.far;

    let twenty_one = format!("{:0>21}:hello", question.number);
    assert_eq!(twenty_one.find(':'), Some(21));
    question
        .asks
        .deliver_chain_answer(question.line.id(), twenty_one.as_bytes());
    assert_eq!(
        question.hear.recv_timeout(Duration::from_millis(300)),
        Err(RecvTimeoutError::Timeout),
        "a number of 21 characters was read"
    );

    let twenty = format!("{:0>20}:hello", question.number);
    assert_eq!(twenty.find(':'), Some(20));
    question
        .asks
        .deliver_chain_answer(question.line.id(), twenty.as_bytes());
    assert_eq!(
        question.hear.recv_timeout(secs(5)),
        Ok(Some(b"hello".to_vec())),
        "a number of 20 characters"
    );
}

// ---------------------------------------------------------------------------
// What faults put in on purpose showed no test tried
// ---------------------------------------------------------------------------

// Go: `askNextAnnouncer` reads `held := haveBlock(announced)` when its wait
// is over. With `held` true it sets `following = false` and `waiting = nil`
// and ends, before it looks at how long the wait has been.
#[test]
fn nobody_else_is_asked_for_a_block_that_is_held_when_the_wait_is_over() {
    let (line, _far) = one_line();
    let (other, _other_far) = one_line();
    let (third, _third_far) = one_line();
    let base = Instant::now();
    let relay = Relay::new();
    begin(&relay, &line, "a", 1, base);
    assert_eq!(follow(&relay, &other, "b", 1, base), Follow::AskLater);
    assert_eq!(follow(&relay, &third, "c", 1, base), Follow::Nothing);
    let block = hash(1);
    assert_eq!(relay.followed(&block).expect("followed").waiting.len(), 2);

    assert!(
        matches!(relay.next_to_ask(&block, true, base + secs(4)), Next::Done),
        "the block is held, and another node was asked for it"
    );
    let left = relay.followed(&block).expect("still in the table");
    assert!(
        left.waiting.is_empty(),
        "nobody is left waiting to be asked"
    );
    assert!(!left.following, "nobody waits to ask the next one");
    assert!(
        !left.arrived,
        "a block that is held is not a copy that came"
    );

    // Nobody waits any more, so one that announces it now starts a wait.
    let (fourth, _fourth_far) = one_line();
    assert_eq!(
        follow(&relay, &fourth, "d", 1, base + secs(4)),
        Follow::AskLater
    );

    // Whether the block is held is looked at before the time: with most of
    // the four seconds still to go, the answer is "done" and not "not yet".
    let early = Relay::new();
    begin(&early, &line, "a", 2, base);
    assert_eq!(follow(&early, &other, "b", 2, base), Follow::AskLater);
    assert!(
        matches!(
            early.next_to_ask(&hash(2), false, base + secs(1)),
            Next::NotYet
        ),
        "set-up: a second after the request nobody is asked yet"
    );
    assert!(
        matches!(
            early.next_to_ask(&hash(2), true, base + secs(1)),
            Next::Done
        ),
        "a block that is held was still waited for"
    );
}

// Go: `announceTipDown` says nothing when `height <= 0`.
#[test]
fn a_node_that_holds_the_first_block_alone_tells_of_no_newest_block() {
    // The identifier of the first block here is one a block can have, so
    // only its height keeps it from being told of.
    assert!(
        Announcement {
            height: 0,
            hash: hash(1)
        }
        .names_a_block()
    );
    assert_eq!(tip_announcement(&small_chain(1)), None);
    assert_eq!(
        tip_announcement(&small_chain(2)),
        Some(format!(
            "BLOCK_ANNOUNCE:{}",
            Announcement {
                height: 1,
                hash: hash(2)
            }
            .to_json()
        ))
    );
}

// Go: `forgetRelayConnection` deletes a connection from `uplinks`,
// `announces` and `identities`.
#[test]
fn nothing_is_kept_of_a_connection_that_closed() {
    let (line, _far) = one_line();
    let relay = Relay::new();
    relay.register_uplink(&line, "10.0.0.1");
    assert!(relay.note_connection_announces(line.id()));
    relay.note_identity(line.id(), b"a-name");
    assert_eq!(
        relay.noted_of(line.id()),
        (false, b"a-name".to_vec(), true),
        "set-up: the name and the word are noted"
    );
    let (reached, _) = relay.over_open_connections("x", "", |_| false);
    assert!(reached.contains("10.0.0.1"), "set-up: it is sent to");

    relay.forget_connection(line.id());
    assert_eq!(
        relay.noted_of(line.id()),
        (false, Vec::new(), false),
        "something is still noted of a connection that closed"
    );
    let (reached, _) = relay.over_open_connections("x", "", |_| false);
    assert!(reached.is_empty(), "a closed connection is still sent to");
}

// Go: `failAsksOn` hands `wireLost` ("lost") to whoever waits for an answer
// down that connection, and to nobody who waits on another.
#[test]
fn an_answer_that_found_no_room_is_told_as_lost_and_not_as_nothing() {
    let question = question_in_flight();
    let _keep_open = &question.far;

    question.asks.fail_asks_on(question.line.id() + 1);
    assert_eq!(
        question.hear.recv_timeout(Duration::from_millis(300)),
        Err(RecvTimeoutError::Timeout),
        "a question was let go for an answer lost on another connection"
    );

    question.asks.fail_asks_on(question.line.id());
    assert_eq!(
        question.hear.recv_timeout(secs(5)),
        Ok(Some(b"lost".to_vec())),
        "whoever asked is told the answer was lost"
    );
}

// Go: `noteWireSourceChosen` writes `tried[source]` only when the source is
// known, so a name noted before its source exists does not send that source
// to the back of the turns when it comes.
#[test]
fn a_source_nobody_knows_yet_is_not_noted_as_chosen() {
    let asks = Asks::new();
    let good = HashSet::new();
    let (first, _first_far) = one_line();
    let (second, _second_far) = one_line();
    asks.note_connection_answers_questions(first.id());
    asks.note_connection_answers_questions(second.id());
    note_sender(&asks, &first, &host(1), &good);

    // Not a source yet.
    asks.note_wire_source_chosen(&source_of(&host(2)), Instant::now());
    note_sender(&asks, &second, &host(2), &good);
    assert_eq!(
        asks.wire_sources(|_| false),
        [source_of(&host(2)), source_of(&host(1))],
        "neither has been chosen, so the one heard from last comes first"
    );

    // Now it is one, and being chosen sends it to the back.
    asks.note_wire_source_chosen(&source_of(&host(2)), Instant::now());
    assert_eq!(
        asks.wire_sources(|_| false),
        [source_of(&host(1)), source_of(&host(2))]
    );
}

/// Puts a question to a source, answers it with `answer`, and gives what
/// was made of the answer and whether the source is still one to ask.
fn answered_with<T: Send + 'static>(
    answer: &str,
    ask: impl FnOnce(&Asks, &str) -> T + Send + 'static,
) -> (T, bool) {
    let asks = Arc::new(Asks::new());
    let (line, mut far) = one_line();
    asks.note_connection_answers_questions(line.id());
    note_sender(&asks, &line, "10.9.9.9", &HashSet::new());
    let (tell, hear) = mpsc::channel();
    {
        let asks = asks.clone();
        std::thread::spawn(move || {
            let _ = tell.send(ask(&asks, "wire://10.9.9.9"));
        });
    }
    let number = number_asked(&mut far);
    asks.deliver_chain_answer(line.id(), format!("{number}:{answer}").as_bytes());
    let made = hear.recv_timeout(secs(10)).expect("an end to the question");
    (made, !asks.sources_in_order().is_empty())
}

// Go: `wireChainStatus` gives up on an answer when `len(answer) > 4096`, and
// then forgets the source unless it is being asked something else.
#[test]
fn an_answer_about_a_chain_of_4096_bytes_is_read_and_one_of_4097_is_not() {
    let answer_of = |length: usize| {
        let bare = "{\"current_height\":7,\"total_work\":\"5\"";
        let answer = format!("{bare}{}}}", " ".repeat(length - bare.len() - 1));
        assert_eq!(answer.len(), length);
        answer
    };
    let status = |answer: String| {
        answered_with(&answer, |asks, source| {
            let (height, work) = asks.wire_chain_status(source);
            (height, work.map(|work| work.to_string()))
        })
    };
    assert_eq!(
        status(answer_of(4096)),
        ((7, Some("5".to_string())), true),
        "an answer of 4,096 bytes"
    );
    assert_eq!(
        status(answer_of(4097)),
        ((0, None), false),
        "an answer of 4,097 bytes is not read, and the source is asked no more"
    );
}

// Go: `wireChainStatus` hands whatever came to `json.Unmarshal`, and forgets
// the source when that fails. `busy` and `lost` fail there, though
// `wireBlockHash` and `wireBlockBatch` take the same two words for no answer
// (`noteWireUnanswered`) and forget nothing. That is number 48 in
// `PARITY.md`, mended in the Rust program: for this question too the two
// words are no answer. Any other word that is no record still has the
// source forgotten.
#[test]
fn a_source_that_says_busy_or_whose_answer_was_lost_is_kept_when_asked_how_high_its_chain_is() {
    let asked = |word: &'static str| {
        answered_with(word, |asks, source| {
            let (height, work) = asks.wire_chain_status(source);
            (
                height,
                work.is_some(),
                asks.wire_source_gave_no_answer(source),
            )
        })
    };
    for word in ["busy", "lost"] {
        assert_eq!(
            asked(word),
            ((0, false, true), true),
            "{word}: no height, no work, noted as having given no answer, and still a source"
        );
    }
    assert_eq!(
        asked("none"),
        ((0, false, false), false),
        "a word that is no record and no such answer has the source forgotten"
    );
}

// Go: `wireBlockBatch` cuts what it read to `syncBatchMaxBlocks` (512).
#[test]
fn of_an_answer_with_513_blocks_the_first_512_are_taken() {
    let answer_of = |count: usize| {
        let blocks: Vec<String> = (0..count).map(|at| bare_block(at).to_json()).collect();
        format!("[{}]", blocks.join(","))
    };
    let heights = |answer: String| {
        let (batch, _) = answered_with(&answer, |asks, source| asks.wire_block_batch(source, 0));
        batch.map(|batch| {
            (
                batch.len(),
                batch.first().map(|block| block.height),
                batch.last().map(|block| block.height),
            )
        })
    };
    assert_eq!(heights(answer_of(512)), Some((512, Some(0), Some(511))));
    assert_eq!(
        heights(answer_of(513)),
        Some((512, Some(0), Some(511))),
        "the 513th block of one answer was taken"
    );
}

// Not from the Go program, which never takes the note of an arrival back
// (number 90 in `PARITY.md`). A copy that came and could not be placed must
// not cost the block its other announcers: they announced it once and will
// not announce it again, so they are the only ones left to ask. (A reviewer
// found that they were dropped the moment the copy came.)
#[test]
fn those_who_announced_a_block_are_still_asked_when_the_copy_that_came_was_no_good() {
    let (line, _far) = one_line();
    let (other, _other_far) = one_line();
    let base = Instant::now();
    let relay = Relay::new();
    begin(&relay, &line, "a", 1, base);
    assert_eq!(follow(&relay, &other, "b", 1, base), Follow::AskLater);
    let block = hash(1);

    // A copy comes, and cannot be placed, all within the four seconds.
    assert!(
        relay
            .note_announced_block_arrived(&block, base + secs(1))
            .is_some()
    );
    assert!(
        !relay.forget_announced_block_arrived(&block),
        "the wait to ask the next one is still on, and a second was asked for"
    );

    match relay.next_to_ask(&block, false, base + secs(4)) {
        Next::Ask(asked, from) => {
            assert_eq!(from, "b", "the next in turn is asked");
            assert_eq!(asked.id(), other.id());
        }
        _ => panic!("the copy was no good, and the other node that announced it was not asked"),
    }
}

// The same, when the copy was still being checked as the four seconds ran
// out: the wait ends without anybody being asked, and whoever takes the
// note back is told to start it again.
#[test]
fn the_wait_is_started_again_when_a_copy_proves_no_good_after_the_wait_has_ended() {
    let (line, _far) = one_line();
    let (other, _other_far) = one_line();
    let (third, _third_far) = one_line();
    let base = Instant::now();
    let relay = Relay::new();
    begin(&relay, &line, "a", 1, base);
    assert_eq!(follow(&relay, &other, "b", 1, base), Follow::AskLater);
    assert_eq!(follow(&relay, &third, "c", 1, base), Follow::Nothing);
    let block = hash(1);

    assert!(
        relay
            .note_announced_block_arrived(&block, base + secs(1))
            .is_some()
    );
    assert!(
        matches!(relay.next_to_ask(&block, false, base + secs(4)), Next::Done),
        "a second copy was asked for while the first was being checked"
    );
    let checked = relay.followed(&block).expect("followed");
    assert!(!checked.following, "the wait is over");
    assert_eq!(checked.waiting.len(), 2, "those waiting stay on the list");
    // Announced again meanwhile, it is not asked for: a copy is here.
    assert_eq!(
        follow(&relay, &other, "b", 1, base + secs(5)),
        Follow::Nothing
    );

    assert!(
        relay.forget_announced_block_arrived(&block),
        "nobody was told to start asking again"
    );
    assert!(relay.followed(&block).expect("followed").following);
    assert!(
        !relay.forget_announced_block_arrived(&block),
        "a second wait was asked for beside the first"
    );
    match relay.next_to_ask(&block, false, base + secs(6)) {
        Next::Ask(_, from) => assert_eq!(from, "b", "the next in turn is asked, at once"),
        _ => panic!("the next in turn was not asked"),
    }
    assert!(
        matches!(
            relay.next_to_ask(&block, false, base + secs(9)),
            Next::NotYet
        ),
        "the one asked has its four seconds"
    );
    match relay.next_to_ask(&block, false, base + secs(10)) {
        Next::Ask(_, from) => assert_eq!(from, "c"),
        _ => panic!("the last in turn was not asked"),
    }

    // A block nobody else announced has nobody to ask, and one that is
    // not followed has nothing to take back.
    let alone = Relay::new();
    begin(&alone, &line, "a", 2, base);
    assert!(alone.note_announced_block_arrived(&hash(2), base).is_some());
    assert!(!alone.forget_announced_block_arrived(&hash(2)));
    assert!(!alone.forget_announced_block_arrived(&hash(3)));
}

// A mend to both programs (11 December 2026). A node that held the winner of
// two rival blocks dropped the loser sent to it and said nothing, and a
// block is passed on only once, so the node on the losing block heard no
// more until the next block was found (seen on the development network on 6
// December 2026: 50 seconds on the losing block). The winner now goes back
// down the connections open with whoever sent the loser, and nowhere else,
// and once for one winner. Go: `sendWinnerBack` in `block_relay.go`.
#[test]
fn the_winner_goes_back_down_the_lines_of_whoever_sent_the_loser_and_once() {
    let relay = Relay::new();
    let (theirs, _far) = one_line();
    let (theirs_too, _far_too) = one_line();
    let (anothers, _far_other) = one_line();
    assert!(relay.register_subscriber(&theirs, "10.0.0.9"));
    relay.register_uplink(&theirs_too, "10.0.0.9");
    assert!(relay.register_subscriber(&anothers, "10.0.0.10"));
    // The node at 10.0.0.9 gave one name on both its lines, so it is known
    // to be one node, and is sent the block down one of them.
    relay.note_identity(theirs.id(), b"the-node-at-9");
    relay.note_identity(theirs_too.id(), b"the-node-at-9");

    let from = address_key("10.0.0.9");
    let to_send = relay.winner_back_to(&from, &hash(7), "the winner", "", |_| false);
    assert_eq!(to_send.len(), 1, "one node, one sending");
    assert!(
        to_send[0].line.id() == theirs.id() || to_send[0].line.id() == theirs_too.id(),
        "it went down a line of somebody else's"
    );
    assert_eq!(to_send[0].message, "the winner");

    // The same sender is not answered twice for the same winner.
    assert!(
        relay
            .winner_back_to(&from, &hash(7), "the winner", "", |_| false)
            .is_empty(),
        "answered a second time for the same winner"
    );
    // For another winner it is.
    assert_eq!(
        relay
            .winner_back_to(&from, &hash(8), "another winner", "", |_| false)
            .len(),
        1
    );
    // Nobody known sent it, or whoever sent it is shut out: nothing goes.
    assert!(
        relay
            .winner_back_to("", &hash(9), "a winner", "", |_| false)
            .is_empty()
    );
    assert!(
        relay
            .winner_back_to(&address_key("10.0.0.10"), &hash(9), "a winner", "", |_| {
                true
            })
            .is_empty()
    );
    // A line whose far end understands announcements is sent the short form
    // of a large block.
    relay.note_connection_announces(anothers.id());
    let to_send = relay.winner_back_to(
        &address_key("10.0.0.10"),
        &hash(10),
        "a large winner",
        "its announcement",
        |_| false,
    );
    assert_eq!(to_send.len(), 1);
    assert_eq!(to_send[0].message, "its announcement");
}

// ---------------------------------------------------------------------------
// A place among those blocks are pushed to
// ---------------------------------------------------------------------------

// Not the Go program's: there, and here until 13 December 2026, a node that
// asked to be pushed blocks when all 256 places were taken was answered as
// one that got a place, and was sent nothing. Tried on that day with real
// nodes, such a node followed the chain only by its once-a-minute look at
// the others, and one that mined worked on old blocks most of the time. A
// node that says it understands is now told, once, and told again when a
// place is its own.
#[test]
fn a_subscriber_past_the_last_place_is_told_so_once_and_told_when_a_place_is_its_own() {
    let relay = Relay::new();
    // Every connection of this test through one listening port: 257 pairs
    // each with a port of its own have failed to open when the machine
    // was busy with the other tests.
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let at = listener.local_addr().expect("its address");
    let one_line = || {
        let near = TcpStream::connect(at).expect("a connection to this machine");
        let (far, _) = listener.accept().expect("the other end");
        (Line::open(near, &key()), far)
    };
    let mut holding = Vec::new();
    for _ in 0..MAX_SUBSCRIBERS {
        let (line, far) = one_line();
        assert_eq!(relay.subscribe(&line, "203.0.113.1"), Subscription::Taken);
        holding.push((line, far));
    }
    let (late, _far) = one_line();
    assert_eq!(
        relay.subscribe(&late, "203.0.113.2"),
        Subscription::NoPlace,
        "the 257th was given a place"
    );
    // One that did not say it understands is told nothing: an older
    // program would not know the message.
    assert_eq!(relay.place_news(late.id()), None);
    relay.note_understands_place(late.id());
    assert_eq!(relay.place_news(late.id()), Some(PLACE_NONE));
    assert_eq!(relay.place_news(late.id()), None, "told a second time");
    // One that holds a place and understands is told nothing either.
    relay.note_understands_place(holding[0].0.id());
    assert_eq!(relay.place_news(holding[0].0.id()), None);
    // It asks again while every place is taken: still none, and no news.
    assert_eq!(relay.subscribe(&late, "203.0.113.2"), Subscription::NoPlace);
    assert_eq!(relay.place_news(late.id()), None);

    // A place comes free, and the next time it asks the place is its own.
    relay.unregister_subscriber(holding[1].0.id());
    assert_eq!(relay.subscribe(&late, "203.0.113.2"), Subscription::Taken);
    assert_eq!(relay.place_news(late.id()), Some(PLACE_HELD));
    assert_eq!(relay.place_news(late.id()), None);
    assert_eq!(relay.subscribe(&late, "203.0.113.2"), Subscription::Held);
    assert_eq!(relay.place_news(late.id()), None);

    // What was noted of a connection goes with it.
    let (other, _other_far) = one_line();
    assert_eq!(
        relay.subscribe(&other, "203.0.113.3"),
        Subscription::NoPlace
    );
    relay.note_understands_place(other.id());
    relay.unregister_subscriber(other.id());
    relay.forget_connection(other.id());
    assert_eq!(relay.place_news(other.id()), None);
}

// Not the Go program's. Found by the third round of outside review, part
// R11, C-02: whoever took the 256 places first kept them for as long as
// their connections lasted, and a node with a good record that came after
// was told there was no place, like anybody. Now it is given the place of
// one without a good record, chosen by lot, as a connection is given a
// place among the 600 (`places.rs`): once in two minutes for one address,
// and never the place of one that has a good record itself or is a seed.
// The one that makes way is told so, if it understands.
#[test]
fn a_subscriber_with_a_good_record_is_given_the_place_of_one_without() {
    let relay = Relay::new();
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let at = listener.local_addr().expect("its address");
    let one_line = || {
        let near = TcpStream::connect(at).expect("a connection to this machine");
        let (far, _) = listener.accept().expect("the other end");
        (Line::open(near, &key()), far)
    };
    let host_of = |at: usize| format!("10.1.{}.{}", at / 256, at % 256);
    let mut holding = Vec::new();
    for at in 0..MAX_SUBSCRIBERS {
        let (line, far) = one_line();
        assert_eq!(relay.subscribe(&line, &host_of(at)), Subscription::Taken);
        holding.push((line, far));
    }
    let reached = |relay: &Relay| relay.over_open_connections("a block", "", |_| false).0;
    let noon = Instant::now();
    let nobody_keeps = |_: &str| false;

    // One without a good record is given nobody's place, as before.
    let (stranger, _far) = one_line();
    let (became, made_way) =
        relay.subscribe_or_take_a_place(&stranger, "203.0.113.1", noon, false, nobody_keeps, |_| 0);
    assert_eq!(became, Subscription::NoPlace);
    assert!(made_way.is_none());

    // One with a good record, where every holder has one too or is a
    // seed: nobody makes way.
    let (pool, _far) = one_line();
    let (became, made_way) =
        relay.subscribe_or_take_a_place(&pool, "203.0.113.2", noon, true, |_| true, |_| 0);
    assert_eq!(became, Subscription::NoPlace);
    assert!(made_way.is_none());
    relay.note_understands_place(pool.id());
    assert_eq!(relay.place_news(pool.id()), Some(PLACE_NONE));

    // Holders 0 to 9 keep their places. The lot is drawn among the other
    // 246, in the order their connections were opened, and falls on the
    // fourth of them: holder 13.
    let first_ten_keep = |host: &str| (0..10).any(|at| host == host_of(at));
    let among = std::cell::Cell::new(0);
    let (became, made_way) = relay.subscribe_or_take_a_place(
        &pool,
        "203.0.113.2",
        noon,
        true,
        first_ten_keep,
        |so_many| {
            among.set(so_many);
            3
        },
    );
    assert_eq!(
        became,
        Subscription::Taken,
        "a node with a good record was given no place"
    );
    assert_eq!(among.get(), MAX_SUBSCRIBERS - 10);
    let made_way = made_way.expect("the connection that made way");
    assert_eq!(made_way.id(), holding[13].0.id());
    assert!(reached(&relay).contains("203.0.113.2"));
    assert!(
        !reached(&relay).contains(&host_of(13)),
        "the one that made way is still pushed blocks"
    );
    assert_eq!(reached(&relay).len(), MAX_SUBSCRIBERS, "still 256");
    // The newcomer had been told it has no place, and is told otherwise.
    assert_eq!(relay.place_news(pool.id()), Some(PLACE_HELD));
    // The one that made way is told once, if it understands.
    assert_eq!(relay.place_news(made_way.id()), None);
    relay.note_understands_place(made_way.id());
    assert_eq!(relay.place_news(made_way.id()), Some(PLACE_NONE));
    assert_eq!(relay.place_news(made_way.id()), None);
    // It asks again, having no good record: no place, and nobody's.
    let (became, again) =
        relay.subscribe_or_take_a_place(&made_way, &host_of(13), noon, false, nobody_keeps, |_| 0);
    assert_eq!(became, Subscription::NoPlace);
    assert!(again.is_none());

    // The same address is given another's place once in two minutes, and
    // a nanosecond short of that it is not.
    let (second, _far) = one_line();
    let short = noon + SUBSCRIBER_PLACE_TAKING_EVERY - Duration::from_nanos(1);
    let (became, made_way) =
        relay.subscribe_or_take_a_place(&second, "203.0.113.2", short, true, nobody_keeps, |_| 0);
    assert_eq!(became, Subscription::NoPlace, "twice within two minutes");
    assert!(made_way.is_none());
    // A lot outside those who may make way is taken as nought: the one
    // whose connection was opened first, which is holder 0 now that
    // nobody keeps a place but the newcomer's own address.
    let keeps = |host: &str| host == "203.0.113.2";
    let (became, made_way) = relay.subscribe_or_take_a_place(
        &second,
        "203.0.113.2",
        noon + SUBSCRIBER_PLACE_TAKING_EVERY,
        true,
        keeps,
        |so_many| so_many,
    );
    assert_eq!(became, Subscription::Taken, "at two minutes");
    assert_eq!(
        made_way.expect("the one that made way").id(),
        holding[0].0.id()
    );
    // Another address with a good record need not wait for the first.
    let (third, _far) = one_line();
    let (became, made_way) =
        relay.subscribe_or_take_a_place(&third, "203.0.113.3", noon, true, keeps, |_| 0);
    assert_eq!(became, Subscription::Taken);
    assert_eq!(
        made_way.expect("the one that made way").id(),
        holding[1].0.id()
    );
    assert_eq!(
        reached(&relay).len(),
        MAX_SUBSCRIBERS - 1,
        "256 places, two of one address"
    );

    // While a place is free nobody makes way, good record or none.
    relay.unregister_subscriber(holding[20].0.id());
    let (fourth, _far) = one_line();
    let (became, made_way) =
        relay.subscribe_or_take_a_place(&fourth, "203.0.113.4", noon, true, nobody_keeps, |_| 0);
    assert_eq!(became, Subscription::Taken);
    assert!(made_way.is_none());
}
