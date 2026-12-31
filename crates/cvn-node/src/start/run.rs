//! The order a node is started in, and the work that goes on while it runs
//! (Go: `Run` in `main.go`, and the loops it starts).
//!
//! It is in three steps, so that each can be tried by itself. `decide`
//! reads what the owner chose and ends the program where the Go program
//! ends it, or gives a plan. `start` opens the chain file, joins the node
//! to its networking, opens its ports and starts its work. `keep_window`
//! redraws the miner's window, and does not come back.
//!
//! A run that pays out from a pool (`pool_pay.rs`) or mines at one
//! (`pool_mine.rs`) ends in `decide`: neither starts a node.

use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use cvn_core::pow::RandomX;
pub use cvn_core::recovery::recovery_words_lines;
use cvn_net::bitcoin_peers::{BitcoinFollower, BitcoinSetting, BitcoinSources};
use cvn_net::known::KnownNodes;
use cvn_net::listen::{listen_fault, listen_on};
use cvn_net::moment::Moment;
use cvn_net::private::{PRIVACY_WATCH_EVERY, PrivacyWatch, privacy_requested};
use cvn_net::router;
use cvn_net::standing::{good_records_file, refusals_file, write_whole};
use cvn_net::uplink::Uplinks;
use cvn_store::{OpenError, StoredChain};
use cvn_wallet::keys::new_key_pair;

use super::backups::{BackupSchedule, run_backup_command};
use super::chosen::{
    self, Getenv, Miner, SettingsFile, chosen_miner, fast_miner_unpacked, has_argument,
    mining_switched_off, names_with_other_capitals, network_named_twice, node_mine_requested,
    pool_address_requested, pool_fee_requested, pool_mine_place, pool_mine_requested,
    pool_mine_target, pool_pay_requested, read_settings, requested_network_name,
    resolve_miner_address, seeds_given, seeds_not_used_line, settings_problem,
    unreadable_seeds_lines, work_server_requested,
};
use super::ending;
use super::fast_miner::{self, ReportedSpeed, fast_miner_arguments, locate_fast_miner};
use super::join_check::{Asking, Outcome, join_before_mining};
use super::newer_release;
use super::places::{self, genesis_shown, listen_address, select_network};
use super::pool::{PoolRunning, run_pool_backup_command, start_pool};
use super::pool_mine::{PoolMine, run_node_miner, run_pool_miner};
use super::pool_pay::run_pool_pay;
use super::speed_test;
use super::voice::{Voice, file_stamp_at};
use super::wallet::{WalletWorld, run_text_wallet};
use super::window::{self, DASHBOARD_INTERVAL, Readings, Shown, Speeds};
use crate::anchor_wait::{
    ANCHOR_FRESHNESS, AnchorTrouble, AnchorWait, Outside, anchor_lookup_allowed, argument_value,
    follower_for_anchor, resolve_genesis_anchor, wait_for_genesis_anchor,
};
use crate::built_in_miner::{MinerSaid, MinerSwitches, mining_threads, mining_worker};
use crate::genesis_watch::{GENESIS_WATCH_INTERVAL, GenesisWatch, anchor_warning, genesis_warning};
use crate::joined::{self, JoinedNode, join};
use crate::keeper::{Clock, Others};
use crate::miner::{MINING_READINESS_INTERVAL, MiningHold, probe_peer_heights};
use crate::pages::{Pages, StatusPages, SyncPages, explorer_page};
use crate::said::Said;
use crate::web::{self, Limits, Serving, Site};
use crate::work_server::{WorkSaid, WorkServer, WorkSettings, network_uses_randomx};

const PICK: char = char::from_u32(0x26cf).unwrap();
const WARNING: char = char::from_u32(0x26a0).unwrap();
const GEAR: char = char::from_u32(0x2699).unwrap();
const AS_PICTURE: char = char::from_u32(0xfe0f).unwrap();
/// The long dash in the line that names the network.
const LONG_DASH: char = char::from_u32(0x2014).unwrap();

/// How often the watchdog looks whether this node has fallen behind.
pub const LAG_WATCH_EVERY: Duration = Duration::from_secs(60);
/// How often it does while no node pushes blocks to this one, and one has
/// said that it has no place left to or a call to one has failed or been
/// hung up on.
pub const LAG_WATCH_WITHOUT_A_FEED: Duration = Duration::from_secs(5);

/// Whether it is time to compare this node's chain with the others'.
/// `live` is how many nodes push blocks to this one, `without_place` how
/// many said they have no place left to, and `lost_a_call` whether a call
/// this node made failed or was hung up on with no feed opened since.
pub fn lag_watch_is_due(
    since_last: Duration,
    live: usize,
    without_place: usize,
    lost_a_call: bool,
) -> bool {
    // Until 15 December 2026 only a node that had been told it has no
    // place looked every five seconds. A node every seed hung up on, all
    // 600 of their places being taken, was told nothing and looked once a
    // minute (the third round of outside review, part R11, C-01).
    since_last >= LAG_WATCH_EVERY
        || (live == 0
            && (without_place > 0 || lost_a_call)
            && since_last >= LAG_WATCH_WITHOUT_A_FEED)
}

/// The same, read off the connections a node keeps.
pub fn lag_watch_is_due_for(since_last: Duration, uplinks: &Uplinks) -> bool {
    lag_watch_is_due(
        since_last,
        uplinks.live_count(),
        uplinks.without_place_count(),
        uplinks.has_lost_a_call(),
    )
}
/// How often the next day's checking engine is looked to.
pub const KEY_WARMER_EVERY: Duration = Duration::from_secs(30);
/// How often the tables of addresses are gone through.
pub const JANITOR_EVERY: Duration = Duration::from_secs(10 * 60);
/// How long a chain file another program holds is waited for before it is
/// tried again (Go's database library: 50 milliseconds, for ever).
pub const FILE_IN_USE_RETRY: Duration = Duration::from_millis(50);
/// How long such a file is waited for before the owner is told what the
/// node waits for.
pub const FILE_IN_USE_TOLD_AFTER: Duration = Duration::from_secs(5);
/// How often the owner is told again while the node goes on waiting.
pub const FILE_IN_USE_TOLD_EVERY: Duration = Duration::from_secs(60);
/// How often what the parts of the node have to say is collected and said.
pub const SAID_EVERY: Duration = Duration::from_millis(100);
/// How often the settings file is looked at for a changed list of nodes.
pub const SETTINGS_LOOKED_AT_EVERY: Duration = Duration::from_secs(1);
/// How often the names among the nodes the owner named are looked up
/// again while the node runs, so that the numbers they stand for are never
/// refused (number 37 in `PARITY.md`; the Go program looks no name up).
pub const NAMES_LOOKED_UP_EVERY: Duration = Duration::from_secs(10 * 60);
/// How often the file of nodes remembered is written, if it has changed.
pub const KNOWN_NODES_SAVED_EVERY: Duration = Duration::from_secs(30);
/// How often the files of refusals and of good records are written, if
/// they have changed.
pub const STANDING_FILES_SAVED_EVERY: Duration = Duration::from_secs(5);
/// How long the router is left alone after the node starts, so that the
/// first lines are shown first.
pub const ROUTER_ASKED_AFTER: Duration = Duration::from_millis(500);

/// Makes the RandomX engine ready for a key.
pub type MakeReady = Arc<dyn Fn(&[u8], bool) -> bool + Send + Sync>;

/// The program's answer when the pool's address it was given is refused:
/// what is no address, names a port the network keeps for something else,
/// or is an address where no pool can be (number 189). It is an answer of its own so that the launcher that kept the
/// address can forget it (`LaunchMinerPool.bat`). The Go program answers 1,
/// as for any refusal (number 170 in `PARITY.md`). 2 is a fault's.
pub const POOL_ADDRESS_REFUSED: i32 = 3;

/// What a program is handed of the machine it runs on. A test stands in
/// for any of it.
pub struct Program {
    /// The command line, the program's own name first.
    pub args: Vec<String>,
    /// The environment (Go: `os.Getenv`).
    pub getenv: Arc<dyn Fn(&str) -> String + Send + Sync>,
    /// The folder the program was started in: the settings file, the chain
    /// file and the files of nodes are there.
    pub folder: PathBuf,
    /// The folder the program's own file is in, if that can be found out.
    pub program_folder: Option<PathBuf>,
    pub voice: Arc<Voice>,
    pub clock: Arc<dyn Clock>,
    /// The RandomX engine, shared by checking and mining.
    pub engine: Arc<dyn RandomX + Send + Sync>,
    /// Makes the engine ready for a key, and says whether there was
    /// anything to make. The second value says whether the key's programs
    /// are to be made as published RandomX makes them.
    pub make_ready: MakeReady,
    /// How many processor threads the machine has.
    pub cores: usize,
    /// Whether what the program prints goes to a terminal a person can
    /// see, and not to a file, a pipe or a service log.
    pub on_screen: bool,
    /// How many lines the terminal shows, or nought if that is not known.
    pub terminal_rows: Arc<dyn Fn() -> i64 + Send + Sync>,
    /// Clears the terminal before the window is drawn.
    pub clear_screen: Arc<dyn Fn() + Send + Sync>,
    /// The Bitcoin network and the block explorers.
    pub bitcoin: Arc<dyn BitcoinSources>,
    pub bitcoin_setting: BitcoinSetting,
    /// Thirty-two bytes nobody could guess, for a new key.
    pub random_bytes: Arc<dyn Fn() -> Option<[u8; 32]> + Send + Sync>,
    /// How long a node that waits for the other machines leaves between
    /// rounds of asking.
    pub join_retry_every: Duration,
    /// Looks up the numbers a name stands for, for the nodes the owner
    /// named by name: those numbers are never refused either.
    pub look_up: cvn_net::private::LookUp,
    /// What the text wallet needs of the machine.
    pub wallet_world: WalletWorld,
    /// What starting the fast miner needs of the machine.
    pub fast_miner: fast_miner::OfTheMachine,
    /// Has the machine pass on the word to end (Ctrl-C, a closed window, a
    /// service that is stopped), and wait a moment before the program ends
    /// for what is to be done first. It is asked only by a node whose
    /// router forwards its ports, which has them to give back; any other
    /// program ends as it always did.
    pub watch_for_the_end: Arc<dyn Fn(Arc<ending::Ending>) + Send + Sync>,
}

/// What a node is started with.
#[derive(Debug, Clone)]
pub struct Plan {
    pub chosen: places::Chosen,
    /// The network's Bitcoin block is not known yet, and is waited for.
    pub anchor_awaited: bool,
    /// The node does not mine.
    pub seed_only: bool,
    /// The node runs a pool: it hands out work and does not mine itself.
    pub is_pool: bool,
    /// Whole percent (0..=100) of each block kept by the pool (default 0).
    pub pool_fee_percent: u8,
    /// The node opens its work server without running the built-in miner.
    pub work_server: bool,
    pub private: bool,
    /// The address mining pays; empty on a node that does not mine. On a
    /// pool, the address its own outputs pay.
    pub miner_address: String,
    pub miner: Miner,
    pub settings: SettingsFile,
}

/// How the first step ended.
pub enum Decided {
    /// The program is done, with this as its answer to whoever started it.
    Ends(i32),
    /// A node is to be started.
    Node(Box<Plan>),
}

impl Program {
    pub(super) fn env(&self, name: &str) -> String {
        (self.getenv)(name)
    }

    /// What the settings file holds, nothing if there is none, or what to
    /// tell the owner of one that could not be read.
    fn settings_raw(&self) -> Result<Option<Vec<u8>>, String> {
        chosen::read_settings_file(&self.folder.join(chosen::SETTINGS_FILE))
            .map_err(|why| chosen::settings_unreadable(&why))
    }
}

// ---------------------------------------------------------------------------
// The first step: what the owner chose
// ---------------------------------------------------------------------------

/// Reads what the owner chose, in the Go program's order, and ends the
/// program where the Go program ends it.
pub fn decide(program: &Program) -> Decided {
    let voice = &program.voice;
    let args = &program.args;
    let getenv: Getenv = &|name| program.env(name);
    let refuse = |message: String| {
        voice.print(&format!("🚨 {message}"));
        Decided::Ends(1)
    };

    // A node never starts on a network its owner did not mean (number 95
    // in `PARITY.md`: the Go program takes the first network named).
    if let Some(twice) = network_named_twice(args) {
        return refuse(twice);
    }
    // Pick the network before anything opens a file or a connection.
    let mut chosen = match select_network(&requested_network_name(args, getenv), getenv) {
        Ok(chosen) => chosen,
        Err(why) => return refuse(why),
    };
    let mut seeds_not_used = None;
    if chosen.net.seed_hosts.is_empty() {
        let (hosts, unreadable) = seeds_given(args, getenv);
        chosen.net.seed_hosts = hosts;
        if !unreadable.is_empty() {
            voice.print_lines(&unreadable_seeds_lines(&unreadable));
            return Decided::Ends(1);
        }
    } else {
        seeds_not_used = seeds_not_used_line(args, getenv, &chosen.network.name);
    }
    voice.print(&format!(
        "🌐 NETWORK: {} {LONG_DASH} {}",
        chosen.network.name, chosen.places.description
    ));
    // Seeds given on a network that has its own are not used, and the
    // owner is told (number 96 in `PARITY.md`: the Go program says
    // nothing).
    if let Some(line) = seeds_not_used {
        voice.print(&line);
    }
    // A machine that mines at a pool starts no node and joins no other, so
    // seeds are nothing to it (not in the Go program, which says this to it
    // too). A settings file that cannot be read is refused further down.
    let mines_at_pool = || {
        let raw = program.settings_raw().ok().flatten();
        pool_mine_requested(args, &read_settings(raw.as_deref())).is_some()
    };
    if chosen.net.seed_hosts.is_empty() && !mines_at_pool() {
        voice.print("🌐 This network has no seeds. To join other machines, start every one with --seeds HOST,HOST,...");
    }

    if has_argument(args, "--generate-wallet") {
        return Decided::Ends(generate_wallet(program));
    }

    // A launch network's first block needs its anchor. A network that is
    // scheduled but whose Bitcoin block has not been mined yet is waited
    // for further down, once it is clear a node is wanted.
    let anchor_trouble = resolve_genesis_anchor(
        &mut chosen.network,
        args,
        &program.folder,
        program.bitcoin_setting.anchor_easiest_bits,
    )
    .err();
    let anchor_refused = anchor_trouble
        .as_ref()
        .is_some_and(|trouble| !matches!(trouble, AnchorTrouble::NotYetKnown { .. }));
    // A settings file that cannot be read is refused, not passed over: its
    // owner wrote it to be used.
    let raw = match program.settings_raw() {
        Ok(raw) => raw,
        Err(unreadable) => return refuse(unreadable),
    };
    if let Some(problem) = settings_problem(raw.as_deref()) {
        return refuse(problem);
    }
    let settings = read_settings(raw.as_deref());
    // A name written with other capitals is not read, and its owner is
    // told (number 100 in `PARITY.md`: the Go program says nothing).
    for sentence in names_with_other_capitals(&settings) {
        voice.print(&format!("{WARNING}{AS_PICTURE} {sentence}"));
    }
    // A mistyped miner choice is better refused now than discovered later.
    let unpacked = fast_miner_unpacked(program.program_folder.as_deref());
    let miner = match chosen_miner(args, getenv, &settings, unpacked) {
        Ok(miner) => miner,
        Err(why) => return refuse(why),
    };
    // `--show-genesis` prints what identifies this network's starting
    // point.
    if has_argument(args, "--show-genesis") {
        if let Some(trouble) = &anchor_trouble {
            return refuse(trouble.to_string());
        }
        voice.print_lines(&genesis_shown(&chosen));
        return Decided::Ends(0);
    }

    // `--check-backup FILE`, `--check-backup-fully FILE` and
    // `--restore-backup FILE` (see `backups.rs`). A network whose start is
    // refused outright is reported further down.
    if !anchor_refused
        && let Some(answer) = run_backup_command(
            program,
            &chosen.network,
            &chosen.places.database_file,
            anchor_trouble.is_none(),
        )
    {
        return Decided::Ends(answer);
    }
    // `--check-pool-backup FILE` and `--restore-pool-backup FILE` (see
    // `pool.rs`).
    if let Some(answer) =
        run_pool_backup_command(program, &chosen.network, &chosen.places.database_file)
    {
        return Decided::Ends(answer);
    }
    // The commands of parts that are not ported, in the Go program's order.
    // `--pool-pay` signs what the pool on this machine has prepared, and
    // never starts a node (see `pool_pay.rs`).
    if pool_pay_requested(args) {
        return Decided::Ends(run_pool_pay(program, &chosen));
    }
    if has_argument(args, "--randomx-bench") {
        // The speed test measures the engine and never starts a node.
        speed_test::run_speed_test(
            args,
            program.cores,
            &*program.engine,
            &program.voice,
            !program.env("CVN_RANDOMX_LIGHT").is_empty(),
            program.env("CVN_NO_PINNING").is_empty(),
        );
        return Decided::Ends(0);
    }
    if has_argument(args, "--wallet") {
        // The text wallet opens in this terminal and never starts a node,
        // so it can run beside the miner.
        return Decided::Ends(run_text_wallet(program, &chosen));
    }
    if anchor_refused && let Some(trouble) = &anchor_trouble {
        return refuse(trouble.to_string());
    }

    // Decide where rewards go before anything else starts. A node never
    // invents an address: coins mined to an address whose private key
    // nobody holds could never be spent. A node that does not mine earns
    // nothing and needs no address.
    let seed_only = mining_switched_off(args, getenv, &settings);
    let pool = match pool_address_requested(args) {
        Ok(pool) => pool,
        Err(why) => return refuse(why),
    };
    let is_pool = pool.is_some();
    let pool_fee = match pool_fee_requested(args) {
        Ok(fee) => fee,
        Err(why) => return refuse(why),
    };
    if pool_fee.is_some() && !is_pool {
        return refuse("--pool-fee is only used with --pool CVN_ADDRESS".to_string());
    }
    let pool_fee_percent = pool_fee.unwrap_or(0);
    let work_server = work_server_requested(args);
    if is_pool && seed_only {
        return refuse("--pool and --no-mining were both given. A pool builds blocks; a node that does not mine cannot be one".to_string());
    }
    if is_pool && work_server {
        return refuse(
            "--pool and --work-server were both given. A pool already runs a work server"
                .to_string(),
        );
    }
    if is_pool && !network_uses_randomx(&chosen.network) {
        return refuse(format!(
            "a pool needs a network mined with RandomX, and {} is not one",
            chosen.network.name
        ));
    }
    if work_server && !network_uses_randomx(&chosen.network) {
        return refuse(format!(
            "a work server needs a network mined with RandomX, and {} is not one",
            chosen.network.name
        ));
    }
    let pool_mine = pool_mine_requested(args, &settings);
    let node_mine = node_mine_requested(args);
    if let Some(asked) = node_mine {
        let by = &asked.asked_by;
        if is_pool {
            return refuse(format!(
                "--pool makes this node a pool, and {by} asks it to mine through another node. Give one of the two"
            ));
        }
        if work_server {
            return refuse(format!(
                "--work-server runs a node, and {by} asks it to mine through another node. Give one of the two"
            ));
        }
        if seed_only {
            return refuse(format!(
                "mining is switched off on this node, and {by} asks it to mine through a trusted node. Give one of the two"
            ));
        }
        if pool_mine.is_some() {
            return refuse(
                "--node-mine and --pool-mine were both given. Give one of the two".to_string(),
            );
        }
        if asked.given.trim().is_empty() {
            return refuse(
                "--node-mine needs the trusted node's address: --node-mine HOST".to_string(),
            );
        }
        if chosen.places.stratum_port <= 0 {
            return refuse(format!(
                "{} is not mined with RandomX, so mining through a trusted node is not available on it",
                chosen.network.name
            ));
        }
        let target = match pool_mine_target(&asked.given, chosen.places.stratum_port) {
            Ok(target) => target,
            Err(not_one) => {
                voice.print(&format!("🚨 {not_one}"));
                return Decided::Ends(POOL_ADDRESS_REFUSED);
            }
        };
        if let Some(no_mining_port) = chosen.no_mining_port(&target) {
            voice.print(&format!("🚨 {no_mining_port}"));
            return Decided::Ends(POOL_ADDRESS_REFUSED);
        }
        match pool_mine_place(&target, by, &*program.look_up) {
            Ok(Some(where_it_is)) => voice.print(&where_it_is),
            Ok(None) => {}
            Err(no_node) => {
                voice.print(&format!("🚨 {no_node}"));
                return Decided::Ends(POOL_ADDRESS_REFUSED);
            }
        }
        return Decided::Ends(run_node_miner(
            program,
            &chosen,
            &PoolMine {
                target: &target,
                asked_by: by,
                settings: &settings,
                miner,
                stop: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            },
        ));
    }
    if let Some(asked) = pool_mine {
        let by = &asked.asked_by;
        if is_pool {
            return refuse(format!(
                "--pool makes this node a pool, and {by} asks it to mine at another. Give one of the two"
            ));
        }
        if work_server {
            return refuse(format!(
                "--work-server runs a node, and {by} asks it to mine at a pool. Give one of the two"
            ));
        }
        if seed_only {
            return refuse(format!(
                "mining is switched off on this node, and {by} asks it to mine at a pool. Give one of the two"
            ));
        }
        if asked.given.trim().is_empty() {
            return refuse("--pool-mine needs the pool's address: --pool-mine HOST".to_string());
        }
        if chosen.places.stratum_port <= 0 {
            return refuse(format!(
                "{} is not mined with RandomX, so there are no pools on it",
                chosen.network.name
            ));
        }
        let target = match pool_mine_target(&asked.given, chosen.places.stratum_port) {
            Ok(target) => target,
            Err(not_one) => {
                voice.print(&format!("🚨 {not_one}"));
                return Decided::Ends(POOL_ADDRESS_REFUSED);
            }
        };
        // A port the network keeps for something else: the pool's page,
        // most likely (number 168 in `PARITY.md`).
        if let Some(no_mining_port) = chosen.no_mining_port(&target) {
            voice.print(&format!("🚨 {no_mining_port}"));
            return Decided::Ends(POOL_ADDRESS_REFUSED);
        }
        // An address where no pool can be (number 189 in `PARITY.md`).
        // A pool on this computer or on the owner's own network is named
        // as such. A name is looked up once, here.
        match pool_mine_place(&target, by, &*program.look_up) {
            Ok(Some(where_it_is)) => voice.print(&where_it_is),
            Ok(None) => {}
            Err(no_pool) => {
                voice.print(&format!("🚨 {no_pool}"));
                return Decided::Ends(POOL_ADDRESS_REFUSED);
            }
        }
        // A machine that mines at a pool starts no node: all of its work
        // is the pool's (see `pool_mine.rs`).
        return Decided::Ends(run_pool_miner(
            program,
            &chosen,
            &PoolMine {
                target: &target,
                asked_by: by,
                settings: &settings,
                miner,
                stop: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            },
        ));
    }
    // Private or public. A seed, a pool and a work-server node serve the
    // network and are public unless told otherwise. A miner is private
    // unless told otherwise: nobody needs to connect to it.
    let private = match privacy_requested(args, seed_only || is_pool || work_server) {
        Ok(private) => private,
        Err(both) => return refuse(both.to_string()),
    };
    // A pool mines with other people's machines and not its own: its
    // blocks pay the pool's address, which is given on the command line.
    // A work-server node pays each miner's own login address and needs none.
    let mut miner_address = pool.unwrap_or_default();
    if !seed_only && !is_pool && !work_server {
        match resolve_miner_address(args, getenv, &settings) {
            Ok(resolved) => {
                if let Some(said) = &resolved.said {
                    voice.print(said);
                }
                miner_address = resolved.address;
            }
            Err(why) => return refuse(why),
        }
    }
    Decided::Node(Box::new(Plan {
        chosen,
        anchor_awaited: anchor_trouble.is_some(),
        seed_only,
        is_pool,
        pool_fee_percent,
        work_server,
        private,
        miner_address,
        miner,
        settings,
    }))
}

/// What is shown of a new wallet (Go: `generateWalletAndExit`).
pub fn new_wallet_lines(private_key: &str, public_key: &str, address: &str) -> Vec<String> {
    const RULE: &str = "====================================================================";
    let mut lines = vec![
        String::new(),
        RULE.to_string(),
        " NEW WALLET".to_string(),
        RULE.to_string(),
        format!(" Address (safe to share):   {address}"),
        format!(" Public key:                {public_key}"),
        format!(" PRIVATE KEY (keep secret): {private_key}"),
    ];
    lines.extend(recovery_words_lines(private_key));
    lines.extend(
        [
            "--------------------------------------------------------------------",
            " Write the 24 words down now, on paper, in order. They are the",
            " private key written another way, with a check that catches a wrong",
            " word. They are shown this once and saved nowhere. Without the words",
            " or the key the coins at this address can never be spent.",
            " The address has been saved in miner_config.json as this machine's",
            " mining address.",
            RULE,
        ]
        .map(str::to_string),
    );
    lines
}

/// Makes a new wallet, shows its key once, saves its address as this
/// machine's mining address, and gives the program's answer.
fn generate_wallet(program: &Program) -> i32 {
    let voice = &program.voice;
    // Go: a settings file with a mistake in it does not stop a new wallet,
    // and is then written afresh with the new address alone, so that what
    // its owner had written is gone. That is mended here: such a file is
    // first kept beside the new one, under a name with the date and time in
    // it (UTC, by the program's clock), and its owner is told where. If it
    // cannot be kept, no wallet is made (number 98 in `PARITY.md`).
    let raw = match program.settings_raw() {
        Ok(raw) => raw,
        Err(unreadable) => {
            voice.print(&format!("🚨 No wallet was created. {unreadable}"));
            return 1;
        }
    };
    if let Some(raw) = &raw
        && settings_problem(Some(raw.as_slice())).is_some()
    {
        let kept_as = format!(
            "{}.before-{}",
            chosen::SETTINGS_FILE,
            file_stamp_at(program.clock.unix())
        );
        // Never over a file that is there already.
        let kept = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(program.folder.join(&kept_as))
            .and_then(|mut copy| copy.write_all(raw));
        if let Err(why) = kept {
            voice.print(&format!(
                "🚨 No wallet was created. miner_config.json has a mistake in it and would be written afresh, and it could not first be kept as {kept_as}: {why}"
            ));
            return 1;
        }
        voice.print(&format!(
            "💾 miner_config.json has a mistake in it and is written afresh, with the new address alone. What it held is kept in {kept_as}"
        ));
    }
    let Some((private_key, public_key, address)) = new_key_pair(&*program.random_bytes) else {
        voice.print("🚨 A wallet could not be created: this machine gave no random numbers");
        return 1;
    };
    voice.print_lines(&new_wallet_lines(&private_key, &public_key, &address));
    if let Err(why) = chosen::save_miner_address(&program.folder, &address) {
        voice.print(&format!("🚨 miner_config.json could not be written: {why}"));
    }
    0
}

// ---------------------------------------------------------------------------
// The second step: the node is started
// ---------------------------------------------------------------------------

/// A node that is running.
pub struct Running {
    pub node: JoinedNode,
    pub plan: Plan,
    pub switches: Arc<MinerSwitches>,
    pub hold: Arc<Mutex<MiningHold>>,
    /// The hold as it stood after the last look. The window reads this,
    /// so that it never waits while a look asks the seeds (the Go program
    /// reads figures that a look writes only when it is done).
    pub hold_seen: Mutex<MiningHold>,
    pub pages: Arc<Pages>,
    /// The two web servers, if their ports could be opened.
    pub sync_pages: Option<Serving>,
    pub status_pages: Option<Serving>,
    /// Where the work server listens, once it has been started.
    pub work_server: OnceLock<SocketAddr>,
    /// The pool this node runs, if it runs one, once it has been started.
    pub pool: OnceLock<Arc<PoolRunning>>,
    /// The mining speed at the latest reading, as the bits of a number of
    /// millions of hashes a second (Go: `currentLiveHashrateTrack`).
    pub speed_now: Arc<AtomicU64>,
    /// The speed the fast miner last reported.
    pub fast_speed: Arc<ReportedSpeed>,
}

/// One engine for checking and for mining.
pub(crate) struct SharedEngine(pub(crate) Arc<dyn RandomX + Send + Sync>);

impl RandomX for SharedEngine {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.0.hash(key, input)
    }

    fn hash_published(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.0.hash_published(key, input)
    }

    fn makers_agree(&self, key: &[u8]) -> bool {
        self.0.makers_agree(key)
    }

    fn hash_each(&self, published: bool, key: &[u8], inputs: &[&[u8]]) -> Option<Vec<[u8; 32]>> {
        self.0.hash_each(published, key, inputs)
    }

    fn hash_quick(&self, published: bool, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.0.hash_quick(published, key, input)
    }

    fn mine(&self, published: bool, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.0.mine(published, key, input)
    }

    fn mining_mode(&self) -> Option<cvn_core::pow::MiningMode> {
        self.0.mining_mode()
    }

    fn settle_worker(&self, worker: usize) -> bool {
        self.0.settle_worker(worker)
    }
}

fn locked<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A path as the text the parts that keep files are handed.
fn path_text(folder: &Path, file: &str) -> String {
    folder.join(file).to_string_lossy().into_owned()
}

/// Says what the keeper of the chain has to say, each line where the Go
/// program writes it: the progress of the first download, a race and a
/// change of newest block on the screen; this node's own damage in the
/// window's list as well; the rest in the log.
fn say_of_the_chain(voice: &Voice, said: &Said) {
    let line = said.to_string();
    match said {
        Said::CatchingUp
        | Said::Progress { .. }
        | Said::StartingAt { .. }
        | Said::StorageRefusal { .. }
        | Said::Race(_)
        | Said::TipSwitch { .. } => voice.print(&line),
        Said::OwnDamage(_) => voice.announce(&line),
        _ => voice.log(&line),
    }
}

/// Says what networking has to say.
fn say_of_the_mesh(voice: &Voice, said: &cvn_net::mesh::Said) {
    use cvn_net::mesh::Said as Mesh;
    let line = said.to_string();
    match said {
        Mesh::Standing(standing) if standing.stays_on_the_screen() => voice.announce(&line),
        Mesh::FeedOpen { first: true, .. } => voice.announce(&line),
        _ => voice.log(&line),
    }
}

/// Collects what the parts of the node have to say, and says it.
pub fn say_what_was_said(voice: &Voice, node: &JoinedNode) {
    for said in node.keeper.take_said() {
        say_of_the_chain(voice, &said);
    }
    for said in node.mesh.take_said() {
        say_of_the_mesh(voice, &said);
    }
}

fn in_background(name: &str, work: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new()
        .name(name.to_string())
        .spawn(work);
}

/// The nodes asked how far they are before this node mines: the seeds
/// alone, and the nodes remembered only on a network with no seeds (Go:
/// `miningReadinessGateways`).
fn readiness_gateways(node: &JoinedNode, sync_port: u16) -> Vec<String> {
    let seeds = reachable_seed_urls(node);
    if !seeds.is_empty() {
        return seeds;
    }
    known_gateways(node, &[], sync_port)
}

/// The seeds' download addresses, without this machine's own (Go:
/// `reachableSeedSyncURLs`).
fn reachable_seed_urls(node: &JoinedNode) -> Vec<String> {
    let joined = &node.joined;
    Others::seed_urls(&**joined)
        .into_iter()
        .filter(|seed| !Others::skip_seed_on_this_machine(&**joined, seed))
        .collect()
}

/// The download addresses of the nodes remembered (Go:
/// `cachedPeerHTTPGateways`).
fn known_gateways(node: &JoinedNode, listed: &[String], sync_port: u16) -> Vec<String> {
    let near = &node.joined.near;
    locked(&near.known).http_gateways(listed, sync_port, |address| near.may_call(address))
}

/// One look at whether this node is caught up, which sets or lifts the
/// hold on mining (Go: `evaluateMiningReadiness`).
pub fn look_at_readiness(running: &Running, voice: &Voice) {
    let node = &running.node;
    let keeper = &node.keeper;
    let sync_port = running.plan.chosen.net.sync_port;
    let tip = keeper.tip_while_still();
    let gateways = readiness_gateways(node, sync_port);
    let looked = locked(&running.hold).look(
        keeper.is_changing(),
        tip.height,
        tip.timestamp,
        keeper.clock.unix(),
        !gateways.is_empty(),
        || {
            probe_peer_heights(
                &gateways,
                &|gateway| keeper.sources.is_set_aside(gateway, keeper.clock.instant()),
                &|gateway| {
                    let (height, work) = Others::chain_status(&*node.joined, gateway);
                    (height, work.is_some())
                },
            )
        },
    );
    let seen = locked(&running.hold).clone();
    running
        .switches
        .hold
        .store(seen.is_active(), Ordering::SeqCst);
    *locked(&running.hold_seen) = seen;
    for line in looked.said {
        voice.announce(&line);
    }
    if looked.resync {
        let keeper = Arc::clone(keeper);
        in_background("pass", move || keeper.trigger_pass());
    }
}

/// Opens the chain file. A file another program holds is waited for, for
/// as long as it is held, as the Go program's database library waits. What
/// comes back otherwise is the program's answer, the owner having been
/// told.
///
/// Go: the wait is without a word, so a second node started in a folder
/// where one runs shows nothing for as long as the first one runs. That is
/// mended here: after five seconds by the program's clock the owner is
/// told what is waited for, and again once a minute (number 101 in
/// `PARITY.md`). The node waits as before.
fn open_chain_file(
    program: &Program,
    plan: &Plan,
    network: cvn_core::network::Network,
) -> Result<StoredChain, i32> {
    let voice = &program.voice;
    let file = &plan.chosen.places.database_file;
    let path = program.folder.join(file);
    const MOVE_AWAY: &str = "   Move that file away, and put back a backup (--restore-backup) or start the node again to download the chain";
    // No chain file, and a restore's working copy beside its place: the
    // restore was cut off between its two moves. A node started now would
    // begin a new chain, with the whole chain lying beside it. Go: it does
    // (the second outside review, part 3, F-02; mended here alone).
    if let Some(cut_off) = cvn_store::backup::restore_cut_off(&path) {
        let working = &cut_off.working_copy;
        voice.print(&format!(
            "🚨 There is no chain file {file} here, and {working} lies beside its place: putting back a backup was cut off before it was done. The node is not started, since it would begin a new chain."
        ));
        let aside = match &cut_off.set_aside {
            Some(aside) => format!(
                " The chain file that was set aside is {aside}: to go back to it, rename it to {file}."
            ),
            None => String::new(),
        };
        voice.print(&format!(
            "   To finish it, put the backup back again (--restore-backup).{aside}"
        ));
        voice.print(&format!(
            "   To begin a new chain and download it again, remove {working} first."
        ));
        return Err(1);
    }
    let began = program.clock.instant();
    let mut last_told: Option<Instant> = None;
    loop {
        match StoredChain::open(&path, network.clone()) {
            Ok(chain) => {
                // The copies a check that was ended left of this file are
                // cleared away (part 3, F-03): each is as large as the
                // chain, and nothing else would clear them until the file
                // is next checked.
                cvn_store::check::clear_copies_left_by_checks(&path);
                return Ok(chain);
            }
            Err(OpenError::InUse(_)) => {
                let now = program.clock.instant();
                let due = match last_told {
                    None => now.saturating_duration_since(began) >= FILE_IN_USE_TOLD_AFTER,
                    Some(told) => now.saturating_duration_since(told) >= FILE_IN_USE_TOLD_EVERY,
                };
                if due {
                    last_told = Some(now);
                    voice.print(&format!(
                        "⏳ The chain file {file} is held by another program, most likely another copy of the node running in this folder. This one waits for it to be let go."
                    ));
                }
                std::thread::sleep(FILE_IN_USE_RETRY);
            }
            Err(OpenError::CannotOpen { reason, .. }) => {
                voice.print(&format!(
                    "🚨 CRITICAL STORAGE FAULT: Unable to allocate BoltDB file handles: {reason}"
                ));
                return Err(2);
            }
            Err(OpenError::AnotherNetwork {
                stored, expected, ..
            }) => {
                voice.print(&format!(
                    "🚨 the database {file} was started from a different genesis block than this network and anchor give.\n   In the database:  {stored}\n   Expected here:    {expected}\n   Use the same --network and --genesis-anchor as before, or move that file away to start afresh"
                ));
                return Err(1);
            }
            Err(OpenError::Damaged { reason, .. }) => {
                if let Some(rest) = reason.strip_prefix("the first block in the database ") {
                    // What the Go program finds when it compares the stored
                    // first block with the network's (`checkStoredGenesis`).
                    let ending = if rest.starts_with("is missing") {
                        ": the database is damaged."
                    } else {
                        "."
                    };
                    voice.print(&format!(
                        "🚨 the first block in the database {file} {rest}{ending}\n{MOVE_AWAY}"
                    ));
                } else {
                    voice.print(&format!(
                        "🚨 DATABASE DAMAGED: {file}: {reason}. Stop the node, move that file away, and put back a backup (--restore-backup) or let the node download the chain again."
                    ));
                    voice.print("   If this file is from before the network was started afresh, it is only the old chain: move it away and start the node again.");
                }
                return Err(1);
            }
        }
    }
}

/// Starts a node: the chain file, its networking, its ports, and the work
/// that goes on while it runs. What comes back when it cannot be started
/// is the program's answer, the owner having been told why.
pub fn start(program: &Arc<Program>, mut plan: Plan) -> Result<Arc<Running>, i32> {
    let voice = Arc::clone(&program.voice);
    let args = program.args.clone();
    let folder = program.folder.clone();

    // The follower of Bitcoin's headers is kept for as long as the program
    // runs, so that the watch for a replaced anchor carries on from the
    // headers already checked.
    let follower: Arc<Option<BitcoinFollower>> = Arc::new(follower_for_anchor(
        &plan.chosen.network,
        &program.bitcoin_setting,
    ));

    // Everything is in order for a node to run. If the network has not
    // started yet, wait here for its anchor.
    if plan.anchor_awaited {
        let outside = Outside {
            clock: &*program.clock,
            folder: &folder,
            sources: &program.bitcoin,
            follower: (*follower).as_ref(),
            setting: &program.bitcoin_setting,
            freshness: ANCHOR_FRESHNESS,
        };
        let mut wait = AnchorWait::new(&args, Duration::from_secs(10), Duration::from_secs(60));
        wait_for_genesis_anchor(&mut plan.chosen.network, &mut wait, &outside, &mut |said| {
            voice.print(&said.printed(&voice.time_of_day()));
        });
    }

    // A chain file that cannot be trusted stops the program here. The
    // owner is told what is wrong and what to do.
    let chain = open_chain_file(program, &plan, plan.chosen.network.clone())?;

    let places = plan.chosen.places.clone();
    let net = plan.chosen.net.clone();
    let seed_only = plan.seed_only;

    // The nodes remembered from earlier runs (Go: `StartPeerCache`).
    let known_file = path_text(&folder, &places.peer_cache_file);
    let mut known = KnownNodes::new();
    let known_said = known.load(&known_file, Moment::now());

    let threads = mining_threads(&args, program.cores);
    let node = join(
        chain,
        Box::new(SharedEngine(Arc::clone(&program.engine))),
        threads,
        Arc::clone(&program.clock),
        &places.database_file,
        net.clone(),
        &joined::Chosen {
            listen_host: places.listen_host.clone(),
            private: plan.private,
            serves: seed_only || plan.is_pool || plan.work_server,
            connect: argument_value(&args, "--connect"),
            in_settings_file: plan.settings.listed_nodes.clone(),
            extra_sync_urls: places.extra_sync_urls.clone(),
        },
        known,
    );
    // A node listed on this machine's own link, or at no address, is not
    // called, and the owner is told (the third round of outside review,
    // part R13, N-10 (c)).
    if let Some(line) = node.joined.near.passed_over_line() {
        voice.announce(&format!("{WARNING}{AS_PICTURE} {line}"));
    }
    // The names among the nodes the owner named are looked up, now, each
    // time the settings file changes and every ten minutes besides (see
    // `SettingsWatch`), so that the numbers they stand for are never
    // refused either (number 37 in `PARITY.md`). It is done on a thread of
    // its own: the start does not wait for an answer.
    node.joined
        .near
        .look_names_up_with(Arc::clone(&program.look_up));

    // The miner's workers may claim heights from the stored chain's upward.
    let switches = Arc::new(MinerSwitches::default());
    switches.claimed.store(
        u64::try_from(node.keeper.height()).unwrap_or(0),
        Ordering::SeqCst,
    );

    if plan.work_server {
        voice.log("⛏️ This node runs a work server without mining itself. External miners log in with their own CVN address.");
    } else if seed_only {
        voice.log("🌱 This node does not mine. It keeps the chain, checks every block and passes blocks on.");
    } else if plan.is_pool {
        voice.log(&format!(
            "{PICK}{AS_PICTURE} This node is a pool. Its blocks pay {}",
            plan.miner_address
        ));
    } else {
        voice.log(&format!("🪪 Mining rewards go to {}", plan.miner_address));
    }
    voice.announce(&node.joined.near.privacy.privacy_line());

    let pages = Arc::new(Pages::new(
        Arc::clone(&node.keeper),
        Arc::clone(&node.races),
        node.mesh.seed_gossip_addresses(),
        Box::new(explorer_page),
    ));
    pages.set_miner_address(&plan.miner_address);
    if plan.is_pool {
        // The pool itself starts once the node has caught up.
        pages.expect_pool();
    }

    // The first set of pages, which other nodes download blocks from. On
    // Windows a second port is tried when the first cannot be had.
    voice.print(&format!(
        "📡 [PORT {}] Initializing HTTP Bulk Sync api channels...",
        net.sync_port
    ));
    let sync_site = || Arc::new(SyncPages(Arc::clone(&pages))) as Arc<dyn Site>;
    // A port is opened at the one address the network names, or at every
    // address of the machine when it names none (`listen_on`).
    let pages_on = |port: u16, site: Arc<dyn Site>| {
        listen_on(&places.listen_host, port)
            .and_then(|listener| web::serve_on(listener, site, Limits::default()))
            .ok()
    };
    let mut sync_pages = pages_on(net.sync_port, sync_site());
    if sync_pages.is_none() && cfg!(windows) {
        sync_pages = pages_on(places.sync_fallback_port, sync_site());
    }

    // The files are named as the owner knows them, without the folder.
    match known_said {
        Some(cvn_net::known::Said::Loaded { count, .. }) => voice.announce(
            &cvn_net::known::Said::Loaded {
                count,
                path: places.peer_cache_file.clone(),
            }
            .to_string(),
        ),
        Some(cvn_net::known::Said::Unreadable { .. }) => voice.log(
            &cvn_net::known::Said::Unreadable {
                path: places.peer_cache_file.clone(),
            }
            .to_string(),
        ),
        None => {}
    }
    // From here on this node asks other nodes. A private node counts how
    // long the seeds have been quiet from this moment, before the first
    // question of any kind goes out.
    node.joined
        .near
        .privacy
        .count_seed_silence_from(Moment::now());

    // Listening for other nodes (Go: `StartMeshNetwork`).
    voice.print_lines(&[
        "====================================================================".to_string(),
        format!(
            "📡 Listening for other nodes on port {}...",
            net.gossip_port
        ),
        "====================================================================".to_string(),
    ]);
    let listener = match listen_on(&places.listen_host, net.gossip_port) {
        Ok(listener) => listener,
        Err(why) => {
            // As the Go library words it, as near as the system's own
            // words allow.
            let why = listen_fault(&listen_address(&places.listen_host, net.gossip_port), &why);
            // Without this port the node has no connections at all: it
            // neither hears of blocks nor passes its own on.
            voice.print_lines(&[
                format!("\n🚨 This node cannot use port {}: {why}", net.gossip_port),
                "   Another copy of the node is probably running on this computer, or another program holds the port.".to_string(),
                "   Close it and start again. The node has stopped; nothing was changed.".to_string(),
            ]);
            voice.log(&format!(
                "🚨 Could not listen for other nodes on port {}: {why}. Stopping.",
                net.gossip_port
            ));
            return Err(1);
        }
    };

    // The refusals an earlier run left, and then the good records, so that
    // an address that is shut out is given none (Go: `startRefusedPeers`).
    let refusals = refusals_file(&known_file);
    let good_records = good_records_file(&known_file);
    {
        let mut standing = locked(&node.mesh.standing);
        if let Some(path) = &refusals {
            let read = standing.load_refusals(path, Moment::now());
            let shown = refusals_file(&places.peer_cache_file).unwrap_or_default();
            match read.said {
                Some(cvn_net::standing::Said::RefusalsFileTooLarge { .. }) => voice.log(
                    &cvn_net::standing::Said::RefusalsFileTooLarge { path: shown }.to_string(),
                ),
                Some(cvn_net::standing::Said::RefusalsFileUnreadable { .. }) => voice.log(
                    &cvn_net::standing::Said::RefusalsFileUnreadable { path: shown }.to_string(),
                ),
                Some(said) => voice.log(&said.to_string()),
                None => {}
            }
            if read.taken > 0 {
                voice.announce(
                    &cvn_net::standing::Said::StillShutOut { count: read.taken }.to_string(),
                );
            }
        }
        if let Some(path) = &good_records {
            standing.load_good_records(path, Moment::now());
        }
    }

    let hold = Arc::new(Mutex::new(MiningHold::sharing(
        node.keeper.height_heard_shared(),
    )));
    let hold_seen = Mutex::new(locked(&hold).clone());
    let running = Arc::new(Running {
        node,
        hold_seen,
        plan,
        switches,
        hold,
        pages: Arc::clone(&pages),
        sync_pages,
        status_pages: pages_on(
            places.status_port,
            Arc::new(StatusPages(Arc::clone(&pages))) as Arc<dyn Site>,
        ),
        work_server: OnceLock::new(),
        pool: OnceLock::new(),
        speed_now: Arc::new(AtomicU64::new(0)),
        fast_speed: Arc::new(ReportedSpeed::default()),
    });
    let node = &running.node;

    // What the parts have to say is said as it comes.
    {
        let (running, voice) = (Arc::clone(&running), Arc::clone(&voice));
        in_background("said", move || {
            loop {
                say_what_was_said(&voice, &running.node);
                std::thread::sleep(SAID_EVERY);
            }
        });
    }
    // Connections other nodes open.
    {
        let mesh = Arc::clone(&node.mesh);
        in_background("listen", move || mesh.listen(listener));
    }
    // The files of nodes, of refusals and of good records are written as
    // they change.
    {
        let (running, known_file) = (Arc::clone(&running), known_file.clone());
        in_background("known nodes", move || {
            loop {
                std::thread::sleep(KNOWN_NODES_SAVED_EVERY);
                // Written with the list let go: whoever asks about a
                // node meanwhile does not wait for the disk.
                let text = locked(&running.node.joined.near.known).text_to_write();
                if let Some(text) = text {
                    write_whole(&known_file, &text);
                }
            }
        });
    }
    keep_standing_files(
        &running,
        &voice,
        refusals,
        good_records,
        refusals_file(&places.peer_cache_file).unwrap_or_default(),
    );
    // Which nodes there are, and the connections kept open to them.
    {
        let running_for_asking = Arc::clone(&running);
        let mesh = Arc::clone(&node.mesh);
        in_background("finding nodes", move || {
            mesh.keep_finding_nodes(|| running_for_asking.node.joined.near.seeds_and_known());
        });
        let running_for_links = Arc::clone(&running);
        let mesh = Arc::clone(&node.mesh);
        in_background("connections", move || {
            mesh.keep_uplinks(|| running_for_links.node.joined.near.seeds_and_known());
        });
    }
    ask_the_router(program, &running);
    newer_release::watch_for_newer_releases_of_a_node(program, running.plan.private);
    watch_the_settings_file(program, &running);
    // Whether a private node has begun to call other nodes because the
    // seeds are quiet (Go: `runPrivacyWatch`).
    {
        let (running, voice) = (Arc::clone(&running), Arc::clone(&voice));
        in_background("privacy", move || {
            let mut watch = PrivacyWatch::default();
            loop {
                std::thread::sleep(Duration::from_secs(
                    u64::try_from(PRIVACY_WATCH_EVERY / cvn_net::moment::SECOND).unwrap_or(20),
                ));
                let privacy = &running.node.joined.near.privacy;
                if let Some(line) = watch.look(privacy, Moment::now()) {
                    voice.announce(&line);
                }
            }
        });
    }

    // Before anything else, make sure the machines this node was told of
    // are on its chain.
    let ours = node.keeper.hash_at(0);
    let joined = join_before_mining(
        &args,
        !seed_only,
        &ours,
        node.keeper.network(),
        net.sync_port,
        program.join_retry_every,
        &Asking {
            tiers: &|| Others::tiers(&*node.joined),
            first_block_of: &|source| Others::block_hash(&*node.joined, source, 0),
            height: &|| node.keeper.height(),
            say: &|line| voice.print(&line),
            sleep: &|long| std::thread::sleep(long),
        },
    );
    if let Outcome::AnotherChain(message) = joined {
        voice.print(&message);
        return Err(1);
    }
    // Catch up with the network before mining starts.
    node.keeper.run_initial_download();
    node.races
        .begin(node.keeper.height(), node.keeper.clock.unix());
    {
        let running = Arc::clone(&running);
        let sync_port = net.sync_port;
        in_background("lag watchdog", move || {
            let mut looked = Instant::now();
            loop {
                // Woken every five seconds, and the look is taken once a
                // minute, or every five seconds while no node pushes
                // blocks to this one and one has said it has no place to,
                // or a call to one has failed or been hung up on.
                std::thread::sleep(LAG_WATCH_WITHOUT_A_FEED);
                let node = &running.node;
                let uplinks = &node.mesh.uplinks;
                if !lag_watch_is_due_for(looked.elapsed(), uplinks) {
                    continue;
                }
                looked = Instant::now();
                if node.keeper.is_changing() {
                    continue;
                }
                let mut gateways = reachable_seed_urls(node);
                let more = known_gateways(node, &gateways, sync_port);
                gateways.extend(more);
                // And the nodes that cannot be called but can be asked
                // down a connection that is open.
                gateways.extend(
                    node.mesh
                        .asks
                        .wire_sources(|host| node.mesh.has_good_record(host)),
                );
                node.keeper.look_for_lag(&gateways);
            }
        });
    }
    // Decide once before the miner starts whether this node is caught up,
    // then keep checking.
    look_at_readiness(&running, &voice);
    {
        let (running, voice) = (Arc::clone(&running), Arc::clone(&voice));
        in_background("readiness", move || {
            loop {
                std::thread::sleep(MINING_READINESS_INTERVAL);
                look_at_readiness(&running, &voice);
            }
        });
    }
    watch_the_first_block(program, &running, Arc::clone(&follower));
    {
        let keeper = Arc::clone(&node.keeper);
        in_background("settling", move || keeper.run_download_settler());
    }
    // A checked copy of the chain once a day (see `backups.rs`).
    if let Some(schedule) = BackupSchedule::for_node(program, &places.database_file) {
        let (running, clock) = (Arc::clone(&running), Arc::clone(&program.clock));
        in_background("backups", move || {
            schedule.keep_looking(&running, &*clock);
        });
    }
    // Every kind of node keeps the next day's checking engine ready, and
    // clears out what it remembers of the addresses it deals with.
    {
        let (running, voice, program) = (
            Arc::clone(&running),
            Arc::clone(&voice),
            Arc::clone(program),
        );
        in_background("key warmer", move || {
            loop {
                std::thread::sleep(KEY_WARMER_EVERY);
                if !running.node.keeper.is_changing() && warm_next_key(&program, &running) {
                    voice.log(&format!(
                        "{GEAR}{AS_PICTURE} [RANDOMX] The checking engine for the next daily key is ready."
                    ));
                }
            }
        });
    }
    {
        let running = Arc::clone(&running);
        in_background("janitor", move || {
            loop {
                std::thread::sleep(JANITOR_EVERY);
                let node = &running.node;
                node.mesh
                    .prune_tables(Moment::now(), std::time::Instant::now());
                node.keeper
                    .sources
                    .forget_what_ran_out(node.keeper.clock.instant());
                running.pages.forget_idle_allowances();
            }
        });
    }

    // On a RandomX network, also offer work to external mining software.
    if running.plan.work_server {
        start_work_server_only(program, &running);
    } else if seed_only {
        voice.announce("🌱 [SEED] Mining is switched off on this node (--no-mining). It keeps the chain, checks every block and passes blocks on.");
    } else if running.plan.is_pool {
        // A pool hands out work and checks it. It does not mine itself: a
        // small server's processor is better spent checking shares.
        let pool = start_pool(program, &running)?;
        let _ = running.pool.set(pool);
    } else {
        start_mining(program, &running);
    }
    Ok(running)
}

/// Writes the files of refusals and of good records as their tables
/// change, every five seconds (Go: the loop of `startRefusedPeers`).
fn keep_standing_files(
    running: &Arc<Running>,
    voice: &Arc<Voice>,
    refusals: Option<String>,
    good_records: Option<String>,
    refusals_shown: String,
) {
    let (running, voice) = (Arc::clone(running), Arc::clone(voice));
    in_background("standing files", move || {
        let mut failing = false;
        loop {
            std::thread::sleep(STANDING_FILES_SAVED_EVERY);
            let now = Moment::now();
            // What is to be written is taken with the tables held, and
            // written with them let go (Go copies and then writes): a
            // message that asks whether an address is refused does not
            // wait for the disk.
            let (refusals_text, good_text) = {
                let mut standing = locked(&running.node.mesh.standing);
                let texts = (
                    standing
                        .refusals_to_write()
                        .then(|| standing.refusals_text(now)),
                    standing
                        .good_records_to_write()
                        .then(|| standing.good_records_text(now)),
                );
                standing.set_to_write(false, false);
                texts
            };
            let written = |path: &Option<String>, text: &Option<String>| match (path, text) {
                (Some(path), Some(text)) => write_whole(path, text),
                _ => true,
            };
            // Tried again at the next round if it could not be written.
            let good_failed = !written(&good_records, &good_text);
            let refusals_failed = !written(&refusals, &refusals_text);
            if refusals_text.is_some() {
                if !refusals_failed {
                    failing = false;
                } else if !failing {
                    // Said once: a refusal that is not written is forgotten
                    // at a restart.
                    failing = true;
                    voice.log(&format!(
                        "{WARNING}{AS_PICTURE} [PEERS] {} could not be written. The addresses this node has shut out are let back in if it is restarted. Trying again.",
                        refusals_shown
                    ));
                }
            }
            if refusals_failed || good_failed {
                let mut standing = locked(&running.node.mesh.standing);
                let (refusals_due, good_due) = (
                    standing.refusals_to_write() || refusals_failed,
                    standing.good_records_to_write() || good_failed,
                );
                standing.set_to_write(refusals_due, good_due);
            }
        }
    });
}

/// Asks the home router to let other nodes in, and goes on asking (Go:
/// `SetupAutomatedPortMapping`). A private node, and one that listens at
/// one named address, asks nothing.
fn ask_the_router(program: &Arc<Program>, running: &Arc<Running>) {
    let (program, running) = (Arc::clone(program), Arc::clone(running));
    in_background("router", move || {
        // Let the first lines be shown first.
        std::thread::sleep(ROUTER_ASKED_AFTER);
        let net = &running.plan.chosen.net;
        let node = &running.node;
        let mut setup = router::Setup::of_a_public_node(net.gossip_port, net.sync_port);
        setup.listens_on_one_address = !running.plan.chosen.places.listen_host.is_empty();
        setup.asks_its_router = node.joined.near.privacy.asks_its_router();
        setup.disabled = !program.env("CVN_DISABLE_UPNP").is_empty();
        // Go: the ports are never given back; the router is trusted to let
        // the hour run out. One did not (`PORTING.md`, follow-up 19), so
        // the word to end is listened for from before the router is first
        // asked, and the end waits for whatever it granted to be given
        // back. It was listened for only once the owner was told the ports
        // were forwarded, and an end in between left them passed to the
        // machine (the third round of outside review, part R13, N-07 (b)).
        // A node that does not ask its router ends as the Go program does.
        let ending = ending::Ending::new();
        let mut to_give_back = None;
        router::keep_ports_mapped_and_give_them_back(
            &router::Settings::default(),
            &setup,
            || {
                to_give_back = Some(ending.work());
                (program.watch_for_the_end)(Arc::clone(&ending));
            },
            |said| program.voice.announce(&said.to_string()),
            // The router's outside address is this node's own address as
            // others see it; a list of nodes may hand it back.
            |outside| locked(&node.mesh.own).note(outside),
            |long| ending.sleep(long),
            || ending.is_told(),
        );
        // Asked, or tried: the program may end.
        drop(to_give_back);
    });
}

/// Looks at the settings file every second and, when it has changed,
/// reads the nodes its owner listed again (Go: `staticMeshSeeds`, which
/// looks each time it is asked). The same loop has the names among the
/// nodes the owner named looked up again every ten minutes.
fn watch_the_settings_file(program: &Arc<Program>, running: &Arc<Running>) {
    let running = Arc::clone(running);
    // The first look is taken here and not by the watcher itself, which
    // may begin a moment later: a change made in that moment would be
    // taken for how the file stood at the start, and never be read.
    let mut watch = SettingsWatch::begin(program, Instant::now());
    in_background("settings file", move || {
        loop {
            std::thread::sleep(SETTINGS_LOOKED_AT_EVERY);
            watch.round(&running, Instant::now());
        }
    });
}

/// When the settings file was last changed, and how long it is.
type FileStamp = Option<(Option<std::time::SystemTime>, u64)>;

/// What the watcher of the settings file keeps from one look to the next.
pub struct SettingsWatch {
    path: PathBuf,
    stamp: FileStamp,
    voice: Arc<Voice>,
    /// When the names among the nodes the owner named were last handed
    /// over to be looked up.
    names_looked_up: Instant,
}

impl SettingsWatch {
    /// Begins watching at the moment `now`, which is when the node was
    /// started and had the names looked up for the first time.
    pub fn begin(program: &Program, now: Instant) -> Self {
        let path = program.folder.join(chosen::SETTINGS_FILE);
        let stamp = Self::stamp_of(&path);
        SettingsWatch {
            path,
            stamp,
            voice: Arc::clone(&program.voice),
            names_looked_up: now,
        }
    }

    fn stamp_of(path: &Path) -> FileStamp {
        std::fs::metadata(path)
            .ok()
            .map(|file| (file.modified().ok(), file.len()))
    }

    /// One look, at the moment `now`. It says whether it had the names
    /// looked up.
    ///
    /// A settings file that has changed is read, and the nodes its owner
    /// listed are handed over, which has the names among them looked up.
    /// And when the names were last looked up [`NAMES_LOOKED_UP_EVERY`]
    /// ago or longer, they are looked up again: at the start the network
    /// may not have been up, and a name may come to stand for another
    /// number while the node runs (number 37 in `PARITY.md`). Nothing
    /// waits for an answer, and a name that cannot be looked up keeps the
    /// numbers it had.
    ///
    /// Go: a file that has changed and cannot be read gives the seeds, as
    /// if no node were listed, and nothing is said. A file is easily saved
    /// half-written while it is edited. Here such a file, or one too large
    /// to be a settings file, changes nothing: the nodes listed stay as
    /// they were and the owner is told, once for each change (number 126
    /// in `PARITY.md`). A file taken away lists no nodes, as before.
    pub fn round(&mut self, running: &Running, now: Instant) -> bool {
        let joined = &running.node.joined;
        let stamp = Self::stamp_of(&self.path);
        if stamp != self.stamp {
            self.stamp = stamp;
            let raw = chosen::read_settings_file(&self.path).map_err(|why| why.to_string());
            // A file is empty for a moment each time it is written again,
            // and this look may fall in that moment. An empty file while
            // the node runs therefore changes nothing, and nothing is said
            // of it: the next look reads what was written. (At the start an
            // empty file is a file of no settings, as in the Go program.)
            if let Ok(Some(raw)) = &raw
                && String::from_utf8_lossy(raw).trim().is_empty()
            {
                return false;
            }
            let problem = match &raw {
                Ok(raw) => settings_problem(raw.as_deref()),
                Err(why) => Some(why.clone()),
            };
            let Some(problem) = problem else {
                let settings = read_settings(raw.ok().flatten().as_deref());
                joined.near.set_owner_lists(
                    settings.listed_nodes,
                    &Others::operator_sources(&**joined),
                    &running.plan.chosen.places.extra_sync_urls,
                );
                if let Some(line) = joined.near.passed_over_line() {
                    self.voice
                        .announce(&format!("{WARNING}{AS_PICTURE} {line}"));
                }
                self.names_looked_up = now;
                return true;
            };
            self.voice.announce(&format!(
                "{WARNING}{AS_PICTURE} miner_config.json was changed and cannot be read; the settings stay as they were until it can. {}",
                problem.lines().next().unwrap_or_default()
            ));
        }
        if now.saturating_duration_since(self.names_looked_up) < NAMES_LOOKED_UP_EVERY {
            return false;
        }
        self.names_looked_up = now;
        joined.near.look_names_up_again();
        true
    }
}

/// Watches the block this network started from, and the seeds' first
/// block, every five minutes (Go: `runGenesisWatch`).
fn watch_the_first_block(
    program: &Arc<Program>,
    running: &Arc<Running>,
    follower: Arc<Option<BitcoinFollower>>,
) {
    let (program, running) = (Arc::clone(program), Arc::clone(running));
    in_background("first block", move || {
        let mut watch = GenesisWatch::new(anchor_lookup_allowed(&program.args));
        let node = &running.node;
        let keeper = &node.keeper;
        loop {
            let warnings = watch.round(
                &|| {
                    anchor_warning(
                        keeper.network(),
                        (*follower).as_ref(),
                        &program.bitcoin,
                        &program.bitcoin_setting,
                        &running.plan.chosen.places.database_file,
                    )
                },
                &|| {
                    genesis_warning(
                        &keeper.hash_at(0),
                        &Others::seed_urls(&*node.joined),
                        &|seed| Others::block_hash(&*node.joined, seed, 0),
                    )
                },
            );
            for warning in warnings {
                program.voice.announce(&warning);
            }
            std::thread::sleep(GENESIS_WATCH_INTERVAL);
        }
    });
}

/// Makes the checking engine ready for the key that blocks will need once
/// the newest block is a key's lag further on, and says whether there was
/// one to make (Go: `warmNextVerifyKey`).
pub fn warm_next_key(program: &Program, running: &Running) -> bool {
    let keeper = &running.node.keeper;
    let network = keeper.network();
    if !network_uses_randomx(network) || network.key_lag_blocks <= 0 {
        return false;
    }
    let ahead = keeper.height().wrapping_add(network.key_lag_blocks);
    if network.pow_algorithm_at(ahead) != cvn_core::network::PowAlgorithm::RandomX {
        return false;
    }
    let key_block = keeper.hash_at(network.pow_key_height(ahead));
    match cvn_core::hash::decode_hex(&key_block) {
        // Not in the Go program, which makes a key's programs one way: the
        // key is made ready the way the proof of the block looked at will
        // be checked (`Network::published_randomx_from`).
        Some(key) if !key.is_empty() => {
            (program.make_ready)(&key, network.randomx_is_published_at(ahead))
        }
        _ => false,
    }
}

/// Starts the work server without starting the built-in miner or the fast
/// miner: external miners (or an external pool) connect and log in with
/// their own CVN address, and no mining dataset is allocated on this node.
fn start_work_server_only(program: &Arc<Program>, running: &Arc<Running>) {
    let voice = Arc::clone(&program.voice);
    let on_screen = program.on_screen;
    let node = &running.node;
    let plan = &running.plan;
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
    let server = WorkServer::new(
        Arc::clone(&node.keeper),
        Arc::clone(&running.switches),
        "",
        WorkSettings::default(),
        say,
    );
    if let Some(address) = server.start(plan.chosen.places.stratum_port, &program.args) {
        let _ = running.work_server.set(address);
    }
}

/// Starts the work server, the fast miner if it was chosen and can run
/// here, and the built-in miner, which stands by for as long as the fast
/// miner is expected to do the mining (Go: `StartMiningWorkServer`,
/// `StartChosenMiner` and `startBuiltInMiner`).
fn start_mining(program: &Arc<Program>, running: &Arc<Running>) {
    let voice = Arc::clone(&program.voice);
    let on_screen = program.on_screen;
    let node = &running.node;
    let plan = &running.plan;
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
    let server = WorkServer::new(
        Arc::clone(&node.keeper),
        Arc::clone(&running.switches),
        &plan.miner_address,
        WorkSettings::default(),
        say,
    );
    let listening = server.start(plan.chosen.places.stratum_port, &program.args);
    if let Some(address) = listening {
        let _ = running.work_server.set(address);
    }
    let threads = mining_threads(&program.args, program.cores);
    if plan.miner == Miner::Xmrig {
        match listening {
            None => voice.announce(&format!(
                "{PICK}{AS_PICTURE} [MINER] The fast miner works on RandomX networks only. This network is mined with the built-in miner."
            )),
            Some(listening) => match locate_fast_miner(
                &program.args,
                &plan.settings,
                program.program_folder.as_deref(),
                &program.folder,
                &program.fast_miner.version_of,
            ) {
                Err(why) => voice.announce(&format!(
                    "{WARNING}{AS_PICTURE} [MINER] {why}. Mining with the built-in miner."
                )),
                Ok(path) => {
                    // The work server may be open to other machines; the
                    // miner started here always reaches it on this machine.
                    let arguments = fast_miner_arguments(
                        &format!("127.0.0.1:{}", listening.port()),
                        plan.miner_address.trim(),
                        threads,
                        program.cores,
                    );
                    let around = Arc::new(fast_miner::Around {
                        switches: Arc::clone(&running.switches),
                        speed: Arc::clone(&running.fast_speed),
                        announce: {
                            let voice = Arc::clone(&voice);
                            Box::new(move |line| voice.announce(line))
                        },
                        lets_miners_in: {
                            let (server, switches) =
                                (Arc::clone(&server), Arc::clone(&running.switches));
                            Box::new(move || {
                                !server.keeper.is_changing()
                                    && !switches.hold.load(Ordering::SeqCst)
                                    && !switches.outside_work_refused.load(Ordering::SeqCst)
                                    && !server.work_waits_for_clock()
                            })
                        },
                        machine: program.fast_miner.clone(),
                    });
                    running.switches.fast_miner.store(true, Ordering::SeqCst);
                    voice.announce(&format!(
                        "{PICK}{AS_PICTURE} [MINER] Starting the fast miner: {}",
                        path.display()
                    ));
                    in_background("fast miner", move || {
                        fast_miner::supervise_fast_miner(&path, &arguments, &around);
                    });
                }
            },
        }
    }
    for worker in 0..threads {
        let (program, running) = (Arc::clone(program), Arc::clone(running));
        in_background("miner", move || {
            let voice = &program.voice;
            let next_is_randomx = || {
                let keeper = &running.node.keeper;
                keeper
                    .network()
                    .pow_algorithm_at(keeper.height().wrapping_add(1))
                    == cvn_core::network::PowAlgorithm::RandomX
            };
            mining_worker(
                &running.node.keeper,
                &*program.engine,
                &running.switches,
                &running.plan.miner_address,
                i64::try_from(worker).unwrap_or(i64::MAX),
                &|said| match &said {
                    MinerSaid::Mined { .. } => voice.print(&said.printed("", "")),
                    MinerSaid::Stored { .. } => {
                        let speed = f64::from_bits(running.speed_now.load(Ordering::SeqCst));
                        let line = said.printed(
                            &voice.time_of_day(),
                            &window::format_hashrate(speed, next_is_randomx()),
                        );
                        if program.on_screen {
                            voice.list(line);
                        } else {
                            voice.print(&line);
                        }
                    }
                },
            );
        });
    }
}

// ---------------------------------------------------------------------------
// The third step: the miner's window
// ---------------------------------------------------------------------------

/// One round of the window: the speed is read, and the window is drawn or,
/// with nobody watching, a line is written every seventy-five rounds (Go:
/// one turn of the loop in `runDashboard`). `tick` counts from one.
pub fn window_round(program: &Program, running: &Running, readings: &mut Readings, tick: u64) {
    let voice = &program.voice;
    let keeper = &running.node.keeper;
    let plan = &running.plan;
    let height = keeper.tip_while_still().height;
    let balance_units = keeper.balances.of(&plan.miner_address).unwrap_or(0);
    let hashes = running.switches.hashes.swap(0, Ordering::SeqCst);
    // While the fast miner does the work, the speed it reports is shown.
    let reported = running
        .fast_speed
        .hashrate(&running.switches, Instant::now());
    // A pool shows the speed of its miners together, read from their
    // shares, and how many of them are connected.
    let pool = running.pool.get().map(|pool| {
        (
            pool.record.speed(program.clock.unix()),
            running.switches.external_miners.load(Ordering::SeqCst),
        )
    });
    let reported = pool.map_or(reported, |(speed, _)| Some(speed));
    let speeds: Speeds = readings.record(hashes, reported);
    running
        .speed_now
        .store(speeds.now.to_bits(), Ordering::SeqCst);
    let next_block_is_randomx = keeper.network().pow_algorithm_at(height.wrapping_add(1))
        == cvn_core::network::PowAlgorithm::RandomX;
    let (status, status_short) = {
        let hold = locked(&running.hold_seen);
        let catching_up = keeper.is_changing();
        (
            hold.status(catching_up, height),
            hold.status_short(catching_up, height),
        )
    };
    // For the miner's window, which reads it from `/mining`.
    running
        .pages
        .note_mining(speeds.now, &status_short, status.1);
    if tick.is_multiple_of(10) {
        voice.list(window::activity_line(
            &voice.time_of_day(),
            plan.seed_only || plan.work_server,
            pool.map(|(_, miners)| miners),
            &status,
            &window::format_hashrate(speeds.now, next_block_is_randomx),
            height,
        ));
    }
    // The window is for a person at a terminal. Run as a service, with
    // output going to a log, redrawing it every few seconds would only
    // fill the log; one line every few minutes says the node is alive.
    if !program.on_screen {
        voice.with_list(|list| {
            if list.len() > 12 {
                list.drain(..list.len() - 12);
            }
        });
        if tick % 75 == 1 {
            voice.log(&window::running_line(height));
        }
        return;
    }
    let shown = Shown {
        seed_only: plan.seed_only || plan.work_server,
        pool_miners: pool.map(|(_, miners)| miners),
        height,
        balance_units,
        speeds,
        miner_address: plan.miner_address.clone(),
        status,
        status_short,
        next_block_is_randomx,
        colours: program.env("NO_COLOR").is_empty(),
        terminal_rows: (program.terminal_rows)(),
        at: voice.time_of_day(),
    };
    voice.with_list(|list| {
        (program.clear_screen)();
        let lines = window::drawn(&shown, list);
        voice.print_lines(&lines);
    });
}

/// Keeps the miner's window up to date. It does not come back.
///
/// A round begins every four seconds by the clock, however long the round
/// before it took (Go: a ticker). A round that overruns is followed at
/// once by the next, and rounds missed beyond that are let go, as a ticker
/// lets them go. (The Go program also asks Windows to clear the screen
/// once before the first round, in a way that clears nothing: `PARITY.md`,
/// number 105. Nothing is cleared here.)
pub fn keep_window(program: &Program, running: &Running) -> ! {
    let mut readings = Readings::default();
    let mut tick: u64 = 1;
    let mut beat = Instant::now() + DASHBOARD_INTERVAL;
    let mut due = beat;
    loop {
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        window_round(program, running, &mut readings, tick);
        tick = tick.wrapping_add(1);
        (due, beat) = next_round_due(beat, Instant::now());
    }
}

/// When the next round is due, and the moment on the beat it belongs to.
/// `beat` is the moment on the beat the round just done belonged to, and
/// `now` what the clock reads as that round ends. The next round is due
/// four seconds after `beat`. If that moment has passed, it is due at
/// once, and the beat moves on to the last moment on it that has passed,
/// so that the round after next falls on the beat again.
pub fn next_round_due(beat: Instant, now: Instant) -> (Instant, Instant) {
    let next = beat + DASHBOARD_INTERVAL;
    if next >= now {
        return (next, next);
    }
    let behind = now.saturating_duration_since(next);
    let missed = (behind.as_nanos() / DASHBOARD_INTERVAL.as_nanos()) as u32;
    (now, next + DASHBOARD_INTERVAL * missed)
}

/// The whole program: what the owner chose, the node, and its window. It
/// comes back only with the program's answer to whoever started it.
pub fn run(program: Arc<Program>) -> i32 {
    let plan = match decide(&program) {
        Decided::Ends(answer) => return answer,
        Decided::Node(plan) => *plan,
    };
    match start(&program, plan) {
        Ok(running) => keep_window(&program, &running),
        Err(answer) => answer,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An engine that answers several hashes at once with a mark of its
    /// own, so that a test can tell they were asked of it together.
    struct Together;

    impl RandomX for Together {
        fn hash(&self, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
            Some([1; 32])
        }

        fn hash_each(
            &self,
            published: bool,
            _key: &[u8],
            inputs: &[&[u8]],
        ) -> Option<Vec<[u8; 32]>> {
            Some(vec![[if published { 3 } else { 2 }; 32]; inputs.len()])
        }

        fn hash_quick(&self, published: bool, _key: &[u8], _input: &[u8]) -> Option<[u8; 32]> {
            Some([if published { 5 } else { 4 }; 32])
        }
    }

    // Nor may the quick way be lost on the way: a pool would check every
    // share the plain way, and nothing would say so.
    #[test]
    fn the_shared_engine_hands_the_quick_way_on() {
        let shared = SharedEngine(Arc::new(Together));
        assert_eq!(shared.hash_quick(false, b"a key", b"one"), Some([4; 32]));
        assert_eq!(shared.hash_quick(true, b"a key", b"one"), Some([5; 32]));
    }

    // The engine the keeper of proofs is handed must hand several proofs on
    // together. If it did not, every answer would still be right, and the
    // time side by side saves would be lost without a word.
    #[test]
    fn the_shared_engine_hands_several_hashes_on_together() {
        let shared = SharedEngine(Arc::new(Together));
        let two: [&[u8]; 2] = [b"one", b"two"];
        assert_eq!(
            shared.hash_each(false, b"a key", &two),
            Some(vec![[2; 32]; 2])
        );
        assert_eq!(
            shared.hash_each(true, b"a key", &two),
            Some(vec![[3; 32]; 2])
        );
    }
}
