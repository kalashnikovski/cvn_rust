//! From `reviewer_notes_test.go`: `TestTheCoinListHasAnAllowance`, in part.
//! The file's other tests (a node that cannot open its port, a frame over the
//! limit) are of the connections and do not ask the pages.

use crate::common::test_address;
use crate::helpers::{ask_with, pages_of};
use crate::node::start_test_node;

/// The list of an address's coins reads every coin, and anyone can ask for
/// it. One caller is answered a few times and then asked to wait.
///
/// In part. The Go test also fills every place for a list in progress by
/// putting values into the channel `coinListsInProgress` (four places), asks
/// for a list from a new address and wants 503, then empties the channel and
/// wants 200 again. In the Rust pages the places are counted by a private
/// field (`Pages::lists_in_progress`), and a list is made in a moment, so a
/// test cannot hold places taken while it asks. That check, with every place
/// taken and a request answered 503, is left out; it needs a way to take the
/// places (or a read of the coins slow enough to ask during). The last request
/// of the Go test, 200 "with places free again", is put here as it is, though
/// without any place having been taken before it it checks only that a new
/// address is answered.
///
/// Go: TestTheCoinListHasAnAllowance
#[test]
fn the_coin_list_has_an_allowance() {
    let mut mined = start_test_node("devnet");
    mined.build_test_chain(2);
    let pages = pages_of(&mined.node.keeper);

    let ask = |from: &str| -> u16 {
        ask_with(
            &pages,
            "GET",
            &format!("/utxos?address={}", test_address("miner")),
            from,
            b"",
        )
        .status
    };
    let (mut answered, mut refused) = (0, 0);
    for _ in 0..40 {
        match ask("203.0.113.9:5000") {
            200 => answered += 1,
            429 => refused += 1,
            _ => {}
        }
    }
    assert!(
        (5..=12).contains(&answered) && refused == 40 - answered,
        "of 40 requests at once from one address, {answered} were answered and {refused} asked to wait"
    );
    // Somebody else is not held up by it.
    let code = ask("203.0.113.10:5000");
    assert!(code == 200, "another address was answered with {code}");

    // Only a few lists are made at once, whoever asks. (Left out: see above.)
    let code = ask("203.0.113.11:5000");
    assert!(
        code == 200,
        "with places free again, a request was answered with {code}"
    );
}
