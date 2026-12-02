//! Tests of how a block and a transfer travel between nodes, translated one
//! for one from the Go program's tests (see
//! `crates\cvn-core\tests\TRANSLATING.md` for the rules).
//!
//! The piece is the Go files `block_relay.go`, `chain_ask.go` and the rest of
//! `gossip_mesh.go`, which are the Rust modules `talk`, `line`, `relay`,
//! `asks`, `chain` and `mesh`. The Go files with the tests, all in
//! `E:\cvn_node\node`, with how many tests of each are here in full, in
//! part, and left out:
//!
//! - `block_relay_test.go`: `block_relay.rs`. 5 in full.
//! - `relay_repairs_test.go`: `relay_repairs.rs`. 4 in full.
//! - `after_a_cut_test.go`: `after_a_cut.rs`. 5 in full, 1 left out.
//! - `chain_ask_test.go`: `chain_ask.rs`. 4 in full, 3 in part, 3 left out.
//! - `round6_findings_test.go`: `round6_findings.rs`. 3 in full. (The other
//!   five call none of the Go functions of this piece.)
//! - `round6_fixes_test.go`: `round6_fixes.rs`. 2 in full, 1 in part. (The
//!   other two call none of them.)
//! - `round7_fixes_test.go`: `round7_fixes.rs`. 2 in full. (The other twelve
//!   call none of them.)
//! - `round7_recheck_test.go`: `round7_recheck.rs`. 1 in full. (The other
//!   three call none of them.)
//! - `round12_fixes_test.go`: `round12_fixes.rs`. 3 in full, 2 in part. (The
//!   other thirteen call none of them.)
//! - `round13_fixes_test.go`: `round13_fixes.rs`. 4 in full. (The
//!   other seventeen call none of them, or are about the room a message
//!   takes, which `go_wire` holds.)
//! - `private_node_test.go`: `private_node.rs`. 2 in part, 1 left out. (The
//!   other four call none of the Go functions of this piece.)
//! - `frame_room_test.go`: `frame_room.rs`. 2 in part. (Nine of the others
//!   are in `go_wire`, and so is a version of the first of the two that
//!   stands in for the connection.)
//! - `reviewer_notes_test.go`: nothing here. None of its three calls a Go
//!   function of this piece.
//!
//! In all 43 are translated: 33 in full and 10 in part. 5 are left out.
//!
//! Left out, and why:
//!
//! - `TestASeedThatCouldNotBeCalledIsTriedAgainSoonerThanAStranger`
//!   (`after_a_cut_test.go`): it is about `relayRetryWait`, the wait before
//!   an uplink calls a node again. The uplinks are not ported.
//! - `TestANodeTakesABetterBranchFromAMinerThatCannotBeCalled`,
//!   `TestANodeFarBehindCatchesUpFromAMinerThatCannotBeCalled` and
//!   `TestABlockThatCameDuringAChangeOfChainIsFetchedFromAMinerThatCannotBeCalled`
//!   (`chain_ask_test.go`): each is the sync pass taking a branch, or a
//!   missed block, from a miner down its connection, on a real chain. The
//!   chain, placing a block and the pass are not ported.
//! - `TestANodePassesOnOnlySeedsAndNodesThatAnsweredACall`
//!   (`private_node_test.go`): it is `peersToPassOn`, and what a node has
//!   noted of the nodes that answered a call. Both are the node's own part
//!   (`private_node.go`), which is not ported.
//!
//! In part (each test's doc comment says which checks are not made):
//!
//! - what the Go node counts and the Rust node does not
//!   (`framesWithoutRoom`), and the places to decode a large block
//!   (`largeBlockDecodes`, not ported; a node busy with a message stands in
//!   for it): the two tests of `frame_room.rs`;
//! - what the Go test leaves to the sync pass (`syncSourceTiers`,
//!   `syncSourceIsSetAside`): two tests of `chain_ask_test.go`;
//! - what the Go test leaves to the opening of a connection by a node
//!   (`runRelayUplink`): one test of `chain_ask_test.go`;
//! - what is placing a block (`placeAfterItsParent`: the rule that a parent
//!   is held, and the wait that gives the place back by itself): one test of
//!   `round6_fixes_test.go` and one of `round12_fixes_test.go`;
//! - what is the private-node rules (`mayCall`, `peerHasAnswered`,
//!   `peersToPassOn`, `considerCallingBack`): one test of
//!   `round12_fixes_test.go` and two of `private_node_test.go`.
//!
//! How the tests stand in for the rest of the node:
//!
//! - `common::TestNode` is the rest of the node: a chain that is a list of
//!   made-up blocks (`made_up_chain`), and a note of everything networking
//!   handed over. A made-up block has only what a block that is handed over
//!   and read again needs.
//! - The Go tests call the handlers of a message directly, with the name of
//!   the address the message is said to come from, and every connection of a
//!   test comes from 127.0.0.1. So the helpers `handle_block_announcement`,
//!   `follow_announced_block`, `ask_for_missing_parent` and
//!   `handle_block_request` in `common.rs` read the message, or work out the
//!   parent, and hand it to the program's own `Mesh::follow` / `follow_at`
//!   (a request is answered by `Relay::block_to_hand_over`). A test that is
//!   of the whole of `serve_inbound` goes through `serve_inbound` itself: it
//!   uses `common::connect_to`, and its doc comment says so. The room that
//!   strangers' large messages share is put in the `Mesh` by the test
//!   (`common::mesh_with_strangers_room`).
//! - A table of the Go program that a test clears with `freshBlockRelay` is
//!   a new `Mesh` here. A test that puts an entry into a table by hand does
//!   it by asking the table, with the moment handed in.
//! - Where the Go test waits for a node's own pause (four seconds before it
//!   asks the next node, a second for a node to say that it understands
//!   announcements), the test waits in real time, as the Go test does. The
//!   tests that wait the longest are
//!   `an_address_with_many_lines_holds_one_place_for_a_block` (twelve
//!   seconds, which the Go test also waits),
//!   `round6_the_honest_announcer_is_never_asked` and
//!   `a_block_asked_for_down_a_closed_line_is_asked_for_again_down_a_live_one`
//!   (about ten), and several of about five.

mod after_a_cut;
mod block_relay;
mod chain_ask;
mod common;
mod frame_room;
mod private_node;
mod relay_repairs;
mod round12_fixes;
mod round13_fixes;
mod round6_findings;
mod round6_fixes;
mod round7_fixes;
mod round7_recheck;
