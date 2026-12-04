//! The Go program's own tests of what a node makes of a block that came from
//! another node, translated one for one (see
//! `crates\cvn-core\tests\TRANSLATING.md` for the rules).
//!
//! The piece is `crates\cvn-node\src\arrivals.rs` (`Arrivals`:
//! `block_carries_bad_work`, `block_arrived`, `place_after_its_parent`,
//! `place_wire_block`, `process_incoming_network_block`) on top of `Keeper`
//! and `Races`, with the real tables of `cvn_net::relay::Relay` and
//! `cvn_net::standing::Standing` behind the `Networking` trait. The Go files
//! are `blockchain_core.go`, `block_relay.go`, `security_harness.go` and
//! `peer_standing.go`. `neighbours.rs` says what stands in for networking.
//!
//! Each file here is named after the Go test file its tests come from. A Go
//! test is translated here when it calls `processWireBlockFrom`,
//! `placeWireBlock`, `ProcessIncomingNetworkBlock`,
//! `ProcessIncomingWireBlockWithDelay`, `blockCarriesBadWork`,
//! `placeAfterItsParent`, `placeAfterItsParentFrom` or
//! `queueIncomingTransfer`. Some of them were translated before with this
//! part stood in for; they are translated in full here.
//!
//! - `audit_genesis.rs`: `TestGenesisBlockCannotBeReplaced`.
//! - `audit_launch.rs`: `TestBadWorkBesideOurTipIsHeldAgainstThePeer`.
//! - `audit_round3.rs`: `TestNoPeerIsJudgedWhileTheChainIsChanging`.
//! - `chain_work.rs`: `TestBlockFromAnotherBranchDoesNotRemoveOurTip`.
//! - `own_damage.rs`: `TestTheSenderOfABlockThisNodeCouldNotCheckIsNotRefused`.
//! - `peer_rules.rs`: `TestPeersAreJudgedOnlyOnWhatIsCertain`.
//! - `peer_standing.rs`: three tests.
//! - `round12_fixes.rs`: `TestOnlySoManyBlocksAreKeptWaitingForAParent`.
//! - `round13_fixes.rs`: three tests.
//! - `round6_findings.rs`:
//!   `TestRound6HonestSourceIsSetAsideWhenARivalBlockIsAdoptedDuringTheDownload`.
//! - `round6_fixes.rs`: `TestARivalOfTheNewestBlockIsNotKeptWaiting`.

#[path = "../../../cvn-core/tests/common/mod.rs"]
mod common;
#[path = "../go_pass/helpers.rs"]
mod helpers;
#[path = "../go_pass/node.rs"]
mod node;
#[path = "../support/mod.rs"]
mod support;

mod audit_genesis;
mod audit_launch;
mod audit_round3;
mod chain_work;
mod neighbours;
mod own_damage;
mod peer_rules;
mod peer_standing;
mod round12_fixes;
mod round13_fixes;
mod round6_findings;
mod round6_fixes;
