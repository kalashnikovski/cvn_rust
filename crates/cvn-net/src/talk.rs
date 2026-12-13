//! What nodes say to each other: the names of the messages, and the few
//! words some of them carry.
//!
//! A message is bytes, and the Go program treats it as bytes: it may hold
//! anything, text or not. So nothing here turns a message into text first.
//! Every name and every body must be the Go program's to the byte, since a
//! Rust node and a Go node speak to each other.

use cvn_core::hash::is_lower_hex;
use cvn_core::json::{quoted, read_number_and_text};

/// The other end says what it understands.
pub const RELAY_FEATURES: &str = "RELAY_FEATURES:";
/// "Send new blocks and transfers back down this connection."
pub const RELAY_SUBSCRIBE: &str = "RELAY_SUBSCRIBE:";
/// The answer to it.
pub const RELAY_ACK: &str = "RELAY_ACK:";
/// A hello.
pub const PEER_PING: &str = "PEER_PING:";
/// The list of nodes a hello is answered with.
pub const PEER_LIST: &str = "PEER_LIST:";
/// A transfer.
pub const TX_BROADCAST: &str = "TX_BROADCAST:";
/// A block.
pub const BLOCK_BROADCAST: &str = "BLOCK_BROADCAST:";
/// "I have this block", in place of a large block.
pub const BLOCK_ANNOUNCE: &str = "BLOCK_ANNOUNCE:";
/// "Send me this block."
pub const BLOCK_REQUEST: &str = "BLOCK_REQUEST:";
/// A question about the other end's chain.
pub const CHAIN_ASK: &str = "CHAIN_ASK:";
/// The answer to one.
pub const CHAIN_ANSWER: &str = "CHAIN_ANSWER:";

/// What a node says to another to be told of others.
pub const PING_TEXT: &str = "PEER_PING:DISCOVERY_REQUEST";
/// What follows it when the sender is not to be passed on.
pub const PING_PRIVATE_MARK: &str = ":PRIVATE";
/// The first entry of the list a private node answers a hello with.
pub const LIST_PRIVATE_MARK: &str = "do-not-list";

/// What a node says to tell the other end that it understands
/// announcements.
pub const FEATURE_ANNOUNCE: &str = "announce";
/// What a node says to tell the other end that it answers questions about
/// its chain.
pub const FEATURE_ASK: &str = "ask";
/// What a node says to tell the other end that it understands being told
/// whether it holds a place among those blocks are pushed to.
pub const FEATURE_PLACE: &str = "place";
/// Everything this node says it understands.
pub const FEATURES_SAID: &str = "announce,ask,place";

/// What a node says to one that asked to be pushed blocks and understands
/// it: whether it holds a place among those they are pushed to.
pub const RELAY_PLACE: &str = "RELAY_PLACE:";
/// Every place is taken: no block is pushed down this connection.
pub const PLACE_NONE: &str = "none";
/// A place has come free and is this connection's now.
pub const PLACE_HELD: &str = "held";

/// One character off the front of some bytes, if they begin with one.
fn first_char(bytes: &[u8]) -> Option<(char, usize)> {
    (1..=bytes.len().min(4)).find_map(|length| {
        let text = std::str::from_utf8(&bytes[..length]).ok()?;
        text.chars().next().map(|letter| (letter, length))
    })
}

/// One character off the end of some bytes, if they end with one.
fn last_char(bytes: &[u8]) -> Option<(char, usize)> {
    (1..=bytes.len().min(4)).find_map(|length| {
        let text = std::str::from_utf8(&bytes[bytes.len() - length..]).ok()?;
        let mut letters = text.chars();
        let letter = letters.next()?;
        letters.next().is_none().then_some((letter, length))
    })
}

/// A message without the blank space before and after it, as the Go
/// program takes it off (`strings.TrimSpace`). Bytes that are not text are
/// not blank space, and stay.
pub fn trimmed(mut message: &[u8]) -> &[u8] {
    while let Some((letter, length)) = first_char(message) {
        if !letter.is_whitespace() {
            break;
        }
        message = &message[length..];
    }
    while let Some((letter, length)) = last_char(message) {
        if !letter.is_whitespace() {
            break;
        }
        message = &message[..message.len() - length];
    }
    message
}

/// What follows a message's name, if the message has that name.
pub fn body_of<'a>(message: &'a [u8], name: &str) -> Option<&'a [u8]> {
    message.strip_prefix(name.as_bytes())
}

/// Whether some bytes hold a word anywhere in them (`strings.Contains`).
pub fn holds(message: &[u8], word: &str) -> bool {
    word.is_empty()
        || message
            .windows(word.len())
            .any(|window| window == word.as_bytes())
}

/// Whether a `RELAY_FEATURES` message names a feature, as a whole word
/// between commas.
pub fn says_feature(message: &[u8], feature: &str) -> bool {
    body_of(message, RELAY_FEATURES)
        .unwrap_or(message)
        .split(|byte| *byte == b',')
        .any(|word| trimmed(word) == feature.as_bytes())
}

/// What is sent in place of a large block, and what a block is asked for
/// by: its height and its identifier.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Announcement {
    pub height: i64,
    pub hash: String,
}

impl Announcement {
    /// The words as the Go program writes them.
    pub fn to_json(&self) -> String {
        format!(
            "{{\"height\":{},\"hash\":{}}}",
            self.height,
            quoted(&self.hash)
        )
    }

    /// The words as the Go program reads them, or nothing if they cannot be
    /// read. Nothing is checked here: a height of nought and an identifier
    /// that is none come back as they stand.
    pub fn read(body: &[u8]) -> Option<Announcement> {
        let (height, hash) = read_number_and_text(body, "height", "hash").ok()?;
        Some(Announcement { height, hash })
    }

    /// Whether the identifier is one a block can have: 64 hex digits in
    /// small letters.
    pub fn names_a_block(&self) -> bool {
        is_lower_hex(&self.hash, 64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blank_space_is_taken_off_both_ends_and_bytes_that_are_not_text_stay() {
        assert_eq!(trimmed(b"  \t PEER_PING: \r\n"), b"PEER_PING:");
        assert_eq!(trimmed("\u{a0}\u{3000}x\u{2028}".as_bytes()), b"x");
        assert_eq!(trimmed(b" \xff x \xff "), b"\xff x \xff");
        // The second half of a two-byte character by itself is not a space.
        assert_eq!(trimmed(b"x\xa0"), b"x\xa0");
        assert_eq!(trimmed(b" \t "), b"");
        assert_eq!(trimmed(b""), b"");
    }

    #[test]
    fn a_feature_is_a_whole_word_between_commas() {
        assert!(says_feature(b"RELAY_FEATURES:announce,ask", "ask"));
        assert!(says_feature(b"RELAY_FEATURES: ask ", "ask"));
        assert!(!says_feature(b"RELAY_FEATURES:mask,asking", "ask"));
        assert!(holds(b"RELAY_FEATURES:unannounced", "announce"));
        assert!(!holds(b"RELAY_FEATURES:ask", "announce"));
    }
}
