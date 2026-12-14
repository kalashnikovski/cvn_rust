//! Recovery words, and what a person may type where a wallet asks for a key.
//!
//! A private key is 64 characters of 0-9 and a-f. Copied by hand, one wrong
//! character gives a different key, and nothing says so until the coins
//! cannot be spent. Two things make a key easier to keep:
//!
//! - Recovery words: the same key written as 24 ordinary English words, the
//!   last of which carries a check. A wrong or misplaced word is noticed at
//!   once. The words ARE the key, written another way; nothing is derived,
//!   so every key ever made has its words, and either form opens the
//!   wallet. The word list and the encoding are those of Bitcoin's BIP39.
//! - A saved key: the key kept in a file on the owner's computer, locked
//!   with a password. The file is useless without the password. It is a
//!   convenience and not a backup: the recovery words on paper are the
//!   backup.
//!
//! Neither changes anything about the network.
//!
//! This is the Go program's `recovery_words.go`. One thing is not here: the
//! lock itself, which is PBKDF2 with SHA-256 and AES-256 in GCM. The Go
//! program has both in its own library; in Rust they are two more crates,
//! and taking them in is the owner's decision. Until then the lock is
//! something handed in ([`KeyLock`]), and everything round it is here: what
//! the file holds, what is checked before the lock is tried, and what each
//! refusal says.

use aes_gcm::Aes256Gcm;
use aes_gcm::aead::{Aead, KeyInit, Payload};
use zeroize::Zeroizing;

use crate::address::address_of_public_key;
use crate::amount::quoted;
use crate::hash::{decode_hex, hex_lower, lowercase_as_go, sha256};
use crate::json::{JsonError, Kind, Reader, names_field, read_i64, read_object, read_text};
use crate::recovery_wordlist::RECOVERY_WORDS_ENGLISH;
use crate::signature::{curve_order, public_key_of};

/// How many words a key is written as.
pub const RECOVERY_WORD_COUNT: usize = 24;
/// The name of the file a key locked with a password is kept in, beside the
/// program.
pub const SAVED_KEY_FILE: &str = "wallet_key.json";
/// How many rounds of PBKDF2 turn the password into the key that locks the
/// file. It makes each guess at the password slow.
pub const SAVED_KEY_ROUNDS: i64 = 600_000;
/// The fewest characters a password may have.
pub const SAVED_KEY_MIN_PASSWORD: usize = 8;
/// How the file says it is locked.
pub const SAVED_KEY_METHOD: &str = "pbkdf2-sha256, aes-256-gcm";
/// What the file says of itself.
pub const SAVED_KEY_ABOUT: &str = "A CVN private key, locked with a password. It cannot be opened without the password. It is not a backup: keep your 24 recovery words on paper.";
/// The fewest characters a text of 0-9 and a-f may have and still be taken
/// for a whole private key where it might be a password. A key is 64
/// characters, and older programs wrote it without its leading noughts.
pub const WHOLE_KEY_AT_LEAST: usize = 56;

/// The most keys the file of saved keys is read for or written with. Every
/// one of them may be tried with a password that was typed, so the number
/// is kept small.
pub const SAVED_KEYS_MOST: usize = 16;
/// The most rounds a saved key may ask for (Go: `openSavedKey`). The number
/// is read from the file, which anyone who can write to the folder can
/// edit, and it is how long one try of a password takes.
pub const SAVED_KEY_ROUNDS_MOST: i64 = 50_000_000;
/// The largest file that is read as a file of saved keys. Sixteen keys as
/// the program writes them take a tenth of it.
pub const SAVED_KEY_FILE_MAX_SIZE: usize = 64 * 1024;
/// The field of the file that holds the keys after the first.
const MORE_KEYS: &str = "more_keys";

/// Why a key, a set of words or a saved key was not taken.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RecoveryError {
    #[error("that is not a valid private key")]
    NotAKey,
    #[error("recovery words come in a set of {RECOVERY_WORD_COUNT}; {0} were given")]
    WrongCount(usize),
    #[error("word {place} ({}) is not one of the recovery words. Check its spelling", quoted(.word))]
    NotAWord { place: usize, word: String },
    #[error(
        "these {RECOVERY_WORD_COUNT} words do not belong together: one of them is wrong, or they are out of order"
    )]
    CheckFails,
    #[error("the password must be at least {SAVED_KEY_MIN_PASSWORD} characters")]
    PasswordTooShort,
    #[error("no key is saved on this computer")]
    NoSavedKey,
    #[error("{SAVED_KEY_FILE} is not a saved key this program can open")]
    NotOpenable,
    #[error("{SAVED_KEY_FILE} is damaged")]
    Damaged,
    #[error("that is not the password of the key saved on this computer")]
    WrongPassword,
    #[error("no private key was given")]
    NothingGiven,
    #[error(
        "that is not a private key (64 characters, 0-9 and a-f) and not {RECOVERY_WORD_COUNT} recovery words"
    )]
    NeitherKeyNorWords,
    /// The lock could not be made or used at all.
    #[error("the key could not be locked")]
    LockFailed,
}

/// The words of the list, in their order.
pub fn recovery_word_list() -> Vec<&'static str> {
    RECOVERY_WORDS_ENGLISH.split_whitespace().collect()
}

/// A private key written in hex, as exactly 32 bytes (Go:
/// `privateKeyBytes`). Blank space round it does not matter, an odd number
/// of digits is given a nought in front, and a key of fewer than 32 bytes
/// is filled up with noughts in front.
///
/// The bytes are given in what wipes them when it is let go of, and so is
/// every copy of them made on the way (round-2 review, part 4 F-02). The
/// Go program wipes none of them.
pub fn private_key_bytes(private_key_hex: &str) -> Result<Zeroizing<[u8; 32]>, RecoveryError> {
    let mut text = Zeroizing::new(String::with_capacity(private_key_hex.len() + 1));
    if private_key_hex.trim().len() % 2 == 1 {
        text.push('0');
    }
    text.push_str(private_key_hex.trim());
    let raw = decode_hex(&text)
        .map(Zeroizing::new)
        .filter(|raw| !raw.is_empty() && raw.len() <= 32)
        .ok_or(RecoveryError::NotAKey)?;
    let mut key = Zeroizing::new([0u8; 32]);
    key[32 - raw.len()..].copy_from_slice(&raw);
    Ok(key)
}

/// A private key as 24 words: its 256 bits, then the first 8 bits of their
/// SHA-256 hash as a check, cut into 24 groups of 11 bits, each naming one
/// of the 2,048 words (Go: `recoveryWordsFromKey`).
pub fn recovery_words_from_key(private_key_hex: &str) -> Result<String, RecoveryError> {
    let key = private_key_bytes(private_key_hex)?;
    let mut bits = Zeroizing::new(Vec::with_capacity(33));
    bits.extend_from_slice(&key[..]);
    bits.push(sha256(&key[..])[0]);
    let list = recovery_word_list();
    let mut words = Vec::with_capacity(RECOVERY_WORD_COUNT);
    for word in 0..RECOVERY_WORD_COUNT {
        let mut number = 0usize;
        for b in 0..11 {
            let bit = word * 11 + b;
            number = number << 1 | usize::from(bits[bit / 8] >> (7 - bit % 8) & 1);
        }
        words.push(list[number]);
    }
    Ok(words.join(" "))
}

/// 24 recovery words read back into the private key, in hex. Capital
/// letters and extra spaces do not matter. A word that is not in the list,
/// or a set of words whose check does not hold, is refused with a message
/// that says which (Go: `keyFromRecoveryWords`).
pub fn key_from_recovery_words(text: &str) -> Result<String, RecoveryError> {
    let lowered = Zeroizing::new(lowercase_as_go(text));
    let words: Vec<&str> = lowered.split_whitespace().collect();
    if words.len() != RECOVERY_WORD_COUNT {
        return Err(RecoveryError::WrongCount(words.len()));
    }
    let list = recovery_word_list();
    let mut bits = Zeroizing::new([0u8; 33]);
    for (place, word) in words.iter().enumerate() {
        let Some(number) = list.iter().position(|known| known == word) else {
            return Err(RecoveryError::NotAWord {
                place: place + 1,
                word: word.to_string(),
            });
        };
        for b in 0..11 {
            if number >> (10 - b) & 1 == 1 {
                let bit = place * 11 + b;
                bits[bit / 8] |= 1 << (7 - bit % 8);
            }
        }
    }
    if sha256(&bits[..32])[0] != bits[32] {
        return Err(RecoveryError::CheckFails);
    }
    Ok(hex_lower(&bits[..32]))
}

/// The public key that goes with a private key, as the Go program works it
/// out (`publicKeyFromPrivateKey`). Go's library takes the number modulo
/// the order of the curve first, so a key at or above the order has the
/// public key of a smaller one: the order and one opens the same address as
/// the key 1. Only nought, and the order itself, have none. (Such a key
/// cannot sign: the Go program refuses it there, and so does this one.)
pub fn public_key_as_go(key: &[u8; 32]) -> Result<String, RecoveryError> {
    // A key of 32 bytes is less than twice the order, so it is reduced by
    // taking the order from it once at most. That is done in bytes that are
    // wiped once used, and so is the key in hex: a number of the library
    // for big numbers is not, and is left lying where it was (the third
    // round of outside review, part R11, P-03).
    let order = curve_order().to_bytes_be();
    let mut reduced = Zeroizing::new(*key);
    if reduced[..] >= order[..] {
        let mut borrow = 0u16;
        for (digit, of_order) in reduced.iter_mut().rev().zip(order.iter().rev()) {
            let taken = u16::from(*of_order) + borrow;
            borrow = u16::from(u16::from(*digit) < taken);
            *digit = (u16::from(*digit) + (borrow << 8) - taken) as u8;
        }
    }
    if reduced.iter().all(|digit| *digit == 0) {
        return Err(RecoveryError::NotAKey);
    }
    let in_hex = Zeroizing::new(hex_lower(&reduced[..]));
    public_key_of(&in_hex).map_err(|_| RecoveryError::NotAKey)
}

/// Whether a text is made of hex digits alone, in either case, and is not
/// empty.
pub fn looks_like_hex(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|c| c.is_ascii_hexdigit())
}

/// Whether a text of hex digits is long enough to be a whole private key.
pub fn looks_like_whole_key(text: &str) -> bool {
    looks_like_hex(text) && text.len() >= WHOLE_KEY_AT_LEAST && text.len() <= 64
}

// ---------------------------------------------------------------------------
// The saved key
// ---------------------------------------------------------------------------

/// What the file of a saved key holds.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SavedKey {
    pub about: String,
    pub address: String,
    pub method: String,
    pub rounds: i64,
    pub salt: String,
    pub nonce: String,
    pub locked_key: String,
}

/// The lock on a saved key: PBKDF2 with SHA-256 turns the password and the
/// salt into a key of 32 bytes, in so many rounds, and AES-256 in GCM locks
/// the private key with it under the nonce, with the address bound in, so
/// that a file edited to show another address does not open.
///
/// A password is the bytes that were typed. A terminal that is not set to
/// UTF-8 gives bytes that are no text for a letter with an accent, and the
/// Go program locks with them as they came.
pub trait KeyLock {
    /// The private key locked. Nothing if the lock cannot be made.
    fn seal(
        &self,
        password: &[u8],
        salt: &[u8],
        rounds: i64,
        nonce: &[u8],
        key: &[u8],
        address: &str,
    ) -> Option<Vec<u8>>;

    /// What was locked, if the password, the salt, the nonce and the
    /// address are the ones it was locked with.
    fn open(
        &self,
        password: &[u8],
        salt: &[u8],
        rounds: i64,
        nonce: &[u8],
        locked: &[u8],
        address: &str,
    ) -> Option<Vec<u8>>;
}

impl SavedKey {
    /// Reads the file of a saved key without opening the lock (Go:
    /// `readSavedKey`). Nothing for a file that cannot be read as one, or
    /// that holds no locked key.
    pub fn read(data: &[u8]) -> Option<SavedKey> {
        SavedKey::read_all(data).into_iter().next()
    }

    /// One saved key as an object of the file. `more` is where the keys
    /// under `more_keys` go; without it that field is passed over, so a
    /// key after the first cannot hold keys of its own.
    fn read_one(
        reader: &mut Reader,
        record: &mut SavedKey,
        mut more: Option<&mut Vec<SavedKey>>,
    ) -> Result<(), JsonError> {
        read_object(reader, "saved key", |reader, name| {
            if names_field(name, "about") {
                read_text(reader, &mut record.about, "about")
            } else if names_field(name, "address") {
                read_text(reader, &mut record.address, "address")
            } else if names_field(name, "method") {
                read_text(reader, &mut record.method, "method")
            } else if names_field(name, "rounds") {
                read_i64(reader, &mut record.rounds, "rounds")
            } else if names_field(name, "salt") {
                read_text(reader, &mut record.salt, "salt")
            } else if names_field(name, "nonce") {
                read_text(reader, &mut record.nonce, "nonce")
            } else if names_field(name, "locked_key") {
                read_text(reader, &mut record.locked_key, "locked_key")
            } else if let Some(more) = more.as_deref_mut()
                && names_field(name, MORE_KEYS)
                && reader.kind() == Kind::List
            {
                reader
                    .items(|reader, _| {
                        if reader.kind() == Kind::Object {
                            let mut another = SavedKey::default();
                            SavedKey::read_one(reader, &mut another, None)?;
                            // A key that holds no locked key is left out,
                            // and so is one more than the file may hold:
                            // nothing is kept of a list that goes on.
                            if !another.locked_key.is_empty() && more.len() + 1 < SAVED_KEYS_MOST {
                                more.push(another);
                            }
                        }
                        Ok(())
                    })
                    .map(|_| ())
            } else {
                Ok(())
            }
        })
    }

    /// Every key of the file, without opening a lock: the first as the Go
    /// program writes it, then those under `more_keys`, which the Go
    /// program does not have and passes over. Nothing for a file that
    /// cannot be read as one, or whose first key holds no locked key. A key
    /// after the first that holds none is left out, and no more than
    /// [`SAVED_KEYS_MOST`] are given.
    pub fn read_all(data: &[u8]) -> Vec<SavedKey> {
        SavedKey::read_whole(data).unwrap_or_default()
    }

    /// [`SavedKey::read_all`], telling a file that is no file of saved keys
    /// from one that holds none: nothing for what is larger than
    /// [`SAVED_KEY_FILE_MAX_SIZE`], cannot be read as a file of keys, or
    /// whose first key holds no locked key.
    pub fn read_whole(data: &[u8]) -> Option<Vec<SavedKey>> {
        if data.len() > SAVED_KEY_FILE_MAX_SIZE {
            return None;
        }
        let mut first = SavedKey::default();
        let mut more = Vec::new();
        let read = (|| -> Result<(), JsonError> {
            let mut reader = Reader::new(data)?;
            SavedKey::read_one(&mut reader, &mut first, Some(&mut more))
        })();
        if read.is_err() || first.locked_key.is_empty() {
            return None;
        }
        let mut all = vec![first];
        all.extend(more);
        Some(all)
    }

    /// The keys a password is tried on: those of the file, in its order,
    /// for as long as the rounds they ask for come to no more in all than
    /// one key may ask for ([`SAVED_KEY_ROUNDS_MOST`]). A file of many keys
    /// then keeps the wallet no busier than a file of one can, which is the
    /// Go program's limit. Sixteen keys as the program saves them ask for
    /// less than a fifth of it.
    pub fn tried(saved: &[SavedKey]) -> &[SavedKey] {
        let mut rounds: i64 = 0;
        let within = saved
            .iter()
            .take_while(|key| {
                if (1..=SAVED_KEY_ROUNDS_MOST).contains(&key.rounds) {
                    rounds += key.rounds;
                }
                rounds <= SAVED_KEY_ROUNDS_MOST
            })
            .count();
        &saved[..within]
    }

    /// The file for these keys. For one key it is the file as the Go
    /// program writes it, byte for byte. For more, the first key is written
    /// the same way and the others follow under `more_keys`, each with the
    /// same fields but `about`. Nothing is written for no keys.
    pub fn written_all(keys: &[SavedKey]) -> String {
        let Some((first, more)) = keys.split_first() else {
            return String::new();
        };
        if more.is_empty() {
            return first.written();
        }
        let whole = first.written();
        let mut out = whole.strip_suffix("\n}\n").unwrap_or(&whole).to_string();
        out.push_str(&format!(",\n  {}: [\n", crate::json::quoted(MORE_KEYS)));
        let field = |name: &str, value: &str| {
            format!(
                "      {}: {}",
                crate::json::quoted(name),
                crate::json::quoted(value)
            )
        };
        let written: Vec<String> = more
            .iter()
            .map(|key| {
                format!(
                    "    {{\n{},\n{},\n      \"rounds\": {},\n{},\n{},\n{}\n    }}",
                    field("address", &key.address),
                    field("method", &key.method),
                    key.rounds,
                    field("salt", &key.salt),
                    field("nonce", &key.nonce),
                    field("locked_key", &key.locked_key),
                )
            })
            .collect();
        out.push_str(&written.join(",\n"));
        out.push_str("\n  ]\n}\n");
        out
    }

    /// The file as the Go program writes it: two spaces to a step, and a
    /// line feed at the end.
    pub fn written(&self) -> String {
        let field = |name: &str, value: &str| {
            format!(
                "  {}: {}",
                crate::json::quoted(name),
                crate::json::quoted(value)
            )
        };
        format!(
            "{{\n{},\n{},\n{},\n  \"rounds\": {},\n{},\n{},\n{}\n}}\n",
            field("about", &self.about),
            field("address", &self.address),
            field("method", &self.method),
            self.rounds,
            field("salt", &self.salt),
            field("nonce", &self.nonce),
            field("locked_key", &self.locked_key),
        )
    }

    /// Locks a private key with a password, and gives what is to be written
    /// to the file (Go: `saveKeyWithPassword`). The salt (16 bytes) and the
    /// nonce (12 bytes) are dice the caller rolls.
    pub fn lock(
        private_key_hex: &str,
        password: impl AsRef<[u8]>,
        salt: &[u8],
        nonce: &[u8],
        rounds: i64,
        lock: &dyn KeyLock,
    ) -> Result<SavedKey, RecoveryError> {
        let password = password.as_ref();
        if password.len() < SAVED_KEY_MIN_PASSWORD {
            return Err(RecoveryError::PasswordTooShort);
        }
        let key = private_key_bytes(private_key_hex)?;
        let public_key = public_key_as_go(&key)?;
        let address = address_of_public_key(&public_key)
            .map_err(|_| RecoveryError::NotAKey)?
            .trim()
            .to_string();
        let locked = lock
            .seal(password, salt, rounds, nonce, &key[..], &address)
            .ok_or(RecoveryError::LockFailed)?;
        Ok(SavedKey {
            about: SAVED_KEY_ABOUT.to_string(),
            address,
            method: SAVED_KEY_METHOD.to_string(),
            rounds,
            salt: hex_lower(salt),
            nonce: hex_lower(nonce),
            locked_key: hex_lower(&locked),
        })
    }

    /// Unlocks the saved key with the password and gives it in hex (Go:
    /// `openSavedKey`, once the file is read).
    ///
    /// The rounds are read from the file, which anyone who can write to the
    /// folder can edit. A file asking for an absurd number is refused, so
    /// that it cannot hang the wallet.
    pub fn open(
        &self,
        password: impl AsRef<[u8]>,
        lock: &dyn KeyLock,
    ) -> Result<String, RecoveryError> {
        let password = password.as_ref();
        if self.method != SAVED_KEY_METHOD || self.rounds < 1 || self.rounds > SAVED_KEY_ROUNDS_MOST
        {
            return Err(RecoveryError::NotOpenable);
        }
        let (Some(salt), Some(nonce), Some(locked)) = (
            decode_hex(&self.salt),
            decode_hex(&self.nonce),
            decode_hex(&self.locked_key),
        ) else {
            return Err(RecoveryError::Damaged);
        };
        if nonce.len() != 12 {
            return Err(RecoveryError::Damaged);
        }
        lock.open(password, &salt, self.rounds, &nonce, &locked, &self.address)
            .map(Zeroizing::new)
            .filter(|key| key.len() == 32)
            .map(|key| hex_lower(&key))
            .ok_or(RecoveryError::WrongPassword)
    }
}

/// A key's 24 recovery words, numbered, six to a line (Go:
/// `printRecoveryWords`). Nothing for a key that has none.
pub fn recovery_words_lines(private_key_hex: &str) -> Vec<String> {
    let Ok(words) = recovery_words_from_key(private_key_hex) else {
        return Vec::new();
    };
    let list: Vec<&str> = words.split_whitespace().collect();
    let mut lines =
        vec![" RECOVERY WORDS (keep secret; the same key, written as 24 words):".to_string()];
    for (row, six) in list.chunks(6).enumerate() {
        let mut line = String::from("   ");
        for (place, word) in six.iter().enumerate() {
            line.push_str(&format!("{:2}. {word:<10}", row * 6 + place + 1));
        }
        lines.push(line.trim_end_matches(' ').to_string());
    }
    lines
}

/// Works out the private key from what a person typed where a wallet asks
/// for it (Go: `signingKeyFrom`). That may be the 24 recovery words, the
/// private key itself in hex, or the password of the key saved on this
/// computer. `saved` is that key's file as it was read, if there is one. It
/// gives the private key as 64 hex characters, and its public key.
pub fn signing_key_from(
    typed: &str,
    saved: Option<&SavedKey>,
    lock: &dyn KeyLock,
) -> Result<(String, String), RecoveryError> {
    signing_key_from_bytes(typed.as_bytes(), saved, lock)
}

/// [`signing_key_from_bytes`], where more than one key may be saved on this
/// computer. A password is tried on each saved key in the order of the
/// file, and the first it opens is the key meant. The wallet lets no two
/// keys be saved under one password, so that a password stands for one key.
pub fn signing_key_from_saved_keys(
    typed: &[u8],
    saved: &[SavedKey],
    lock: &dyn KeyLock,
) -> Result<(String, String), RecoveryError> {
    signing_key_among(typed, saved, lock)
}

/// What was typed without the blank space at its ends, as Go's
/// `strings.TrimSpace` leaves it: a byte that is no UTF-8 is no blank
/// space, and stays.
pub fn trimmed_as_go(typed: &[u8]) -> &[u8] {
    let mut rest = typed;
    if let Some(first) = rest.utf8_chunks().next() {
        let text = first.valid();
        rest = &rest[text.len() - text.trim_start().len()..];
    }
    if let Some(last) = rest.utf8_chunks().last()
        && last.invalid().is_empty()
    {
        let text = last.valid();
        rest = &rest[..rest.len() - (text.len() - text.trim_end().len())];
    }
    rest
}

/// [`signing_key_from`], for what was typed as the bytes it came in. A
/// terminal that is not set to UTF-8 gives bytes that are no text. As a
/// password they are tried as they came, as the Go program tries them, so
/// that a key saved by either program opens in the other. Read as a key or
/// as words, such bytes are neither.
pub fn signing_key_from_bytes(
    typed: &[u8],
    saved: Option<&SavedKey>,
    lock: &dyn KeyLock,
) -> Result<(String, String), RecoveryError> {
    signing_key_among(typed, saved.map(std::slice::from_ref).unwrap_or(&[]), lock)
}

fn signing_key_among(
    typed: &[u8],
    saved: &[SavedKey],
    lock: &dyn KeyLock,
) -> Result<(String, String), RecoveryError> {
    let saved = SavedKey::tried(saved);
    let as_typed = trimmed_as_go(typed);
    // A copy, wiped when it is let go of: what is typed that is no text is
    // copied into a text with its stray bytes replaced (the third round of
    // outside review, part R11, P-03).
    let typed = Zeroizing::new(String::from_utf8_lossy(as_typed).into_owned());
    let typed = typed.as_str();
    let words = typed.split_whitespace().count();
    let private_key_hex = if typed.is_empty() {
        return Err(RecoveryError::NothingGiven);
    } else if words == RECOVERY_WORD_COUNT {
        key_from_recovery_words(typed)?
    } else if !saved.is_empty() {
        // With a key saved, anything that is not the words is tried as the
        // password first. A password may itself be made only of the
        // characters 0-9 and a-f, and must not be taken for a key. If it
        // does not open a saved key, a text long enough to be a whole key
        // is taken as one. Anything shorter is refused as a wrong password.
        let mut opened = None;
        let mut refusals = Vec::new();
        for key in saved {
            match key.open(as_typed, lock) {
                Ok(key) => {
                    opened = Some(key);
                    break;
                }
                Err(refused) => refusals.push(refused),
            }
        }
        match opened {
            Some(key) => key,
            None if looks_like_whole_key(typed) => typed.to_string(),
            // One saved key: its own refusal, as the Go program gives it.
            // Several: a wrong password if that is why any of them stayed
            // shut, and otherwise what is wrong with the first.
            None if refusals.len() > 1 && refusals.contains(&RecoveryError::WrongPassword) => {
                return Err(RecoveryError::WrongPassword);
            }
            None => return Err(refusals.swap_remove(0)),
        }
    } else if looks_like_hex(typed) && typed.len() <= 64 {
        typed.to_string()
    } else if words > 1 {
        return Err(key_from_recovery_words(typed)
            .err()
            .unwrap_or(RecoveryError::NeitherKeyNorWords));
    } else {
        return Err(RecoveryError::NeitherKeyNorWords);
    };
    let private_key_hex = Zeroizing::new(private_key_hex);
    let key = private_key_bytes(&private_key_hex)?;
    let public_key = public_key_as_go(&key)?;
    Ok((hex_lower(&key[..]), public_key))
}

// ---------------------------------------------------------------------------
// The lock itself
// ---------------------------------------------------------------------------

/// The lock on a saved key as the Go program makes it (`savedKeyCipher`):
/// PBKDF2 with SHA-256 turns the password and the salt into a key of 32
/// bytes, in so many rounds, and AES-256 in GCM locks with it under a nonce
/// of twelve bytes, with the address bound in. What it gives is what was
/// locked followed by a check of sixteen bytes.
pub struct PasswordLock;

/// The cipher a password, a salt and a number of rounds make. Fewer rounds
/// than one are one round, as in Go's library. Nothing for more rounds than
/// the library counts (a file may ask for at most fifty million).
fn saved_key_cipher(password: &[u8], salt: &[u8], rounds: i64) -> Option<Aes256Gcm> {
    let rounds = u32::try_from(rounds.max(1)).ok()?;
    // The key the password makes is wiped once the cipher is made of it,
    // and the cipher wipes its own copy when it is let go of.
    let mut lock = Zeroizing::new([0u8; 32]);
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password, salt, rounds, &mut lock[..]);
    Aes256Gcm::new_from_slice(&lock[..]).ok()
}

impl KeyLock for PasswordLock {
    fn seal(
        &self,
        password: &[u8],
        salt: &[u8],
        rounds: i64,
        nonce: &[u8],
        key: &[u8],
        address: &str,
    ) -> Option<Vec<u8>> {
        // The Go program always locks under twelve bytes; its library
        // stops the program for any other length.
        let nonce = <[u8; 12]>::try_from(nonce).ok()?;
        saved_key_cipher(password, salt, rounds)?
            .encrypt(
                &nonce.into(),
                Payload {
                    msg: key,
                    aad: address.as_bytes(),
                },
            )
            .ok()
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
        let nonce = <[u8; 12]>::try_from(nonce).ok()?;
        saved_key_cipher(password, salt, rounds)?
            .decrypt(
                &nonce.into(),
                Payload {
                    msg: locked,
                    aad: address.as_bytes(),
                },
            )
            .ok()
    }
}
