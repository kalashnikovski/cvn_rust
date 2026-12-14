//! Copies of the pool's record.
//!
//! The pool's record is one file, and the only place that says what each
//! address is owed for work it has done. A node that loses its chain
//! downloads it again; a pool that loses its record cannot ask anybody. So
//! the pool keeps copies of it, made the way a node makes backups of its
//! chain, and in the same folder:
//!
//!   - A snapshot is taken through the database itself, which gives the
//!     record exactly as it stood at one moment. Copying the file while the
//!     pool runs would not.
//!   - Every snapshot is checked before it is kept
//!     ([`check_record_file`]): all of it can be read, and it adds up. A
//!     snapshot that fails is not kept as a copy, and the fault is
//!     reported.
//!   - A copy is named after the moment it was made, in universal time,
//!     with a number for copies made within one second:
//!     `pool_devnet_20261124-101500-00.db`. The names alone put the copies
//!     in order, whatever the file system says of when each was written.
//!
//! A copy is the record as it stood when the copy was made. Put back
//! later, it knows nothing of what happened since. A copy holds no key. It
//! holds what the pool's page shows.
//!
//! The steps are the Go program's (`node/pool_backup.go`), but for the
//! putting back, which is done as this program puts back a chain file
//! ([`restore_backup`]).

use std::path::{Path, PathBuf};

use cvn_store::backup::{
    beside, chain_file_is_held, copy_file, file_sha256, free_suffix, same_file, utc_stamp,
};
use redb::{Database, ReadableDatabase, ReadableTable, TableHandle};

use crate::check::{Report, check_record_file};
use crate::{META, PoolRecord, READ_TO, TABLES};

/// How often a copy is made, in seconds, and how many are kept.
pub const BACKUP_EVERY_SECONDS: i64 = 3_600;
pub const BACKUPS_KEPT: usize = 48;

/// What every copy of a pool's record is called, before the time it was
/// made: `pool_devnet_` for the record `pool_devnet.db`.
pub fn backup_name_prefix(record_file: &Path) -> String {
    let stem = record_file
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!("{stem}_")
}

/// The copies of this record in the folder, newest first.
pub fn list_backups(directory: &Path, record_file: &Path) -> Vec<PathBuf> {
    let prefix = backup_name_prefix(record_file);
    let mut names: Vec<String> = std::fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| !entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(&prefix) && name.ends_with(".db"))
        .collect();
    names.sort_by(|one, other| other.cmp(one));
    names.into_iter().map(|name| directory.join(name)).collect()
}

/// When a copy was made, by its name, in seconds since 1970. A name that
/// bears no moment says nothing.
pub fn backup_made(path: &Path, record_file: &Path) -> Option<i64> {
    let name = path.file_name()?.to_string_lossy().into_owned();
    let stamp = name
        .strip_prefix(&backup_name_prefix(record_file))?
        .get(..15)?;
    let number = |from: usize, to: usize| -> Option<i64> {
        let digits = stamp.get(from..to)?;
        digits
            .bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| digits.parse().ok())?
    };
    let (year, month, day) = (number(0, 4)?, number(4, 6)?, number(6, 8)?);
    let (hour, minute, second) = (number(9, 11)?, number(11, 13)?, number(13, 15)?);
    // The days from 1970 to a day of the calendar.
    let year_shifted = year - i64::from(month <= 2);
    let era = year_shifted.div_euclid(400);
    let year_of_era = year_shifted.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    let seconds = days * 86_400 + hour * 3_600 + minute * 60 + second;
    // A thirteenth month or a sixty-first minute is no moment.
    (utc_stamp(seconds) == stamp).then_some(seconds)
}

/// Whether the newest copy in the folder is older than the interval, or
/// there is none. Going by the names and not by a timer means a pool that
/// is restarted often still makes one an hour and no more.
pub fn backup_is_due(directory: &Path, record_file: &Path, every_seconds: i64, now: i64) -> bool {
    match list_backups(directory, record_file).first() {
        None => true,
        Some(newest) => match backup_made(newest, record_file) {
            None => true,
            Some(made) => now.saturating_sub(made) >= every_seconds,
        },
    }
}

impl PoolRecord {
    /// Takes a snapshot of the record into the folder, checks it, and keeps
    /// the newest `keep` copies. It returns the new file and what the check
    /// found in it. `now_utc` is the time to write in the file's name, in
    /// seconds since 1970.
    ///
    /// A snapshot that does not pass its check is kept under a name that
    /// says what it is, `pool_devnet_failed-check`: a record that does not
    /// add up is something its operator will want to look at.
    pub fn write_backup(
        &self,
        directory: &Path,
        keep: usize,
        now_utc: i64,
    ) -> Result<(PathBuf, Report), String> {
        std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        // The shares in memory alone go into the copy too. Where they
        // cannot be written, the copy is made without them.
        let _ = self.write_shares();
        let prefix = backup_name_prefix(&self.path);
        // Written under another name first: a file with a copy's name is
        // always a whole, checked copy, even if the power fails half-way.
        let partial = directory.join(format!("{prefix}writing"));
        if let Err(error) = self.snapshot_to(&partial) {
            let _ = std::fs::remove_file(&partial);
            return Err(format!("the snapshot could not be written: {error}"));
        }
        let report = match check_record_file(&partial) {
            Ok(report) => report,
            Err(error) => {
                let failed = directory.join(format!("{prefix}failed-check"));
                let _ = std::fs::remove_file(&failed);
                if std::fs::rename(&partial, &failed).is_err() {
                    let _ = std::fs::remove_file(&partial);
                }
                return Err(format!(
                    "the snapshot did not pass its check and was not kept as a copy: {error}"
                ));
            }
        };
        let made = utc_stamp(now_utc);
        // The Go program takes the hundredth name whatever is there, and
        // moves the new copy onto the copy that bears it.
        let Some(last) = (0..100)
            .map(|number| directory.join(format!("{prefix}{made}-{number:02}.db")))
            .find(|name| std::fs::symlink_metadata(name).is_err())
        else {
            let _ = std::fs::remove_file(&partial);
            return Err(
                "a hundred copies were made in this one second, and no more can be named"
                    .to_string(),
            );
        };
        if let Err(error) = std::fs::rename(&partial, &last) {
            let _ = std::fs::remove_file(&partial);
            return Err(error.to_string());
        }
        // One that cannot be removed just now, because another program is
        // reading it, is left for the next time.
        if keep > 0 {
            for (place, old) in list_backups(directory, &self.path).into_iter().enumerate() {
                if place >= keep && old != last {
                    let _ = std::fs::remove_file(old);
                }
            }
        }
        Ok((last, report))
    }

    /// Writes the record as it stands at one moment to a new file at `to`,
    /// whatever is being written meanwhile. A file already there is emptied
    /// first.
    fn snapshot_to(&self, to: &Path) -> Result<(), String> {
        let said = |error: &dyn std::fmt::Display| error.to_string();
        let reading = self.database.begin_read().map_err(|error| said(&error))?;
        // A file of no length is a new database to redb.
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(to)
            .map_err(|error| said(&error))?;
        let copy = Database::create(to).map_err(|error| said(&error))?;
        let copied = (|| -> Result<(), redb::Error> {
            let writing = copy.begin_write()?;
            for table in TABLES {
                let from = reading.open_table(table)?;
                let mut into = writing.open_table(table)?;
                for entry in from.iter()? {
                    let (key, value) = entry?;
                    // A copy does not say how far the chain had been read.
                    // A pool that is given it back reads the chain again
                    // from the copy's first block, so that a payment made
                    // after the copy cannot be skipped.
                    if table.name() == META.name() && key.value() == READ_TO {
                        continue;
                    }
                    into.insert(key.value(), value.value())?;
                }
            }
            writing.commit()?;
            Ok(())
        })();
        copied.map_err(|error| said(&error))
    }
}

/// Takes out of a record's file the height to which the chain had been
/// read for the pool's own transfers (see [`crate::chain`]).
fn forget_how_far_read_in(path: &Path) -> Result<(), redb::Error> {
    let database = Database::open(path)?;
    let writing = database.begin_write()?;
    writing.open_table(META)?.remove(READ_TO)?;
    writing.commit()?;
    Ok(())
}

/// Puts a copy in place of a pool's record. The pool must be stopped. The
/// copy is checked first; the file it replaces is kept beside it under
/// another name, and that name is returned (`None` when there was no file
/// to replace). `now` is the time to write in that name, in seconds since
/// 1970.
///
/// Not as the Go program does. It moves the record away and then copies,
/// so a restore ended during the copy leaves no record, and the pool that
/// starts next begins an empty one. Here the copy is made beside the record
/// and held to the fingerprint of the file that was checked before the
/// record is moved; the old record is kept under a name no file bears (the
/// Go program moves it onto whatever bears the name of that second); and a
/// copy that is the record itself, or lies where the working copy is
/// written, is refused. These are the mends of the chain's restore (the
/// second outside review, part 3, F-01 and F-02).
pub fn restore_backup(
    backup_path: &Path,
    record_file: &Path,
    now: i64,
) -> Result<(Report, Option<PathBuf>), String> {
    let called = record_file.display();
    let held = || format!("a pool is running on {called}. Stop it first; nothing was changed");
    let partial = beside(record_file, ".restoring");
    if same_file(backup_path, record_file) {
        return Err(format!(
            "the copy named is this pool's own record, {called}, so there is nothing to put back; nothing was changed"
        ));
    }
    if same_file(backup_path, &partial) {
        return Err(format!(
            "the copy is named {called}.restoring, the name a restore writes its working copy under, and restoring from it would empty it. Give the copy another name first; nothing was changed"
        ));
    }
    if chain_file_is_held(record_file) {
        return Err(held());
    }
    // The file is read again to copy it once it has been checked. Its
    // fingerprint is taken now and the copy is held to it, so that what
    // goes in is the very file that was checked.
    let checked = file_sha256(backup_path)
        .map_err(|error| format!("the copy could not be read, so nothing was changed. {error}"))?;
    let report = check_record_file(backup_path).map_err(|error| {
        format!("the copy did not pass its check, so nothing was changed. {error}")
    })?;
    let copied = copy_file(backup_path, &partial)
        .and_then(|()| file_sha256(&partial))
        .and_then(|copied| {
            if copied == checked {
                Ok(())
            } else {
                Err(std::io::Error::other(
                    "the copy changed while it was being checked",
                ))
            }
        });
    if let Err(error) = copied {
        let _ = std::fs::remove_file(&partial);
        return Err(format!(
            "the copy could not be put in place; the record is as it was: {error}"
        ));
    }
    // Whatever the copy says of how far the chain had been read is not
    // believed: the pool reads it again. A snapshot does not say, but a
    // record's own file, kept by hand and put back, does.
    if let Err(error) = forget_how_far_read_in(&partial) {
        let _ = std::fs::remove_file(&partial);
        return Err(format!(
            "the copy could not be made ready; the record is as it was: {error}"
        ));
    }
    let mut kept: Option<PathBuf> = None;
    if std::fs::metadata(record_file).is_ok() {
        if chain_file_is_held(record_file) {
            let _ = std::fs::remove_file(&partial);
            return Err(held());
        }
        let suffix = free_suffix(record_file, &format!(".replaced-{}", utc_stamp(now)));
        let aside = beside(record_file, &suffix);
        if let Err(error) = std::fs::rename(record_file, &aside) {
            let _ = std::fs::remove_file(&partial);
            return Err(format!(
                "the present record could not be set aside, so nothing was changed: {error}"
            ));
        }
        kept = Some(aside);
    }
    put_in_place(&partial, record_file, kept.as_deref(), &|from, to| {
        std::fs::rename(from, to)
    })?;
    Ok((report, kept))
}

/// The second of a restore's two moves: the working copy takes the record's
/// name. If it cannot, the record that was set aside is moved back.
/// `rename` moves a file; it is given so that a test can have it fail.
fn put_in_place(
    partial: &Path,
    record_file: &Path,
    kept: Option<&Path>,
    rename: &dyn Fn(&Path, &Path) -> std::io::Result<()>,
) -> Result<(), String> {
    let called = record_file.display();
    let Err(error) = rename(partial, record_file) else {
        return Ok(());
    };
    // The working copy is removed only once the record is back under its
    // own name. While it lies there with no record beside it, a pool will
    // not begin a new one (`restore_cut_off`); removed first, it left
    // nothing to stop that where the record could not be moved back
    // either (the third round of outside review, part R11, R-03).
    if let Some(aside) = kept
        && let Err(back) = rename(aside, record_file)
    {
        return Err(format!(
            "the copy could not be put in place ({error}), and the record could not be put back under its own name ({back}). It is whole, and is now called {}: rename it to {called} before starting the pool. The copy that was being put back lies beside it as {}",
            aside.display(),
            partial.display()
        ));
    }
    let _ = std::fs::remove_file(partial);
    Err(format!(
        "the copy could not be put in place; the record is as it was: {error}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    // The third round of outside review, part R11, R-03: where neither of
    // the two moves could be made, the working copy was removed first. The
    // folder then held the record under the name it was set aside by and
    // nothing else, which is what a finished restore leaves too, and a pool
    // started there began an empty record that owed nobody anything.
    #[test]
    fn a_restore_that_can_make_neither_move_leaves_what_stops_a_pool_from_beginning_anew() {
        let folder = tempfile::tempdir().expect("a folder for the test");
        let record_file = folder.path().join("pool_devnet.db");
        let partial = beside(&record_file, ".restoring");
        let aside = beside(&record_file, ".replaced-20261124-101600");
        std::fs::write(&partial, b"the copy").expect("written");
        std::fs::write(&aside, b"the record").expect("written");
        let no_move = |_: &Path, _: &Path| -> std::io::Result<()> {
            Err(std::io::Error::other("the disk will not"))
        };

        let refusal = put_in_place(&partial, &record_file, Some(&aside), &no_move)
            .expect_err("nothing could be moved");
        assert!(refusal.contains("rename it to"), "{refusal}");
        assert!(
            cvn_store::backup::restore_cut_off(&record_file).is_some(),
            "a pool started here would begin an empty record"
        );
        assert!(aside.exists());

        // Where the record could be moved back, the working copy goes: the
        // record is as it was.
        let back_only = |from: &Path, to: &Path| -> std::io::Result<()> {
            if from == partial {
                return Err(std::io::Error::other("the disk will not"));
            }
            std::fs::rename(from, to)
        };
        let refusal = put_in_place(&partial, &record_file, Some(&aside), &back_only)
            .expect_err("the copy could not be moved");
        assert!(refusal.ends_with("the disk will not"), "{refusal}");
        assert!(record_file.exists() && !partial.exists() && !aside.exists());
    }
}
