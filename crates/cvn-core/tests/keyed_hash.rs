//! The keyed hash the pool's node and its paying command prove their
//! messages with (the third round of outside review, part R11, P-01), held
//! to every HMAC-SHA-256 case of RFC 4231, and the comparison that takes
//! as long whatever bytes differ.

use cvn_core::hash::{decode_hex, hex_lower, hmac_sha256, same_bytes};

fn bytes(hex: &str) -> Vec<u8> {
    decode_hex(hex).expect("hex")
}

/// RFC 4231, section 4: the key, the data, and HMAC-SHA-256 of them. Case 5
/// gives only the first 128 bits.
const CASES: [(&str, &[u8], &str); 7] = [
    (
        "0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b",
        b"Hi There",
        "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7",
    ),
    (
        "4a656665",
        b"what do ya want for nothing?",
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843",
    ),
    (
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        &[0xdd; 50],
        "773ea91e36800e46854db8ebd09181a72959098b3ef8c122d9635514ced565fe",
    ),
    (
        "0102030405060708090a0b0c0d0e0f10111213141516171819",
        &[0xcd; 50],
        "82558a389a443c0ea4cc819899f2083a85f0faa3e578f8077a2e3ff46729665b",
    ),
    (
        "0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c0c",
        b"Test With Truncation",
        "a3b6167473100ee06e0c796c2955552b",
    ),
    (
        "",
        b"Test Using Larger Than Block-Size Key - Hash Key First",
        "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54",
    ),
    (
        "",
        b"This is a test using a larger than block-size key and a larger than block-size data. The key needs to be hashed before being used by the HMAC algorithm.",
        "9b09ffa71b942fcb27635fbcd5b0e944bfdc63644f0713938a7f51535c3a35e2",
    ),
];

#[test]
fn the_keyed_hash_gives_every_answer_of_rfc_4231() {
    for (number, (key, data, wanted)) in CASES.iter().enumerate() {
        // Cases 6 and 7: a key of 131 bytes of 0xaa, longer than a block.
        let key = if key.is_empty() {
            vec![0xaa; 131]
        } else {
            bytes(key)
        };
        let made = hex_lower(&hmac_sha256(&key, data));
        assert!(
            made.starts_with(wanted),
            "case {}: {made}, and RFC 4231 gives {wanted}",
            number + 1
        );
        if wanted.len() == 64 {
            assert_eq!(&made, wanted, "case {}", number + 1);
        }
    }
}

#[test]
fn bytes_are_the_same_only_if_every_one_is() {
    assert!(same_bytes(b"", b""));
    assert!(same_bytes(&[7; 32], &[7; 32]));
    let mut other = [7; 32];
    for place in [0, 15, 31] {
        other[place] = 8;
        assert!(!same_bytes(&[7; 32], &other), "byte {place}");
        other[place] = 7;
    }
    assert!(!same_bytes(&[7; 32], &[7; 31]));
    assert!(!same_bytes(&[7; 31], &[7; 32]));
}
