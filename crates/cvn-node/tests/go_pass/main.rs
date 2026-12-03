//! The Go program's own tests of catching up, translated one for one (see
//! `crates\cvn-core\tests\TRANSLATING.md` for the rules).
//!
//! The piece is the pass that changes the chain, the download when a node
//! starts, and what a node does when its own file is in the way: the Go
//! files `sync_pass.go`, `own_damage.go` and `proof_ahead.go`, which are
//! the Rust crate `cvn-node`. `node.rs` says what stands in for the Go
//! helpers; each other file here is named after the Go file its tests come
//! from, and says at its top which tests it holds and which it leaves out.
//!
//! - `helpers.rs`: what only some of these tests need (`OwnNode`, a node with
//!   a node heard from that is not a seed, its own number of cores for proofs
//!   and RandomX that works hashes out for real; the state of a chain; the
//!   competing branches; another address for a stand-in).
//! - `audit_sync.rs`: all four tests.
//! - `audit_fairlaunch.rs`: four tests, all of them.
//! - `audit_round2.rs`: both tests of whether a pass pauses the node.
//! - `audit_round3.rs`: three tests of start-up and a source that stops
//!   answering.
//! - `chain_ask.rs` is not here: its one test of the list,
//!   `TestABlockThatCameDuringAChangeOfChainIsFetchedFromAMinerThatCannotBeCalled`,
//!   needs a connection to a node that cannot be called (wire sources, a
//!   block arriving down it, and the node's own serving of the connection).
//! - `damaged_file.rs`: four tests that run a pass on a damaged file. Left
//!   out: `TestABackupThatCarriesTheNoteOfAnUnfinishedDownloadPassesAndKeepsItWhenRestored`
//!   (writing, checking and restoring a backup).
//! - `own_damage_pass.rs`: both tests.
//! - `own_damage.rs`: four tests, one of them in part (what becomes of a
//!   block from another node).
//! - `place_on_tip.rs`: both tests, the first with one check left out (a pass
//!   changing the chain cannot be said by a test).
//! - `proof_ahead.rs`: four tests, two of them in part.
//! - `round12_fixes.rs`: `TestTwoSeedsSettleWhatAPrivateNodeDownloaded`. Left
//!   out: `TestOnlySoManyBlocksAreKeptWaitingForAParent`.
//! - `round13_fixes.rs`: five tests, two of them in part.
//! - `round6_findings.rs`: three tests, one of them in part. Left out:
//!   `TestRound6TwoNodesBehindOneAddressAreBothSentABlock`.
//! - `round6_fixes.rs`: one test.
//! - `round7_fixes.rs`: eight tests.
//! - `round7_recheck.rs`: two tests. Left out:
//!   `TestRecheckAFullTableKeepsABlockBeingFetched`.

#[path = "../../../cvn-core/tests/common/mod.rs"]
mod common;
#[path = "../support/mod.rs"]
mod support;

mod audit_fairlaunch;
mod audit_round2;
mod audit_round3;
mod audit_sync;
mod damaged_file;
mod helpers;
mod node;
mod own_damage;
mod own_damage_pass;
mod place_on_tip;
mod proof_ahead;
mod round12_fixes;
mod round13_fixes;
mod round6_findings;
mod round6_fixes;
mod round7_fixes;
mod round7_recheck;
