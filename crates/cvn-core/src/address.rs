//! Addresses and their checksum.
//!
//! An address names the key that may spend a coin. It is "CVN_", then the
//! first 20 bytes of the SHA-256 hash of the public key in hex, then four
//! more bytes in hex: a checksum of the rest. A slip of the hand gives
//! something that is not an address at all.
//!
//! Three keys can share an address. It is made the same way from the three
//! public keys written in rising order with a bar between, after the words
//! `CVN shared address v1|`, and looks like any other address. Two of the
//! three keys spend its coins (`transfer.rs`, "Two of three").

use crate::hash::{hex_lower, is_lower_hex, sha256};
use crate::signature::is_public_key;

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

/// How many keys share a shared address.
pub const SHARED_KEYS: usize = 3;
/// How many of them must sign to spend its coins.
pub const SHARED_SIGNERS: usize = 2;
/// What is hashed before the keys of a shared address. No public key
/// begins with it, so no text is both one key and three.
pub const SHARED_ADDRESS_TAG: &str = "CVN shared address v1|";

/// The keys of a shared address, if `text` is the one way they are
/// written: three public keys of 128 lower-case hex digits each, with a
/// bar between, in rising order. Rising order means no key is there twice,
/// and three keys have one text and so one address, whoever writes them
/// down. Each must be a point of the curve, a key somebody could hold: an
/// address made with two that are not would hold its coins for ever.
pub fn shared_keys(text: &str) -> Option<[&str; SHARED_KEYS]> {
    let mut parts = text.split('|');
    let keys = [parts.next()?, parts.next()?, parts.next()?];
    if parts.next().is_some() || keys.iter().any(|key| !is_lower_hex(key, 128)) {
        return None;
    }
    if !(keys[0] < keys[1] && keys[1] < keys[2]) {
        return None;
    }
    keys.iter().all(|key| is_public_key(key)).then_some(keys)
}

/// Why three keys could not be written as the keys of a shared address.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SharedKeysError {
    #[error("a public key must be 128 characters, each a digit or a letter from a to f")]
    KeyForm,
    #[error("the same public key was given twice; a shared address needs three different keys")]
    KeyTwice,
    #[error(
        "one of these is not a public key: it was mistyped or cut short. Ask its holder for it again"
    )]
    NotAKey,
}

/// Three public keys written as the keys of a shared address: in rising
/// order, whatever order they were given in.
pub fn shared_keys_text(mut keys: [&str; SHARED_KEYS]) -> Result<String, SharedKeysError> {
    if keys.iter().any(|key| !is_lower_hex(key, 128)) {
        return Err(SharedKeysError::KeyForm);
    }
    if keys.iter().any(|key| !is_public_key(key)) {
        return Err(SharedKeysError::NotAKey);
    }
    keys.sort_unstable();
    if keys[0] == keys[1] || keys[1] == keys[2] {
        return Err(SharedKeysError::KeyTwice);
    }
    Ok(keys.join("|"))
}

/// The address three keys share, or nothing if `keys_text` is not how the
/// keys of a shared address are written.
pub fn address_of_shared_keys(keys_text: &str) -> Option<String> {
    shared_keys(keys_text)?;
    Some(address_of_shared_keys_as_written(keys_text))
}

/// The address of a text already shown to be the keys of a shared address
/// ([`shared_keys`]). For the rules, which have read the keys once and do
/// not read them again; of any other text it makes an address nobody can
/// spend from.
pub(crate) fn address_of_shared_keys_as_written(keys_text: &str) -> String {
    let hash = sha256(format!("{SHARED_ADDRESS_TAG}{keys_text}").as_bytes());
    address_with_body(&hex_lower(&hash[..20]))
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
