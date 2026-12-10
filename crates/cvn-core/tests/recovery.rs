//! Recovery words and the saved key, held to the Go program's own answers.
//!
//! `vectors/recovery.json` was written by a tool in the Go repository
//! (`node/answer_key_recovery_test.go`). It holds what the Go program makes
//! of a private key written in hex, of recovery words, of what a person types
//! where a wallet asks for a key, of a key saved under a password, and of
//! files that someone wrote in its place. Here the same is asked of the Rust
//! code, and everything must agree, error texts included.
//!
//! The lock itself (PBKDF2 and AES-GCM) is not in the Rust code: it is handed
//! in as a `KeyLock`. These tests hand in a stand-in that is no real lock. It
//! joins the key with a mark of the password and the address, and gives the
//! key back only when both are the ones it was sealed with. What the Go
//! answers say of the lock itself (that a password opens it, or that a file
//! edited to show another address does not) is therefore not tested here.
//!
//! An entry whose text is not valid UTF-8 cannot be given to a Rust function
//! that takes `&str`. Such entries are counted and skipped, never hidden: each
//! test asserts how many it skipped.
//!
//! Where the Rust code answers differently, the test lists every such entry
//! with what Go gave and what Rust gave, and fails. Nothing is adjusted to
//! make a difference go away.

use std::cell::Cell;
use std::collections::HashSet;

use cvn_core::hash::{decode_hex, hex_lower, sha256, sha256_hex};
use cvn_core::recovery::{
    KeyLock, RecoveryError, SAVED_KEY_ABOUT, SAVED_KEY_METHOD, SavedKey, key_from_recovery_words,
    private_key_bytes, recovery_word_list, recovery_words_from_key, signing_key_from,
};
use cvn_core::signature::public_key_of;
use serde_json::Value;

fn answers() -> Value {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../vectors/recovery.json");
    let text = std::fs::read_to_string(path).expect("vectors/recovery.json");
    let file: Value = serde_json::from_str(&text).expect("the answers are JSON");
    file["answers"].clone()
}

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value
        .get(name)
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
}

fn field<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or("")
}

fn flag(value: &Value, name: &str) -> bool {
    value.get(name).and_then(Value::as_bool).unwrap_or(false)
}

fn whole(value: &Value, name: &str) -> i64 {
    value.get(name).and_then(Value::as_i64).unwrap_or(0)
}

/// The bytes of a text as the answers give them: as they are, or as hex.
fn bytes_of(value: &Value) -> Vec<u8> {
    match value.get("text_hex").and_then(Value::as_str) {
        Some(digits) => decode_hex(digits).expect("text_hex is hex"),
        None => field(value, "text").as_bytes().to_vec(),
    }
}

/// The text, or nothing if its bytes are not valid UTF-8.
fn text_of(value: &Value) -> Option<String> {
    String::from_utf8(bytes_of(value)).ok()
}

/// A text for a failure message: its bytes as hex when it holds anything but
/// plain printable characters.
fn shown(text: &str) -> String {
    if text
        .bytes()
        .all(|byte| (0x20..0x7f).contains(&byte) || byte == b'\n')
    {
        format!("{text:?}")
    } else {
        format!("hex {}", hex_lower(text.as_bytes()))
    }
}

/// What a result is in the answers' own form: what it gave, and the words it
/// was refused with.
fn said<T: ToString>(result: Result<T, RecoveryError>) -> (String, String) {
    match result {
        Ok(value) => (value.to_string(), String::new()),
        Err(error) => (String::new(), error.to_string()),
    }
}

/// Notes what differs, to be listed together at the end of a test.
struct Differences(Vec<String>);

impl Differences {
    fn new() -> Self {
        Differences(Vec::new())
    }

    fn check(&mut self, entry: &str, what: &str, go: &str, rust: &str) {
        if go != rust {
            self.0.push(format!(
                "{entry}\n      {what}\n        Go:   {}\n        Rust: {}",
                shown(go),
                shown(rust)
            ));
        }
    }

    fn finish(self, test: &str) {
        assert!(
            self.0.is_empty(),
            "{test}: Rust answers differently from Go in {} places:\n    {}",
            self.0.len(),
            self.0.join("\n    ")
        );
    }
}

fn entry_name(entry: &Value, text: &str) -> String {
    format!("[{}] {}", field(entry, "note"), shown(text))
}

// ---------------------------------------------------------------------------
// The stand-in locks
// ---------------------------------------------------------------------------

/// A stand-in that is no real lock. A locked key is the key and a mark of 16
/// bytes made from the password and the address (the same length as the real
/// lock's, so that the saved file has the same shape). It opens only for the
/// password and the address it was sealed with.
struct StandIn;

fn mark(password: &[u8], address: &str) -> Vec<u8> {
    let mut data = password.to_vec();
    data.push(0);
    data.extend_from_slice(address.as_bytes());
    sha256(&data)[..16].to_vec()
}

impl KeyLock for StandIn {
    fn seal(
        &self,
        password: &[u8],
        _salt: &[u8],
        _rounds: i64,
        _nonce: &[u8],
        key: &[u8],
        address: &str,
    ) -> Option<Vec<u8>> {
        let mut locked = key.to_vec();
        locked.extend_from_slice(&mark(password, address));
        Some(locked)
    }

    fn open(
        &self,
        password: &[u8],
        _salt: &[u8],
        _rounds: i64,
        _nonce: &[u8],
        locked: &[u8],
        address: &str,
    ) -> Option<Vec<u8>> {
        if locked.len() != 48 {
            return None;
        }
        let (key, tag) = locked.split_at(32);
        (tag == mark(password, address)).then(|| key.to_vec())
    }
}

/// A stand-in that opens nothing and counts how often it was asked.
struct Recording {
    asked: Cell<usize>,
}

impl KeyLock for Recording {
    fn seal(
        &self,
        _password: &[u8],
        _salt: &[u8],
        _rounds: i64,
        _nonce: &[u8],
        _key: &[u8],
        _address: &str,
    ) -> Option<Vec<u8>> {
        None
    }

    fn open(
        &self,
        _password: &[u8],
        _salt: &[u8],
        _rounds: i64,
        _nonce: &[u8],
        _locked: &[u8],
        _address: &str,
    ) -> Option<Vec<u8>> {
        self.asked.set(self.asked.get() + 1);
        None
    }
}

/// The salt and the nonce the tests lock with. The Go tool's were random.
const SALT: [u8; 16] = [0x11; 16];
const NONCE: [u8; 12] = [0x22; 12];

// ---------------------------------------------------------------------------
// keys
// ---------------------------------------------------------------------------

#[test]
fn a_key_is_read_into_bytes_and_written_as_words_as_go_does() {
    let answers = answers();
    let (mut compared, mut skipped) = (0, 0);
    let mut differences = Differences::new();
    for entry in list(&answers, "keys") {
        let Some(text) = text_of(entry) else {
            skipped += 1;
            continue;
        };
        compared += 1;
        let name = entry_name(entry, &text);
        let (bytes, bytes_error) = said(private_key_bytes(&text).map(|key| hex_lower(&key[..])));
        differences.check(&name, "private_key_bytes", field(entry, "bytes"), &bytes);
        differences.check(
            &name,
            "private_key_bytes, error",
            field(entry, "bytes_error"),
            &bytes_error,
        );
        let (words, words_error) = said(recovery_words_from_key(&text));
        differences.check(
            &name,
            "recovery_words_from_key",
            field(entry, "words"),
            &words,
        );
        differences.check(
            &name,
            "recovery_words_from_key, error",
            field(entry, "words_error"),
            &words_error,
        );
    }
    assert_eq!((compared, skipped), (90, 2));
    differences.finish("keys");
}

/// What Go's `publicKeyFromPrivateKey` does is read the key as
/// `private_key_bytes` does, and then ask the curve. The Rust code does the
/// same two steps inside `SavedKey::lock` and `signing_key_from`.
fn public_through_bytes(text: &str) -> Result<String, RecoveryError> {
    let key = private_key_bytes(text)?;
    cvn_core::recovery::public_key_as_go(&key)
}

#[test]
fn the_public_key_of_a_private_key_is_as_go_gives_it() {
    let answers = answers();
    let mut compared = 0;
    let mut differences = Differences::new();
    for entry in list(&answers, "keys") {
        let Some(text) = text_of(entry) else {
            continue;
        };
        compared += 1;
        let name = entry_name(entry, &text);
        let (public, error) = said(public_through_bytes(&text));
        differences.check(&name, "public key", field(entry, "public"), &public);
        differences.check(
            &name,
            "public key, error",
            field(entry, "public_error"),
            &error,
        );
    }
    assert_eq!(compared, 90);
    differences.finish("public keys");
}

/// `public_key_of` itself takes a key of 64 hex digits and nothing else: it
/// does not trim, and it does not fill a short key up. Go's function does
/// both. For a key written in full, the two must agree.
#[test]
fn public_key_of_agrees_with_go_for_a_key_written_in_full() {
    let answers = answers();
    let mut compared = 0;
    let mut differences = Differences::new();
    for entry in list(&answers, "keys") {
        let Some(text) = text_of(entry) else {
            continue;
        };
        if text.len() != 64 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            continue;
        }
        compared += 1;
        let name = entry_name(entry, &text);
        let rust = public_key_of(&text).unwrap_or_default();
        differences.check(&name, "public_key_of", field(entry, "public"), &rust);
    }
    assert_eq!(compared, 43);
    // `public_key_of` is the signing side's: it refuses a key at or above
    // the order of the curve, as the Go program does when it signs. Go's
    // `publicKeyFromPrivateKey` takes such a key modulo the order, which
    // is `recovery::public_key_as_go` here. So the two differ for exactly
    // the three such keys in the answers, and Rust refuses each.
    assert_eq!(differences.0.len(), 3, "{:#?}", differences.0);
    assert!(
        differences
            .0
            .iter()
            .all(|difference| difference.contains("Rust: \"\"")),
        "{:#?}",
        differences.0
    );
}

/// The same call on every other text. Go's `publicKeyFromPrivateKey` trims
/// blank space and gives an odd number of digits a nought in front; the Rust
/// `public_key_of` does neither, so on such a text it refuses where Go
/// answers. The Rust code keeps the two steps apart (`private_key_bytes`
/// first), so nothing in it needs the combined call. The number of texts on
/// which the straight call differs is pinned here so that a change in either
/// direction is seen.
#[test]
fn public_key_of_called_straight_on_a_text_that_is_not_a_whole_key() {
    let answers = answers();
    let (mut compared, mut differing) = (0, 0);
    for entry in list(&answers, "keys") {
        let Some(text) = text_of(entry) else {
            continue;
        };
        if text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            continue;
        }
        compared += 1;
        let rust = public_key_of(&text).unwrap_or_default();
        if rust != field(entry, "public") {
            differing += 1;
        }
    }
    assert_eq!((compared, differing), (47, 18));
}

// ---------------------------------------------------------------------------
// words
// ---------------------------------------------------------------------------

#[test]
fn recovery_words_are_read_back_into_a_key_as_go_does() {
    let answers = answers();
    let (mut compared, mut skipped, mut taken) = (0, 0, 0);
    let mut differences = Differences::new();
    for entry in list(&answers, "words") {
        let Some(text) = text_of(entry) else {
            skipped += 1;
            continue;
        };
        compared += 1;
        let name = entry_name(entry, &text);
        let (key, error) = said(key_from_recovery_words(&text));
        if !key.is_empty() {
            taken += 1;
        }
        differences.check(&name, "key_from_recovery_words", field(entry, "key"), &key);
        differences.check(
            &name,
            "key_from_recovery_words, error",
            field(entry, "error"),
            &error,
        );
    }
    assert_eq!((compared, skipped, taken), (2360, 2, 120));
    // One known difference: a word with a code in it that stands for no
    // character (U+0378 here). Go's `%q` writes such a code as an escape,
    // by its own table of which codes are characters. The Rust code has no
    // such table and shows the code as it is (see `quoted` in `amount.rs`
    // and "What may differ" in `PARITY.md`). Every other kind of character
    // that cannot be printed is written as Go writes it.
    assert_eq!(differences.0.len(), 1, "{:#?}", differences.0);
    assert!(differences.0[0].contains("cdb8"), "{}", differences.0[0]);
}

// ---------------------------------------------------------------------------
// what is typed
// ---------------------------------------------------------------------------

fn typed_answer(entry: &Value) -> Result<(String, String), String> {
    let error = field(entry, "error");
    if error.is_empty() {
        Ok((
            field(entry, "private").to_string(),
            field(entry, "public").to_string(),
        ))
    } else {
        Err(error.to_string())
    }
}

fn typed_difference(
    differences: &mut Differences,
    name: &str,
    entry: &Value,
    rust: Result<(String, String), RecoveryError>,
) {
    let rust = rust.map_err(|error| error.to_string());
    match (typed_answer(entry), rust) {
        (Ok((go_private, go_public)), Ok((private, public))) => {
            differences.check(name, "private key", &go_private, &private);
            differences.check(name, "public key", &go_public, &public);
        }
        (Err(go), Err(rust)) => differences.check(name, "error", &go, &rust),
        (Ok((go_private, _)), Err(rust)) => {
            differences.check(
                name,
                "taken or refused",
                &format!("taken as {go_private}"),
                &format!("refused: {rust}"),
            );
        }
        (Err(go), Ok((private, _))) => {
            differences.check(
                name,
                "taken or refused",
                &format!("refused: {go}"),
                &format!("taken as {private}"),
            );
        }
    }
}

#[test]
fn what_a_person_types_is_taken_or_refused_as_go_does_with_no_key_saved() {
    let answers = answers();
    let (mut compared, mut skipped, mut taken) = (0, 0, 0);
    let mut differences = Differences::new();
    for entry in list(&answers, "typed") {
        let Some(text) = text_of(entry) else {
            skipped += 1;
            continue;
        };
        compared += 1;
        if field(entry, "error").is_empty() {
            taken += 1;
        }
        let name = entry_name(entry, &text);
        typed_difference(
            &mut differences,
            &name,
            entry,
            signing_key_from(&text, None, &StandIn),
        );
    }
    assert_eq!((compared, skipped, taken), (50, 1, 22));
    differences.finish("typed, no key saved");
}

// ---------------------------------------------------------------------------
// a saved key
// ---------------------------------------------------------------------------

#[test]
fn a_key_is_saved_and_typed_against_as_go_does() {
    let answers = answers();
    let (mut cases, mut skipped_cases, mut attempts, mut skipped_attempts) = (0, 0, 0, 0);
    let mut differences = Differences::new();
    for case in list(&answers, "saved") {
        let Some(password) = text_of(&case["password"]) else {
            skipped_cases += 1;
            continue;
        };
        cases += 1;
        let key = field(case, "key");
        let case_name = format!("[{}]", field(case, "note"));
        let saved = match SavedKey::lock(key, &password, &SALT, &NONCE, 1, &StandIn) {
            Ok(saved) => saved,
            Err(error) => panic!("{case_name}: the key was not locked: {error}"),
        };
        differences.check(
            &case_name,
            "address",
            field(case, "address"),
            &saved.address,
        );
        differences.check(&case_name, "method", field(case, "method"), &saved.method);
        differences.check(
            &case_name,
            "rounds",
            &whole(case, "rounds").to_string(),
            &saved.rounds.to_string(),
        );
        differences.check(
            &case_name,
            "salt, in hex digits",
            &whole(case, "salt_hex_length").to_string(),
            &saved.salt.len().to_string(),
        );
        differences.check(
            &case_name,
            "nonce, in hex digits",
            &whole(case, "nonce_hex_length").to_string(),
            &saved.nonce.len().to_string(),
        );
        differences.check(
            &case_name,
            "locked key, in hex digits",
            &whole(case, "locked_key_hex_length").to_string(),
            &saved.locked_key.len().to_string(),
        );
        differences.check(&case_name, "about", field(case, "about"), &saved.about);
        let written = saved.written();
        let shape = written
            .replacen(&saved.salt, "SALT", 1)
            .replacen(&saved.nonce, "NONCE", 1)
            .replacen(&saved.locked_key, "LOCKED", 1);
        differences.check(&case_name, "the file's shape", field(case, "shape"), &shape);
        let read = SavedKey::read(written.as_bytes());
        differences.check(
            &case_name,
            "the file read back is found",
            &flag(case, "found").to_string(),
            &read.is_some().to_string(),
        );
        differences.check(
            &case_name,
            "the file read back is what was written",
            "the same record",
            if read.as_ref() == Some(&saved) {
                "the same record"
            } else {
                "another record"
            },
        );
        for attempt in list(case, "attempts") {
            let Some(typed) = text_of(attempt) else {
                skipped_attempts += 1;
                continue;
            };
            attempts += 1;
            let name = format!("{case_name} {}", entry_name(attempt, &typed));
            typed_difference(
                &mut differences,
                &name,
                attempt,
                signing_key_from(&typed, Some(&saved), &StandIn),
            );
        }
    }
    assert_eq!(
        (cases, skipped_cases, attempts, skipped_attempts),
        (18, 0, 666, 18)
    );
    differences.finish("a saved key");
}

#[test]
fn saving_a_key_is_taken_or_refused_as_go_does() {
    let answers = answers();
    let (mut compared, mut skipped, mut saved_count) = (0, 0, 0);
    let mut differences = Differences::new();
    for entry in list(&answers, "saves") {
        let Some(password) = text_of(&entry["password"]) else {
            skipped += 1;
            continue;
        };
        compared += 1;
        let name = format!(
            "[{}] key {} password {}",
            field(entry, "note"),
            shown(field(entry, "key")),
            shown(&password)
        );
        let result = SavedKey::lock(field(entry, "key"), &password, &SALT, &NONCE, 1, &StandIn);
        let wrote = result.is_ok();
        if wrote {
            saved_count += 1;
        }
        let (address, error) = said(result.map(|saved| saved.address));
        differences.check(&name, "address", field(entry, "address"), &address);
        differences.check(&name, "error", field(entry, "error"), &error);
        differences.check(
            &name,
            "a file is written",
            &flag(entry, "wrote").to_string(),
            &wrote.to_string(),
        );
    }
    assert_eq!((compared, skipped, saved_count), (35, 1, 18));
    differences.finish("saving");
}

#[test]
fn the_saved_file_is_written_byte_for_byte_as_go_writes_it() {
    let answers = answers();
    let mut compared = 0;
    let mut differences = Differences::new();
    for entry in list(&answers, "marshals") {
        compared += 1;
        let record = SavedKey {
            about: field(entry, "about").to_string(),
            address: field(entry, "address").to_string(),
            method: field(entry, "method").to_string(),
            rounds: whole(entry, "rounds"),
            salt: field(entry, "salt").to_string(),
            nonce: field(entry, "nonce").to_string(),
            locked_key: field(entry, "locked_key").to_string(),
        };
        let name = format!("[{}]", field(entry, "note"));
        differences.check(
            &name,
            "the file's bytes, as hex",
            field(entry, "written_hex"),
            &hex_lower(record.written().as_bytes()),
        );
    }
    // The saved key the program writes carries the text it says of itself.
    assert!(
        list(&answers, "saved")
            .iter()
            .all(|case| field(case, "about") == SAVED_KEY_ABOUT
                && field(case, "method") == SAVED_KEY_METHOD)
    );
    assert_eq!(compared, 31);
    differences.finish("the file as written");
}

// ---------------------------------------------------------------------------
// a saved file that someone wrote
// ---------------------------------------------------------------------------

#[test]
fn a_saved_file_someone_wrote_is_read_and_refused_as_go_does() {
    let answers = answers();
    let (mut compared, mut found, mut reached, mut typed_compared, mut typed_skipped) =
        (0, 0, 0, 0, 0);
    let mut differences = Differences::new();
    for entry in list(&answers, "files") {
        compared += 1;
        let content = bytes_of(entry);
        let name = format!(
            "[{}] {}",
            field(entry, "note"),
            if content.len() > 100 {
                format!("{}...", shown(&String::from_utf8_lossy(&content[..100])))
            } else {
                shown(&String::from_utf8_lossy(&content))
            }
        );
        assert!(
            !flag(entry, "opened"),
            "{name}: Go opened a file that no stand-in lock can"
        );
        let read = if flag(entry, "no_file") {
            None
        } else {
            SavedKey::read(&content)
        };
        differences.check(
            &name,
            "the file is found",
            &flag(entry, "found").to_string(),
            &read.is_some().to_string(),
        );
        let lock = Recording {
            asked: Cell::new(0),
        };
        let error = match &read {
            Some(record) => {
                found += 1;
                differences.check(&name, "address", field(entry, "address"), &record.address);
                differences.check(&name, "method", field(entry, "method"), &record.method);
                differences.check(
                    &name,
                    "rounds",
                    &whole(entry, "rounds").to_string(),
                    &record.rounds.to_string(),
                );
                differences.check(&name, "salt", field(entry, "salt"), &record.salt);
                differences.check(&name, "nonce", field(entry, "nonce"), &record.nonce);
                differences.check(
                    &name,
                    "locked key",
                    field(entry, "locked_key"),
                    &record.locked_key,
                );
                record
                    .open("some password", &lock)
                    .err()
                    .map_or(String::new(), |error| error.to_string())
            }
            None => RecoveryError::NoSavedKey.to_string(),
        };
        differences.check(&name, "what opening says", field(entry, "error"), &error);
        if flag(entry, "reached_lock") {
            reached += 1;
        }
        differences.check(
            &name,
            "the lock was tried",
            &flag(entry, "reached_lock").to_string(),
            &(lock.asked.get() > 0).to_string(),
        );
        if flag(entry, "typed_skipped") {
            typed_skipped += 1;
            continue;
        }
        typed_compared += 1;
        let typed = signing_key_from(
            "some password",
            read.as_ref(),
            &Recording {
                asked: Cell::new(0),
            },
        );
        typed_difference(&mut differences, &name, &json_typed(entry), typed);
    }
    assert_eq!(
        (compared, found, reached, typed_compared, typed_skipped),
        (129, 82, 44, 127, 2)
    );
    differences.finish("files someone wrote");
}

/// The Go answer to what is typed with a file in place, in the form the
/// typed answers have.
fn json_typed(entry: &Value) -> Value {
    serde_json::json!({
        "private": field(entry, "typed_private"),
        "public": field(entry, "typed_public"),
        "error": field(entry, "typed_error"),
    })
}

// ---------------------------------------------------------------------------
// the word list
// ---------------------------------------------------------------------------

/// Go: TestTheRecoveryWordListIsTheStandardOne. The list is Bitcoin's,
/// unchanged and in order. A word stands for its place in the list, so one
/// word out of place would turn every set of recovery words written down
/// before it into a different key.
#[test]
fn the_recovery_word_list_is_the_standard_one() {
    let words = recovery_word_list();
    assert_eq!(words.len(), 2048, "the list holds {} words", words.len());
    let text = format!("{}\n", words.join("\n"));
    assert_eq!(
        sha256_hex(text.as_bytes()),
        "2f5eed53a4727b4bf8880d8f3f199efc90e58503646d9ff8eff3a2ed3b24dbda"
    );
    let distinct: HashSet<&str> = words.iter().copied().collect();
    assert_eq!(distinct.len(), 2048, "a word appears twice in the list");
}

// ---------------------------------------------------------------------------
// By hand: what an outside reviewer found no test held
// ---------------------------------------------------------------------------

mod by_hand {
    use cvn_core::hash::hex_lower;
    use cvn_core::recovery::{
        KeyLock, RecoveryError, SAVED_KEY_METHOD, SavedKey, signing_key_from,
    };

    const KEY_ONE: &str = "0000000000000000000000000000000000000000000000000000000000000001";
    const PUBLIC_OF_ONE: &str = "6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c2964fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5";

    /// A lock that is no lock, but that minds everything it is handed: what
    /// it locked opens only with the same password, salt, rounds, nonce and
    /// address.
    struct Minding;

    fn mark(password: &str, salt: &[u8], rounds: i64, nonce: &[u8], address: &str) -> Vec<u8> {
        format!(
            "{password}|{}|{rounds}|{}|{address}|",
            hex_lower(salt),
            hex_lower(nonce)
        )
        .into_bytes()
    }

    impl KeyLock for Minding {
        fn seal(
            &self,
            password: &[u8],
            salt: &[u8],
            rounds: i64,
            nonce: &[u8],
            key: &[u8],
            address: &str,
        ) -> Option<Vec<u8>> {
            let mut locked = mark(
                &String::from_utf8_lossy(password),
                salt,
                rounds,
                nonce,
                address,
            );
            locked.extend_from_slice(key);
            Some(locked)
        }

        fn open(
            &self,
            password: &[u8],
            salt: &[u8],
            rounds: i64,
            nonce: &[u8],
            locked: &[u8],
            address: &str,
        ) -> Option<Vec<u8>> {
            locked
                .strip_prefix(
                    mark(
                        &String::from_utf8_lossy(password),
                        salt,
                        rounds,
                        nonce,
                        address,
                    )
                    .as_slice(),
                )
                .map(<[u8]>::to_vec)
        }
    }

    // Go: `savedKeyCipher(password, salt, record.Rounds)` and
    // `sealer.Open(nil, nonce, locked, []byte(record.Address))` in
    // `openSavedKey`; `sealer.Seal(nil, nonce, key, []byte(address))` and
    // `savedKeyCipher(password, salt, savedKeyRounds)` in
    // `saveKeyWithPassword`: the lock is handed the file's own salt, nonce,
    // rounds and address, each in its place.
    #[test]
    fn the_lock_is_handed_the_salt_the_nonce_the_rounds_and_the_address_of_the_file() {
        let saved = SavedKey::lock(KEY_ONE, "password-1", &[1u8; 16], &[2u8; 12], 7, &Minding)
            .expect("a saved key");
        assert_eq!(saved.salt, "01".repeat(16));
        assert_eq!(saved.nonce, "02".repeat(12));
        assert_eq!(saved.rounds, 7);
        assert_eq!(saved.method, SAVED_KEY_METHOD);
        assert_eq!(saved.open("password-1", &Minding), Ok(KEY_ONE.to_string()));
        let changed = [
            SavedKey {
                salt: "03".repeat(16),
                ..saved.clone()
            },
            SavedKey {
                nonce: "03".repeat(12),
                ..saved.clone()
            },
            SavedKey {
                rounds: 8,
                ..saved.clone()
            },
            SavedKey {
                address: format!("{}x", saved.address),
                ..saved.clone()
            },
        ];
        for file in changed {
            assert_eq!(
                file.open("password-1", &Minding),
                Err(RecoveryError::WrongPassword),
                "{file:?}"
            );
        }
        assert_eq!(
            saved.open("password-2", &Minding),
            Err(RecoveryError::WrongPassword)
        );
    }

    /// A lock that opens to so many bytes, whatever it is handed.
    struct OpensTo(usize);

    impl KeyLock for OpensTo {
        fn seal(&self, _: &[u8], _: &[u8], _: i64, _: &[u8], _: &[u8], _: &str) -> Option<Vec<u8>> {
            None
        }

        fn open(&self, _: &[u8], _: &[u8], _: i64, _: &[u8], _: &[u8], _: &str) -> Option<Vec<u8>> {
            Some(vec![7u8; self.0])
        }
    }

    fn a_file() -> SavedKey {
        SavedKey {
            method: SAVED_KEY_METHOD.to_string(),
            rounds: 1,
            salt: "00".to_string(),
            nonce: "00".repeat(12),
            locked_key: "00".to_string(),
            ..SavedKey::default()
        }
    }

    // Go: `if err != nil || len(key) != 32` in `openSavedKey`.
    #[test]
    fn what_a_lock_opens_to_is_a_key_only_if_it_is_32_bytes() {
        for bytes in [0, 1, 31, 33, 64] {
            assert_eq!(
                a_file().open("some password", &OpensTo(bytes)),
                Err(RecoveryError::WrongPassword),
                "{bytes} bytes"
            );
        }
        assert_eq!(
            a_file().open("some password", &OpensTo(32)),
            Ok("07".repeat(32))
        );
        // And a lock that cannot be made refuses the saving.
        assert_eq!(
            SavedKey::lock(KEY_ONE, "password-1", &[0; 16], &[0; 12], 1, &OpensTo(32)),
            Err(RecoveryError::LockFailed)
        );
    }

    // Go: `privateKeyHex, err = openSavedKey(typed)` and then `if err != nil
    // && looksLikeWholeKey(typed) { privateKeyHex, err = typed, nil }` in
    // `signingKeyFrom`: whatever the refusal was, a text long enough to be a
    // whole key is taken as one, and a shorter text gets the refusal.
    #[test]
    fn with_a_saved_key_that_cannot_be_opened_a_text_long_enough_is_taken_as_a_key() {
        let not_openable = SavedKey {
            method: "x".to_string(),
            ..a_file()
        };
        let damaged = SavedKey {
            nonce: "zz".to_string(),
            ..a_file()
        };
        let short = "1".repeat(55);
        for (file, refusal) in [
            (not_openable, RecoveryError::NotOpenable),
            (damaged, RecoveryError::Damaged),
        ] {
            assert_eq!(
                signing_key_from(KEY_ONE, Some(&file), &Minding),
                Ok((KEY_ONE.to_string(), PUBLIC_OF_ONE.to_string())),
                "{refusal}"
            );
            assert_eq!(
                signing_key_from(&short, Some(&file), &Minding),
                Err(refusal.clone())
            );
            assert_eq!(
                signing_key_from("password-1", Some(&file), &Minding),
                Err(refusal)
            );
        }
    }

    // Go: `%q` in the refusal of a word, which is `strconv.Quote`: a
    // character `strconv.IsPrint` does not pass is written as an escape,
    // with four hex digits below U+10000 and eight from there on. The kinds
    // are Unicode's: spaces and separators other than the plain space,
    // characters that only steer the layout, and private use. Both ends of
    // every run of them are tried here, so that a list cut short is seen.
    #[test]
    fn a_character_that_cannot_be_printed_is_written_as_an_escape_in_a_refusal() {
        let refusal = |word: String| RecoveryError::NotAWord { place: 1, word }.to_string();
        let runs: [(u32, u32); 30] = [
            (0xa0, 0xa0),
            (0xad, 0xad),
            (0x600, 0x605),
            (0x61c, 0x61c),
            (0x6dd, 0x6dd),
            (0x70f, 0x70f),
            (0x890, 0x891),
            (0x8e2, 0x8e2),
            (0x1680, 0x1680),
            (0x180e, 0x180e),
            (0x2000, 0x200f),
            (0x2028, 0x202f),
            (0x205f, 0x2064),
            (0x2066, 0x206f),
            (0x3000, 0x3000),
            (0xe000, 0xf8ff),
            (0xfeff, 0xfeff),
            (0xfff9, 0xfffb),
            (0x110bd, 0x110bd),
            (0x110cd, 0x110cd),
            (0x13430, 0x1343f),
            (0x1bca0, 0x1bca3),
            (0x1d173, 0x1d17a),
            (0xe0001, 0xe0001),
            (0xe0020, 0xe007f),
            (0xf0000, 0xffffd),
            (0x100000, 0x10fffd),
            (0x80, 0x9f),
            (0x7f, 0x7f),
            (0x1, 0x6),
        ];
        for (first, last) in runs {
            for code in [first, last, first + (last - first) / 2] {
                let c = char::from_u32(code).expect("a character");
                let escape = if code < 0x80 {
                    format!("\\x{code:02x}")
                } else if code < 0x10000 {
                    format!("\\u{code:04x}")
                } else {
                    format!("\\U{code:08x}")
                };
                assert_eq!(
                    refusal(format!("a{c}b")),
                    format!(
                        "word 1 (\"a{escape}b\") is not one of the recovery words. Check its spelling"
                    ),
                    "U+{code:04X}"
                );
            }
        }
        // And what can be printed is shown as it is: a letter with an
        // accent, a mark that joins the letter before it, a picture, the
        // plain space.
        for code in [0x61, 0xe9, 0x301, 0x1f600, 0x20, 0x202f + 1, 0x2065 - 1] {
            let c = char::from_u32(code).expect("a character");
            if code == 0x2064 {
                continue;
            }
            assert_eq!(
                refusal(format!("a{c}b")),
                format!("word 1 (\"a{c}b\") is not one of the recovery words. Check its spelling"),
                "U+{code:04X}"
            );
        }
    }

    // Go: `looksLikeHex` (`recovery_words.go:248`) begins `if text == "" {
    // return false }`, and then takes the digits and the letters a to f in
    // either case, and nothing else. `signingKeyFrom` never asks it about
    // no text at all, so the recorded answers do not show the first line.
    #[test]
    fn no_text_at_all_does_not_look_like_hex() {
        use cvn_core::recovery::{looks_like_hex, looks_like_whole_key};
        assert!(!looks_like_hex(""));
        assert!(!looks_like_whole_key(""));
        assert!(looks_like_hex("0"));
        assert!(looks_like_hex("09afAF"));
        for other in ["g", "G", " ", "0x1f", "1f ", "/", ":", "@", "`", "\u{ff11}"] {
            assert!(!looks_like_hex(other), "{other:?}");
        }
        // 55 digits are too few for a whole key, 56 to 64 are one, 65 are
        // too many (Go: `looksLikeWholeKey`, with `wholeKeyAtLeast = 56`).
        assert!(!looks_like_whole_key(&"a".repeat(55)));
        assert!(looks_like_whole_key(&"a".repeat(56)));
        assert!(looks_like_whole_key(&"A".repeat(64)));
        assert!(!looks_like_whole_key(&"a".repeat(65)));
    }
}

/// The bytes of a private key are held in what wipes them when it is let
/// go of, so that they do not lie on in memory the program has given back
/// (round-2 review, part 4 F-02).
#[test]
fn the_bytes_of_a_key_are_held_in_what_wipes_them_when_let_go_of() {
    let key: zeroize::Zeroizing<[u8; 32]> = private_key_bytes("01").expect("a key");
    assert_eq!(key[31], 1);
    assert!(key[..31].iter().all(|byte| *byte == 0));
}
