//! A node that runs a pool (Go: `startPool`, `runPoolSettler`,
//! `runPoolBackupSchedule` and `runPoolBackupCommand`).
//!
//! A pool is started with `--pool CVN_ADDRESS`. It hands out work and
//! checks it, and does not mine itself: a small server's processor is
//! better spent checking shares. Its miners connect to the network's port
//! for mining work and log in with their own addresses.
//!
//! Every fifteen seconds the pool looks at the blocks it found that have
//! waited long enough, reads the chain for transfers its own address sent
//! that its record does not know, and looks after the payments under way,
//! in that order. A copy of its record is made every hour, and soon after
//! a payment is sent or a transfer is taken into the record.
//!
//! `--check-pool-backup FILE` and `--restore-pool-backup FILE` are
//! commands: they say their piece and the program ends.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use cvn_core::amount::format_units;
use cvn_core::calendar::day_month_year;
use cvn_core::network::Network;
use cvn_pool::backup::{
    BACKUP_EVERY_SECONDS, BACKUPS_KEPT, backup_is_due, backup_made, restore_backup,
};
use cvn_pool::chain::{read_chain, settle};
use cvn_pool::check::check_record_file;
use cvn_pool::local::PAY_KEY_FILE;
use cvn_pool::pay::{Paying, Settings, Told};
use cvn_pool::work::ShareSettings;
use cvn_pool::{PoolRecord, SHARES_WRITTEN_WITHIN};
use cvn_store::backup::backup_directory;

use super::backups::chain_file_of;
use super::chosen::backup_settings;
use super::pool_pay::{pay_key_beside, start_pay_listener};
use super::run::{Program, Running};
use super::voice::Voice;
use crate::anchor_wait::argument_value;
use crate::pool_node::PoolNode;
use crate::pool_page::{PoolPages, PoolShown};
use crate::web::Serving;
use crate::work_server::{PoolSide, WorkSaid, WorkServer, WorkSettings};

const PICK: char = char::from_u32(0x26cf).unwrap();
const WARNING: char = char::from_u32(0x26a0).unwrap();
const AS_PICTURE: char = char::from_u32(0xfe0f).unwrap();
const KEY: char = char::from_u32(0x1f511).unwrap();

/// How often the pool looks at the blocks still waiting, at the chain and
/// at its payments (Go: `poolSettleEvery`).
pub const SETTLE_EVERY: Duration = Duration::from_secs(15);
/// How often it looks whether a copy of its record is due.
pub const BACKUP_LOOKED_FOR_EVERY: Duration = Duration::from_secs(60);
/// How long it waits before a copy that was asked for, so that what
/// follows a payment at once is in it too (Go: `poolBackupSettleFor`).
pub const BACKUP_SETTLE_FOR: Duration = Duration::from_secs(20);

/// Where a network's pool keeps its record: beside the chain (Go:
/// `poolLedgerPath`).
pub fn pool_record_file(program: &Program, network: &Network, database_file: &str) -> PathBuf {
    chain_file_of(program, database_file)
        .parent()
        .unwrap_or_else(|| Path::new(""))
        .join(format!("pool_{}.db", network.name))
}

/// How many blocks must stand on a block the pool found before it counts:
/// the number of its own blocks a node will never replace (Go:
/// `poolConfirmDepth`).
pub fn confirm_depth(network: &Network) -> i64 {
    match network.economics.reorg_limit_blocks {
        limit if limit > 0 => limit,
        _ => 100,
    }
}

/// Handles `--check-pool-backup FILE` and `--restore-pool-backup FILE`. It
/// gives the program's answer if one of them was given, in which case the
/// program is done, and nothing otherwise.
pub fn run_pool_backup_command(
    program: &Program,
    network: &Network,
    database_file: &str,
) -> Option<i32> {
    let voice = &program.voice;
    let args = &program.args;
    let record_file = pool_record_file(program, network, database_file);

    let path = argument_value(args, "--check-pool-backup");
    if !path.is_empty() {
        let report = match check_record_file(&path) {
            Ok(report) => report,
            Err(error) => {
                voice.print(&format!("🚨 NOT USABLE. {error}"));
                return Some(1);
            }
        };
        voice.print(&format!(
            "✅ This file is a whole pool's record, and it adds up: {}.",
            report.sentence()
        ));
        if let Some(made) = backup_made(Path::new(&path), &record_file) {
            let local = made.saturating_add(voice.east_of_utc());
            let in_day = local.rem_euclid(86_400);
            voice.print(&format!(
                "   It was made on {} at {:02}:{:02}. It knows nothing of what the pool did after that.",
                day_month_year(local),
                in_day / 3_600,
                in_day % 3_600 / 60
            ));
        }
        return Some(0);
    }
    let path = argument_value(args, "--restore-pool-backup");
    if !path.is_empty() {
        let (report, kept) =
            match restore_backup(Path::new(&path), &record_file, program.clock.unix()) {
                Ok(done) => done,
                Err(error) => {
                    voice.print(&format!("🚨 {error}"));
                    return Some(1);
                }
            };
        voice.print(&format!(
            "✅ Restored {} from the copy: {}.",
            record_file.display(),
            report.sentence()
        ));
        if let Some(kept) = kept {
            voice.print(&format!(
                "   The file it replaced was kept as {}. Delete it once you are sure.",
                kept.display()
            ));
        }
        voice.print("   Start the pool as usual. Before it pays anybody it reads the chain for every payment the");
        voice.print("   pool's address has made since this copy, and takes them into the record, so that nobody is");
        voice.print("   paid twice. Work done after the copy was made, and the division of any block found after it,");
        voice.print("   are not in the copy and cannot be got back: POOL_GUIDE.md says what to do about those.");
        // A payment sent after the copy was made and still waiting for a
        // block is in neither the copy nor the chain, so reading the chain
        // does not find it. Nothing here holds the paying command back;
        // the owner is told to (the third round of outside review, part
        // R11, R-04; the Go program says nothing).
        voice.print("⚠️ Wait two hours before the next --pool-pay. If a timer runs it, stop the timer for that long.");
        voice.print("   A payment sent after this copy was made and not yet in a block is one the copy does not know");
        voice.print("   and the chain does not show, and paying again now could pay the same addresses twice. Nodes");
        voice.print("   drop a transfer that has waited two hours, so by then it is in a block, where the pool finds");
        voice.print("   it, or it is gone.");
        return Some(0);
    }
    None
}

/// A pool that is running: its record, its work server, and what looks
/// after its blocks and its payments.
pub struct PoolRunning {
    pub record: Arc<PoolRecord>,
    pub server: Arc<WorkServer>,
    pub paying: Arc<Paying>,
    pub node: PoolNode,
    /// How many blocks must stand on a block before it counts.
    pub depth: i64,
    /// The folder the copies of the record are kept in.
    pub backups: PathBuf,
    /// A copy should be made now and not at the next hour.
    backup_wanted: AtomicBool,
    /// The port the paying command talks to, open for as long as the pool
    /// runs.
    pay_port: OnceLock<Serving>,
    voice: Arc<Voice>,
}

impl PoolRunning {
    /// Where the paying command reaches this pool, once the port is open.
    pub fn pay_address(&self) -> Option<std::net::SocketAddr> {
        self.pay_port.get().map(Serving::address)
    }

    /// Asks for a copy of the record to be made shortly (Go:
    /// `poolBackupSoon`).
    pub fn backup_soon(&self) {
        self.backup_wanted.store(true, Ordering::SeqCst);
    }

    /// Whether a copy has been asked for and not made yet.
    pub fn backup_is_wanted(&self) -> bool {
        self.backup_wanted.load(Ordering::SeqCst)
    }

    /// Tells the operator what a look came to, and asks for a copy if the
    /// look calls for one.
    pub fn tell(&self, told: &Told) {
        for line in &told.said {
            self.voice.announce(line);
        }
        if told.backup_soon {
            self.backup_soon();
        }
    }

    /// One look at the blocks still waiting, at the chain and at the
    /// payments under way, at the moment `now` (seconds since 1970). In
    /// this order: blocks that have come to count are counted before the
    /// chain is read for payments the record does not know of (Go: one
    /// turn of `runPoolSettler`).
    pub fn settle_round(&self, now: i64) {
        let settled = settle(&self.record, &self.node, self.depth);
        for line in &settled.said {
            self.voice.announce(line);
        }
        let reading = read_chain(
            &self.record,
            &self.node,
            &self.node.pools_address,
            self.depth,
            now,
        );
        for line in &reading.said {
            self.voice.announce(line);
        }
        if reading.taken_in > 0 {
            self.backup_soon();
        }
        let mut told = Told::default();
        self.paying
            .settle_payments(&self.record, &self.node, now, &mut told);
        self.tell(&told);
    }

    /// Makes a copy of the record if one was asked for or is due, at the
    /// moment `now`, and gives the line the operator is told (Go: one turn
    /// of `runPoolBackupSchedule`).
    pub fn backup_round(&self, now: i64) -> Option<String> {
        let asked = self.backup_wanted.swap(false, Ordering::SeqCst);
        if !asked && !backup_is_due(&self.backups, self.record.path(), BACKUP_EVERY_SECONDS, now) {
            return None;
        }
        let line = match self.record.write_backup(&self.backups, BACKUPS_KEPT, now) {
            Err(error) => {
                let line = format!(
                    "{WARNING}{AS_PICTURE} [POOL] No copy of the pool's record was made: {error}"
                );
                self.voice.announce(&line);
                line
            }
            Ok((path, report)) => {
                let line = format!(
                    "💾 [POOL] The pool's record was saved and checked ({} CVN owed to {} address(es)): {}",
                    format_units(report.owed_units),
                    report.addresses,
                    path.display()
                );
                self.voice.log(&line);
                line
            }
        };
        Some(line)
    }
}

/// Opens the pool's record and the port miners connect to, and starts what
/// looks after the pool's blocks, its payments and the copies of its
/// record. The answer the program ends with is given where the pool could
/// not be started (Go: `startPool`).
pub fn start_pool(program: &Arc<Program>, running: &Arc<Running>) -> Result<Arc<PoolRunning>, i32> {
    let voice = Arc::clone(&program.voice);
    let plan = &running.plan;
    let keeper = &running.node.keeper;
    let network = keeper.network();
    let places = &plan.chosen.places;
    let refuse = |why: String| {
        voice.print(&format!("🚨 {why}"));
        1
    };

    let record_file = pool_record_file(program, network, &places.database_file);
    let record = match PoolRecord::open(&record_file, program.clock.unix()) {
        Ok(record) => Arc::new(record),
        Err(error) => return Err(refuse(error.to_string())),
    };
    let pools_address = plan.miner_address.trim().to_string();
    let on_screen = program.on_screen;
    let say = {
        let voice = Arc::clone(&voice);
        Box::new(move |said: WorkSaid| match &said {
            WorkSaid::Announced(line) => voice.announce(line),
            WorkSaid::Noted(line) => voice.log(line),
            WorkSaid::Solved { .. } | WorkSaid::PoolFound { .. } => {
                let line = said.printed(&voice.time_of_day());
                if on_screen {
                    voice.list(line);
                } else {
                    voice.print(&line);
                }
            }
        })
    };
    let server = WorkServer::new_pool(
        Arc::clone(keeper),
        Arc::clone(&running.switches),
        PoolSide {
            record: Arc::clone(&record),
            address: pools_address.clone(),
            settings: ShareSettings::default(),
            fee_percent: plan.pool_fee_percent,
            listen_host: places.listen_host.clone(),
        },
        WorkSettings::default(),
        say,
    );
    let Some(listening) = server.start(places.stratum_port, &program.args) else {
        return Err(refuse(format!(
            "the pool could not open port {} for miners",
            places.stratum_port
        )));
    };
    let _ = running.work_server.set(listening);
    let fee_said = if plan.pool_fee_percent > 0 {
        format!(" It keeps {}% of each block.", plan.pool_fee_percent)
    } else {
        String::new()
    };
    voice.announce(&format!(
        "{PICK}{AS_PICTURE} [POOL] This node is a pool. Its blocks pay {pools_address}.{fee_said} Miners connect to port {} and log in with their own CVN address.",
        places.stratum_port
    ));

    let depth = confirm_depth(network);
    // The pool's pages, among those the node answers other nodes on.
    let paying = Settings::default();
    running.pages.set_pool(Arc::new(PoolPages::new(PoolShown {
        record: Arc::clone(&record),
        keeper: Arc::clone(keeper),
        switches: Arc::clone(&running.switches),
        working: server.miners_working(),
        pools_address: pools_address.clone(),
        fee_percent: plan.pool_fee_percent,
        work_port: places.stratum_port,
        depth,
        paying: paying.clone(),
        shares: ShareSettings::default(),
    })));
    let pool = Arc::new(PoolRunning {
        record,
        server,
        paying: Arc::new(Paying::new(paying, &pools_address, depth)),
        node: PoolNode {
            keeper: Arc::clone(keeper),
            switches: Arc::clone(&running.switches),
            pools_address,
        },
        depth,
        backups: backup_directory(&chain_file_of(program, &places.database_file)),
        backup_wanted: AtomicBool::new(false),
        pay_port: OnceLock::new(),
        voice,
    });
    // The key the paying command proves its messages with, kept beside the
    // record (the third round of outside review, part R11, P-01). Without
    // a key that can be used the port is not opened: the pool mines on,
    // and nothing is paid from it until the key is put right.
    let key_folder = record_file.parent().unwrap_or_else(|| Path::new(""));
    match pay_key_beside(key_folder, &*program.random_bytes) {
        Err(why) => pool.voice.announce(&format!(
            "{WARNING}{AS_PICTURE} [POOL] The port for the paying command was not opened: {why}. The pool mines on, and nothing can be paid out from it until that is put right and the pool is started again."
        )),
        Ok((key, made)) => {
            if made {
                pool.voice.announce(&format!(
                    "{KEY} [POOL] A key for the paying command was made: {}. The paying command reads it to tell this node from any other program that answers on its port.",
                    key_folder.join(PAY_KEY_FILE).display()
                ));
            }
            match start_pay_listener(
                &pool,
                &program.clock,
                &places.listen_host,
                places.stratum_port,
                key,
            ) {
                Ok(serving) => {
                    let _ = pool.pay_port.set(serving);
                }
                Err(why) => {
                    pool.voice.print(&format!("🚨 {why}"));
                    return Err(1);
                }
            }
        }
    }
    // The shares that came in the last second, written together (the
    // third round of outside review, part R11, W-02). The operator is told
    // when they cannot be written, and when they can again.
    {
        let pool = Arc::clone(&pool);
        in_background("pool shares", move || {
            let mut failing = false;
            loop {
                std::thread::sleep(SHARES_WRITTEN_WITHIN);
                match pool.record.write_shares() {
                    Err(error) if !failing => {
                        failing = true;
                        pool.voice.announce(&format!(
                            "{WARNING}{AS_PICTURE} [POOL] The shares of the last second could not be written into the pool's record, and are tried again every second: {error}"
                        ));
                    }
                    Ok(_) if failing => {
                        failing = false;
                        pool.voice.announce(
                            "💾 [POOL] The shares are written into the pool's record again.",
                        );
                    }
                    _ => {}
                }
            }
        });
    }
    {
        let (pool, clock) = (Arc::clone(&pool), Arc::clone(&program.clock));
        in_background("pool settling", move || {
            loop {
                std::thread::sleep(SETTLE_EVERY);
                pool.settle_round(clock.unix());
            }
        });
    }
    // Copies of the record, kept beside the chain's backups.
    if backup_settings(&program.args).is_some() {
        let (pool, clock) = (Arc::clone(&pool), Arc::clone(&program.clock));
        in_background("pool backups", move || {
            let mut waited = Duration::ZERO;
            loop {
                // A copy that was asked for is made twenty seconds later;
                // otherwise the folder is looked at once a minute.
                std::thread::sleep(Duration::from_secs(1));
                waited += Duration::from_secs(1);
                if pool.backup_is_wanted() {
                    std::thread::sleep(BACKUP_SETTLE_FOR);
                } else if waited < BACKUP_LOOKED_FOR_EVERY {
                    continue;
                }
                waited = Duration::ZERO;
                pool.backup_round(clock.unix());
            }
        });
    }
    Ok(pool)
}

fn in_background(name: &str, work: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new()
        .name(name.to_string())
        .spawn(work);
}
