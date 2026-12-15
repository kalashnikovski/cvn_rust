//! What a wallet asks of nodes.
//!
//! The nodes are asked in order, the node on this machine first and then
//! the public seeds, and the first that answers is believed. A wallet reads
//! no more of an answer than a node's answer can be.

use std::collections::BTreeMap;
use std::time::Duration;

use cvn_core::go_json::{self, Value};
use cvn_core::json;
use cvn_core::wallet::{SpendableCoin, read_spendable_coins};
use cvn_core::wire::{Transaction, list_items};

/// The most read of an ordinary answer (Go: `nodeAnswerLimitBytes`).
pub const NODE_ANSWER_LIMIT_BYTES: u64 = 4 << 20;
/// The most read of a list of one address's coins (Go:
/// `coinListLimitBytes`).
pub const COIN_LIST_LIMIT_BYTES: u64 = 32 << 20;
/// The most list items an answer may hold (Go: `answerListItemsAtMost`).
pub const ANSWER_LIST_ITEMS_AT_MOST: usize = 250_000;
/// The most read of what a node says when it refuses a transfer.
pub const REFUSAL_LIMIT_BYTES: u64 = 2048;

/// How long each kind of question is given.
pub const HEIGHT_AND_BALANCE_WITHIN: Duration = Duration::from_secs(4);
pub const COINS_WITHIN: Duration = Duration::from_secs(6);
pub const TRANSFER_WITHIN: Duration = Duration::from_secs(8);
pub const OWN_STATE_WITHIN: Duration = Duration::from_secs(2);

/// What came back from a node.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Answer {
    pub status: u16,
    /// As much of the body as was asked for, whatever the status.
    pub body: Vec<u8>,
    /// Whether the body was read without a fault.
    pub whole: bool,
}

/// The way to a node: what lies outside the program.
pub trait Web {
    /// Asks for a page, and reads at most `at_most` bytes of the answer.
    /// Nothing if the node could not be reached or did not answer in time.
    fn get(&self, url: &str, within: Duration, at_most: u64) -> Option<Answer>;

    /// Asks for a page where it is and nowhere it points to: an answer
    /// that sends the asker elsewhere is no answer. A way that never
    /// follows such an answer need not say more than [`Web::get`].
    fn get_where_asked(&self, url: &str, within: Duration, at_most: u64) -> Option<Answer> {
        self.get(url, within, at_most)
    }

    /// Hands a JSON text in, and reads at most `at_most` bytes of the
    /// answer. If the node could not be reached, why.
    fn post_json(
        &self,
        url: &str,
        body: &[u8],
        within: Duration,
        at_most: u64,
    ) -> Result<Answer, String>;

    /// [`Web::post_json`] with headers of the caller's, giving the answer
    /// and the headers it came with. Only the paying command of a pool asks
    /// so, of the pool's node on this machine, and only straight: never
    /// through a proxy. A way that cannot carry headers says so.
    fn post_json_with_headers(
        &self,
        url: &str,
        body: &[u8],
        headers: &[(&str, &str)],
        within: Duration,
        at_most: u64,
    ) -> Result<(Answer, Vec<(String, String)>), String> {
        let _ = (url, body, headers, within, at_most);
        Err("this way to a node carries no headers".to_string())
    }
}

/// Whether a list of one address's coins is one a chain could hold: the
/// coins together are no more than a sum of 64 bits holds, what is set
/// aside on a coin is neither below nought nor more than the coin, no
/// date is below nought, and every coin is one a transfer could name, and
/// is named once. A node that answers honestly never gives another.
///
/// What a wallet cannot tell is a figure that could be true and is not: a
/// date that is nearer than the coin's own, or a part set aside that is
/// not. A node that lies so can have a wallet say a renewal is due that is
/// not; the renewal costs the fee the owner chooses, which may be none.
pub fn a_chain_could_hold(coins: &[SpendableCoin]) -> bool {
    let mut together: i64 = 0;
    let mut named = std::collections::HashSet::with_capacity(coins.len());
    for coin in coins {
        let units = coin.amount.units();
        if units < 0 || coin.sweep_at < 0 || coin.held_units < 0 || coin.held_units > units {
            return false;
        }
        // A coin a transfer could not name, or one named twice: its
        // amount would be counted twice, and a transfer that spends it
        // twice is one no node takes (the third round of outside review,
        // part R10, F-06).
        //
        // A coin with no name at all is left as the Go wallet has it,
        // whose answers this one is held to: a `null` in the list is such
        // a coin, of no amount, and is counted as a coin.
        if coin.tx_id.len() > 200
            || coin.index < 0
            || (!coin.tx_id.is_empty() && !named.insert((coin.tx_id.as_str(), coin.index)))
        {
            return false;
        }
        match together.checked_add(units) {
            Some(sum) => together = sum,
            None => return false,
        }
    }
    true
}

/// Why nodes gave a wallet nothing to go on.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NodesError {
    #[error(
        "a node's list of this address's coins was longer than the wallet reads ({} MB, or {} coins), and no other node answered. Nothing was sent",
        COIN_LIST_LIMIT_BYTES >> 20,
        ANSWER_LIST_ITEMS_AT_MOST
    )]
    CoinListTooLong,
    #[error(
        "a node's list of this address's coins cannot be right (it holds more than there could be, or a coin with a figure no coin has), and no other node answered. Nothing was sent"
    )]
    CoinListImpossible,
    #[error("no updated node answered; start your node or check your connection")]
    NoNodeAnswered,
    #[error("could not reach the node: {0}")]
    NotReached(String),
    #[error("node refused the transfer: {0}")]
    Refused(String),
    #[error("node refused the transfer (status {0})")]
    RefusedWithStatus(u16),
}

/// An answer as it is taken once it has been held to its limits (Go:
/// `decodeAnswerWithin`).
enum Taken<T> {
    Read(T),
    TooLarge,
    NotRead,
}

/// Reads an answer of at most `limit` bytes. The answer must have been
/// asked for with one byte more than that, so that a longer one shows.
fn within<T>(answer: &Answer, limit: u64, read: impl FnOnce(&[u8]) -> Option<T>) -> Taken<T> {
    if !answer.whole {
        return Taken::NotRead;
    }
    if answer.body.len() as u64 > limit || list_items(&answer.body) > ANSWER_LIST_ITEMS_AT_MOST {
        return Taken::TooLarge;
    }
    read(&answer.body).map_or(Taken::NotRead, Taken::Read)
}

/// A text as Go's `url.QueryEscape` writes it into a web address.
pub fn query_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte))
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Whether every `%` in a text is followed by two hex digits.
fn escapes_are_whole(text: &[u8]) -> bool {
    let mut at = 0;
    while at < text.len() {
        if text[at] == b'%' {
            let whole = text.len() >= at + 3
                && text[at + 1].is_ascii_hexdigit()
                && text[at + 2].is_ascii_hexdigit();
            if !whole {
                return false;
            }
            at += 3;
        } else {
            at += 1;
        }
    }
    true
}

/// An address as the Go wallet puts it at the end of the question for its
/// coins: as it was typed, with nothing escaped. Nothing when Go's library
/// refuses to ask at all, or asks in a way every node refuses.
///
/// - A `#`: Go's library cuts the address there, and refuses the whole if
///   what follows holds a `%` that is no escape. Nothing else in what
///   follows is looked at, a control character included.
/// - A control character before any `#`: Go's library does not take the
///   web address.
/// - A space: Go sends it as it is, and a node refuses a first line with a
///   space too many.
/// - A character outside ASCII, a `"`, a `<` or a `>`: Go sends its bytes
///   as they are. Here they are sent as escapes, which a node reads as the
///   same bytes.
pub fn address_as_asked(address: &str) -> Option<String> {
    let address = address.trim();
    let (asked, cut_off) = match address.split_once('#') {
        Some((asked, cut_off)) => (asked, Some(cut_off)),
        None => (address, None),
    };
    if asked.bytes().any(|byte| byte <= 0x20 || byte == 0x7f)
        || cut_off.is_some_and(|cut_off| !escapes_are_whole(cut_off.as_bytes()))
    {
        return None;
    }
    let mut out = String::with_capacity(asked.len());
    for byte in asked.bytes() {
        match byte {
            b'"' | b'<' | b'>' | 0x80.. => out.push_str(&format!("%{byte:02X}")),
            _ => out.push(char::from(byte)),
        }
    }
    Some(out)
}

/// A decimal number as Go turns one into a whole number (`int64(value)`,
/// on the processors the Go program is built for most): the fraction is
/// dropped, and a number no whole number of 64 bits can hold gives the
/// lowest one.
pub fn whole_number_of(value: f64) -> i64 {
    if value.is_nan()
        || !(-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&value)
    {
        return i64::MIN;
    }
    value as i64
}

/// The nodes a wallet asks, in order: the node on this machine first, then
/// the public seeds (Go: `walletNodeGateways`).
pub struct Nodes<'a> {
    pub web: &'a dyn Web,
    pub gateways: Vec<String>,
}

impl Nodes<'_> {
    /// Asks each node in turn and gives the first answer that is a JSON
    /// object (Go: `walletGetJSON`).
    pub fn get_json(&self, path: &str) -> Option<BTreeMap<String, Value>> {
        self.gateways.iter().find_map(|gateway| {
            let answer = self.web.get(
                &format!("{gateway}{path}"),
                HEIGHT_AND_BALANCE_WITHIN,
                NODE_ANSWER_LIMIT_BYTES + 1,
            )?;
            if answer.status != 200 {
                return None;
            }
            match within(&answer, NODE_ANSWER_LIMIT_BYTES, |body| {
                go_json::read_map(body).ok()
            }) {
                Taken::Read(map) => Some(map),
                _ => None,
            }
        })
    }

    /// The height of the newest block, if a node could say (Go:
    /// `walletChainHeight`).
    pub fn chain_height(&self) -> Option<i64> {
        let answer = self.get_json("/block")?;
        Some(match answer.get("current_height") {
            Some(Value::Number(height)) => whole_number_of(*height),
            _ => 0,
        })
    }

    /// An address's balance as a node gives it, in CVN, if a node answered.
    pub fn balance(&self, address: &str) -> Option<f64> {
        let answer = self.get_json(&format!("/audit?address={}", query_escape(address)))?;
        Some(match answer.get("balance") {
            Some(Value::Number(balance)) => *balance,
            _ => 0.0,
        })
    }

    /// Asks a node for an address's unspent coins, and gives them with the
    /// node that answered (Go: `FetchSpendableCoinsOverHTTP`).
    pub fn spendable_coins(
        &self,
        address: &str,
    ) -> Result<(Vec<SpendableCoin>, String), NodesError> {
        let (mut too_long, mut impossible) = (false, false);
        if let Some(asked) = address_as_asked(address) {
            for gateway in &self.gateways {
                let Some(answer) = self.web.get(
                    &format!("{gateway}/utxos?address={asked}"),
                    COINS_WITHIN,
                    COIN_LIST_LIMIT_BYTES + 1,
                ) else {
                    continue;
                };
                // A node that has not updated yet does not offer this
                // lookup.
                if answer.status != 200 {
                    continue;
                }
                match within(&answer, COIN_LIST_LIMIT_BYTES, |body| {
                    read_spendable_coins(body).ok()
                }) {
                    // A list no chain could hold is some node's mistake or
                    // its lie, and the next node is asked.
                    Taken::Read(coins) if !a_chain_could_hold(&coins) => impossible = true,
                    Taken::Read(coins) => return Ok((coins, gateway.clone())),
                    Taken::TooLarge => too_long = true,
                    Taken::NotRead => {}
                }
            }
        }
        Err(if impossible {
            NodesError::CoinListImpossible
        } else if too_long {
            NodesError::CoinListTooLong
        } else {
            NodesError::NoNodeAnswered
        })
    }

    /// Hands a signed transfer to a node (Go: `SubmitTransferOverHTTP`).
    pub fn submit(&self, gateway: &str, transfer: &Transaction) -> Result<(), NodesError> {
        let answer = self
            .web
            .post_json(
                &format!("{gateway}/transaction"),
                transfer.to_json().as_bytes(),
                TRANSFER_WITHIN,
                REFUSAL_LIMIT_BYTES,
            )
            .map_err(NodesError::NotReached)?;
        if answer.status == 201 || answer.status == 200 {
            return Ok(());
        }
        match json::read_text_map(&answer.body) {
            Ok(said) if said.get("error").is_some_and(|why| !why.is_empty()) => {
                Err(NodesError::Refused(said["error"].clone()))
            }
            _ => Err(NodesError::RefusedWithStatus(answer.status)),
        }
    }

    /// Hands a signed transfer to the first node that answers, and gives
    /// that node. A node that is not reached, or has no such page, is
    /// passed over for the next; a node's refusal is an answer, and the
    /// transfer is not taken from node to node after it. For a transfer
    /// the wallet did not choose the coins of, so that no node was asked
    /// for a list first (the third round of outside review, part R10,
    /// F-08: a list was asked for only to find a node, and a node with a
    /// list too long or not to be believed kept a sound transfer back).
    pub fn submit_to_any(&self, transfer: &Transaction) -> Result<String, NodesError> {
        let mut last = NodesError::NoNodeAnswered;
        for gateway in &self.gateways {
            match self.submit(gateway, transfer) {
                Ok(()) => return Ok(gateway.clone()),
                Err(why @ (NodesError::NotReached(_) | NodesError::RefusedWithStatus(404))) => {
                    last = why;
                }
                Err(why) => return Err(why),
            }
        }
        Err(last)
    }

    /// The address the miner on this machine says it mines to, if one is
    /// running and says so (Go: the middle of `walletAddressFromConfig`).
    /// The answer is read whatever its status.
    pub fn miner_address_of_running_node(&self, status_url: &str) -> Option<String> {
        let answer = self
            .web
            .get(status_url, OWN_STATE_WITHIN, NODE_ANSWER_LIMIT_BYTES + 1)?;
        let Taken::Read(state) = within(&answer, NODE_ANSWER_LIMIT_BYTES, |body| {
            go_json::read_map(body).ok()
        }) else {
            return None;
        };
        match state.get("miner_address") {
            Some(Value::Text(address)) if address.starts_with("CVN_") => Some(address.clone()),
            _ => None,
        }
    }
}
