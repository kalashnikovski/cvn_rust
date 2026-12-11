//! The limit on how many large blocks from other nodes are read at once
//! (`largeBlockDecodes` in the Go program's `decode_limits.go`).
//!
//! The places are shared by the whole program, so the tests here take
//! turns: each holds `TURN` while it runs.

use std::sync::Mutex;
use std::sync::mpsc;
use std::time::Duration;

use cvn_core::network::Network;
use cvn_core::wire::{
    LARGE_BLOCK_MESSAGE_BYTES, LARGE_BLOCKS_READ_AT_ONCE, LargeBlockPlace, WireError,
    decode_block_from_peer, take_large_block_place,
};

static TURN: Mutex<()> = Mutex::new(());

/// Long enough for a read that does not wait to end, on a busy machine.
const SOON: Duration = Duration::from_secs(20);
/// Long enough to see that a read is waiting.
const A_WHILE: Duration = Duration::from_millis(400);

/// A message of a block that is one byte over the size of a large one. Its
/// padding is a field no block has, with no list in it.
fn large_message() -> Vec<u8> {
    let mut message = br#"{"height":1,"padding":""#.to_vec();
    message.resize(LARGE_BLOCK_MESSAGE_BYTES - 1, b'a');
    message.extend_from_slice(br#""}"#);
    assert_eq!(message.len(), LARGE_BLOCK_MESSAGE_BYTES + 1);
    message
}

/// Every place there is, taken.
fn every_place() -> Vec<LargeBlockPlace> {
    (0..LARGE_BLOCKS_READ_AT_ONCE)
        .map(|_| take_large_block_place())
        .collect()
}

/// Reads a message on a thread of its own and says when the reading ended.
fn read_on_a_thread(message: Vec<u8>) -> mpsc::Receiver<Result<(), WireError>> {
    let (said, heard) = mpsc::channel();
    std::thread::spawn(move || {
        let read = decode_block_from_peer(&message, &Network::devnet_as_go()).map(|_| ());
        let _ = said.send(read);
    });
    heard
}

#[test]
fn there_are_four_places_and_a_large_block_is_one_over_256_kib() {
    assert_eq!(LARGE_BLOCKS_READ_AT_ONCE, 4);
    assert_eq!(LARGE_BLOCK_MESSAGE_BYTES, 256 << 10);
}

#[test]
fn a_large_block_waits_while_every_place_is_taken_and_is_read_when_one_is_given_back() {
    let _turn = TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut places = every_place();
    let heard = read_on_a_thread(large_message());
    assert!(
        heard.recv_timeout(A_WHILE).is_err(),
        "a large block was read with every place taken"
    );
    places.pop();
    let _read = heard
        .recv_timeout(SOON)
        .expect("a place was given back and the block was not read");
}

#[test]
fn a_block_that_is_not_large_does_not_wait() {
    let _turn = TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let _places = every_place();
    // Exactly the size is not over it.
    let mut message = large_message();
    message.remove(30);
    assert_eq!(message.len(), LARGE_BLOCK_MESSAGE_BYTES);
    let _read = read_on_a_thread(message)
        .recv_timeout(SOON)
        .expect("a block of the size itself waited for a place");
    let _read = read_on_a_thread(br#"{"height":1}"#.to_vec())
        .recv_timeout(SOON)
        .expect("a small block waited for a place");
}

#[test]
fn a_large_block_with_too_many_list_items_is_refused_without_waiting() {
    let _turn = TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let _places = every_place();
    // A list of more numbers than any block of its length could hold.
    let mut message = b"[".to_vec();
    while message.len() < LARGE_BLOCK_MESSAGE_BYTES {
        message.extend_from_slice(b"1,");
    }
    message.extend_from_slice(b"1]");
    let read = read_on_a_thread(message)
        .recv_timeout(SOON)
        .expect("a block refused unread waited for a place");
    assert_eq!(read, Err(WireError::TooManyListItems));
}

#[test]
fn a_place_is_given_back_however_the_reading_ended() {
    let _turn = TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    // More reads than there are places, one after another, some of a
    // message that cannot be read: each gives its place back.
    let mut broken = large_message();
    broken.truncate(LARGE_BLOCK_MESSAGE_BYTES + 1 - 2);
    broken.extend_from_slice(b"aa");
    for round in 0..3 * LARGE_BLOCKS_READ_AT_ONCE {
        let message = if round % 2 == 0 {
            broken.clone()
        } else {
            large_message()
        };
        let _read = read_on_a_thread(message)
            .recv_timeout(SOON)
            .expect("a read found no place");
    }
    assert!(
        decode_block_from_peer(&broken, &Network::devnet_as_go()).is_err(),
        "a message cut short was read"
    );
    // Every place is free again: all can be taken.
    let (said, heard) = mpsc::channel();
    std::thread::spawn(move || {
        let places = every_place();
        let _ = said.send(places.len());
    });
    assert_eq!(heard.recv_timeout(SOON), Ok(LARGE_BLOCKS_READ_AT_ONCE));
}

#[test]
fn more_large_blocks_than_places_are_all_read_in_the_end() {
    let _turn = TURN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let waiting: Vec<_> = (0..3 * LARGE_BLOCKS_READ_AT_ONCE)
        .map(|_| read_on_a_thread(large_message()))
        .collect();
    for heard in waiting {
        let _read = heard
            .recv_timeout(SOON)
            .expect("a large block was never read");
    }
}
