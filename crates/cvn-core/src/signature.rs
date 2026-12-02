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

use crate::hash::{decode_hex, hex_lower, sha256};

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
    #[error("the private key is not a usable key for this curve")]
    PrivateKeyUnusable,
}

/// A number as the Go program reads one written in hex: an optional sign,
/// then one or more hex digits in either case, and nothing else. Returns
/// whether the number is below nought, and its size.
fn hex_number(text: &[u8]) -> Option<(bool, BigUint)> {
    let (negative, digits) = match text.first()? {
        b'+' => (false, &text[1..]),
        b'-' => (true, &text[1..]),
        _ => (false, text),
    };
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let value = BigUint::parse_bytes(digits, 16)?;
    Some((negative && value != BigUint::ZERO, value))
}

/// A number as 32 bytes, highest first, or nothing if it needs more.
fn as_32_bytes(number: &BigUint) -> Option<[u8; 32]> {
    let bytes = number.to_bytes_be();
    let mut out = [0u8; 32];
    let start = 32usize.checked_sub(bytes.len())?;
    out[start..].copy_from_slice(&bytes);
    Some(out)
}

/// Whether the two numbers `r` and `s` are a signature of `message` by the
/// key `public_key_hex`.
///
/// This check alone takes forms the transfer format refuses before it is
/// reached: capital letters, a plus sign, noughts in front. That is how the
/// Go program's check behaves, and it is kept.
pub fn verify_signature(public_key_hex: &str, message: &str, r: &str, s: &str) -> bool {
    let key = public_key_hex.as_bytes();
    if r.is_empty() || s.is_empty() || key.len() < 128 {
        return false;
    }
    let numbers = (
        hex_number(r.as_bytes()),
        hex_number(s.as_bytes()),
        hex_number(&key[..64]),
        hex_number(&key[64..]),
    );
    let (Some(r), Some(s), Some(x), Some(y)) = numbers else {
        return false;
    };
    // A number below nought is never part of a key or a signature, and
    // neither number of a signature may be nought.
    if r.0 || s.0 || x.0 || y.0 || r.1 == BigUint::ZERO || s.1 == BigUint::ZERO {
        return false;
    }
    let (Some(r), Some(s), Some(x), Some(y)) = (
        as_32_bytes(&r.1),
        as_32_bytes(&s.1),
        as_32_bytes(&x.1),
        as_32_bytes(&y.1),
    ) else {
        return false;
    };
    let mut point = [0u8; 65];
    point[0] = 4; // both coordinates follow, in full
    point[1..33].copy_from_slice(&x);
    point[33..].copy_from_slice(&y);
    let Ok(key) = VerifyingKey::from_sec1_bytes(&point) else {
        return false; // not a point of the curve
    };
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
    let bytes = decode_hex(private_key_hex).ok_or(SigningError::PrivateKeyNotHex)?;
    let bytes =
        as_32_bytes(&BigUint::from_bytes_be(&bytes)).ok_or(SigningError::PrivateKeyUnusable)?;
    SigningKey::from_slice(&bytes).map_err(|_| SigningError::PrivateKeyUnusable)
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
