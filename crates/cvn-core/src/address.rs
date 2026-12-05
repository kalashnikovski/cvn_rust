//! Addresses and their checksum.
//!
//! An address names the key that may spend a coin. It is "CVN_", then the
//! first 20 bytes of the SHA-256 hash of the public key in hex, then four
//! more bytes in hex: a checksum of the rest. A slip of the hand gives
//! something that is not an address at all.

use crate::hash::{hex_lower, is_lower_hex, sha256};

/// What every address starts with.
pub const ADDRESS_PREFIX: &str = "CVN_";
/// Hex digits of the key hash in an address: 20 bytes.
pub const ADDRESS_BODY_DIGITS: usize = 40;
/// Hex digits of the checksum in an address: 4 bytes.
pub const ADDRESS_SUM_DIGITS: usize = 8;

/// Why no address could be made from a public key.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AddressError {
    #[error("invalid public key length: expected 128 characters, got {0}")]
    PublicKeyTooShort(usize),
}

/// The checksum of an address body.
pub fn address_checksum(body: &str) -> String {
    let sum = sha256(format!("CVN address checksum v1|{body}").as_bytes());
    hex_lower(&sum[..ADDRESS_SUM_DIGITS / 2])
}

/// The address for a key hash.
pub fn address_with_body(body: &str) -> String {
    format!("{ADDRESS_PREFIX}{body}{}", address_checksum(body))
}

/// The address of a public key given as hex.
///
/// All of the text is hashed, as it is written. A text longer than a key is
/// not refused here; the transfer format refuses it elsewhere.
pub fn address_of_public_key(public_key_hex: &str) -> Result<String, AddressError> {
    if public_key_hex.len() < 128 {
        return Err(AddressError::PublicKeyTooShort(public_key_hex.len()));
    }
    let hash = sha256(public_key_hex.as_bytes());
    Ok(address_with_body(&hex_lower(&hash[..20])))
}

/// What an address looks like on this network, in words for a person (Go:
/// `addressFormDescription`).
pub fn address_form_description() -> String {
    format!(
        "{ADDRESS_PREFIX} followed by {} characters, each a digit or a letter from a to f; the last {ADDRESS_SUM_DIGITS} are a check on the rest",
        ADDRESS_BODY_DIGITS + ADDRESS_SUM_DIGITS
    )
}

/// Whether `text` is an address: the prefix, lower-case hex of the right
/// length, and a checksum that matches.
pub fn looks_like_address(text: &str) -> bool {
    let Some(rest) = text.strip_prefix(ADDRESS_PREFIX) else {
        return false;
    };
    if !is_lower_hex(rest, ADDRESS_BODY_DIGITS + ADDRESS_SUM_DIGITS) {
        return false;
    }
    let (body, sum) = rest.split_at(ADDRESS_BODY_DIGITS);
    sum == address_checksum(body)
}

/// The full form of an address written without its checksum, or nothing if
/// `text` is not such an address. The checksum follows from the rest, so
/// nothing is guessed. It is for an address saved before the checksum
/// existed, never for one somebody has just typed.
pub fn complete_older_address(text: &str) -> Option<String> {
    let body = text.strip_prefix(ADDRESS_PREFIX)?;
    is_lower_hex(body, ADDRESS_BODY_DIGITS).then(|| address_with_body(body))
}
