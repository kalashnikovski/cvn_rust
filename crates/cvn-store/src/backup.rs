//! Backups of the chain file (Go: `backup.go`).
//!
//! The chain is one file. A node that loses it downloads the chain again
//! from the others, so on a network with other nodes a backup only saves
//! time. It matters when there are no others: a network of one machine, or a
//! fault that takes every node at once.
//!
//! Copying the file while the node runs does not make a backup. The node may
//! be half-way through writing, and the copy then holds part of one state and
//! part of another. So the node makes its own:
//!
//! - A snapshot is taken through the database itself
//!   ([`StoredChain::snapshot_to`]), which gives the file exactly as it
//!   stood at one moment, however much is being written.
//! - Every snapshot is checked before it is kept
//!   ([`check_chain_file`](crate::check::check_chain_file)). A snapshot that
//!   fails is thrown away and the fault is reported.
//! - One is made a day, and the newest seven are kept.
//!
//! The check of a file, by hand, is in `check.rs`. The full check, which
//! works the whole chain out again from the file's blocks, is in
//! `replay.rs`; it is given to a backup first when one is put back
//! ([`restore_backup`]), with the node stopped, keeping the file it
//! replaces.
//!
//! A backup is a copy of public data. It holds no private key.
//!
//! A backup made by one program cannot be read by the other: the Go
//! program's chain file is a bbolt file and this one is a redb file.

use std::ffi::OsString;
use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use cvn_core::amount::format_units;
use cvn_core::hash::sha256_hex_of_reader;
use cvn_core::network::Network;
use cvn_core::pow::RandomX;

use crate::StoredChain;
use crate::check::{FileReport, check_chain_file};
use crate::replay::{ProofsAhead, replay_chain_file};

/// The folder a network's backups are kept in, beside its chain file.
pub const BACKUP_FOLDER: &str = "backups";

const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// A moment taken apart: year, month, day, hour, minute, second.
fn calendar(seconds: i64) -> (i64, i64, i64, i64, i64, i64) {
    let days = seconds.div_euclid(86_400);
    let in_day = seconds.rem_euclid(86_400);
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_shifted + 2) / 5 + 1;
    let month = if month_shifted < 10 {
        month_shifted + 3
    } else {
        month_shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (
        year,
        month,
        day,
        in_day / 3600,
        in_day / 60 % 60,
        in_day % 60,
    )
}

/// A moment as Go's `20060102-150405` writes it. `seconds` is seconds since
/// 1970, and the time written is UTC.
pub fn utc_stamp(seconds: i64) -> String {
    let (year, month, day, hour, minute, second) = calendar(seconds);
    format!("{year:04}{month:02}{day:02}-{hour:02}{minute:02}{second:02}")
}

impl FileReport {
    /// What a file that passed its check holds, as a sentence (Go:
    /// `chainFileReport.String()`). Go writes the newest block's time in the
    /// machine's own time; the Rust program does not know the machine's
    /// distance from UTC by itself, so it is handed in, in seconds east of
    /// UTC.
    pub fn sentence(&self, east_of_utc: i64) -> String {
        let set_aside = if self.set_aside_units > 0 {
            format!(
                " (of which {} CVN set aside at a seven-year date)",
                format_units(self.set_aside_units)
            )
        } else {
            String::new()
        };
        let (year, month, day, hour, minute, _) = calendar(self.tip_time.wrapping_add(east_of_utc));
        format!(
            "block #{} ({day} {} {year:04} {hour:02}:{minute:02}), {} CVN held by addresses{set_aside}, {} CVN in the vault",
            self.height,
            MONTHS[(month - 1) as usize],
            format_units(self.coins_units),
            format_units(self.vault_units)
        )
    }
}

/// What every backup of this network's chain is called, before the block
/// number: the chain file's name without `.db`, and `_block` (Go:
/// `backupNamePrefix`, "cvn_devnet_block").
pub fn backup_name_prefix(chain_file: &Path) -> String {
    let name = chain_file
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!("{}_block", name.strip_suffix(".db").unwrap_or(&name))
}

/// What a backup of the chain at `height`, made at `made` (seconds since
/// 1970, UTC), is called: the prefix, the height as eight digits, and the
/// time (Go: `"%s%08d_%s.db"`).
pub fn backup_file_name(chain_file: &Path, height: i64, made: i64) -> String {
    format!(
        "{}{height:08}_{}.db",
        backup_name_prefix(chain_file),
        utc_stamp(made)
    )
}

/// The folder this network's backups are kept in (Go: `backupDirectory`).
pub fn backup_directory(chain_file: &Path) -> PathBuf {
    chain_file
        .parent()
        .unwrap_or_else(|| Path::new(""))
        .join(BACKUP_FOLDER)
}

/// This network's backups in the folder, newest first by the time the file
/// was last changed. Folders, and files that lack the prefix or the `.db`
/// ending, are passed over; a folder that cannot be read gives none.
///
/// Go: `sort.Slice`, which does not keep the order of two files changed at
/// the same moment. Here they stay in the order of their names, which is
/// the order Go reads a folder in.
pub fn list_backups(directory: &Path, chain_file: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return Vec::new();
    };
    let Ok(mut entries) = entries.collect::<Result<Vec<_>, _>>() else {
        return Vec::new();
    };
    entries.sort_by_key(|entry| entry.file_name());
    let prefix = backup_name_prefix(chain_file);
    let mut found: Vec<(PathBuf, SystemTime)> = Vec::new();
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
        if is_folder || !name.starts_with(&prefix) || !name.ends_with(".db") {
            continue;
        }
        if let Ok(made) = entry.metadata().and_then(|info| info.modified()) {
            found.push((directory.join(&name), made));
        }
    }
    found.sort_by_key(|found| std::cmp::Reverse(found.1));
    found.into_iter().map(|(path, _)| path).collect()
}

/// Takes a snapshot of the running node's chain into the folder, checks it,
/// and keeps the newest `keep` backups. It returns the new file and what
/// the check found in it. `now_utc` is the time to write in the file's name,
/// in seconds since 1970.
///
/// Every step and every sentence is the Go program's (`writeBackup`). Where
/// a sentence carries the text of the system's own error, it is Rust's text
/// and not Go's.
pub fn write_backup(
    chain: &StoredChain,
    chain_file: &Path,
    directory: &Path,
    keep: usize,
    now_utc: i64,
) -> Result<(PathBuf, FileReport), String> {
    write_backup_by(chain, chain_file, directory, keep, now_utc, &|to| {
        chain.snapshot_to(to)
    })
}

/// The same, with `snapshot` writing the chain's snapshot to the file it is
/// given. It is given so that a test can have it fail.
fn write_backup_by(
    chain: &StoredChain,
    chain_file: &Path,
    directory: &Path,
    keep: usize,
    now_utc: i64,
    snapshot: &dyn Fn(&Path) -> Result<(), crate::FileFault>,
) -> Result<(PathBuf, FileReport), String> {
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    // Written under another name first: a file with a backup's name is
    // always a whole, checked backup, even if the power fails half-way.
    let prefix = backup_name_prefix(chain_file);
    let partial = directory.join(format!("{prefix}.writing"));
    made_new(&partial).map_err(|error| error.to_string())?;
    if let Err(fault) = snapshot(&partial) {
        let _ = std::fs::remove_file(&partial);
        return Err(format!("the snapshot could not be written: {}", fault.0));
    }
    let network = chain.network();
    let report = match check_chain_file(&partial, network, Some(&network.genesis_block().hash)) {
        Ok(report) => report,
        Err(error) => {
            let _ = std::fs::remove_file(&partial);
            return Err(format!(
                "the snapshot did not pass its check and was not kept: {error}"
            ));
        }
    };
    let last = directory.join(backup_file_name(chain_file, report.height, now_utc));
    if let Err(error) = std::fs::rename(&partial, &last) {
        let _ = std::fs::remove_file(&partial);
        return Err(error.to_string());
    }
    if keep > 0 {
        for (place, old) in list_backups(directory, chain_file).into_iter().enumerate() {
            if place >= keep && old != last {
                let _ = std::fs::remove_file(old);
            }
        }
    }
    Ok((last, report))
}

/// Whether the newest backup in the folder is older than the interval, or
/// there is none. Going by the files and not by a timer means a node that is
/// restarted often still makes one a day and no more. A file dated after
/// `now` is not older than anything.
pub fn backup_is_due(
    directory: &Path,
    chain_file: &Path,
    every: Duration,
    now: SystemTime,
) -> bool {
    let backups = list_backups(directory, chain_file);
    let Some(newest) = backups.first() else {
        return true;
    };
    match std::fs::metadata(newest).and_then(|info| info.modified()) {
        Err(_) => true,
        Ok(made) => now.duration_since(made).is_ok_and(|age| age >= every),
    }
}

/// Whether a node has this network's chain file open. Opening it fails while
/// one does. A file that is not there is not held.
///
/// Go opens the file for writing and waits two seconds, and takes a
/// timeout to mean "held". The database library here refuses at once, and
/// that is taken to mean "held". The file is opened for reading only, so
/// nothing in it can be changed by the asking.
pub fn chain_file_is_held(chain_file: &Path) -> bool {
    if std::fs::metadata(chain_file).is_err() {
        return false;
    }
    matches!(
        redb::ReadOnlyDatabase::open(chain_file),
        Err(redb::DatabaseError::DatabaseAlreadyOpen)
    )
}

/// The SHA-256 of a file's contents, in hex.
pub fn file_sha256(path: &Path) -> std::io::Result<String> {
    sha256_hex_of_reader(std::fs::File::open(path)?)
}

/// Copies a file, writing the copy to the disk before it returns. The copy
/// is a new file: what lay at `to` is taken away first (`made_new`).
pub fn copy_file(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut source = std::fs::File::open(from)?;
    let mut target = made_new(to)?;
    std::io::copy(&mut source, &mut target)?;
    target.sync_all()
}

/// A new, empty file at `path`, open to be written. What lay there is taken
/// away first, the name and not what it leads to, and the file is then made
/// as one that must not be there yet.
///
/// The working files of a backup and of a restore were opened to be emptied
/// and written, and a link or a second name of another file lying under
/// that name was written through, over the file it leads to (the third
/// round of outside review, part R13, N-16). Made new, a file cannot be
/// one: a link put there in the moment between is refused, as a file that
/// is there already, and not followed, on every system this program runs
/// on.
fn made_new(path: &Path) -> std::io::Result<std::fs::File> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    OpenOptions::new().write(true).create_new(true).open(path)
}

/// `chain_file` with `suffix` after its name.
pub fn beside(chain_file: &Path, suffix: &str) -> PathBuf {
    let mut name: OsString = chain_file.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// What a restore that was cut off between its two moves left behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CutOffRestore {
    /// The name of the working copy that lies beside the chain file's
    /// place: the backup, copied, and checked unless the restore was cut
    /// off while the check ran.
    pub working_copy: String,
    /// The name of the chain file that was set aside, the newest if there
    /// are several, when one lies there.
    pub set_aside: Option<String>,
}

/// Whether a restore of `chain_file` was cut off in the instant between
/// setting the chain file aside and moving the backup into its place, or,
/// where there was no chain file, while the backup's copy was checked:
/// there is no chain file, and the restore's working copy lies beside its
/// place.
///
/// A node that finds no chain file begins a new chain, and so did one
/// started in such a folder, with the whole chain lying beside it under two
/// other names (the second outside review, part 3, F-02, the part left
/// then; the Go program does the same). A node asks this before it opens
/// its file.
///
/// A file set aside with no working copy beside it is not such a folder: a
/// restore that was finished leaves one too, and its owner may since have
/// moved the chain file away on purpose.
pub fn restore_cut_off(chain_file: &Path) -> Option<CutOffRestore> {
    if std::fs::metadata(chain_file).is_ok() {
        return None;
    }
    let working = beside(chain_file, ".restoring");
    if !std::fs::metadata(&working).is_ok_and(|file| file.is_file()) {
        return None;
    }
    let name_of = |path: &Path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let aside_start = format!("{}.replaced-", name_of(chain_file));
    let folder = match chain_file.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };
    // The names carry the day and the time, so the last in order is the
    // newest.
    let set_aside = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|file| file.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(&aside_start))
        .max();
    Some(CutOffRestore {
        working_copy: name_of(&working),
        set_aside,
    })
}

/// Whether two paths lead to one file. It is told by the file itself and
/// not by how its name is written, as Go tells it (`os.SameFile`), so two
/// names of one file made as a hard link are found out (part 3, F-04). A
/// path that leads to nothing is the same file as nothing.
pub fn same_file(one: &Path, other: &Path) -> bool {
    match (file_itself(one), file_itself(other)) {
        (Some(one), Some(other)) => one == other,
        _ => false,
    }
}

/// What a file is known by on its disk whatever it is called: the disk, and
/// the file's number on it.
#[cfg(unix)]
fn file_itself(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let found = std::fs::metadata(path).ok()?;
    Some((found.dev(), found.ino()))
}

#[cfg(windows)]
fn file_itself(path: &Path) -> Option<(u64, u64)> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, GetFileInformationByHandle,
    };
    // The flag lets a folder be opened as well as a file.
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(path)
        .ok()?;
    // SAFETY: the handle is that of `file`, which is open until this ends,
    // and `found` is a whole record of the kind the call fills in, which is
    // read only when the call says it did.
    let found = unsafe {
        let mut found: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        if GetFileInformationByHandle(file.as_raw_handle(), &mut found) == 0 {
            return None;
        }
        found
    };
    Some((
        u64::from(found.dwVolumeSerialNumber),
        (u64::from(found.nFileIndexHigh) << 32) | u64::from(found.nFileIndexLow),
    ))
}

#[cfg(not(any(unix, windows)))]
fn file_itself(path: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(path).ok()
}

/// `suffix` if no file is called that beside the chain file, or else the
/// first of `suffix-2`, `suffix-3` and so on that none is called. The Go
/// program takes `suffix` whatever is there, and moves the chain file onto
/// it (part 3, F-01).
pub fn free_suffix(chain_file: &Path, suffix: &str) -> String {
    let taken = |suffix: &str| std::fs::symlink_metadata(beside(chain_file, suffix)).is_ok();
    if !taken(suffix) {
        return suffix.to_string();
    }
    (2u32..)
        .map(|number| format!("{suffix}-{number}"))
        .find(|suffix| !taken(suffix))
        .unwrap_or_else(|| suffix.to_string())
}

/// Puts a backup in place of this network's chain file. The node must be
/// stopped. The backup is first checked in full: the chain is worked out
/// again from its blocks and the file is held to the result
/// ([`replay_chain_file`]). A node started from a chain file trusts it, so
/// this is the one moment a file that was altered could do harm. The file the
/// backup replaces is kept beside it under another name, which is returned
/// (`None` when there was no file to replace).
///
/// `called` is how the chain file is named in what is said: the Go program
/// names it as it was started, by its name alone. `now` gives the time to
/// write in the name the old file is kept under, in seconds since 1970; it is
/// asked once the check is done, as the Go program asks its clock then.
///
/// Not as the Go program does (the second outside review, part 3, F-01 and
/// F-02): the copy is made and held to its fingerprint before the chain
/// file is moved; the old file is kept under a name no file bears; and a
/// backup that is the chain file itself, or lies where the working copy is
/// written, is refused. Nor (the third round of outside review, part R13,
/// N-09): the backup is read once, into the working copy, and that copy is
/// what is checked and put in place; a backup that bears a name a restore
/// clears away beside the chain file is refused.
#[allow(clippy::too_many_arguments)]
pub fn restore_backup(
    backup_path: &Path,
    chain_file: &Path,
    called: &str,
    network: &Network,
    want_first_block: Option<&str>,
    engine: &dyn RandomX,
    ahead: Option<&dyn ProofsAhead>,
    now: &dyn Fn() -> i64,
    say: &mut dyn FnMut(&str),
) -> Result<(FileReport, Option<String>), String> {
    restore_backup_watched(
        backup_path,
        chain_file,
        called,
        network,
        want_first_block,
        engine,
        ahead,
        now,
        say,
        &mut || {},
    )
}

/// [`restore_backup`], telling `before_the_move` when the backup's copy
/// lies beside the chain file and nothing has been moved yet. A test looks
/// at the folder then.
#[allow(clippy::too_many_arguments)]
pub fn restore_backup_watched(
    backup_path: &Path,
    chain_file: &Path,
    called: &str,
    network: &Network,
    want_first_block: Option<&str>,
    engine: &dyn RandomX,
    ahead: Option<&dyn ProofsAhead>,
    now: &dyn Fn() -> i64,
    say: &mut dyn FnMut(&str),
    before_the_move: &mut dyn FnMut(),
) -> Result<(FileReport, Option<String>), String> {
    let held = || format!("a node is running on {called}. Stop it first; nothing was changed");
    // A backup that is one of the files a restore itself writes or moves
    // is refused before anything is touched. The Go program empties a
    // backup named as the working copy (part 3, F-01).
    let partial = beside(chain_file, ".restoring");
    if same_file(backup_path, chain_file) {
        return Err(format!(
            "the backup named is this network's own chain file, {called}, so there is nothing to put back; nothing was changed"
        ));
    }
    if same_file(backup_path, &partial) {
        return Err(format!(
            "the backup is named {called}.restoring, the name a restore writes its working copy under, and restoring from it would empty it. Give the backup another name first; nothing was changed"
        ));
    }
    if let Some(name) = cleared_by_a_restore(backup_path, chain_file) {
        return Err(format!(
            "the backup is named {name}, a name a restore gives its own working files beside {called} and clears away, and restoring from it would remove it. Give the backup another name first; nothing was changed"
        ));
    }
    // Asked before the full check, which can take a long time, and again
    // after it.
    if chain_file_is_held(chain_file) {
        return Err(held());
    }
    // The backup is read once: it is copied beside the chain file, and the
    // copy is what is checked and what is put in place. It was read three
    // times, for its fingerprint, for the check and for the copy, and what
    // was checked and what went in were two readings of one file (the third
    // round of outside review, part R13, N-09). The copy is held to the
    // fingerprint it had before the check, and the backup to the size and
    // time of change it had before it was copied: a backup that something
    // writes to while it is restored is not put in place.
    let as_it_stands =
        || std::fs::metadata(backup_path).map(|found| (found.len(), found.modified().ok()));
    let copied = as_it_stands().and_then(|before| {
        copy_file(backup_path, &partial)?;
        Ok((before, file_sha256(&partial)?))
    });
    let (source_before, checked) = match copied {
        Ok(copied) => copied,
        Err(error) => {
            let _ = std::fs::remove_file(&partial);
            return Err(format!(
                "the backup could not be read, so nothing was changed. {error}"
            ));
        }
    };
    // What the check says of the copy, it says of the backup.
    let (copy_shown, backup_shown) = (
        partial.display().to_string(),
        backup_path.display().to_string(),
    );
    let replayed = replay_chain_file(
        &partial,
        chain_file,
        network,
        want_first_block,
        engine,
        ahead,
        now,
        say,
    )
    .map_err(|error| {
        format!(
            "the backup did not pass its check, so nothing was changed. {}",
            error.replace(&copy_shown, &backup_shown)
        )
    });
    let report = match replayed {
        Ok(report) => report,
        Err(error) => {
            let _ = std::fs::remove_file(&partial);
            return Err(error);
        }
    };
    // The clock is asked now, as the Go program asks its own.
    let stamp = utc_stamp(now());
    let unchanged = file_sha256(&partial).and_then(|copied| {
        if copied == checked && as_it_stands().ok() == Some(source_before) {
            Ok(())
        } else {
            Err(std::io::Error::other(
                "the backup file changed while it was being checked",
            ))
        }
    });
    if let Err(error) = unchanged {
        let _ = std::fs::remove_file(&partial);
        return Err(format!(
            "the backup could not be copied into place; the chain file is as it was: {error}"
        ));
    }
    before_the_move();
    let mut kept: Option<(String, PathBuf)> = None;
    if std::fs::metadata(chain_file).is_ok() {
        if chain_file_is_held(chain_file) {
            let _ = std::fs::remove_file(&partial);
            return Err(held());
        }
        let suffix = free_suffix(chain_file, &format!(".replaced-{stamp}"));
        let (shown, real) = (format!("{called}{suffix}"), beside(chain_file, &suffix));
        if let Err(error) = std::fs::rename(chain_file, &real) {
            let _ = std::fs::remove_file(&partial);
            return Err(format!(
                "the present chain file could not be set aside, so nothing was changed: {error}"
            ));
        }
        kept = Some((shown, real));
    }
    let set_aside = kept
        .as_ref()
        .map(|(shown, real)| (shown.as_str(), real.as_path()));
    put_in_place(&partial, chain_file, called, set_aside, &|from, to| {
        std::fs::rename(from, to)
    })?;
    Ok((report, kept.map(|(shown, _)| shown)))
}

/// The name of the file beside the chain file that `backup` is, where that
/// is one a restore clears away as its own: a copy the check makes of the
/// working copy (`<chain file>.restoring.checking-…`), or a full check's
/// scratch file (`<chain file>.fullcheck-…`). Told by the file itself and
/// not by how its name is written.
fn cleared_by_a_restore(backup: &Path, chain_file: &Path) -> Option<String> {
    let name = chain_file.file_name()?.to_string_lossy().into_owned();
    let folder = match chain_file.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let restores_own = [
        format!("{name}.restoring{}", crate::check::MENDED_COPY),
        format!("{name}.fullcheck-"),
    ];
    std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .find(|found| {
            restores_own.iter().any(|start| found.starts_with(start))
                && same_file(&beside(chain_file, &found[name.len()..]), backup)
        })
}

/// The second of a restore's two moves: the backup's copy takes the chain
/// file's name. If it cannot, the chain file that was set aside, named
/// `shown` where it lies at `real`, is moved back. `rename` moves a file;
/// it is given so that a test can have it fail.
fn put_in_place(
    partial: &Path,
    chain_file: &Path,
    called: &str,
    set_aside: Option<(&str, &Path)>,
    rename: &dyn Fn(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), String> {
    let Err(error) = rename(partial, chain_file) else {
        return Ok(());
    };
    // The working copy is removed only once the chain file is back under
    // its own name. While it lies there with no chain file beside it, a node
    // will not begin a new chain (`restore_cut_off`) and says where the real
    // one lies; removed first, it left nothing to stop that where the chain
    // file could not be moved back either (the third round of outside
    // review, part R13, N-08).
    if let Some((shown, real)) = set_aside
        && let Err(back) = rename(real, chain_file)
    {
        return Err(format!(
            "the backup could not be copied into place ({error}), and the chain file could not be put back under its own name ({back}). It is whole, and is now called {shown}: rename it to {called} before starting the node. The backup's copy lies beside it as {called}.restoring"
        ));
    }
    let _ = std::fs::remove_file(partial);
    Err(format!(
        "the backup could not be copied into place; the chain file is as it was: {error}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    // The third round of outside review, part R13, N-08: where neither of
    // the two moves could be made, the working copy was removed first. The
    // folder then held the chain under the name it was set aside by and
    // nothing else, which is what a finished restore leaves too, and a node
    // started there began an empty chain, with the real one lying beside it.
    #[test]
    fn a_restore_that_can_make_neither_move_leaves_what_stops_a_node_from_beginning_anew() {
        let folder = tempfile::tempdir().expect("a folder for the test");
        let chain_file = folder.path().join("cvn_devnet.db");
        let partial = beside(&chain_file, ".restoring");
        let aside = beside(&chain_file, ".replaced-20261215-101600");
        let shown = "cvn_devnet.db.replaced-20261215-101600";
        std::fs::write(&partial, b"the backup's copy").expect("written");
        std::fs::write(&aside, b"the chain").expect("written");
        let no_move = |_: &Path, _: &Path| -> std::io::Result<()> {
            Err(std::io::Error::other("the disk will not"))
        };

        let refusal = put_in_place(
            &partial,
            &chain_file,
            "cvn_devnet.db",
            Some((shown, &aside)),
            &no_move,
        )
        .expect_err("nothing could be moved");
        assert!(
            refusal.contains(&format!(
                "is now called {shown}: rename it to cvn_devnet.db"
            )),
            "{refusal}"
        );
        assert_eq!(
            restore_cut_off(&chain_file),
            Some(CutOffRestore {
                working_copy: "cvn_devnet.db.restoring".to_string(),
                set_aside: Some(shown.to_string()),
            }),
            "a node started here would begin an empty chain"
        );
        assert_eq!(std::fs::read(&aside).expect("the chain"), b"the chain");
        assert_eq!(
            std::fs::read(&partial).expect("the copy"),
            b"the backup's copy"
        );

        // Where the chain file could be moved back, the working copy goes:
        // the folder is as it was.
        let back_only = |from: &Path, to: &Path| -> std::io::Result<()> {
            if from == partial {
                return Err(std::io::Error::other("the disk will not"));
            }
            std::fs::rename(from, to)
        };
        let refusal = put_in_place(
            &partial,
            &chain_file,
            "cvn_devnet.db",
            Some((shown, &aside)),
            &back_only,
        )
        .expect_err("the copy could not be moved");
        assert!(refusal.ends_with("the disk will not"), "{refusal}");
        assert_eq!(std::fs::read(&chain_file).expect("the chain"), b"the chain");
        assert!(!partial.exists() && !aside.exists());

        // And where there was no chain file to set aside, the folder is as
        // it was too: with none.
        std::fs::write(&partial, b"the backup's copy").expect("written");
        let elsewhere = folder.path().join("elsewhere.db");
        let refusal = put_in_place(&partial, &elsewhere, "elsewhere.db", None, &no_move)
            .expect_err("the copy could not be moved");
        assert!(refusal.contains("the chain file is as it was"), "{refusal}");
        assert!(!partial.exists() && !elsewhere.exists());
    }

    /// What a file that must not be written through holds.
    const SOMEBODY_ELSES: &[u8] = b"a file of somebody else's, which no backup is to touch";

    /// A file of somebody else's, and `name` beside the chain file made a
    /// second name of it: by a link where this machine lets the test make
    /// one (Windows asks for rights a test may not have), and by a hard
    /// link otherwise. Which it is comes back with them.
    fn another_name_of_somebody_elses(
        folder: &Path,
        name: &Path,
        by_a_link: bool,
    ) -> Option<(PathBuf, &'static str)> {
        let elses = folder.join(format!("somebody-elses-{by_a_link}.txt"));
        std::fs::write(&elses, SOMEBODY_ELSES).expect("written");
        if !by_a_link {
            std::fs::hard_link(&elses, name).expect("a second name");
            return Some((elses, "a hard link"));
        }
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&elses, name);
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(&elses, name);
        #[cfg(not(any(unix, windows)))]
        let made: std::io::Result<()> = Err(std::io::Error::other("no links"));
        match made {
            Ok(()) => Some((elses, "a link")),
            Err(error) => {
                println!("no link could be made here ({error}): tried by a hard link alone");
                let _ = std::fs::remove_file(&elses);
                None
            }
        }
    }

    // The third round of outside review, part R13, N-16. The working files
    // of a backup and of a restore were opened to be emptied and written,
    // and a link or a second name already lying under that name was written
    // through, over the file it leads to. They are made new.
    #[test]
    fn a_copy_is_made_new_and_not_written_through_a_name_that_lies_there() {
        for by_a_link in [false, true] {
            let folder = tempfile::tempdir().expect("a folder for the test");
            let from = folder.path().join("backup.db");
            std::fs::write(&from, b"the backup").expect("written");
            let to = beside(&folder.path().join("cvn_devnet.db"), ".restoring");
            let Some((elses, kind)) = another_name_of_somebody_elses(folder.path(), &to, by_a_link)
            else {
                continue;
            };
            copy_file(&from, &to).expect("a copy");
            assert_eq!(
                std::fs::read(&to).expect("the copy"),
                b"the backup",
                "{kind}"
            );
            assert_eq!(
                std::fs::read(&elses).expect("somebody else's"),
                SOMEBODY_ELSES,
                "the copy was written through {kind}"
            );
        }
    }

    /// "M13" of the second outside review, part 3, F-05: a backup whose
    /// snapshot cannot be written leaves nothing behind under the name it
    /// was being written under. The test of it in `unnoticed_changes.rs`
    /// had the snapshot fail by holding that file open as a database, which
    /// no two may do at once. The file is made new now, and the one held
    /// open is not the one written (N-16), so the snapshot is had to fail
    /// here, after it has written a part.
    #[test]
    fn a_backup_whose_snapshot_fails_leaves_no_file_half_written() {
        let folder = tempfile::tempdir().expect("a folder for the test");
        let chain_file = folder.path().join("cvn_devnet.db");
        let chain = StoredChain::open(&chain_file, Network::devnet()).expect("a chain");
        let directory = folder.path().join(BACKUP_FOLDER);
        let half_written = |to: &Path| {
            std::fs::write(to, b"half a snapshot").expect("written");
            Err(crate::FileFault("the disk is full".to_string()))
        };
        let refusal = write_backup_by(&chain, &chain_file, &directory, 7, 0, &half_written)
            .expect_err("a backup was made");
        assert!(
            refusal.contains("the snapshot could not be written"),
            "it failed another way: {refusal}"
        );
        assert_eq!(
            std::fs::read_dir(&directory).expect("the folder").count(),
            0,
            "something was left in the folder"
        );
    }

    #[test]
    fn a_backup_is_written_new_and_not_through_a_name_that_lies_there() {
        for by_a_link in [false, true] {
            let folder = tempfile::tempdir().expect("a folder for the test");
            let chain_file = folder.path().join("cvn_devnet.db");
            let chain = StoredChain::open(&chain_file, Network::devnet()).expect("a chain");
            let directory = folder.path().join(BACKUP_FOLDER);
            std::fs::create_dir_all(&directory).expect("a folder for the backups");
            let partial = directory.join(format!("{}.writing", backup_name_prefix(&chain_file)));
            let Some((elses, kind)) =
                another_name_of_somebody_elses(folder.path(), &partial, by_a_link)
            else {
                continue;
            };
            let (made, report) =
                write_backup(&chain, &chain_file, &directory, 7, 1_765_800_000).expect("a backup");
            assert_eq!(report.height, 0);
            assert_eq!(
                std::fs::read(&elses).expect("somebody else's"),
                SOMEBODY_ELSES,
                "the backup was written through {kind}"
            );
            assert!(made.exists() && !partial.exists());
        }
    }
}
