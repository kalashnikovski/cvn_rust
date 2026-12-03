//! From `decode_limits_test.go`: `TestASyncReplyOfEmptyBlocksIsRefused` and
//! `TestTheChainProbeKeepsOnlyWhatItNeeds`. The other tests of the file are
//! of how lists and records are read, and are not of this piece.
//!
//! What a piece of work allocated is counted by the test's own allocator, for
//! the thread that does the asking (see `common::allocated_while`).

use std::sync::Arc;

use cvn_net::asks::Asks;
use cvn_net::sync::{Asker, SYNC_REPLY_LIMIT_BYTES};

use crate::common::{allocated_while, empty_items, serve_body};

/// A stranger chosen as the source of a sync could answer with up to 64 MB of
/// empty blocks, which decoded to gigabytes. Now it is refused, cheaply.
///
/// Go: `TestASyncReplyOfEmptyBlocksIsRefused`.
#[test]
fn a_sync_reply_of_empty_blocks_is_refused() {
    let padded = format!(r#"[{{"transactions":[{}]}}]"#, empty_items("{}", 3_000_000)); // about 9 MB
    // honest-looking, but over the limit
    let over = format!("[{}]", " ".repeat(SYNC_REPLY_LIMIT_BYTES as usize));
    let asks = Asks::new();
    let asker = Asker { asks: &asks };
    for body in [padded, over] {
        let length = body.len();
        let server = serve_body(Arc::new(body.into_bytes()));
        let mut answer = (Vec::new(), false);
        let used = allocated_while(|| answer = asker.block_batch(&server, 1));
        let (batch, answered) = answer;
        assert!(
            !answered && batch.is_empty(),
            "a reply of {length} bytes was taken ({} blocks)",
            batch.len()
        );
        assert!(
            used <= 128 << 20,
            "refusing a reply of {length} bytes allocated {} MB",
            used >> 20
        );
    }
}

/// The probe of another node's chain read its answer into a general map, so
/// an answer of nested empty lists took hundreds of megabytes. Only the two
/// fields it needs are kept now.
///
/// Go: `TestTheChainProbeKeepsOnlyWhatItNeeds`.
#[test]
fn the_chain_probe_keeps_only_what_it_needs() {
    let junk = format!(
        r#"{{"current_height":7,"total_work":"1234","padding":[{}]}}"#,
        empty_items("[]", 600_000)
    );
    let length = junk.len();
    let server = serve_body(Arc::new(junk.into_bytes()));
    let asks = Asks::new();
    let asker = Asker { asks: &asks };
    let mut status = (0, None);
    let used = allocated_while(|| status = asker.chain_status(&server, |_| {}));
    let (height, work) = status;
    let work_text = work.as_ref().map(|work| work.to_string());
    assert!(
        height == 7 && work_text.as_deref() == Some("1234"),
        "the probe read height {height} and work {work_text:?}, want 7 and 1234"
    );
    assert!(
        used <= 24 << 20,
        "reading an answer of {length} bytes allocated {} MB",
        used >> 20
    );
}
