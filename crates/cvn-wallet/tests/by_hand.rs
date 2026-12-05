//! What the answer files cannot say, tried by hand.
//!
//! - The wallet closing when what is typed runs out. The Go program shows
//!   the menu again and again without end; this is a known and intended
//!   difference (`PARITY.md`, number 110).
//! - The most a wallet reads of what a node says: 4 MiB of an ordinary
//!   answer, 32 MiB of a list of coins, 250,000 list items, and 2,048 bytes
//!   of a refusal. Each is tried one below, at, and one above the limit.
//! - Which nodes are asked, in which order, and that the first that answers
//!   is believed.
//! - The times of the notes of renewals: a renewal is offered again from
//!   exactly three days, and forgotten from exactly thirty.
//!
//! The Go program's figures are read from its source (`decode_limits.go`,
//! `tx_rules.go`, `renew_record.go`); each test says which. No real node is
//! asked: every node here is a table in this file.

use std::cell::RefCell;
use std::io::Cursor;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::Duration;

use cvn_core::amount::Amount;
use cvn_core::network::Network;
use cvn_core::recovery::PasswordLock;
use cvn_core::renewals::{
    RENEWAL_NOTE_LIFE, RENEWAL_RETRY_AFTER, RenewalNote, notes_after_sending,
    renewals_not_gone_through,
};
use cvn_core::wallet::SpendableCoin;
use cvn_core::wire::Transaction;
use cvn_wallet::actions::Wallet;
use cvn_wallet::keys::KeyFile;
use cvn_wallet::nodes::{
    ANSWER_LIST_ITEMS_AT_MOST, Answer, COIN_LIST_LIMIT_BYTES, NODE_ANSWER_LIMIT_BYTES, Nodes,
    NodesError, REFUSAL_LIMIT_BYTES, Web,
};
use cvn_wallet::record::RenewalRecord;
use cvn_wallet::text::{HideTyping, TextWallet};

const NOW: i64 = 1_800_000_000;
const DAY: i64 = 86_400;

/// A key made for the tests, which holds nothing: the one the Go answer
/// file's scripts use, and its address.
const KEY: &str = "641c8893f0a2b60c625765cb0cfe0e63e2a2cfba7e8d50ccc7b7fcea5dcc3c30";
const ADDRESS: &str = "CVN_f2a9798145702ab434964ed33c42b5568679a7378702e642";

// ---------------------------------------------------------------------------
// A way to nodes that does what a test says
// ---------------------------------------------------------------------------

type GetFn = Box<dyn Fn(&str) -> Option<Answer> + Send + Sync>;
type PostFn = Box<dyn Fn(&str, &[u8]) -> Result<Answer, String> + Send + Sync>;

/// What was asked: the way (GET or POST), the address, and how many bytes
/// of the answer the wallet said it would read.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Asked {
    method: &'static str,
    url: String,
    at_most: u64,
}

struct FakeWeb {
    on_get: GetFn,
    on_post: PostFn,
    log: Mutex<Vec<Asked>>,
}

fn answer(status: u16, body: impl Into<Vec<u8>>) -> Answer {
    Answer {
        status,
        body: body.into(),
        whole: true,
    }
}

/// As the real way to a node does: no more than was asked for is given.
fn cut(mut answer: Answer, at_most: u64) -> Answer {
    answer
        .body
        .truncate(usize::try_from(at_most).unwrap_or(usize::MAX));
    answer
}

impl FakeWeb {
    fn new(on_get: impl Fn(&str) -> Option<Answer> + Send + Sync + 'static) -> Self {
        FakeWeb {
            on_get: Box::new(on_get),
            on_post: Box::new(|_, _| Ok(answer(201, "{\"status\":\"queued\"}"))),
            log: Mutex::new(Vec::new()),
        }
    }

    fn posting(
        mut self,
        on_post: impl Fn(&str, &[u8]) -> Result<Answer, String> + Send + Sync + 'static,
    ) -> Self {
        self.on_post = Box::new(on_post);
        self
    }

    fn asked(&self) -> Vec<Asked> {
        self.log.lock().unwrap().clone()
    }

    fn urls(&self) -> Vec<String> {
        self.asked().into_iter().map(|asked| asked.url).collect()
    }
}

impl Web for FakeWeb {
    fn get(&self, url: &str, _: Duration, at_most: u64) -> Option<Answer> {
        self.log.lock().unwrap().push(Asked {
            method: "GET",
            url: url.to_string(),
            at_most,
        });
        (self.on_get)(url).map(|found| cut(found, at_most))
    }

    fn post_json(
        &self,
        url: &str,
        body: &[u8],
        _: Duration,
        at_most: u64,
    ) -> Result<Answer, String> {
        self.log.lock().unwrap().push(Asked {
            method: "POST",
            url: url.to_string(),
            at_most,
        });
        (self.on_post)(url, body).map(|found| cut(found, at_most))
    }
}

fn nodes<'a>(web: &'a FakeWeb, gateways: &[&str]) -> Nodes<'a> {
    Nodes {
        web,
        gateways: gateways
            .iter()
            .map(|name| format!("http://{name}"))
            .collect(),
    }
}

// ---------------------------------------------------------------------------
// Bodies of an exact size
// ---------------------------------------------------------------------------

/// A JSON object, `{"current_height": 7, "pad": "xxx..."}`, of exactly
/// `size` bytes.
fn object_of_size(size: usize) -> Vec<u8> {
    let (head, tail) = ("{\"current_height\": 7, \"pad\": \"", "\"}");
    let mut body = String::with_capacity(size);
    body.push_str(head);
    body.extend(std::iter::repeat_n('x', size - head.len() - tail.len()));
    body.push_str(tail);
    assert_eq!(body.len(), size);
    body.into_bytes()
}

const ONE_COIN: &str =
    "{\"tx_id\":\"BIG_A\",\"output_index\":0,\"amount\":100000000,\"sweep_at\":5}";

/// A list of one coin, of exactly `size` bytes (blank space is added).
fn coin_list_of_size(size: usize) -> Vec<u8> {
    let mut body = String::with_capacity(size);
    body.push('[');
    body.push_str(ONE_COIN);
    body.extend(std::iter::repeat_n(' ', size - ONE_COIN.len() - 2));
    body.push(']');
    assert_eq!(body.len(), size);
    body.into_bytes()
}

/// A list of this many different coins.
fn coin_list_of(count: usize) -> Vec<u8> {
    let mut body = String::with_capacity(count * 80);
    body.push('[');
    for at in 0..count {
        if at > 0 {
            body.push(',');
        }
        body.push_str(&format!(
            "{{\"tx_id\":\"C{at}\",\"output_index\":0,\"amount\":100000000,\"sweep_at\":5}}"
        ));
    }
    body.push(']');
    assert!(body.len() < usize::try_from(COIN_LIST_LIMIT_BYTES).unwrap());
    body.into_bytes()
}

/// An answer that holds a list of this many items.
fn object_with_list_of(items: usize) -> Vec<u8> {
    let zeros = vec!["0"; items].join(",");
    format!("{{\"current_height\": 7, \"list\": [{zeros}]}}").into_bytes()
}

// ---------------------------------------------------------------------------
// What the Go program reads (decode_limits.go)
// ---------------------------------------------------------------------------

/// Go: `nodeAnswerLimitBytes = 4 << 20`, `coinListLimitBytes = 32 << 20`,
/// `answerListItemsAtMost = 250000`, and the refusal read with
/// `io.LimitReader(resp.Body, 2048)`.
#[test]
fn the_limits_are_the_ones_the_go_program_has() {
    assert_eq!(NODE_ANSWER_LIMIT_BYTES, 4 * 1024 * 1024);
    assert_eq!(COIN_LIST_LIMIT_BYTES, 32 * 1024 * 1024);
    assert_eq!(ANSWER_LIST_ITEMS_AT_MOST, 250_000);
    assert_eq!(REFUSAL_LIMIT_BYTES, 2048);
}

#[test]
fn an_ordinary_answer_is_read_up_to_4_mib_and_not_a_byte_more() {
    let limit = 4 * 1024 * 1024;
    for (size, height) in [(limit - 1, Some(7)), (limit, Some(7)), (limit + 1, None)] {
        let body = object_of_size(size);
        let web = FakeWeb::new(move |_| Some(answer(200, body.clone())));
        let found = nodes(&web, &["a"]).chain_height();
        assert_eq!(found, height, "an answer of {size} bytes");
        // The wallet asks for one byte more than it reads, so that a longer
        // answer shows.
        assert_eq!(web.asked()[0].at_most, limit as u64 + 1);
    }
}

#[test]
fn an_answer_that_is_too_long_is_passed_over_for_the_next_node() {
    let limit = 4 * 1024 * 1024;
    let long = object_of_size(limit + 1);
    let web = FakeWeb::new(move |url| {
        Some(if url.starts_with("http://a") {
            answer(200, long.clone())
        } else {
            answer(200, "{\"current_height\": 9}")
        })
    });
    assert_eq!(nodes(&web, &["a", "b"]).chain_height(), Some(9));
    assert_eq!(web.urls(), ["http://a/block", "http://b/block"]);
}

#[test]
fn a_list_of_coins_is_read_up_to_32_mib_and_not_a_byte_more() {
    let limit = 32 * 1024 * 1024;
    for size in [limit - 1, limit, limit + 1] {
        let body = coin_list_of_size(size);
        let web = FakeWeb::new(move |_| Some(answer(200, body.clone())));
        let found = nodes(&web, &["a"]).spendable_coins(ADDRESS);
        if size <= limit {
            let (coins, gateway) = found.unwrap_or_else(|why| panic!("{size} bytes: {why}"));
            assert_eq!((coins.len(), gateway.as_str()), (1, "http://a"), "{size}");
        } else {
            assert_eq!(found, Err(NodesError::CoinListTooLong), "{size} bytes");
        }
        assert_eq!(web.asked()[0].at_most, limit as u64 + 1);
    }
}

#[test]
fn a_list_of_coins_that_is_too_long_is_given_up_only_when_no_other_node_answers() {
    let limit = 32 * 1024 * 1024;
    let long = coin_list_of_size(limit + 1);
    let web = FakeWeb::new(move |url| {
        Some(if url.starts_with("http://a") {
            answer(200, long.clone())
        } else {
            answer(200, coin_list_of(2))
        })
    });
    let (coins, gateway) = nodes(&web, &["a", "b"]).spendable_coins(ADDRESS).unwrap();
    assert_eq!((coins.len(), gateway.as_str()), (2, "http://b"));

    // Too long from the first and nothing from the second: still the
    // sentence about the length, as in Go (`tooLong`).
    let long = coin_list_of_size(limit + 1);
    let web = FakeWeb::new(move |url| {
        url.starts_with("http://a")
            .then(|| answer(200, long.clone()))
    });
    assert_eq!(
        nodes(&web, &["a", "b"]).spendable_coins(ADDRESS),
        Err(NodesError::CoinListTooLong)
    );
}

#[test]
fn a_list_of_coins_may_hold_250_000_items_and_not_one_more() {
    for (count, fits) in [(249_999, true), (250_000, true), (250_001, false)] {
        let body = coin_list_of(count);
        let web = FakeWeb::new(move |_| Some(answer(200, body.clone())));
        let found = nodes(&web, &["a"]).spendable_coins(ADDRESS);
        if fits {
            assert_eq!(found.unwrap().0.len(), count, "{count} coins");
        } else {
            assert_eq!(found, Err(NodesError::CoinListTooLong), "{count} coins");
        }
    }
}

#[test]
fn an_ordinary_answer_may_hold_250_000_list_items_and_not_one_more() {
    for (items, height) in [(249_999, Some(7)), (250_000, Some(7)), (250_001, None)] {
        let body = object_with_list_of(items);
        let web = FakeWeb::new(move |_| Some(answer(200, body.clone())));
        assert_eq!(nodes(&web, &["a"]).chain_height(), height, "{items} items");
    }
}

/// An error sentence of the node, in a refusal of exactly `size` bytes.
fn refusal_of_size(size: usize) -> (Vec<u8>, String) {
    let (head, tail) = ("{\"error\": \"", "\"}");
    let sentence = "r".repeat(size - head.len() - tail.len());
    let body = format!("{head}{sentence}{tail}");
    assert_eq!(body.len(), size);
    (body.into_bytes(), sentence)
}

#[test]
fn what_a_node_says_in_a_refusal_is_read_up_to_2048_bytes_and_not_a_byte_more() {
    for size in [2047, 2048, 2049] {
        let (body, sentence) = refusal_of_size(size);
        let web = FakeWeb::new(|_| None).posting(move |_, _| Ok(answer(400, body.clone())));
        let found = nodes(&web, &["a"]).submit("http://a", &Transaction::default());
        if size <= 2048 {
            assert_eq!(found, Err(NodesError::Refused(sentence)), "{size} bytes");
        } else {
            // The 2,049th byte is not read, so the text is cut and is no
            // JSON: only the status is said.
            assert_eq!(
                found,
                Err(NodesError::RefusedWithStatus(400)),
                "{size} bytes"
            );
        }
        let asked = web.asked();
        assert_eq!(asked[0].method, "POST");
        assert_eq!(asked[0].url, "http://a/transaction");
        assert_eq!(asked[0].at_most, 2048);
    }
}

#[test]
fn a_node_that_takes_the_transfer_says_200_or_201_and_anything_else_is_a_refusal() {
    let says = |status: u16, body: &'static str| {
        let web = FakeWeb::new(|_| None).posting(move |_, _| Ok(answer(status, body)));
        nodes(&web, &["a"]).submit("http://a", &Transaction::default())
    };
    assert_eq!(says(201, ""), Ok(()));
    assert_eq!(says(200, "{\"error\":\"x\"}"), Ok(()));
    assert_eq!(says(202, ""), Err(NodesError::RefusedWithStatus(202)));
    assert_eq!(
        says(400, "{\"error\":\"too small\"}"),
        Err(NodesError::Refused("too small".to_string()))
    );
    // An empty reason is no reason, as in Go (`reply["error"] != ""`).
    assert_eq!(
        says(400, "{\"error\":\"\"}"),
        Err(NodesError::RefusedWithStatus(400))
    );
    assert_eq!(
        says(500, "not json"),
        Err(NodesError::RefusedWithStatus(500))
    );
}

// ---------------------------------------------------------------------------
// Which nodes are asked, and in which order (walletNodeGateways)
// ---------------------------------------------------------------------------

#[test]
fn the_nodes_are_asked_in_order_and_the_first_that_answers_is_believed() {
    // Every node answers: only the first is asked, and its figure stands.
    let web = FakeWeb::new(|url| {
        let height = if url.starts_with("http://local") {
            1
        } else {
            2
        };
        Some(answer(200, format!("{{\"current_height\": {height}}}")))
    });
    assert_eq!(
        nodes(&web, &["local", "fallback", "seed"]).chain_height(),
        Some(1)
    );
    assert_eq!(web.urls(), ["http://local/block"]);
}

#[test]
fn a_node_that_does_not_answer_or_answers_badly_is_passed_over() {
    // Each of these is nothing to go on, and the next node is asked.
    type Reply = Option<(u16, &'static str)>;
    let bad: [(&str, Reply); 8] = [
        ("nobody there", None),
        ("a refusal", Some((503, "{\"current_height\": 1}"))),
        ("not found", Some((404, ""))),
        ("a redirect", Some((302, "{\"current_height\": 1}"))),
        ("not JSON", Some((200, "the page of a router"))),
        ("a list, not an object", Some((200, "[1, 2]"))),
        ("nothing at all", Some((200, ""))),
        ("a number", Some((200, "7"))),
    ];
    for (name, reply) in bad {
        let web = FakeWeb::new(move |url| {
            if url.starts_with("http://local") {
                reply.map(|(status, body)| answer(status, body))
            } else {
                Some(answer(200, "{\"current_height\": 5}"))
            }
        });
        assert_eq!(
            nodes(&web, &["local", "fallback", "seed"]).chain_height(),
            Some(5),
            "{name}"
        );
        assert_eq!(
            web.urls(),
            ["http://local/block", "http://fallback/block"],
            "{name}"
        );
    }
}

// Go: `decodeAnswerWithin` in `decode_limits.go` gives up an answer whose
// reading ended in a fault (`io.ReadAll` gives an error), whatever had been
// read by then, and the next node is asked. What had been read may well be
// whole JSON: a node that says its answer is longer than what it sends
// before it hangs up.
#[test]
fn an_answer_that_broke_off_is_nothing_to_go_on_though_what_came_reads_well() {
    let broken = |body: &str| Answer {
        status: 200,
        body: body.as_bytes().to_vec(),
        whole: false,
    };
    // A page.
    let web = FakeWeb::new(move |url| {
        if url.starts_with("http://local") {
            Some(broken("{\"current_height\": 1}"))
        } else {
            Some(answer(200, "{\"current_height\": 5}"))
        }
    });
    assert_eq!(nodes(&web, &["local", "seed"]).chain_height(), Some(5));
    assert_eq!(web.urls(), ["http://local/block", "http://seed/block"]);
    // A list of coins: the next node's list is the one believed, and that
    // node is the one a transfer would go to.
    let web = FakeWeb::new(move |url| {
        if url.starts_with("http://local") {
            Some(broken("[]"))
        } else {
            Some(answer(200, format!("[{ONE_COIN}]")))
        }
    });
    let (coins, gateway) = nodes(&web, &["local", "seed"])
        .spendable_coins(ADDRESS)
        .expect("the seed's list");
    assert_eq!(coins.len(), 1);
    assert_eq!(gateway, "http://seed");
    // With no other node, it is "no node answered", not a too-long list.
    let web = FakeWeb::new(move |_| Some(broken("[]")));
    assert_eq!(
        nodes(&web, &["local"]).spendable_coins(ADDRESS),
        Err(NodesError::NoNodeAnswered)
    );
    // This machine's own state page.
    let web = FakeWeb::new(move |_| Some(broken(&format!("{{\"miner_address\": \"{ADDRESS}\"}}"))));
    assert_eq!(
        nodes(&web, &["local"]).miner_address_of_running_node("http://local/status"),
        None
    );
}

#[test]
fn when_no_node_answers_all_are_asked_once_in_order() {
    let web = FakeWeb::new(|_| None);
    let all = nodes(&web, &["local", "fallback", "seed"]);
    assert_eq!(all.chain_height(), None);
    assert_eq!(all.balance(ADDRESS), None);
    assert_eq!(
        all.spendable_coins(ADDRESS),
        Err(NodesError::NoNodeAnswered)
    );
    let order = ["http://local", "http://fallback", "http://seed"];
    let mut want = Vec::new();
    for path in [
        "/block",
        &format!("/audit?address={ADDRESS}"),
        &format!("/utxos?address={ADDRESS}"),
    ] {
        want.extend(order.iter().map(|gateway| format!("{gateway}{path}")));
    }
    assert_eq!(web.urls(), want);
}

#[test]
fn a_balance_is_the_first_nodes_and_a_missing_figure_is_nought() {
    let web = FakeWeb::new(|url| {
        Some(if url.starts_with("http://local") {
            answer(200, "{\"balance\": 12.5}")
        } else {
            answer(200, "{\"balance\": 99}")
        })
    });
    assert_eq!(
        nodes(&web, &["local", "fallback"]).balance(ADDRESS),
        Some(12.5)
    );
    assert_eq!(web.urls().len(), 1);
    let web = FakeWeb::new(|_| Some(answer(200, "{\"something\": 1}")));
    assert_eq!(nodes(&web, &["local"]).balance(ADDRESS), Some(0.0));
}

#[test]
fn coins_from_the_first_node_that_gives_a_list_are_believed_and_the_transfer_goes_to_that_node() {
    // The first node does not offer the lookup, the second lists one coin
    // and the third another: the second is believed, and the transfer is
    // handed to the second and to no other.
    let web = FakeWeb::new(|url| {
        Some(if url.starts_with("http://local") {
            answer(404, "")
        } else if url.starts_with("http://fallback") {
            answer(
                200,
                "[{\"tx_id\":\"FROM_FALLBACK\",\"output_index\":0,\"amount\":5000000000,\"sweep_at\":99999}]",
            )
        } else {
            answer(
                200,
                "[{\"tx_id\":\"FROM_SEED\",\"output_index\":0,\"amount\":5000000000,\"sweep_at\":99999}]",
            )
        })
    });
    let network = Network::named("devnet").unwrap();
    let folder = tempfile::tempdir().unwrap();
    let now = || NOW;
    let wallet = Wallet {
        network: &network,
        nodes: nodes(&web, &["local", "fallback", "seed"]),
        record: RenewalRecord::in_folder(folder.path()),
        now: &now,
    };
    let public_key = cvn_core::signature::public_key_of(KEY).unwrap();
    let recipient = "CVN_62fc991e5253b2ac41bd8979ee579238e37344ace0c50bda";
    let sent = wallet
        .send_transfer(KEY, &public_key, recipient, 1_000_000_000, 0)
        .unwrap();
    assert_eq!(sent.inputs[0].source_tx_id, "FROM_FALLBACK");
    let asked = web.asked();
    let want = [
        ("GET", format!("http://local/utxos?address={ADDRESS}")),
        ("GET", format!("http://fallback/utxos?address={ADDRESS}")),
        ("POST", "http://fallback/transaction".to_string()),
    ];
    assert_eq!(
        asked
            .iter()
            .map(|asked| (asked.method, asked.url.clone()))
            .collect::<Vec<_>>(),
        want
    );
}

#[test]
fn a_node_that_refuses_the_transfer_is_not_followed_by_another() {
    let web = FakeWeb::new(|_| {
        Some(answer(
            200,
            "[{\"tx_id\":\"ONLY\",\"output_index\":0,\"amount\":5000000000,\"sweep_at\":99999}]",
        ))
    })
    .posting(|_, _| Ok(answer(400, "{\"error\":\"no\"}")));
    let network = Network::named("devnet").unwrap();
    let folder = tempfile::tempdir().unwrap();
    let now = || NOW;
    let wallet = Wallet {
        network: &network,
        nodes: nodes(&web, &["local", "fallback"]),
        record: RenewalRecord::in_folder(folder.path()),
        now: &now,
    };
    let public_key = cvn_core::signature::public_key_of(KEY).unwrap();
    let found = wallet.send_transfer(
        KEY,
        &public_key,
        "CVN_62fc991e5253b2ac41bd8979ee579238e37344ace0c50bda",
        1_000_000_000,
        0,
    );
    assert_eq!(
        found.unwrap_err().to_string(),
        "node refused the transfer: no"
    );
    let posts: Vec<String> = web
        .asked()
        .into_iter()
        .filter(|asked| asked.method == "POST")
        .map(|asked| asked.url)
        .collect();
    assert_eq!(posts, ["http://local/transaction"]);
}

// ---------------------------------------------------------------------------
// The times of the notes of renewals (renew_record.go)
// ---------------------------------------------------------------------------

/// Go: `renewalRetryAfter = 3 * 24 * time.Hour`, `renewalNoteLife = 30 *
/// 24 * time.Hour`.
#[test]
fn the_times_of_the_notes_are_three_days_and_thirty() {
    assert_eq!(RENEWAL_RETRY_AFTER, 3 * DAY);
    assert_eq!(RENEWAL_NOTE_LIFE, 30 * DAY);
}

fn coin(name: &str, index: i64) -> SpendableCoin {
    SpendableCoin {
        tx_id: name.to_string(),
        index,
        amount: Amount::from_units(1_000_000_000),
        held_units: 0,
        sweep_at: 6242,
    }
}

fn note(age: i64) -> RenewalNote {
    RenewalNote {
        address: ADDRESS.to_string(),
        sent: NOW - age,
        fee_units: 0,
        coins: vec!["WAIT_A_0".to_string()],
    }
}

#[test]
fn a_renewal_is_offered_again_from_exactly_three_days_and_forgotten_from_exactly_thirty() {
    let held = [coin("WAIT_A", 0)];
    // Go: `age < renewalRetryAfter || age >= renewalNoteLife` is passed over.
    for (age, offered) in [
        (3 * DAY - 1, false),
        (3 * DAY, true),
        (3 * DAY + 1, true),
        (30 * DAY - 1, true),
        (30 * DAY, false),
        (30 * DAY + 1, false),
    ] {
        let waiting = renewals_not_gone_through(&[note(age)], ADDRESS, &held, NOW);
        assert_eq!(waiting.any(), offered, "a note {age} seconds old");
        if offered {
            assert_eq!(waiting.first_sent, Some(NOW - age));
        }
    }
}

#[test]
fn a_note_is_dropped_when_a_renewal_is_written_from_exactly_thirty_days() {
    // Go: `now.Sub(time.Unix(earlier.Sent, 0)) >= renewalNoteLife`.
    let new = RenewalNote {
        address: ADDRESS.to_string(),
        sent: NOW,
        fee_units: 0,
        coins: vec!["NEW_0".to_string()],
    };
    for (age, kept) in [
        (30 * DAY - 1, true),
        (30 * DAY, false),
        (30 * DAY + 1, false),
    ] {
        let mut earlier = note(age);
        earlier.coins = vec!["OLD_0".to_string()];
        let after = notes_after_sending(vec![earlier], new.clone(), NOW);
        assert_eq!(
            after.len(),
            if kept { 2 } else { 1 },
            "a note {age} seconds old"
        );
    }
}

// ---------------------------------------------------------------------------
// The menu, with files and typing
// ---------------------------------------------------------------------------

/// A node that answers a height of 4242, no coins, and for renewals two
/// coins, WAIT_A within a year of its date and WAIT_B not.
fn healthy_node(url: &str) -> Option<Answer> {
    let path = url.strip_prefix("http://local")?;
    Some(if path.starts_with("/block") {
        answer(200, "{\"current_height\": 4242}")
    } else if path.starts_with("/audit") {
        answer(200, "{\"balance\": 12.5}")
    } else if path.starts_with("/utxos") {
        answer(
            200,
            "[{\"tx_id\":\"WAIT_A\",\"output_index\":0,\"amount\":1000000000,\"sweep_at\":6242},{\"tx_id\":\"WAIT_B\",\"output_index\":1,\"amount\":2000000000,\"sweep_at\":94242}]",
        )
    } else {
        answer(404, "")
    })
}

/// Runs the menu on what is typed, in a folder, and gives what was printed.
fn run_menu(web: &FakeWeb, folder: &std::path::Path, typed: &str) -> String {
    let hide_typing = || -> (Box<dyn FnOnce()>, bool) { (Box::new(|| {}), false) };
    let mut screen: Vec<u8> = Vec::new();
    run_menu_on(web, folder, typed, &hide_typing, &mut screen);
    String::from_utf8(screen).unwrap()
}

/// Runs the menu on what is typed, in a folder, with a terminal of the
/// caller's.
fn run_menu_on(
    web: &FakeWeb,
    folder: &std::path::Path,
    typed: &str,
    hide_typing: HideTyping,
    screen: &mut dyn std::io::Write,
) {
    let network = Network::named("devnet").unwrap();
    let now = || NOW;
    let args: Vec<String> = Vec::new();
    let save_miner_address = |_: &str| Ok(());
    let random_bytes = || Some([9u8; 32]);
    let wallet = TextWallet {
        wallet: Wallet {
            network: &network,
            nodes: nodes(web, &["local"]),
            record: RenewalRecord::in_folder(folder),
            now: &now,
        },
        keys: KeyFile::in_folder(folder, &PasswordLock),
        args: &args,
        status_url: "http://local/status".to_string(),
        settings_file: folder.join("miner_config.json"),
        save_miner_address: &save_miner_address,
        random_bytes: &random_bytes,
        east_of_utc: 0,
        hide_typing,
    };
    let mut input = Cursor::new(typed.as_bytes().to_vec());
    wallet.run(&mut input, screen);
}

/// A screen that what hides the typing can look at too.
struct SharedScreen(Rc<RefCell<Vec<u8>>>);

impl std::io::Write for SharedScreen {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

// Go: `readSecretLine` in `wallet.go`. The question is printed, the typing
// is hidden, one line is read, the terminal is put back, and only then, if
// there was something to hide, the line is ended: Enter was typed unseen
// too, so without that the answer would be printed on the question's line.
//
// The scripts of the answer file type from a file, where nothing can be
// hidden; so this is the one place where a terminal that hides is stood in.
#[test]
fn where_the_typing_is_hidden_the_terminal_is_put_back_and_the_line_is_ended() {
    let folder = tempfile::tempdir().unwrap();
    let web = FakeWeb::new(healthy_node);
    let screen = Rc::new(RefCell::new(Vec::new()));
    // What had been printed when the typing was hidden, and when it was
    // shown again.
    let hidings = Rc::new(RefCell::new(Vec::<(usize, Option<usize>)>::new()));
    let hide_typing = {
        let (screen, hidings) = (Rc::clone(&screen), Rc::clone(&hidings));
        move || -> (Box<dyn FnOnce()>, bool) {
            let at = hidings.borrow().len();
            hidings.borrow_mut().push((screen.borrow().len(), None));
            let (screen, hidings) = (Rc::clone(&screen), Rc::clone(&hidings));
            let show_again = move || hidings.borrow_mut()[at].1 = Some(screen.borrow().len());
            (Box::new(show_again), true)
        }
    };
    // A key is saved under a password (three things typed unseen), its
    // words are asked for with the password (one), words are checked that
    // are no words (one), and a send comes as far as the key (one).
    let typed = format!(
        "6\nc\n{KEY}\na good password\na good password\n6\na\na good password\n6\nb\nnot the words\n2\n{ADDRESS}\n1\n\nno key\n7\n"
    );
    run_menu_on(
        &web,
        folder.path(),
        &typed,
        &hide_typing,
        &mut SharedScreen(Rc::clone(&screen)),
    );

    let screen = screen.borrow().clone();
    let printed = String::from_utf8_lossy(&screen).into_owned();
    let hidings = hidings.borrow().clone();
    assert_eq!(hidings.len(), 6, "{printed}");
    for (hidden_at, shown_at) in &hidings {
        let before = String::from_utf8_lossy(&screen[..*hidden_at]).into_owned();
        assert!(
            before.ends_with("(not shown while typing): ")
                || before.ends_with("The same password again: "),
            "the typing was hidden after: {:?}",
            &before[before.len().saturating_sub(60)..]
        );
        assert_eq!(
            *shown_at,
            Some(*hidden_at),
            "something was printed while the typing was hidden, or it was never shown again"
        );
        assert_eq!(
            screen.get(*hidden_at),
            Some(&b'\n'),
            "the line was not ended after what was typed unseen"
        );
    }
    // And nothing that was typed unseen is on the screen.
    assert!(!printed.contains(KEY), "{printed}");
    assert!(!printed.contains("a good password"), "{printed}");
    assert!(!printed.contains("not the words"), "{printed}");
    assert!(!printed.contains("no key"), "{printed}");
    // The questions that are not about a key are answered in the open: no
    // more was hidden than the six.
    assert_eq!(
        printed.matches("(not shown while typing): ").count()
            + printed.matches("The same password again: ").count(),
        6,
        "{printed}"
    );
    assert!(printed.contains("✅ Saved in wallet_key.json"), "{printed}");
}

// Go: `RenewAgainFromWallet` in `renew_record.go` takes a fee of nought or
// less to mean the fee the wallet proposes (`if feeUnits <= 0 { feeUnits =
// waiting.proposedFeeUnits() }`), which after a renewal sent free is
// `renewalRetryFeeUnits`, 100000 units. The menu never hands it nought (a
// nought typed there is refused by the menu itself), so no script of the
// answer file comes here; a window wallet does.
#[test]
fn a_renewal_sent_again_with_no_fee_named_pays_the_fee_the_wallet_proposes() {
    let network = Network::named("devnet").unwrap();
    let now = || NOW;
    let public_key = cvn_core::signature::public_key_of(KEY).unwrap();
    for named in [0, -5] {
        let folder = tempfile::tempdir().unwrap();
        let record = RenewalRecord::in_folder(folder.path());
        record.save(vec![note(4 * DAY)]).unwrap();
        let web = FakeWeb::new(healthy_node);
        let wallet = Wallet {
            network: &network,
            nodes: nodes(&web, &["local"]),
            record: record.clone(),
            now: &now,
        };
        let (result, stopped) = wallet.renew_again(KEY, &public_key, named, NOW);
        assert_eq!(stopped, Ok(()), "a fee of {named}");
        assert!(result.sent_again);
        // Only the coin of the renewal that had not gone through, WAIT_A,
        // and not WAIT_B beside it.
        assert_eq!(result.coins_renewed, 1, "a fee of {named}");
        assert_eq!(result.transfers.len(), 1, "a fee of {named}");
        assert_eq!(result.transfers[0].fee.units(), 100_000, "a fee of {named}");
        assert_eq!(
            web.urls(),
            [
                format!("http://local/utxos?address={ADDRESS}"),
                "http://local/transaction".to_string()
            ]
        );
        // What was sent is noted afresh, with its fee.
        assert_eq!(
            record.notes(),
            [RenewalNote {
                address: ADDRESS.to_string(),
                sent: NOW,
                fee_units: 100_000,
                coins: vec!["WAIT_A_0".to_string()],
            }],
            "a fee of {named}"
        );
    }
}

/// The Go program, where what is typed runs out, shows the menu again and
/// again without end (it asks the nodes each time). The Rust wallet closes:
/// a known difference on purpose, number 110 in `PARITY.md`.
#[test]
fn the_wallet_closes_when_typing_runs_out() {
    let folder = tempfile::tempdir().unwrap();

    // Nothing typed at all: the menu once, and the wallet is closed. It
    // prints what Go prints when 7 is typed, and no more.
    let web = FakeWeb::new(healthy_node);
    let ended = run_menu(&web, folder.path(), "");
    let seven = run_menu(&FakeWeb::new(healthy_node), folder.path(), "7\n");
    assert_eq!(ended, seven);
    assert!(ended.ends_with("Choose 1-7: Wallet closed.\n"), "{ended:?}");
    assert_eq!(ended.matches("TEXT WALLET").count(), 1);
    assert_eq!(web.urls().len(), 2, "the status page and the height, once");

    // A line that has no end of line is still a line.
    let seven = run_menu(&FakeWeb::new(healthy_node), folder.path(), "7");
    assert_eq!(seven, ended);

    // Typing that runs out in the middle of a question closes the wallet at
    // that question: no second menu, and no asking the nodes again.
    for typed in [
        "1\n",
        "2\n",
        "2\nCVN_62fc991e5253b2ac41bd8979ee579238e37344ace0c50bda\n",
        "4\n",
        "6\n",
    ] {
        let web = FakeWeb::new(healthy_node);
        let printed = run_menu(&web, folder.path(), typed);
        assert!(
            printed.ends_with("Wallet closed.\n"),
            "{typed:?}: {printed:?}"
        );
        assert_eq!(printed.matches("TEXT WALLET").count(), 1, "{typed:?}");
        let heights = web
            .urls()
            .iter()
            .filter(|url| url.ends_with("/block"))
            .count();
        assert_eq!(heights, 1, "{typed:?}: the height was asked more than once");
    }
}

/// A renewal sent before: its warning shows when the note is exactly three
/// days old, and not before; and it shows no more when the note is exactly
/// thirty days old.
#[test]
fn the_menu_warns_of_a_renewal_that_has_not_gone_through_from_exactly_three_days_to_just_under_thirty()
 {
    for (age, warned) in [
        (3 * DAY - 1, false),
        (3 * DAY, true),
        (30 * DAY - 1, true),
        (30 * DAY, false),
    ] {
        let folder = tempfile::tempdir().unwrap();
        RenewalRecord::in_folder(folder.path())
            .save(vec![RenewalNote {
                address: ADDRESS.to_string(),
                sent: NOW - age,
                fee_units: 0,
                coins: vec!["WAIT_A_0".to_string(), "WAIT_B_1".to_string()],
            }])
            .unwrap();
        let web = FakeWeb::new(healthy_node);
        // Renew, give the key, and say no to anything asked after that.
        let printed = run_menu(&web, folder.path(), &format!("4\n{KEY}\nn\n7\n"));
        assert_eq!(
            printed.contains("has not gone through"),
            warned,
            "a note {age} seconds old: {printed}"
        );
        if warned {
            let days = age / DAY;
            assert!(
                printed.contains(&format!("sent {days} days ago")),
                "a note {age} seconds old: {printed}"
            );
        }
    }
}

// ---------------------------------------------------------------------------
// The real way to a node, against a node on this machine
// ---------------------------------------------------------------------------

/// A node on this machine that answers one request and is gone: the status,
/// then this many bytes of `a`. It gives the address to ask.
fn serve_once(status: u16, size: usize) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut connection, _) = listener.accept().unwrap();
        // What was asked, up to the end of its head, and a body if there is
        // one: it is not looked at.
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            if connection.read(&mut byte).unwrap_or(0) == 0 {
                break;
            }
            head.push(byte[0]);
        }
        let _ = connection.set_read_timeout(Some(Duration::from_millis(200)));
        let mut rest = [0u8; 65536];
        let _ = connection.read(&mut rest);
        let text =
            format!("HTTP/1.1 {status} X\r\nContent-Length: {size}\r\nConnection: close\r\n\r\n");
        let _ = connection.write_all(text.as_bytes());
        let _ = connection.write_all(&vec![b'a'; size]);
    });
    format!("http://127.0.0.1:{port}/page")
}

/// A stand-in node on this machine that answers one request by pointing
/// elsewhere (status 302), and gives its address.
fn point_elsewhere(to: &str) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let to = to.to_string();
    std::thread::spawn(move || {
        let (mut connection, _) = listener.accept().unwrap();
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            if connection.read(&mut byte).unwrap_or(0) == 0 {
                break;
            }
            head.push(byte[0]);
        }
        let _ = connection.set_read_timeout(Some(Duration::from_millis(200)));
        let mut rest = [0u8; 65536];
        let _ = connection.read(&mut rest);
        let text = format!(
            "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let _ = connection.write_all(text.as_bytes());
    });
    format!("http://127.0.0.1:{port}/page")
}

// Go's web client goes where a node points when it asks for a page, and so
// does the Rust wallet. For a transfer handed in the two differ on purpose
// (`PARITY.md`, "What the text wallet says and does must match"): Go's
// client goes there, and for a 302 asks for a page there without handing
// the transfer in again; the Rust wallet does not go, and the 302 is its
// answer, which is no acceptance.
#[test]
fn a_page_is_asked_for_where_a_node_points_and_a_transfer_is_not_handed_in_there() {
    let within = Duration::from_secs(5);
    // A page.
    let (status, body, whole) =
        cvn_net::wallet_web::get(&point_elsewhere(&serve_once(200, 7)), within, 100).unwrap();
    assert_eq!((status, body.len(), whole), (200, 7, true));
    // A transfer: nobody calls at the place pointed to.
    let elsewhere = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let there = format!(
        "http://127.0.0.1:{}/transaction",
        elsewhere.local_addr().unwrap().port()
    );
    let (status, _, _) = cvn_net::wallet_web::post_json(
        &point_elsewhere(&there),
        b"{}",
        within,
        REFUSAL_LIMIT_BYTES,
    )
    .unwrap();
    assert_eq!(status, 302);
    elsewhere.set_nonblocking(true).unwrap();
    assert!(
        matches!(elsewhere.accept(), Err(why) if why.kind() == std::io::ErrorKind::WouldBlock),
        "the wallet went where it was pointed with a transfer"
    );
}

// Go: `renewalWaiting.transfers` in `renew_record.go`: one transfer for
// every `TxMaxInputs` coins (200), and no more than one renewing sends,
// `combineMaxTransfers` (25).
#[test]
fn a_second_try_is_one_transfer_for_every_200_coins_and_25_at_most() {
    for (coins, transfers) in [
        (0, 0),
        (1, 1),
        (200, 1),
        (201, 2),
        (4800, 24),
        (4801, 25),
        (5000, 25),
        (5001, 25),
        (9000, 25),
    ] {
        let waiting = cvn_core::renewals::RenewalWaiting {
            coins: vec![coin("WAIT", 0); coins],
            first_sent: Some(NOW - 4 * DAY),
            fee_units: 0,
        };
        assert_eq!(waiting.transfers(), transfers, "{coins} coins");
    }
}

#[test]
fn the_real_way_to_a_node_reads_no_more_than_it_is_asked_for() {
    let within = Duration::from_secs(10);
    for (size, at_most, read) in [
        (5000, 100, 100),
        (5000, 4999, 4999),
        (5000, 5000, 5000),
        (5000, 5001, 5000),
    ] {
        let (status, body, whole) =
            cvn_net::wallet_web::get(&serve_once(200, size), within, at_most).unwrap();
        assert_eq!(
            (status, body.len(), whole),
            (200, read, true),
            "asked for {at_most} of {size}"
        );
    }
    // A refusal is read to 2048 bytes and no more, and the status comes with it.
    for (size, read) in [(2047, 2047), (2048, 2048), (2049, 2048), (100_000, 2048)] {
        let (status, body, whole) = cvn_net::wallet_web::post_json(
            &serve_once(400, size),
            b"{}",
            within,
            REFUSAL_LIMIT_BYTES,
        )
        .unwrap();
        assert_eq!(
            (status, body.len(), whole),
            (400, read, true),
            "a refusal of {size} bytes"
        );
    }
    // Nobody there: no answer, and a reason for a transfer.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    let url = format!("http://127.0.0.1:{port}/page");
    assert_eq!(cvn_net::wallet_web::get(&url, within, 10), None);
    assert!(cvn_net::wallet_web::post_json(&url, b"{}", within, 10).is_err());
}
