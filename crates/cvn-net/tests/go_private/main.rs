//! Tests of private and public nodes, and of the connections a node keeps
//! open, translated one for one from the Go program's tests (see
//! `crates\cvn-core\tests\TRANSLATING.md` for the rules).
//!
//! The piece is the Go files `private_node.go` and `relay_uplink.go`, which
//! are the Rust modules `private` (`Privacy`, `Neighbours`, `PrivacyWatch`,
//! `privacy_requested`, the two marks) and `uplink` (`Uplinks`, and
//! `Mesh::run_uplink`, `Mesh::open_uplinks`). The Go files with the tests, all
//! in `E:\cvn_node\node`, and where each went:
//!
//! - `private_node_test.go`: `private_node.rs`. All 7 in full, except one in
//!   part (`TestAPrivateNodeCallsTheSeedsAndNoOtherNodeUntilTheSeedsGoQuiet`:
//!   the two checks that go through the sync pass's sources, and which error
//!   the refused call gave).
//! - `round12_fixes_test.go`: `round12_fixes.rs`. 6 in full: the 5 asked for,
//!   and `TestAnEntryOfAnotherNodesListIsTakenOnlyAtTheNetworksPortAndWrittenOneWay`,
//!   whose half about whom a node trusts (`isTrustedAddress`) the folder
//!   `go_standing` left out.
//! - `round6_findings_test.go`: `round6_findings.rs`. 1 in full.
//! - `round13_fixes_test.go`: `round13_fixes.rs`. 1 in full.
//! - `after_a_cut_test.go`: `after_a_cut.rs`. 1 in full.
//! - `chain_ask_test.go`: `chain_ask.rs`. 1 in full (in `go_relay` it is in
//!   part, because the uplink was not ported; here it goes through
//!   `Mesh::run_uplink`).
//!
//! In all 17 are translated: 16 in full and 1 in part.
//!
//! Left out, and why. Other tests of the Go files call one of the functions
//! of this piece, and are not here:
//!
//! - `TestAnAnswerAboutBlocksFromANamedNodeKeepsAPrivateNodeToIt`
//!   (`round12_fixes_test.go`): the private node learns that the node its
//!   owner named is there from an answer about blocks (`peerChainStatus`, a
//!   question put over HTTP). The sync pass and the HTTP side are not ported.
//! - `TestANodeTakesABetterBranchFromAMinerThatCannotBeCalled`,
//!   `TestANodeFarBehindCatchesUpFromAMinerThatCannotBeCalled` and
//!   `TestABlockThatCameDuringAChangeOfChainIsFetchedFromAMinerThatCannotBeCalled`
//!   (`chain_ask_test.go`): they use `asAPrivateNode`, but what they test is
//!   the sync pass taking a branch, or a missed block, on a real chain, down
//!   a connection. Placing a block and the pass are not ported.
//! - `TestWhoMayBeAskedDownAConnection` and the other tests of `chain_ask_test.go`
//!   are of `Asks` (`go_relay`), and none of them calls a function of this
//!   piece.
//! - The other tests of `round12_fixes_test.go` that use `asAPrivateNode`
//!   (`TestAFullListOfNodesHeardFromNeverLosesASeedAndStillTakesANewNode`,
//!   `TestAPrivateNodesBlockIsOfferedToTheSeedsWhenItKnowsTwoHundredOtherNodes`,
//!   `TestOnlySoManyNodesThatMerelyConnectedAreAskedInOnePass`,
//!   `TestTwoSeedsSettleWhatAPrivateNodeDownloaded`) call none of the
//!   functions named for this piece, or call the sync pass; the first two are
//!   in `go_relay`.
//! - `answer_key_uplink_test.go` and `answer_key_mesh_test.go`: they are not
//!   tests of a rule. They are the programs that wrote the answers in
//!   `vectors\uplink.json` and `vectors\mesh.json`, by running the Go
//!   functions (`privacyRequested`, `mayCall`, `considerCallingBack`,
//!   `runRelayUplink`, `peersToPassOn`). The Rust side of them is
//!   `tests\uplink.rs` and `tests\mesh.rs`.
//! - No Go test calls `runRelayUplinkManager`, `seedsHaveGoneQuiet` or
//!   `runPrivacyWatch`, so the Rust `Mesh::open_uplinks`, `Uplinks::to_open`
//!   and `PrivacyWatch` are met by none of these tests.
//!
//! How the tests stand in for the rest of the node:
//!
//! - `common::TestNode` is the rest of the node: a chain that is a list of
//!   made-up blocks, and every question about other nodes handed to the
//!   program's own `Neighbours`. So `may_call`, `peers_to_pass_on`,
//!   `consider_calling_back`, `note_peer_answered` and the rest are the real
//!   code. `Neighbours::join` wires an address's being the node's own, and a
//!   call back, to the networking, as in a node; `common::call_instead` puts a
//!   call of the test's own in place of the call back, as the Go tests
//!   replace `callPeerBack`.
//! - The Go program reads the clock. Where a Go test puts a clock back by
//!   hand, the test hands a later moment to `Privacy` instead; where it waits
//!   on a real connection (a hello every fifteen seconds, a far end that
//!   hangs up), the test waits in real time as Go does. The longest is
//!   `a_private_node_closes_a_connection_to_another_node_once_the_seeds_answer_again`,
//!   which waits for the node's hello (up to about twenty seconds), and
//!   `round6_an_uplink_has_no_message_allowance` (about ten seconds).
//! - A table of the Go program that a test clears with `asAPrivateNode` is a
//!   new node here. A test that changes `Params.SeedHosts` part-way
//!   (`TestAPrivateNodeCallsTheSeedsAndNoOtherNodeUntilTheSeedsGoQuiet`) goes
//!   on with a `Privacy` made for the new settings, in the same state.

mod after_a_cut;
mod chain_ask;
mod common;
mod private_node;
mod round12_fixes;
mod round13_fixes;
mod round6_findings;
