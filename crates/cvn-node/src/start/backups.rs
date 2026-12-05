//! Backups of the chain, as a node's owner meets them (Go: `runBackupCommand`
//! and `runBackupSchedule` in `backup.go`).
//!
//! `--check-backup FILE`, `--check-backup-fully FILE` and
//! `--restore-backup FILE` are commands: they say their piece and the
//! program ends. The schedule is part of a running node: after two minutes
//! it looks, and then every ten, whether a backup is due, and makes one if
//! the node is not changing its chain.
//!
//! The work itself is in `cvn_store::backup` and `cvn_store::replay`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cvn_core::network::Network;
use cvn_core::pow::RandomX;
use cvn_store::backup::{backup_directory, backup_is_due, restore_backup, write_backup};
use cvn_store::check::check_chain_file;
use cvn_store::replay::replay_chain_file;

use super::chosen::backup_settings;
use super::run::{Program, Running, SharedEngine};
use super::voice::Voice;
use crate::anchor_wait::argument_value;
use crate::built_in_miner::mining_threads;
use crate::keeper::Clock;
use crate::proofs::Proofs;

const WARNING: char = char::from_u32(0x26a0).unwrap();
const AS_PICTURE: char = char::from_u32(0xfe0f).unwrap();

/// How long a node that has started waits before it first looks whether a
/// backup is due.
pub const FIRST_BACKUP_LOOKED_FOR_AFTER: Duration = Duration::from_secs(2 * 60);
/// How long it waits between one look and the next.
pub const BACKUP_LOOKED_FOR_EVERY: Duration = Duration::from_secs(10 * 60);

/// The name of the thread the commands do their checking on. A fault in the
/// check is reported by the check, as the Go program reports it, and does
/// not end the program; the program ends on a fault in any thread but a few,
/// and this is one of them.
pub const CHECK_THREAD: &str = "backup check";

/// What the program ends with when a command falls over where nothing
/// catches the fault (Go: a panic ends the program with 2).
pub const ENDED_BY_A_FAULT: i32 = 2;

/// The chain file as the program reaches it and names it. The Go program
/// starts in its own folder and names the file by its name alone, so the
/// sentences that carry its name, and the names of the files made beside
/// it, show no folder. This does the same when the program was started in
/// the folder it works in, which is how it is run; otherwise (a test, a
/// program started from another place) the file is reached through the
/// folder.
pub fn chain_file_of(program: &Program, file: &str) -> PathBuf {
    if std::env::current_dir().is_ok_and(|here| here == program.folder) {
        PathBuf::from(file)
    } else {
        program.folder.join(file)
    }
}

/// Handles `--check-backup FILE`, `--check-backup-fully FILE` and
/// `--restore-backup FILE`, in that order, the first that is given. It gives
/// the program's answer if one of them was given, in which case the program
/// is done, and nothing otherwise.
///
/// `first_block_known` is whether this network's first block is known on
/// this machine yet (Go: `genesisKnown`, which is `anchorErr == nil`).
pub fn run_backup_command(
    program: &Program,
    network: &Network,
    database_file: &str,
    first_block_known: bool,
) -> Option<i32> {
    let args = &program.args;
    for option in ["--check-backup", "--check-backup-fully", "--restore-backup"] {
        if !argument_value(args, option).is_empty() {
            // Go: a fault in the check is caught by the check. It is made
            // on a thread that the program does not end on a fault in.
            return std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .name(CHECK_THREAD.to_string())
                    .spawn_scoped(scope, || {
                        command(program, network, database_file, first_block_known)
                    })
                    .ok()
                    .and_then(|thread| thread.join().ok())
                    // A command that fell over outside the full check,
                    // which catches its own faults, ends as a Go program
                    // that panics ends: with 2. The fault itself has been
                    // said by then, as Rust says it.
                    .unwrap_or(Some(ENDED_BY_A_FAULT))
            });
        }
    }
    None
}

fn command(
    program: &Program,
    network: &Network,
    database_file: &str,
    first_block_known: bool,
) -> Option<i32> {
    let voice = &program.voice;
    let args = &program.args;
    let east = voice.east_of_utc();
    let want_first_block = first_block_known.then(|| network.genesis_block().hash);
    let want = want_first_block.as_deref();
    // The full check works its proofs of work out as a node catching up
    // does: a few blocks' together, on as many cores as mining may use
    // (`--threads`), and each kept, so that a block judged twice is worked
    // out once. The Go program's check has the second of these and not the
    // first, which its RandomX does not need. The threads that work proofs
    // out bear the check's name, so that a fault in one is reported by the
    // check and does not end the program.
    let proofs = Proofs::new(
        Box::new(SharedEngine(Arc::clone(&program.engine))),
        mining_threads(args, program.cores),
    )
    .with_workers_named(CHECK_THREAD);
    let engine: &dyn RandomX = &proofs;
    let clock = || program.clock.unix();
    let mut say = |line: &str| voice.print(line);

    let path = argument_value(args, "--check-backup");
    if !path.is_empty() {
        let report = match check_chain_file(&path, network, want) {
            Ok(report) => report,
            Err(error) => {
                voice.print(&format!("🚨 NOT USABLE. {error}"));
                return Some(1);
            }
        };
        voice.print(&format!(
            "✅ This file is a whole chain of the {} network: {}.",
            network.name,
            report.sentence(east)
        ));
        if !first_block_known {
            voice.print("   Its first block was not compared with the network's, which is not known on this machine yet.");
        }
        return Some(0);
    }
    let path = argument_value(args, "--check-backup-fully");
    if !path.is_empty() {
        voice.print("Working the chain out again from the file's blocks. Every block's proof of work is repeated, so this takes a while on a long chain.");
        let chain_file = chain_file_of(program, database_file);
        let report = match replay_chain_file(
            std::path::Path::new(&path),
            &chain_file,
            network,
            want,
            engine,
            Some(&proofs),
            &clock,
            &mut say,
        ) {
            Ok(report) => report,
            Err(error) => {
                voice.print(&format!("🚨 NOT USABLE. {error}"));
                return Some(1);
            }
        };
        voice.print(&format!(
            "✅ This file is a whole chain of the {} network, and its coins and records are what its blocks make them: {}.",
            network.name,
            report.sentence(east)
        ));
        return Some(0);
    }
    let path = argument_value(args, "--restore-backup");
    if !path.is_empty() {
        voice.print("Checking the backup in full before anything is changed: the chain is worked out again from its blocks. This takes a while on a long chain.");
        let chain_file = chain_file_of(program, database_file);
        let (report, kept) = match restore_backup(
            std::path::Path::new(&path),
            &chain_file,
            database_file,
            network,
            want,
            engine,
            Some(&proofs),
            &clock,
            &mut say,
        ) {
            Ok(done) => done,
            Err(error) => {
                voice.print(&format!("🚨 {error}"));
                return Some(1);
            }
        };
        voice.print(&format!(
            "✅ Restored {database_file} from the backup: {}.",
            report.sentence(east)
        ));
        if let Some(kept) = kept {
            voice.print(&format!(
                "   The file it replaced was kept as {kept}. Delete it once you are sure."
            ));
        }
        voice.print("   Start the node as usual. It will fetch any later blocks from the network.");
        return Some(0);
    }
    None
}

/// Makes a backup whenever one is due, for as long as the node runs. It
/// waits while the chain is being changed by a download (Go:
/// `runBackupSchedule`).
pub struct BackupSchedule {
    chain_file: PathBuf,
    directory: PathBuf,
    every: Duration,
    keep: usize,
    voice: Arc<Voice>,
}

impl BackupSchedule {
    /// The schedule of a node started with this program's options: one
    /// backup every `--backup-hours` hours, keeping the newest
    /// `--backup-keep`, and none at all for `--no-backups` (Go:
    /// `backupSettings`, read where the schedule is started).
    pub fn for_node(program: &Program, database_file: &str) -> Option<Self> {
        let (hours, keep) = backup_settings(&program.args)?;
        Some(Self::new(program, database_file, hours, keep))
    }

    /// How long after the newest backup another is due.
    pub fn every(&self) -> Duration {
        self.every
    }

    /// How many backups are kept.
    pub fn keep(&self) -> usize {
        self.keep
    }

    /// A schedule of one backup every `hours` hours, keeping the newest
    /// `keep` (what `backup_settings` gives).
    pub fn new(program: &Program, database_file: &str, hours: i64, keep: i64) -> Self {
        let chain_file = chain_file_of(program, database_file);
        BackupSchedule {
            directory: backup_directory(&chain_file),
            chain_file,
            every: Duration::from_secs(u64::try_from(hours).unwrap_or(0).saturating_mul(3600)),
            keep: usize::try_from(keep).unwrap_or(usize::MAX),
            voice: Arc::clone(&program.voice),
        }
    }

    /// One look, at the moment `now_nanos` (nanoseconds since 1970). If a
    /// backup is due and the node is not changing its chain, one is made
    /// and the owner is told; the line told is given back.
    ///
    /// Whether one is due is judged as finely as the Go program judges it,
    /// which holds `time.Now()` against the time the newest backup was last
    /// changed: a look comes a day after the last backup to within a
    /// second, and judged by whole seconds it would often be found a
    /// fraction too early and put off by ten minutes. The time in the new
    /// backup's name is that moment's second.
    pub fn round(&self, running: &Running, now_nanos: i64) -> Option<String> {
        let keeper = &running.node.keeper;
        if !backup_is_due(
            &self.directory,
            &self.chain_file,
            self.every,
            system_time_of_nanos(now_nanos),
        ) || keeper.is_changing()
        {
            return None;
        }
        let now = now_nanos.div_euclid(1_000_000_000);
        let made = keeper.with_chain(|chain| {
            write_backup(chain, &self.chain_file, &self.directory, self.keep, now)
        });
        let line = match made {
            Err(error) => format!("{WARNING}{AS_PICTURE} [BACKUP] No backup was made: {error}"),
            Ok((path, report)) => format!(
                "💾 [BACKUP] The chain up to block #{} was saved and checked: {}",
                report.height,
                path.display()
            ),
        };
        self.voice.announce(&line);
        Some(line)
    }

    /// Looks as the Go program does: after two minutes, and then every ten,
    /// for as long as the node runs.
    pub fn keep_looking(&self, running: &Running, clock: &dyn Clock) -> ! {
        std::thread::sleep(FIRST_BACKUP_LOOKED_FOR_AFTER);
        loop {
            self.round(running, clock.unix_nanos());
            std::thread::sleep(BACKUP_LOOKED_FOR_EVERY);
        }
    }
}

/// A moment given in nanoseconds since 1970, as the machine writes the time
/// a file was last changed.
pub fn system_time_of_nanos(nanos: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_nanos(nanos.max(0) as u64)
}
