//! A key kept on this computer, and a new key.
//!
//! How a key is locked with a password, and how its 24 words are worked
//! out, are in `cvn_core::recovery`. This is the file the locked key is
//! kept in, beside the program (the Go program's `recovery_words.go`, where
//! it reads and writes the file), and the making of a new key.

use std::path::{Path, PathBuf};

use cvn_core::address::address_of_public_key;
use cvn_core::recovery::{
    KeyLock, RecoveryError, SAVED_KEY_FILE, SAVED_KEY_ROUNDS, SavedKey, signing_key_from_bytes,
};
use cvn_core::signature::public_key_of;

use crate::record::write_private;

/// Thirty-two bytes nobody could guess, or nothing if the machine gives
/// none.
pub type RandomBytes<'a> = &'a dyn Fn() -> Option<[u8; 32]>;

/// The file a key locked with a password is kept in.
pub struct KeyFile<'a> {
    pub path: PathBuf,
    pub lock: &'a dyn KeyLock,
    /// How many rounds turn a password into the key that locks a file
    /// written now (Go: `savedKeyRounds`).
    pub rounds: i64,
}

impl<'a> KeyFile<'a> {
    /// The key file in a folder, locked as the program locks one.
    pub fn in_folder(folder: &Path, lock: &'a dyn KeyLock) -> Self {
        KeyFile {
            path: folder.join(SAVED_KEY_FILE),
            lock,
            rounds: SAVED_KEY_ROUNDS,
        }
    }

    /// Reads the file without opening the lock (Go: `readSavedKey`).
    pub fn read(&self) -> Option<SavedKey> {
        SavedKey::read(&std::fs::read(&self.path).ok()?)
    }

    /// The address of the key saved on this computer, if any (Go:
    /// `savedKeyAddress`).
    pub fn address(&self) -> Option<String> {
        self.read().map(|saved| saved.address)
    }

    /// Works out the private key from what a person typed where a wallet
    /// asks for it: the 24 recovery words, the private key itself, or the
    /// password of the key saved here. It gives the private key as 64 hex
    /// characters, and its public key (Go: `signingKeyFrom`).
    ///
    /// What was typed is taken as the bytes it came in: a password is
    /// tried as it was typed, whether or not it is text.
    pub fn signing_key_from(&self, typed: &[u8]) -> Result<(String, String), RecoveryError> {
        signing_key_from_bytes(typed, self.read().as_ref(), self.lock)
    }

    /// Writes the private key to the file, locked with the password, and
    /// gives the address the key belongs to (Go: `saveKeyWithPassword`).
    pub fn save(
        &self,
        private_key_hex: &str,
        password: &[u8],
        random_bytes: RandomBytes,
    ) -> Result<String, String> {
        const NO_DICE: &str = "this machine gave no random numbers";
        let salt = random_bytes().ok_or(NO_DICE)?;
        let nonce = random_bytes().ok_or(NO_DICE)?;
        let saved = SavedKey::lock(
            private_key_hex,
            password,
            &salt[..16],
            &nonce[..12],
            self.rounds,
            self.lock,
        )
        .map_err(|why| why.to_string())?;
        write_private(&self.path, saved.written().as_bytes()).map_err(|why| why.to_string())?;
        Ok(saved.address)
    }

    /// Takes the saved key off this computer.
    pub fn remove(&self) -> std::io::Result<()> {
        std::fs::remove_file(&self.path)
    }
}

fn hex_of(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A new private key, its public key and its address (Go:
/// `GenerateKeyPair`). Nothing if the machine gives no random numbers.
///
/// One draw in four thousand million is not a key of the curve; the next
/// is then taken.
pub fn new_key_pair(random_bytes: RandomBytes) -> Option<(String, String, String)> {
    (0..64).find_map(|_| {
        let private_key = hex_of(&random_bytes()?);
        let public_key = public_key_of(&private_key).ok()?;
        let address = address_of_public_key(&public_key).ok()?;
        Some((private_key, public_key, address.trim().to_string()))
    })
}
