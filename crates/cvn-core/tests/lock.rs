//! The lock on a saved key, held to the Go program's own lock.
//!
//! `vectors/lock.json` is what the Go program's lock (`savedKeyCipher` in
//! `recovery_words.go`: PBKDF2 with SHA-256, then AES-256 in GCM) makes of
//! a password, a salt, a number of rounds, a nonce, a key and the address
//! bound in, and what it opens to. It was written by
//! `node/answer_key_lock_test.go` in the Go project, with the salt and the
//! nonce given, so that every byte is the same each time. The Rust lock
//! (`cvn_core::recovery::PasswordLock`) must give the same bytes and open
//! to the same.
//!
//! The tests at the end were worked out by hand from the Go code: a key
//! saved by the Rust code with the real lock opens again, and a file that
//! was edited does not.

use cvn_core::hash::{decode_hex, hex_lower};
use cvn_core::recovery::{
    KeyLock, PasswordLock, RecoveryError, SAVED_KEY_ROUNDS, SavedKey, signing_key_from,
};
use serde_json::Value;

fn answers() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../vectors/lock.json");
    let text = std::fs::read_to_string(path).expect("vectors/lock.json");
    let file: Value = serde_json::from_str(&text).expect("the answers are JSON");
    file["answers"].clone()
}

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value
        .get(name)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_else(|| panic!("the answers hold no list called {name}"))
}

fn bytes(entry: &Value, name: &str) -> Vec<u8> {
    let hex = entry[name]
        .as_str()
        .unwrap_or_else(|| panic!("no text called {name}"));
    decode_hex(hex).unwrap_or_else(|| panic!("{name} is no hex"))
}

fn text(entry: &Value, name: &str) -> String {
    String::from_utf8(bytes(entry, name)).unwrap_or_else(|_| panic!("{name} is no text"))
}

fn rounds(entry: &Value) -> i64 {
    entry["rounds"].as_i64().expect("a number of rounds")
}

// Go: `sealer.Seal(nil, nonce, key, []byte(address))` after
// `savedKeyCipher(password, salt, rounds)`.
#[test]
fn the_lock_gives_the_bytes_the_go_lock_gives() {
    let answers = answers();
    let seals = list(&answers, "seals");
    let mut differing = Vec::new();
    for seal in seals {
        let note = seal["note"].as_str().unwrap_or_default();
        let got = PasswordLock.seal(
            &bytes(seal, "password_hex"),
            &bytes(seal, "salt_hex"),
            rounds(seal),
            &bytes(seal, "nonce_hex"),
            &bytes(seal, "key_hex"),
            &text(seal, "address_hex"),
        );
        let go_error = seal["error"].as_str().unwrap_or_default();
        let want = go_error.is_empty().then(|| bytes(seal, "locked_hex"));
        if got != want {
            differing.push(format!(
                "{note}: Go {:?}, Rust {:?}",
                want.as_deref().map(hex_lower),
                got.as_deref().map(hex_lower)
            ));
        }
    }
    assert!(differing.is_empty(), "{}", differing.join("; "));
    assert_eq!(seals.len(), 31, "how many locks were compared");
}

// Go: `sealer.Open(nil, nonce, locked, []byte(record.Address))`. What it
// opens to is compared as it is, whatever its length: that a key is 32
// bytes is looked at afterwards (`openSavedKey`).
#[test]
fn the_lock_opens_to_what_the_go_lock_opens_to_and_refuses_what_it_refuses() {
    let answers = answers();
    let opens = list(&answers, "opens");
    let (mut differing, mut opened) = (Vec::new(), 0);
    for open in opens {
        let note = open["note"].as_str().unwrap_or_default();
        let got = PasswordLock.open(
            &bytes(open, "password_hex"),
            &bytes(open, "salt_hex"),
            rounds(open),
            &bytes(open, "nonce_hex"),
            &bytes(open, "locked_hex"),
            &text(open, "address_hex"),
        );
        let want = open["opens"]
            .as_bool()
            .expect("whether it opens")
            .then(|| bytes(open, "opened_hex"));
        opened += usize::from(want.is_some());
        if got != want {
            differing.push(format!(
                "{note}: Go {:?}, Rust {:?}",
                want.as_deref().map(hex_lower),
                got.as_deref().map(hex_lower)
            ));
        }
    }
    assert!(differing.is_empty(), "{}", differing.join("; "));
    assert_eq!(opens.len(), 51, "how many openings were compared");
    assert_eq!(opened, 32, "how many of them open");
}

// ---------------------------------------------------------------------------
// Worked out by hand
// ---------------------------------------------------------------------------

const KEY: &str = "fec49d3635d7a1fcf8d462aab3d0fd770d171fc3c320b030c8b7335baa3d37c5";
const PASSWORD: &str = "correct horse battery";
const SALT: [u8; 16] = [0x11; 16];
const NONCE: [u8; 12] = [0x22; 12];

// Go: `saveKeyWithPassword` and `openSavedKey`. A key saved with the real
// lock is 32 bytes and a check of 16 (96 hex digits), opens with its
// password to the key, and with any other password says "that is not the
// password". It is saved with the rounds of a wallet, 600,000.
#[test]
fn a_key_saved_with_the_real_lock_opens_again_with_its_password_and_no_other() {
    let saved = SavedKey::lock(
        KEY,
        PASSWORD,
        &SALT,
        &NONCE,
        SAVED_KEY_ROUNDS,
        &PasswordLock,
    )
    .expect("the key is saved");
    assert_eq!(saved.rounds, 600_000);
    assert_eq!(saved.locked_key.len(), 96);
    assert_eq!(saved.open(PASSWORD, &PasswordLock), Ok(KEY.to_string()));
    assert_eq!(
        saved.open("correct horse batterz", &PasswordLock),
        Err(RecoveryError::WrongPassword)
    );
    // Read back from the file it is written to, it is the same record.
    let read = SavedKey::read(saved.written().as_bytes()).expect("the file is read");
    assert_eq!(read, saved);
    assert_eq!(read.open(PASSWORD, &PasswordLock), Ok(KEY.to_string()));
    // And the password typed where a wallet asks for a key gives the key.
    let (private, _public) =
        signing_key_from(PASSWORD, Some(&read), &PasswordLock).expect("the password is taken");
    assert_eq!(private, KEY);
}

// Go: "The address is bound into the lock, so a file edited to show another
// address does not open." And the salt, the nonce and the rounds are each
// part of what opens it.
#[test]
fn a_saved_key_whose_file_was_edited_does_not_open() {
    let saved =
        SavedKey::lock(KEY, PASSWORD, &SALT, &NONCE, 2, &PasswordLock).expect("the key is saved");
    assert_eq!(saved.open(PASSWORD, &PasswordLock), Ok(KEY.to_string()));
    let edited = |change: &dyn Fn(&mut SavedKey)| {
        let mut other = saved.clone();
        change(&mut other);
        other.open(PASSWORD, &PasswordLock)
    };
    let wrong = Err(RecoveryError::WrongPassword);
    assert_eq!(
        edited(&|key| key.address = "CVN_abababababababababababababababababababababababab".into()),
        wrong
    );
    assert_eq!(edited(&|key| key.address.push(' ')), wrong);
    assert_eq!(edited(&|key| key.rounds = 3), wrong);
    assert_eq!(edited(&|key| key.salt = "12".repeat(16)), wrong);
    assert_eq!(edited(&|key| key.nonce = "23".repeat(12)), wrong);
    assert_eq!(
        edited(&|key| {
            let last = key.locked_key.pop();
            key.locked_key
                .push(if last == Some('0') { '1' } else { '0' });
        }),
        wrong
    );
    // What is not part of the lock may be edited: the sentence about the
    // file.
    assert_eq!(
        edited(&|key| key.about = "anything".to_string()),
        Ok(KEY.to_string())
    );
}
