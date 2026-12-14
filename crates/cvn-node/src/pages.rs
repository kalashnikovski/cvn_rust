//! What a node answers over HTTP.
//!
//! A node answers two sets of requests (Go: `http_api.go`).
//!
//! The first is what other nodes and wallets ask for: blocks in batches
//! for a node that is catching up, the newest block and the total work
//! behind it for a node comparing chains, the coins at an address for a
//! wallet building a transfer, and a finished transfer handed in to be
//! passed on. A browser asking for the first page gets the block explorer.
//! Everything here is read from the chain or checked against it; a node
//! never signs anything for whoever asks.
//!
//! The second is one small page that says the node is up and how far it
//! has got, for a wallet on the same machine and for whoever keeps the
//! node running.
//!
//! Which page a path leads to, and where a request for an untidy path is
//! sent on to, is decided as the Go library's `ServeMux` decides it. Every
//! status, header and body here is held to the Go program's own by
//! `vectors/pages.json`, but where an oddity of the Go program is mended:
//! that is said at the place, with its number in `PARITY.md`.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};

use cvn_core::address::looks_like_address;
use cvn_core::amount::format_units;
use cvn_core::block::{block_size_bytes, is_tx_fork_height, transaction_path, transactions_digest};
use cvn_core::json::{number, quoted};
use cvn_core::network::Network;
use cvn_core::records::issued_through;
use cvn_core::transfer::content_digest;
use cvn_core::wallet::{sort_spendable, spendable_coins_to_json};
use cvn_core::wire::{
    Block, blocks_to_json, decode_transfer_from_peer, transaction_to_json, transactions_to_json,
};
use cvn_net::chain::Chain;
use cvn_net::hosts::{is_loopback, parse_ip, split_host_port};
use cvn_net::room::{RateLimiters, address_key};
use cvn_net::sync::{SYNC_BATCH_MAX_BYTES, blocks_for_batch};

use crate::keeper::Keeper;
use crate::pool_page::{ALGORITHM, LOGO, PoolPages, SPEED_BLOCKS, network_speed};
use crate::races::Races;
use crate::urls::{clean_path, hex_escape_non_ascii, html_escape, segments};
use crate::web::{
    BODY_READ_OFF_AT_MOST, Body, NoPlace, Places, Request, Response, Site, UntilSent, status_text,
};

/// How many pages of blocks are held at once, made and not yet taken by
/// whoever asked. A page is up to four megabytes and its caller may take
/// two minutes over it, so without a limit slow callers could fill the
/// machine's memory. The Go program has no such limit: it writes a page
/// out as it makes it and holds none of it.
pub const BLOCK_PAGES_AT_ONCE: usize = 32;

/// How many of them one address may hold, so that one caller cannot take
/// them all. A node catching up asks for one at a time. This machine's
/// own callers are not held to it.
pub const BLOCK_PAGES_PER_ADDRESS: usize = 4;

/// How many lists of an address's coins are made at once. Finding one
/// address's coins reads every coin there is (Go: `coinListsInProgress`).
pub const COIN_LISTS_AT_ONCE: usize = 4;

/// How many transfers an address from outside may hand in at once, and
/// how many more each second after that. The Go program has no such
/// allowance.
pub const TRANSFERS_IN_AT_ONCE: f64 = 20.0;
pub const TRANSFERS_IN_A_SECOND: f64 = 1.0;

/// How many of the network's figures (`/supply`, two of its plain forms,
/// and `/network`) an address from outside may ask for at once, and how
/// many more each second after that.
pub const FIGURE_PAGES_AT_ONCE: f64 = 20.0;
pub const FIGURE_PAGES_A_SECOND: f64 = 1.0;

const UNITS_PER_CVN: f64 = 100_000_000.0;

/// The pages of the first set, by the parts of their paths. Any other path
/// is the first page's to answer.
const SYNC_PAGES: &[&[&str]] = &[
    &["blocks", "batch"],
    &["tip"],
    &["blockhash"],
    &["block"],
    &["transaction"],
    &["utxos"],
    &["audit"],
    &["pool.json"],
    &["pool"],
    // The emblem on a pool's page. The Go program has no such page.
    &["pool", "logo.png"],
    // A pool's figures under the names that sites which list pools read.
    // The Go program has no such page.
    &["pool", "stats.json"],
    // What sites that list coins and mining calculators ask for. The Go
    // program has no such pages (number 169 in `PARITY.md`).
    &["supply"],
    &["supply", "circulating"],
    &["supply", "total"],
    &["supply", "max"],
    &["network"],
    // That a transaction is in a block, for one who does not hold the
    // block. The Go program has no such page (number 171 in `PARITY.md`).
    &["proof"],
];

/// The places in that list of a pool's figures for a program, of its page
/// for a person, and of its figures for sites that list pools.
const POOL_FIGURES: usize = 7;
const POOL_FOR_A_PERSON: usize = 8;
const POOL_FOR_TRACKERS: usize = 10;

/// The places in that list of the supply, of its three figures each by
/// itself, and of the network's figures.
const SUPPLY: usize = 11;
const SUPPLY_CIRCULATING: usize = 12;
const SUPPLY_ISSUED: usize = 13;
const SUPPLY_AT_MOST: usize = 14;
const NETWORK: usize = 15;

/// The place of the page that shows a transaction to be in a block.
const PROOF: usize = 16;

/// The longest name of a transaction the page of proofs looks for.
const PROOF_NAME_AT_MOST: usize = 256;

/// The one page of the second set.
const STATUS_PAGES: &[&[&str]] = &[&["status"]];

/// Where a request is to be answered.
enum Found {
    /// It is sent on to a tidier path.
    SentOn(Response),
    /// A page, by its place in the list.
    Page(usize),
    /// No page of the list: the first page's to answer, in the first set.
    Other,
    /// Its path is no path at all.
    Nowhere,
}

/// An amount in units as a number of CVN, for display only (Go:
/// `Amount.CVN`).
fn cvn(units: i64) -> f64 {
    units as f64 / UNITS_PER_CVN
}

/// A whole number as the Go program reads one from a question: digits,
/// with a sign before them if any, and nothing else (Go:
/// `strconv.ParseInt(text, 10, 64)`).
fn whole_number(text: &[u8]) -> Option<i64> {
    std::str::from_utf8(text).ok()?.parse::<i64>().ok()
}

/// A text of any bytes as the Go program writes it in an answer: every
/// byte that is no part of a letter is written as the mark for a letter
/// that could not be read.
fn text_of_any_bytes(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len());
    for piece in bytes.utf8_chunks() {
        text.push_str(piece.valid());
        for _ in piece.invalid() {
            text.push(char::REPLACEMENT_CHARACTER);
        }
    }
    text
}

/// One name and its value, written as JSON after the names before it.
fn field(out: &mut String, name: &str, value: &str) {
    out.push(if out.is_empty() { '{' } else { ',' });
    out.push_str(&quoted(name));
    out.push(':');
    out.push_str(value);
}

/// The names and values as one JSON object on a line of its own, as the
/// Go program's encoder ends every answer.
fn object(fields: &[(&str, String)]) -> Vec<u8> {
    let mut out = String::new();
    for (name, value) in fields {
        field(&mut out, name, value);
    }
    if out.is_empty() {
        out.push('{');
    }
    out.push_str("}\n");
    out.into_bytes()
}

/// An answer that is an error in plain words (Go: `http.Error`).
fn error(response: &mut Response, status: u16, words: &str) {
    response
        .headers
        .retain(|(name, _)| name != "Content-Length");
    response.set("Content-Type", "text/plain; charset=utf-8");
    response.set("X-Content-Type-Options", "nosniff");
    response.status = status;
    response.body = format!("{words}\n").into_bytes();
}

/// Sends a request on to another path (Go: `http.Redirect` with status
/// 307).
fn sent_on(request: &Request, target: &[u8]) -> Response {
    let mut response = Response::new(307);
    response.set("Location", hex_escape_non_ascii(target));
    if request.method == "GET" || request.method == "HEAD" {
        response.set("Content-Type", "text/html; charset=utf-8");
    }
    if request.method == "GET" {
        let mut body = b"<a href=\"".to_vec();
        body.extend_from_slice(&html_escape(target));
        body.extend_from_slice(format!("\">{}</a>.\n\n", status_text(307)).as_bytes());
        response.body = body;
    }
    response
}

/// How a page that only reads may be asked.
const READ_ONLY: &str = "GET, HEAD";

/// How the first page and those beside it may be asked: they also say what
/// may be asked of them.
const READ_OR_ASK_WHAT: &str = "GET, HEAD, OPTIONS";

/// Whether a request only reads: `GET`, or `HEAD`, which is `GET` answered
/// without its body.
fn only_reads(request: &Request) -> bool {
    request.method == "GET" || request.method == "HEAD"
}

/// Makes an answer the refusal of a request that asked a page that only
/// reads to do something else, and names the ways the page may be asked.
///
/// Go: most pages do not look at how they were asked, so `POST /tip` and
/// `DELETE /tip` are answered like `GET /tip`. That is mended here (number
/// 74 in `PARITY.md`). Every program that asks a node for these pages, the
/// Go program, this one and the block explorer among them, asks with `GET`.
fn asked_the_wrong_way(mut response: Response, allowed: &str) -> Response {
    response.status = 405;
    response.set("Allow", allowed);
    response
}

/// Finds the page for a request among those listed (Go:
/// `ServeMux.findHandler`).
fn find(pages: &[&[&str]], request: &Request) -> Found {
    let escaped = request.address.escaped_path();
    let path = if request.method == "CONNECT" {
        // A request to be joined through to somewhere is answered under
        // its path as it came.
        escaped
    } else {
        let cleaned = clean_path(&escaped);
        if cleaned != escaped {
            let mut target = cleaned;
            // A lone `?` at the end of the address is not sent on.
            if !request.address.raw_query.is_empty() {
                target.push(b'?');
                target.extend_from_slice(&request.address.raw_query);
            }
            return Found::SentOn(sent_on(request, &target));
        }
        cleaned
    };
    let Some(parts) = segments(&path) else {
        return Found::Nowhere;
    };
    let page = pages.iter().position(|page| {
        page.len() == parts.len()
            && page
                .iter()
                .zip(&parts)
                .all(|(name, part)| name.as_bytes() == part.as_slice())
    });
    page.map_or(Found::Other, Found::Page)
}

/// A place for a list of coins that is being made.
pub struct ListPlace(Arc<AtomicUsize>);

impl Drop for ListPlace {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// The pages of a node.
pub struct Pages {
    keeper: Arc<Keeper>,
    pub races: Arc<Races>,
    /// Every seed's node-to-node address, as the page of seeds shows them
    /// (Go: `seedGossipAddresses`).
    seed_addresses: Vec<String>,
    /// Each caller's allowance of coin lists: ten at once, then one every
    /// two seconds (Go: `coinListAllowance`).
    coin_lists: Mutex<RateLimiters>,
    /// Each caller's allowance of transfers handed in: twenty at once,
    /// then one a second. The Go program has none.
    transfers_in: Mutex<RateLimiters>,
    lists_in_progress: Arc<AtomicUsize>,
    /// The places for pages of blocks that are being sent.
    block_pages: Arc<Places>,
    /// The address this node mines to (Go: `CustomMinerAddress`).
    miner_address: RwLock<String>,
    /// Reads the block explorer's page, if it is there to be read.
    explorer: Box<dyn Fn() -> Option<Vec<u8>> + Send + Sync>,
    /// The pool's pages, on a node that runs a pool (Go: `addPoolPages`).
    pool: OnceLock<Arc<PoolPages>>,
    /// Whether this node was started as a pool. Its pool is there only once
    /// it has caught up with the network, and until then it says that it
    /// is starting, where a node that is no pool says so (number 163 in
    /// `PARITY.md`).
    pool_to_come: AtomicBool,
    /// The supply and the network's figures as of one block, by that
    /// block's identifier: worked out once for a block and handed out
    /// from here until the next. It is held only to be looked at or set.
    figures: Mutex<Option<(String, Arc<Figures>)>>,
    /// Held by the one request that works the figures out.
    figures_worked_out: Mutex<()>,
    /// Each caller's allowance of the figures' pages: twenty at once, then
    /// one a second. The Go program has no such pages.
    figure_pages: Mutex<RateLimiters>,
}

/// The answers of `/supply`, its three plain forms, and `/network`.
struct Figures {
    supply: Vec<u8>,
    circulating: Vec<u8>,
    issued: Vec<u8>,
    network: Vec<u8>,
}

/// An amount by itself on a line, as the plain forms of `/supply` give it.
fn plain_amount(units: i64) -> Vec<u8> {
    format!("{}\n", format_units(units)).into_bytes()
}

/// The height of the first block after the newest, at `newest`, whose
/// reward is halved: nought where no halving is left.
///
/// Epochs are counted as the reward counts them
/// ([`cvn_core::network::Economics::reward_units_at`]): from block 1, the
/// epoch of a height being `(height - 1) / epoch_blocks`, so that an epoch
/// begins at a height one more than a whole number of epochs. The next
/// block is itself the halving where it begins an epoch after the first.
/// The figure was worked out from `newest / epoch_blocks`, which passed
/// over the halving one block away when the newest block was the last of
/// an epoch, and so gave none for the last halving from the block before
/// it (the third round of outside review, part R13, N-15).
pub fn next_halving_height(network: &Network, newest: i64) -> i64 {
    let economics = &network.economics;
    let per_epoch = economics.epoch_blocks;
    if per_epoch <= 0 {
        return 0;
    }
    let next = newest.max(0).saturating_add(1);
    let epoch_of_next = (next - 1) / per_epoch;
    let begins_an_epoch = (next - 1) % per_epoch == 0 && epoch_of_next > 0;
    let halving = if begins_an_epoch {
        Some(next)
    } else {
        epoch_of_next
            .checked_add(1)
            .and_then(|epoch| epoch.checked_mul(per_epoch))
            .and_then(|before_it| before_it.checked_add(1))
    };
    halving
        .filter(|halving| *halving <= economics.emission_end_height())
        .unwrap_or(0)
}

/// Everything the schedule has issued through the block at `height`,
/// reckoned an epoch at a time. It is what
/// [`cvn_core::records::issued_through`] gives going through every block,
/// which a page asked for at every block cannot afford on a long chain.
pub fn issued_by_schedule(network: &Network, height: i64) -> i64 {
    let economics = &network.economics;
    let per_epoch = economics.epoch_blocks;
    if per_epoch <= 0 {
        return issued_through(network, height);
    }
    let height = height.clamp(0, economics.emission_end_height().max(0));
    let (whole_epochs, further) = (height / per_epoch, height % per_epoch);
    // An epoch's reward is that of its first block.
    let reward_of = |epoch: i64| economics.reward_units_at(epoch.wrapping_mul(per_epoch) + 1);
    let whole: i64 = (0..whole_epochs).fold(0i64, |issued, epoch| {
        issued.wrapping_add(reward_of(epoch).wrapping_mul(per_epoch))
    });
    whole.wrapping_add(reward_of(whole_epochs).wrapping_mul(further))
}

/// What a pool's pages say until the pool has started: it starts once the
/// node has caught up with the network (number 163 in `PARITY.md`).
const POOL_IS_STARTING: &str = "pool is starting: it is catching up with the network";

/// Reads the block explorer's page, `explorer.html`. It is looked for in
/// the folder the node was started in, and then beside the program's own
/// file (Go: `explorerPage`). The two are not always the same folder: a
/// seed set up by the scripts runs in the folder that holds its chain,
/// while the page stays with the program.
pub fn explorer_page() -> Option<Vec<u8>> {
    if let Ok(page) = std::fs::read("explorer.html") {
        return Some(page);
    }
    let program = std::env::current_exe().ok()?;
    std::fs::read(program.parent()?.join("explorer.html")).ok()
}

impl Pages {
    pub fn new(
        keeper: Arc<Keeper>,
        races: Arc<Races>,
        seed_addresses: Vec<String>,
        explorer: Box<dyn Fn() -> Option<Vec<u8>> + Send + Sync>,
    ) -> Self {
        let now = keeper.clock.instant();
        Pages {
            keeper,
            races,
            seed_addresses,
            coin_lists: Mutex::new(RateLimiters::new(10.0, 0.5, now)),
            transfers_in: Mutex::new(RateLimiters::new(
                TRANSFERS_IN_AT_ONCE,
                TRANSFERS_IN_A_SECOND,
                now,
            )),
            lists_in_progress: Arc::new(AtomicUsize::new(0)),
            block_pages: Places::new(BLOCK_PAGES_AT_ONCE, BLOCK_PAGES_PER_ADDRESS, 0),
            miner_address: RwLock::new(String::new()),
            explorer,
            pool: OnceLock::new(),
            pool_to_come: AtomicBool::new(false),
            figures: Mutex::new(None),
            figures_worked_out: Mutex::new(()),
            figure_pages: Mutex::new(RateLimiters::new(
                FIGURE_PAGES_AT_ONCE,
                FIGURE_PAGES_A_SECOND,
                now,
            )),
        }
    }

    /// Tells the pages that this node is to be a pool, before its pool has
    /// started.
    pub fn expect_pool(&self) {
        self.pool_to_come.store(true, Ordering::SeqCst);
    }

    /// Makes this node's pages those of a pool too. It is done once, when
    /// the pool starts.
    pub fn set_pool(&self, pool: Arc<PoolPages>) {
        let _ = self.pool.set(pool);
    }

    /// Sets the address this node mines to.
    pub fn set_miner_address(&self, address: &str) {
        *self
            .miner_address
            .write()
            .unwrap_or_else(PoisonError::into_inner) = address.to_string();
    }

    /// Forgets the allowance of every caller not heard from for half an
    /// hour. A node does this every ten minutes (Go: the part of
    /// `pruneNetworkTables` about `IPTokensMap`, which holds these beside
    /// the allowances of messages).
    pub fn forget_idle_allowances(&self) {
        let now = self.keeper.clock.instant();
        self.coin_lists
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .forget_idle(now);
        self.transfers_in
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .forget_idle(now);
        self.figure_pages
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .forget_idle(now);
    }

    /// How many allowances are kept for callers: of coin lists, of
    /// transfers handed in, and of the network's figures.
    pub fn allowances_kept(&self) -> usize {
        let kept = |allowances: &Mutex<RateLimiters>| {
            allowances
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .kept()
        };
        kept(&self.coin_lists) + kept(&self.transfers_in) + kept(&self.figure_pages)
    }

    /// Gives every caller its whole allowances back. For tests.
    pub fn forget_allowances(&self) {
        let now = self.keeper.clock.instant();
        *self
            .coin_lists
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = RateLimiters::new(10.0, 0.5, now);
        *self
            .transfers_in
            .lock()
            .unwrap_or_else(PoisonError::into_inner) =
            RateLimiters::new(TRANSFERS_IN_AT_ONCE, TRANSFERS_IN_A_SECOND, now);
        *self
            .figure_pages
            .lock()
            .unwrap_or_else(PoisonError::into_inner) =
            RateLimiters::new(FIGURE_PAGES_AT_ONCE, FIGURE_PAGES_A_SECOND, now);
    }

    /// Writes on an answer which block was the newest when it was read,
    /// in two headers a page in a browser may read too. Whoever calls
    /// this holds the chain still, and has read what it answers under the
    /// same hold. The Go program says nothing of it (the second outside
    /// review, part 5, F-07).
    fn says_which_block(&self, response: &mut Response) {
        let (height, hash) = self.keeper.tip_id();
        response.set("X-CVN-Height", height.to_string());
        response.set("X-CVN-Block-Hash", &hash);
        response.set(
            "Access-Control-Expose-Headers",
            "X-CVN-Height, X-CVN-Block-Hash",
        );
    }

    /// Takes one of the places for a list of coins that is being made, if
    /// one is free. It is given back when what this hands over is let go.
    pub fn take_list_place(&self) -> Option<ListPlace> {
        self.lists_in_progress
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |making| {
                (making < COIN_LISTS_AT_ONCE).then_some(making + 1)
            })
            .ok()
            .map(|_| ListPlace(Arc::clone(&self.lists_in_progress)))
    }

    /// Answers a request of the first set (Go: `syncAPI`).
    pub fn answer(&self, request: &Request, body: &mut dyn Body) -> Response {
        let page = match find(SYNC_PAGES, request) {
            Found::SentOn(response) => return response,
            Found::Nowhere => {
                let mut response = Response::new(200);
                error(&mut response, 404, "404 page not found");
                return response;
            }
            Found::Other => return self.first_page(request),
            Found::Page(page) => page,
        };
        // The pages that only read. The page of one address's balance keeps
        // its own header here, as on its other answers.
        if matches!(page, 0..=3 | 5 | 6 | SUPPLY..=PROOF) && !only_reads(request) {
            let origin = if page == 6 { "" } else { "*" };
            return asked_the_wrong_way(self.json(200, origin), READ_ONLY);
        }
        match page {
            0 => self.blocks_in_a_batch(request),
            1 => self.newest_in_short(),
            2 => self.identifier_of_a_block(request),
            3 => self.newest_in_full(),
            4 => self.transfer_handed_in(request, body),
            5 => self.coins_of_an_address(request),
            6 => self.balance_of_an_address(request),
            SUPPLY..=NETWORK => self.figures_page(page, request),
            PROOF => self.proof_of_a_transaction(request),
            _ => self.pool_page(page, request),
        }
    }

    /// `/proof?height=H&tx=ID`: that a transaction is in the block at a
    /// height, for one who does not hold the block. The answer holds the
    /// block's header, whose hash is the block's identifier; the
    /// transaction; and the hashes that lead from the transaction's
    /// digest to the digest of all the block's transactions in the header
    /// (`cvn_core::transactions_root::holds` checks them). Whoever asks
    /// still has to know by other means that the block is in the chain:
    /// this page shows what is in a block and nothing about the block.
    ///
    /// A node finds no transaction by its name alone, so the height is
    /// asked for. Only a block of a height from which its network makes
    /// the header's digest from a root has such a proof. The Go program
    /// has no such page.
    fn proof_of_a_transaction(&self, request: &Request) -> Response {
        let mut response = self.json(200, "*");
        let refused = |mut response: Response, status: u16, words: &str| {
            response.status = status;
            response.body = object(&[("error", quoted(words))]);
            response
        };
        let height =
            whole_number(&request.address.query_value(b"height")).filter(|height| *height >= 0);
        let name = request.address.query_value(b"tx");
        let name = std::str::from_utf8(&name)
            .ok()
            .filter(|name| !name.is_empty() && name.len() <= PROOF_NAME_AT_MOST);
        let (Some(height), Some(name)) = (height, name) else {
            return refused(
                response,
                400,
                "give height, the block's height as a whole number from nought up, and tx, the transaction's name",
            );
        };
        // A block is read and every transaction in it hashed, so the page
        // has the places of the pages of blocks: only so many at once,
        // and few for one address.
        let host = split_host_port(&request.remote).map_or("", |(host, _)| host);
        let place = match self.block_pages.take(host) {
            Ok(place) => place,
            Err(NoPlace::TooManyForItsAddress) => {
                return refused(
                    response,
                    429,
                    "too many pages of blocks are being sent to this address; try again in a moment",
                );
            }
            Err(NoPlace::AllTaken) => {
                return refused(
                    response,
                    503,
                    "the node is busy sending blocks to others; try again in a moment",
                );
            }
        };
        response.until_sent = Some(UntilSent(Arc::new(place)));
        let _still = self.keeper.read_still();
        let network = self.keeper.network();
        let newest = self.keeper.tip().height;
        let Some(block) = self
            .keeper
            .block_at(height)
            .filter(|block| !block.hash.is_empty() && block.height == height)
        else {
            return refused(response, 404, "this node has no block at that height");
        };
        if !is_tx_fork_height(height) || !network.transactions_have_a_root_at(height) {
            return refused(
                response,
                404,
                "blocks at that height have no root of their transactions on this network, so there is no proof to give",
            );
        }
        let found = block
            .transactions
            .iter()
            .position(|transaction| transaction.id == name)
            .and_then(|at| Some((at, transaction_path(network, &block, at)?)));
        let Some((at, path)) = found else {
            return refused(
                response,
                404,
                "the block at that height holds no transaction of that name",
            );
        };
        let transaction = &block.transactions[at];
        let digest = transactions_digest(network, height, &block.transactions);
        let header = String::from_utf8(object(&[
            ("version", block.version.to_string()),
            ("height", block.height.to_string()),
            ("timestamp", block.timestamp.to_string()),
            ("prev_hash", quoted(&block.prev_hash)),
            ("transactions_digest", quoted(&digest)),
            ("difficulty", block.difficulty.to_string()),
            ("guard_matrix", quoted(&block.guard_matrix)),
            ("nonce", block.nonce.to_string()),
            ("uncle_hash", quoted(&block.uncle_hash)),
            ("uncle_miner", quoted(&block.uncle_miner)),
        ]))
        .unwrap_or_default();
        let hashes: Vec<String> = path.iter().map(|hash| quoted(hash)).collect();
        response.body = object(&[
            ("height", height.to_string()),
            ("block_hash", quoted(&block.hash)),
            ("tip_height", newest.to_string()),
            ("header", header.trim_end().to_string()),
            ("tx_id", quoted(&transaction.id)),
            (
                "content_digest",
                quoted(&content_digest(network, transaction)),
            ),
            ("place", at.to_string()),
            ("count", block.transactions.len().to_string()),
            ("path", format!("[{}]", hashes.join(","))),
            ("transaction", transaction_to_json(transaction)),
        ]);
        response
    }

    /// `/supply`, its three plain forms, and `/network`
    /// (`endpoint_spec.md` of 2 December 2026, part A; number 7 of "After
    /// the change-over" in `PORTING.md`). The Go program has none of them.
    ///
    /// `/supply/max` is the same at every block, and asks nothing of the
    /// chain or of the figures kept. For the others an address from
    /// outside has an allowance, as it has of coin lists; a program on
    /// this machine has none (the third round of outside review, part
    /// R13, N-02).
    fn figures_page(&self, page: usize, request: &Request) -> Response {
        let mut response = self.json(200, "*");
        if page == SUPPLY_AT_MOST {
            let at_most = self.keeper.network().economics.total_supply_units();
            response.body = plain_amount(at_most);
            return response;
        }
        let host = split_host_port(&request.remote).map_or("", |(host, _)| host);
        if !parse_ip(host).is_some_and(is_loopback)
            && !self
                .figure_pages
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .allow(&address_key(host), self.keeper.clock.instant())
        {
            response.status = 429;
            response.body = object(&[(
                "error",
                quoted(
                    "too many requests for the network's figures from this address; try again in a few seconds",
                ),
            )]);
            return response;
        }
        let figures = self.figures_now();
        response.body = match page {
            SUPPLY => &figures.supply,
            SUPPLY_CIRCULATING => &figures.circulating,
            SUPPLY_ISSUED => &figures.issued,
            _ => &figures.network,
        }
        .clone();
        response
    }

    /// The figures as of the newest block, worked out if that block is
    /// another than the last time.
    ///
    /// What was kept is looked at first, by the newest block's identifier
    /// as the small record of work names it, so that a request answered
    /// from it reads no block and waits for no write. Every request used
    /// to read and decode the whole newest block, under the figures' lock
    /// and the chain's hold together, before it looked (the third round of
    /// outside review, part R13, N-02). One request works the figures out
    /// at a time; the others wait for it without holding the chain, and
    /// then find them kept.
    fn figures_now(&self) -> Arc<Figures> {
        if let Some(kept) = self.figures_kept() {
            return kept;
        }
        let _one_at_a_time = self
            .figures_worked_out
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(kept) = self.figures_kept() {
            return kept;
        }
        let (of, figures) = self.work_figures_out();
        *self.figures.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((of, Arc::clone(&figures)));
        figures
    }

    /// The figures kept, if they are of the newest block.
    fn figures_kept(&self) -> Option<Arc<Figures>> {
        let (_, newest) = self.keeper.tip_id();
        let kept = self.figures.lock().unwrap_or_else(PoisonError::into_inner);
        kept.as_ref()
            .filter(|(of, _)| !of.is_empty() && *of == newest)
            .map(|(_, figures)| Arc::clone(figures))
    }

    /// Works the figures out, and gives them with the identifier of the
    /// block they are of.
    ///
    /// The newest block, the vault and what sweeps set aside are read
    /// under the chain's hold, so that they are of one chain. The blocks
    /// below the newest, for the network's speed, are read after it is let
    /// go, so that blocks may be written meanwhile, and are taken only if
    /// each is the parent of the one above it, up to the newest block read:
    /// they are then that block's own. Where one is not (the chain was
    /// replaced meanwhile, or a block could not be read), all of it is read
    /// again under one hold, as it used to be.
    fn work_figures_out(&self) -> (String, Arc<Figures>) {
        let held = || {
            (
                self.keeper.tip(),
                self.keeper.with_chain(|chain| chain.vault_units()),
                self.keeper.balances.set_aside_if_known(),
            )
        };
        let (newest, vault, set_aside) = {
            let _still = self.keeper.read_still();
            held()
        };
        if let Some(newest_first) = self.speed_blocks_linked(&newest) {
            return self.figures_of(newest, vault, set_aside, &newest_first);
        }
        let _still = self.keeper.read_still();
        let (newest, vault, set_aside) = held();
        let newest_first = self.speed_blocks_by_height(&newest);
        self.figures_of(newest, vault, set_aside, &newest_first)
    }

    /// The heights of the newest blocks counted for the network's speed:
    /// at most [`SPEED_BLOCKS`] of them, and never the first block of all,
    /// which was not mined against a difficulty and is dated before mining
    /// began. Newest first, below the newest block.
    fn speed_heights_below(newest: &Block) -> impl Iterator<Item = i64> {
        let lowest = newest.height.saturating_sub(SPEED_BLOCKS - 1).max(1);
        (lowest..newest.height).rev()
    }

    /// The difficulty and the date of the newest blocks, newest first, the
    /// newest given among them: nothing if one below it is not the parent
    /// of the one above it.
    fn speed_blocks_linked(&self, newest: &Block) -> Option<Vec<(i64, i64)>> {
        if newest.height < 1 {
            return Some(Vec::new());
        }
        let mut newest_first = vec![(newest.difficulty, newest.timestamp)];
        let mut parent = newest.prev_hash.clone();
        for height in Self::speed_heights_below(newest) {
            let block = self
                .keeper
                .block_at(height)
                .filter(|block| block.hash == parent)?;
            newest_first.push((block.difficulty, block.timestamp));
            parent = block.prev_hash;
        }
        Some(newest_first)
    }

    /// The same, read by height alone, passing over any block that cannot
    /// be read. Whoever calls it holds the chain still.
    fn speed_blocks_by_height(&self, newest: &Block) -> Vec<(i64, i64)> {
        if newest.height < 1 {
            return Vec::new();
        }
        let below = Self::speed_heights_below(newest)
            .filter_map(|height| self.keeper.block_at(height))
            .map(|block| (block.difficulty, block.timestamp));
        std::iter::once((newest.difficulty, newest.timestamp))
            .chain(below)
            .collect()
    }

    /// The figures, from what was read of one chain.
    fn figures_of(
        &self,
        newest: Block,
        vault: i64,
        set_aside: Option<i64>,
        newest_first: &[(i64, i64)],
    ) -> (String, Arc<Figures>) {
        let network = self.keeper.network();
        let issued = issued_by_schedule(network, newest.height);
        // Nikola's decision of 2 December 2026: circulating is what was
        // issued less the vault, which has no owner and no key. What
        // sweeps set aside is still its owners'.
        let circulating = issued.wrapping_sub(vault);
        let at_most = network.economics.total_supply_units();
        let amount = |units: i64| quoted(&format_units(units));
        let supply = object(&[
            ("height", newest.height.to_string()),
            ("time", newest.timestamp.to_string()),
            ("issued_units", issued.to_string()),
            ("issued", amount(issued)),
            ("vault_units", vault.to_string()),
            ("vault", amount(vault)),
            // Nothing known where the balances could not be counted
            // (the third round of outside review, part R13, N-24).
            (
                "set_aside_units",
                set_aside.map_or_else(|| "null".to_string(), |units| units.to_string()),
            ),
            (
                "set_aside",
                set_aside.map_or_else(|| "null".to_string(), amount),
            ),
            ("circulating_units", circulating.to_string()),
            ("circulating", amount(circulating)),
            ("max_units", at_most.to_string()),
            ("max", amount(at_most)),
        ]);

        let between = newest_first.len().saturating_sub(1);
        let seconds = match (newest_first.first(), newest_first.last()) {
            (Some(first), Some(last)) => first.1.saturating_sub(last.1).max(0),
            _ => 0,
        };
        let average = if between > 0 {
            seconds as f64 / between as f64
        } else {
            0.0
        };
        // What the next block pays: new coins, and what the vault adds,
        // each by itself.
        let next = newest.height.saturating_add(1);
        let paid = network.account_for_block(next, 0, vault);
        let halving = next_halving_height(network, newest.height);
        let block_seconds = network.economics.block_seconds;
        let a_day = if block_seconds > 0 {
            86_400 / block_seconds
        } else {
            0
        };
        let network_figures = object(&[
            ("network", quoted(&network.name)),
            ("algorithm", quoted(ALGORITHM)),
            ("height", newest.height.to_string()),
            ("block_hash", quoted(&newest.hash)),
            ("time", newest.timestamp.to_string()),
            ("difficulty", newest.difficulty.to_string()),
            ("hashrate", network_speed(newest_first).to_string()),
            ("hashrate_blocks", newest_first.len().to_string()),
            ("target_block_seconds", block_seconds.to_string()),
            ("average_block_seconds", format!("{average:.1}")),
            ("reward_units", paid.reward_units.to_string()),
            ("reward", amount(paid.reward_units)),
            ("vault_payout_units", paid.vault_payout_units.to_string()),
            ("next_halving_height", halving.to_string()),
            ("blocks_per_day", a_day.to_string()),
        ]);
        let figures = Arc::new(Figures {
            supply,
            circulating: plain_amount(circulating),
            issued: plain_amount(issued),
            network: network_figures,
        });
        (newest.hash, figures)
    }

    /// The pool's pages: its figures for a program, its page for a
    /// person, and the emblem on that page (Go: `addPoolPages`). A node
    /// that is not a pool says so, and one whose pool has not started yet
    /// says that.
    fn pool_page(&self, page: usize, request: &Request) -> Response {
        let Some(pool) = self.pool.get() else {
            let starting = self.pool_to_come.load(Ordering::SeqCst);
            return match page {
                POOL_FIGURES | POOL_FOR_TRACKERS if starting => {
                    let mut response = self.json(503, "*");
                    response.body =
                        object(&[("error", quoted(&format!("this {POOL_IS_STARTING}")))]);
                    response
                }
                POOL_FOR_A_PERSON if starting => {
                    let mut response = Response::new(200);
                    error(&mut response, 503, &format!("This {POOL_IS_STARTING}."));
                    response
                }
                POOL_FIGURES | POOL_FOR_TRACKERS => {
                    let mut response = self.json(404, "*");
                    response.body = object(&[("error", quoted("this node is not a pool"))]);
                    response
                }
                POOL_FOR_A_PERSON => {
                    let mut response = Response::new(200);
                    error(&mut response, 404, "This node is not a pool.");
                    response
                }
                // The emblem is a pool's page only: without a pool the
                // path is like any other that leads to no page.
                _ => self.first_page(request),
            };
        };
        // A pool's pages only read (number 74 in `PARITY.md`).
        if !only_reads(request) {
            let response = if matches!(page, POOL_FIGURES | POOL_FOR_TRACKERS) {
                self.json(200, "*")
            } else {
                Response::new(200)
            };
            return asked_the_wrong_way(response, READ_ONLY);
        }
        match page {
            POOL_FOR_TRACKERS => {
                let mut response = self.json(200, "*");
                response.body = pool.stats_json(&request.host);
                response
            }
            POOL_FIGURES => {
                let mut response = self.json(200, "*");
                // `?address=CVN_...` answers for one address, whether or
                // not it is among those the page has room to list.
                let address = request.address.query_value(b"address");
                if address.is_empty() {
                    response.body = pool.json();
                    return response;
                }
                match std::str::from_utf8(&address) {
                    Ok(address) if looks_like_address(address) => {
                        response.body = pool.address_json(address);
                    }
                    _ => {
                        response.status = 400;
                        response.body =
                            object(&[("error", quoted("that is not a CVN wallet address"))]);
                    }
                }
                response
            }
            POOL_FOR_A_PERSON => {
                let mut response = Response::new(200);
                response.set("Content-Type", "text/html; charset=utf-8");
                // The page carries no script and loads nothing from
                // anywhere else: its emblem is this node's own.
                response.set(
                    "Content-Security-Policy",
                    "default-src 'none'; img-src 'self'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
                );
                response.set("X-Content-Type-Options", "nosniff");
                response.body = pool.html(&request.host);
                response
            }
            _ => {
                let mut response = Response::new(200);
                response.set("Content-Type", "image/png");
                response.set("Cache-Control", "public, max-age=86400");
                response.set("X-Content-Type-Options", "nosniff");
                response.body = LOGO.to_vec();
                response
            }
        }
    }

    /// Answers a request of the second set (Go: `statusAPI`).
    pub fn status(&self, request: &Request) -> Response {
        match find(STATUS_PAGES, request) {
            Found::SentOn(response) => response,
            Found::Page(_) if !only_reads(request) => {
                asked_the_wrong_way(self.json(200, ""), READ_ONLY)
            }
            Found::Page(_) => self.small_page(request),
            Found::Other | Found::Nowhere => {
                let mut response = Response::new(200);
                error(&mut response, 404, "404 page not found");
                response
            }
        }
    }

    /// An answer in JSON that any page may read, or only the page's own
    /// site where `origin` is empty.
    fn json(&self, status: u16, origin: &str) -> Response {
        let mut response = Response::new(status);
        response.set("Access-Control-Allow-Origin", origin);
        response.set("Content-Type", "application/json");
        response
    }

    /// The first page, the page of addresses, the page of seeds, and
    /// whatever is not there.
    fn first_page(&self, request: &Request) -> Response {
        let mut response = Response::new(200);
        response.set("Access-Control-Allow-Origin", "*");
        response.set("Access-Control-Allow-Headers", "Content-Type");
        response.set("Access-Control-Allow-Methods", "GET, POST, OPTIONS");
        if request.method == "OPTIONS" {
            return response;
        }
        let path = request.address.path.as_slice();
        if matches!(path, b"/addresses" | b"/peers" | b"/" | b"/index.html") && !only_reads(request)
        {
            return asked_the_wrong_way(response, READ_OR_ASK_WHAT);
        }
        match path {
            b"/addresses" => {
                response.set("Content-Type", "application/json");
                // A full recount reads every coin. Anyone can ask for this
                // page, as often as they like, so it is recounted at most
                // every few seconds; the running totals are kept up to
                // date between recounts as blocks arrive. They are read
                // while nothing changes the chain, so that they are the
                // balances of one chain.
                let _still = self.keeper.read_still();
                self.keeper.with_chain(|chain| {
                    self.keeper
                        .balances
                        .recount_if_stale(self.keeper.clock.unix(), chain)
                });
                let mut out = String::from("{");
                for (place, (address, units)) in
                    self.keeper.balances.holding_something().iter().enumerate()
                {
                    if place > 0 {
                        out.push(',');
                    }
                    out.push_str(&quoted(address));
                    out.push(':');
                    out.push_str(&number(cvn(*units)));
                }
                out.push_str("}\n");
                response.body = out.into_bytes();
            }
            b"/peers" => {
                // The network's seeds, and nothing else. Seeds are public
                // already. No part of the program reads this page.
                response.set("Content-Type", "application/json");
                let seeds: Vec<String> = self.seed_addresses.iter().map(|s| quoted(s)).collect();
                response.body = format!("[{}]\n", seeds.join(",")).into_bytes();
            }
            b"/" | b"/index.html" => {
                response.set("Content-Type", "text/html; charset=utf-8");
                response.body = (self.explorer)().unwrap_or_else(|| {
                    format!(
                        "<h2>Covenant Standard node</h2><p>Height: #{}. (The explorer page, explorer.html, is not beside the program.)</p>",
                        self.keeper.tip_while_still().height
                    )
                    .into_bytes()
                });
            }
            _ => error(&mut response, 404, "404 page not found"),
        }
        response
    }

    fn blocks_in_a_batch(&self, request: &Request) -> Response {
        let mut response = self.json(200, "*");
        let Some(start) =
            whole_number(&request.address.query_value(b"start")).filter(|start| *start >= 0)
        else {
            response.status = 400;
            return response;
        };
        // The page is held until its caller has taken it, so only so many
        // are held at once, and few for one address. Not in the Go
        // program, which holds none: a caller is told here to come back,
        // in the words and the form of the page of coins. A node that is
        // catching up takes any answer but the page as no answer, and
        // asks again or asks another.
        let host = split_host_port(&request.remote).map_or("", |(host, _)| host);
        let place = match self.block_pages.take(host) {
            Ok(place) => place,
            Err(why) => {
                let (status, words) = match why {
                    NoPlace::TooManyForItsAddress => (
                        429,
                        "too many pages of blocks are being sent to this address; try again in a moment",
                    ),
                    NoPlace::AllTaken => (
                        503,
                        "the node is busy sending blocks to others; try again in a moment",
                    ),
                };
                response.status = status;
                response.body = object(&[("error", quoted(words))]);
                return response;
            }
        };
        response.until_sent = Some(UntilSent(Arc::new(place)));
        // The newest block and every block of the page are read while
        // nothing adds or removes one, so that the page is of one chain.
        // The Go program lets go between the two, and so did this one
        // (the second outside review, part 5, F-06).
        let _still = self.keeper.read_still();
        let tip = self.keeper.tip().height;
        let network = self.keeper.network();
        let blocks = blocks_for_batch(
            start,
            tip,
            SYNC_BATCH_MAX_BYTES,
            |height| self.keeper.block_at(height),
            |block| block_size_bytes(network, block),
        );
        response.body = format!("{}\n", blocks_to_json(&blocks)).into_bytes();
        response
    }

    /// Height, identifier and total work of the newest block, without its
    /// transactions: what a node comparing chains needs, at a fraction of
    /// the size of the newest block in full.
    fn newest_in_short(&self) -> Response {
        let mut response = self.json(200, "*");
        // The block and the work are two readings of the file. Nothing
        // changes the chain between them: without that a block taken off
        // in between gave a work of "0", and a rival block the work of
        // the other chain (the second outside review, part 5, F-06; the
        // Go program reads them the same way and does not wait).
        let _still = self.keeper.read_still();
        let latest = self.keeper.tip();
        response.body = object(&[
            ("block_hash", quoted(&latest.hash)),
            ("current_height", latest.height.to_string()),
            ("timestamp", latest.timestamp.to_string()),
            (
                "total_work",
                quoted(&Chain::work_through(&*self.keeper, latest.height)),
            ),
        ]);
        response
    }

    /// The identifier of the block at one height: a small answer for a
    /// node working out where its chain parts from this one.
    fn identifier_of_a_block(&self, request: &Request) -> Response {
        let mut response = self.json(200, "*");
        let Some(height) =
            whole_number(&request.address.query_value(b"height")).filter(|height| *height >= 0)
        else {
            response.status = 400;
            return response;
        };
        match self.keeper.block_at(height) {
            Some(block) if !block.hash.is_empty() && block.height == height => {
                response.body = object(&[
                    ("hash", quoted(&block.hash)),
                    ("height", height.to_string()),
                ]);
            }
            _ => response.status = 404,
        }
        response
    }

    fn newest_in_full(&self) -> Response {
        let mut response = self.json(200, "*");
        // Four readings, of one chain: see `newest_in_short`.
        let _still = self.keeper.read_still();
        let latest = self.keeper.tip();
        let (races, raced_over, since) = self.races.count(latest.height);
        response.body = object(&[
            ("block_hash", quoted(&latest.hash)),
            ("current_height", latest.height.to_string()),
            // Units that sweeps have set aside on coins for their owners:
            // part of the addresses' balances, not of the vault.
            ("held_units", self.keeper.balances.set_aside().to_string()),
            // Heights at which this node saw two blocks compete, out of
            // how many blocks, since it started.
            ("races", races.to_string()),
            ("races_blocks", raced_over.to_string()),
            ("races_since", since.to_string()),
            ("timestamp", latest.timestamp.to_string()),
            // Total mining work in this node's chain; other nodes compare
            // chains by it.
            (
                "total_work",
                quoted(&Chain::work_through(&*self.keeper, latest.height)),
            ),
            ("transactions", transactions_to_json(&latest.transactions)),
            // Units held by the vault (always nought on a network without
            // one).
            (
                "vault_units",
                self.keeper
                    .with_chain(|chain| chain.vault_units())
                    .to_string(),
            ),
        ]);
        response
    }

    /// A node only ever passes on transfers that arrive already signed by
    /// the owner of the coins. It never builds or signs one for a caller.
    fn transfer_handed_in(&self, request: &Request, body: &mut dyn Body) -> Response {
        let mut response = self.json(200, "*");
        response.set("Access-Control-Allow-Headers", "Content-Type");
        if request.method == "OPTIONS" {
            return response;
        }
        if request.method != "POST" {
            response.status = 405;
            return response;
        }
        let said = |response: &mut Response, status: u16, words: &str| {
            response.status = status;
            response.body = object(&[("error", quoted(words))]);
        };
        // Nothing is taken from an address that is shut out, by this door
        // either. A program on this machine is never turned away here.
        if let Some((host, _)) = split_host_port(&request.remote)
            && parse_ip(host).is_some_and(|ip| !is_loopback(ip))
            && self.keeper.others.refuses(host)
        {
            said(
                &mut response,
                403,
                "this node takes nothing from this address for a few minutes",
            );
            return response;
        }
        // Reading a transfer and checking its signatures is work, so an
        // address from outside has an allowance of them, whether they
        // are taken or not. Not in the Go program, where anyone may hand
        // in without end (the second outside review, part 5, F-04). A
        // program on this machine has no limit: the wallet beside the
        // node hands in here. So has every caller of a node that stands
        // behind another program on its own machine, which this node
        // cannot tell apart.
        let host = split_host_port(&request.remote).map_or("", |(host, _)| host);
        if !parse_ip(host).is_some_and(is_loopback)
            && !self
                .transfers_in
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .allow(&address_key(host), self.keeper.clock.instant())
        {
            said(
                &mut response,
                429,
                "too many transfers handed in from this address; try again in a few seconds",
            );
            return response;
        }
        let transfer = body
            .read_all(BODY_READ_OFF_AT_MOST)
            .and_then(|bytes| decode_transfer_from_peer(&bytes).ok());
        let Some(transfer) = transfer else {
            said(&mut response, 400, "transaction is not valid JSON");
            return response;
        };
        if let Err(refused) = self.keeper.admit_transfer(transfer.clone()) {
            said(&mut response, 400, &refused.to_string());
            return response;
        }
        let others = Arc::clone(&self.keeper.others);
        let (id, passed_on) = (transfer.id.clone(), transfer);
        self.keeper
            .in_background(move || others.transfer_taken(&passed_on));
        response.status = 201;
        response.body = object(&[("status", quoted("accepted")), ("tx_id", quoted(&id))]);
        response
    }

    /// Unspent coins of one address, for wallets building a transfer.
    fn coins_of_an_address(&self, request: &Request) -> Response {
        let mut response = self.json(200, "*");
        // Finding one address's coins reads every coin there is. Anyone
        // can ask, so each caller has an allowance, and only a few lists
        // are made at once. A wallet asks once or twice for a transfer.
        let host = split_host_port(&request.remote).map_or("", |(host, _)| host);
        let allowed = self
            .coin_lists
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .allow(&address_key(host), self.keeper.clock.instant());
        // Go: the two refusals below are JSON sent with `http.Error`, which
        // puts its own label, plain text, in place of the page's. That is
        // mended here: they are labelled JSON, as the page's other answers
        // are, and are the same bytes (number 73 in `PARITY.md`).
        let refused = |mut response: Response, status: u16, words: &str| {
            response.status = status;
            response.body = object(&[("error", quoted(words))]);
            response
        };
        if !allowed {
            return refused(
                response,
                429,
                "too many requests for coins from this address; try again in a few seconds",
            );
        }
        let Some(place) = self.take_list_place() else {
            return refused(
                response,
                503,
                "the node is busy listing coins for others; try again in a moment",
            );
        };
        // The place is kept until the list has been sent, as the Go
        // program keeps it: a caller that is slow to take its list holds
        // one of the four.
        response.until_sent = Some(UntilSent(Arc::new(place)));
        // An address is compared byte for byte, so one that is not
        // written in letters is nobody's.
        let asked = request.address.query_value(b"address");
        let address = std::str::from_utf8(&asked).unwrap_or("").trim();
        let mut coins = Vec::new();
        // The transfers that wait, the coins and the newest block are
        // read while nothing changes the chain, and whoever changes it
        // has the waiting transfers right before letting go (the second
        // outside review, part 5, F-07).
        let _still = self.keeper.read_still();
        self.says_which_block(&mut response);
        if !address.is_empty() {
            let pending: HashSet<String> = self.keeper.waiting.pending_spends();
            let network = self.keeper.network();
            self.keeper.with_chain(|chain| {
                let _ = chain.visit_readable_coins(&mut |key, coin| {
                    coins.extend(network.spendable_coin(key, coin, address, &pending));
                });
            });
            sort_spendable(&mut coins);
        }
        response.body = format!("{}\n", spendable_coins_to_json(&coins)).into_bytes();
        response
    }

    /// The balance of one address.
    fn balance_of_an_address(&self, request: &Request) -> Response {
        let mut response = self.json(200, "");
        let address = request.address.query_value(b"address");
        if address.is_empty() {
            response.status = 400;
            return response;
        }
        // Go: the address is looked up as it is written, to the byte, while
        // the balances are counted with the spaces round an address taken
        // off, and so is the list of an address's coins. That is mended
        // here: the spaces are taken off before it is looked up, so the
        // three agree (number 71 in `PARITY.md`). The answer still names
        // the address as it was asked.
        // Whoever changes the chain counts the balances before letting
        // go, so a balance read while nothing changes it is the balance
        // at the block the answer names. Before, this page could tell the
        // balance of the block before (the second outside review, part 5,
        // F-07).
        let _still = self.keeper.read_still();
        self.says_which_block(&mut response);
        let balance = std::str::from_utf8(&address)
            .ok()
            .and_then(|address| self.keeper.balances.of(address.trim()));
        let units = balance.unwrap_or(0);
        response.body = object(&[
            ("account_status", quoted("VALIDATED_ON_CHAIN")),
            ("address", quoted(&text_of_any_bytes(&address))),
            // The balance is in CVN, for display; the units are the exact
            // figure.
            ("balance", number(cvn(units))),
            ("balance_units", units.to_string()),
            ("exists", balance.is_some().to_string()),
        ]);
        response
    }

    fn small_page(&self, request: &Request) -> Response {
        let mut response = self.json(200, "");
        let tip = self.keeper.tip_while_still();
        let (races, raced_over, since) = self.races.count(tip.height);
        // The address this node mines to is told to programs on this
        // machine only: the wallet beside it shows that address's balance
        // by default. On a machine with an internet address of its own,
        // telling anyone would tie the address coins are paid to to the
        // machine that mines them, which is what a private node keeps to
        // itself.
        let from_this_machine = split_host_port(&request.remote)
            .is_some_and(|(host, _)| is_this_machine(host))
            && asked_as_this_machine(&request.host);
        let miner_address = if from_this_machine {
            self.miner_address
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .trim()
                .to_string()
        } else {
            String::new()
        };
        response.body = object(&[
            ("height", tip.height.to_string()),
            ("miner_address", quoted(&miner_address)),
            ("races", races.to_string()),
            ("races_blocks", raced_over.to_string()),
            ("races_since", since.to_string()),
            ("status", quoted("ONLINE")),
            ("tip_hash", quoted(&tip.hash)),
        ]);
        response
    }
}

/// Whether an address is this machine's own loopback address (Go:
/// `isThisMachine`).
pub fn is_this_machine(host: &str) -> bool {
    parse_ip(host).is_some_and(is_loopback)
}

/// Whether a request named this machine itself as where it was going:
/// "localhost" or a loopback address (Go: `askedAsThisMachine`). A web
/// page open in a browser on this machine can point its own name at this
/// machine and so send a request that arrives from here; such a request
/// still carries the page's name, and is not one of this machine's own
/// programs asking.
pub fn asked_as_this_machine(host_header: &str) -> bool {
    let host = split_host_port(host_header).map_or(host_header, |(name, _)| name);
    let host = host.trim_matches(|c| c == '[' || c == ']');
    is_localhost(host) || is_this_machine(host)
}

/// Whether a host is "localhost", as the Go program compares the two
/// (`strings.EqualFold`): in letters large or small, and with the long s
/// of old print taken for an s, which is how Unicode folds it.
fn is_localhost(host: &str) -> bool {
    let long_s = char::from_u32(0x17f);
    let mut letters = host.chars();
    "localhost".chars().all(|want| {
        letters.next().is_some_and(|letter| {
            letter.eq_ignore_ascii_case(&want) || (want == 's' && Some(letter) == long_s)
        })
    }) && letters.next().is_none()
}

/// The first set of pages, for a web server.
pub struct SyncPages(pub Arc<Pages>);

impl Site for SyncPages {
    fn answer(&self, request: &Request, body: &mut dyn Body) -> Response {
        self.0.answer(request, body)
    }
}

/// The second set of pages, for a web server.
pub struct StatusPages(pub Arc<Pages>);

impl Site for StatusPages {
    fn answer(&self, request: &Request, _body: &mut dyn Body) -> Response {
        self.0.status(request)
    }
}
