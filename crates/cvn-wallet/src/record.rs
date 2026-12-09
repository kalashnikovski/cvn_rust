//! The wallet's notes of renewals, on disk.
//!
//! The record is a small file in the folder the wallet is started in, where
//! a saved key is also kept. What it holds and what is made of it are in
//! `cvn_core::renewals`; this is the file itself (the Go program's
//! `renew_record.go`, where it opens, writes and renames).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use cvn_core::renewals::{
    RENEWAL_RECORD_FILE, RENEWAL_RECORD_MAX_SIZE, RenewalNote, RenewalWaiting, notes_after_sending,
    read_renewal_notes, renewal_record_text, renewals_not_gone_through,
};
use cvn_core::wallet::SpendableCoin;
use cvn_core::wire::Transaction;

/// The record of renewals a wallet sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenewalRecord {
    /// The file.
    pub path: PathBuf,
}

/// A file's name with more written after it.
pub(crate) fn with_ending(path: &Path, ending: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(ending);
    PathBuf::from(name)
}

/// Writes a file that only its owner may read, where the system knows of
/// such a thing (Go: `os.WriteFile(name, data, 0600)`).
pub(crate) fn write_private(path: &Path, text: &[u8]) -> std::io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(text)
}

/// Writes a private file whole: under another name first, and then put in
/// place, so that a failure half-way leaves the file that was there as it
/// was (Go: `saveRenewalNotes`).
pub(crate) fn write_private_whole(path: &Path, text: &[u8]) -> std::io::Result<()> {
    let partial = with_ending(path, ".writing");
    let written = write_private(&partial, text).and_then(|()| std::fs::rename(&partial, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    written
}

impl RenewalRecord {
    /// The record in a folder.
    pub fn in_folder(folder: &Path) -> Self {
        RenewalRecord {
            path: folder.join(RENEWAL_RECORD_FILE),
        }
    }

    /// The record's full path, for messages to the owner (Go:
    /// `renewalRecordPath`).
    pub fn shown_path(&self) -> String {
        std::path::absolute(&self.path)
            .unwrap_or_else(|_| self.path.clone())
            .display()
            .to_string()
    }

    /// Reads the record. The second answer is true when a file is there and
    /// is not a record this program can read: damaged, too large, or held
    /// by another program (Go: `readRenewalRecord`).
    pub fn read(&self) -> (Vec<RenewalNote>, bool) {
        let file = match std::fs::File::open(&self.path) {
            Ok(file) => file,
            Err(why) => return (Vec::new(), why.kind() != std::io::ErrorKind::NotFound),
        };
        let mut raw = Vec::new();
        let read = file
            .take(RENEWAL_RECORD_MAX_SIZE as u64 + 1)
            .read_to_end(&mut raw);
        match (read, read_renewal_notes(&raw)) {
            (Ok(_), Some(notes)) => (notes, false),
            _ => (Vec::new(), true),
        }
    }

    /// The notes in the record. A record that is missing or cannot be read
    /// gives none: the reminder is a convenience, and must never stand
    /// between an owner and their wallet (Go: `loadRenewalNotes`).
    pub fn notes(&self) -> Vec<RenewalNote> {
        self.read().0
    }

    /// Writes the record: the newest notes, within its limits. It is
    /// written under another name first and then put in place, so that a
    /// failure half-way leaves the old record whole (Go:
    /// `saveRenewalNotes`).
    pub fn save(&self, notes: Vec<RenewalNote>) -> std::io::Result<()> {
        let Some(text) = renewal_record_text(notes) else {
            return match std::fs::remove_file(&self.path) {
                Err(why) if why.kind() != std::io::ErrorKind::NotFound => Err(why),
                _ => Ok(()),
            };
        };
        write_private_whole(&self.path, text.as_bytes())
    }

    /// Writes down that these transfers, each paying `fee_units`, were sent
    /// for this address at `now` (Go: `noteRenewalSent`).
    ///
    /// A record that is there and cannot be read is not written over. It is
    /// set aside under another name first, so that nothing is thrown away
    /// without a trace; if it cannot be set aside, nothing is written and
    /// the error says so.
    pub fn note_sent(
        &self,
        address: &str,
        transfers: &[Transaction],
        fee_units: i64,
        now: i64,
    ) -> Result<(), String> {
        let Some(note) = RenewalNote::of_sending(address, transfers, fee_units, now) else {
            return Ok(());
        };
        let (earlier, unreadable) = self.read();
        if unreadable {
            let aside = with_ending(&self.path, ".unreadable");
            std::fs::rename(&self.path, &aside).map_err(|why| {
                format!(
                    "the record that is there cannot be read, and could not be set aside as {}: {why}",
                    aside.file_name().unwrap_or_default().to_string_lossy()
                )
            })?;
        }
        self.save(notes_after_sending(earlier, note, now))
            .map_err(|why| why.to_string())
    }

    /// The renewals of an address that have not gone through (see
    /// `cvn_core::renewals::renewals_not_gone_through`). It reads the
    /// record and never changes it.
    pub fn not_gone_through(
        &self,
        address: &str,
        unspent: &[SpendableCoin],
        now: i64,
    ) -> RenewalWaiting {
        renewals_not_gone_through(&self.notes(), address, unspent, now)
    }
}
