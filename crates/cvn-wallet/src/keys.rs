//! A key kept on this computer, and a new key.
//!
//! How a key is locked with a password, and how its 24 words are worked
//! out, are in `cvn_core::recovery`. This is the file the locked key is
//! kept in, beside the program (the Go program's `recovery_words.go`, where
//! it reads and writes the file), and the making of a new key.

use std::io::Read;
use std::path::{Path, PathBuf};

use cvn_core::address::address_of_public_key;
use cvn_core::recovery::{
    KeyLock, RecoveryError, SAVED_KEY_FILE, SAVED_KEY_FILE_MAX_SIZE, SAVED_KEY_ROUNDS,
    SAVED_KEYS_MOST, SavedKey, signing_key_from_saved_keys, trimmed_as_go,
};
use cvn_core::signature::public_key_of;

use crate::record::{with_ending, write_private_whole};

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

    /// Reads the file's first key without opening the lock (Go:
    /// `readSavedKey`).
    pub fn read(&self) -> Option<SavedKey> {
        self.read_all().into_iter().next()
    }

    /// Reads every key of the file without opening a lock. The Go program
    /// keeps one key in the file; this one keeps as many as its owner
    /// saves, each under a password of its own (see `PARITY.md`).
    pub fn read_all(&self) -> Vec<SavedKey> {
        self.read_file().0
    }

    /// Reads the file. The second answer is true when a file is there and
    /// is not one this program can read keys from: damaged, too large, or
    /// held by another program. No more of it is read than a file of keys
    /// can hold.
    fn read_file(&self) -> (Vec<SavedKey>, bool) {
        let file = match std::fs::File::open(&self.path) {
            Ok(file) => file,
            Err(why) => return (Vec::new(), why.kind() != std::io::ErrorKind::NotFound),
        };
        let mut raw = Vec::new();
        let read = file
            .take(SAVED_KEY_FILE_MAX_SIZE as u64 + 1)
            .read_to_end(&mut raw);
        match (read, SavedKey::read_whole(&raw)) {
            (Ok(_), Some(keys)) => (keys, false),
            _ => (Vec::new(), true),
        }
    }

    /// Holds the key file for this program alone until what is given is
    /// let go of. Whoever changes the file reads it, changes what it read
    /// and writes the file whole; two programs that did so at once (the
    /// node's text wallet and the window, say) each wrote over the
    /// other's key. What is held is a file beside the key file,
    /// `wallet_key.json.lock`: the key file itself is put in place whole
    /// each time, so it is never the same file twice. A program that
    /// ends while it holds the file lets go of it. The file beside stays
    /// there, empty.
    ///
    /// Go: the file is not held (the second outside review, part 4, F-08;
    /// see `PARITY.md`).
    fn held(&self) -> std::io::Result<std::fs::File> {
        let beside = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(with_ending(&self.path, ".lock"))?;
        beside.lock()?;
        Ok(beside)
    }

    /// Sets a file that cannot be read aside under a name that is free, so
    /// that nothing which may hold a key is written over.
    fn set_aside(&self) -> Result<(), String> {
        let aside = (0..1000)
            .map(|number| match number {
                0 => with_ending(&self.path, ".unreadable"),
                _ => with_ending(&self.path, &format!(".unreadable.{number}")),
            })
            .find(|name| !name.exists());
        let moved = match &aside {
            Some(aside) => std::fs::rename(&self.path, aside).map_err(|why| why.to_string()),
            None => Err("too many are set aside already".to_string()),
        };
        moved.map_err(|why| {
            format!(
                "{SAVED_KEY_FILE} is there and cannot be read, and could not be set aside: {why}"
            )
        })
    }

    /// The address of the first key saved on this computer, if any (Go:
    /// `savedKeyAddress`).
    pub fn address(&self) -> Option<String> {
        self.read().map(|saved| saved.address)
    }

    /// The addresses of the keys saved on this computer, in the order of
    /// the file.
    pub fn addresses(&self) -> Vec<String> {
        self.read_all()
            .into_iter()
            .map(|saved| saved.address)
            .collect()
    }

    /// Works out the private key from what a person typed where a wallet
    /// asks for it: the 24 recovery words, the private key itself, or the
    /// password of a key saved here. It gives the private key as 64 hex
    /// characters, and its public key (Go: `signingKeyFrom`).
    ///
    /// What was typed is taken as the bytes it came in: a password is
    /// tried as it was typed, whether or not it is text.
    pub fn signing_key_from(&self, typed: &[u8]) -> Result<(String, String), RecoveryError> {
        signing_key_from_saved_keys(typed, &self.read_all(), self.lock)
    }

    /// Writes the private key to the file, locked with the password, and
    /// gives the address the key belongs to (Go: `saveKeyWithPassword`).
    ///
    /// Go: the file holds one key, and saving another puts it in the place
    /// of the first. Here a key saved for an address that has none yet is
    /// added to the file, and the keys already there stay. A key saved for
    /// an address that has one takes that one's place. A password that
    /// already opens the key of another address is refused, so that a
    /// password typed where a wallet asks for a key stands for one key.
    ///
    /// The password is taken without the blank space at its ends, as it
    /// will be tried where it is typed. A file that is there and cannot be
    /// read is set aside and not written over, and the file is written
    /// whole or not at all.
    pub fn save(
        &self,
        private_key_hex: &str,
        password: &[u8],
        random_bytes: RandomBytes,
    ) -> Result<String, String> {
        const NO_DICE: &str = "this machine gave no random numbers";
        let password = trimmed_as_go(password);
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
        let _held = self.held().map_err(|why| {
            format!("{SAVED_KEY_FILE} could not be held while it is changed: {why}")
        })?;
        let (mut all, unreadable) = self.read_file();
        if let Some(other) = SavedKey::tried(&all)
            .iter()
            .find(|other| other.address != saved.address && other.open(password, self.lock).is_ok())
        {
            return Err(format!(
                "that password already opens the key saved here for {}. Choose another: a password stands for one key",
                other.address
            ));
        }
        let address = saved.address.clone();
        match all.iter().position(|other| other.address == address) {
            Some(place) => {
                // The key takes the place of every one saved for its
                // address: a file written by hand may hold the address
                // twice, and the older password must not go on opening it.
                all[place] = saved;
                let mut seen = 0;
                all.retain(|other| {
                    seen += usize::from(other.address == address);
                    other.address != address || seen == 1
                });
            }
            None if all.len() >= SAVED_KEYS_MOST => {
                return Err(format!(
                    "{SAVED_KEYS_MOST} keys are saved on this computer already, and the file holds no more"
                ));
            }
            None => all.push(saved),
        }
        if unreadable {
            self.set_aside()?;
        }
        write_private_whole(&self.path, SavedKey::written_all(&all).as_bytes())
            .map_err(|why| why.to_string())?;
        Ok(address)
    }

    /// Takes every saved key off this computer.
    pub fn remove(&self) -> std::io::Result<()> {
        let _held = self.held()?;
        std::fs::remove_file(&self.path)
    }

    /// Takes the saved key of one address off this computer and leaves the
    /// others. The file goes with its last key. It reports whether a key
    /// was saved for the address.
    pub fn remove_one(&self, address: &str) -> std::io::Result<bool> {
        let _held = self.held()?;
        let mut all = self.read_all();
        let before = all.len();
        all.retain(|saved| saved.address != address);
        if all.len() == before {
            return Ok(false);
        }
        if all.is_empty() {
            std::fs::remove_file(&self.path)?;
        } else {
            write_private_whole(&self.path, SavedKey::written_all(&all).as_bytes())?;
        }
        Ok(true)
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
