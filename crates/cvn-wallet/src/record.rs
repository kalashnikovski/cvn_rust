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

/// Writes a file that only its owner may open (Go: `os.WriteFile(name,
/// data, 0600)`).
///
/// Go: on Windows the `0600` does nothing, and the file may be opened by
/// whoever may open its folder. Here Windows is asked for the same as
/// other systems (the second outside review, part 4, F-08; see
/// `PARITY.md`).
///
/// Who may open a file is settled when the file is made, so a file of
/// this name that is already there is taken away first.
pub(crate) fn write_private(path: &Path, text: &[u8]) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(why) if why.kind() != std::io::ErrorKind::NotFound => return Err(why),
        _ => {}
    }
    new_private_file(path)?.write_all(text)
}

/// Writes a new file that only its owner may open, and never over one
/// that is there: a file of this name is left as it is and the writing
/// fails (`std::io::ErrorKind::AlreadyExists`). For a key that has no
/// other copy yet (`cvn_sign new-key`).
pub fn write_new_private(path: &Path, text: &[u8]) -> std::io::Result<()> {
    new_private_file(path)?.write_all(text)
}

/// Makes a file that only its owner may open. There must be none of its
/// name: a file of this name, or a link, is left as it is and the making
/// fails (`std::io::ErrorKind::AlreadyExists`). The pool's node makes its
/// key for the paying command so (the fourth round of outside review,
/// part R14-2).
#[cfg(not(windows))]
pub fn new_private_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

/// Makes a file that only its owner may open. There must be none of its
/// name.
///
/// The file takes nothing from its folder, and has one line: its owner may
/// do everything. Rust's own library makes a file with what its folder
/// hands down and has no way to ask otherwise, so the system is asked
/// here.
#[cfg(windows)]
pub fn new_private_file(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::FromRawHandle;
    use windows_sys::Win32::Foundation::{GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::Storage::FileSystem::{CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL};

    /// `D:P`: nothing is taken from the folder. `(A;;FA;;;OW)`: the owner
    /// is allowed everything.
    const OWNER_ALONE: &str = "D:P(A;;FA;;;OW)";
    let wide = |text: &std::ffi::OsStr| -> Vec<u16> { text.encode_wide().chain([0]).collect() };
    let owner_alone = wide(std::ffi::OsStr::new(OWNER_ALONE));
    let name = wide(path.as_os_str());
    let mut descriptor = std::ptr::null_mut();
    // SAFETY: both texts end in a nought and outlive the calls, the place
    // the descriptor is written to is this function's own, the descriptor
    // is given back to the system once the file is made, and the handle is
    // handed to a `File` only if the system made one.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            owner_alone.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            std::ptr::null_mut(),
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let who_may_open = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let handle = CreateFileW(
            name.as_ptr(),
            GENERIC_WRITE,
            0,
            &who_may_open,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        let failed = std::io::Error::last_os_error();
        LocalFree(descriptor);
        if handle == INVALID_HANDLE_VALUE {
            return Err(failed);
        }
        Ok(std::fs::File::from_raw_handle(handle))
    }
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
