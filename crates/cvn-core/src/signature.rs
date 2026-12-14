//! Signatures on the P-256 curve.
//!
//! What is signed is the SHA-256 hash of a message's bytes. A public key is
//! written as its two coordinates, 64 hex digits each; a signature as its two
//! numbers, 64 hex digits each.
//!
//! Every signature has a mirror image that the curve accepts just as well.
//! The check here accepts both; the transfer format lets only the lower one
//! through, and wallets always make that one.

use num_bigint::BigUint;
use p256::ecdsa::signature::hazmat::{PrehashSigner, PrehashVerifier};
use p256::ecdsa::{Signature, SigningKey, VerifyingKey};
use zeroize::Zeroizing;

use crate::hash::{decode_hex, hex_lower, is_lower_hex, sha256};

const ORDER_HEX: &[u8] = b"ffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551";

/// The order of the curve: the number of points on it.
pub fn curve_order() -> BigUint {
    BigUint::parse_bytes(ORDER_HEX, 16).expect("the order of the curve is written above in hex")
}

/// Half the order of the curve. A signature whose second number is above
/// this is the mirror image of one whose second number is below it.
pub fn half_order() -> BigUint {
    curve_order() >> 1u32
}

/// Why a signature could not be made.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SigningError {
    #[error("failed to decode private key hexadecimal string")]
    PrivateKeyNotHex,
    // Go: the sentence begins in the program's own words and ends in those
    // of its library ("input overflows the modulus", for a key above the
    // number of points on the curve). The first part is kept to the letter.
    #[error(
        "failed to compute asymmetric ecdsa mathematical signatures: the private key is not a usable key for this curve"
    )]
    PrivateKeyUnusable,
}

/// The key written as 128 lower-case hex digits, if they are the two
/// coordinates of a point of the curve.
fn verifying_key(public_key_hex: &str) -> Option<VerifyingKey> {
    if !is_lower_hex(public_key_hex, 128) {
        return None;
    }
    let key = decode_hex(public_key_hex)?;
    let (x, y) = key.split_at(32);
    let mut point = [0u8; 65];
    point[0] = 4; // both coordinates follow, in full
    point[1..33].copy_from_slice(x);
    point[33..].copy_from_slice(y);
    VerifyingKey::from_sec1_bytes(&point).ok()
}

/// Whether `public_key_hex` is a public key somebody could hold: 128
/// lower-case hex digits that are the coordinates of a point of the curve.
pub fn is_public_key(public_key_hex: &str) -> bool {
    verifying_key(public_key_hex).is_some()
}

/// Whether the two numbers `r` and `s` are a signature of `message` by the
/// key `public_key_hex`.
///
/// Go: `VerifyTransactionSignature` reads each number as Go reads a number written in
/// hex, and so takes capital letters, a plus sign and noughts in front, and
/// a key with digits after its 128th. The transfer format refuses all of
/// those before this check is reached. That is mended here: the check
/// itself takes only what the format takes, each number of the signature as
/// exactly 64 lower-case hex digits and the key as exactly 128. (Number 11
/// in `PARITY.md`.)
pub fn verify_signature(public_key_hex: &str, message: &str, r: &str, s: &str) -> bool {
    if !is_lower_hex(public_key_hex, 128) || !is_lower_hex(r, 64) || !is_lower_hex(s, 64) {
        return false;
    }
    let (Some(key), Some(r), Some(s)) =
        (verifying_key(public_key_hex), decode_hex(r), decode_hex(s))
    else {
        return false; // the key is not a point of the curve
    };
    // Neither number of a signature may be nought.
    if r.iter().all(|byte| *byte == 0) || s.iter().all(|byte| *byte == 0) {
        return false;
    }
    let mut both = [0u8; 64];
    both[..32].copy_from_slice(&r);
    both[32..].copy_from_slice(&s);
    let Ok(signature) = Signature::from_slice(&both) else {
        return false; // a number at or above the order of the curve
    };
    key.verify_prehash(&sha256(message.as_bytes()), &signature)
        .is_ok()
}

/// Whether the second number of a signature, given as 64 lower-case hex
/// digits, is in its lower form.
pub fn is_lower_form(s_hex: &str) -> bool {
    BigUint::parse_bytes(s_hex.as_bytes(), 16).is_some_and(|s| s <= half_order())
}

fn signing_key(private_key_hex: &str) -> Result<SigningKey, SigningError> {
    // The key's bytes are wiped where they lay once the key is made (the
    // third round of outside review, part R10, F-04). They are a number:
    // noughts before it count for nothing, and it is put at the end of 32
    // bytes, as a number is written in 32 bytes.
    let bytes = Zeroizing::new(decode_hex(private_key_hex).ok_or(SigningError::PrivateKeyNotHex)?);
    let digits = bytes
        .iter()
        .position(|byte| *byte != 0)
        .map_or(&[][..], |first| &bytes[first..]);
    let mut key = Zeroizing::new([0u8; 32]);
    let start = 32usize
        .checked_sub(digits.len())
        .ok_or(SigningError::PrivateKeyUnusable)?;
    key[start..].copy_from_slice(digits);
    SigningKey::from_slice(key.as_slice()).map_err(|_| SigningError::PrivateKeyUnusable)
}

/// Signs a message, giving the two numbers of the signature as 64 hex digits
/// each, the second in its lower form.
///
/// The signature is the one fixed by the key and the message (RFC 6979), so
/// signing the same message twice gives the same signature.
pub fn sign(private_key_hex: &str, message: &str) -> Result<(String, String), SigningError> {
    let key = signing_key(private_key_hex)?;
    let signature: Signature = key
        .sign_prehash(&sha256(message.as_bytes()))
        .map_err(|_| SigningError::PrivateKeyUnusable)?;
    let (r, s) = signature.normalize_s().split_bytes();
    Ok((hex_lower(&r), hex_lower(&s)))
}

/// The public key that goes with a private key: its two coordinates, 64 hex
/// digits each.
pub fn public_key_of(private_key_hex: &str) -> Result<String, SigningError> {
    let key = signing_key(private_key_hex)?;
    let point = key.verifying_key().to_sec1_point(false);
    Ok(hex_lower(&point.as_bytes()[1..]))
}
