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
    let network = Network::named_as_go("devnet").unwrap();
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
    let network = Network::named_as_go("devnet").unwrap();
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
// A transfer from an address three keys share
// ---------------------------------------------------------------------------

/// One holder begins the transfer and nothing is sent; a second completes
/// it and it goes to a node. The Go program has no such transfer, and no
/// network has the rule yet: the network here is given it.
#[test]
fn one_holder_begins_a_transfer_from_a_shared_address_and_another_sends_it() {
    use cvn_core::address::{address_of_shared_keys, shared_keys_text};
    use cvn_core::signature::public_key_of;
    use cvn_core::transfer::check_transfer_standalone;
    use cvn_core::wallet::{WalletError, shared_signatures_made};
    use cvn_wallet::actions::ActionError;

    const SECOND: &str = "0000000000000000000000000000000000000000000000000000000000000002";
    const THIRD: &str = "0000000000000000000000000000000000000000000000000000000000000003";
    let public: Vec<String> = [KEY, SECOND, THIRD]
        .iter()
        .map(|key| public_key_of(key).unwrap())
        .collect();
    let keys_text = shared_keys_text([&public[0], &public[1], &public[2]]).unwrap();
    let shared = address_of_shared_keys(&keys_text).unwrap();
    let recipient = "CVN_62fc991e5253b2ac41bd8979ee579238e37344ace0c50bda";

    let web = FakeWeb::new(|_| {
        Some(answer(
            200,
            "[{\"tx_id\":\"SHARED_COIN\",\"output_index\":0,\"amount\":5000000000,\"sweep_at\":99999}]",
        ))
    });
    let network = Network {
        shared_addresses_from: Some(1),
        ..Network::named_as_go("devnet").unwrap()
    };
    let folder = tempfile::tempdir().unwrap();
    let now = || NOW;
    let wallet = Wallet {
        network: &network,
        nodes: nodes(&web, &["local"]),
        record: RenewalRecord::in_folder(folder.path()),
        now: &now,
    };

    let begun = wallet
        .start_shared_transfer(KEY, &keys_text, recipient, 1_000_000_000, 0)
        .unwrap();
    assert_eq!(begun.witness, shared);
    assert_eq!(begun.inputs[0].source_tx_id, "SHARED_COIN");
    assert_eq!(shared_signatures_made(&begun), Some(1));
    // Change comes back to the shared address.
    assert_eq!(begun.outputs[1].recipient, shared);
    // The coins were asked for, by the shared address, and nothing sent.
    let asked: Vec<(&str, String)> = web
        .asked()
        .iter()
        .map(|asked| (asked.method, asked.url.clone()))
        .collect();
    assert_eq!(
        asked,
        [("GET", format!("http://local/utxos?address={shared}"))]
    );

    // It travels as a transfer is written, and is read back the same.
    let read = cvn_core::wire::decode_transfer_from_peer(begun.to_json().as_bytes()).unwrap();
    assert_eq!(read, begun);

    // One that nobody has signed yet is not completed: it would go to a
    // node with one signature.
    let mut unsigned = read.clone();
    unsigned.signature = ",,".to_string();
    assert_eq!(
        wallet.complete_shared_transfer(THIRD, &unsigned),
        Err(ActionError::Wallet(WalletError::NotBegun))
    );
    assert!(web.asked().iter().all(|asked| asked.method != "POST"));

    // The key that began it cannot also complete it.
    assert_eq!(
        wallet.complete_shared_transfer(KEY, &read),
        Err(ActionError::Wallet(WalletError::AlreadySigned))
    );
    let sent = wallet.complete_shared_transfer(THIRD, &read).unwrap();
    assert_eq!(check_transfer_standalone(&network, &sent), Ok(shared));
    let posts: Vec<String> = web
        .asked()
        .into_iter()
        .filter(|asked| asked.method == "POST")
        .map(|asked| asked.url)
        .collect();
    assert_eq!(posts, ["http://local/transaction"]);

    // On a network without the rule a wallet begins no such transfer.
    let plain = Network::named_as_go("devnet").unwrap();
    let wallet = Wallet {
        network: &plain,
        nodes: nodes(&web, &["local"]),
        record: RenewalRecord::in_folder(folder.path()),
        now: &now,
    };
    assert_eq!(
        wallet.start_shared_transfer(KEY, &keys_text, recipient, 1_000_000_000, 0),
        Err(ActionError::Wallet(WalletError::NoSharedAddressesHere))
    );
}

/// Combining and renewing the coins of a shared address: each is one
/// transfer that pays the address itself, begun by one holder and sent by
/// another. Nothing is sent by the first.
#[test]
fn one_holder_begins_combining_or_renewing_a_shared_address_and_another_sends_it() {
    use cvn_core::address::{address_of_shared_keys, shared_keys_text};
    use cvn_core::signature::public_key_of;
    use cvn_core::transfer::check_transfer_standalone;
    use cvn_core::wallet::{WalletError, shared_signatures_made};
    use cvn_wallet::actions::{ActionError, describe_shared_transfer};

    const SECOND: &str = "0000000000000000000000000000000000000000000000000000000000000002";
    const THIRD: &str = "0000000000000000000000000000000000000000000000000000000000000003";
    let public: Vec<String> = [KEY, SECOND, THIRD]
        .iter()
        .map(|key| public_key_of(key).unwrap())
        .collect();
    let keys_text = shared_keys_text([&public[0], &public[1], &public[2]]).unwrap();
    let shared = address_of_shared_keys(&keys_text).unwrap();

    // Three coins: one within a year of its date at height 4242, two not.
    let coins = std::sync::Arc::new(Mutex::new(
        "[{\"tx_id\":\"NEAR\",\"output_index\":0,\"amount\":300000000,\"sweep_at\":6242},\
          {\"tx_id\":\"FAR_A\",\"output_index\":1,\"amount\":100000000,\"sweep_at\":994242},\
          {\"tx_id\":\"FAR_B\",\"output_index\":0,\"amount\":200000000,\"sweep_at\":994242}]"
            .to_string(),
    ));
    let listed = coins.clone();
    let web = FakeWeb::new(move |url| {
        Some(if url.contains("/utxos") {
            answer(200, listed.lock().unwrap().as_str())
        } else if url.contains("/block") {
            answer(200, "{\"current_height\": 4242}")
        } else {
            answer(404, "")
        })
    });
    let network = Network {
        shared_addresses_from: Some(1),
        ..Network::named_as_go("devnet").unwrap()
    };
    let folder = tempfile::tempdir().unwrap();
    let now = || NOW;
    let wallet = Wallet {
        network: &network,
        nodes: nodes(&web, &["local"]),
        record: RenewalRecord::in_folder(folder.path()),
        now: &now,
    };
    let posts = |web: &FakeWeb| {
        web.asked()
            .into_iter()
            .filter(|asked| asked.method == "POST")
            .count()
    };
    let spent = |transfer: &Transaction| -> Vec<String> {
        transfer
            .inputs
            .iter()
            .map(|input| input.source_tx_id.clone())
            .collect()
    };

    // Combining: every coin, smallest first, back to the address as one,
    // less the fee.
    let combine = wallet
        .start_shared_combine(KEY, &keys_text, 100_000)
        .unwrap();
    assert_eq!(combine.witness, shared);
    assert_eq!(spent(&combine), ["FAR_A", "FAR_B", "NEAR"]);
    assert_eq!(combine.outputs.len(), 1);
    assert_eq!(combine.outputs[0].recipient, shared);
    assert_eq!(combine.outputs[0].amount.units(), 599_900_000);
    assert_eq!(combine.fee.units(), 100_000);
    assert_eq!(shared_signatures_made(&combine), Some(1));
    assert_eq!(posts(&web), 0);
    // The second holder is told it pays nobody.
    let told = describe_shared_transfer(&combine).join("\n");
    assert!(
        told.contains("Pays nobody: 5.999 CVN comes back to the shared address as one new coin"),
        "{told}"
    );
    assert!(!told.contains("To:"), "{told}");
    // The key that began it cannot send it; another can.
    assert_eq!(
        wallet.complete_shared_transfer(KEY, &combine),
        Err(ActionError::Wallet(WalletError::AlreadySigned))
    );
    let sent = wallet.complete_shared_transfer(SECOND, &combine).unwrap();
    assert_eq!(
        check_transfer_standalone(&network, &sent),
        Ok(shared.clone())
    );
    assert_eq!(posts(&web), 1);

    // Renewing: the coin near its date alone, unless everything is asked.
    let renewal = wallet
        .start_shared_renewal(THIRD, &keys_text, 0, false)
        .unwrap();
    assert_eq!(spent(&renewal), ["NEAR"]);
    assert_eq!(renewal.outputs.len(), 1);
    assert_eq!(renewal.outputs[0].recipient, shared);
    assert_eq!(renewal.outputs[0].amount.units(), 300_000_000);
    assert_eq!(shared_signatures_made(&renewal), Some(1));
    let everything = wallet
        .start_shared_renewal(THIRD, &keys_text, 0, true)
        .unwrap();
    assert_eq!(everything.inputs.len(), 3);
    assert_eq!(posts(&web), 1);
    let sent = wallet.complete_shared_transfer(KEY, &renewal).unwrap();
    assert_eq!(
        check_transfer_standalone(&network, &sent),
        Ok(shared.clone())
    );
    assert_eq!(posts(&web), 2);
    // The two this wallet sent are noted, by the shared address; the one
    // it only began is not.
    let notes = wallet.record.notes();
    assert_eq!(notes.len(), 2);
    assert!(notes.iter().all(|note| note.address == shared));

    // One coin is nothing to combine, and a coin far from its date is
    // nothing to renew.
    *coins.lock().unwrap() =
        "[{\"tx_id\":\"FAR_A\",\"output_index\":1,\"amount\":100000000,\"sweep_at\":994242}]"
            .to_string();
    assert_eq!(
        wallet.start_shared_combine(KEY, &keys_text, 0),
        Err(ActionError::NothingToCombine(1))
    );
    assert_eq!(
        wallet.start_shared_renewal(KEY, &keys_text, 0, false),
        Err(ActionError::NothingDueYet {
            earliest: 994_242,
            tip: 4242
        })
    );
    // A key that is none of the three begins neither.
    const STRANGER: &str = "0000000000000000000000000000000000000000000000000000000000000004";
    assert_eq!(
        wallet.start_shared_renewal(STRANGER, &keys_text, 0, true),
        Err(ActionError::Wallet(WalletError::NotOneOfTheKeys))
    );

    // On a network without the rule a wallet begins neither.
    let plain = Network::named_as_go("devnet").unwrap();
    let wallet = Wallet {
        network: &plain,
        nodes: nodes(&web, &["local"]),
        record: RenewalRecord::in_folder(folder.path()),
        now: &now,
    };
    for found in [
        wallet.start_shared_combine(KEY, &keys_text, 0),
        wallet.start_shared_renewal(KEY, &keys_text, 0, true),
    ] {
        assert_eq!(
            found,
            Err(ActionError::Wallet(WalletError::NoSharedAddressesHere))
        );
    }
}

/// A transfer from a shared address can give to a third address as an
/// ordinary one can: the gift is in addition to the amount, and the
/// second holder is shown it as a payment.
#[test]
fn a_transfer_from_a_shared_address_gives_to_another_address_too() {
    use cvn_core::address::{address_of_shared_keys, shared_keys_text};
    use cvn_core::giving::GiftError;
    use cvn_core::signature::public_key_of;
    use cvn_core::transfer::check_transfer_standalone;
    use cvn_core::wallet::{WalletError, shared_signatures_made};
    use cvn_wallet::actions::{ActionError, describe_shared_transfer};

    const SECOND: &str = "0000000000000000000000000000000000000000000000000000000000000002";
    const THIRD: &str = "0000000000000000000000000000000000000000000000000000000000000003";
    let public: Vec<String> = [KEY, SECOND, THIRD]
        .iter()
        .map(|key| public_key_of(key).unwrap())
        .collect();
    let keys_text = shared_keys_text([&public[0], &public[1], &public[2]]).unwrap();
    let shared = address_of_shared_keys(&keys_text).unwrap();
    let recipient = "CVN_62fc991e5253b2ac41bd8979ee579238e37344ace0c50bda";
    let gift_to = ADDRESS;

    let web = FakeWeb::new(|_| {
        Some(answer(
            200,
            "[{\"tx_id\":\"SHARED_COIN\",\"output_index\":0,\"amount\":5000000000,\"sweep_at\":99999}]",
        ))
    });
    let network = Network {
        shared_addresses_from: Some(1),
        ..Network::named_as_go("devnet").unwrap()
    };
    let folder = tempfile::tempdir().unwrap();
    let now = || NOW;
    let wallet = Wallet {
        network: &network,
        nodes: nodes(&web, &["local"]),
        record: RenewalRecord::in_folder(folder.path()),
        now: &now,
    };
    let posts = |web: &FakeWeb| {
        web.asked()
            .into_iter()
            .filter(|asked| asked.method == "POST")
            .count()
    };

    // 10 to the recipient, 1 given, a fee of 0.5: 38.5 comes back.
    let begun = wallet
        .start_shared_transfer_with_gift(
            KEY,
            &keys_text,
            recipient,
            1_000_000_000,
            gift_to,
            100_000_000,
            50_000_000,
        )
        .unwrap();
    assert_eq!(shared_signatures_made(&begun), Some(1));
    let pays: Vec<(&str, i64)> = begun
        .outputs
        .iter()
        .map(|output| (output.recipient.as_str(), output.amount.units()))
        .collect();
    assert_eq!(
        pays,
        [
            (recipient, 1_000_000_000),
            (gift_to, 100_000_000),
            (shared.as_str(), 3_850_000_000)
        ]
    );
    assert_eq!(begun.fee.units(), 50_000_000);
    assert_eq!(posts(&web), 0);
    assert_eq!(
        describe_shared_transfer(&begun)[..7],
        [
            format!("From:   {shared} (shared)"),
            format!("To:     {recipient}"),
            "Amount: 10 CVN".to_string(),
            format!("To:     {gift_to}"),
            "Amount: 1 CVN".to_string(),
            "Change: 38.5 CVN back to the shared address".to_string(),
            "Fee:    0.5 CVN".to_string(),
        ]
    );
    let sent = wallet.complete_shared_transfer(THIRD, &begun).unwrap();
    assert_eq!(
        check_transfer_standalone(&network, &sent),
        Ok(shared.clone())
    );
    assert_eq!(posts(&web), 1);
    // A transfer that pays somebody is no renewal: no note is kept of it.
    assert!(wallet.record.notes().is_empty());

    // A gift to the recipient, or back to the shared address, is none.
    let gift = |to: &str, units: i64| {
        wallet.start_shared_transfer_with_gift(
            KEY,
            &keys_text,
            recipient,
            1_000_000_000,
            to,
            units,
            0,
        )
    };
    assert_eq!(
        gift(recipient, 100_000_000),
        Err(ActionError::Wallet(WalletError::Gift(
            GiftError::ToTheRecipient
        )))
    );
    assert_eq!(
        gift(&shared, 100_000_000),
        Err(ActionError::Wallet(WalletError::Gift(
            GiftError::ToTheSender
        )))
    );
    assert_eq!(
        gift("CVN_nobody", 100_000_000),
        Err(ActionError::Wallet(WalletError::Gift(
            GiftError::NotAnAddress
        )))
    );
    assert!(gift(gift_to, 1).is_err());
    assert_eq!(posts(&web), 1);
}

/// A renewal of a shared address's coins that a wallet sent, and that has
/// not gone through in three days, is begun again with a fee: by the
/// wallet that sent it, which is the one that kept the note.
#[test]
fn a_renewal_of_a_shared_address_that_has_not_gone_through_is_begun_again_with_a_fee() {
    use cvn_core::address::{address_of_shared_keys, shared_keys_text};
    use cvn_core::renewals::RENEWAL_RETRY_FEE_UNITS;
    use cvn_core::signature::public_key_of;
    use cvn_core::transfer::check_transfer_standalone;
    use cvn_core::wallet::shared_signatures_made;
    use cvn_wallet::actions::ActionError;
    use std::cell::Cell;

    const SECOND: &str = "0000000000000000000000000000000000000000000000000000000000000002";
    const THIRD: &str = "0000000000000000000000000000000000000000000000000000000000000003";
    let public: Vec<String> = [KEY, SECOND, THIRD]
        .iter()
        .map(|key| public_key_of(key).unwrap())
        .collect();
    let keys_text = shared_keys_text([&public[0], &public[1], &public[2]]).unwrap();
    let shared = address_of_shared_keys(&keys_text).unwrap();

    // The coin stays unspent throughout: no miner takes the renewal.
    let web = FakeWeb::new(|url| {
        Some(if url.contains("/utxos") {
            answer(
                200,
                "[{\"tx_id\":\"NEAR\",\"output_index\":0,\"amount\":300000000,\"sweep_at\":6242}]",
            )
        } else if url.contains("/block") {
            answer(200, "{\"current_height\": 4242}")
        } else {
            answer(404, "")
        })
    });
    let network = Network {
        shared_addresses_from: Some(1),
        ..Network::named_as_go("devnet").unwrap()
    };
    let folder = tempfile::tempdir().unwrap();
    let clock = Cell::new(NOW);
    let now = || clock.get();
    let wallet = Wallet {
        network: &network,
        nodes: nodes(&web, &["local"]),
        record: RenewalRecord::in_folder(folder.path()),
        now: &now,
    };
    let posts = |web: &FakeWeb| {
        web.asked()
            .into_iter()
            .filter(|asked| asked.method == "POST")
            .count()
    };

    // Nothing was sent yet, so nothing waits.
    assert_eq!(
        wallet.start_shared_renewal_again(KEY, &keys_text, 0),
        Err(ActionError::NoRenewalWaiting)
    );
    // A renewal with no fee: begun, which keeps no note, and sent by
    // another holder, whose wallet notes it.
    let begun = wallet
        .start_shared_renewal(KEY, &keys_text, 0, false)
        .unwrap();
    assert!(wallet.record.notes().is_empty());
    wallet.complete_shared_transfer(SECOND, &begun).unwrap();
    let notes = wallet.record.notes();
    assert_eq!(notes.len(), 1);
    assert_eq!(
        (notes[0].address.as_str(), notes[0].fee_units, notes[0].sent),
        (shared.as_str(), 0, NOW)
    );
    assert_eq!(notes[0].coins, ["NEAR_0"]);

    // Too soon to say it has not gone through.
    clock.set(NOW + 3 * DAY - 1);
    assert!(!wallet.shared_renewal_waiting(&keys_text).unwrap().any());
    assert_eq!(
        wallet.start_shared_renewal_again(THIRD, &keys_text, 0),
        Err(ActionError::NoRenewalWaiting)
    );

    // After three days it is offered again, at the small fee.
    clock.set(NOW + 3 * DAY);
    let waiting = wallet.shared_renewal_waiting(&keys_text).unwrap();
    assert!(waiting.any());
    assert_eq!((waiting.coins.len(), waiting.fee_units), (1, 0));
    let again = wallet
        .start_shared_renewal_again(THIRD, &keys_text, 0)
        .unwrap();
    assert_eq!(again.fee.units(), RENEWAL_RETRY_FEE_UNITS);
    assert_eq!(again.inputs.len(), 1);
    assert_eq!(again.inputs[0].source_tx_id, "NEAR");
    assert_eq!(again.outputs.len(), 1);
    assert_eq!(again.outputs[0].recipient, shared);
    assert_eq!(
        again.outputs[0].amount.units(),
        300_000_000 - RENEWAL_RETRY_FEE_UNITS
    );
    assert_eq!(shared_signatures_made(&again), Some(1));
    // Only begun: one transfer has reached a node so far.
    assert_eq!(posts(&web), 1);
    // A fee of the holder's own choosing stands.
    let dearer = wallet
        .start_shared_renewal_again(THIRD, &keys_text, 700_000)
        .unwrap();
    assert_eq!(dearer.fee.units(), 700_000);

    // Sent by another holder, it is noted with its fee, and three days on
    // twice that fee is proposed.
    let sent = wallet.complete_shared_transfer(KEY, &again).unwrap();
    assert_eq!(
        check_transfer_standalone(&network, &sent),
        Ok(shared.clone())
    );
    assert_eq!(posts(&web), 2);
    clock.set(NOW + 6 * DAY);
    let waiting = wallet.shared_renewal_waiting(&keys_text).unwrap();
    assert_eq!(waiting.fee_units, RENEWAL_RETRY_FEE_UNITS);
    let third_try = wallet
        .start_shared_renewal_again(SECOND, &keys_text, 0)
        .unwrap();
    assert_eq!(third_try.fee.units(), 2 * RENEWAL_RETRY_FEE_UNITS);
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
    let network = Network::named_as_go("devnet").unwrap();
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

/// The menu on a network that has shared addresses, as the test network
/// has from its first block.
fn run_shared_menu(web: &FakeWeb, folder: &std::path::Path, typed: &str) -> String {
    let network = Network {
        shared_addresses_from: Some(1),
        ..Network::named_as_go("devnet").unwrap()
    };
    let now = || NOW;
    let args: Vec<String> = Vec::new();
    let save_miner_address = |_: &str| Ok(());
    let random_bytes = || Some([9u8; 32]);
    let hide_typing = || -> (Box<dyn FnOnce()>, bool) { (Box::new(|| {}), false) };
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
        hide_typing: &hide_typing,
    };
    let mut input = Cursor::new(typed.as_bytes().to_vec());
    let mut screen: Vec<u8> = Vec::new();
    wallet.run(&mut input, &mut screen);
    String::from_utf8(screen).unwrap()
}

/// Three holders, through the menu: one shows a public key, the address is
/// made from three, one begins a transfer and nothing is sent, another is
/// shown what it pays, signs it, and it is sent. On a network without
/// shared addresses the menu is the Go program's, with no such line.
#[test]
fn the_menu_takes_three_holders_from_their_keys_to_a_transfer_sent() {
    use cvn_core::address::{address_of_shared_keys, shared_keys_text};
    use cvn_core::signature::public_key_of;

    const SECOND: &str = "0000000000000000000000000000000000000000000000000000000000000002";
    const THIRD: &str = "0000000000000000000000000000000000000000000000000000000000000003";
    let public: Vec<String> = [KEY, SECOND, THIRD]
        .iter()
        .map(|key| public_key_of(key).unwrap())
        .collect();
    let keys_text = shared_keys_text([&public[0], &public[1], &public[2]]).unwrap();
    let shared = address_of_shared_keys(&keys_text).unwrap();
    let recipient = "CVN_62fc991e5253b2ac41bd8979ee579238e37344ace0c50bda";
    let folder = tempfile::tempdir().unwrap();
    let web = FakeWeb::new(|url| {
        Some(if url.contains("/utxos") {
            answer(
                200,
                "[{\"tx_id\":\"SHARED_COIN\",\"output_index\":0,\"amount\":5000000000,\"sweep_at\":99999}]",
            )
        } else {
            answer(404, "")
        })
    });
    let posts = |web: &FakeWeb| {
        web.asked()
            .into_iter()
            .filter(|asked| asked.method == "POST")
            .count()
    };

    // The Go program's menu, where the network has no shared addresses.
    let plain = run_menu(&web, folder.path(), "7\n");
    assert!(plain.contains("Choose 1-7: "), "{plain}");
    assert!(!plain.contains("Shared address"), "{plain}");

    // A holder shows a public key; the address is made from the three,
    // given in another order than the one they are kept in.
    let shown = run_shared_menu(
        &web,
        folder.path(),
        &format!(
            "7\n1\n{SECOND}\n2\n{}\n{}\n{}\n7\n8\n",
            public[2], public[0], public[1]
        ),
    );
    assert!(
        shown.contains(" 7. Shared address (three keys, any two sign)"),
        "{shown}"
    );
    assert!(shown.contains("Choose 1-8: "), "{shown}");
    assert!(shown.contains(&format!(" {}\n", public[1])), "{shown}");
    assert!(shown.contains(&format!(" {shared}\n")), "{shown}");
    assert!(shown.contains(&format!(" {keys_text}\n")), "{shown}");
    assert!(shown.ends_with("Wallet closed.\n"), "{shown}");
    // No private key is ever shown.
    for key in [KEY, SECOND, THIRD] {
        assert!(!shown.contains(key));
    }

    // The first holder begins: 10 CVN, no fee. Nothing is sent.
    let begun = run_shared_menu(
        &web,
        folder.path(),
        &format!("7\n3\n{keys_text}\n{recipient}\n10\n\n{KEY}\n\ny\n7\n8\n"),
    );
    assert!(
        begun.contains(&format!(" From:   {shared} (shared)")),
        "{begun}"
    );
    assert!(
        begun.contains("✅ Signed by one key. Nothing has been sent."),
        "{begun}"
    );
    assert_eq!(posts(&web), 0);
    let file = std::fs::read_dir(folder.path())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("shared_transfer_")
        })
        .expect("the transfer was written to a file");
    let written = std::fs::read_to_string(&file).unwrap();
    for key in [KEY, SECOND, THIRD] {
        assert!(!written.contains(key));
    }

    // The same holder cannot be the second.
    let same = run_shared_menu(
        &web,
        folder.path(),
        &format!("7\n4\n{}\n{KEY}\ny\n7\n8\n", file.display()),
    );
    assert!(
        same.contains("❌ Not sent: this key has already signed the transfer"),
        "{same}"
    );
    assert_eq!(posts(&web), 0);

    // A file changed on its way pays somebody else: nothing of it is
    // shown and no key is asked for.
    let changed = folder.path().join("changed.json");
    std::fs::write(
        &changed,
        written.replace(
            recipient,
            "CVN_f2a9798145702ab434964ed33c42b5568679a7378702e642",
        ),
    )
    .unwrap();
    let refused = run_shared_menu(&web, folder.path(), "7\n4\nchanged.json\n7\n8\n");
    assert!(
        refused.contains("it was changed after it was signed. Do not sign it."),
        "{refused}"
    );
    assert!(!refused.contains("Private key"), "{refused}");

    // Another holder is shown what it pays, signs, and it is sent. The
    // file is found by its name alone, beside the settings file.
    let name = file.file_name().unwrap().to_string_lossy().into_owned();
    let sent = run_shared_menu(
        &web,
        folder.path(),
        &format!("7\n4\n{name}\n{THIRD}\ny\n7\n8\n"),
    );
    assert!(
        sent.contains(&format!(" To:     {recipient}\n Amount: 10 CVN\n")),
        "{sent}"
    );
    assert!(
        sent.contains(" Change: 40 CVN back to the shared address\n"),
        "{sent}"
    );
    assert!(sent.contains(" Fee:    0 CVN\n"), "{sent}");
    assert!(
        sent.contains(" In all: 50 CVN, from 1 coin(s) of the shared address\n"),
        "{sent}"
    );
    assert!(sent.contains("✅ Sent. Transfer ID: TX_"), "{sent}");
    assert_eq!(posts(&web), 1);

    // Answering no sends nothing.
    let declined = run_shared_menu(
        &web,
        folder.path(),
        &format!("7\n4\n{name}\n{SECOND}\nn\n7\n8\n"),
    );
    assert!(declined.contains("Nothing was sent."), "{declined}");
    assert_eq!(posts(&web), 1);
}

/// Through the menu: one holder begins combining the coins of a shared
/// Through the menu: a transfer from a shared address that gives to
/// another address too, and a renewal this wallet sent four days ago,
/// with no fee and not gone through, begun again with a fee.
#[test]
fn the_menu_gives_from_a_shared_address_and_begins_a_renewal_again() {
    use cvn_core::address::{address_of_shared_keys, shared_keys_text};
    use cvn_core::signature::public_key_of;
    use cvn_core::wallet::build_shared_renewal;

    const SECOND: &str = "0000000000000000000000000000000000000000000000000000000000000002";
    const THIRD: &str = "0000000000000000000000000000000000000000000000000000000000000003";
    let public: Vec<String> = [KEY, SECOND, THIRD]
        .iter()
        .map(|key| public_key_of(key).unwrap())
        .collect();
    let keys_text = shared_keys_text([&public[0], &public[1], &public[2]]).unwrap();
    let shared = address_of_shared_keys(&keys_text).unwrap();
    let recipient = "CVN_62fc991e5253b2ac41bd8979ee579238e37344ace0c50bda";
    let folder = tempfile::tempdir().unwrap();
    let web = FakeWeb::new(|url| {
        Some(if url.contains("/utxos") {
            answer(
                200,
                "[{\"tx_id\":\"NEAR\",\"output_index\":0,\"amount\":5000000000,\"sweep_at\":6242}]",
            )
        } else if url.contains("/block") {
            answer(200, "{\"current_height\": 4242}")
        } else {
            answer(404, "")
        })
    });
    let posts = |web: &FakeWeb| {
        web.asked()
            .into_iter()
            .filter(|asked| asked.method == "POST")
            .count()
    };
    let files = |folder: &std::path::Path| -> Vec<std::path::PathBuf> {
        let mut found: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                (path.file_name().unwrap().to_string_lossy()).starts_with("shared_transfer_")
            })
            .collect();
        found.sort();
        found
    };

    // 10 to the recipient and a tenth of that given, asked after the key.
    let given = run_shared_menu(
        &web,
        folder.path(),
        &format!("7\n3\n{keys_text}\n{recipient}\n10\n\n{KEY}\n{ADDRESS}\n10%\ny\n7\n8\n"),
    );
    assert!(
        given.contains(&format!(" Gift:   1 CVN to {ADDRESS}")),
        "{given}"
    );
    // The third round of outside review, part R10, F-07: with a gift the
    // holder is told what leaves the shared address in all before they
    // sign, as the sender of an ordinary transfer is.
    assert!(
        given.contains(" In all: 11 CVN leaves the shared address (and change of less than "),
        "{given}"
    );
    assert!(
        given.contains("✅ Signed by one key. Nothing has been sent."),
        "{given}"
    );
    let begun = files(folder.path());
    assert_eq!(begun.len(), 1);
    let written = std::fs::read_to_string(&begun[0]).unwrap();
    assert!(written.contains(ADDRESS), "{written}");
    assert!(written.contains(recipient), "{written}");
    // The second holder is shown the gift as a payment.
    let shown = run_shared_menu(
        &web,
        folder.path(),
        &format!("7\n4\n{}\n{SECOND}\nn\n7\n8\n", begun[0].display()),
    );
    assert!(shown.contains(&format!("To:     {ADDRESS}")), "{shown}");
    assert!(shown.contains("Amount: 1 CVN"), "{shown}");
    std::fs::remove_file(&begun[0]).unwrap();
    // A gift to the shared address itself is none, and nothing is signed.
    let own = run_shared_menu(
        &web,
        folder.path(),
        &format!("7\n3\n{keys_text}\n{recipient}\n10\n\n{KEY}\n{shared}\n7\n8\n"),
    );
    assert!(own.contains("Nothing was signed."), "{own}");
    assert!(files(folder.path()).is_empty());

    // With no note of a renewal, the renew line asks nothing of a second
    // try.
    let none = run_shared_menu(
        &web,
        folder.path(),
        &format!("7\n6\n{keys_text}\n\n\n{THIRD}\nn\n7\n8\n"),
    );
    assert!(!none.contains("has not gone through"), "{none}");

    // A renewal with no fee that this wallet sent four days ago.
    let network = Network {
        shared_addresses_from: Some(1),
        ..Network::named_as_go("devnet").unwrap()
    };
    let coin = SpendableCoin {
        tx_id: "NEAR".to_string(),
        index: 0,
        amount: Amount::from_units(5_000_000_000),
        held_units: 0,
        sweep_at: 6242,
    };
    let earlier = build_shared_renewal(&network, &keys_text, 0, &[coin], NOW - 4 * DAY).unwrap();
    RenewalRecord::in_folder(folder.path())
        .note_sent(&shared, &[earlier], 0, NOW - 4 * DAY)
        .unwrap();

    // Left as it is with n; begun again at the proposed fee with Enter.
    let left = run_shared_menu(
        &web,
        folder.path(),
        &format!("7\n6\n{keys_text}\nn\n\n\n{THIRD}\nn\n7\n8\n"),
    );
    assert!(
        left.contains("A renewal of 1 coin(s) sent 4 days ago"),
        "{left}"
    );
    assert!(left.contains(" Left as it is."), "{left}");
    assert!(files(folder.path()).is_empty());
    let again = run_shared_menu(
        &web,
        folder.path(),
        &format!("7\n6\n{keys_text}\n\n{THIRD}\ny\n7\n8\n"),
    );
    assert!(
        again.contains(" Pays nobody: 49.999 CVN comes back to the shared address as one new coin"),
        "{again}"
    );
    assert!(again.contains(" Fee:    0.001 CVN"), "{again}");
    assert!(
        again.contains("✅ Signed by one key. Nothing has been sent."),
        "{again}"
    );
    assert_eq!(files(folder.path()).len(), 1);
    // A second try with no fee is not one.
    let free = run_shared_menu(
        &web,
        folder.path(),
        &format!("7\n6\n{keys_text}\n0\n7\n8\n"),
    );
    assert!(free.contains("Nothing was signed"), "{free}");
    assert_eq!(files(folder.path()).len(), 1);
    assert_eq!(posts(&web), 0);
}

/// address and another sends it; one begins renewing and nothing is sent.
#[test]
fn the_menu_combines_and_renews_the_coins_of_a_shared_address() {
    use cvn_core::address::{address_of_shared_keys, shared_keys_text};
    use cvn_core::signature::public_key_of;

    const SECOND: &str = "0000000000000000000000000000000000000000000000000000000000000002";
    const THIRD: &str = "0000000000000000000000000000000000000000000000000000000000000003";
    let public: Vec<String> = [KEY, SECOND, THIRD]
        .iter()
        .map(|key| public_key_of(key).unwrap())
        .collect();
    let keys_text = shared_keys_text([&public[0], &public[1], &public[2]]).unwrap();
    let shared = address_of_shared_keys(&keys_text).unwrap();
    let folder = tempfile::tempdir().unwrap();
    let web = FakeWeb::new(|url| {
        Some(if url.contains("/utxos") {
            answer(
                200,
                "[{\"tx_id\":\"NEAR\",\"output_index\":0,\"amount\":300000000,\"sweep_at\":6242},\
                  {\"tx_id\":\"FAR\",\"output_index\":1,\"amount\":300000000,\"sweep_at\":994242}]",
            )
        } else if url.contains("/block") {
            answer(200, "{\"current_height\": 4242}")
        } else {
            answer(404, "")
        })
    });
    let posted = |web: &FakeWeb| -> Vec<String> {
        web.asked()
            .into_iter()
            .filter(|asked| asked.method == "POST")
            .map(|asked| asked.url)
            .collect()
    };
    let files = |folder: &std::path::Path| -> Vec<std::path::PathBuf> {
        let mut found: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| {
                (path.file_name().unwrap().to_string_lossy()).starts_with("shared_transfer_")
            })
            .collect();
        found.sort();
        found
    };

    let menu = run_shared_menu(&web, folder.path(), "7\n7\n8\n");
    assert!(
        menu.contains(" 5. Combine the coins of a shared address into one (first signature)"),
        "{menu}"
    );
    assert!(
        menu.contains(" 6. Renew the coins of a shared address (first signature)"),
        "{menu}"
    );

    // Combining, with a fee of 0.001: both coins come back as one.
    let begun = run_shared_menu(
        &web,
        folder.path(),
        &format!("7\n5\n{keys_text}\n0.001\n{KEY}\ny\n7\n8\n"),
    );
    assert!(
        begun.contains(&format!(" From:   {shared} (shared)")),
        "{begun}"
    );
    assert!(
        begun.contains(" Pays nobody: 5.999 CVN comes back to the shared address as one new coin"),
        "{begun}"
    );
    assert!(
        begun.contains("from 2 coin(s) of the shared address"),
        "{begun}"
    );
    assert!(
        begun.contains("✅ Signed by one key. Nothing has been sent."),
        "{begun}"
    );
    assert!(posted(&web).is_empty());
    let combine = files(folder.path());
    assert_eq!(combine.len(), 1);
    assert!(!begun.contains(KEY));

    // Another holder is shown the same and sends it.
    let sent = run_shared_menu(
        &web,
        folder.path(),
        &format!("7\n4\n{}\n{SECOND}\ny\n7\n8\n", combine[0].display()),
    );
    assert!(
        sent.contains("Pays nobody: 5.999 CVN comes back to the shared address as one new coin"),
        "{sent}"
    );
    assert_eq!(posted(&web).len(), 1);
    std::fs::remove_file(&combine[0]).unwrap();

    // Renewing: only the coin near its date, unless every coin is asked.
    let near = run_shared_menu(
        &web,
        folder.path(),
        &format!("7\n6\n{keys_text}\n\n\n{THIRD}\ny\n7\n8\n"),
    );
    assert!(
        near.contains(" Pays nobody: 3 CVN comes back to the shared address as one new coin"),
        "{near}"
    );
    assert!(
        near.contains("from 1 coin(s) of the shared address"),
        "{near}"
    );
    assert!(near.contains("The wallet that sends it notes it"), "{near}");
    let every = run_shared_menu(
        &web,
        folder.path(),
        &format!("7\n6\n{keys_text}\na\n\n{THIRD}\ny\n7\n8\n"),
    );
    assert!(
        every.contains("from 2 coin(s) of the shared address"),
        "{every}"
    );
    assert_eq!(files(folder.path()).len(), 2);
    // Neither was sent, and saying no signs nothing.
    assert_eq!(posted(&web).len(), 1);
    let no = run_shared_menu(
        &web,
        folder.path(),
        &format!("7\n5\n{keys_text}\n\n{THIRD}\nn\n7\n8\n"),
    );
    assert!(no.contains("Nothing was signed."), "{no}");
    assert_eq!(files(folder.path()).len(), 2);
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
    let network = Network::named_as_go("devnet").unwrap();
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

// ---------------------------------------------------------------------------
// More than one saved key
// ---------------------------------------------------------------------------
//
// Go: `wallet_key.json` holds one key, and saving another puts it in the
// place of the first. Here the file holds as many as its owner saves, each
// under a password of its own (`PARITY.md`, "More than one saved key"), so
// no script of the Go answer file comes here but one, which `menu_answers.rs`
// names.

/// A second key made for the tests, which holds nothing, and its address.
const SECOND_KEY: &str = "0000000000000000000000000000000000000000000000000000000000000002";

fn address_of(key: &str) -> String {
    let public_key = cvn_core::signature::public_key_of(key).unwrap();
    cvn_core::address::address_of_public_key(&public_key)
        .unwrap()
        .trim()
        .to_string()
}

fn dice() -> Option<[u8; 32]> {
    Some([9u8; 32])
}

/// A key file in a folder with few rounds, so that a test does not wait.
fn quick_keys(folder: &std::path::Path) -> KeyFile<'static> {
    KeyFile {
        rounds: 2,
        ..KeyFile::in_folder(folder, &PasswordLock)
    }
}

#[test]
fn a_second_key_is_added_and_each_password_opens_its_own() {
    let folder = tempfile::tempdir().unwrap();
    let keys = quick_keys(folder.path());
    let second = address_of(SECOND_KEY);

    assert_eq!(keys.save(KEY, b"first password", &dice).unwrap(), ADDRESS);
    let one_key = std::fs::read(&keys.path).unwrap();
    // One key: the file is the Go program's, and holds no list.
    assert!(!String::from_utf8_lossy(&one_key).contains("more_keys"));

    assert_eq!(
        keys.save(SECOND_KEY, b"second password", &dice).unwrap(),
        second
    );
    assert_eq!(keys.addresses(), [ADDRESS.to_string(), second.clone()]);
    // The first key is still what the Go program reads from the file.
    assert_eq!(keys.address().as_deref(), Some(ADDRESS));
    let two_keys = String::from_utf8(std::fs::read(&keys.path).unwrap()).unwrap();
    assert!(
        two_keys.starts_with(String::from_utf8_lossy(&one_key).trim_end_matches("\n}\n")),
        "the first key was written again otherwise:\n{two_keys}"
    );
    assert!(serde_json::from_str::<serde_json::Value>(&two_keys).is_ok());

    let (first_opened, _) = keys.signing_key_from(b"first password").unwrap();
    let (second_opened, _) = keys.signing_key_from(b"second password").unwrap();
    assert_eq!(first_opened, KEY);
    assert_eq!(second_opened, SECOND_KEY);
    // A password of neither is a wrong password, and a key or words typed
    // are taken as before.
    assert_eq!(
        keys.signing_key_from(b"neither password"),
        Err(cvn_core::recovery::RecoveryError::WrongPassword)
    );
    assert_eq!(
        keys.signing_key_from(SECOND_KEY.as_bytes()).unwrap().0,
        SECOND_KEY
    );
    let words = cvn_core::recovery::recovery_words_from_key(KEY).unwrap();
    assert_eq!(keys.signing_key_from(words.as_bytes()).unwrap().0, KEY);
}

#[test]
fn a_password_that_opens_another_address_is_refused_and_nothing_is_written() {
    let folder = tempfile::tempdir().unwrap();
    let keys = quick_keys(folder.path());
    keys.save(KEY, b"one password", &dice).unwrap();
    let before = std::fs::read(&keys.path).unwrap();

    let refused = keys.save(SECOND_KEY, b"one password", &dice).unwrap_err();
    assert!(
        refused.contains(&format!("already opens the key saved here for {ADDRESS}")),
        "{refused}"
    );
    assert_eq!(std::fs::read(&keys.path).unwrap(), before);
    // The same address under the same password is the key saved again, and
    // is taken: one key still.
    keys.save(KEY, b"one password", &dice).unwrap();
    assert_eq!(keys.addresses(), [ADDRESS.to_string()]);
}

#[test]
fn a_key_saved_again_for_its_address_takes_its_own_place_and_no_other() {
    let folder = tempfile::tempdir().unwrap();
    let keys = quick_keys(folder.path());
    let second = address_of(SECOND_KEY);
    keys.save(KEY, b"first password", &dice).unwrap();
    keys.save(SECOND_KEY, b"second password", &dice).unwrap();

    keys.save(KEY, b"a newer password", &dice).unwrap();
    assert_eq!(keys.addresses(), [ADDRESS.to_string(), second]);
    assert_eq!(keys.signing_key_from(b"a newer password").unwrap().0, KEY);
    assert_eq!(
        keys.signing_key_from(b"first password"),
        Err(cvn_core::recovery::RecoveryError::WrongPassword)
    );
    assert_eq!(
        keys.signing_key_from(b"second password").unwrap().0,
        SECOND_KEY
    );
}

#[test]
fn one_saved_key_is_removed_and_the_others_stay_and_the_file_goes_with_the_last() {
    let folder = tempfile::tempdir().unwrap();
    let keys = quick_keys(folder.path());
    let second = address_of(SECOND_KEY);
    keys.save(KEY, b"first password", &dice).unwrap();
    keys.save(SECOND_KEY, b"second password", &dice).unwrap();

    assert!(!keys.remove_one("CVN_nobody").unwrap());
    assert_eq!(keys.addresses().len(), 2);

    // The first is removed: the second becomes the file's one key, written
    // as the Go program writes a file of one.
    assert!(keys.remove_one(ADDRESS).unwrap());
    assert_eq!(keys.addresses(), std::slice::from_ref(&second));
    let left = String::from_utf8(std::fs::read(&keys.path).unwrap()).unwrap();
    assert!(!left.contains("more_keys"), "{left}");
    assert_eq!(
        keys.signing_key_from(b"second password").unwrap().0,
        SECOND_KEY
    );
    assert_eq!(
        keys.signing_key_from(b"first password"),
        Err(cvn_core::recovery::RecoveryError::WrongPassword)
    );

    assert!(keys.remove_one(&second).unwrap());
    assert!(!keys.path.exists());
}

#[test]
fn the_file_holds_sixteen_keys_and_not_one_more() {
    let folder = tempfile::tempdir().unwrap();
    let keys = quick_keys(folder.path());
    for number in 1..=16u8 {
        let key = format!("{:064x}", u32::from(number) + 100);
        keys.save(&key, format!("password {number}").as_bytes(), &dice)
            .unwrap();
    }
    assert_eq!(keys.addresses().len(), 16);
    let refused = keys
        .save(SECOND_KEY, b"one more password", &dice)
        .unwrap_err();
    assert!(refused.contains("holds no more"), "{refused}");
    assert_eq!(keys.addresses().len(), 16);
    // A file written by hand with more is read for sixteen.
    let text = String::from_utf8(std::fs::read(&keys.path).unwrap()).unwrap();
    let mut file: serde_json::Value = serde_json::from_str(&text).unwrap();
    let more = file["more_keys"].as_array_mut().unwrap();
    let extra = more[0].clone();
    more.extend(std::iter::repeat_n(extra, 40));
    std::fs::write(&keys.path, file.to_string()).unwrap();
    assert_eq!(keys.addresses().len(), 16);
}

// ---------------------------------------------------------------------------
// The outside review, round 2, part 4, F-03 and F-08: a key file that
// somebody else wrote, or that is damaged.
// ---------------------------------------------------------------------------

/// A lock that opens nothing and counts the rounds it was asked to work
/// through.
struct CountingLock(std::cell::Cell<i64>);

impl cvn_core::recovery::KeyLock for CountingLock {
    fn seal(
        &self,
        password: &[u8],
        salt: &[u8],
        rounds: i64,
        nonce: &[u8],
        key: &[u8],
        address: &str,
    ) -> Option<Vec<u8>> {
        PasswordLock.seal(password, salt, rounds, nonce, key, address)
    }

    fn open(
        &self,
        _password: &[u8],
        _salt: &[u8],
        rounds: i64,
        _nonce: &[u8],
        _locked: &[u8],
        _address: &str,
    ) -> Option<Vec<u8>> {
        self.0.set(self.0.get() + rounds);
        None
    }
}

/// Sixteen keys in a folder's file, each said to need `rounds` rounds.
fn sixteen_keys_of(folder: &std::path::Path, rounds: i64) {
    let keys = quick_keys(folder);
    for number in 1..=16u8 {
        let key = format!("{:064x}", u32::from(number) + 100);
        keys.save(&key, format!("password {number}").as_bytes(), &dice)
            .unwrap();
    }
    let text = String::from_utf8(std::fs::read(&keys.path).unwrap()).unwrap();
    let mut file: serde_json::Value = serde_json::from_str(&text).unwrap();
    file["rounds"] = rounds.into();
    for another in file["more_keys"].as_array_mut().unwrap() {
        another["rounds"] = rounds.into();
    }
    std::fs::write(&keys.path, file.to_string()).unwrap();
}

// Go: one key, and `openSavedKey` refuses more than 50,000,000 rounds, so a
// file can keep the wallet busy for that many and no more. Sixteen keys of
// that many each would be sixteen times that.
#[test]
fn a_file_of_many_keys_keeps_the_wallet_no_busier_than_a_file_of_one_can() {
    let folder = tempfile::tempdir().unwrap();
    sixteen_keys_of(folder.path(), 50_000_000);
    let lock = CountingLock(std::cell::Cell::new(0));
    let keys = KeyFile {
        lock: &lock,
        ..quick_keys(folder.path())
    };

    assert!(keys.signing_key_from(b"some password").is_err());
    assert!(
        lock.0.get() <= 50_000_000,
        "a wrong password cost {} rounds",
        lock.0.get()
    );

    lock.0.set(0);
    let _ = keys.save(SECOND_KEY, b"another password", &dice);
    assert!(
        lock.0.get() <= 50_000_000,
        "saving a key cost {} rounds",
        lock.0.get()
    );

    // Sixteen keys as the program saves them are all tried.
    let folder = tempfile::tempdir().unwrap();
    sixteen_keys_of(folder.path(), 600_000);
    let keys = KeyFile {
        lock: &lock,
        ..quick_keys(folder.path())
    };
    lock.0.set(0);
    assert!(keys.signing_key_from(b"some password").is_err());
    assert_eq!(lock.0.get(), 16 * 600_000);
}

#[test]
fn a_file_too_large_to_be_a_key_file_is_not_read() {
    let folder = tempfile::tempdir().unwrap();
    let keys = quick_keys(folder.path());
    keys.save(KEY, b"first password", &dice).unwrap();
    let text = String::from_utf8(std::fs::read(&keys.path).unwrap()).unwrap();
    let mut file: serde_json::Value = serde_json::from_str(&text).unwrap();

    // Just within the size, it is read.
    file["about"] = "a".repeat(60 * 1024).into();
    std::fs::write(&keys.path, file.to_string()).unwrap();
    assert_eq!(keys.addresses(), [ADDRESS.to_string()]);

    file["about"] = "a".repeat(70 * 1024).into();
    std::fs::write(&keys.path, file.to_string()).unwrap();
    assert!(keys.addresses().is_empty());
    assert!(keys.signing_key_from(b"first password").is_err());
}

#[test]
fn a_key_saved_again_leaves_no_other_entry_for_its_address() {
    let folder = tempfile::tempdir().unwrap();
    let keys = quick_keys(folder.path());
    let second = address_of(SECOND_KEY);
    keys.save(KEY, b"the old password", &dice).unwrap();
    keys.save(SECOND_KEY, b"second password", &dice).unwrap();
    // Somebody writes the first key into the list a second time.
    let text = String::from_utf8(std::fs::read(&keys.path).unwrap()).unwrap();
    let mut file: serde_json::Value = serde_json::from_str(&text).unwrap();
    let mut again = file.clone();
    again.as_object_mut().unwrap().remove("more_keys");
    file["more_keys"].as_array_mut().unwrap().push(again);
    std::fs::write(&keys.path, file.to_string()).unwrap();
    assert_eq!(keys.addresses().len(), 3);

    keys.save(KEY, b"the new password", &dice).unwrap();
    assert_eq!(keys.addresses(), [ADDRESS.to_string(), second]);
    assert_eq!(keys.signing_key_from(b"the new password").unwrap().0, KEY);
    assert_eq!(
        keys.signing_key_from(b"the old password"),
        Err(cvn_core::recovery::RecoveryError::WrongPassword)
    );
}

#[test]
fn a_damaged_file_is_set_aside_and_not_written_over() {
    let folder = tempfile::tempdir().unwrap();
    let keys = quick_keys(folder.path());
    let aside = |ending: &str| folder.path().join(format!("wallet_key.json{ending}"));

    std::fs::write(&keys.path, b"{ \"address\": \"CVN_once_a_key\", \"locked").unwrap();
    assert_eq!(keys.save(KEY, b"first password", &dice).unwrap(), ADDRESS);
    assert_eq!(keys.addresses(), [ADDRESS.to_string()]);
    assert_eq!(
        std::fs::read(aside(".unreadable")).unwrap(),
        b"{ \"address\": \"CVN_once_a_key\", \"locked"
    );

    // A second damaged file does not take the place of the first set aside.
    std::fs::write(&keys.path, b"damaged again").unwrap();
    keys.save(KEY, b"first password", &dice).unwrap();
    assert_eq!(
        std::fs::read(aside(".unreadable")).unwrap(),
        b"{ \"address\": \"CVN_once_a_key\", \"locked"
    );
    assert_eq!(
        std::fs::read(aside(".unreadable.1")).unwrap(),
        b"damaged again"
    );

    // What is refused sets nothing aside: the file stays as it was found.
    std::fs::write(&keys.path, b"damaged a third time").unwrap();
    assert!(keys.save(KEY, b"short", &dice).is_err());
    assert_eq!(std::fs::read(&keys.path).unwrap(), b"damaged a third time");
    assert!(!aside(".unreadable.2").exists());
}

// Go: `readSecretLine` and `signingKeyFrom` both take what was typed
// without the blank space at its ends, so the menu never saves a password
// with any. Saved from elsewhere with some, a key would not open again.
#[test]
fn a_password_is_saved_as_it_will_be_tried() {
    let folder = tempfile::tempdir().unwrap();
    let keys = quick_keys(folder.path());
    keys.save(KEY, b"  a spaced password \n", &dice).unwrap();
    assert_eq!(
        keys.signing_key_from(b"  a spaced password \n").unwrap().0,
        KEY
    );
    assert_eq!(keys.signing_key_from(b"a spaced password").unwrap().0, KEY);
    // Eight characters are counted without the blank space as well.
    assert!(keys.save(SECOND_KEY, b"    seven77    ", &dice).is_err());
    assert_eq!(keys.addresses(), [ADDRESS.to_string()]);
}

// The file is written under another name and then put in place, so that a
// failure half-way leaves the keys already saved whole.
#[test]
fn a_write_that_fails_leaves_the_saved_keys_whole() {
    let folder = tempfile::tempdir().unwrap();
    let keys = quick_keys(folder.path());
    keys.save(KEY, b"first password", &dice).unwrap();
    let before = std::fs::read(&keys.path).unwrap();
    // The name the file is written under first cannot be written to.
    let writing = folder.path().join("wallet_key.json.writing");
    std::fs::create_dir(&writing).unwrap();

    assert!(keys.save(SECOND_KEY, b"second password", &dice).is_err());
    assert_eq!(std::fs::read(&keys.path).unwrap(), before);
    assert!(keys.remove_one(ADDRESS).is_ok());

    std::fs::remove_dir(&writing).unwrap();
    keys.save(SECOND_KEY, b"second password", &dice).unwrap();
    assert!(!writing.exists());
}

/// What is typed, and then a terminal that breaks.
struct BreaksAfter(Cursor<Vec<u8>>);

impl std::io::Read for BreaksAfter {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(into)
    }
}

impl std::io::BufRead for BreaksAfter {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        if self.0.position() as usize >= self.0.get_ref().len() {
            panic!("the terminal broke");
        }
        self.0.fill_buf()
    }

    fn consume(&mut self, read: usize) {
        self.0.consume(read)
    }
}

// Part 4, F-08: the terminal is put back however the reading ends.
#[test]
fn the_terminal_is_put_back_when_the_reading_breaks() {
    let folder = tempfile::tempdir().unwrap();
    let web = FakeWeb::new(healthy_node);
    let put_back = Rc::new(std::cell::Cell::new(0));
    let hide_typing = {
        let put_back = Rc::clone(&put_back);
        move || -> (Box<dyn FnOnce()>, bool) {
            let put_back = Rc::clone(&put_back);
            (Box::new(move || put_back.set(put_back.get() + 1)), true)
        }
    };
    let network = Network::named_as_go("devnet").unwrap();
    let now = || NOW;
    let args: Vec<String> = Vec::new();
    let save_miner_address = |_: &str| Ok(());
    let random_bytes = || Some([9u8; 32]);
    let wallet = TextWallet {
        wallet: Wallet {
            network: &network,
            nodes: nodes(&web, &["local"]),
            record: RenewalRecord::in_folder(folder.path()),
            now: &now,
        },
        keys: KeyFile::in_folder(folder.path(), &PasswordLock),
        args: &args,
        status_url: "http://local/status".to_string(),
        settings_file: folder.path().join("miner_config.json"),
        save_miner_address: &save_miner_address,
        random_bytes: &random_bytes,
        east_of_utc: 0,
        hide_typing: &hide_typing,
    };
    // The keys menu, then its words: the key is asked for unseen, and the
    // terminal breaks there.
    let mut input = BreaksAfter(Cursor::new(b"6\na\n".to_vec()));
    let mut screen: Vec<u8> = Vec::new();
    let broke = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        wallet.run(&mut input, &mut screen);
    }));
    assert!(broke.is_err());
    assert_eq!(put_back.get(), 1);
}

#[test]
fn a_file_with_a_list_that_is_no_list_of_keys_is_read_for_its_first_key() {
    let folder = tempfile::tempdir().unwrap();
    let keys = quick_keys(folder.path());
    keys.save(KEY, b"first password", &dice).unwrap();
    let text = String::from_utf8(std::fs::read(&keys.path).unwrap()).unwrap();
    for more in [
        "7",
        "null",
        "\"text\"",
        "{}",
        "[]",
        "[7, null, \"text\", [], {}]",
        "[{\"address\": \"CVN_x\", \"more_keys\": [{\"locked_key\": \"00\"}]}]",
    ] {
        let mut file: serde_json::Value = serde_json::from_str(&text).unwrap();
        file["more_keys"] = serde_json::from_str(more).unwrap();
        std::fs::write(&keys.path, file.to_string()).unwrap();
        assert_eq!(keys.addresses(), [ADDRESS.to_string()], "more_keys: {more}");
        assert_eq!(
            keys.signing_key_from(b"first password").unwrap().0,
            KEY,
            "more_keys: {more}"
        );
    }
}

#[test]
fn the_menu_lists_several_saved_keys_and_removes_the_one_chosen() {
    let folder = tempfile::tempdir().unwrap();
    let web = FakeWeb::new(healthy_node);
    let keys = KeyFile::in_folder(folder.path(), &PasswordLock);
    let second = address_of(SECOND_KEY);

    // Two keys are saved through the menu, each under its own password.
    let printed = run_menu(
        &web,
        folder.path(),
        &format!(
            "6\nc\n{KEY}\nfirst password\nfirst password\n6\nc\n{SECOND_KEY}\nsecond password\nsecond password\n6\nx\n7\n"
        ),
    );
    assert_eq!(keys.addresses(), [ADDRESS.to_string(), second.clone()]);
    assert_eq!(
        printed
            .matches("   2 keys are saved here now. The password you type picks the key: each has its own.\n")
            .count(),
        1,
        "{printed}"
    );
    assert!(
        printed.contains(&format!(
            " 2 keys are saved on this computer (in wallet_key.json), each under its own password:\n   1. {ADDRESS}\n   2. {second}\n"
        )),
        "{printed}"
    );

    // A password already used for the other address is refused.
    let printed = run_menu(
        &web,
        folder.path(),
        &format!("6\nc\n{SECOND_KEY}\nfirst password\nfirst password\n7\n"),
    );
    assert!(
        printed.contains(&format!(
            "❌ that password already opens the key saved here for {ADDRESS}. Choose another: a password stands for one key. Nothing was saved.\n"
        )),
        "{printed}"
    );

    // What is no number of a saved key removes nothing, nor does a no.
    for typed in [
        "6\nd\n3\n7\n",
        "6\nd\n0\n7\n",
        "6\nd\n\n7\n",
        "6\nd\n2\nn\n7\n",
        "6\nd\nall\nn\n7\n",
    ] {
        run_menu(&web, folder.path(), typed);
        assert_eq!(keys.addresses().len(), 2, "typed {typed:?}");
    }

    // The second is removed by its number, and the first stays.
    let printed = run_menu(&web, folder.path(), "6\nd\n2\ny\n6\nx\n7\n");
    assert!(
        printed.contains(&format!(
            "Remove the saved key of {second}? Make sure you have its recovery words on paper first. (y/n): ✅ The saved key of {second} was removed from this computer.\n"
        )),
        "{printed}"
    );
    assert!(
        printed.contains(&format!(
            " A key is saved on this computer for {ADDRESS} (in wallet_key.json).\n"
        )),
        "{printed}"
    );
    assert_eq!(keys.addresses(), [ADDRESS.to_string()]);
    assert_eq!(keys.signing_key_from(b"first password").unwrap().0, KEY);

    // And all of several go together when that is asked for.
    run_menu(
        &web,
        folder.path(),
        &format!("6\nc\n{SECOND_KEY}\nsecond password\nsecond password\n6\nd\nALL\ny\n7\n"),
    );
    assert!(!keys.path.exists());
}

#[test]
fn a_damaged_first_key_does_not_shut_the_others_and_a_wrong_password_is_called_one() {
    let folder = tempfile::tempdir().unwrap();
    let keys = quick_keys(folder.path());
    keys.save(KEY, b"first password", &dice).unwrap();
    keys.save(SECOND_KEY, b"second password", &dice).unwrap();
    let text = String::from_utf8(std::fs::read(&keys.path).unwrap()).unwrap();
    let mut file: serde_json::Value = serde_json::from_str(&text).unwrap();
    file["nonce"] = "not hex".into();
    std::fs::write(&keys.path, file.to_string()).unwrap();

    // The second key still opens with its password.
    assert_eq!(
        keys.signing_key_from(b"second password").unwrap().0,
        SECOND_KEY
    );
    // A password that opens neither is a wrong password: that is why the
    // second stayed shut, whatever is wrong with the first.
    assert_eq!(
        keys.signing_key_from(b"neither password"),
        Err(cvn_core::recovery::RecoveryError::WrongPassword)
    );
    // With the damaged key alone in the file, the damage is what is said,
    // as the Go program says it.
    keys.remove_one(&address_of(SECOND_KEY)).unwrap();
    assert_eq!(
        keys.signing_key_from(b"neither password"),
        Err(cvn_core::recovery::RecoveryError::Damaged)
    );
}

// ---------------------------------------------------------------------------
// A node that lies (the second outside review, part 4, F-01 and F-06)
// ---------------------------------------------------------------------------

/// A node that says one thing of an address's coins the first time it is
/// asked and another every time after, at a height of 4242.
fn node_that_changes_its_coins(first: Vec<u8>, later: Vec<u8>) -> FakeWeb {
    let asked = std::sync::atomic::AtomicUsize::new(0);
    FakeWeb::new(move |url| {
        let path = url.strip_prefix("http://local")?;
        Some(if path.starts_with("/block") {
            answer(200, "{\"current_height\": 4242}")
        } else if path.starts_with("/utxos") {
            if asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                answer(200, first.clone())
            } else {
                answer(200, later.clone())
            }
        } else {
            answer(404, "")
        })
    })
}

/// How many transfers were handed to a node.
fn handed_in(web: &FakeWeb) -> usize {
    web.asked()
        .iter()
        .filter(|asked| asked.method == "POST")
        .count()
}

// The wallet shows what it is about to do and what it will cost, and asks.
// What it then signs is what it showed. The Go wallet asks the node for
// the coins again after the yes (`CombineCoinsFromWallet` after
// `textWalletCombine`'s own `FetchSpendableCoinsOverHTTP`), and signs
// whatever the node says the second time: a node that lies can have up to
// 25 transfers signed, each with the fee, where one was agreed to.
#[test]
fn combining_signs_the_transfers_that_were_shown_and_agreed_to_and_no_more() {
    let folder = tempfile::tempdir().unwrap();
    let web = node_that_changes_its_coins(coin_list_of(2), coin_list_of(400));
    let printed = run_menu(&web, folder.path(), &format!("3\n{KEY}\n0.01\ny\n7\n"));
    assert!(
        printed.contains(" Transfers:     1, each back to this same address"),
        "{printed}"
    );
    assert!(printed.contains(" Total fee:     0.01 CVN"), "{printed}");
    assert_eq!(handed_in(&web), 1, "{printed}");
    assert!(printed.contains("\u{2705} Combined 2 coins"), "{printed}");
}

// Go: `RenewCoinsFromWallet` after `textWalletRenew`'s own fetch, the same.
#[test]
fn renewing_signs_the_transfers_that_were_shown_and_agreed_to_and_no_more() {
    let folder = tempfile::tempdir().unwrap();
    let web = node_that_changes_its_coins(coin_list_of(1), coin_list_of(400));
    let printed = run_menu(&web, folder.path(), &format!("4\n{KEY}\n0.01\ny\n7\n"));
    assert!(printed.contains(" Coins to renew:  1 of 1"), "{printed}");
    assert!(
        printed.contains(" Transfers:       1, each back to this same address as one new coin"),
        "{printed}"
    );
    assert!(printed.contains(" Total fee:       0.01 CVN"), "{printed}");
    assert_eq!(handed_in(&web), 1, "{printed}");
}

// Go: `RenewAgainFromWallet` after `textWalletRenewAgain`, the same. The
// renewal noted here was of 400 coins; the node shows one of them still
// unspent when the owner is asked, and all 400 after the yes.
#[test]
fn a_second_try_signs_the_transfers_that_were_shown_and_agreed_to_and_no_more() {
    let folder = tempfile::tempdir().unwrap();
    RenewalRecord::in_folder(folder.path())
        .save(vec![RenewalNote {
            address: ADDRESS.to_string(),
            sent: NOW - 4 * DAY,
            fee_units: 0,
            coins: (0..400).map(|at| format!("C{at}_0")).collect(),
        }])
        .unwrap();
    let web = node_that_changes_its_coins(coin_list_of(1), coin_list_of(400));
    let printed = run_menu(&web, folder.path(), &format!("4\n{KEY}\n\ny\n7\n"));
    assert!(printed.contains(" Coins to send again: 1"), "{printed}");
    assert!(
        printed.contains(" Transfers:           1, each back to this same address as one new coin"),
        "{printed}"
    );
    assert!(
        printed.contains(" Total fee:           0.001 CVN"),
        "{printed}"
    );
    assert_eq!(handed_in(&web), 1, "{printed}");
}

// Go: `RenewCoinsSubmit` in `app.go` answers the question from one fetch
// and, called with "again", has `RenewAgainFromWallet` fetch once more.
#[test]
fn a_yes_in_the_window_sends_again_what_the_question_was_about_and_no_more() {
    let folder = tempfile::tempdir().unwrap();
    RenewalRecord::in_folder(folder.path())
        .save(vec![RenewalNote {
            address: ADDRESS.to_string(),
            sent: NOW - 4 * DAY,
            fee_units: 0,
            coins: (0..400).map(|at| format!("C{at}_0")).collect(),
        }])
        .unwrap();
    let web = node_that_changes_its_coins(coin_list_of(1), coin_list_of(400));
    let network = Network::named_as_go("devnet").unwrap();
    let now = || NOW;
    let args: Vec<String> = Vec::new();
    let asked_again = cvn_wallet::window::AskedAgainKept::default();
    let window = cvn_wallet::window::WindowWallet {
        wallet: Wallet {
            network: &network,
            nodes: nodes(&web, &["local"]),
            record: RenewalRecord::in_folder(folder.path()),
            now: &now,
        },
        keys: KeyFile::in_folder(folder.path(), &PasswordLock),
        args: &args,
        status_url: "http://local/status".to_string(),
        settings_file: folder.path().join("miner_config.json"),
        east_of_utc: 0,
        asked_again: &asked_again,
    };
    let question = window.renew("", KEY, "");
    assert!(question.starts_with("NOT THROUGH: "), "{question}");
    assert_eq!(handed_in(&web), 0, "{question}");
    let answer = window.renew("", KEY, "again");
    assert_eq!(handed_in(&web), 1, "{answer}");
    // The yes was to that one question. Said again with no question before
    // it, the node is asked, as it is in Go.
    let asked_before = web.asked().len();
    window.renew("", KEY, "again");
    assert!(
        web.urls()[asked_before..]
            .iter()
            .any(|url| url.contains("/utxos")),
        "a yes with no question before it asks the node"
    );
}

/// A list of coins from their JSON, one after another.
fn list_of(coins: &[String]) -> Vec<u8> {
    format!("[{}]", coins.join(",")).into_bytes()
}

// A list of coins that no chain could hold is not believed: more coins than
// a sum can hold, something set aside on a coin that is below nought or
// more than the coin, or a date below nought. The Go wallet takes each
// (`FetchSpendableCoinsOverHTTP` reads what it is given), and its balance
// adds the coins with a sum that goes round on itself (`spendable +=
// coin.Amount.Units()` in `textWalletBalance`), so 44 coins of the largest
// amount show as a balance below nought.
#[test]
fn a_list_of_coins_that_no_chain_could_hold_is_not_believed() {
    let largest = cvn_core::amount::MAX_AMOUNT_UNITS;
    let coin = |at: usize, more: &str| {
        format!("{{\"tx_id\":\"L{at}\",\"output_index\":0,\"amount\":{largest}{more}}}")
    };
    let impossible = [
        // 43 of the largest amount is the most a sum holds.
        list_of(&(0..44).map(|at| coin(at, "")).collect::<Vec<_>>()),
        list_of(&[coin(0, ",\"held_units\":-1,\"sweep_at\":5")]),
        list_of(&[
            r#"{"tx_id":"L","output_index":0,"amount":100,"held_units":101,"sweep_at":5}"#
                .to_string(),
        ]),
        list_of(&[coin(0, ",\"sweep_at\":-1")]),
    ];
    for body in impossible {
        let shown = String::from_utf8_lossy(&body[..body.len().min(120)]).into_owned();
        // No other node answers: nothing is believed.
        let lying = body.clone();
        let web = FakeWeb::new(move |_| Some(answer(200, lying.clone())));
        assert_eq!(
            nodes(&web, &["local"]).spendable_coins(ADDRESS),
            Err(NodesError::CoinListImpossible),
            "{shown}"
        );
        // Another node that answers is believed in its place.
        let lying = body.clone();
        let web = FakeWeb::new(move |url| {
            Some(if url.starts_with("http://local/") {
                answer(200, lying.clone())
            } else {
                answer(200, coin_list_of(3))
            })
        });
        let (coins, gateway) = nodes(&web, &["local", "other"])
            .spendable_coins(ADDRESS)
            .expect("the second node's list");
        assert_eq!(
            (coins.len(), gateway.as_str()),
            (3, "http://other"),
            "{shown}"
        );
    }
    // What a chain could hold is believed as before: 43 of the largest
    // amount, all of a coin set aside, and a date of nought.
    let possible = list_of(
        &(0..43)
            .map(|at| coin(at, &format!(",\"held_units\":{largest}")))
            .collect::<Vec<_>>(),
    );
    let web = FakeWeb::new(move |_| Some(answer(200, possible.clone())));
    let (coins, _) = nodes(&web, &["local"]).spendable_coins(ADDRESS).unwrap();
    assert_eq!(coins.len(), 43);
}

// And so the balance never shows coins below nought.
#[test]
fn the_balance_shows_no_coins_from_a_list_that_no_chain_could_hold() {
    let largest = cvn_core::amount::MAX_AMOUNT_UNITS;
    let body = list_of(
        &(0..45)
            .map(|at| format!("{{\"tx_id\":\"L{at}\",\"output_index\":0,\"amount\":{largest}}}"))
            .collect::<Vec<_>>(),
    );
    let web = FakeWeb::new(move |url| {
        let path = url.strip_prefix("http://local")?;
        Some(if path.starts_with("/audit") {
            answer(200, "{\"balance\": 12.5}")
        } else if path.starts_with("/utxos") {
            answer(200, body.clone())
        } else {
            answer(404, "")
        })
    });
    let folder = tempfile::tempdir().unwrap();
    let printed = run_menu(&web, folder.path(), &format!("1\n{ADDRESS}\n7\n"));
    assert!(printed.contains("Balance of"), "{printed}");
    assert!(!printed.contains("Ready to spend now: -"), "{printed}");
    assert!(!printed.contains("Ready to spend now"), "{printed}");
}

// ---------------------------------------------------------------------------
// The second outside review, part 4, F-11: eight changes made on purpose
// to the code for several saved keys that no test caught. One test for
// each; each was seen to fail with the change made, and the change was
// then taken out again.
// ---------------------------------------------------------------------------

fn third_key() -> String {
    format!("{:064x}", 103)
}

/// Change 1: a password is held against every key saved, not the first
/// alone.
#[test]
fn a_third_key_may_not_take_the_password_of_the_second() {
    let folder = tempfile::tempdir().unwrap();
    let keys = quick_keys(folder.path());
    keys.save(KEY, b"first password", &dice).unwrap();
    keys.save(SECOND_KEY, b"second password", &dice).unwrap();
    let refused = keys
        .save(&third_key(), b"second password", &dice)
        .unwrap_err();
    assert!(
        refused.contains(&format!(
            "already opens the key saved here for {}",
            address_of(SECOND_KEY)
        )),
        "{refused}"
    );
    assert_eq!(keys.addresses().len(), 2);
}

/// Change 2: a file that is full takes no new key, and still takes a new
/// password for a key it holds.
#[test]
fn a_full_file_still_takes_a_new_password_for_a_key_it_holds() {
    let folder = tempfile::tempdir().unwrap();
    let keys = quick_keys(folder.path());
    let key_of = |number: u8| format!("{:064x}", u32::from(number) + 100);
    for number in 1..=16u8 {
        keys.save(
            &key_of(number),
            format!("password {number}").as_bytes(),
            &dice,
        )
        .unwrap();
    }
    for number in [1u8, 9, 16] {
        keys.save(
            &key_of(number),
            format!("a newer {number}").as_bytes(),
            &dice,
        )
        .unwrap_or_else(|why| panic!("key {number}: {why}"));
        assert_eq!(
            keys.signing_key_from(format!("a newer {number}").as_bytes())
                .unwrap()
                .0,
            key_of(number)
        );
    }
    assert_eq!(keys.addresses().len(), 16);
}

/// Change 3: a key saved again takes its own place wherever in the file
/// it stands, and not only where it is the first.
#[test]
fn a_key_after_the_first_saved_again_takes_its_own_place() {
    let folder = tempfile::tempdir().unwrap();
    let keys = quick_keys(folder.path());
    let (second, third) = (address_of(SECOND_KEY), address_of(&third_key()));
    keys.save(KEY, b"first password", &dice).unwrap();
    keys.save(SECOND_KEY, b"second password", &dice).unwrap();
    keys.save(&third_key(), b"third password", &dice).unwrap();

    keys.save(SECOND_KEY, b"a newer password", &dice).unwrap();
    assert_eq!(keys.addresses(), [ADDRESS.to_string(), second, third]);
    assert_eq!(
        keys.signing_key_from(b"a newer password").unwrap().0,
        SECOND_KEY
    );
    assert_eq!(
        keys.signing_key_from(b"second password"),
        Err(cvn_core::recovery::RecoveryError::WrongPassword)
    );
}

/// Change 4: one key taken out of three leaves the other two, whichever
/// of the three it is.
#[test]
fn one_key_removed_from_three_leaves_the_other_two() {
    for removed in 0..3 {
        let folder = tempfile::tempdir().unwrap();
        let keys = quick_keys(folder.path());
        keys.save(KEY, b"first password", &dice).unwrap();
        keys.save(SECOND_KEY, b"second password", &dice).unwrap();
        keys.save(&third_key(), b"third password", &dice).unwrap();
        let mut left = keys.addresses();
        let gone = left.remove(removed);
        assert!(keys.remove_one(&gone).unwrap());
        assert_eq!(keys.addresses(), left, "with key {removed} removed");
    }
}

/// Change 5: where no key of several stayed shut for a wrong password,
/// what is wrong with the first is said, and not that the password was
/// wrong.
#[test]
fn several_keys_all_damaged_are_called_damaged_and_not_a_wrong_password() {
    let folder = tempfile::tempdir().unwrap();
    let keys = quick_keys(folder.path());
    keys.save(KEY, b"first password", &dice).unwrap();
    keys.save(SECOND_KEY, b"second password", &dice).unwrap();
    let text = String::from_utf8(std::fs::read(&keys.path).unwrap()).unwrap();
    let mut file: serde_json::Value = serde_json::from_str(&text).unwrap();
    file["nonce"] = "not hex".into();
    file["more_keys"][0]["nonce"] = "not hex".into();
    std::fs::write(&keys.path, file.to_string()).unwrap();
    assert_eq!(keys.addresses().len(), 2, "set-up");
    assert_eq!(
        keys.signing_key_from(b"first password"),
        Err(cvn_core::recovery::RecoveryError::Damaged)
    );
}

/// Change 6: the keys are tried in the order of the file, and the first a
/// password opens is the key meant. No file this program writes holds two
/// keys under one password, so one is written by hand.
#[test]
fn of_two_keys_one_password_opens_the_first_in_the_file_is_meant() {
    let (one, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (keys, others) = (quick_keys(one.path()), quick_keys(other.path()));
    keys.save(KEY, b"one password", &dice).unwrap();
    others.save(SECOND_KEY, b"one password", &dice).unwrap();
    let read = |keys: &KeyFile| -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(&keys.path).unwrap()).unwrap()
    };
    for (first, second, meant) in [(&keys, &others, KEY), (&others, &keys, SECOND_KEY)] {
        let mut file = read(first);
        let mut more = read(second);
        more.as_object_mut().unwrap().remove("about");
        file["more_keys"] = serde_json::Value::Array(vec![more]);
        let folder = tempfile::tempdir().unwrap();
        let both = quick_keys(folder.path());
        std::fs::write(&both.path, file.to_string()).unwrap();
        assert_eq!(both.addresses().len(), 2, "set-up");
        assert_eq!(both.signing_key_from(b"one password").unwrap().0, meant);
    }
}

/// Change 7: a password is held against the others as the bytes it came
/// in. Two that differ in a byte that is no text are two passwords, and
/// one such is not the same as the mark a screen shows in its place.
#[test]
fn passwords_that_are_no_text_are_told_apart_by_their_bytes() {
    let folder = tempfile::tempdir().unwrap();
    let keys = quick_keys(folder.path());
    // The mark shown for a byte that is no text, written out as text.
    keys.save(KEY, "pass\u{fffd}1234".as_bytes(), &dice)
        .unwrap();
    // A byte that is no text in its place: another password.
    keys.save(SECOND_KEY, b"pass\xff1234", &dice).unwrap();
    assert_eq!(keys.addresses().len(), 2);
    assert_eq!(
        keys.signing_key_from(b"pass\xff1234").unwrap().0,
        SECOND_KEY
    );
    // The same bytes again for a third key are the second's password.
    let refused = keys.save(&third_key(), b"pass\xff1234", &dice).unwrap_err();
    assert!(refused.contains("already opens the key"), "{refused}");
    // Another byte that is no text: a password of its own.
    keys.save(&third_key(), b"pass\xfe1234", &dice).unwrap();
    assert_eq!(keys.addresses().len(), 3);
}

/// Change 8: for no keys nothing at all is written.
#[test]
fn nothing_is_written_for_no_keys() {
    assert_eq!(cvn_core::recovery::SavedKey::written_all(&[]), "");
}

// ---------------------------------------------------------------------------
// The second outside review, part 4, F-08: who may open the key file, and
// two programs that write it at once.
// ---------------------------------------------------------------------------

/// Who may open a file, as Windows writes it down.
#[cfg(windows)]
fn who_may_open(path: &std::path::Path) -> String {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, GetNamedSecurityInfoW,
        SDDL_REVISION_1, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::DACL_SECURITY_INFORMATION;

    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut descriptor = std::ptr::null_mut();
    let mut written: *mut u16 = std::ptr::null_mut();
    let mut length = 0u32;
    // SAFETY: the name ends in a nought, the places written to are this
    // function's own, and what the system hands out is given back to it.
    unsafe {
        let asked = GetNamedSecurityInfoW(
            name.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut descriptor,
        );
        assert_eq!(asked, 0, "the system would not say who may open the file");
        let told = ConvertSecurityDescriptorToStringSecurityDescriptorW(
            descriptor,
            SDDL_REVISION_1,
            DACL_SECURITY_INFORMATION,
            &mut written,
            &mut length,
        );
        assert_ne!(told, 0);
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(written, length as usize));
        LocalFree(written.cast());
        LocalFree(descriptor);
        text.trim_end_matches(char::from(0)).to_string()
    }
}

// Go: `os.WriteFile(name, data, 0600)`, which on Windows leaves the file
// open to whoever may open the folder. Here the file takes nothing from
// its folder (`D:P`) and has one line: its owner may do everything
// (`OW` is the owner, `FA` everything).
#[cfg(windows)]
#[test]
fn on_windows_the_key_file_may_be_opened_by_its_owner_alone() {
    let folder = tempfile::tempdir().unwrap();
    let keys = quick_keys(folder.path());
    keys.save(KEY, b"first password", &dice).unwrap();
    assert_eq!(who_may_open(&keys.path), "D:P(A;;FA;;;OW)");
    // The owner still reads it and writes it again, and it stays so.
    assert_eq!(keys.addresses().len(), 1);
    keys.save(SECOND_KEY, b"second password", &dice).unwrap();
    assert_eq!(keys.addresses().len(), 2);
    assert_eq!(who_may_open(&keys.path), "D:P(A;;FA;;;OW)");
    assert!(keys.remove_one(&address_of(KEY)).unwrap());
    assert_eq!(who_may_open(&keys.path), "D:P(A;;FA;;;OW)");
}

/// The file beside the key file that a program holds while it changes the
/// key file.
fn held_beside(folder: &std::path::Path) -> std::fs::File {
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join("wallet_key.json.lock"))
        .unwrap()
}

// Two programs may have the key file at once: the node's text wallet and
// the window. Each reads the file, adds its key and writes the file whole,
// so the later one wrote over the earlier one's key. Now whoever changes
// the file holds the file beside it meanwhile, and the other waits.
#[test]
fn a_key_is_not_saved_while_another_program_is_changing_the_key_file() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().to_path_buf();
    let another_program = held_beside(&path);
    another_program.lock().unwrap();

    let saving = std::thread::spawn({
        let path = path.clone();
        move || {
            quick_keys(&path)
                .save(KEY, b"first password", &dice)
                .map(|_| ())
        }
    });
    std::thread::sleep(Duration::from_millis(500));
    assert!(
        !path.join("wallet_key.json").exists(),
        "the key file was written while another program held it"
    );
    assert!(!saving.is_finished());

    another_program.unlock().unwrap();
    saving.join().unwrap().unwrap();
    assert_eq!(quick_keys(&path).addresses(), vec![address_of(KEY)]);

    // Taking a key off waits the same way.
    quick_keys(&path)
        .save(SECOND_KEY, b"second password", &dice)
        .unwrap();
    another_program.lock().unwrap();
    let removing = std::thread::spawn({
        let path = path.clone();
        move || quick_keys(&path).remove_one(&address_of(KEY)).unwrap()
    });
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(quick_keys(&path).addresses().len(), 2);
    another_program.unlock().unwrap();
    assert!(removing.join().unwrap());
    assert_eq!(quick_keys(&path).addresses(), vec![address_of(SECOND_KEY)]);
}

#[test]
fn keys_saved_by_several_at_once_are_all_kept() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().to_path_buf();
    let key_of = |number: u8| format!("{:064x}", u32::from(number) + 500);
    let saving: Vec<_> = (1..=8u8)
        .map(|number| {
            let (path, key) = (path.clone(), key_of(number));
            std::thread::spawn(move || {
                quick_keys(&path)
                    .save(&key, format!("password {number}").as_bytes(), &dice)
                    .unwrap()
            })
        })
        .collect();
    let mut saved: Vec<String> = saving
        .into_iter()
        .map(|thread| thread.join().unwrap())
        .collect();
    let mut kept = quick_keys(&path).addresses();
    saved.sort();
    kept.sort();
    assert_eq!(kept, saved);
    assert_eq!(kept.len(), 8);
}

/// The window's answers for a shared address, from the keys to a transfer
/// sent. The development network takes such addresses from block 4,000;
/// the one here is given them from its first block.
#[test]
fn the_window_takes_three_holders_from_their_keys_to_a_transfer_sent() {
    use cvn_core::address::{address_of_shared_keys, shared_keys_text};
    use cvn_core::signature::public_key_of;

    const SECOND: &str = "0000000000000000000000000000000000000000000000000000000000000002";
    const THIRD: &str = "0000000000000000000000000000000000000000000000000000000000000003";
    let public: Vec<String> = [KEY, SECOND, THIRD]
        .iter()
        .map(|key| public_key_of(key).unwrap())
        .collect();
    let keys_text = shared_keys_text([&public[0], &public[1], &public[2]]).unwrap();
    let shared = address_of_shared_keys(&keys_text).unwrap();
    let recipient = "CVN_62fc991e5253b2ac41bd8979ee579238e37344ace0c50bda";
    let folder = tempfile::tempdir().unwrap();
    let web = FakeWeb::new(|url| {
        Some(if url.contains("/utxos") {
            answer(
                200,
                "[{\"tx_id\":\"SHARED_COIN\",\"output_index\":0,\"amount\":5000000000,\"sweep_at\":99999}]",
            )
        } else {
            answer(404, "")
        })
    });
    let posts = || {
        web.asked()
            .into_iter()
            .filter(|asked| asked.method == "POST")
            .count()
    };
    let now = || NOW;
    let args: Vec<String> = Vec::new();
    let asked_again = cvn_wallet::window::AskedAgainKept::default();
    let window_on = |network| cvn_wallet::window::WindowWallet {
        wallet: Wallet {
            network,
            nodes: nodes(&web, &["local"]),
            record: RenewalRecord::in_folder(folder.path()),
            now: &now,
        },
        keys: KeyFile::in_folder(folder.path(), &PasswordLock),
        args: &args,
        status_url: "http://local/status".to_string(),
        settings_file: folder.path().join("miner_config.json"),
        east_of_utc: 0,
        asked_again: &asked_again,
    };

    // A network without shared addresses: the screen is told so and
    // shows none of it, and nothing is made if it is asked all the same.
    let plain = Network::named_as_go("devnet").unwrap();
    let window = window_on(&plain);
    assert!(!window.shared_here());
    assert_eq!(
        window.shared_address(&public[0], &public[1], &public[2]),
        "REJECTED: this network has no shared addresses."
    );
    assert_eq!(
        window.shared_begin(&keys_text, recipient, "10", "", "", "", KEY),
        "REJECTED: this network has no shared addresses"
    );

    let network = Network {
        shared_addresses_from: Some(1),
        ..Network::named_as_go("devnet").unwrap()
    };
    let window = window_on(&network);
    assert!(window.shared_here());
    assert_eq!(
        window.shared_public_key(SECOND),
        format!("SUCCESS: {}", public[1])
    );
    assert_eq!(
        window.shared_public_key(""),
        "REJECTED: Enter the private key of the wallet whose public key you want to show."
    );
    // The keys in any order, with blank space round them.
    assert_eq!(
        window.shared_address(&format!(" {} ", public[2]), &public[0], &public[1]),
        format!("SUCCESS: {shared}\n{keys_text}")
    );
    assert_eq!(
        window.shared_address(&public[0], &public[0], &public[1]),
        "REJECTED: the same public key was given twice; a shared address needs three different keys."
    );
    assert_eq!(
        window.shared_address(&public[0], "not a key", &public[1]),
        "REJECTED: a public key must be 128 characters, each a digit or a letter from a to f."
    );

    // The first holder begins; nothing is sent.
    let begun = window.shared_begin(&keys_text, recipient, "10", "", "", "", KEY);
    let (said, transfer) = begun.split_once('\n').expect("the transfer follows");
    assert!(
        said.starts_with("SUCCESS: Signed by one key. Nothing has been sent."),
        "{said}"
    );
    assert!(said.contains("shared_transfer_"), "{said}");
    assert_eq!(posts(), 0);
    for key in [KEY, SECOND, THIRD] {
        assert!(!begun.contains(key));
    }

    // The second holder is shown what it pays before any key is typed.
    let shown = window.shared_preview(&format!("  {transfer}\n"));
    let first = format!(
        "SUCCESS: From:   {shared} (shared)\nTo:     {recipient}\nAmount: 10 CVN\nChange: 40 CVN back to the shared address\nFee:    0 CVN\nIn all: 50 CVN, from 1 coin(s) of the shared address\nTransfer ID: {}\nSigned so far: key ",
        &transfer[transfer.find("TX_").unwrap()..][..67]
    );
    assert!(shown.starts_with(&first), "{shown}");
    // And which keys the address is made from.
    assert_eq!(shown.matches("\nKey ").count(), 3, "{shown}");
    let changed = transfer.replace(recipient, ADDRESS);
    let not_as_signed = "REJECTED: that is not a transfer from a shared address with one signature, made for this network, or it was changed after it was signed. Do not sign it. Ask the holder who began it for it again.";
    assert_eq!(window.shared_preview(&changed), not_as_signed);
    assert_eq!(window.shared_sign_and_send(&changed, THIRD), not_as_signed);
    assert_eq!(
        window.shared_preview("hello"),
        "REJECTED: that does not hold a transfer."
    );
    assert_eq!(
        window.shared_sign_and_send(transfer, KEY),
        "REJECTED: this key has already signed the transfer"
    );
    assert_eq!(posts(), 0);

    let sent = window.shared_sign_and_send(transfer, THIRD);
    assert!(sent.starts_with("SUCCESS: Transfer TX_"), "{sent}");
    assert!(
        sent.ends_with(&format!(
            "sent from {shared}. It will confirm in one of the next blocks."
        )),
        "{sent}"
    );
    assert_eq!(posts(), 1);
}

// What a second holder is handed must be what the first holder signed. A
// transfer whose one signature is not by the key of its place was not
// signed by a holder at all: the second holder is told so before being
// asked for a key or a password (the third round's first reviewer, 14
// December 2026; before, it was found out only after the key was given).
#[test]
fn a_begun_transfer_whose_signature_does_not_stand_is_not_shown_for_signing() {
    use cvn_core::address::shared_keys_text;
    use cvn_core::signature::{public_key_of, sign};
    use cvn_core::wallet::{SpendableCoin, build_shared_transfer, sign_shared_transfer};
    use cvn_core::wire::transaction_to_json;
    use cvn_wallet::actions::{BegunError, begun_shared_transfer};

    const SECOND: &str = "0000000000000000000000000000000000000000000000000000000000000002";
    const THIRD: &str = "0000000000000000000000000000000000000000000000000000000000000003";
    const STRANGER: &str = "0000000000000000000000000000000000000000000000000000000000000004";
    let public: Vec<String> = [KEY, SECOND, THIRD]
        .iter()
        .map(|key| public_key_of(key).unwrap())
        .collect();
    let keys_text = shared_keys_text([&public[0], &public[1], &public[2]]).unwrap();
    let network = Network {
        shared_addresses_from: Some(1),
        ..Network::named_as_go("devnet").unwrap()
    };
    let coins = [SpendableCoin {
        tx_id: "SHARED_COIN".to_string(),
        index: 0,
        amount: Amount::from_units(5_000_000_000),
        held_units: 0,
        sweep_at: 99_999,
    }];
    let unsigned = build_shared_transfer(
        &network,
        &keys_text,
        "CVN_62fc991e5253b2ac41bd8979ee579238e37344ace0c50bda",
        1_000_000_000,
        0,
        &coins,
        NOW,
    )
    .unwrap();

    // As a holder signed it, it is shown.
    let begun = sign_shared_transfer(&network, &unsigned, KEY).unwrap();
    let text = transaction_to_json(&begun);
    assert_eq!(
        begun_shared_transfer(&network, text.as_bytes()),
        Ok(begun.clone())
    );

    // With a stranger's signature in a holder's place, or something that
    // is no signature, it is not.
    let (r, s) = sign(STRANGER, &unsigned.id).unwrap();
    for place in 0..3 {
        for written in [format!("{r}|{s}"), "not a signature".to_string()] {
            let mut places = [String::new(), String::new(), String::new()];
            places[place] = written;
            let mut forged = unsigned.clone();
            forged.signature = places.join(",");
            let text = transaction_to_json(&forged);
            assert_eq!(
                begun_shared_transfer(&network, text.as_bytes()),
                Err(BegunError::NotAsSigned),
                "place {place}"
            );
        }
    }
}

/// The third round of outside review, part R10, F-01: a second holder was
/// shown a begun transfer that no node would take, with a fee that was not
/// the one its coins leave, or on a network without shared addresses.
#[test]
fn a_begun_transfer_no_node_would_take_is_not_shown_for_signing() {
    use cvn_core::address::shared_keys_text;
    use cvn_core::signature::public_key_of;
    use cvn_core::transfer::transaction_id;
    use cvn_core::wallet::{SpendableCoin, build_shared_transfer, sign_shared_transfer};
    use cvn_core::wire::transaction_to_json;
    use cvn_wallet::actions::{BegunError, begun_shared_transfer, describe_shared_transfer};

    const SECOND: &str = "0000000000000000000000000000000000000000000000000000000000000002";
    const THIRD: &str = "0000000000000000000000000000000000000000000000000000000000000003";
    let public: Vec<String> = [KEY, SECOND, THIRD]
        .iter()
        .map(|key| public_key_of(key).unwrap())
        .collect();
    let keys_text = shared_keys_text([&public[0], &public[1], &public[2]]).unwrap();
    let network = Network {
        shared_addresses_from: Some(1),
        ..Network::named_as_go("devnet").unwrap()
    };
    let coins = [SpendableCoin {
        tx_id: "SHARED_COIN".to_string(),
        index: 0,
        amount: Amount::from_units(5_000_000_000),
        held_units: 0,
        sweep_at: 99_999,
    }];
    let unsigned = build_shared_transfer(
        &network,
        &keys_text,
        "CVN_62fc991e5253b2ac41bd8979ee579238e37344ace0c50bda",
        1_000_000_000,
        0,
        &coins,
        NOW,
    )
    .unwrap();
    // A holder changes it, names it afresh and signs it: the signature
    // stands, and only what the transfer says of itself can show it up.
    let begun_after = |change: &dyn Fn(&mut cvn_core::wire::Transaction)| {
        let mut changed = unsigned.clone();
        change(&mut changed);
        changed.id = transaction_id(&network, &changed);
        // Signed by hand, in the key's own place: the wallet's own signing
        // gives no first signature to what no node would take (F-06).
        let (r, s) = cvn_core::signature::sign(SECOND, &changed.id).unwrap();
        let second = public_key_of(SECOND).unwrap();
        let mut places = [String::new(), String::new(), String::new()];
        places[keys_text.split('|').position(|key| key == second).unwrap()] = format!("{r}|{s}");
        changed.signature = places.join(",");
        begun_shared_transfer(&network, transaction_to_json(&changed).as_bytes())
    };
    assert!(begun_after(&|_| {}).is_ok());

    // The change is left out, so four coins would go to the miner under a
    // fee written as nothing.
    assert_eq!(
        begun_after(&|tx| {
            let paid = tx.outputs.iter().next().unwrap().clone();
            tx.outputs = vec![paid].into();
        }),
        Err(BegunError::DoesNotAddUp)
    );
    // The coin is said to give more than the transfer accounts for.
    assert_eq!(
        begun_after(&|tx| {
            let mut input = tx.inputs.iter().next().unwrap().clone();
            input.amount_units += 1;
            tx.inputs = vec![input].into();
        }),
        Err(BegunError::DoesNotAddUp)
    );
    // A payment to what is no address, and one coin listed twice.
    assert_eq!(
        begun_after(&|tx| {
            let mut outputs: Vec<_> = tx.outputs.iter().cloned().collect();
            outputs[0].recipient = "CVN_62fc\u{1b}[2K".to_string();
            tx.outputs = outputs.into();
        }),
        Err(BegunError::NotAsSigned)
    );
    assert_eq!(
        begun_after(&|tx| {
            let input = tx.inputs.iter().next().unwrap().clone();
            tx.inputs = vec![input.clone(), input].into();
        }),
        Err(BegunError::NotAsSigned)
    );

    // On a network that has no shared addresses nothing is shown.
    let begun = sign_shared_transfer(&network, &unsigned, THIRD).unwrap();
    let text = transaction_to_json(&begun);
    assert_eq!(
        begun_shared_transfer(&Network::named_as_go("devnet").unwrap(), text.as_bytes()),
        Err(BegunError::NotAsSigned)
    );

    // What is shown says which key signed, and names all three.
    let told = describe_shared_transfer(&begun).join("\n");
    // The keys stand in the order the address is made from them.
    let third = public_key_of(THIRD).unwrap();
    let place = keys_text.split('|').position(|key| key == third).unwrap() + 1;
    assert!(
        told.contains(&format!("Signed so far: key {place} of 3")),
        "{told}"
    );
    for key in &public {
        assert!(told.contains(key.as_str()), "{told}");
    }
}

/// The third round of outside review, part R10, F-02: the window began a
/// renewal again with a fee the holder had not typed and was not shown,
/// under a question that said "Fee: 0 CVN". A fee nobody typed signs
/// nothing now: the holder is told the fee the wallet proposes, and types
/// the one they agree to.
#[test]
fn the_window_begins_a_renewal_again_only_with_a_fee_that_was_typed() {
    use cvn_core::address::shared_keys_text;
    use cvn_core::renewals::RENEWAL_RETRY_FEE_UNITS;
    use cvn_core::signature::public_key_of;
    use std::cell::Cell;

    const SECOND: &str = "0000000000000000000000000000000000000000000000000000000000000002";
    const THIRD: &str = "0000000000000000000000000000000000000000000000000000000000000003";
    let public: Vec<String> = [KEY, SECOND, THIRD]
        .iter()
        .map(|key| public_key_of(key).unwrap())
        .collect();
    let keys_text = shared_keys_text([&public[0], &public[1], &public[2]]).unwrap();
    let web = FakeWeb::new(|url| {
        Some(if url.contains("/utxos") {
            answer(
                200,
                "[{\"tx_id\":\"NEAR\",\"output_index\":0,\"amount\":300000000,\"sweep_at\":6242}]",
            )
        } else if url.contains("/block") {
            answer(200, "{\"current_height\": 4242}")
        } else {
            answer(404, "")
        })
    });
    let network = Network {
        shared_addresses_from: Some(1),
        ..Network::named_as_go("devnet").unwrap()
    };
    let folder = tempfile::tempdir().unwrap();
    let clock = Cell::new(NOW);
    let now = || clock.get();
    let wallet = || Wallet {
        network: &network,
        nodes: nodes(&web, &["local"]),
        record: RenewalRecord::in_folder(folder.path()),
        now: &now,
    };
    let args: Vec<String> = Vec::new();
    let asked_again = cvn_wallet::window::AskedAgainKept::default();
    let window = cvn_wallet::window::WindowWallet {
        wallet: wallet(),
        keys: KeyFile::in_folder(folder.path(), &PasswordLock),
        args: &args,
        status_url: "http://local/status".to_string(),
        settings_file: folder.path().join("miner_config.json"),
        east_of_utc: 0,
        asked_again: &asked_again,
    };

    // A renewal with no fee is sent, and three days pass.
    let begun = wallet()
        .start_shared_renewal(KEY, &keys_text, 0, false)
        .unwrap();
    wallet().complete_shared_transfer(SECOND, &begun).unwrap();
    clock.set(NOW + 3 * DAY);

    // No fee typed: nothing is signed, with a key or without one, and the
    // holder is told what the wallet proposes.
    let proposed = cvn_core::amount::format_units(RENEWAL_RETRY_FEE_UNITS);
    for (fee, key) in [("", THIRD), ("0", THIRD), ("", "")] {
        let said = window.shared_to_itself(&keys_text, fee, "again", key);
        assert!(said.starts_with("REJECTED: Nothing was signed."), "{said}");
        assert!(
            said.contains(&format!("proposes a fee of {proposed} CVN")),
            "{said}"
        );
        assert!(!said.contains('\n'), "{said}");
    }
    // The fee typed is the fee signed, and the answer says it.
    let said = window.shared_to_itself(&keys_text, &proposed, "again", THIRD);
    assert!(said.starts_with("SUCCESS: "), "{said}");
    assert!(
        said.contains(&format!("with a fee of {proposed} CVN")),
        "{said}"
    );
}

/// The third round of outside review, part R10, F-06: a node's list that
/// names one coin twice, or a coin no transfer could name, was believed,
/// so a balance could be shown twice over and a transfer built that no
/// node takes.
#[test]
fn a_list_that_names_a_coin_twice_or_a_coin_none_could_spend_is_not_believed() {
    let coin = |name: &str, index: i64| {
        format!("{{\"tx_id\":\"{name}\",\"output_index\":{index},\"amount\":100}}")
    };
    let long = "L".repeat(201);
    let impossible = [
        list_of(&[coin("A", 0), coin("B", 0), coin("A", 0)]),
        list_of(&[coin("A", -1)]),
        list_of(&[coin(&long, 0)]),
    ];
    for body in impossible {
        let shown = String::from_utf8_lossy(&body[..body.len().min(120)]).into_owned();
        let web = FakeWeb::new(move |_| Some(answer(200, body.clone())));
        assert_eq!(
            nodes(&web, &["local"]).spendable_coins(ADDRESS),
            Err(NodesError::CoinListImpossible),
            "{shown}"
        );
    }
    // The same transfer's two coins, and a name of the greatest length,
    // are believed. So is a coin with no name, as the Go wallet believes
    // it and its recorded answers show it (a `null` in the list is one).
    let longest = "L".repeat(200);
    let possible = list_of(&[coin("A", 0), coin("A", 1), coin(&longest, 0)]);
    let web = FakeWeb::new(|_| Some(answer(200, b"[null,null]".to_vec())));
    let (coins, _) = nodes(&web, &["local"]).spendable_coins(ADDRESS).unwrap();
    assert_eq!(coins.len(), 2);
    let web = FakeWeb::new(move |_| Some(answer(200, possible.clone())));
    let (coins, _) = nodes(&web, &["local"]).spendable_coins(ADDRESS).unwrap();
    assert_eq!(coins.len(), 3);
}

/// The third round of outside review, part R10, F-05 and F-08. A renewal
/// of a shared address's coins is begun again from the coins the holder
/// was shown, with no second question to a node, which may answer
/// something else the second time. And a transfer a second holder signs
/// is handed to a node with no list of coins asked for first: the list
/// was read only to find a node, and a node that gave none, or one that
/// could not be right, kept a sound transfer from being sent.
#[test]
fn a_shared_renewal_is_begun_again_from_what_was_shown_and_sent_with_no_list_asked_for() {
    use cvn_core::address::shared_keys_text;
    use cvn_core::signature::public_key_of;
    use std::cell::Cell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const SECOND: &str = "0000000000000000000000000000000000000000000000000000000000000002";
    const THIRD: &str = "0000000000000000000000000000000000000000000000000000000000000003";
    let public: Vec<String> = [KEY, SECOND, THIRD]
        .iter()
        .map(|key| public_key_of(key).unwrap())
        .collect();
    let keys_text = shared_keys_text([&public[0], &public[1], &public[2]]).unwrap();
    // The node lists two coins until it is told to list another: after
    // that its list names a coin the holder was never shown.
    let lists = Arc::new(AtomicUsize::new(0));
    let changed = Arc::new(AtomicUsize::new(0));
    let (counted, turned) = (lists.clone(), changed.clone());
    let web = FakeWeb::new(move |url| {
        Some(if url.contains("/utxos") {
            counted.fetch_add(1, Ordering::SeqCst);
            if turned.load(Ordering::SeqCst) == 0 {
                answer(
                    200,
                    "[{\"tx_id\":\"NEAR\",\"output_index\":0,\"amount\":300000000,\"sweep_at\":6242}]",
                )
            } else {
                answer(
                    200,
                    "[{\"tx_id\":\"NEAR\",\"output_index\":0,\"amount\":1,\"sweep_at\":6242}]",
                )
            }
        } else if url.contains("/block") {
            answer(200, "{\"current_height\": 4242}")
        } else {
            answer(404, "")
        })
    });
    let network = Network {
        shared_addresses_from: Some(1),
        ..Network::named_as_go("devnet").unwrap()
    };
    let folder = tempfile::tempdir().unwrap();
    let clock = Cell::new(NOW);
    let now = || clock.get();
    let wallet = Wallet {
        network: &network,
        nodes: nodes(&web, &["local"]),
        record: RenewalRecord::in_folder(folder.path()),
        now: &now,
    };
    let begun = wallet
        .start_shared_renewal(KEY, &keys_text, 0, false)
        .unwrap();
    // Sending asks for no list of coins.
    let before = lists.load(Ordering::SeqCst);
    wallet.complete_shared_transfer(SECOND, &begun).unwrap();
    assert_eq!(lists.load(Ordering::SeqCst), before);

    // Three days on the holder is shown what waits; the node then says
    // something else, and what is signed is what was shown.
    clock.set(NOW + 3 * DAY);
    let waiting = wallet.shared_renewal_waiting(&keys_text).unwrap();
    assert!(waiting.any());
    changed.store(1, Ordering::SeqCst);
    let before = lists.load(Ordering::SeqCst);
    let again = wallet
        .start_shared_renewal_again_of(THIRD, &keys_text, 700_000, &waiting)
        .unwrap();
    assert_eq!(lists.load(Ordering::SeqCst), before);
    assert_eq!(again.inputs[0].amount_units, 300_000_000);
    assert_eq!(again.fee.units(), 700_000);
}

/// A transfer a second holder signed goes to the next node when the first
/// cannot be reached, and a node's refusal is told as it was given.
#[test]
fn a_completed_shared_transfer_goes_to_the_next_node_when_one_is_not_reached() {
    use cvn_core::address::shared_keys_text;
    use cvn_core::signature::public_key_of;
    use cvn_wallet::actions::ActionError;

    const SECOND: &str = "0000000000000000000000000000000000000000000000000000000000000002";
    const THIRD: &str = "0000000000000000000000000000000000000000000000000000000000000003";
    let public: Vec<String> = [KEY, SECOND, THIRD]
        .iter()
        .map(|key| public_key_of(key).unwrap())
        .collect();
    let keys_text = shared_keys_text([&public[0], &public[1], &public[2]]).unwrap();
    let web = FakeWeb::new(|url| {
        if url.starts_with("http://gone/") {
            None
        } else if url.contains("/utxos") {
            Some(answer(
                200,
                "[{\"tx_id\":\"NEAR\",\"output_index\":0,\"amount\":300000000,\"sweep_at\":6242}]",
            ))
        } else if url.contains("/block") {
            Some(answer(200, "{\"current_height\": 4242}"))
        } else {
            Some(answer(404, ""))
        }
    })
    .posting(|url, _| {
        if url.starts_with("http://gone/") {
            Err("no answer".to_string())
        } else if url.starts_with("http://refuses/") {
            Ok(answer(400, "{\"error\":\"that coin is spent\"}"))
        } else {
            Ok(answer(201, "{\"status\":\"queued\"}"))
        }
    });
    let network = Network {
        shared_addresses_from: Some(1),
        ..Network::named_as_go("devnet").unwrap()
    };
    let folder = tempfile::tempdir().unwrap();
    let now = || NOW;
    let wallet_on = |gateways: &[&str]| Wallet {
        network: &network,
        nodes: nodes(&web, gateways),
        record: RenewalRecord::in_folder(folder.path()),
        now: &now,
    };
    let begun = wallet_on(&["local"])
        .start_shared_renewal(KEY, &keys_text, 0, false)
        .unwrap();
    wallet_on(&["gone", "local"])
        .complete_shared_transfer(SECOND, &begun)
        .unwrap();
    let posted: Vec<String> = (web.asked().into_iter())
        .filter(|asked| asked.method == "POST")
        .map(|asked| asked.url)
        .collect();
    assert_eq!(
        posted,
        ["http://gone/transaction", "http://local/transaction"]
    );
    // A refusal is an answer: the transfer is not taken from node to node.
    assert_eq!(
        wallet_on(&["refuses", "local"]).complete_shared_transfer(THIRD, &begun),
        Err(ActionError::Nodes(NodesError::Refused(
            "that coin is spent".to_string()
        )))
    );
}
