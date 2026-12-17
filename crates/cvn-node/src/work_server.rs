//! The work server for miners of other makes.
//!
//! On a network that mines with RandomX, the node offers mining work over a
//! small text protocol (the "stratum" protocol that RandomX mining software
//! such as XMRig already speaks). A miner connects, is given a mining blob,
//! a target and a key, and sends back any nonce that meets the target. The
//! node then puts the block together and checks it exactly as it checks
//! every other block; the miner is never trusted.
//!
//! By default the server listens on this machine only, for a miner running
//! beside the node. While such a miner is connected the built-in miner
//! stands by, so that the two do not compete for the same processor.
//!
//! This is the Go program's `stratum.go` as a node that mines for itself
//! runs it, with the limits on connections and on answers without the work
//! that `pool.go` keeps for it (`poolAdmit`, `poolRelease`,
//! `poolNoteBadWork`).
//!
//! A node that runs a pool serves its miners here too (Go: the parts of
//! `stratum.go` and `pool.go` that ask `poolRunning`). Each miner logs in
//! with its own address and is asked for a difficulty of its own; every
//! answer that meets it is a share in the pool's record, and one that also
//! meets the network's difficulty is a block, whose reward the block itself
//! divides among the miners who did the recent work ([`PoolSide`]).
//!
//! Where the Go program has variables its tests change, the figures are in
//! [`WorkSettings`]. What the Go program prints or lists is handed to the
//! caller as a [`WorkSaid`].

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use cvn_core::address::looks_like_address;
use cvn_core::amount::{Amount, format_units};
use cvn_core::block::{
    EMPTY_UNCLE_HASH, EMPTY_UNCLE_MINER, block_hash_with_digest, transactions_digest,
};
use cvn_core::difficulty::target_hex;
use cvn_core::economics::{REWARD_MAX_OUTPUTS, TX_MAX_PER_BLOCK};
use cvn_core::hash::{decode_hex, hex_lower};
use cvn_core::json::{GoList, compacted, quoted, read_request, read_texts_leniently};
use cvn_core::network::PowAlgorithm;
use cvn_core::pow::{checked_work_value_at, job_target_hex, pow_blob, work_value};
use cvn_core::wire::{Block, Output, Transaction};
use cvn_net::listen::{listen_fault, listen_on};
use cvn_net::room::address_key;
use cvn_net::wire::ReadUntil;
use cvn_pool::work::{MinerPace, RewardLimits, ShareSettings, reward_outputs};
use cvn_pool::{Found, Part, PoolRecord, window_work};

use crate::built_in_miner::MinerSwitches;
use crate::keeper::Keeper;
use crate::miner::{build_block_contents, miner_block_date, must_wait_for_clock};
use crate::turns::Turns;

const PICK: char = char::from_u32(0x26cf).unwrap();
const WARNING: char = char::from_u32(0x26a0).unwrap();
const PARTY: char = char::from_u32(0x1f389).unwrap();
/// What makes the sign before it a picture.
const AS_PICTURE: char = char::from_u32(0xfe0f).unwrap();

/// A new job at least this often, so that its date stays current.
pub const JOB_REFRESH: Duration = Duration::from_secs(15);
/// How often the newest block is looked at for a miner.
pub const TIP_POLL: Duration = Duration::from_millis(250);
/// How many jobs are remembered for one miner.
pub const JOBS_KEPT: usize = 8;
/// The longest line a miner may send.
pub const LINE_LIMIT: usize = 16 * 1024;
/// How long a miner that has logged in may say nothing.
pub const IDLE_TIMEOUT: Duration = Duration::from_secs(10 * 60);
/// How long one answer to a miner may take to go out.
pub const WRITE_WITHIN: Duration = Duration::from_secs(10);
/// How long the work server waits before it takes the next connection,
/// after one that could not be taken.
pub const TAKE_AGAIN_AFTER: Duration = Duration::from_millis(100);
/// The answer to a nonce whose proof does not meet the target.
pub const BAD_WORK: &str = "low difficulty share";
/// How many such answers one connection may be given.
pub const BAD_WORK_LIMIT: usize = 30;
/// The answer to a share handed in twice.
pub const DUPLICATE_SHARE: &str = "duplicate share";
/// The answer to an address that is refused for a while, on a connection it
/// holds already.
pub const REFUSED_FOR_NOW: &str = "refused for a while: too many answers without the work";
/// One address on the internet may hold this many connections.
pub const CONNECTIONS_PER_HOST: usize = 32;
/// And all of them together this many.
pub const MINERS_AT_MOST: usize = 2000;

/// Answers without the work are counted for about this many addresses and
/// no more.
pub const STRIKES_KEPT_AT_MOST: usize = 4 * MINERS_AT_MOST;

/// The figures the Go program keeps in variables, so that its tests need
/// not wait. Every node uses `WorkSettings::default()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkSettings {
    /// How long a connection has to log in, from when it opened.
    pub login_within: Duration,
    /// How often one miner may be built fresh work when it asks for it.
    pub job_at_most_every: Duration,
    /// A miner is sent new work at least this often ([`JOB_REFRESH`]).
    /// The Go program keeps this one as a constant; it is a setting here
    /// so that a test that plays a script on a slow machine is not sent
    /// work the script did not ask for.
    pub job_refresh: Duration,
    /// An address that sends this many answers without the work...
    pub strikes_allowed: usize,
    /// ...within this long, across all its connections...
    pub strikes_over: Duration,
    /// ...is refused for this long.
    pub strikeout_for: Duration,
}

impl Default for WorkSettings {
    fn default() -> Self {
        WorkSettings {
            login_within: Duration::from_secs(30),
            job_at_most_every: Duration::from_secs(1),
            job_refresh: JOB_REFRESH,
            strikes_allowed: 100,
            strikes_over: Duration::from_secs(10 * 60),
            strikeout_for: Duration::from_secs(10 * 60),
        }
    }
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

// ---------------------------------------------------------------------------
// The limits on miners that are not on this machine
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default)]
struct Strikes {
    count: usize,
    /// When the count began. Nothing is the Go program's moment nought,
    /// which is before every moment.
    since: Option<Instant>,
    /// Until when the address is refused.
    till: Option<Instant>,
}

/// How many connections there are, how many from each address, and how many
/// answers without the work each address has sent (Go: `poolConnections`
/// and `poolStrikes`).
#[derive(Debug, Default)]
pub struct MinerLimits {
    connections: Mutex<(HashMap<String, usize>, usize)>,
    strikes: Mutex<HashMap<String, Strikes>>,
}

impl MinerLimits {
    /// Whether an address is refused for now.
    pub fn struck_out(&self, host: &str, now: Instant) -> bool {
        locked(&self.strikes)
            .get(host)
            .and_then(|strikes| strikes.till)
            .is_some_and(|till| now < till)
    }

    /// Counts an answer without the work from an address, and says whether
    /// that address is now refused (Go: `poolNoteBadWork`).
    pub fn note_bad_work(&self, host: &str, now: Instant, settings: &WorkSettings) -> bool {
        let mut table = locked(&self.strikes);
        let long_past = |strikes: &Strikes| {
            strikes
                .since
                .is_none_or(|since| now.saturating_duration_since(since) > settings.strikes_over)
        };
        let mut strikes = table.get(host).copied().unwrap_or_default();
        if long_past(&strikes) {
            // Go: the fresh count forgets that the address was refused, so
            // a refusal that began late in the span of the old count ends
            // early, at the first answer after that span. That is mended
            // here: a refusal that has not ended is kept, and lasts to its
            // own end whatever becomes of the count (number 83 in
            // `PARITY.md`). One that has ended is forgotten, as before.
            strikes = Strikes {
                count: 0,
                since: Some(now),
                till: strikes.till.filter(|till| now < *till),
            };
        }
        strikes.count += 1;
        if strikes.count >= settings.strikes_allowed {
            strikes.till = Some(now + settings.strikeout_for);
        }
        table.insert(host.to_string(), strikes);
        // The table is kept small: what is long past is forgotten.
        if table.len() > STRIKES_KEPT_AT_MOST {
            table.retain(|_, counted| {
                !(long_past(counted) && counted.till.is_none_or(|till| now > till))
            });
            // Go: that is all that is forgotten. Somebody with a great
            // many addresses, sending one such answer from each, then made
            // the table grow for as long as they went on, and all of it
            // was looked through at every answer. Where forgetting what is
            // long past leaves it more than half full, the counts begun
            // longest ago go too, down to half; a refusal that has not
            // ended is never among them. So it is looked through once in
            // some thousands of answers, and holds no more than it has
            // room for (the third round of outside review, part R11, W-05).
            let half = STRIKES_KEPT_AT_MOST / 2;
            if table.len() > half {
                let mut counting: Vec<(Option<Instant>, String)> = table
                    .iter()
                    .filter(|(_, counted)| !counted.till.is_some_and(|till| now < till))
                    .map(|(host, counted)| (counted.since, host.clone()))
                    .collect();
                counting.sort();
                let too_many = table.len() - half;
                for (_, host) in counting.into_iter().take(too_many) {
                    table.remove(&host);
                }
            }
        }
        strikes.till.is_some_and(|till| now < till)
    }

    /// Takes a place for a connection from an address, or refuses it (Go:
    /// `poolAdmit`).
    pub fn admit(&self, host: &str, now: Instant) -> bool {
        if self.struck_out(host, now) {
            return false;
        }
        let mut connections = locked(&self.connections);
        let (by_host, all) = &mut *connections;
        if *all >= MINERS_AT_MOST || by_host.get(host).copied().unwrap_or(0) >= CONNECTIONS_PER_HOST
        {
            return false;
        }
        *by_host.entry(host.to_string()).or_insert(0) += 1;
        *all += 1;
        true
    }

    /// Gives a connection's place back (Go: `poolRelease`).
    pub fn release(&self, host: &str) {
        let mut connections = locked(&self.connections);
        let (by_host, all) = &mut *connections;
        match by_host.get_mut(host) {
            Some(count) if *count > 1 => *count -= 1,
            Some(_) => {
                by_host.remove(host);
            }
            // Go: giving back the place of an address that holds none
            // still lowers the count of all connections by one. That is
            // mended here: the count is lowered only when a place was
            // really held (number 82 in `PARITY.md`).
            None => return,
        }
        *all = all.saturating_sub(1);
    }

    /// How many addresses the answers without the work are counted for.
    pub fn strikes_kept(&self) -> usize {
        locked(&self.strikes).len()
    }

    /// How many connections are held in all, and by one address.
    pub fn held(&self, host: &str) -> (usize, usize) {
        let connections = locked(&self.connections);
        (connections.1, connections.0.get(host).copied().unwrap_or(0))
    }
}

// ---------------------------------------------------------------------------
// What is said
// ---------------------------------------------------------------------------

/// One thing the work server tells the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkSaid {
    /// Shown, and kept in the list of events of the node's window.
    Announced(String),
    /// Written to the log only.
    Noted(String),
    /// A block a miner found was stored. This goes into the window's list
    /// alone, with the time of day before it, which is the caller's to
    /// write.
    Solved { height: i64, hash: String },
    /// A block one of a pool's miners found was stored. It goes into the
    /// window's list in the same way.
    PoolFound {
        height: i64,
        hash: String,
        /// Everything the block's reward pays, and to how many addresses.
        reward_units: i64,
        addresses: usize,
    },
}

impl WorkSaid {
    /// The line as the Go program writes it. For a block the caller gives
    /// the time of day, as `15:04:05`.
    pub fn printed(&self, time_of_day: &str) -> String {
        match self {
            WorkSaid::Announced(line) | WorkSaid::Noted(line) => line.clone(),
            WorkSaid::Solved { height, hash } => format!(
                "[{time_of_day}] {PARTY} [SUCCESS] External miner solved valid block #{height:<3} | Hash: {}",
                hash.get(..16).unwrap_or(hash)
            ),
            WorkSaid::PoolFound {
                height,
                hash,
                reward_units,
                addresses,
            } => format!(
                "[{time_of_day}] {PARTY} [SUCCESS] The pool found block #{height:<3} | {} CVN shared among {addresses} address(es) | Hash: {}",
                format_units(*reward_units),
                hash.get(..16).unwrap_or(hash)
            ),
        }
    }
}

/// What an address looks like on this network, in words for a person. It
/// is kept with the address itself, where a wallet can reach it too.
pub use cvn_core::address::address_form_description;

// ---------------------------------------------------------------------------
// Work
// ---------------------------------------------------------------------------

/// One piece of work handed to a miner.
#[derive(Debug, Clone)]
pub struct Job {
    pub id: String,
    /// The block, complete but for its nonce, its identifier and the
    /// waiting transfers: of its transactions it holds the reward alone.
    pub template: Block,
    /// The waiting transfers the block carries after its reward. Every
    /// job that carries the same transfers holds this one list of them,
    /// whichever miner it was made for: only the reward differs. A miner
    /// is kept eight jobs, and with a copy in each, the connections of one
    /// address held some hundreds of megabytes when a megabyte or two was
    /// waiting (the third round of outside review, part R11, W-03).
    pub transfers: Arc<[Transaction]>,
    pub tx_digest: String,
    pub commitment: String,
    pub key: Vec<u8>,
    pub tip_hash: String,
    /// On a pool: what this work asks of its miner and how its reward is
    /// divided.
    pub pool: Option<Arc<PoolJob>>,
}

/// What a pool keeps with one piece of work.
#[derive(Debug)]
pub struct PoolJob {
    /// The difficulty this miner is asked for on this job.
    pub share_difficulty: i64,
    /// The nonces the miner has already handed in for it.
    seen: Mutex<HashSet<u32>>,
    /// The division written into this work's reward, the pool's own output
    /// in it, and the work the division was counted over.
    pub parts: Vec<Part>,
    pub pool_output: i64,
    pub pool_units: i64,
    pub window_work: i64,
    /// Work made when the pool held no shares at all, which pays all of
    /// the block to the miner it was made for.
    pub no_shares: bool,
}

impl Job {
    /// The whole block this job is work for, but for its nonce and its
    /// identifier: the reward, then the waiting transfers.
    pub fn block(&self) -> Block {
        let mut block = self.template.clone();
        let mut contents = block.transactions.to_vec();
        contents.extend(self.transfers.iter().cloned());
        block.transactions = GoList::from(contents);
        block
    }

    /// What an answer to this job must meet: the network's difficulty, or
    /// on a pool the miner's own if that is lower (Go: `askedDifficulty`).
    pub fn asked_difficulty(&self) -> i64 {
        match &self.pool {
            Some(pool)
                if pool.share_difficulty > 0
                    && pool.share_difficulty < self.template.difficulty =>
            {
                pool.share_difficulty
            }
            _ => self.template.difficulty,
        }
    }

    /// The job as it is sent to a miner, as JSON. The names are in the
    /// order of the alphabet, as the Go program writes them.
    pub fn described(&self) -> String {
        let blob = pow_blob(&self.commitment, 0)
            .map(|blob| hex_lower(&blob))
            .unwrap_or_default();
        format!(
            r#"{{"algo":"rx/0","blob":{},"height":{},"job_id":{},"seed_hash":{},"target":{}}}"#,
            quoted(&blob),
            self.template.height,
            quoted(&self.id),
            quoted(&hex_lower(&self.key)),
            quoted(&job_target_hex(self.asked_difficulty())),
        )
    }
}

/// A share that also carries a block's work, as far as the check it was
/// taken on goes. The block is checked the plain way and placed on a thread
/// of its own, while the miner is answered.
#[derive(Clone)]
struct BlockShare {
    job: Arc<Job>,
    finder: String,
    nonce: u32,
    /// When the share was taken, in seconds since 1970.
    at: i64,
}

/// The work server: what its connections share.
pub struct WorkServer {
    pub keeper: Arc<Keeper>,
    pub switches: Arc<MinerSwitches>,
    pub limits: MinerLimits,
    pub settings: WorkSettings,
    /// The address this node mines to, which a connection starts with (Go:
    /// `CustomMinerAddress`).
    pub own_address: String,
    serial: AtomicI64,
    /// How many callers have been given a thread of their own.
    threads_begun: AtomicUsize,
    /// On a pool: how many connections are open that have handed in a
    /// share the pool took (see [`WorkServer::miners_working`]).
    working: Arc<AtomicUsize>,
    say: Box<dyn Fn(WorkSaid) + Send + Sync>,
    /// The key last asked about, and whether its programs are the same
    /// made the Go way and the published way.
    key_asked_about: Mutex<Option<(Vec<u8>, bool)>>,
    /// The waiting transfers of the job built last, which the next job
    /// holds too if it carries the same ones (see [`Job::transfers`]).
    transfers_last: Mutex<Option<Arc<[Transaction]>>>,
    /// What makes this node a pool, if it is one.
    pool: Option<PoolSide>,
    /// On a pool: the turns at checking shares, as many at once as the node
    /// may use cores. A block is checked without one.
    checks: Turns,
    /// On a pool: held while a block a miner found is checked and placed.
    placing: Mutex<()>,
}

/// What makes a node's work server a pool's: the record its shares and
/// blocks go into, the address its own output in a block pays, and what it
/// asks of its miners.
pub struct PoolSide {
    pub record: Arc<PoolRecord>,
    pub address: String,
    pub settings: ShareSettings,
    /// Where the node listens for other nodes. A pool is for miners
    /// elsewhere: it listens for them wherever the node does.
    pub listen_host: String,
}

/// Whether a network mines with RandomX at any height (Go:
/// `networkUsesRandomX`).
pub fn network_uses_randomx(network: &cvn_core::network::Network) -> bool {
    network
        .pow_schedule
        .iter()
        .any(|era| era.algorithm == PowAlgorithm::RandomX)
}

/// Whether a connection's address is this machine's own (Go:
/// `isThisMachine`).
pub fn is_this_machine(host: IpAddr) -> bool {
    host.to_canonical().is_loopback()
}

/// What a miner is told that logs in with the pool's own address.
pub const POOLS_OWN_ADDRESS: &str =
    "that is the pool's own address: log in with a CVN wallet address of your own";

impl WorkServer {
    pub fn new(
        keeper: Arc<Keeper>,
        switches: Arc<MinerSwitches>,
        own_address: &str,
        settings: WorkSettings,
        say: Box<dyn Fn(WorkSaid) + Send + Sync>,
    ) -> Arc<Self> {
        Arc::new(WorkServer {
            checks: Turns::new(keeper.proofs.threads()),
            placing: Mutex::new(()),
            keeper,
            switches,
            limits: MinerLimits::default(),
            settings,
            own_address: own_address.trim().to_string(),
            serial: AtomicI64::new(0),
            threads_begun: AtomicUsize::new(0),
            working: Arc::new(AtomicUsize::new(0)),
            say,
            key_asked_about: Mutex::new(None),
            transfers_last: Mutex::new(None),
            pool: None,
        })
    }

    /// The work server of a node that runs a pool. Its blocks pay the
    /// miners, and what the blocks do not pay themselves goes to the
    /// pool's address.
    pub fn new_pool(
        keeper: Arc<Keeper>,
        switches: Arc<MinerSwitches>,
        pool: PoolSide,
        settings: WorkSettings,
        say: Box<dyn Fn(WorkSaid) + Send + Sync>,
    ) -> Arc<Self> {
        Arc::new(WorkServer {
            checks: Turns::new(keeper.proofs.threads()),
            placing: Mutex::new(()),
            keeper,
            switches,
            limits: MinerLimits::default(),
            settings,
            own_address: pool.address.trim().to_string(),
            serial: AtomicI64::new(0),
            threads_begun: AtomicUsize::new(0),
            working: Arc::new(AtomicUsize::new(0)),
            say,
            key_asked_about: Mutex::new(None),
            transfers_last: Mutex::new(None),
            pool: Some(pool),
        })
    }

    /// The pool this server serves, if the node is one.
    pub fn pool(&self) -> Option<&PoolSide> {
        self.pool.as_ref()
    }

    /// On a pool: how many miners are at work, as the pool's pages count
    /// them. A miner is a connection that is open and has handed in a share
    /// the pool took; one that only logged in, or holds a socket open, is
    /// not (the third round of outside review, part R11, G-02; the Go
    /// program counts every connection that logged in).
    pub fn miners_working(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.working)
    }

    /// On a pool: how many shares wait for their turn to be checked.
    pub fn checks_waiting(&self) -> usize {
        self.checks.waiting()
    }

    /// How many callers have been given a thread of their own since the
    /// server began.
    pub fn threads_begun(&self) -> usize {
        self.threads_begun.load(Ordering::SeqCst)
    }

    fn next_serial(&self) -> i64 {
        self.serial.fetch_add(1, Ordering::SeqCst).wrapping_add(1)
    }

    /// Whether no work is handed out because this node's newest block is
    /// dated ahead of the clock. That ends by itself, within two minutes of
    /// the block's arrival (Go: `workWaitsForClock`).
    pub fn work_waits_for_clock(&self) -> bool {
        let tip = self.keeper.tip_while_still();
        let now = self.keeper.clock.unix();
        !tip.hash.is_empty()
            && must_wait_for_clock(
                miner_block_date(tip.timestamp, now, |date| self.difficulty_on(&tip, date)),
                now,
            )
    }

    /// The difficulty a block on `tip` would need at a date. A file that
    /// cannot be read gives the largest there is, so that no date looks
    /// like a gain.
    fn difficulty_on(&self, tip: &Block, date: i64) -> i64 {
        self.keeper
            .with_chain(|chain| chain.next_difficulty_after(tip, date))
            .unwrap_or(i64::MAX)
    }

    /// Prepares work on top of the newest block that pays `address` (Go:
    /// `buildStratumJob`). Nothing while the node is catching up or the
    /// miner is held back, where the next block is not mined with RandomX,
    /// while the newest block is dated ahead of the clock, and where the
    /// block that gives the key is not held.
    pub fn build_job(&self, address: &str) -> Option<Job> {
        self.build_job_divided(address, None)
    }

    /// The same with the reward's outputs chosen by `divide`, which is
    /// given what the block may pay and the difficulty the block will have
    /// (Go: `buildStratumJobDivided`).
    fn build_job_divided(
        &self,
        address: &str,
        divide: Option<&dyn Fn(i64, i64) -> GoList<Output>>,
    ) -> Option<Job> {
        let keeper = &self.keeper;
        if keeper.is_changing() || self.switches.hold.load(Ordering::SeqCst) {
            return None;
        }
        let network = keeper.network();
        let tip = keeper.tip_while_still();
        let next_height = tip.height.wrapping_add(1);
        if tip.hash.is_empty() || network.pow_algorithm_at(next_height) != PowAlgorithm::RandomX {
            return None;
        }
        let timestamp = miner_block_date(tip.timestamp, keeper.clock.unix(), |date| {
            self.difficulty_on(&tip, date)
        });
        if must_wait_for_clock(timestamp, keeper.clock.unix()) {
            return None;
        }
        let key = decode_hex(&keeper.hash_at(network.pow_key_height(next_height)))
            .filter(|key| !key.is_empty())?;
        // Go: `buildJob` hands the work out whatever the key. A miner of
        // another make works out published RandomX. Where this network
        // still checks a proof with the key's programs made the Go way,
        // and the key is one of the few whose programs are not the same
        // both ways, every answer such a miner finds is refused: no work
        // is handed out under that key, and the built-in miner, which
        // makes the programs the Go way, mines until the key changes (the
        // second outside review, part 1, F-02).
        let in_vain = !network.randomx_is_published_at(next_height) && !self.makers_agree_on(&key);
        self.switches
            .outside_work_refused
            .store(in_vain, Ordering::SeqCst);
        if in_vain {
            return None;
        }
        let serial = self.next_serial();
        let difficulty = keeper.with_chain(|chain| chain.next_difficulty_after(&tip, timestamp))?;
        let (transfers, fee_units) = keeper.transfers_for_block_on(&tip.hash, TX_MAX_PER_BLOCK - 1);
        let vault_units = keeper.with_chain(|chain| chain.vault_units_after(&tip));
        let chosen = |total_units: i64| match divide {
            Some(divide) => divide(total_units, difficulty),
            None => GoList::null(),
        };
        let mut contents = build_block_contents(
            network,
            next_height,
            address,
            timestamp,
            &format!("external-{serial}-{}", keeper.clock.unix_nanos()),
            transfers,
            fee_units,
            vault_units,
            divide
                .is_some()
                .then_some(&chosen as &dyn Fn(i64) -> GoList<Output>),
        );
        let tx_digest = transactions_digest(network, next_height, &contents);
        // The reward stays with the job; the transfers after it are kept
        // once for all the jobs that carry them.
        let transfers = self.one_list_of(contents.split_off(1));
        let template = Block {
            version: 1,
            height: next_height,
            timestamp,
            transactions: GoList::from(contents),
            prev_hash: tip.hash.clone(),
            hash: String::new(),
            difficulty,
            nonce: 0,
            guard_matrix: String::new(),
            uncle_hash: EMPTY_UNCLE_HASH.to_string(),
            uncle_miner: EMPTY_UNCLE_MINER.to_string(),
        };
        let commitment = block_hash_with_digest(&template, &tx_digest);
        Some(Job {
            id: format!("{serial:x}"),
            template,
            transfers,
            tx_digest,
            commitment,
            key,
            tip_hash: tip.hash,
            pool: None,
        })
    }

    /// These transfers as a list jobs share: the list of the job built
    /// last if that held the very same transfers, and a new one otherwise.
    fn one_list_of(&self, transfers: Vec<Transaction>) -> Arc<[Transaction]> {
        let mut last = locked(&self.transfers_last);
        if let Some(list) = last.as_ref()
            && list[..] == transfers[..]
        {
            return Arc::clone(list);
        }
        let list: Arc<[Transaction]> = Arc::from(transfers);
        *last = Some(Arc::clone(&list));
        list
    }

    /// Whether a key's programs are the same made the Go way and the
    /// published way. A key is asked about once, and the owner is told
    /// once of a key on which they part.
    fn makers_agree_on(&self, key: &[u8]) -> bool {
        let mut asked = locked(&self.key_asked_about);
        if let Some((about, agree)) = asked.as_ref()
            && about == key
        {
            return *agree;
        }
        let agree = cvn_core::pow::RandomX::makers_agree(&self.keeper.proofs, key);
        *asked = Some((key.to_vec(), agree));
        drop(asked);
        if !agree {
            (self.say)(WorkSaid::Announced(format!(
                "{WARNING}{AS_PICTURE} [WORK SERVER] The key now in use is one of the few (about 1 in 530,000) whose programs this network does not make as published RandomX does. A fast miner or a miner on another machine would work in vain under it, so they are handed no work until the key changes. The built-in miner mines meanwhile."
            )));
        }
        agree
    }

    /// Checks a nonce a miner found and, if it makes a valid block, adds
    /// that block to the chain. An empty answer is success (Go: `submit`).
    fn submit(&self, client: &Client, job_id: &str, nonce_hex: &str) -> &'static str {
        // While the node is replacing or extending its chain from another
        // node, the newest block is not settled.
        if self.keeper.is_changing() {
            return "stale job: the node is catching up with the network";
        }
        let Some(job) = client.find_job(job_id) else {
            return "unknown or expired job";
        };
        let Some(raw) = decode_hex(nonce_hex).filter(|raw| raw.len() == 4) else {
            return "malformed nonce";
        };
        // The four bytes are given in the order they sit in the blob:
        // lowest first.
        let nonce = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
        let mut block = job.block();
        block.nonce = i64::from(nonce);
        block.hash = block_hash_with_digest(&block, &job.tx_digest);
        let proven = self
            .keeper
            .with_chain(|chain| chain.candidate_block_proof_valid(&block, &self.keeper.proofs));
        if !proven {
            return BAD_WORK;
        }
        if self.keeper.tip_while_still().hash != job.tip_hash {
            return "stale job: the chain has moved on";
        }
        // Checked and stored with the chain held still, as a block from
        // another node is: the newest block cannot change in between.
        if !self.keeper.place_on_tip(&block) {
            return "block rejected";
        }
        (self.say)(WorkSaid::Solved {
            height: block.height,
            hash: block.hash,
        });
        ""
    }

    /// Checks an answer from one of the pool's miners. An answer that
    /// meets the miner's own difficulty is recorded as a share; one that
    /// also meets the network's becomes a block. An empty answer is a share
    /// that was counted (Go: `submitShare`).
    ///
    /// Go: the block is placed before the miner is answered. Here it is
    /// left in `found` for the caller, who does not wait for it.
    fn submit_share(
        &self,
        pool: &PoolSide,
        client: &Client,
        job_id: &str,
        nonce_hex: &str,
        result_hex: &str,
        found: &mut Option<BlockShare>,
    ) -> &'static str {
        let keeper = &self.keeper;
        if keeper.is_changing() {
            return "stale job: the node is catching up with the network";
        }
        // A pool that has fallen behind the network hands out no new work,
        // and takes none in: a block found on the old work would be lost,
        // and shares for it would be paid for out of blocks that other work
        // earned.
        if self.switches.hold.load(Ordering::SeqCst) {
            return "stale job: the pool is waiting for the network";
        }
        let Some(job) = client.find_job(job_id) else {
            return "unknown or expired job";
        };
        let Some(of_pool) = job.pool.as_ref() else {
            return "unknown or expired job";
        };
        let address = locked(&client.address).clone();
        // Work made when the pool held no shares pays the whole block to
        // the miner it was made for. Once another address has a share it is
        // out of date, so that it cannot be kept back and used to take a
        // block that others now have a part in.
        if of_pool.no_shares && pool.record.has_shares_other_than(&address) {
            return "stale job: the pool's division has changed";
        }
        let Some(raw) = decode_hex(nonce_hex).filter(|raw| raw.len() == 4) else {
            return "malformed nonce";
        };
        let nonce = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
        // Work on a block that is no longer the newest is worth nothing to
        // the pool, and saying so costs no proof check.
        if keeper.tip_while_still().hash != job.tip_hash {
            return "stale job: the chain has moved on";
        }
        // Written down before it is checked: the same nonce sent again,
        // good or not, costs no second proof check.
        if !locked(&of_pool.seen).insert(nonce) {
            return DUPLICATE_SHARE;
        }
        let Some(blob) = pow_blob(&job.commitment, nonce) else {
            return "malformed job";
        };
        let network = keeper.network();
        let asked = job.asked_difficulty();
        // What the miner is asked for now, where that is more: see below.
        let asked_now = locked(&client.pace)
            .share_difficulty_for(&pool.settings, job.template.difficulty)
            .max(asked);
        // What was true before the wait for a turn may not be now, and
        // saying so costs no proof check.
        let turn = self.checks.wait(&client.host);
        if self.limits.struck_out(&client.host, keeper.clock.instant()) {
            return REFUSED_FOR_NOW;
        }
        if keeper.tip_while_still().hash != job.tip_hash {
            return "stale job: the chain has moved on";
        }
        // Not in the Go program, which checks every share the plain way: a
        // share is checked first the quick way, and taken on that answer
        // where it carries the work. Only the plain way refuses work, as
        // for a block (`made_items.rs` in `cvn-randomx`), so a share that
        // the quick way finds short is checked again the plain way. Short
        // means short of everything a share is held against below, or one
        // would be refused there on the quick answer (the fifth round of
        // outside review, part R17, F-3).
        let published = network.randomx_is_published_at(job.template.height);
        let quick = keeper
            .proofs
            .hash_quickly(published, &job.key, &blob)
            .map(|hash| work_value(&hash))
            .filter(|work| *work <= target_hex(asked_now))
            // Mining software sends the hash it found with the nonce. Where
            // that carries a block's work and the quick answer does not,
            // one of them is wrong, and the plain way says which: the block
            // was lost without a word (the same review, F-1).
            .filter(|work| {
                let block = target_hex(job.template.difficulty);
                let claims_a_block = || {
                    decode_hex(result_hex)
                        .and_then(|hash| <[u8; 32]>::try_from(hash).ok())
                        .is_some_and(|hash| work_value(&hash) <= block)
                };
                *work <= block || !claims_a_block()
            });
        let Some(work) = quick.or_else(|| {
            checked_work_value_at(
                network,
                job.template.height,
                &keeper.proofs,
                &job.key,
                &blob,
            )
        }) else {
            // Go: the nonce stays written down, and a miner that sends it
            // again, as mining software does with an answer it was told
            // the pool could not check, is told it is a duplicate and has
            // it counted against its address with the answers without the
            // work. That is mended here: what the pool could not check was
            // not handed in (number 153 in `PARITY.md`).
            locked(&of_pool.seen).remove(&nonce);
            return "the pool could not check this share";
        };
        drop(turn);
        if work > target_hex(asked) {
            return BAD_WORK;
        }
        // Go: work a miner was given before it was asked for more is
        // answered at what that work asked, for as long as the miner keeps
        // it. A miner could send nothing until it was asked for the least,
        // and then hand in shares against that work as fast as it found
        // them, each a writing to the pool's record. That is mended here:
        // an answer to such work is a share only if it meets what the
        // miner is asked for now, and weighs that. So a block found on it
        // is still a block; anything less is out of date (the third round
        // of outside review, part R11, W-02).
        let asked = asked_now;
        if work > target_hex(asked) {
            return "stale job: this miner is asked for more now";
        }
        let now = keeper.clock.unix();
        if let Err(fault) = pool
            .record
            .add_share(&address, asked, now, job.template.difficulty)
        {
            (self.say)(WorkSaid::Noted(format!(
                "{WARNING}{AS_PICTURE} [POOL] A share could not be recorded: {fault}"
            )));
            return "the pool could not record this share";
        }
        locked(&client.pace).note_share(
            &pool.settings,
            asked,
            keeper.clock.instant(),
            job.template.difficulty,
        );
        if work <= target_hex(job.template.difficulty) {
            *found = Some(BlockShare {
                job: Arc::clone(&job),
                finder: address,
                nonce,
                at: now,
            });
        }
        ""
    }

    /// Has a block placed on a thread of its own, or on this one where the
    /// machine will not start another.
    fn place_beside(self: &Arc<Self>, share: BlockShare) {
        let (server, placed) = (Arc::clone(self), share.clone());
        let started = std::thread::Builder::new().spawn(move || server.pool_block_found(&placed));
        if started.is_err() {
            self.pool_block_found(&share);
        }
    }

    /// Places a block one of the pool's miners found and records it with
    /// the division of its reward. The share that found it is already
    /// recorded, and stays recorded whatever becomes of the block (Go:
    /// `poolBlockFound`).
    ///
    /// The block's proof is worked out the plain way here, unless the share
    /// was taken on that already. A share may be taken on the quick answer
    /// alone, and a block may not: one without the work would be refused by
    /// every other node, and the pool would mine on it and pay out of it
    /// (the fifth round of outside review, part R17, F-2).
    ///
    /// One block is checked at a time. Every miner works on the same newest
    /// block, so of two found while the first is checked only one can be
    /// placed; checked side by side on one core, both took twice as long,
    /// and the miners worked on the old block meanwhile.
    fn pool_block_found(&self, share: &BlockShare) {
        let keeper = &self.keeper;
        let BlockShare {
            job,
            finder,
            nonce,
            at,
        } = share;
        let (Some(pool), Some(of_pool)) = (&self.pool, job.pool.as_ref()) else {
            return;
        };
        let mut block = job.block();
        block.nonce = i64::from(*nonce);
        block.hash = block_hash_with_digest(&block, &job.tx_digest);
        let too_late = || {
            (self.say)(WorkSaid::Noted(format!(
                "{PICK}{AS_PICTURE} [POOL] A miner found block #{}, but the chain had moved on before it could be placed.",
                block.height
            )));
        };
        let _placing = locked(&self.placing);
        if keeper.tip_while_still().hash != job.tip_hash {
            too_late();
            return;
        }
        if !keeper.with_chain(|chain| chain.candidate_block_proof_valid(&block, &keeper.proofs)) {
            (self.say)(WorkSaid::Announced(format!(
                "{WARNING}{AS_PICTURE} [POOL] Block #{} was not placed: a miner's share was taken for it, but its proof could not be confirmed. If this is said again, start the node with CVN_NO_JIT=1 and report it.",
                block.height
            )));
            return;
        }
        let reward_units = block.transactions.first().map_or(0, |reward| {
            reward.outputs.iter().fold(0i64, |sum, output| {
                sum.saturating_add(output.amount.units())
            })
        });
        // Written into the record first, and placed second. A program
        // stopped between the two then leaves a block in the record that is
        // not in the chain, which is found out and counted as lost like any
        // other. The other way round it would leave a block in the chain
        // that the record never heard of, and the parts it paid the pool's
        // address owed to nobody.
        let found = match pool.record.add_block(Found {
            height: block.height,
            hash: block.hash.clone(),
            at: *at,
            finder: finder.clone(),
            difficulty: block.difficulty,
            reward_units,
            window_work: of_pool.window_work,
            parts: of_pool.parts.clone(),
            pool_output: of_pool.pool_output,
            pool_units: of_pool.pool_units,
        }) {
            Ok(found) => found,
            Err(fault) => {
                (self.say)(WorkSaid::Announced(format!(
                    "{WARNING}{AS_PICTURE} [POOL] Block #{} was found, but could not be written into the pool's record, and was not placed: {fault}",
                    block.height
                )));
                return;
            }
        };
        // Checked and stored with the chain held still, as every other
        // block is.
        if !keeper.place_on_tip(&block) {
            pool.record.drop_block(block.height, &block.hash);
            too_late();
            return;
        }
        (self.say)(WorkSaid::PoolFound {
            height: block.height,
            hash: block.hash,
            reward_units: found.reward_units,
            addresses: found.parts.len(),
        });
    }

    /// Serves every miner that connects, each on a thread of its own, for
    /// as long as the program runs (Go: `serveMiningWork`).
    pub fn serve(self: &Arc<Self>, listener: TcpListener) {
        self.serve_callers(listener.incoming());
    }

    /// The same for what a listener gives, one after another: a
    /// connection, or why none could be taken.
    pub fn serve_callers(
        self: &Arc<Self>,
        callers: impl Iterator<Item = std::io::Result<TcpStream>>,
    ) {
        for stream in callers {
            // Go: any refusal to hand over a connection ends the serving
            // for good. The system refuses for a moment when the program
            // has as many files open as it may, or when a caller hung up
            // before it was taken; the work server then waits a little and
            // goes on (the third round of outside review, part R11, W-01).
            let Ok(stream) = stream else {
                std::thread::sleep(TAKE_AGAIN_AFTER);
                continue;
            };
            // Go: every caller is given a thread of its own, and is asked
            // there whether there is a place for it. A place is asked for
            // here first, so that a caller without one costs no thread
            // (the third round of outside review, part R11, W-04).
            let Some((client, limited)) = self.let_in(stream) else {
                continue;
            };
            let (server, served) = (Arc::clone(self), Arc::clone(&client));
            let started =
                std::thread::Builder::new().spawn(move || server.attend(&served, limited));
            match started {
                Ok(_) => {
                    self.threads_begun.fetch_add(1, Ordering::SeqCst);
                }
                // A machine that will not start one more thread turns the
                // miner away, and its place is free again.
                Err(_) => self.let_go(&client, limited),
            }
        }
    }

    /// Serves one miner until it leaves or is turned away (Go:
    /// `handleStratumClient`).
    pub fn handle(self: &Arc<Self>, stream: TcpStream) {
        if let Some((client, limited)) = self.let_in(stream) {
            self.attend(&client, limited);
        }
    }

    /// Takes a place for a caller, or hangs up on it where there is none.
    /// It gives the miner, and whether it is held to the limits.
    fn let_in(&self, stream: TcpStream) -> Option<(Arc<Client>, bool)> {
        let remote = stream.peer_addr().ok()?;
        let from = remote.ip().to_canonical();
        // A caller that came over IPv4 to a listener that takes both is
        // named by its IPv4 address, as the Go program names it.
        let remote = SocketAddr::new(from, remote.port());
        // Go: an address with a zone (one that is good on one network link
        // only) keeps its zone in the name the limits know it by, and each
        // such address is then counted for itself. That is mended here: the
        // zone is left out. Such a miner is still counted for itself, under
        // its whole link-local address, and not under the first 64 bits,
        // which every rig on the local network shares (number 32 in
        // `PARITY.md`, see `address_key`).
        let client = Arc::new(Client {
            stream,
            writing: Mutex::new(()),
            remote,
            host: address_key(&from.to_string()),
            address: Mutex::new(self.own_address.clone()),
            session: Mutex::new(String::new()),
            jobs: Mutex::new((Vec::new(), None)),
            done: AtomicBool::new(false),
            pace: Mutex::new(MinerPace::default()),
            worked: AtomicBool::new(false),
        });
        // A node that mines for itself holds every miner that is not on
        // this machine to limits: its owner may have opened the work port
        // to others. The owner's miner on this machine itself is not
        // counted.
        // A pool holds every miner to them, wherever it is.
        let limited = self.pool.is_some() || !is_this_machine(from);
        if limited && !self.limits.admit(&client.host, self.keeper.clock.instant()) {
            let _ = client.stream.shutdown(Shutdown::Both);
            return None;
        }
        Some((client, limited))
    }

    /// Gives a miner's place back and hangs up.
    fn let_go(&self, client: &Client, limited: bool) {
        if limited {
            self.limits.release(&client.host);
        }
        let _ = client.stream.shutdown(Shutdown::Both);
    }

    /// The conversation with a miner that has a place, and what is said
    /// and counted when it is over.
    fn attend(self: &Arc<Self>, client: &Arc<Client>, limited: bool) {
        let remote = client.remote;
        let logged_in = self.converse(client, limited);
        client.done.store(true, Ordering::SeqCst);
        if client.worked.load(Ordering::SeqCst) {
            self.working.fetch_sub(1, Ordering::SeqCst);
        }
        if logged_in {
            if !limited {
                self.switches
                    .own_machine_miners
                    .fetch_sub(1, Ordering::SeqCst);
            }
            let remaining = self.switches.external_miners.fetch_sub(1, Ordering::SeqCst) - 1;
            if self.pool.is_some() {
                (self.say)(WorkSaid::Noted(format!(
                    "{PICK}{AS_PICTURE} [POOL] A miner left: {} ({remote}).",
                    locked(&client.address)
                )));
            } else {
                (self.say)(WorkSaid::Noted(format!(
                    "{PICK}{AS_PICTURE} [WORK SERVER] External miner disconnected: {remote}"
                )));
            }
            // The owner is told when the last one leaves, not about each.
            if remaining == 0 && self.pool.is_none() {
                (self.say)(WorkSaid::Announced(format!(
                    "{PICK}{AS_PICTURE} [WORK SERVER] No external miner is connected any more. The built-in miner takes over."
                )));
            }
        }
        self.let_go(client, limited);
    }

    /// The conversation with one miner. It says whether the miner logged
    /// in.
    fn converse(self: &Arc<Self>, client: &Arc<Client>, limited: bool) -> bool {
        let clock = &self.keeper.clock;
        let mut logged_in = false;
        let mut bad_work = 0;
        let opened = Instant::now();
        let mut lines = Lines::default();
        loop {
            // A connection that has not logged in is given so long from when
            // it opened, however much else it sends: a stranger cannot hold
            // a place by saying it is still there.
            let until = if logged_in {
                Instant::now() + IDLE_TIMEOUT
            } else {
                opened + self.settings.login_within
            };
            let Some(line) = lines.next(&client.stream, until) else {
                return logged_in;
            };
            let Ok(request) = read_request(&line) else {
                return logged_in;
            };
            let id = request.id.as_deref();
            match request.method.as_str() {
                "login" => {
                    let params = request.params.as_deref().unwrap_or(b"");
                    let login = read_texts_leniently(params, &["login"]).remove(0);
                    // The login is the address to pay. Mining software often
                    // adds a suffix after a dot or a plus sign; only the
                    // address is kept.
                    let mut login = login.trim();
                    if let Some(cut) = login.find(['.', '+']).filter(|cut| *cut > 0) {
                        login = &login[..cut];
                    }
                    // Anything that is not an address is refused outright:
                    // paying this node's own address instead would take the
                    // miner's work without telling them, and paying the text
                    // as given would burn it.
                    if !looks_like_address(login) {
                        client.reply_error(
                            id,
                            &format!(
                                "log in with a CVN wallet address: {}",
                                address_form_description()
                            ),
                        );
                        return logged_in;
                    }
                    // Nobody mines at a pool for the pool's own address. Its
                    // part of every reward would be paid to the pool with
                    // the parts too small for a block, and owed by the pool
                    // to itself for ever (number 154 in `PARITY.md`; the Go
                    // program takes the login).
                    if self
                        .pool
                        .as_ref()
                        .is_some_and(|pool| pool.address.trim() == login)
                    {
                        client.reply_error(id, POOLS_OWN_ADDRESS);
                        return logged_in;
                    }
                    // One connection works for one address.
                    let address = locked(&client.address).clone();
                    if logged_in && login != address {
                        if !client.reply_error(
                            id,
                            &format!(
                                "this connection is already logged in as {address}; connect again to mine for another address"
                            ),
                        ) {
                            return logged_in;
                        }
                        continue;
                    }
                    // Logging in again as the same address is answered with
                    // the work last given, within the same limit as a
                    // request for fresh work.
                    if logged_in
                        && let Some(newest) =
                            client.newest_job_if_fresh(clock.instant(), &self.settings)
                    {
                        let session = locked(&client.session).clone();
                        if !client.reply(id, &login_result(&session, &newest)) {
                            return logged_in;
                        }
                        continue;
                    }
                    *locked(&client.address) = login.to_string();
                    if let Some(pool) = &self.pool
                        && !logged_in
                    {
                        locked(&client.pace).begin(&pool.settings, clock.instant());
                    }
                    let Some(job) = self.new_job(client) else {
                        client.reply_error(id, "the node is not ready to hand out work yet");
                        return logged_in;
                    };
                    let session = format!("{:x}", self.next_serial());
                    *locked(&client.session) = session.clone();
                    if !client.reply(id, &login_result(&session, &job)) {
                        return logged_in;
                    }
                    if !logged_in {
                        logged_in = true;
                        // The owner is told when the first one arrives, not
                        // about each.
                        let connected =
                            self.switches.external_miners.fetch_add(1, Ordering::SeqCst) + 1;
                        // A connection that is held to no limits is one
                        // from this machine itself.
                        if !limited {
                            self.switches
                                .own_machine_miners
                                .fetch_add(1, Ordering::SeqCst);
                        }
                        let line = format!(
                            "{PICK}{AS_PICTURE} [WORK SERVER] External miner connected from {}, paying {login}.",
                            client.remote
                        );
                        if self.pool.is_some() {
                            (self.say)(WorkSaid::Noted(format!(
                                "{PICK}{AS_PICTURE} [POOL] A miner joined: {login} ({}).",
                                client.remote
                            )));
                        } else if connected == 1 {
                            (self.say)(WorkSaid::Announced(format!(
                                "{line} The built-in miner is paused."
                            )));
                        } else {
                            (self.say)(WorkSaid::Noted(line));
                        }
                        let (server, pushed_to) = (Arc::clone(self), Arc::clone(client));
                        let last_tip = job.tip_hash.clone();
                        let _ = std::thread::Builder::new()
                            .spawn(move || server.push_jobs(&pushed_to, last_tip));
                    }
                }
                "submit" => {
                    if !logged_in {
                        client.reply_error(id, "log in first");
                        return logged_in;
                    }
                    let params = request.params.as_deref().unwrap_or(b"");
                    let given = read_texts_leniently(params, &["job_id", "nonce", "result"]);
                    let mut found = None;
                    // Go: an address refused for a while is refused new
                    // connections, and goes on being served on those it
                    // holds. Here they end too (the fifth round of outside
                    // review, part R17, F-4).
                    let refused = match &self.pool {
                        _ if limited && self.limits.struck_out(&client.host, clock.instant()) => {
                            REFUSED_FOR_NOW
                        }
                        Some(pool) => self.submit_share(
                            pool, client, &given[0], &given[1], &given[2], &mut found,
                        ),
                        None => self.submit(client, &given[0], &given[1]),
                    };
                    if refused.is_empty()
                        && self.pool.is_some()
                        && !client.worked.swap(true, Ordering::SeqCst)
                    {
                        self.working.fetch_add(1, Ordering::SeqCst);
                    }
                    if refused.is_empty() {
                        // The block is placed whether or not the miner that
                        // found it is still there to be answered, and the
                        // shares the miner sends meanwhile do not wait for
                        // it: waiting, they came too late.
                        if let Some(share) = found {
                            self.place_beside(share);
                        }
                        if !client.reply(id, r#"{"status":"OK"}"#) {
                            return logged_in;
                        }
                        continue;
                    }
                    if !client.reply_error(id, refused) || refused == REFUSED_FOR_NOW {
                        return logged_in;
                    }
                    // Every answer that does not carry the work costs this
                    // node a proof check. A miner that keeps sending them is
                    // faulty or hostile, and is disconnected. Answers that
                    // were good but arrived after the chain moved on are not
                    // counted.
                    // On a pool a share handed in twice is counted with
                    // them.
                    if refused == BAD_WORK || refused == DUPLICATE_SHARE {
                        if limited
                            && self.limits.note_bad_work(
                                &client.host,
                                clock.instant(),
                                &self.settings,
                            )
                        {
                            let server = if self.pool.is_some() {
                                "POOL"
                            } else {
                                "WORK SERVER"
                            };
                            (self.say)(WorkSaid::Noted(format!(
                                "{PICK}{AS_PICTURE} [{server}] Refusing {} for a while: too many answers without the work.",
                                client.host
                            )));
                            return logged_in;
                        }
                        bad_work += 1;
                        if bad_work >= BAD_WORK_LIMIT {
                            (self.say)(WorkSaid::Noted(format!(
                                "{PICK}{AS_PICTURE} [WORK SERVER] Disconnecting {}: too many answers without the work.",
                                client.remote
                            )));
                            return logged_in;
                        }
                    }
                }
                "keepalived" => {
                    if !client.reply(id, r#"{"status":"KEEPALIVED"}"#) {
                        return logged_in;
                    }
                }
                "getjob" => {
                    // Go: a request for work is answered before a miner has
                    // logged in, with work that pays the node's own
                    // address. That is mended here: it is refused as an
                    // answer sent before a login is, and the connection is
                    // closed (the first part of number 84 in `PARITY.md`).
                    // The miner the notes for authors of mining software
                    // name, the CVN edition of XMRig, logs in first.
                    if !logged_in {
                        client.reply_error(id, "log in first");
                        return logged_in;
                    }
                    // Fresh work is built at most once a second for one
                    // miner. Asked more often, it is sent the work it was
                    // given last.
                    if let Some(newest) =
                        client.newest_job_if_fresh(clock.instant(), &self.settings)
                    {
                        client.reply(id, &newest.described());
                    } else if let Some(job) = self.new_job(client) {
                        client.reply(id, &job.described());
                    } else {
                        client.reply_error(id, "no work available");
                    }
                }
                _ => {
                    if !client.reply_error(id, "unknown method") {
                        return logged_in;
                    }
                }
            }
        }
    }

    /// Builds fresh work for a miner and remembers it (Go: `newJob`).
    fn new_job(&self, client: &Client) -> Option<Arc<Job>> {
        let address = locked(&client.address).clone();
        let job = match &self.pool {
            Some(pool) => Arc::new(self.build_pool_job(pool, client, &address)?),
            None => Arc::new(self.build_job(&address)?),
        };
        let mut jobs = locked(&client.jobs);
        jobs.1 = Some(self.keeper.clock.instant());
        jobs.0.push(Arc::clone(&job));
        if jobs.0.len() > JOBS_KEPT {
            let extra = jobs.0.len() - JOBS_KEPT;
            jobs.0.drain(..extra);
        }
        Some(job)
    }

    /// Work for one of a pool's miners. The block's reward pays the miners
    /// who did the recent work, as that work stands now.
    fn build_pool_job(&self, pool: &PoolSide, client: &Client, address: &str) -> Option<Job> {
        let network = self.keeper.network();
        let limits = RewardLimits {
            min_output_units: network.minimum_output_units(),
            max_outputs: REWARD_MAX_OUTPUTS,
        };
        let divided = RefCell::new(None);
        let divide = |total_units: i64, difficulty: i64| {
            let (shared, counted_over) = pool.record.division(window_work(difficulty), total_units);
            let no_shares = shared.is_empty();
            let reward = reward_outputs(
                &shared,
                &pool.address,
                address,
                total_units,
                pool.settings.in_block_floor_units,
                limits,
            );
            let outputs = if reward.outputs.is_empty() {
                GoList::null()
            } else {
                GoList::from(
                    reward
                        .outputs
                        .iter()
                        .map(|(recipient, units)| Output {
                            recipient: recipient.clone(),
                            amount: Amount::from_units(*units),
                        })
                        .collect::<Vec<_>>(),
                )
            };
            *divided.borrow_mut() = Some((reward, counted_over, no_shares));
            outputs
        };
        let mut job = self.build_job_divided(&pool.address, Some(&divide))?;
        // A block whose reward is too small to be a coin pays nobody, and
        // nobody is asked how to divide it.
        let (reward, counted_over, no_shares) = divided.into_inner().unwrap_or_default();
        job.pool = Some(Arc::new(PoolJob {
            share_difficulty: locked(&client.pace)
                .share_difficulty_for(&pool.settings, job.template.difficulty),
            seen: Mutex::new(HashSet::new()),
            parts: reward.division,
            pool_output: reward.pool_output,
            pool_units: reward.pool_units,
            window_work: counted_over,
            no_shares,
        }));
        Some(job)
    }

    /// Sends a miner new work whenever the newest block changes, and at
    /// least every `job_refresh` of the settings, so that the block's date stays current
    /// (Go: `pushJobs`).
    fn push_jobs(&self, client: &Client, mut last_tip: String) {
        let clock = &self.keeper.clock;
        let mut last_sent = clock.instant();
        loop {
            std::thread::sleep(TIP_POLL);
            if client.done.load(Ordering::SeqCst) {
                return;
            }
            let tip = self.keeper.tip_while_still();
            let tip_hash = tip.hash;
            // On a pool, a miner whose difficulty has just been changed is
            // sent work at the new one straight away.
            let mut retargeted = false;
            if let Some(pool) = &self.pool {
                let mut pace = locked(&client.pace);
                pace.ease_if_quiet(&pool.settings, clock.instant(), tip.difficulty);
                retargeted = pace.take_changed();
                drop(pace);
                // Work that paid the whole block to this miner is replaced
                // as soon as another miner has a share.
                let alone = locked(&client.jobs)
                    .0
                    .last()
                    .and_then(|newest| newest.pool.as_ref())
                    .is_some_and(|of_pool| of_pool.no_shares);
                if alone && pool.record.has_shares_other_than(&locked(&client.address)) {
                    retargeted = true;
                }
            }
            if tip_hash == last_tip
                && clock.instant().saturating_duration_since(last_sent) < self.settings.job_refresh
                && !retargeted
            {
                continue;
            }
            let Some(job) = self.new_job(client) else {
                continue;
            };
            last_tip = job.tip_hash.clone();
            last_sent = clock.instant();
            let pushed = format!(
                r#"{{"jsonrpc":"2.0","method":"job","params":{}}}"#,
                job.described()
            );
            if !client.send(&pushed) {
                return;
            }
        }
    }

    /// Starts the work server if this network mines with RandomX and has a
    /// port for it, and gives the address it listens on (Go:
    /// `StartMiningWorkServer`). `port` is the network's port for mining
    /// work; `args` is the command line, where `--mining-listen ADDRESS`
    /// opens the server to other machines.
    pub fn start(self: &Arc<Self>, port: i64, args: &[String]) -> Option<SocketAddr> {
        if port <= 0 || !network_uses_randomx(self.keeper.network()) {
            return None;
        }
        let mut host = "127.0.0.1";
        if let Some(pool) = &self.pool {
            host = &pool.listen_host;
        }
        for (place, arg) in args.iter().enumerate() {
            if arg == "--mining-listen" && place + 1 < args.len() {
                host = &args[place + 1];
            }
        }
        // At the address named, or at every address of the machine when
        // `--mining-listen` is given an empty one, as Go's library reads
        // it (`listen_on`).
        let address = join_host_port(host, port);
        let opened = match u16::try_from(port) {
            Ok(port) => listen_on(host, port),
            Err(_) => TcpListener::bind(&address),
        };
        let listener = match opened {
            Ok(listener) => listener,
            Err(fault) => {
                // As the Go library words it, as near as the system's own
                // words allow.
                let fault = listen_fault(&address, &fault);
                (self.say)(WorkSaid::Announced(format!(
                    "{WARNING}{AS_PICTURE} [WORK SERVER] Could not listen on port {port}: {fault}"
                )));
                return None;
            }
        };
        let address = listener.local_addr().ok()?;
        let server = Arc::clone(self);
        std::thread::Builder::new()
            .spawn(move || server.serve(listener))
            .ok()?;
        if self.pool.is_none() {
            (self.say)(WorkSaid::Announced(format!(
                "{PICK}{AS_PICTURE} [WORK SERVER] External miners can connect to {address}."
            )));
        }
        Some(address)
    }
}

/// A host and a port as one address. A host with a colon in it is put in
/// square brackets (Go: `net.JoinHostPort`).
fn join_host_port(host: &str, port: i64) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// What a login is answered with.
fn login_result(session: &str, job: &Job) -> String {
    format!(
        r#"{{"extensions":["algo"],"id":{},"job":{},"status":"OK"}}"#,
        quoted(session),
        job.described()
    )
}

// ---------------------------------------------------------------------------
// One miner
// ---------------------------------------------------------------------------

struct Client {
    stream: TcpStream,
    /// Held while a line is written, so that work pushed to the miner and
    /// an answer to it do not run into each other.
    writing: Mutex<()>,
    remote: SocketAddr,
    /// The name the limits keep for the address it connected from.
    host: String,
    /// The address its work pays.
    address: Mutex<String>,
    session: Mutex<String>,
    /// The work it was given, oldest first, and when the last was built.
    jobs: Mutex<(Vec<Arc<Job>>, Option<Instant>)>,
    /// Set when the conversation is over.
    done: AtomicBool,
    /// On a pool: this miner's own difficulty.
    pace: Mutex<MinerPace>,
    /// On a pool: it has handed in a share the pool took, and is counted
    /// among the miners at work.
    worked: AtomicBool,
}

impl Client {
    /// Writes one line within the time allowed.
    fn send(&self, message: &str) -> bool {
        self.send_bytes(message.as_bytes())
    }

    fn send_bytes(&self, message: &[u8]) -> bool {
        let _writing = locked(&self.writing);
        let mut line = Vec::with_capacity(message.len() + 1);
        line.extend_from_slice(message);
        line.push(b'\n');
        let until = Instant::now() + WRITE_WITHIN;
        let mut gone = 0;
        let mut stream = &self.stream;
        while gone < line.len() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() || stream.set_write_timeout(Some(left)).is_err() {
                return false;
            }
            match stream.write(&line[gone..]) {
                Ok(0) => return false,
                Ok(count) => gone += count,
                Err(fault) if fault.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return false,
            }
        }
        true
    }

    /// The number a request came with, as it is written back.
    /// The number a request came with, as it is written back: without
    /// blank space, and byte for byte otherwise, bytes that are no text
    /// among them.
    fn id_written(id: Option<&[u8]>) -> Vec<u8> {
        id.and_then(compacted).unwrap_or_else(|| b"null".to_vec())
    }

    /// An answer: what stands before the request's number, the number, and
    /// what stands after it.
    fn answer(&self, before: &str, id: Option<&[u8]>, after: &str) -> bool {
        let mut message = before.as_bytes().to_vec();
        message.extend(Client::id_written(id));
        message.extend_from_slice(after.as_bytes());
        self.send_bytes(&message)
    }

    fn reply(&self, id: Option<&[u8]>, result: &str) -> bool {
        self.answer(
            r#"{"error":null,"id":"#,
            id,
            &format!(r#","jsonrpc":"2.0","result":{result}}}"#),
        )
    }

    fn reply_error(&self, id: Option<&[u8]>, message: &str) -> bool {
        self.answer(
            &format!(
                r#"{{"error":{{"code":-1,"message":{}}},"id":"#,
                quoted(message)
            ),
            id,
            r#","jsonrpc":"2.0","result":null}"#,
        )
    }

    fn find_job(&self, id: &str) -> Option<Arc<Job>> {
        locked(&self.jobs)
            .0
            .iter()
            .find(|job| job.id == id)
            .cloned()
    }

    /// The work this miner was given last, if that was less than the
    /// allowed span ago.
    fn newest_job_if_fresh(&self, now: Instant, settings: &WorkSettings) -> Option<Arc<Job>> {
        let jobs = locked(&self.jobs);
        let newest = jobs.0.last()?;
        let last = jobs.1?;
        (now.saturating_duration_since(last) < settings.job_at_most_every)
            .then(|| Arc::clone(newest))
    }
}

/// Reads a connection a line at a time, as Go's `bufio.Reader.ReadLine`
/// does with a buffer of `LINE_LIMIT` bytes: a line ends at a newline, with
/// a carriage return before it taken off; what is left at the end without a
/// newline is a line; and a line that does not fit the buffer ends the
/// reading.
#[derive(Default)]
struct Lines {
    held: Vec<u8>,
    ended: bool,
}

impl Lines {
    fn next(&mut self, stream: &TcpStream, until: Instant) -> Option<Vec<u8>> {
        loop {
            let within = &self.held[..self.held.len().min(LINE_LIMIT)];
            if let Some(end) = within.iter().position(|byte| *byte == b'\n') {
                let mut line: Vec<u8> = self.held.drain(..=end).collect();
                line.pop();
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                return Some(line);
            }
            if self.held.len() >= LINE_LIMIT {
                return None;
            }
            if self.ended {
                if self.held.is_empty() {
                    return None;
                }
                return Some(std::mem::take(&mut self.held));
            }
            let mut piece = [0u8; 4096];
            let room = (LINE_LIMIT - self.held.len()).min(piece.len());
            match ReadUntil::new(stream, until).read(&mut piece[..room]) {
                Ok(0) => self.ended = true,
                Ok(count) => self.held.extend_from_slice(&piece[..count]),
                Err(fault) if fault.kind() == std::io::ErrorKind::Interrupted => {}
                // Whatever stops the reading, what has come of a line so
                // far is a line, as it is for Go's reader: a request sent
                // without its newline is answered when the time for
                // reading runs out.
                Err(_) => {
                    if self.held.is_empty() {
                        return None;
                    }
                    return Some(std::mem::take(&mut self.held));
                }
            }
        }
    }
}
