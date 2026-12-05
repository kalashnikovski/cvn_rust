//! Questions down an open connection.
//!
//! A node catches up, and changes to a better branch, by downloading blocks
//! from another node. A private miner opens no port, and neither does any
//! miner behind a router that lets nothing in, so it cannot be called. But
//! it has a connection open to a seed, which it opened itself. So the three
//! questions a node asks over the download port can be put down that
//! connection:
//!
//! ```text
//! CHAIN_ASK:<number>:tip              how high is your chain, and how much work?
//! CHAIN_ASK:<number>:hash:<height>    which block do you hold at this height?
//! CHAIN_ASK:<number>:blocks:<height>  send me blocks from this height on
//! ```
//!
//! and each is answered with `CHAIN_ANSWER:<number>:` and the answer.
//!
//! A node answers these down a connection it opened itself, and down no
//! other, so nobody who merely connects can have it read its chain out. A
//! node that will answer says so when it opens the connection ("ask").
//!
//! None of this is a rule of the chain. It is the Go program's
//! `chain_ask.go`, and must stay word for word what that program says and
//! understands, since the two kinds of node ask each other.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use cvn_core::hash::is_lower_hex;
use cvn_core::json::{quoted, read_number_and_text};
use cvn_core::wire::{Block, decode_block_batch_from_peer};
use num_bigint::BigUint;

use crate::chain::Chain;
use crate::line::{Line, LineId};
use crate::room::address_key;
use crate::talk::{CHAIN_ANSWER, CHAIN_ASK};

/// Begins the name of a source that is asked down an open connection, in
/// place of the `http://` of one that is called.
pub const WIRE_SOURCE_PREFIX: &str = "wire://";
/// How many such sources are remembered at once.
pub const WIRE_SOURCES_KEPT: usize = 8;
/// How long a short answer is waited for.
pub const WIRE_ANSWER_WAIT: Duration = Duration::from_secs(4);
/// About how long an answer full of blocks may be, as it is sent; at least
/// one block is always sent.
pub const WIRE_BLOCKS_ANSWER_BYTES: usize = 512 * 1024;
/// The longest question that is read.
pub const WIRE_QUESTION_BYTES: usize = 64;
/// The answer of a node that is changing its own chain, or has its hands
/// full.
pub const WIRE_BUSY: &str = "busy";
/// What a waiting question is told when its answer came and found no room
/// here.
pub const WIRE_LOST: &str = "lost";
/// How many answers full of blocks a node builds and sends at one time,
/// over all its connections. One more is told "busy".
pub const WIRE_BLOCKS_AT_ONCE: usize = 2;
/// The least time between two answers full of blocks down one connection.
pub const WIRE_BLOCKS_EVERY: Duration = Duration::from_millis(250);
/// The most blocks in one answer, and the most taken from one.
pub const SYNC_BATCH_MAX_BLOCKS: usize = 512;
/// How long an answer full of blocks is waited for.
pub const SYNC_BATCH_TIMEOUT: Duration = Duration::from_secs(30);
/// The longest answer about a chain's height and work that is read.
pub const LONGEST_STATUS_ANSWER: usize = 4096;
/// The longest figure of work that is read.
pub const LONGEST_WORK_FIGURE: usize = 80;

/// The name of the source that is the node at a host, asked down an open
/// connection.
pub fn wire_source_name(host: &str) -> String {
    if host.contains(':') {
        format!("{WIRE_SOURCE_PREFIX}[{host}]")
    } else {
        format!("{WIRE_SOURCE_PREFIX}{host}")
    }
}

pub fn is_wire_source(source: &str) -> bool {
    source.starts_with(WIRE_SOURCE_PREFIX)
}

/// The address in such a source's name, as the limits on an address are
/// kept by.
pub fn wire_source_host(source: &str) -> &str {
    source
        .strip_prefix(WIRE_SOURCE_PREFIX)
        .unwrap_or(source)
        .trim_matches(['[', ']'])
}

/// A question as it is read off a connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    /// How high is your chain, and how much work?
    Tip,
    /// Which block do you hold at this height?
    Hash(i64),
    /// Send me blocks from this height on.
    Blocks(i64),
}

/// Reads a question: its number, as it was written, and what is asked.
/// Nothing for a question that is not answered at all.
pub fn read_question(body: &[u8]) -> Option<(&str, Question)> {
    if body.len() > WIRE_QUESTION_BYTES {
        return None;
    }
    let mut parts = body.splitn(3, |byte| *byte == b':');
    let number = parts.next()?;
    let what = parts.next()?;
    if number.is_empty() || number.len() > 20 || !number.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let number = std::str::from_utf8(number).ok()?;
    number.parse::<u64>().ok()?;
    let height = parts
        .next()
        .and_then(|text| std::str::from_utf8(text).ok())
        .and_then(|text| text.parse::<i64>().ok())
        .unwrap_or(-1);
    let question = match what {
        b"tip" => Question::Tip,
        b"hash" if height >= 0 => Question::Hash(height),
        b"blocks" if height >= 0 => Question::Blocks(height),
        _ => return None,
    };
    Some((number, question))
}

/// What a node says of its newest block: the answer to "tip", and what the
/// download port says to the same question.
pub fn tip_answer(chain: &dyn Chain) -> String {
    let (height, hash) = chain.tip();
    format!(
        "{{\"block_hash\":{},\"current_height\":{height},\"total_work\":{}}}",
        quoted(&hash),
        quoted(&chain.work_through(height))
    )
}

/// The blocks from `start` on, as a list, until the answer is about as long
/// as it may be.
pub fn blocks_for_wire(chain: &dyn Chain, start: i64, tip_height: i64) -> String {
    let mut list = String::from("[");
    let mut count = 0;
    let mut height = start;
    while height <= tip_height && count < SYNC_BATCH_MAX_BLOCKS {
        let Some(block) = chain.block_at(height).filter(|b| !b.hash.is_empty()) else {
            break;
        };
        let encoded = block.to_json();
        if count > 0 && list.len() + encoded.len() > WIRE_BLOCKS_ANSWER_BYTES {
            break;
        }
        if count > 0 {
            list.push(',');
        }
        list.push_str(&encoded);
        count += 1;
        let Some(next) = height.checked_add(1) else {
            break;
        };
        height = next;
    }
    list.push(']');
    list
}

/// One question that is waiting for its answer.
struct Waiting {
    line: LineId,
    answer: SyncSender<Vec<u8>>,
}

#[derive(Default)]
struct Tables {
    next: u64,
    waiting: BTreeMap<u64, Waiting>,
    /// Connections whose other end answers questions.
    answers: HashSet<LineId>,
    /// A source's name -> the connection it is asked down.
    sources: HashMap<String, Arc<Line>>,
    /// The names, oldest first.
    order: Vec<String>,
    /// When blocks were last sent down a connection.
    last_blocks: HashMap<LineId, Instant>,
    /// A source's name -> when a pass last chose it.
    tried: HashMap<String, Instant>,
    /// Sources that gave no answer since a pass last chose them.
    unanswered: HashSet<String>,
    /// How many answers full of blocks are being built and sent.
    blocks_in_hand: usize,
}

impl Tables {
    fn forget_name(&mut self, name: &str) {
        self.sources.remove(name);
        self.tried.remove(name);
        self.unanswered.remove(name);
        if let Some(at) = self.order.iter().position(|other| other == name) {
            self.order.remove(at);
        }
    }

    fn is_waited_on(&self, line: LineId) -> bool {
        self.waiting.values().any(|ask| ask.line == line)
    }
}

/// One of the places for answers full of blocks, given back when dropped.
pub struct BlocksPlace<'a>(&'a Asks);

impl Drop for BlocksPlace<'_> {
    fn drop(&mut self) {
        let mut tables = self.0.tables();
        tables.blocks_in_hand = tables.blocks_in_hand.saturating_sub(1);
    }
}

/// An answer to a question about the chain, as it is sent. While it is
/// held, an answer full of blocks holds one of the places for such answers.
pub struct ChainAnswer<'a> {
    pub message: String,
    _place: Option<BlocksPlace<'a>>,
}

/// A question that has been put, and the place its answer comes to.
pub struct Asked {
    pub number: u64,
    pub line: Arc<Line>,
    answer: Receiver<Vec<u8>>,
}

/// The table of one node.
#[derive(Default)]
pub struct Asks {
    tables: Mutex<Tables>,
}

impl Asks {
    pub fn new() -> Self {
        Asks::default()
    }

    fn tables(&self) -> MutexGuard<'_, Tables> {
        self.tables.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records that the other end of a connection said it answers questions
    /// about its chain.
    pub fn note_connection_answers_questions(&self, line: LineId) {
        self.tables().answers.insert(line);
    }

    /// Whether this node has put a question down a connection and is
    /// waiting for the answer.
    pub fn answer_awaited_on(&self, line: LineId) -> bool {
        self.tables().is_waited_on(line)
    }

    /// Told of every block that comes down a connection. If this node did
    /// not hold the block, and the other end answers questions, the other
    /// end becomes a source that may be asked: it holds something this node
    /// does not. The seeds are left out; they are asked first in any case,
    /// over their own port.
    ///
    /// `held` says whether the block is the block of this node's own chain
    /// at its height. `has_good_record` says whether an address has
    /// delivered a block to this node in the last day.
    pub fn note_block_sender(
        &self,
        line: &Arc<Line>,
        host: &str,
        is_seed: bool,
        held: impl FnOnce() -> bool,
        has_good_record: impl Fn(&str) -> bool,
    ) {
        if host.is_empty() || is_seed {
            return;
        }
        if !self.tables().answers.contains(&line.id()) || held() {
            return;
        }
        // The source is known by the name the limits on its address are
        // kept by, so that one set aside for claiming a chain it did not
        // deliver cannot come back as another by taking the next IPv6
        // address.
        let name = wire_source_name(&address_key(host));
        let has_record = has_good_record(host);
        let mut tables = self.tables();
        if !tables.answers.contains(&line.id()) {
            return; // the connection closed meanwhile
        }
        if tables.sources.contains_key(&name) {
            tables.forget_name(&name);
        }
        while tables.order.len() >= WIRE_SOURCES_KEPT {
            // Who makes way: the one kept longest among those without a
            // good record. One with a good record makes way only for
            // another that has one.
            let without = tables
                .order
                .iter()
                .find(|other| !has_good_record(wire_source_host(other)))
                .cloned();
            let makes_way = match without {
                Some(other) => other,
                None if has_record => tables.order[0].clone(),
                None => return,
            };
            tables.forget_name(&makes_way);
        }
        tables.sources.insert(name.clone(), line.clone());
        tables.order.push(name);
    }

    /// Drops a source that did not answer.
    pub fn forget_wire_source(&self, source: &str) {
        self.tables().forget_name(source);
    }

    /// Called when a connection closes. Whoever is waiting on it is told at
    /// once that no answer will come.
    pub fn forget_connection(&self, line: LineId) {
        let mut tables = self.tables();
        tables.answers.remove(&line);
        tables.last_blocks.remove(&line);
        let gone: Vec<String> = tables
            .sources
            .iter()
            .filter(|(_, other)| other.id() == line)
            .map(|(name, _)| name.clone())
            .collect();
        for name in gone {
            tables.forget_name(&name);
        }
        for ask in tables.waiting.values().filter(|ask| ask.line == line) {
            let _ = ask.answer.try_send(Vec::new());
        }
    }

    /// Tells whoever is waiting for an answer down a connection that it
    /// came and was not kept: a large message from a stranger is let go
    /// when too many are held at once.
    pub fn fail_asks_on(&self, line: LineId) {
        let tables = self.tables();
        for ask in tables.waiting.values().filter(|ask| ask.line == line) {
            let _ = ask.answer.try_send(WIRE_LOST.as_bytes().to_vec());
        }
    }

    /// The sources that may be asked down an open connection, in the order
    /// of whose turn it is: one no pass has chosen yet first, then the one
    /// a pass chose longest ago. Among those never chosen, the one heard
    /// from last comes first. Those with a good record come before those
    /// without, each kind in that order.
    ///
    /// They take turns because saying "my chain is better" costs nothing.
    pub fn wire_sources(&self, has_good_record: impl Fn(&str) -> bool) -> Vec<String> {
        let tables = self.tables();
        let mut names: Vec<String> = tables.order.iter().rev().cloned().collect();
        names.sort_by_key(|name| tables.tried.get(name).copied());
        names.sort_by_key(|name| !has_good_record(wire_source_host(name)));
        names
    }

    /// Records that a pass chose a source, which puts it at the back of the
    /// turns.
    pub fn note_wire_source_chosen(&self, source: &str, now: Instant) {
        if !is_wire_source(source) {
            return;
        }
        let mut tables = self.tables();
        if tables.sources.contains_key(source) {
            tables.tried.insert(source.to_string(), now);
        }
        tables.unanswered.remove(source);
    }

    /// Records that a source gave no answer to a question.
    pub fn note_wire_unanswered(&self, source: &str) {
        let mut tables = self.tables();
        if tables.unanswered.len() > 8 * WIRE_SOURCES_KEPT {
            tables.unanswered.clear();
        }
        tables.unanswered.insert(source.to_string());
    }

    /// Whether a source asked down a connection gave no answer to some
    /// question since a pass chose it: it was busy, the answer was lost on
    /// the way, or nothing came. None of these says that its chain is not
    /// what it claimed.
    pub fn wire_source_gave_no_answer(&self, source: &str) -> bool {
        is_wire_source(source) && self.tables().unanswered.contains(source)
    }

    /// Whether another question is waiting on a source's connection at this
    /// moment.
    pub fn wire_source_is_being_asked(&self, source: &str) -> bool {
        let tables = self.tables();
        tables
            .sources
            .get(source)
            .is_some_and(|line| tables.is_waited_on(line.id()))
    }

    /// Gives a question its number and a place for its answer. Nothing if
    /// the source is not known.
    pub fn begin_asking(&self, source: &str) -> Option<Asked> {
        let mut tables = self.tables();
        let line = tables.sources.get(source)?.clone();
        tables.next += 1;
        let number = tables.next;
        let (answer, comes_to) = sync_channel(1);
        tables.waiting.insert(
            number,
            Waiting {
                line: line.id(),
                answer,
            },
        );
        Some(Asked {
            number,
            line,
            answer: comes_to,
        })
    }

    /// Puts one question to a source and waits for the answer. Nothing if
    /// none came in time, or the connection closed.
    pub fn ask_down_connection(
        &self,
        source: &str,
        question: &str,
        wait: Duration,
    ) -> Option<Vec<u8>> {
        let asked = self.begin_asking(source)?;
        asked
            .line
            .send(&format!("{CHAIN_ASK}{}:{question}", asked.number));
        let answer = asked.answer.recv_timeout(wait).ok();
        self.tables().waiting.remove(&asked.number);
        answer.filter(|answer| !answer.is_empty())
    }

    /// Hands an answer that came down a connection to whoever asked. An
    /// answer nobody is waiting for, or one that came down another
    /// connection than the question went, is let go.
    pub fn deliver_chain_answer(&self, line: LineId, body: &[u8]) {
        let Some(cut) = body.iter().position(|byte| *byte == b':') else {
            return;
        };
        if cut == 0 || cut > 20 || !body[..cut].iter().all(u8::is_ascii_digit) {
            return;
        }
        let Some(number) = std::str::from_utf8(&body[..cut])
            .ok()
            .and_then(|text| text.parse::<u64>().ok())
        else {
            return;
        };
        let tables = self.tables();
        if let Some(ask) = tables.waiting.get(&number).filter(|ask| ask.line == line) {
            let _ = ask.answer.try_send(body[cut + 1..].to_vec());
        }
    }

    /// Answers one question that came down a connection this node opened.
    /// It says what the download port says to the same question, and no
    /// more. While this node is changing its own chain it says "busy" to
    /// which block it holds at a height and to a request for blocks. This
    /// reads the clock itself and may wait a quarter of a second before an
    /// answer full of blocks.
    pub fn answer_chain_question(&self, line: &Line, body: &[u8], chain: &dyn Chain) {
        if let Some(answer) = self.chain_answer(line.id(), body, chain) {
            // The place an answer full of blocks holds is given back only
            // when the answer has gone, or could not go.
            line.send(&answer.message);
        }
    }

    /// The answer to one question, as it is sent, or nothing for a question
    /// that is not answered at all. See [`Asks::answer_chain_question`].
    pub fn chain_answer(
        &self,
        line: LineId,
        body: &[u8],
        chain: &dyn Chain,
    ) -> Option<ChainAnswer<'_>> {
        let (number, question) = read_question(body)?;
        let plain = |text: &str| ChainAnswer {
            message: format!("{CHAIN_ANSWER}{number}:{text}"),
            _place: None,
        };
        Some(match question {
            Question::Tip => plain(&tip_answer(chain)),
            Question::Hash(height) => {
                let mut busy = false;
                let mut block = None;
                chain.held_still(&mut || {
                    busy = chain.is_changing();
                    if !busy {
                        block = chain.block_at(height);
                    }
                });
                match block.filter(|b| !b.hash.is_empty() && b.height == height) {
                    _ if busy => plain(WIRE_BUSY),
                    None => plain("none"),
                    Some(block) => plain(&block.hash),
                }
            }
            Question::Blocks(height) => {
                // One answer full of blocks at a time, and not one straight
                // after another, whoever asks.
                let last = self.tables().last_blocks.get(&line).copied();
                if let Some(last) = last {
                    let wait = WIRE_BLOCKS_EVERY.saturating_sub(last.elapsed());
                    if !wait.is_zero() {
                        std::thread::sleep(wait);
                    }
                }
                // And only so many at once over all connections.
                {
                    let mut tables = self.tables();
                    if tables.blocks_in_hand >= WIRE_BLOCKS_AT_ONCE {
                        return Some(plain(WIRE_BUSY));
                    }
                    tables.blocks_in_hand += 1;
                }
                let place = BlocksPlace(self);
                let mut answer = WIRE_BUSY.to_string();
                chain.held_still(&mut || {
                    if !chain.is_changing() {
                        answer = blocks_for_wire(chain, height, chain.tip().0);
                    }
                });
                self.tables().last_blocks.insert(line, Instant::now());
                ChainAnswer {
                    message: format!("{CHAIN_ANSWER}{number}:{answer}"),
                    _place: Some(place),
                }
            }
        })
    }

    /// How high a source's chain is and how much work it holds. A source
    /// that does not answer is asked no more until it sends another block,
    /// unless it is in the middle of answering another question. One that
    /// says it is busy, or whose answer came and found no room here, is
    /// noted as having given no answer and is kept.
    pub fn wire_chain_status(&self, source: &str) -> (i64, Option<BigUint>) {
        let answer = self
            .ask_down_connection(source, "tip", WIRE_ANSWER_WAIT)
            .filter(|answer| answer.len() <= LONGEST_STATUS_ANSWER);
        let Some(answer) = answer else {
            if !self.wire_source_is_being_asked(source) {
                self.forget_wire_source(source);
            }
            return (0, None);
        };
        // Go: `wireChainStatus` reads `busy` and `lost` as a record, finds
        // that neither is one, and forgets the source. Here they count as
        // no answer, as they do for the other two questions, and nothing
        // is forgotten: neither word says anything about the source's
        // chain. This is mended here, number 48 in `PARITY.md`.
        if answer == WIRE_BUSY.as_bytes() || answer == WIRE_LOST.as_bytes() {
            self.note_wire_unanswered(source);
            return (0, None);
        }
        let Ok((height, work)) = read_number_and_text(&answer, "current_height", "total_work")
        else {
            self.forget_wire_source(source);
            return (0, None);
        };
        (height, work_figure(&work))
    }

    /// Which block a source holds at a height. `"none"` is a real answer:
    /// it has no block there.
    pub fn wire_block_hash(&self, source: &str, height: i64) -> Option<String> {
        let answer = self
            .ask_down_connection(source, &format!("hash:{height}"), WIRE_ANSWER_WAIT)
            .filter(|answer| answer != WIRE_BUSY.as_bytes() && answer != WIRE_LOST.as_bytes());
        let Some(answer) = answer else {
            self.note_wire_unanswered(source);
            return None;
        };
        if answer == b"none" {
            return Some("none".to_string());
        }
        match String::from_utf8(answer) {
            Ok(hash) if is_lower_hex(&hash, 64) => Some(hash),
            _ => {
                self.note_wire_unanswered(source);
                None
            }
        }
    }

    /// The blocks a source holds from a height on, or nothing if it gave no
    /// answer or one that cannot be read. Only the first of the two is
    /// noted as "gave no answer".
    pub fn wire_block_batch(&self, source: &str, start: i64) -> Option<Vec<Block>> {
        let answer = self
            .ask_down_connection(source, &format!("blocks:{start}"), SYNC_BATCH_TIMEOUT)
            .filter(|answer| answer != WIRE_BUSY.as_bytes() && answer != WIRE_LOST.as_bytes());
        let Some(answer) = answer else {
            self.note_wire_unanswered(source);
            return None;
        };
        let mut batch = decode_block_batch_from_peer(&answer).ok()?;
        batch.truncate(SYNC_BATCH_MAX_BLOCKS);
        Some(batch)
    }

    // ----------------------------------------------------------------------
    // For tests and for the answer files
    // ----------------------------------------------------------------------

    /// Whether the other end of a connection said it answers questions.
    pub fn answers_questions(&self, line: LineId) -> bool {
        self.tables().answers.contains(&line)
    }

    /// The names of the sources, oldest first.
    pub fn sources_in_order(&self) -> Vec<String> {
        self.tables().order.clone()
    }

    /// How many questions are waiting for an answer.
    pub fn waiting(&self) -> usize {
        self.tables().waiting.len()
    }
}

/// A figure of work as it is read from another node: a whole number above
/// nought of at most eighty characters. A plus sign in front is taken, as
/// the Go program takes one.
pub fn work_figure(text: &str) -> Option<BigUint> {
    if text.is_empty() || text.len() > LONGEST_WORK_FIGURE {
        return None;
    }
    let digits = text.strip_prefix('+').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let work = BigUint::parse_bytes(digits.as_bytes(), 10)?;
    (work != BigUint::ZERO).then_some(work)
}
