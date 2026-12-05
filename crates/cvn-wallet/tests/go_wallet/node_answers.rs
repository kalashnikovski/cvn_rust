//! From `node_answers_test.go`: a wallet reads what a node answers up to a
//! limit and no further (`decodeAnswerWithin`, in `decode_limits.go`; here
//! `within` in `nodes.rs`, reached through the wallet's questions to a node).
//!
//! The way to a node is a stand-in that gives what a real one would give
//! to a wallet that said it would read at most so many bytes: the first
//! that many. A Go server that writes without end and is hung up on when
//! the wallet has read enough is, for the wallet, just that.

use std::time::Duration;

use cvn_core::go_json::Value;
use cvn_wallet::nodes::{
    ANSWER_LIST_ITEMS_AT_MOST, Answer, COIN_LIST_LIMIT_BYTES, NODE_ANSWER_LIMIT_BYTES, Nodes,
    NodesError, Web,
};

use crate::test_address;

/// Every question gets the same answer, cut to what the wallet will read.
struct OneNode {
    status: u16,
    body: Vec<u8>,
}

impl Web for OneNode {
    fn get(&self, _: &str, _: Duration, at_most: u64) -> Option<Answer> {
        let mut body = self.body.clone();
        body.truncate(usize::try_from(at_most).unwrap_or(usize::MAX));
        Some(Answer {
            status: self.status,
            body,
            whole: true,
        })
    }

    fn post_json(&self, _: &str, _: &[u8], _: Duration, _: u64) -> Result<Answer, String> {
        Err("nobody posts here".to_string())
    }
}

/// Makes the server the only node a wallet can ask: not the node that may
/// run on this machine, and not a real seed. The Go test gives the same
/// server for both ports on this machine and no seed, so it is asked twice
/// (Go: `pointTheWalletAt`).
fn point_the_wallet_at(web: &OneNode) -> Nodes<'_> {
    Nodes {
        web,
        gateways: vec!["http://node".to_string(), "http://node".to_string()],
    }
}

/// The start of a valid JSON value, then the filler over and over until more
/// than `limit` bytes have gone, then the end (Go: `streamLongerThan`).
fn stream_longer_than(limit: usize, start: &str, filler: &str, end: &str) -> Vec<u8> {
    let chunk = filler.repeat(4096 / filler.len());
    let mut body = String::from(start);
    while body.len() <= limit + chunk.len() {
        body.push_str(&chunk);
    }
    body.push_str(end);
    body.into_bytes()
}

/// Go: TestAWalletReadsNoMoreOfANodesCoinListThanItsLimit
#[test]
fn a_wallet_reads_no_more_of_a_nodes_coin_list_than_its_limit() {
    let limit = COIN_LIST_LIMIT_BYTES as usize;
    let long = OneNode {
        status: 200,
        // A valid list of coins that is longer than the wallet reads.
        body: stream_longer_than(
            limit,
            "[",
            r#"{"tx_id":"TX_a","output_index":0},"#,
            r#"{"tx_id":"TX_z","output_index":1}]"#,
        ),
    };
    let found = point_the_wallet_at(&long).spendable_coins(&test_address("anyone"));
    // Go: the error says the list is longer than the wallet reads, and
    // no coins and no node come back with it.
    match found {
        Err(error) => assert!(
            error.to_string().contains("longer than the wallet reads"),
            "a coin list longer than {limit} bytes gave {error}; want an error saying it is longer than the wallet reads"
        ),
        Ok((coins, node)) => panic!(
            "a coin list longer than {limit} bytes gave no error; {} coins came back from a list that was too long, from {node:?}; want none",
            coins.len()
        ),
    }

    let short = OneNode {
        status: 200,
        body: br#"[{"tx_id":"TX_a","output_index":0},{"tx_id":"TX_b","output_index":2}]"#.to_vec(),
    };
    let found = point_the_wallet_at(&short).spendable_coins(&test_address("anyone"));
    match found {
        Ok((coins, _)) if coins.len() == 2 && coins[1].tx_id == "TX_b" && coins[1].index == 2 => {}
        other => panic!("a short list gave {other:?}; want the two coins"),
    }
}

/// Go: TestAWalletReadsNoMoreOfANodesOrdinaryAnswerThanItsLimit
#[test]
fn a_wallet_reads_no_more_of_a_nodes_ordinary_answer_than_its_limit() {
    let long = OneNode {
        status: 200,
        body: stream_longer_than(
            NODE_ANSWER_LIMIT_BYTES as usize,
            r#"{"current_height":5,"x":""#,
            &"a".repeat(64),
            r#""}"#,
        ),
    };
    if let Some(data) = point_the_wallet_at(&long).get_json("/block") {
        panic!(
            "an answer longer than {NODE_ANSWER_LIMIT_BYTES} bytes was read: {} fields",
            data.len()
        );
    }

    let short = OneNode {
        status: 200,
        body: br#"{"current_height":5}"#.to_vec(),
    };
    let data = point_the_wallet_at(&short).get_json("/block");
    assert!(
        data.as_ref()
            .is_some_and(|data| data.get("current_height") == Some(&Value::Number(5.0))),
        "a short answer gave {data:?}; want it read"
    );
}

// A length limit is not a memory limit: a list of 300,000 empty objects is
// under a megabyte and takes far more than that to decode.
//
// The Go test hands `decodeAnswerWithin` a list and an object directly,
// with the limit of an ordinary answer. Here the list is read as a node's
// list of coins (the one question whose answer is a list; the limit of
// bytes is 32 MiB and not 4 MiB, and both are far over the 1.2 MB of this
// list, so only the number of items can refuse it), and the object as an
// ordinary answer. An empty object is a coin with nothing in it.
/// Go: TestAnAnswerWithMoreListItemsThanAnyRealOneHasIsRefused
#[test]
fn an_answer_with_more_list_items_than_any_real_one_has_is_refused() {
    let items = |n: usize| format!("{}{{}}", "{},".repeat(n - 1));
    let limit = NODE_ANSWER_LIMIT_BYTES as usize;

    let long = format!("[{}]", items(300_000));
    assert!(
        long.len() < limit,
        "set-up: the answer is {} bytes, want it under the limit of {limit}",
        long.len()
    );
    const { assert!(300_000 > ANSWER_LIST_ITEMS_AT_MOST) };
    let node = OneNode {
        status: 200,
        body: long.clone().into_bytes(),
    };
    // Go: errAnswerTooLarge and nothing decoded.
    let found = point_the_wallet_at(&node).spendable_coins(&test_address("anyone"));
    assert!(
        found == Err(NodesError::CoinListTooLong),
        "a list of 300000 items gave {found:?}; want the answer that it is too long and nothing decoded"
    );
    let short = format!("[{}]", items(1000));
    let node = OneNode {
        status: 200,
        body: short.clone().into_bytes(),
    };
    let found = point_the_wallet_at(&node).spendable_coins(&test_address("anyone"));
    assert!(
        found.as_ref().is_ok_and(|(coins, _)| coins.len() == 1000),
        "a list of 1000 items gave {found:?}; want it decoded"
    );

    // The same list inside an object.
    let node = OneNode {
        status: 200,
        body: format!(r#"{{"a":{long}}}"#).into_bytes(),
    };
    let found = point_the_wallet_at(&node).get_json("/block");
    assert!(
        found.is_none(),
        "an object holding 300000 items gave {} fields; want it refused and nothing decoded",
        found.map_or(0, |data| data.len())
    );
    let node = OneNode {
        status: 200,
        body: format!(r#"{{"a":{short}}}"#).into_bytes(),
    };
    let found = point_the_wallet_at(&node).get_json("/block");
    assert!(
        found.as_ref().is_some_and(|data| data.len() == 1),
        "an object holding 1000 items gave {found:?}; want it decoded"
    );
}

// A node that has not updated answers with an error and a page of text. That
// is a node that does not offer the lookup, whatever the length of the text.
/// Go: TestANodeThatRefusesWithALongAnswerIsNotTakenForALongCoinList
#[test]
fn a_node_that_refuses_with_a_long_answer_is_not_taken_for_a_long_coin_list() {
    let limit = COIN_LIST_LIMIT_BYTES as usize;
    let refusing = OneNode {
        status: 500,
        body: vec![b'a'; limit + 4096 + 1],
    };
    let found = point_the_wallet_at(&refusing).spendable_coins(&test_address("anyone"));
    let Err(error) = found else {
        panic!(
            "a node refusing with a long answer gave coins; want the ordinary error saying no updated node answered"
        );
    };
    let said = error.to_string();
    assert!(
        said.contains("no updated node answered"),
        "a node refusing with a long answer gave {said:?}; want the ordinary error saying no updated node answered"
    );
    assert!(
        !said.contains("longer than the wallet reads"),
        "a node refusing with a long answer was taken for a long coin list: {said}"
    );
}
