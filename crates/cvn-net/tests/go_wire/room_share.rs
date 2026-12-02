//! Translated from room_share_test.go.
//!
//! The strangers' room for large messages is shared out (`RoomShare`, in
//! `room.rs`): one address holds at most one largest message's worth, and half
//! of the room is kept for addresses that have delivered blocks.
//!
//! In Go whether an address has a good record is global state, set by
//! `standingOf` and `noteGoodBlockFrom` (`peer_standing.go`, not ported). Here
//! each `RoomShare` is given a closure that asks a set of the addresses with a
//! good record, which a test changes where the Go test does. `standingOf(t,
//! addresses...)`, which makes sure the addresses have no record, is a set
//! that starts empty.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use cvn_net::room::{FrameRoom, RoomShare, RoomTaker, address_key};
use cvn_net::wire::{FRAME_READ_PIECE_BYTES, FrameError, read_frame_within};

use crate::common::{describe, key, pipe, read_within, send_frames_on};

/// The addresses that have a good record. Go: the state `peerHasGoodRecord`
/// reads.
type Records = Arc<Mutex<HashSet<String>>>;

/// Go: `aStrangersRoom`. A room made the way the program makes the strangers'
/// room, so that a test never touches the real one.
fn a_strangers_room() -> Arc<FrameRoom> {
    Arc::new(FrameRoom::for_strangers())
}

/// No address has a good record. Go: `standingOf(t, addresses...)`.
fn no_records() -> Records {
    Arc::new(Mutex::new(HashSet::new()))
}

/// Go: `noteGoodBlockFrom`.
fn note_good_block_from(records: &Records, address: &str) {
    records
        .lock()
        .expect("the records")
        .insert(address.to_string());
}

/// Go: `&roomShare{room: room, key: key}`.
fn a_share(room: &Arc<FrameRoom>, records: &Records, key: &str) -> RoomShare {
    let records = Arc::clone(records);
    RoomShare::new(Arc::clone(room), key, move |address| {
        records.lock().expect("the records").contains(address)
    })
}

/// Takes `total` bytes the way a connection does, a piece at a time, and
/// reports whether every piece was taken. Go: `takeInPieces`.
fn take_in_pieces(share: &mut RoomShare, total: i64) -> bool {
    let mut taken = 0i64;
    while taken < total {
        let mut piece = FRAME_READ_PIECE_BYTES as i64;
        if total - taken < piece {
            piece = total - taken;
        }
        if !share.take(piece) {
            return false;
        }
        taken += piece;
    }
    true
}

/// What a room holds: the bytes, those of newcomers, and how many addresses
/// hold anything. Go: `theRoomHolds`.
fn the_room_holds(room: &FrameRoom) -> (i64, i64, usize) {
    (room.held(), room.newcomers_held(), room.by_address().len())
}

/// The most of the strangers' room one address may hold (Go:
/// `strangerShareBytes`).
const STRANGER_SHARE_BYTES: i64 = cvn_net::room::STRANGER_SHARE_BYTES;

// An address with many connections gets no more of the room than one
// connection would. Otherwise one address could fill the room alone.
/// Go: `TestOneAddressHoldsAtMostOneLargestMessageOfTheStrangersRoom`.
#[test]
fn one_address_holds_at_most_one_largest_message_of_the_strangers_room() {
    let (address, other) = ("198.51.100.40", "198.51.100.41");
    let records = no_records();
    let room = a_strangers_room();
    let mut first = a_share(&room, &records, address);
    let mut second = a_share(&room, &records, address);
    let mut elsewhere = a_share(&room, &records, other);

    assert!(
        take_in_pieces(&mut first, STRANGER_SHARE_BYTES),
        "the first connection could not take the largest message's worth of room"
    );
    assert!(
        !second.take(1),
        "a second connection of the same address took a byte after the first held a full share; want it refused"
    );
    assert!(
        elsewhere.take(1),
        "a connection of another address was refused a byte; want it given, since the room is not full"
    );
    elsewhere.give(1);

    let held = first.held();
    first.give(held);
    assert!(
        second.take(1),
        "the second connection was refused a byte after the first gave its room back; want it given"
    );
    let held = second.held();
    second.give(held);
    let (held, _, addresses) = the_room_holds(&room);
    assert!(
        held == 0 && addresses == 0,
        "after everything was given back the room holds {held} bytes for {addresses} addresses; want none"
    );
}

// Addresses with no good record may hold half the room between them. The
// other half is for those that have delivered blocks, so that whoever fills
// the first half with messages that lead nowhere cannot stop a large block
// from a node that has delivered before.
/// Go: `TestHalfTheStrangersRoomIsKeptForAddressesThatHaveDeliveredBlocks`.
#[test]
fn half_the_strangers_room_is_kept_for_addresses_that_have_delivered_blocks() {
    let newcomers = [
        "198.51.100.50",
        "198.51.100.51",
        "198.51.100.52",
        "198.51.100.53",
        "198.51.100.54",
    ];
    let known = [
        "198.51.100.60",
        "198.51.100.61",
        "198.51.100.62",
        "198.51.100.63",
        "198.51.100.64",
    ];
    let records = no_records();
    for address in known {
        note_good_block_from(&records, address);
    }
    let room = a_strangers_room();
    let mut holders: Vec<RoomShare> = Vec::new();
    // Go's `hold` returns the new share. Here it gives its place in `holders`.
    let hold = |holders: &mut Vec<RoomShare>, address: &str| -> usize {
        holders.push(a_share(&room, &records, address));
        holders.len() - 1
    };

    for address in &newcomers[..4] {
        let at = hold(&mut holders, address);
        assert!(
            take_in_pieces(&mut holders[at], STRANGER_SHARE_BYTES),
            "{address}, with no record, could not take a full share while the first half of the room was not full"
        );
    }
    let at = hold(&mut holders, newcomers[4]);
    assert!(
        !holders[at].take(1),
        "a fifth address with no record took a byte; want it refused, since its half of the room is full"
    );
    for (i, address) in known[..4].iter().enumerate() {
        let at = hold(&mut holders, address);
        assert!(
            take_in_pieces(&mut holders[at], STRANGER_SHARE_BYTES),
            "known address number {} could not take a full share; want the other half of the room kept for it",
            i + 1
        );
    }
    let at = hold(&mut holders, known[4]);
    assert!(
        !holders[at].take(1),
        "a fifth address with a good record took a byte when the whole room was full; want it refused"
    );
    let at = hold(&mut holders, newcomers[4]);
    assert!(
        !holders[at].take(1),
        "an address with no record took a byte when the whole room was full; want it refused"
    );

    for holder in &mut holders {
        let held = holder.held();
        holder.give(held);
    }
    let (held, newcomers_held, addresses) = the_room_holds(&room);
    assert!(
        held == 0 && newcomers_held == 0 && addresses == 0,
        "after everything was given back the room holds {held} bytes, {newcomers_held} of newcomers, for {addresses} addresses; want none"
    );
}

// A message is counted on the footing it began on. If its address earns a
// good record while the message is being read, what is given back is taken
// off the same count it was put on, and nothing is left over or below nought.
/// Go: `TestRoomIsGivenBackOnTheCountItWasTakenOn`.
#[test]
fn room_is_given_back_on_the_count_it_was_taken_on() {
    let address = "198.51.100.70";
    let records = no_records();
    let room = a_strangers_room();
    let mut share = a_share(&room, &records, address);

    assert!(
        share.take(1000),
        "set-up: a share of 1000 bytes was refused"
    );
    let (_, newcomers_held, _) = the_room_holds(&room);
    assert_eq!(
        newcomers_held, 1000,
        "an address with no record took 1000 bytes and the newcomers hold {newcomers_held}; want 1000"
    );
    note_good_block_from(&records, address);
    share.give(1000);

    let (held, newcomers_held, addresses) = the_room_holds(&room);
    assert!(
        held == 0 && newcomers_held == 0 && addresses == 0,
        "after giving back, the room holds {held} bytes, {newcomers_held} of newcomers, for {addresses} addresses; want none"
    );
    // The next message begins on its own footing: the address now has a record.
    assert!(share.take(10), "a share of 10 bytes was refused");
    let (_, newcomers_held, _) = the_room_holds(&room);
    assert_eq!(
        newcomers_held, 0,
        "a message from an address with a good record counted {newcomers_held} bytes against newcomers; want 0"
    );
    share.give(10);
    let (held, newcomers_held, _) = the_room_holds(&room);
    assert!(
        held == 0 && newcomers_held == 0,
        "after giving back, the room holds {held} bytes and the newcomers {newcomers_held}; want 0 and 0"
    );
}

// A message that finds no room is taken off the connection and not kept. The
// connection is still good, and the message after it is read in the usual way.
/// Go: `TestALargeMessageOverItsAddressShareIsNotKeptAndTheNextMessageIsStillRead`.
#[test]
fn a_large_message_over_its_address_share_is_not_kept_and_the_next_message_is_still_read() {
    let address = "198.51.100.80";
    let records = no_records();
    let room = a_strangers_room();
    let mut holder = a_share(&room, &records, address);
    let mut reader = a_share(&room, &records, address);
    assert!(
        holder.take(STRANGER_SHARE_BYTES),
        "set-up: the first connection could not take its share"
    );

    let (mut server, client) = pipe();
    let large = "d".repeat(300 << 10);
    let sender = send_frames_on(&client, false, &[&large, "PEER_PING:next"]);
    read_within(&server, 10);

    match read_frame_within(&mut server, Some(&mut reader)) {
        Err(FrameError::NoRoom) => {}
        other => panic!(
            "a large message over its address's share gave {}; want errNoRoomForFrame (NoRoom) and nothing held",
            describe(&other)
        ),
    }
    let next = read_frame_within(&mut server, Some(&mut reader)).unwrap_or_else(|error| {
        panic!("the message after the refused one gave {error}; want it read whole and signed")
    });
    assert!(
        next.payload == b"PEER_PING:next" && key().verifies(&next.payload, &next.signature),
        "the message after the refused one gave {:?}; want it read whole and signed",
        String::from_utf8_lossy(&next.payload)
    );
    let (held, _, _) = the_room_holds(&room);
    assert_eq!(
        held, STRANGER_SHARE_BYTES,
        "the room holds {held} bytes; want only the {STRANGER_SHARE_BYTES} the first connection holds"
    );
    sender.join().expect("the sender ends");
    // Go: `t.Cleanup(func() { holder.give(holder.held) })`.
    let held = holder.held();
    holder.give(held);
}

// A seed has a room of its own. Anyone else draws on the strangers' room, by
// the name the limits on an address go by: an IPv4 address itself, and the
// first 64 bits of an IPv6 address.
//
// In part: only the names are checked. Which room a connection draws on is
// chosen by `roomShareFor` and `isSeedHost` against `Params.SeedHosts`, none
// of which is ported, so these Go checks are left out: that a seed's address
// gets the seeds' room itself, and that a stranger's share is of the strangers'
// room (the room of a `RoomShare` is private, too). What is carried over is
// what the key of a stranger's share is made with, `limitKey`, which is
// `address_key` here: the IPv4 key, and the IPv6 key of the first 64 bits.
/// Go: `TestASeedDrawsOnTheSeedsRoomAndAStrangerOnItsOwnShare`.
#[test]
fn a_seed_draws_on_the_seeds_room_and_a_stranger_on_its_own_share() {
    // Go compares a stranger's key with `limitKey("198.51.100.7")`, which is
    // the address itself for IPv4.
    assert_eq!(
        address_key("198.51.100.7"),
        "198.51.100.7",
        "a stranger's key is not the name the limits keep for its address"
    );
    let v6 = address_key("2001:db8:1:2:3:4:5:6");
    assert!(
        v6.ends_with("/64") && v6 == "2001:db8:1:2::/64",
        "an IPv6 stranger's key is {v6:?}; want its first 64 bits, 2001:db8:1:2::/64"
    );
}
