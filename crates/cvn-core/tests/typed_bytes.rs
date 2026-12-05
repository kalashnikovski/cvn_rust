//! What is typed, as the bytes it came in.
//!
//! A terminal that is not set to UTF-8 gives bytes that are no text for a
//! letter with an accent. The Go program keeps a typed line as it came
//! (`strings.TrimSpace` of the line), and a password is locked with those
//! bytes. A program that turned each such byte into the mark for "no
//! letter" would lock under another password, would not open a key the Go
//! program saved, and would take two different passwords for one.
//!
//! The table below is what Go's `strings.TrimSpace` gave for each line,
//! printed by a Go program on 6 December 2026 (hex in, hex out).

use cvn_core::hash::{decode_hex, hex_lower};
use cvn_core::recovery::{
    PasswordLock, RecoveryError, SavedKey, signing_key_from, signing_key_from_bytes, trimmed_as_go,
};

/// A line as it was typed, and what Go's `strings.TrimSpace` leaves of it.
const TRIMMED_BY_GO: [(&str, &str); 28] = [
    // Blank space inside, beside a byte that is no letter, stays.
    ("7820e9", "7820e9"),
    ("e92078", "e92078"),
    ("207820e920", "7820e9"),
    ("7820c2a0e9", "7820c2a0e9"),
    ("2020616263202020", "616263"),
    ("090d0a", ""),
    ("", ""),
    // A space that does not break, which is blank space.
    ("c2a0616263c2a0", "616263"),
    // Its second byte alone is no letter at all, and stays.
    ("a0616263a0", "a0616263a0"),
    ("20e920", "e9"),
    ("e920", "e9"),
    ("20e9", "e9"),
    // Blank space after bytes that are no letter, and before them.
    ("e180c2a0", "e180"),
    ("c2a0e180", "e180"),
    ("e3808078e280a8", "78"),
    // A space of no width and a mark of byte order are not blank space.
    ("e2808b78", "e2808b78"),
    ("efbbbf78", "efbbbf78"),
    ("1c781f", "1c781f"),
    ("c28578c285", "78"),
    ("0b0c780b0c", "78"),
    ("20c2", "c2"),
    ("c220", "c2"),
    ("e19a8078e19a80", "78"),
    // Half of a pair, and a number beyond the last letter: no letters.
    ("eda08020", "eda080"),
    ("20f4908080", "f4908080"),
    ("e2819f", ""),
    ("e2819f78e2819f", "78"),
    // A password with an accent from a Latin-1 terminal, as it is typed.
    (
        "20636166e92070617373776f72640d0a",
        "636166e92070617373776f7264",
    ),
];

#[test]
fn blank_space_is_taken_off_a_typed_line_as_go_takes_it_off() {
    for (typed, left) in TRIMMED_BY_GO {
        let typed = decode_hex(typed).expect("hex");
        assert_eq!(
            hex_lower(trimmed_as_go(&typed)),
            left,
            "of {}",
            hex_lower(&typed)
        );
    }
}

const KEY: &str = "00000000000000000000000000000000000000000000000000000000000000a7";
const SALT: [u8; 16] = [3; 16];
const NONCE: [u8; 12] = [5; 12];

/// A password with a byte that is no UTF-8, and one that differs from it
/// in that byte alone.
const ODD: &[u8] = b"caf\xe9 password";
const OTHER_ODD: &[u8] = b"caf\xe8 password";

#[test]
fn a_password_is_the_bytes_that_were_typed() {
    let saved = SavedKey::lock(KEY, ODD, &SALT, &NONCE, 2, &PasswordLock).expect("it is saved");
    assert_eq!(saved.open(ODD, &PasswordLock), Ok(KEY.to_string()));
    // What the same line would be with the mark for "no letter", and what
    // it would be had the terminal been set to UTF-8.
    let with_the_mark = format!("caf{} password", char::REPLACEMENT_CHARACTER);
    let as_text = format!("caf{} password", char::from(0xe9_u8));
    for wrong in [
        OTHER_ODD,
        with_the_mark.as_bytes(),
        as_text.as_bytes(),
        b"caf password",
    ] {
        assert_eq!(
            saved.open(wrong, &PasswordLock),
            Err(RecoveryError::WrongPassword),
            "{}",
            hex_lower(wrong)
        );
    }

    // Typed where a wallet asks for a key, with blank space round it.
    let typed = [b"  ".as_slice(), ODD, b" \r\n"].concat();
    let (key, _) =
        signing_key_from_bytes(&typed, Some(&saved), &PasswordLock).expect("the password opens");
    assert_eq!(key, KEY);
    assert_eq!(
        signing_key_from_bytes(OTHER_ODD, Some(&saved), &PasswordLock),
        Err(RecoveryError::WrongPassword)
    );

    // A password that is text is the same through both doors.
    let plain = SavedKey::lock(KEY, "plain password", &SALT, &NONCE, 2, &PasswordLock)
        .expect("it is saved");
    assert_eq!(
        signing_key_from(" plain password ", Some(&plain), &PasswordLock),
        signing_key_from_bytes(b" plain password ", Some(&plain), &PasswordLock)
    );
    assert_eq!(
        plain.open(b"plain password", &PasswordLock),
        Ok(KEY.to_string())
    );
}

/// How long a password is, is counted in bytes, as Go counts it: seven
/// bytes that are no letters are seven, though the mark for each would
/// make twenty-one.
#[test]
fn a_password_is_as_long_as_its_bytes() {
    assert!(matches!(
        SavedKey::lock(KEY, [0xe9_u8; 7], &SALT, &NONCE, 2, &PasswordLock),
        Err(RecoveryError::PasswordTooShort)
    ));
    assert!(SavedKey::lock(KEY, [0xe9_u8; 8], &SALT, &NONCE, 2, &PasswordLock).is_ok());
}

/// Bytes that are no text are no key and no words, with or without a key
/// saved: what the wallet says is what it says of any other such text.
#[test]
fn bytes_that_are_no_text_are_neither_a_key_nor_words() {
    assert_eq!(
        signing_key_from_bytes(b"\xe9\xe8", None, &PasswordLock),
        Err(RecoveryError::NeitherKeyNorWords)
    );
    assert_eq!(
        signing_key_from_bytes(b"caf\xe9 au lait", None, &PasswordLock),
        signing_key_from("cafe au lait", None, &PasswordLock)
    );
    assert_eq!(
        signing_key_from_bytes(b" \t ", None, &PasswordLock),
        Err(RecoveryError::NothingGiven)
    );
}
