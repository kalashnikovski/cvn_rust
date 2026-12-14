//! The pool's pages (Go: `pool_page.go`).
//!
//! `/pool` is the page for a person and `/pool.json` the same figures for
//! a program. Both are answered from a reading of the record that is taken
//! at most every few seconds, however often they are asked for.
//! `/pool.json?address=CVN_...` answers for one address, whether or not it
//! is among those the page has room to list.
//!
//! The names in `/pool.json` and their order are the Go program's, so that
//! what reads a Go pool's page reads this one. The page for people is the
//! Go program's page too, with the project's emblem at its head, which is
//! served at `/pool/logo.png`: the page still carries no script and loads
//! nothing from anywhere else.
//!
//! Where an oddity of the Go program is mended, that is said at the place,
//! with its number in `PARITY.md`.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use cvn_core::amount::format_units;
use cvn_core::calendar::date_of_days;
use cvn_core::economics::REWARD_MAX_OUTPUTS;
use cvn_core::json::{number, quoted};
use cvn_core::wire::Block;
use cvn_net::hosts::{parse_ip, split_host_port};
use cvn_pool::pay::Settings;
use cvn_pool::payments::{Payment, PaymentState};
use cvn_pool::work::ShareSettings;
use cvn_pool::{AddressWork, BlockState, FoundBlock, PoolRecord, View, WINDOW_BLOCKS};

use crate::built_in_miner::MinerSwitches;
use crate::keeper::Keeper;
use crate::miner::miner_block_date;
use crate::start::chosen::looks_like_host_name;
use crate::start::pool_mine::hashes_text;

/// How many of the blocks found the page shows (Go: `poolPageBlocks`).
pub const PAGE_BLOCKS: usize = 50;
/// How many addresses it lists (Go: `poolPageAddresses`).
pub const PAGE_ADDRESSES: usize = 500;
/// How many payments (Go: `poolPagePayments`).
pub const PAGE_PAYMENTS: usize = 30;
/// How long one reading of the record serves (Go: `poolPageKeptFor`).
pub const PAGE_KEPT_FOR: Duration = Duration::from_secs(5);

/// How many of the newest blocks the network's speed is worked out from:
/// an hour and a half of them. The explorer's figure is the same.
pub const SPEED_BLOCKS: i64 = 120;
/// What the proof of work is called where pools are listed. The
/// explorer's word is the same.
pub const ALGORITHM: &str = "RandomX (CVN settings)";
/// What stands for the pool's name where the visitor reached it by
/// nothing that is plainly a name.
const NO_NAME: &str = "THIS-POOL";
/// Where the page for a person, as it is kept, has the name the visitor
/// reached the pool by, alone and with the port. Nothing else in the page
/// holds a character of nought.
const BARE_NAME_HERE: &str = "\u{0}name\u{0}";
const NAME_WITH_PORT_HERE: &str = "\u{0}name and port\u{0}";

/// The network's speed in hashes a second, from the difficulty and the
/// date of each of its newest blocks, newest first: their difficulties
/// added up, but the oldest's, over the seconds between the first and the
/// last of them. A difficulty is the number of hashes a block takes on
/// average. The oldest block's hashes were made before its date, where the
/// time counted begins, so they are left out: the work of every block but
/// one, over the gaps between them all. Counting the oldest too gave half
/// as much again for three blocks (the third round of outside review, part
/// R13, N-06). Nought where there is nothing to tell it by.
pub fn network_speed(newest_first: &[(i64, i64)]) -> i64 {
    let (Some(newest), Some((oldest, after_the_oldest))) =
        (newest_first.first(), newest_first.split_last())
    else {
        return 0;
    };
    let seconds = newest.1.saturating_sub(oldest.1);
    if after_the_oldest.is_empty() || seconds <= 0 {
        return 0;
    }
    let work: i128 = after_the_oldest
        .iter()
        .map(|(difficulty, _)| i128::from(*difficulty))
        .sum();
    i64::try_from(work / i128::from(seconds)).unwrap_or(i64::MAX)
}

/// The project's emblem, 128 dots each way, as the page shows it and as a
/// browser shows it on the page's tab.
pub const LOGO: &[u8] = include_bytes!("../assets/cvn-logo.png");

/// What the pool's pages show: the pool's record and the node under it.
pub struct PoolShown {
    pub record: Arc<PoolRecord>,
    pub keeper: Arc<Keeper>,
    /// For how many miners are connected.
    pub switches: Arc<MinerSwitches>,
    /// How many miners are at work ([`WorkServer::miners_working`]).
    ///
    /// [`WorkServer::miners_working`]: crate::work_server::WorkServer::miners_working
    pub working: Arc<AtomicUsize>,
    pub pools_address: String,
    /// The port miners connect to.
    pub work_port: i64,
    /// How many blocks must stand on a block before it counts.
    pub depth: i64,
    /// The figures the pool pays by.
    pub paying: Settings,
    /// The figures it asks its miners by.
    pub shares: ShareSettings,
}

/// One reading of the record and of the chain.
struct Reading {
    view: View,
    /// Every address the record knows, as it was read with the rest: the
    /// page for one address is answered from these.
    standings: BTreeMap<String, AddressWork>,
    payments: Vec<Payment>,
    height: i64,
    network_difficulty: i64,
    /// How many miners are at work.
    miners: usize,
    held_units: i64,
    transfers_not_in_record: usize,
    at: i64,
    /// The whole of it as `/pool.json` gives it.
    json: String,
    /// The page for a person, written the first time it is asked for, with
    /// the places for the visitor's name of the pool.
    page: OnceLock<String>,
}

/// The pool's pages.
pub struct PoolPages {
    shown: PoolShown,
    kept: Mutex<Option<(Instant, Arc<Reading>)>>,
    /// The network's speed as of the newest block, by that block's
    /// identifier: it is worked out once for each block.
    speed: Mutex<Option<(String, i64)>>,
    /// How many times the page for a person has been written.
    written: AtomicUsize,
}

// ---------------------------------------------------------------------------
// Writing JSON
// ---------------------------------------------------------------------------

/// Names and values as one JSON object.
fn object(fields: &[(&str, String)]) -> String {
    let mut out = String::from("{");
    for (place, (name, value)) in fields.iter().enumerate() {
        if place > 0 {
            out.push(',');
        }
        out.push_str(&quoted(name));
        out.push(':');
        out.push_str(value);
    }
    out.push('}');
    out
}

/// A list. One with nothing in it is written `[]`.
///
/// Go: a list that was never added to is written `null`, so a pool with
/// no payments yet says `"payments":null`, and a program in a language
/// that takes `null` for no list at all trips over it. That is mended
/// here (number 157 in `PARITY.md`). The Go program's own miner reads
/// neither form.
fn list(items: impl Iterator<Item = String>) -> String {
    format!("[{}]", items.collect::<Vec<_>>().join(","))
}

fn block_state(state: BlockState) -> &'static str {
    match state {
        BlockState::Waiting => "waiting",
        BlockState::Confirmed => "confirmed",
        BlockState::Lost => "lost",
    }
}

fn payment_state(state: PaymentState) -> &'static str {
    match state {
        PaymentState::Prepared => "prepared",
        PaymentState::Sent => "sent",
        PaymentState::Settled => "settled",
        PaymentState::Returned => "returned",
    }
}

/// When a payment is said to have been made: when it was sent, or else
/// when it was prepared.
fn payment_time(payment: &Payment) -> i64 {
    if payment.sent_at > 0 {
        payment.sent_at
    } else {
        payment.prepared_at
    }
}

/// A part of `whole`, in hundredths, and never more than all of it.
fn percent(work: i64, whole: i64) -> f64 {
    if whole > 0 {
        (work as f64 * 100.0 / whole as f64).clamp(0.0, 100.0)
    } else {
        0.0
    }
}

/// One address as the page gives it (Go: `pageAddress`).
fn address_json(line: &AddressWork, window_work: i64) -> String {
    let account = &line.account;
    object(&[
        ("address", quoted(&line.address)),
        ("window_work", line.work.to_string()),
        ("window_percent", number(percent(line.work, window_work))),
        ("last_share", line.last_share.to_string()),
        ("earned", quoted(&format_units(account.earned))),
        ("in_block", quoted(&format_units(account.in_block))),
        ("in_block_units", account.in_block.to_string()),
        (
            "in_block_waiting",
            quoted(&format_units(line.waiting_in_block)),
        ),
        ("in_block_waiting_units", line.waiting_in_block.to_string()),
        ("owed", quoted(&format_units(account.owed))),
        ("pending", quoted(&format_units(account.pending))),
        ("paid", quoted(&format_units(account.paid))),
        ("earned_units", account.earned.to_string()),
        ("owed_units", account.owed.to_string()),
        ("pending_units", account.pending.to_string()),
        ("paid_units", account.paid.to_string()),
    ])
}

fn block_json(block: &FoundBlock, depth: i64) -> String {
    let mut fields = vec![
        ("height", block.height.to_string()),
        ("hash", quoted(&block.hash)),
        ("time", block.at.to_string()),
        ("finder", quoted(&block.finder)),
        ("reward", quoted(&format_units(block.reward_units))),
        ("reward_units", block.reward_units.to_string()),
        ("state", quoted(block_state(block.state))),
    ];
    if block.state == BlockState::Waiting {
        // The height of the chain at which it counts.
        fields.push((
            "counts_at_height",
            block.height.saturating_add(depth).to_string(),
        ));
    }
    fields.push((
        "parts",
        list(block.parts.iter().map(|part| {
            object(&[
                ("address", quoted(&part.address)),
                ("amount", quoted(&format_units(part.units))),
                ("units", part.units.to_string()),
                ("work", part.work.to_string()),
                ("in_block", part.in_block.to_string()),
            ])
        })),
    ));
    object(&fields)
}

fn payment_json(payment: &Payment) -> String {
    let mut fields = vec![
        ("serial", payment.serial.to_string()),
        ("state", quoted(payment_state(payment.state))),
        ("time", payment_time(payment).to_string()),
    ];
    if !payment.txid.is_empty() {
        fields.push(("tx_id", quoted(&payment.txid)));
    }
    fields.extend([
        ("addresses", payment.lines.len().to_string()),
        ("amount", quoted(&format_units(payment.debits()))),
        ("units", payment.debits().to_string()),
        ("fee_units", payment.fee_units.to_string()),
    ]);
    if payment.mined_at_height != 0 {
        fields.push(("mined_at_height", payment.mined_at_height.to_string()));
    }
    if payment.from_chain {
        fields.push(("from_chain", "true".to_string()));
    }
    fields.push((
        "lines",
        list(payment.lines.iter().map(|line| {
            let mut fields = vec![
                ("address", quoted(&line.address)),
                ("debit", line.debit.to_string()),
                ("receives", line.receives.to_string()),
            ];
            if line.beyond != 0 {
                fields.push(("beyond", line.beyond.to_string()));
            }
            object(&fields)
        })),
    ));
    object(&fields)
}

// ---------------------------------------------------------------------------
// The name a visitor reached the pool by
// ---------------------------------------------------------------------------

/// The name the commands on the page give the pool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolName {
    /// The name or number alone, as `--pool-mine` takes it.
    pub bare: String,
}

impl PoolName {
    /// The name with a port after it, as the fast miner takes it.
    ///
    /// Go: a number of the long kind is written without brackets here too,
    /// `2001:db8::5:28083`, which no program reads as that machine and
    /// that port. It goes in brackets here (number 160 in `PARITY.md`).
    pub fn with_port(&self, port: i64) -> String {
        if self.bare.contains(':') {
            format!("[{}]:{port}", self.bare)
        } else {
            format!("{}:{port}", self.bare)
        }
    }
}

/// The name a visitor reached this pool by, for the commands the page
/// shows: what they typed to open the page is what a miner types to mine
/// here. Anything that is not plainly a machine's name or number is not
/// repeated on the page (Go: `poolNameFor`).
pub fn pool_name_for(host: &str) -> PoolName {
    let name = split_host_port(host).map_or(host, |(name, _)| name);
    let name = name.trim_matches(|c| c == '[' || c == ']');
    let bare = if parse_ip(name).is_some() || looks_like_host_name(name) {
        name.to_string()
    } else {
        NO_NAME.to_string()
    };
    PoolName { bare }
}

// ---------------------------------------------------------------------------
// The page for people
// ---------------------------------------------------------------------------

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// A moment as the page writes it, "2 Jan 15:04 UTC", or nothing for no
/// moment at all (Go: the template's `when`).
pub fn when(at: i64) -> String {
    if at <= 0 {
        return String::new();
    }
    let (_, month, day) = date_of_days(at.div_euclid(86_400));
    let in_day = at.rem_euclid(86_400);
    let name = MONTHS[usize::try_from(month - 1).unwrap_or(0).min(11)];
    format!(
        "{day} {name} {:02}:{:02} UTC",
        in_day / 3_600,
        in_day % 3_600 / 60
    )
}

/// The first sixteen characters of a long text (Go: the template's
/// `short`).
fn short(text: &str) -> String {
    match text.char_indices().nth(16) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

/// A text as it may stand in a page.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&#34;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

const STYLE: &str = "body { font-family: system-ui, sans-serif; margin: 0; background: #f6f5f1; color: #1c1b19; line-height: 1.5; }
main { max-width: 960px; margin: 0 auto; padding: 16px; }
header { display: flex; align-items: center; gap: 14px; margin: 8px 0; }
header img { display: block; flex: none; }
h1 { font-size: 1.5rem; margin: 0; }
h2 { font-size: 1.15rem; margin: 28px 0 8px; }
p { margin: 8px 0; }
.quiet { color: #5d5a52; font-size: 0.92rem; }
.scroll { overflow-x: auto; }
table { border-collapse: collapse; width: 100%; background: #fff; }
th, td { text-align: left; padding: 6px 10px; border-bottom: 1px solid #e3e0d8; white-space: nowrap; }
th { font-weight: 600; }
td.n, th.n { text-align: right; font-variant-numeric: tabular-nums; }
code { font-family: ui-monospace, Consolas, monospace; font-size: 0.9rem; word-break: break-all; }
details { margin: 0; }
summary { cursor: pointer; }
@media (prefers-color-scheme: dark) {
  body { background: #171614; color: #ebe8e0; }
  table { background: #201f1c; }
  th, td { border-color: #36342f; }
  .quiet { color: #a6a299; }
}
";

impl PoolPages {
    pub fn new(shown: PoolShown) -> Self {
        PoolPages {
            shown,
            kept: Mutex::new(None),
            speed: Mutex::new(None),
            written: AtomicUsize::new(0),
        }
    }

    /// How many times the page for a person has been written: for the
    /// tests, which look that it is written once for each reading.
    pub fn pages_written(&self) -> usize {
        self.written.load(Ordering::SeqCst)
    }

    /// The network's speed as of the newest block (see `network_speed`).
    fn network_speed_now(&self) -> i64 {
        let keeper = &self.shown.keeper;
        let (height, hash) = keeper.tip_id();
        let mut kept = self.speed.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((of, speed)) = kept.as_ref()
            && *of == hash
        {
            return *speed;
        }
        // The first block of all is left out: it was not mined against a
        // difficulty and is dated before mining began.
        let lowest = height.saturating_sub(SPEED_BLOCKS - 1).max(1);
        let newest_first: Vec<(i64, i64)> = (lowest..=height)
            .rev()
            .filter_map(|height| keeper.block_at(height))
            .map(|block| (block.difficulty, block.timestamp))
            .collect();
        let speed = network_speed(&newest_first);
        *kept = Some((hash, speed));
        speed
    }

    /// `/pool/stats.json`: the pool's figures under the names that sites
    /// which list pools read, for a visitor who reached the pool as
    /// `host`. The Go program has no such page; `/pool.json` stays as it
    /// is, for the pool's own page and its miners.
    pub fn stats_json(&self, host: &str) -> Vec<u8> {
        let reading = self.current();
        let shown = &self.shown;
        let name = pool_name_for(host).bare;
        let name = if name == NO_NAME { "" } else { name.as_str() };
        // The newest block the pool found that no other has replaced.
        let last = reading
            .view
            .blocks
            .iter()
            .filter(|block| block.state != BlockState::Lost)
            .max_by_key(|block| block.height);
        let mut out = object(&[
            ("coin", quoted("CVN")),
            ("algo", quoted(ALGORITHM)),
            ("network", quoted(&shown.keeper.network().name)),
            ("pool_name", quoted(name)),
            ("stratum_host", quoted(name)),
            ("stratum_port", shown.work_port.to_string()),
            ("hashrate", number(reading.view.speed)),
            ("workers", reading.miners.to_string()),
            ("fee", "0".to_string()),
            // An amount twice: as a number of CVN, which is what such
            // sites read, and exactly, in whole units.
            ("min_pay", format_units(shown.paying.minimum_payment_units)),
            (
                "min_pay_units",
                shown.paying.minimum_payment_units.to_string(),
            ),
            ("network_difficulty", reading.network_difficulty.to_string()),
            ("network_hashrate", self.network_speed_now().to_string()),
            ("height", reading.height.to_string()),
            (
                "last_block",
                last.map_or(0, |block| block.height).to_string(),
            ),
            (
                "last_block_time",
                last.map_or(0, |block| block.at).to_string(),
            ),
            ("time", reading.at.to_string()),
        ]);
        out.push('\n');
        out.into_bytes()
    }

    /// The difficulty a block on `tip` would need at a date.
    fn difficulty_on(&self, tip: &Block, date: i64) -> i64 {
        self.shown
            .keeper
            .with_chain(|chain| chain.next_difficulty_after(tip, date))
            .unwrap_or(i64::MAX)
    }

    /// Reads the record and the chain (Go: `readPoolPage`).
    fn read(&self) -> Reading {
        let shown = &self.shown;
        let keeper = &shown.keeper;
        let now = keeper.clock.unix();
        let tip = keeper.tip();
        // What the next block would need, as the work the pool hands out
        // is made for.
        let mut network_difficulty = tip.difficulty;
        if !tip.hash.is_empty() {
            let date = miner_block_date(tip.timestamp, now, |date| self.difficulty_on(&tip, date));
            network_difficulty = self.difficulty_on(&tip, date);
        }
        let mut view = shown.record.view(network_difficulty, now, PAGE_BLOCKS);
        let others = std::mem::take(&mut view.others);
        let standings = view
            .addresses
            .iter()
            .cloned()
            .chain(others)
            .map(|line| (line.address.clone(), line))
            .collect();
        let mut reading = Reading {
            view,
            standings,
            payments: shown.record.payments(PAGE_PAYMENTS),
            height: tip.height,
            network_difficulty,
            // Go: every connection that logged in, whether or not it ever
            // did any work (the third round of outside review, part R11,
            // G-02).
            miners: shown.working.load(Ordering::SeqCst),
            // What the pool's address holds on the chain: the rewards of
            // its blocks, less what has been paid out.
            held_units: keeper.balances.of(&shown.pools_address).unwrap_or(0),
            transfers_not_in_record: shown.record.unknown_transfers().len(),
            at: now,
            json: String::new(),
            page: OnceLock::new(),
        };
        reading.json = self.json_of(&reading);
        reading
    }

    /// The reading of the record for the page, or the one taken a moment
    /// ago (Go: `currentPoolPage`).
    fn current(&self) -> Arc<Reading> {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let now = self.shown.keeper.clock.instant();
        if let Some((at, reading)) = kept.as_ref()
            && now.saturating_duration_since(*at) < PAGE_KEPT_FOR
        {
            return Arc::clone(reading);
        }
        let reading = Arc::new(self.read());
        *kept = Some((now, Arc::clone(&reading)));
        reading
    }

    fn json_of(&self, reading: &Reading) -> String {
        let shown = &self.shown;
        let view = &reading.view;
        let cvn = |units: i64| quoted(&format_units(units));
        let listed = view.addresses.len().min(PAGE_ADDRESSES);
        let mut out = object(&[
            ("network", quoted(&shown.keeper.network().name)),
            ("pool_address", quoted(&shown.pools_address)),
            ("fee_percent", "0".to_string()),
            ("work_port", shown.work_port.to_string()),
            ("window_blocks", WINDOW_BLOCKS.to_string()),
            ("share_seconds", number(shown.shares.share_seconds)),
            ("height", reading.height.to_string()),
            ("network_difficulty", reading.network_difficulty.to_string()),
            ("miners_connected", reading.miners.to_string()),
            ("speed_hashes_per_second", number(view.speed)),
            ("speed", quoted(&hashes_text(view.speed))),
            ("blocks_found", view.blocks_found.to_string()),
            ("blocks_waiting", view.waiting.to_string()),
            ("blocks_confirmed", view.confirmed.to_string()),
            ("blocks_lost", view.lost.to_string()),
            ("confirm_blocks", shown.depth.to_string()),
            ("owed", cvn(view.owed)),
            ("owed_units", view.owed.to_string()),
            ("earned_units", view.earned.to_string()),
            ("pending_units", view.pending.to_string()),
            ("pending", cvn(view.pending)),
            ("paid_units", view.paid.to_string()),
            ("paid", cvn(view.paid)),
            ("minimum_payment", cvn(shown.paying.minimum_payment_units)),
            ("payment_fee", cvn(shown.paying.payment_fee_units)),
            ("smallest_payment", cvn(shown.paying.smallest_payment_units)),
            (
                "pay_any_amount_after_hours",
                (shown.paying.pay_any_amount_after / 3_600).to_string(),
            ),
            ("payments_settled", view.payments_settled.to_string()),
            ("in_block", cvn(view.in_block)),
            ("in_block_units", view.in_block.to_string()),
            ("in_block_floor", cvn(shown.shares.in_block_floor_units)),
            ("in_block_waiting", cvn(view.waiting_in_block)),
            ("in_block_waiting_units", view.waiting_in_block.to_string()),
            (
                "transfers_not_in_record",
                reading.transfers_not_in_record.to_string(),
            ),
            ("payments", list(reading.payments.iter().map(payment_json))),
            ("held", cvn(reading.held_units)),
            ("held_units", reading.held_units.to_string()),
            (
                "blocks",
                list(
                    view.blocks
                        .iter()
                        .map(|block| block_json(block, shown.depth)),
                ),
            ),
            ("window_work", view.window_work.to_string()),
            (
                "addresses",
                list(
                    view.addresses[..listed]
                        .iter()
                        .map(|line| address_json(line, view.window_work)),
                ),
            ),
            (
                "addresses_not_shown",
                (view.addresses.len() - listed).to_string(),
            ),
            ("time", reading.at.to_string()),
        ]);
        out.push('\n');
        out
    }

    /// `/pool.json`: every figure of the page.
    pub fn json(&self) -> Vec<u8> {
        self.current().json.clone().into_bytes()
    }

    /// `/pool.json?address=`: one address, whether or not it is among
    /// those the page has room to list.
    ///
    /// Go: the record is read afresh for it at every request, and held
    /// while it is, however often it is asked: many such requests held up
    /// the shares, the blocks and the payments. And the address's work as
    /// it is then was set against the window of the reading of a moment
    /// ago, so that an address could be said to have more than all of the
    /// window. Here it is answered from that reading, as the rest of the
    /// page is (the third round of outside review, part R11, G-01).
    pub fn address_json(&self, address: &str) -> Vec<u8> {
        let reading = self.current();
        let nothing = || AddressWork {
            address: address.to_string(),
            work: 0,
            last_share: 0,
            account: Default::default(),
            waiting_in_block: 0,
        };
        let line = reading
            .standings
            .get(address)
            .cloned()
            .unwrap_or_else(nothing);
        let mut out = address_json(&line, reading.view.window_work);
        out.push('\n');
        out.into_bytes()
    }

    /// `/pool`: the page for a person, who reached the pool as `host`.
    ///
    /// Go: the page is written afresh at every request. Here it is written
    /// once for each reading of the record, and the name the visitor
    /// reached the pool by is put in its places (the third round of outside
    /// review, part R11, G-02).
    pub fn html(&self, host: &str) -> Vec<u8> {
        let reading = self.current();
        let kept = reading.page.get_or_init(|| self.page_of(&reading));
        let name = pool_name_for(host);
        kept.replace(BARE_NAME_HERE, &escaped(&name.bare))
            .replace(
                NAME_WITH_PORT_HERE,
                &escaped(&name.with_port(self.shown.work_port)),
            )
            .into_bytes()
    }

    /// The page for a person, from one reading, with places for the name
    /// the visitor reached the pool by.
    fn page_of(&self, reading: &Reading) -> String {
        self.written.fetch_add(1, Ordering::SeqCst);
        let shown = &self.shown;
        let view = &reading.view;
        let depth = shown.depth;
        let cvn = format_units;
        let network = escaped(&shown.keeper.network().name);
        let (bare, with_port) = (BARE_NAME_HERE, NAME_WITH_PORT_HERE);
        let mut page = String::with_capacity(16 * 1024);
        let mut put = |text: &str| page.push_str(text);

        put(&format!(
            "<!doctype html>
<html lang=\"en\">
<head>
<meta charset=\"utf-8\">
<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">
<meta http-equiv=\"refresh\" content=\"30\">
<meta name=\"referrer\" content=\"no-referrer\">
<title>CVN pool ({network})</title>
<link rel=\"icon\" type=\"image/png\" href=\"pool/logo.png\">
<style>
{STYLE}</style>
</head>
<body>
<main>
<header><img src=\"pool/logo.png\" width=\"56\" height=\"56\" alt=\"Covenant Standard emblem\"><h1>CVN pool</h1></header>
<p>Network: <b>{network}</b>. This pool takes no fee. A block's reward is divided among the most recent shares, counted back over the work of {WINDOW_BLOCKS} blocks.</p>
"
        ));
        put(&format!(
            "<p class=\"quiet\"><strong>A block this pool finds pays the miners itself.</strong> Its reward is divided among the addresses that did the recent work, and each part of {floor} CVN or more is paid in the block, straight to its address: the pool never holds it. A block has room for {REWARD_MAX_OUTPUTS} addresses. Parts that are smaller, or that do not fit, go to the pool's address <code>{address}</code> and are owed. What is owed is paid by ordinary transfers from that address: on every payment run to every address owed {minimum} CVN or more, and to an address that has not been paid in the last {hours} hours whatever it is owed, if that is {smallest} CVN or more. Each transfer carries a fee of {fee} CVN, shared among the addresses it pays. A block counts in these figures once {depth} more blocks stand on it; one that another block has replaced by then counts for nothing.</p>
",
            floor = cvn(shown.shares.in_block_floor_units),
            address = escaped(&shown.pools_address),
            minimum = cvn(shown.paying.minimum_payment_units),
            hours = shown.paying.pay_any_amount_after / 3_600,
            smallest = cvn(shown.paying.smallest_payment_units),
            fee = cvn(shown.paying.payment_fee_units),
        ));
        put(&format!(
            "
<div class=\"scroll\">
<table>
<tr><th>Pool speed</th><td>{speed}</td></tr>
<tr><th>Miners connected</th><td>{miners}</td></tr>
<tr><th>Blocks found</th><td>{found} ({confirmed} count, {waiting} waiting, {lost} lost)</td></tr>
<tr><th>Paid to miners by the blocks themselves</th><td>{in_block} CVN in blocks that count, and {in_block_waiting} CVN in blocks still waiting</td></tr>
<tr><th>Owed to miners by the pool</th><td>{owed} CVN</td></tr>
<tr><th>In payments on their way</th><td>{pending} CVN</td></tr>
<tr><th>Paid by the pool so far</th><td>{paid} CVN in {settled} payment(s)</td></tr>
<tr><th>Held at the pool's address</th><td>{held} CVN</td></tr>
<tr><th>Chain height</th><td>{height}</td></tr>
<tr><th>Network difficulty</th><td>{difficulty}</td></tr>
</table>
</div>
",
            speed = hashes_text(view.speed),
            miners = reading.miners,
            found = view.blocks_found,
            confirmed = view.confirmed,
            waiting = view.waiting,
            lost = view.lost,
            in_block = cvn(view.in_block),
            in_block_waiting = cvn(view.waiting_in_block),
            owed = cvn(view.owed),
            pending = cvn(view.pending),
            paid = cvn(view.paid),
            settled = view.payments_settled,
            held = cvn(reading.held_units),
            height = reading.height,
            difficulty = reading.network_difficulty,
        ));
        // The program is `cvn_miner` here, where the Go program is
        // `cvn_node`.
        put(&format!(
            "
<h2>To mine here</h2>
<p>Put the fast miner (the CVN edition of XMRig) in your CVN folder, as the mining guide describes, and start the miner with this pool's name:</p>
<p><code>LaunchMiner.bat --network {network} --pool-mine {bare}</code> on Windows, <code>./cvn_miner --network {network} --pool-mine {bare}</code> on Linux.</p>
<p class=\"quiet\">The mining address saved on your machine is the one this pool counts your work for and pays. No node runs on your machine and no chain is downloaded. The fast miner can also be started by hand: <code>xmrig -o {with_port} -u CVN_YOUR_ADDRESS -a rx/0 --keepalive</code></p>
"
        ));

        // Go: "blocks not yet 100 deep", whatever the pool's own figure is
        // (number 159 in `PARITY.md`).
        put(&format!(
            "
<h2>Miners</h2>
<p class=\"quiet\">Work is what each address has in the window a block found now would be divided over. In blocks is what the blocks that count paid it themselves; waiting is the same for blocks not yet {depth} deep, which is on the chain already. Owed is what went to the pool's address for it and is not yet paid. On its way is in a payment that has been sent and is not yet too deep to be replaced.</p>
"
        ));
        if view.addresses.is_empty() {
            put("<p class=\"quiet\">No shares yet.</p>\n");
        } else {
            put(
                "<div class=\"scroll\">\n<table>\n<tr><th>Address</th><th class=\"n\">Work</th><th class=\"n\">Part</th><th class=\"n\">In blocks</th><th class=\"n\">Waiting</th><th class=\"n\">Owed</th><th class=\"n\">On its way</th><th class=\"n\">Paid</th><th>Last share</th></tr>\n",
            );
            let listed = view.addresses.len().min(PAGE_ADDRESSES);
            for line in &view.addresses[..listed] {
                let account = &line.account;
                put(&format!(
                    "<tr><td><code>{}</code></td><td class=\"n\">{}</td><td class=\"n\">{:.2}%</td><td class=\"n\">{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td><td>{}</td></tr>\n",
                    escaped(&line.address),
                    line.work,
                    percent(line.work, view.window_work),
                    cvn(account.in_block),
                    cvn(line.waiting_in_block),
                    cvn(account.owed),
                    cvn(account.pending),
                    cvn(account.paid),
                    when(line.last_share),
                ));
            }
            put("</table>\n</div>\n");
            // Go: "more addresses are in pool.json", which lists no more
            // of them than this (the third round of outside review, part
            // R11, G-02).
            if view.addresses.len() > listed {
                put(&format!(
                    "<p class=\"quiet\">{} more address(es) are not listed here. <code>pool.json?address=</code> and an address gives any one of them.</p>\n",
                    view.addresses.len() - listed
                ));
            }
        }

        put("\n<h2>Blocks found</h2>\n");
        if view.blocks.is_empty() {
            put("<p class=\"quiet\">None yet.</p>\n");
        } else {
            put(
                "<div class=\"scroll\">\n<table>\n<tr><th class=\"n\">Height</th><th>Block</th><th>Found</th><th class=\"n\">Reward</th><th>State</th><th>Divided among</th></tr>\n",
            );
            for block in &view.blocks {
                let until = if block.state == BlockState::Waiting {
                    format!(" until #{}", block.height.saturating_add(depth))
                } else {
                    String::new()
                };
                put(&format!(
                    "<tr><td class=\"n\">{}</td><td><code>{}</code></td><td>{}</td><td class=\"n\">{}</td><td>{}{until}</td>\n<td><details><summary>{} address(es)</summary>",
                    block.height,
                    escaped(&short(&block.hash)),
                    when(block.at),
                    cvn(block.reward_units),
                    block_state(block.state),
                    block.parts.len(),
                ));
                for part in &block.parts {
                    put(&format!(
                        "<div><code>{}</code> {} CVN{}</div>",
                        escaped(&part.address),
                        cvn(part.units),
                        if part.in_block {
                            ", paid in the block"
                        } else {
                            ", owed"
                        },
                    ));
                }
                put("</details></td></tr>\n");
            }
            put("</table>\n</div>\n");
        }

        put("\n<h2>Payments</h2>\n");
        if reading.transfers_not_in_record > 0 {
            put(&format!(
                "<p><strong>Payments are waiting.</strong> The pool's address has sent {} transfer(s) that this record does not know of: it was put back from an older copy, or a transfer was sent by hand. Nothing is paid until each is {depth} blocks deep and has been taken into the record, so that nobody is paid twice.</p>\n",
                reading.transfers_not_in_record
            ));
        }
        if reading.payments.is_empty() {
            put("<p class=\"quiet\">None yet.</p>\n");
        } else {
            put(
                "<div class=\"scroll\">\n<table>\n<tr><th class=\"n\">Number</th><th>When</th><th>State</th><th class=\"n\">Amount</th><th class=\"n\">Addresses</th><th>Transfer</th></tr>\n",
            );
            for payment in &reading.payments {
                let mut state = payment_state(payment.state).to_string();
                if payment.mined_at_height != 0 {
                    state.push_str(&format!(" (block #{})", payment.mined_at_height));
                }
                if payment.from_chain {
                    state.push_str(", found in the chain");
                }
                put(&format!(
                    "<tr><td class=\"n\">{}</td><td>{}</td><td>{state}</td><td class=\"n\">{}</td><td class=\"n\">{}</td><td><code>{}</code></td></tr>\n",
                    payment.serial,
                    when(payment_time(payment)),
                    cvn(payment.debits()),
                    payment.lines.len(),
                    escaped(&short(&payment.txid)),
                ));
            }
            put("</table>\n</div>\n");
        }
        put(
            "\n<p class=\"quiet\">The same figures for a program: <a href=\"pool.json\">pool.json</a>. This page reloads every 30 seconds.</p>\n</main>\n</body>\n</html>\n",
        );
        page
    }
}
