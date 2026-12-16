//! SHA-256 and hex, as the rules use them, and SHA-256 with a key.

use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// The SHA-256 hash of some bytes.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

/// The SHA-256 hash of some bytes, as 64 lower-case hex digits.
pub fn sha256_hex(data: &[u8]) -> String {
    hex_lower(&sha256(data))
}

/// The SHA-256 hash of everything a reader gives, as 64 lower-case hex
/// digits (Go: `io.Copy` into `sha256.New()`, which the backups use to
/// fingerprint a chain file without holding it in memory).
pub fn sha256_hex_of_reader(mut reader: impl std::io::Read) -> std::io::Result<String> {
    let mut sum = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => sum.update(&buffer[..count]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    let bytes: [u8; 32] = sum.finalize().into();
    Ok(hex_lower(&bytes))
}

/// SHA-256 with a key (HMAC-SHA-256, RFC 2104): only one who holds the key
/// can make it for a message, or tell whether one made for a message is
/// right. The pool's node and its paying command prove their messages to
/// each other with it (the third round of outside review, part R11, P-01).
/// Written out here on SHA-256 itself, so that it needs nothing more.
///
/// The key's block and the two blocks made of it are wiped once used, and
/// the two hashes, whose states after those blocks would let anyone make
/// every proof, wipe themselves when they are dropped (sha2's `zeroize`
/// feature; the fourth round of outside review, part R14-5).
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    // A key longer than a block is hashed first; a shorter one is filled
    // out with noughts.
    let mut block = Zeroizing::new([0u8; BLOCK]);
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&sha256(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut pad = Zeroizing::new([0u8; BLOCK]);
    let mut inner = Sha256::new();
    for (padded, byte) in pad.iter_mut().zip(block.iter()) {
        *padded = byte ^ 0x36;
    }
    inner.update(&pad[..]);
    inner.update(message);
    let mut outer = Sha256::new();
    for (padded, byte) in pad.iter_mut().zip(block.iter()) {
        *padded = byte ^ 0x5c;
    }
    outer.update(&pad[..]);
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// Whether two runs of bytes are the same, in a time that does not depend
/// on where they differ: a proof is compared so, so that how long the
/// answer takes tells nothing of how much of a guess was right.
pub fn same_bytes(one: &[u8], other: &[u8]) -> bool {
    if one.len() != other.len() {
        return false;
    }
    let differ = one
        .iter()
        .zip(other)
        .fold(0u8, |differ, (a, b)| differ | (a ^ b));
    std::hint::black_box(differ) == 0
}

/// SHA-256 applied twice, as Bitcoin hashes a block header.
pub fn double_sha256(data: &[u8]) -> [u8; 32] {
    sha256(&sha256(data))
}

/// A text in small letters as the Go program makes one (`strings.ToLower`):
/// each letter by itself, to its one small letter. Rust's own way differs
/// for a few letters. It writes a capital I with a dot as an i and a
/// separate dot, which is a byte longer, and a capital sigma at the end of a
/// word in its final form. Where a text is counted or compared after this,
/// the two ways must not differ (found by an outside review, R1 finding 3).
///
/// One difference is left. Which letters have a small form is a table in
/// each language's library, and the two tables are of different years:
/// Go 1.27.4 follows Unicode 17 and Rust 1.100 follows Unicode 18, which
/// gave twenty more letters a small form. For those twenty the two programs
/// differ, and will until both libraries are of one year. No rule reads
/// such a letter: see "What may differ" in `PARITY.md`.
pub fn lowercase_as_go(text: &str) -> String {
    text.chars()
        .map(|letter| match letter {
            '\u{130}' => 'i',
            letter => letter.to_lowercase().next().unwrap_or(letter),
        })
        .collect()
}

/// Bytes written as lower-case hex.
pub fn hex_lower(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    text
}

/// Reads hex written in either case. Nothing is returned for an odd number
/// of digits or for anything that is not a hex digit.
pub fn decode_hex(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| Some(hex_value(pair[0])? << 4 | hex_value(pair[1])?))
        .collect()
}

fn hex_value(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        _ => None,
    }
}

/// Whether `text` is exactly `length` lower-case hex digits.
pub fn is_lower_hex(text: &str, length: usize) -> bool {
    text.len() == length
        && text
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

/// The same bytes in the opposite order.
pub fn reversed(bytes: &[u8]) -> Vec<u8> {
    bytes.iter().rev().copied().collect()
}
