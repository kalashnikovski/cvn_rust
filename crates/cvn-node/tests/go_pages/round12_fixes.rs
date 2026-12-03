//! From `round12_fixes_test.go`: `TestTheStatusPageTellsTheMiningAddressToThisMachineOnly`,
//! in full. The file's other tests are of blocks, lists of nodes and
//! connections; `TestTwoSeedsSettleWhatAPrivateNodeDownloaded` is in `go_pass`.

use cvn_node::web::request_from_bytes;

use crate::common::test_address;
use crate::helpers::pages_of;
use crate::node::start_test_node;

/// The address a node mines to is told to programs on its own machine, and to
/// nobody else. The status page used to tell it to anyone who asked. On a
/// machine with an internet address of its own that tied the address coins
/// are paid to to the machine that mines them, which is what a private node
/// keeps to itself (outside review, round 12).
///
/// The Go test sets the package variable `CustomMinerAddress`; the Rust pages
/// are given the address with `set_miner_address`.
///
/// Go: TestTheStatusPageTellsTheMiningAddressToThisMachineOnly
#[test]
fn the_status_page_tells_the_mining_address_to_this_machine_only() {
    let mined = start_test_node("devnet");
    let pages = pages_of(&mined.node.keeper);
    let custom_miner_address = test_address("this-miner");
    pages.set_miner_address(&custom_miner_address);
    let told = |from: &str, asked: &str| -> String {
        let raw = format!("GET /status HTTP/1.1\r\nHost: {asked}\r\n\r\n");
        let request = request_from_bytes(raw.as_bytes(), from)
            .unwrap_or_else(|refusal| panic!("the request was refused: {refusal:?}"));
        let answer = pages.status(&request);
        let body = String::from_utf8_lossy(&answer.body).into_owned();
        let status: serde_json::Value = serde_json::from_str(&body)
            .unwrap_or_else(|error| panic!("the status page answered {body:?} ({error})"));
        assert!(
            status["status"] == "ONLINE",
            "the status page answered {body:?} (no error)"
        );
        status["miner_address"].as_str().unwrap_or("").to_string()
    };
    for here in [
        ("127.0.0.1:50000", "localhost:28083"),
        ("[::1]:50000", "[::1]:28083"),
        ("127.0.0.1:50000", "127.0.0.1:28083"),
    ] {
        let got = told(here.0, here.1);
        assert!(
            got == custom_miner_address,
            "asked from this machine ({}, as {}) the status page gave the mining address {got:?}, want {custom_miner_address:?}",
            here.0,
            here.1
        );
    }
    for elsewhere in ["203.0.113.9:50000", "[2001:db8::9]:50000", "not an address"] {
        let got = told(elsewhere, "localhost:28083");
        assert!(
            got.is_empty(),
            "asked from elsewhere ({elsewhere}) the status page gave the mining address {got:?}, want none"
        );
    }
    // A web page open in a browser on this machine, which has pointed its own
    // name at this machine: the request comes from here, under the page's name.
    let got = told("127.0.0.1:50000", "some-page.example:28083");
    assert!(
        got.is_empty(),
        "asked from this machine under another name the status page gave the mining address {got:?}, want none"
    );
}
