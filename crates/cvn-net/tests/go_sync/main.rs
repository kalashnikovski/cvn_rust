//! Tests of whom a node asks for blocks, and how it asks, translated one for
//! one from the Go program's tests (see `crates\cvn-core\tests\TRANSLATING.md`
//! for the rules).
//!
//! The piece is the first half of the Go file `sync_pass.go`, which is the
//! Rust module `sync` of this crate: `Sources` (`tiers`, `choose`,
//! `set_aside`, `is_set_aside`, `note_delivered`, `forget_delivery`,
//! `remembered_for_delivering`, `proven`), `Around`, `Probed`, `Asker`
//! (`chain_status`, `block_hash`, `block_batch`), `operator_sources_from` and
//! `seeds_that_hold`. The pass that changes the chain is in `cvn-node` and
//! none of these tests needs it, or a chain file. The Go files with the
//! tests, all in `E:\cvn_node\node`, and where each went:
//!
//! - `audit_fairlaunch_test.go`: `audit_fairlaunch.rs`. 1 in full
//!   (`TestConnectTakesSeveralNodes`).
//! - `audit_round2_test.go`: `audit_round2.rs`. 1 in full
//!   (`TestSeedsAreAskedBeforeStrangers`).
//! - `decode_limits_test.go`: `decode_limits.rs`. 2 in full
//!   (`TestASyncReplyOfEmptyBlocksIsRefused`,
//!   `TestTheChainProbeKeepsOnlyWhatItNeeds`). What a piece of work allocated
//!   is counted by an allocator of this test program, for the thread that
//!   asks; Go counts every thread.
//! - `proof_ahead_test.go`: `proof_ahead.rs`. 1 in full
//!   (`TestTheSeedThatAnswersSoonestIsChosen`).
//! - `round12_fixes_test.go`: `round12_fixes.rs`. 2 in full
//!   (`TestOnlySoManyNodesThatMerelyConnectedAreAskedInOnePass`,
//!   `TestAnAnswerAboutBlocksFromANamedNodeKeepsAPrivateNodeToIt`; the node
//!   that answers is a web server that says its height and work).
//! - `round7_recheck_test.go`: `round7_recheck.rs`. 1 in full
//!   (`TestRecheckSourcesThatWentAwayAreForgotten`).
//! - The parts about sources of four tests that other folders hold in part,
//!   each named after the Go test with `_the_part_about_sources` added:
//!   `chain_ask.rs` (`TestNodesAskedDownAConnectionTakeTurns` and
//!   `TestAQuestionIsLetGoWhenItsConnectionClosesOrItsAnswerFindsNoRoom`,
//!   the rest in `go_relay\chain_ask.rs`), `own_address.rs`
//!   (`TestANodeDoesNotTreatItselfAsAPeer`, the rest in
//!   `go_standing\own_address.rs`), `private_node.rs`
//!   (`TestAPrivateNodeCallsTheSeedsAndNoOtherNodeUntilTheSeedsGoQuiet`, the
//!   rest in `go_private\private_node.rs`) and `round13_fixes.rs`
//!   (`TestAnAddressThatIsShutOutEarnsNothingAndIsAskedNothing`, the rest in
//!   `go_standing\round13_fixes.rs`).
//!
//! Left out, and why:
//!
//! - `TestANodeAtTheStartCountsAsAnAnswer` (`audit_round3_test.go`): it asks
//!   `probePeerHeights`, `decideMiningHold` and `miningReadinessGateways`,
//!   which decide whether a miner is held back. They are the mining side of
//!   the node, and are in no Rust crate.
//! - In `round13_fixes.rs` the part of the shut-out test about a transfer
//!   posted to the page of the sync server (answered 403 from a shut-out
//!   address) needs that server, which is not ported.
//! - In `private_node.rs` the check of which error a refused call gave
//!   (`errPrivateNodeDoesNotCall`) is not about sources and is still left
//!   out: `Mesh::dial` gives nothing, and does not say why.
//!
//! Two of the parts about sources can show little. That a source whose answer
//! was no answer, or found no room, is not set aside (`chain_ask.rs`), holds
//! because the asking has no way to reach the table of sources set aside,
//! which is the pass's. The tests check that a table beside the asking was not
//! told.

mod audit_fairlaunch;
mod audit_round2;
mod chain_ask;
mod common;
mod decode_limits;
mod own_address;
mod private_node;
mod proof_ahead;
mod round12_fixes;
mod round13_fixes;
mod round7_recheck;

#[global_allocator]
static ALLOCATOR: common::Counting = common::Counting;
