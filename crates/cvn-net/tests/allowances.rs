//! An address's allowance of messages, and an answer a node is waiting for.
//!
//! These are not translated from Go tests. The Go program's allowance reads
//! the machine's clock, so its tests of it wait in real time and try little.
//! Here the clock is given, so every figure below was worked out by hand
//! from the Go code (`TokenBucket.Allow`, `GetIPRateLimiter` and
//! `roomForALimiterLocked` in `gossip_mesh.go`, and `roomShare.take`).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_net::room::{
    FrameRoom, NEWCOMERS_ROOM_BYTES, RateLimiters, RoomShare, RoomTaker, STRANGER_SHARE_BYTES,
    TokenBucket,
};

/// How many messages in a row are allowed at one moment.
fn allowed_in_a_row(allowance: &mut TokenBucket, now: Instant) -> usize {
    (0..10_000).take_while(|_| allowance.allow(now)).count()
}

#[test]
fn an_allowance_is_so_many_at_once_and_refills_at_a_steady_rate() {
    let start = Instant::now();
    // Fifty at once, twenty more a second: what a node allows an address.
    let mut allowance = TokenBucket::new(50.0, 20.0, start);
    assert_eq!(allowed_in_a_row(&mut allowance, start), 50);
    assert!(
        !allowance.allow(start),
        "a fifty-first message at the same moment"
    );

    // A tenth of a second later two more have come back, and no more.
    let later = start + Duration::from_millis(100);
    assert_eq!(allowed_in_a_row(&mut allowance, later), 2);

    // Part of a message's worth is kept, not lost: 0.04 seconds gives 0.8,
    // which is not enough, and another 0.04 makes it 1.6.
    let later = later + Duration::from_millis(40);
    assert!(!allowance.allow(later));
    let later = later + Duration::from_millis(40);
    assert!(allowance.allow(later));
    assert!(
        !allowance.allow(later),
        "0.6 is left, which is not a message"
    );

    // However long nothing is sent, the allowance is never more than fifty.
    let much_later = later + Duration::from_secs(3600);
    assert_eq!(allowed_in_a_row(&mut allowance, much_later), 50);

    // A clock that goes backwards gives nothing and takes nothing away.
    let mut allowance = TokenBucket::new(2.0, 1.0, start + Duration::from_secs(10));
    assert_eq!(allowed_in_a_row(&mut allowance, start), 2);
    assert!(!allowance.allow(start));
}

#[test]
fn every_address_has_an_allowance_of_its_own() {
    let start = Instant::now();
    let mut allowances = RateLimiters::keeping_at_most(100, 3.0, 1.0, start);
    for address in ["203.0.113.1", "203.0.113.2"] {
        for message in 1..=3 {
            assert!(
                allowances.allow(address, start),
                "{address}, message {message}"
            );
        }
        assert!(
            !allowances.allow(address, start),
            "{address}, a fourth message"
        );
    }
    assert_eq!(allowances.kept(), 2);
    // One address's silence does not refill another's.
    let later = start + Duration::from_secs(1);
    assert!(allowances.allow("203.0.113.1", later));
    assert!(!allowances.allow("203.0.113.1", later));
}

#[test]
fn the_table_of_allowances_has_a_limit_and_those_beyond_it_share_one_allowance() {
    let start = Instant::now();
    let mut allowances = RateLimiters::keeping_at_most(3, 2.0, 1.0, start);
    for address in ["a", "b", "c"] {
        assert!(allowances.allow(address, start));
    }
    assert_eq!(allowances.kept(), 3);

    // The table is full. Two more addresses come: neither is given an
    // allowance of its own, and neither is without a limit. Between them
    // they have the one shared allowance of two.
    assert!(allowances.allow("d", start));
    assert!(allowances.allow("e", start));
    assert!(
        !allowances.allow("d", start),
        "a third message on the shared allowance"
    );
    assert!(!allowances.allow("e", start));
    assert_eq!(
        allowances.kept(),
        3,
        "an address beyond the limit was given a place"
    );

    // Those with a place still have their own.
    assert!(allowances.allow("a", start));
    assert!(!allowances.allow("a", start));
}

#[test]
fn a_full_table_lets_go_of_addresses_not_heard_from_for_a_minute() {
    let start = Instant::now();
    let mut allowances = RateLimiters::keeping_at_most(3, 2.0, 1.0, start);
    for address in ["a", "b", "c"] {
        assert!(allowances.allow(address, start));
    }
    // Half a minute on, "a" is heard from again. The others stay silent.
    assert!(allowances.allow("a", start + Duration::from_secs(30)));

    // Exactly a minute after "b" and "c" were last heard from they are not
    // yet let go: it takes more than a minute.
    let a_minute = start + Duration::from_secs(60);
    assert!(allowances.allow("d", a_minute));
    assert_eq!(
        allowances.kept(),
        3,
        "an address silent for exactly a minute was let go"
    );

    // The table is gone through at most once a second, so a moment later
    // nothing is let go even though "b" and "c" are now past the minute.
    let a_moment_later = a_minute + Duration::from_millis(500);
    assert!(allowances.allow("e", a_moment_later));
    assert_eq!(allowances.kept(), 3);

    // After that second, "b" and "c" go and the newcomer has a place. "a",
    // heard from half a minute ago, stays.
    let later = a_minute + Duration::from_millis(1500);
    assert!(allowances.allow("f", later));
    assert_eq!(allowances.kept(), 2, "the silent addresses were not let go");
    // "f" has an allowance of its own, of two: one is left.
    assert!(allowances.allow("f", later));
    assert!(!allowances.allow("f", later));
}

/// A room for strangers with its newcomers' half filled by four addresses
/// that have no good record.
fn a_room_whose_newcomers_half_is_full() -> Arc<FrameRoom> {
    let room = Arc::new(FrameRoom::for_strangers());
    for address in ["203.0.113.1", "203.0.113.2", "203.0.113.3", "203.0.113.4"] {
        assert!(room.take_for(address, true, STRANGER_SHARE_BYTES));
    }
    assert_eq!(room.newcomers_held(), NEWCOMERS_ROOM_BYTES);
    room
}

#[test]
fn an_answer_this_node_asked_for_is_not_held_to_the_newcomers_half() {
    let room = a_room_whose_newcomers_half_is_full();
    let nobody_has_a_good_record = |_: &str| false;

    // A newcomer with a large message finds the newcomers' half full.
    let mut stranger = RoomShare::new(room.clone(), "203.0.113.9", nobody_has_a_good_record);
    assert!(
        !stranger.take(40_000),
        "a newcomer took room though the newcomers' half is full"
    );

    // The same address, on a connection this node is waiting on for an
    // answer, is given room: the answer is the one large message of that
    // address this node wants.
    let waiting = Arc::new(AtomicBool::new(true));
    let asked = waiting.clone();
    let mut answering = RoomShare::new(room.clone(), "203.0.113.9", nobody_has_a_good_record)
        .on_a_connection_that_may_answer(move || asked.load(Ordering::SeqCst));
    assert!(answering.take(40_000), "an awaited answer found no room");
    assert_eq!(answering.held(), 40_000);
    // It was counted with those that have a good record, and is given back
    // on that count.
    assert_eq!(room.newcomers_held(), NEWCOMERS_ROOM_BYTES);
    answering.give(40_000);
    assert_eq!(room.newcomers_held(), NEWCOMERS_ROOM_BYTES);
    assert_eq!(room.held(), NEWCOMERS_ROOM_BYTES);
    assert_eq!(room.by_address().get("203.0.113.9"), None);

    // Once nothing is awaited on that connection, it is a newcomer again.
    waiting.store(false, Ordering::SeqCst);
    assert!(
        !answering.take(40_000),
        "a newcomer nobody is waiting on took room"
    );
}

#[test]
fn whether_an_address_has_a_good_record_is_asked_when_a_message_begins_and_not_again() {
    let room = Arc::new(FrameRoom::for_strangers());
    let good: Arc<Mutex<bool>> = Arc::new(Mutex::new(false));
    let asked = good.clone();
    let mut share = RoomShare::new(room.clone(), "203.0.113.9", move |_| {
        *asked.lock().expect("the record")
    });

    // The message begins while the address has no good record.
    assert!(share.take(10_000));
    assert_eq!(room.newcomers_held(), 10_000);
    // Half-way through, the address earns one. The rest of the message is
    // still counted as it began, so that what is given back comes off the
    // count it was put on.
    *good.lock().expect("the record") = true;
    assert!(share.take(10_000));
    assert_eq!(room.newcomers_held(), 20_000);
    share.give(20_000);
    assert_eq!((room.held(), room.newcomers_held()), (0, 0));

    // The next message begins with the good record.
    assert!(share.take(10_000));
    assert_eq!((room.held(), room.newcomers_held()), (10_000, 0));

    // No more is given back than the connection holds.
    share.give(1_000_000);
    assert_eq!((room.held(), share.held()), (0, 0));
    share.give(5);
    assert_eq!(room.held(), 0);
}

// The figures a node really uses: fifty messages at once for one address,
// twenty more each second, and never more than fifty saved up. The one
// allowance shared by the addresses that come to a full table has the same
// figures.
/// Go: the figures in `GetIPRateLimiter` and `sharedLimiter`.
#[test]
fn a_node_allows_an_address_fifty_messages_at_once_and_twenty_more_each_second() {
    let start = Instant::now();
    let mut limiters = RateLimiters::for_messages(start);
    let address = "198.51.100.90";
    let allowed = |limiters: &mut RateLimiters, address: &str, now: Instant| {
        (0..200).filter(|_| limiters.allow(address, now)).count()
    };

    assert_eq!(allowed(&mut limiters, address, start), 50);
    let a_second_later = start + Duration::from_secs(1);
    assert_eq!(allowed(&mut limiters, address, a_second_later), 20);
    let an_hour_later = a_second_later + Duration::from_secs(3600);
    assert_eq!(allowed(&mut limiters, address, an_hour_later), 50);

    // Fill the table, so that the next addresses share one allowance.
    let now = an_hour_later;
    let mut number = 0u32;
    while limiters.kept() < cvn_net::room::LIMITERS_KEPT {
        number += 1;
        let filler = format!(
            "10.{}.{}.{}",
            number >> 16,
            (number >> 8) & 255,
            number & 255
        );
        assert!(limiters.allow(&filler, now));
    }
    let newcomers: Vec<String> = (0..200).map(|n| format!("192.0.2.{n}")).collect();
    let together = |limiters: &mut RateLimiters, now: Instant| {
        newcomers
            .iter()
            .filter(|newcomer| limiters.allow(newcomer, now))
            .count()
    };
    assert_eq!(
        together(&mut limiters, now),
        50,
        "200 addresses that came to a full table were allowed more or less than fifty messages between them"
    );
    assert_eq!(limiters.kept(), cvn_net::room::LIMITERS_KEPT);
    assert_eq!(together(&mut limiters, now + Duration::from_secs(1)), 20);
}

// Go: `takeFor` does `r.byAddress[key] += n` for any `n` that is not below
// nought, so an address that takes nothing is written into the table with
// nought beside it (number 33 in `PARITY.md`). That is mended in the Rust
// program: the table holds only addresses that hold room.
//
// By hand, in a room of 1000 where one address may hold 300: an address
// that takes nothing is given its nothing and is not in the table. When it
// takes 300 it is there with 300, and taking nothing more changes nothing.
// It gives back 100 and stands at 200, gives back the 200 and is gone.
#[test]
fn an_address_that_takes_nothing_from_the_room_is_not_written_into_the_table() {
    let room = FrameRoom::shared_out(1000, 300, 500);
    let table =
        |room: &FrameRoom| -> Vec<(String, i64)> { room.by_address().into_iter().collect() };

    assert!(room.take_for("f", true, 0), "nothing was not given");
    assert!(
        table(&room).is_empty(),
        "an address that took nothing is in the table"
    );
    assert_eq!((room.held(), room.newcomers_held()), (0, 0));

    assert!(room.take_for("f", false, 300));
    assert_eq!(table(&room), [("f".to_string(), 300)]);
    assert!(room.take_for("f", false, 0));
    assert!(room.take_for("g", true, 0));
    assert_eq!(table(&room), [("f".to_string(), 300)]);

    room.give_for("f", false, 100);
    assert_eq!(table(&room), [("f".to_string(), 200)]);
    room.give_for("f", false, 200);
    assert!(
        table(&room).is_empty(),
        "an address whose room fell to nought is still in the table"
    );
    assert_eq!(room.held(), 0);
}

// Go: the counts of room are `int64`, and `r.held+n` wraps round. In a room
// of 100 that holds 10, room for the largest number there is comes to far
// below nought, which is not over 100, so it is given (number 34 in
// `PARITY.md`). That is mended in the Rust program: a count stops at the
// largest number, so the room says no, and nothing is ever below nought.
//
// These are the seven steps of the Go program's own script "counts so large
// that they wrap round" in `vectors/wire.json` (a room of 100, 50 for one
// address, 60 for newcomers), with the Rust program's answers worked out by
// hand. `wire.rs` replays that script up to its second step.
#[test]
fn a_count_of_room_stops_at_the_largest_number_and_never_wraps() {
    let room = FrameRoom::shared_out(100, 50, 60);
    let largest = i64::MAX;
    let counts = |room: &FrameRoom| {
        let table: Vec<(String, i64)> = room.by_address().into_iter().collect();
        (room.held(), room.newcomers_held(), table)
    };
    let a_holds = |held: i64| vec![("a".to_string(), held)];

    // 1. Ten are taken.
    assert!(room.take(10));
    assert_eq!(counts(&room), (10, 0, vec![]));
    // 2. Ten and the largest number is more than any number, and more than
    // 100: no. (The Go program says yes, and holds -9223372036854775799.)
    assert!(
        !room.take(largest),
        "room was given past the largest number"
    );
    assert_eq!(counts(&room), (10, 0, vec![]));
    // 3. The largest number is given back, though it was never taken. More
    // is given back than is held, so nothing is held: never less.
    room.give(largest);
    assert_eq!(counts(&room), (0, 0, vec![]));
    // 4. A newcomer takes one.
    assert!(room.take_for("a", true, 1));
    assert_eq!(counts(&room), (1, 1, a_holds(1)));
    // 5. And then the largest number: no, and nothing is changed. (The Go
    // program says yes, with three counts far below nought.)
    assert!(!room.take_for("a", true, largest));
    assert_eq!(counts(&room), (1, 1, a_holds(1)));
    // 6. It gives the largest number back: it holds nothing, and neither
    // does the room.
    room.give_for("a", true, largest);
    assert_eq!(counts(&room), (0, 0, vec![]));
    // 7. And one more: still nothing, never less.
    room.give_for("a", true, 1);
    assert_eq!(counts(&room), (0, 0, vec![]));

    // The same for each count on its own. A room that holds 90 of its 100
    // has no room for the largest number, whoever asks.
    assert!(room.take_for("b", false, 40));
    assert!(room.take(50));
    assert!(!room.take(largest));
    assert!(!room.take_for("c", false, largest));
    assert_eq!(room.held(), 90);
    // An address that holds 40 of its 50 may not take the largest number,
    // in a room with no other limit that would stop it.
    let wide = FrameRoom::shared_out(largest, 50, 0);
    assert!(wide.take_for("b", false, 40));
    assert!(
        !wide.take_for("b", false, largest),
        "an address was given room past the largest number"
    );
    // Nor may newcomers that hold 40 of their 60 between them.
    let wide = FrameRoom::shared_out(largest, 0, 60);
    assert!(wide.take_for("b", true, 40));
    assert!(
        !wide.take_for("c", true, largest),
        "newcomers were given room past the largest number"
    );
    assert_eq!((wide.held(), wide.newcomers_held()), (40, 40));
}
