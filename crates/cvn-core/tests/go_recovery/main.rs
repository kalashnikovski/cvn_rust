//! The Go program's tests of recovery words and the saved key, translated
//! (`recovery_words_test.go`).
//!
//! Each test names the Go test it was made from. The lock on a saved key
//! (PBKDF2 and AES-GCM) is not in the Rust code, which hands it in as a
//! `KeyLock`. Where a Go test saves a key and opens it again, the Rust test
//! does the same with a stand-in lock that is no real lock: it joins the key
//! with a mark of the password and the address, and gives the key back only
//! when both are the ones it was sealed with. Everything round the lock is
//! the real code. What the lock itself does is not tested here.
//!
//! | Go test | Rust test | What could not be carried over |
//! |---|---|---|
//! | `TestTheRecoveryWordListIsTheStandardOne` | `the_recovery_word_list_is_the_standard_one` | nothing |
//! | `TestRecoveryWordsMatchThePublishedValues` | `recovery_words_match_the_published_values` | nothing (the Go test walks a map, here an array) |
//! | `TestRecoveryWordsAndTheKeyAreTheSameThing` | `recovery_words_and_the_key_are_the_same_thing` | the keys are made from a count, not at random |
//! | `TestWrongRecoveryWordsAreNoticed` | `wrong_recovery_words_are_noticed` | the keys are made from a count, not at random |
//! | `TestAKeySavedWithAPassword` | `a_key_saved_with_a_password` | needs the real lock: that the saved file holds the key nowhere in the clear (the stand-in keeps the key beside a mark, so only the password is looked for), and that AES-GCM refuses a file edited to show another address (the stand-in's mark is bound to the address, which shows that the Rust code hands the file's own address to the lock, nothing more). Not carried over: that a refused password writes no file (the Rust code writes none, it only gives the record) |
//! | `TestWithNoSavedKeyAPasswordIsNotAKey` | `with_no_saved_key_a_password_is_not_a_key` | nothing |
//! | `TestAKeyThatBeginsWithZerosIsStillAKey` | `a_key_that_begins_with_zeros_is_still_a_key` | the saved key is made with the stand-in lock |
//! | `TestANewKeyIsAlwaysWrittenAtFullLength` | left out | needs `GenerateKeyPair`, the making of a new random key, which is not in the Rust code. The test helper `common::generate_key_pair` only hashes a count and would test nothing of it |
//! | `TestAPasswordThatLooksLikeAKeyIsStillThePassword` | `a_password_that_looks_like_a_key_is_still_the_password` | the saved key is made with the stand-in lock |
//!
//! The Go tests make keys at random. Here keys are made from a count
//! (`common::generate_key_pair`), so a test that fails fails the same way
//! again; the limits of the Go tests are kept.

#[path = "../common/mod.rs"]
mod common;

use std::collections::HashSet;

use common::generate_key_pair;
use cvn_core::hash::{sha256, sha256_hex};
use cvn_core::recovery::{
    KeyLock, RecoveryError, SavedKey, WHOLE_KEY_AT_LEAST, key_from_recovery_words, looks_like_hex,
    recovery_word_list, recovery_words_from_key, signing_key_from,
};
use cvn_core::signature::public_key_of;

// ---------------------------------------------------------------------------
// The stand-in lock
// ---------------------------------------------------------------------------

/// A stand-in that is no real lock (see the top of this file).
struct StandIn;

fn mark(password: &str, address: &str) -> Vec<u8> {
    let mut data = password.as_bytes().to_vec();
    data.push(0);
    data.extend_from_slice(address.as_bytes());
    sha256(&data)[..16].to_vec()
}

impl KeyLock for StandIn {
    fn seal(
        &self,
        password: &str,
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
        password: &str,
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

/// Go: `useTemporarySavedKey` makes the rounds 1000. The salt and the nonce
/// are dice in Go; here they are fixed.
const ROUNDS: i64 = 1000;

/// Go: `saveKeyWithPassword`.
fn save_key_with_password(
    private_key_hex: &str,
    password: &str,
) -> Result<SavedKey, RecoveryError> {
    SavedKey::lock(
        private_key_hex,
        password,
        &[0x11; 16],
        &[0x22; 12],
        ROUNDS,
        &StandIn,
    )
}

/// Go: `signingKeyFrom`, given the file of a saved key as it was written
/// (nothing for no saved key).
fn signing_key(typed: &str, file: Option<&SavedKey>) -> Result<(String, String), RecoveryError> {
    signing_key_from(typed, file, &StandIn)
}

// ---------------------------------------------------------------------------
// The tests
// ---------------------------------------------------------------------------

/// Go: TestTheRecoveryWordListIsTheStandardOne
///
/// The word list is Bitcoin's, unchanged and in order. A word stands for its
/// place in the list, so one word out of place would turn every set of
/// recovery words written down before it into a different key.
#[test]
fn the_recovery_word_list_is_the_standard_one() {
    let list = recovery_word_list();
    assert_eq!(
        list.len(),
        2048,
        "the list holds {} words, want 2048",
        list.len()
    );
    let sum = sha256_hex(format!("{}\n", list.join("\n")).as_bytes());
    let want = "2f5eed53a4727b4bf8880d8f3f199efc90e58503646d9ff8eff3a2ed3b24dbda";
    assert_eq!(sum, want, "the word list's SHA-256 is {sum}, want {want}");
    // Go: recoveryWordNumber holds one number for each word.
    let numbers: HashSet<&str> = list.iter().copied().collect();
    assert_eq!(numbers.len(), 2048, "a word appears twice in the list");
}

/// Go: TestRecoveryWordsMatchThePublishedValues
///
/// The published BIP39 test values: these keys must give exactly these words.
#[test]
fn recovery_words_match_the_published_values() {
    let cases = [
        (
            "0000000000000000000000000000000000000000000000000000000000000000",
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art",
        ),
        (
            "7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f7f",
            "legal winner thank year wave sausage worth useful legal winner thank year wave sausage worth useful legal winner thank year wave sausage worth title",
        ),
        (
            "8080808080808080808080808080808080808080808080808080808080808080",
            "letter advice cage absurd amount doctor acoustic avoid letter advice cage absurd amount doctor acoustic avoid letter advice cage absurd amount doctor acoustic bless",
        ),
        (
            "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
            "zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo zoo vote",
        ),
        (
            "68a79eaca2324873eacc50cb9c6eca8cc68ea5d936f98787c60c7ebc74e6ce7c",
            "hamster diagram private dutch cause delay private meat slide toddler razor book happy fancy gospel tennis maple dilemma loan word shrug inflict delay length",
        ),
    ];
    for (key, want) in cases {
        let got = recovery_words_from_key(key);
        assert_eq!(
            got.as_deref(),
            Ok(want),
            "a published key gave {got:?}, want {want:?}"
        );
        let back = key_from_recovery_words(want);
        assert_eq!(
            back.as_deref(),
            Ok(key),
            "the published words gave back another key ({back:?})"
        );
    }
}

/// Go: TestRecoveryWordsAndTheKeyAreTheSameThing
#[test]
fn recovery_words_and_the_key_are_the_same_thing() {
    for _ in 0..50 {
        let key = generate_key_pair();
        let words = recovery_words_from_key(&key.private_key)
            .unwrap_or_else(|error| panic!("a new key has no 24 words: {error}"));
        assert_eq!(
            words.split_whitespace().count(),
            24,
            "a new key has no 24 words"
        );
        // Typed back carelessly: capitals, extra spaces, a line break.
        let typed = format!("  {} ", words.replacen(' ', "  \n ", 5).to_uppercase());
        let (got_private, got_public) = signing_key(&typed, None).unwrap_or_else(|error| {
            panic!("the words were not accepted where a wallet asks for the key: {error}")
        });
        let (want_private, _) = signing_key(&key.private_key, None)
            .unwrap_or_else(|error| panic!("the key was refused: {error}"));
        assert!(
            got_private == want_private && got_public == key.public_key,
            "the words and the key they were made from do not open the same wallet"
        );
    }
}

/// Go: TestWrongRecoveryWordsAreNoticed
#[test]
fn wrong_recovery_words_are_noticed() {
    let key = generate_key_pair();
    let words = recovery_words_from_key(&key.private_key).expect("the key has words");
    let list: Vec<&str> = words.split_whitespace().collect();

    // A word swapped for another word of the list is caught by the check
    // 255 times in 256. The last word holds three bits of the key and the
    // eight bits of the check. So of the 2,048 words that could stand last,
    // exactly eight are accepted: one for each value of those three bits,
    // with the check that belongs to it. The right word is one of the
    // eight, and each of the other seven gives another key.
    //
    // (This used to put "zoo" in the last place and expect a refusal. That
    // was wrong for one key in 256, for which "zoo" is one of the eight, so
    // the test failed by chance about once in 256 runs.)
    let (mut accepted_last, mut right_word_gives_the_key) = (0, false);
    let all_words = recovery_word_list();
    for word in &all_words {
        let mut tried: Vec<&str> = list[..23].to_vec();
        tried.push(word);
        let Ok(found) = key_from_recovery_words(&tried.join(" ")) else {
            continue;
        };
        accepted_last += 1;
        if *word == list[23] {
            right_word_gives_the_key = found == key.private_key;
        } else if found == key.private_key {
            panic!("another word in the last place gave the same key");
        }
    }
    assert!(
        accepted_last == 8 && right_word_gives_the_key,
        "{accepted_last} of the {} words were accepted in the last place, want 8; the right word gives the key: {right_word_gives_the_key}",
        all_words.len()
    );

    // A word that is no word of the list is named.
    let mut misspelt = list.clone();
    misspelt[4] = "covenent";
    match key_from_recovery_words(&misspelt.join(" ")) {
        Err(error) if error.to_string().contains("word 5") => {}
        other => panic!("a misspelt fifth word gave: {other:?}"),
    }

    // Too few, too many.
    let twice: Vec<&str> = list.iter().chain(list.iter()).copied().collect();
    for count in [0usize, 1, 12, 23, 25] {
        let text = twice[..count].join(" ");
        if count == 1 && looks_like_hex(&text) {
            // With no key saved, a text made only of the characters 0-9
            // and a-f is taken for a private key written without its
            // leading zeros (TestWithNoSavedKeyAPasswordIsNotAKey). A few
            // words of the list are made of those letters alone, such as
            // face and dead. When a key's first word is one of them, that
            // one word is a key by that rule, and this test failed, about
            // once in two hundred runs. It says nothing about the words.
            continue;
        }
        assert!(
            signing_key(&text, None).is_err(),
            "{count} words were accepted as a key"
        );
    }

    // Out of order: over many keys, swapping two different words is caught
    // almost always. Any one acceptance in 40 tries would be a broken check.
    let mut accepted = 0;
    for _ in 0..40 {
        let key = generate_key_pair();
        let words = recovery_words_from_key(&key.private_key).expect("the key has words");
        let mut list: Vec<&str> = words.split_whitespace().collect();
        if list[0] == list[1] {
            continue;
        }
        list.swap(0, 1);
        if key_from_recovery_words(&list.join(" ")).is_ok() {
            accepted += 1;
        }
    }
    assert!(
        accepted <= 3,
        "words out of order were accepted {accepted} times in 40"
    );
}

/// Go: TestAKeySavedWithAPassword
///
/// Needs the real lock, and so not carried over: that the file holds the key
/// nowhere in the clear (the stand-in keeps the key beside a mark, so only
/// the password is looked for), and that AES-GCM refuses a file edited to
/// show another address. The edit is made all the same: the stand-in binds
/// the address into its mark, so the file must open no more, which shows that
/// the Rust code hands the file's own address to the lock.
#[test]
fn a_key_saved_with_a_password() {
    let key = generate_key_pair();
    let address = key.address.trim().to_string();
    let (want_private, _) = signing_key(&key.private_key, None).expect("the key is a key");
    const PASSWORD: &str = "correct horse battery";

    assert!(
        save_key_with_password(&key.private_key, "short").is_err(),
        "a five-character password was accepted"
    );
    // Go: "a refused password still wrote a file" cannot be asked: the Rust
    // code gives the record and writes nothing.
    let saved = save_key_with_password(&key.private_key, PASSWORD)
        .unwrap_or_else(|error| panic!("saving the key: {error}"));
    assert_eq!(
        saved.address, address,
        "saving the key: address {:?}",
        saved.address
    );
    let data = saved.written();
    let read = SavedKey::read(data.as_bytes());
    assert_eq!(
        read.as_ref().map(|record| record.address.as_str()),
        Some(address.as_str()),
        "the saved key says it belongs to {:?}",
        read.as_ref().map(|record| record.address.as_str())
    );

    // The password is nowhere in the file. (The key cannot be looked for:
    // see above.)
    assert!(
        !data.contains(PASSWORD),
        "the file holds the password in the clear"
    );

    // The password opens it, anywhere a wallet asks for the key.
    let (got_private, got_public) = signing_key(PASSWORD, read.as_ref())
        .unwrap_or_else(|error| panic!("the password did not give back the key: {error}"));
    assert!(
        got_private == want_private && got_public == key.public_key,
        "the password did not give back the key"
    );
    // A wrong password does not, and says so.
    match signing_key("correct horse battery!", read.as_ref()) {
        Err(error) if error.to_string().contains("not the password") => {}
        other => panic!("a wrong password gave: {other:?}"),
    }
    // The key and the words still work with a saved key present.
    match signing_key(&key.private_key, read.as_ref()) {
        Ok((got, _)) if got == want_private => {}
        other => panic!("the key itself stopped working once a key was saved: {other:?}"),
    }
    let words = recovery_words_from_key(&key.private_key).expect("the key has words");
    match signing_key(&words, read.as_ref()) {
        Ok((got, _)) if got == want_private => {}
        other => panic!("the words stopped working once a key was saved: {other:?}"),
    }

    // A file edited to show another address does not open.
    let edited = data.replacen(&address, &format!("CVN_{}", "0".repeat(48)), 1);
    let edited = SavedKey::read(edited.as_bytes()).expect("the edited file is still read");
    assert!(
        edited.open(PASSWORD, &StandIn).is_err(),
        "a saved key whose address was edited still opened"
    );
    // A file asking for an absurd amount of work is refused at once.
    let absurd = data.replacen("\"rounds\": 1000", "\"rounds\": 2000000000", 1);
    assert_ne!(absurd, data, "the test did not find the rounds in the file");
    let absurd = SavedKey::read(absurd.as_bytes()).expect("the changed file is still read");
    assert!(
        absurd.open(PASSWORD, &StandIn).is_err(),
        "a saved key asking for two thousand million rounds was not refused"
    );
}

/// Go: TestWithNoSavedKeyAPasswordIsNotAKey
#[test]
fn with_no_saved_key_a_password_is_not_a_key() {
    for typed in ["correct horse battery", "hunter2!", ""] {
        assert!(
            signing_key(typed, None).is_err(),
            "{typed:?} was accepted as a key with no key saved"
        );
    }
    // A key written without its leading zeros is still a key, as before.
    if let Err(error) = signing_key("1", None) {
        panic!("the key 1 was refused: {error}");
    }
}

/// Go: TestAKeyThatBeginsWithZerosIsStillAKey
///
/// A key is 32 bytes, written as 64 characters. About one key in 256 begins
/// with a zero byte, and programs up to rc12 wrote such a key without its
/// zeros: 62 characters. A wallet with a key saved on the computer then took
/// it for that key's password and refused it. These are such keys, typed each
/// way they have ever been written, with no key saved, with this key saved
/// and with another wallet's key saved.
#[test]
fn a_key_that_begins_with_zeros_is_still_a_key() {
    const PASSWORD: &str = "correct horse battery";
    let another_wallet = "5c".repeat(32);
    let wholes = [
        format!("00{}", "7a".repeat(31)),       // written as 62 characters
        format!("0{}", "7a3".repeat(21)),       // written as 63
        format!("0000{}", "7a".repeat(30)),     // written as 60
        format!("00000000{}", "7a".repeat(28)), // written as 56
    ];
    for whole in &wholes {
        let short = whole.trim_start_matches('0');
        let want_public = public_key_of(whole).unwrap_or_else(|error| {
            panic!(
                "the test's own key of {} characters is not a key: {error}",
                short.len()
            )
        });
        for saved in ["", whole.as_str(), another_wallet.as_str()] {
            let file = if saved.is_empty() {
                None
            } else {
                Some(save_key_with_password(saved, PASSWORD).expect("the key is saved"))
            };
            for typed in [whole.clone(), short.to_string(), short.to_uppercase()] {
                let got = signing_key(&typed, file.as_ref());
                let read_as_itself = matches!(&got, Ok((private, public)) if private == whole && *public == want_public);
                assert!(
                    read_as_itself,
                    "a key of {} characters typed with {} (a key saved: {}, this one: {}) was not read as itself: {got:?}",
                    short.len(),
                    typed.len(),
                    !saved.is_empty(),
                    saved == whole
                );
            }
            // The saved key's password still opens the saved key.
            if !saved.is_empty() {
                match signing_key(PASSWORD, file.as_ref()) {
                    Ok((got, _)) if got == saved => {}
                    other => panic!("the password stopped opening the saved key: {other:?}"),
                }
            }
        }
    }
}

/// Go: TestAPasswordThatLooksLikeAKeyIsStillThePassword
///
/// A password may be made only of the characters 0-9 and a-f, as one made by
/// a program often is ("openssl rand -hex 32" gives 64 of them). It is the
/// password all the same, and must not be taken for some other wallet's key.
#[test]
fn a_password_that_looks_like_a_key_is_still_the_password() {
    let key = "3d".repeat(32);
    let want_public = public_key_of(&key).expect("the test's key is a key");
    // Go saves each key in turn over the one before: the file in place is
    // always the newest.
    for password in [
        "ab12".repeat(16), // 64 characters
        "ab12".repeat(14), // 56
        "ab12".repeat(8),  // 32
        "19841207".to_string(),
    ] {
        let file = save_key_with_password(&key, &password).expect("the key is saved");
        match signing_key(&password, Some(&file)) {
            Ok((got, got_public)) if got == key && got_public == want_public => {}
            other => panic!(
                "a password of {} characters, all of them 0-9 and a-f, did not open the saved key: {other:?}",
                password.len()
            ),
        }
    }
    // The file in place is the last one saved.
    let file = save_key_with_password(&key, "19841207").expect("the key is saved");

    // A password typed wrongly is refused and is never taken for a key,
    // unless it is as long as a key.
    let typed_wrongly = [
        "19841208".to_string(),
        "deadbeef".to_string(),
        "ab12".repeat(8)[1..].to_string(),
        "a".repeat(WHOLE_KEY_AT_LEAST - 1),
    ];
    for typed in &typed_wrongly {
        match signing_key(typed, Some(&file)) {
            Err(error) if error.to_string().contains("not the password") => {}
            other => panic!(
                "a wrong password of {} characters gave: {other:?}",
                typed.len()
            ),
        }
    }

    // Another wallet's whole key is still that wallet's key.
    let another_wallet = "5c".repeat(32);
    match signing_key(&another_wallet, Some(&file)) {
        Ok((got, _)) if got == another_wallet => {}
        other => panic!("another wallet's key was not read as itself with a key saved: {other:?}"),
    }
}
