//! Tests worked out by hand from the Go code for what a node makes of a
//! block or a transfer that came from another node
//! (`crates\cvn-node\src\arrivals.rs`), where neither the recorded answers
//! (`arrivals.rs`) nor the Go program's own tests (`go_arrivals`) reach:
//! the glue over a real mesh, a wait for a parent that runs out, the second
//! door asked by itself, and what follows when a block is stored.
//!
//! Each test says which lines of the Go program it was worked out from.

#[path = "../../cvn-core/tests/common/mod.rs"]
mod common;
#[path = "go_pass/helpers.rs"]
mod helpers;
#[path = "go_arrivals/neighbours.rs"]
mod neighbours;
#[path = "go_pass/node.rs"]
mod node;
#[path = "support/mod.rs"]
mod support;

use std::collections::HashSet;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use cvn_core::block::{block_hash, block_size_bytes, sibling_wins};
use cvn_core::chain::Verdict;
use cvn_core::difficulty::HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS;
use cvn_core::records::height_key;
use cvn_core::transfer::coin_key;
use cvn_core::wallet::build_signed_transfer;
use cvn_core::wire::{Block, Transaction};
use cvn_net::chain::{Chain, Node};
use cvn_net::line::Line;
use cvn_net::mesh::Mesh;
use cvn_net::params::NetParams;
use cvn_net::relay::{BLOCK_FETCH_PATIENCE, Follow};
use cvn_net::standing::Standing;
use cvn_net::talk::Announcement;
use cvn_node::arrivals::{Arrivals, MeshSide, Networking, Placing};
use cvn_node::races::Races;
use cvn_node::said::AskedBlockOutcome;
use cvn_node::{Clock, Keeper, Others, Said};
use cvn_store::{StoredChain, Table};
use num_bigint::BigUint;

use common::{cvn, generate_key_pair, test_address};
use helpers::DATED;
use neighbours::{Arriving, RealNeighbours, a_line, arriving};
use node::{Mined, start_test_node};
use support::StandIn;

// ---------------------------------------------------------------------------
// What the tests are built from
// ---------------------------------------------------------------------------

/// A node with `count` blocks on its first, and the date of the newest.
fn a_chain_of_blocks(count: usize) -> (Mined, i64) {
    let mut mined = start_test_node("devnet");
    let mut timestamp = mined.network().genesis_timestamp + 100;
    for _ in 0..count {
        timestamp += 45;
        mined.extend_test_chain(timestamp, &test_address("early"), &[]);
    }
    (mined, timestamp)
}

/// The next two blocks of the node's chain, the second on the first, with
/// neither given to the node.
fn a_parent_and_its_child(mined: &mut Mined, timestamp: i64) -> (Block, Block) {
    let parent = mined.mine_test_block(timestamp + 45, &test_address("parent"), &[], 0);
    assert!(
        mined.shadow.store(parent.clone()),
        "set-up: the miner's copy did not take the parent"
    );
    let child = mined
        .shadow
        .mine_test_block(timestamp + 90, &test_address("child"), &[], 0);
    assert_eq!(child.prev_hash, parent.hash, "set-up: the child's parent");
    (parent, child)
}

/// Whether a pass was asked for because of a block within the last thirty
/// seconds: a request made now is then turned away
/// (`requestSyncPassForBlock`, `sync_pass.go:813`). Asking uses the request
/// up, so a test asks once, at its end.
fn a_pass_was_asked_for(keeper: &Arc<Keeper>) -> bool {
    keeper.wait_for_background();
    !keeper.requests.request_for_block(keeper.clock.unix())
}

fn until(what: impl Fn() -> bool, within: Duration) -> bool {
    let end = Instant::now() + within;
    while Instant::now() < end {
        if what() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    what()
}

fn hashes_passed_on(near: &neighbours::RealNeighbours) -> Vec<String> {
    near.blocks_passed_on
        .lock()
        .unwrap()
        .iter()
        .map(|block| block.hash.clone())
        .collect()
}

/// A block that is nothing but its place: no work was done for it.
fn a_made_up_block(height: i64, hash: char, prev_hash: &str) -> Block {
    Block {
        version: 1,
        height,
        hash: hash.to_string().repeat(64),
        prev_hash: prev_hash.to_string(),
        ..Block::default()
    }
}

/// A node as the mesh sees it: the chain is the keeper's, and what arrives
/// goes to `Arrivals`. The rest is what a node with nobody to talk to says.
struct Joined {
    keeper: Arc<Keeper>,
    arrivals: OnceLock<Arc<Arrivals>>,
}

impl Joined {
    fn arrivals(&self) -> &Arc<Arrivals> {
        self.arrivals.get().expect("the arrivals are set")
    }
}

impl Chain for Joined {
    fn tip(&self) -> (i64, String) {
        Chain::tip(&*self.keeper)
    }
    fn block_at(&self, height: i64) -> Option<Block> {
        Chain::block_at(&*self.keeper, height)
    }
    fn is_changing(&self) -> bool {
        Chain::is_changing(&*self.keeper)
    }
    fn work_through(&self, height: i64) -> String {
        Chain::work_through(&*self.keeper, height)
    }
    fn held_still(&self, read: &mut dyn FnMut()) {
        Chain::held_still(&*self.keeper, read);
    }
}

impl Node for Joined {
    fn block_carries_bad_work(&self, block: &Block) -> bool {
        self.arrivals().block_carries_bad_work(block)
    }
    fn block_arrived(&self, block: Block, from: &str) {
        self.arrivals().block_arrived(block, from);
    }
    fn transfer_arrived(&self, transfer: Transaction, from: &str) {
        self.arrivals().transfer_arrived(transfer, from);
    }
    fn is_private(&self) -> bool {
        false
    }
    fn may_call(&self, _address: &str) -> bool {
        false
    }
    fn hello(&self) -> String {
        "PEER_PING:DISCOVERY_REQUEST".to_string()
    }
    fn consider_calling_back(&self, _address: &str) {}
    fn peers_to_pass_on(&self, _heard_from: Vec<String>) -> Vec<String> {
        Vec::new()
    }
    fn note_answer_from(&self, _address: &str) {}
    fn note_peer_answered(&self, _address: &str, _listed: &[String]) {}
    fn is_trusted_address(&self, _address: &str) -> bool {
        false
    }
    fn remember_reachable_peer(&self, _address: &str) {}
    fn forget_cached_peer(&self, _address: &str) {}
}

/// A real mesh over a node's keeper, with nobody connected and nobody heard
/// from, and the arrivals that speak to it.
fn joined_to_a_mesh(mined: &Mined) -> (Arc<Mesh<Joined>>, Arc<Arrivals>) {
    let keeper = Arc::clone(&mined.node.keeper);
    let node = Arc::new(Joined {
        keeper: Arc::clone(&keeper),
        arrivals: OnceLock::new(),
    });
    let mesh = Arc::new(Mesh::new(
        NetParams::devnet(),
        mined.network().clone(),
        Arc::clone(&node),
        Standing::new(|_| false),
    ));
    let arrivals = Arc::new(Arrivals::new(
        keeper,
        Arc::new(Races::new()),
        Arc::new(MeshSide(Arc::downgrade(&mesh))) as Arc<dyn Networking>,
    ));
    assert!(node.arrivals.set(Arc::clone(&arrivals)).is_ok());
    (mesh, arrivals)
}

// ---------------------------------------------------------------------------
// a. Through a real mesh
// ---------------------------------------------------------------------------

// Go: `placeWireBlock` (`blockchain_core.go:283` to `287`): a block on the
// newest block is placed, `holdSenderToBlock` gives its sender a good record
// (`noteGoodBlockFrom`), and `BroadcastNewBlock` keeps it ready to hand over
// (`rememberBlockPassedOn`). Here the tables are the mesh's own.
#[test]
fn through_the_mesh_a_sound_block_is_placed_and_its_sender_has_a_good_record() {
    const SENDER: &str = "203.0.113.30";
    let (mut mined, timestamp) = a_chain_of_blocks(2);
    let (mesh, arrivals) = joined_to_a_mesh(&mined);
    let block = mined.mine_test_block(timestamp + 45, &test_address("next"), &[], 0);
    assert!(mesh.relay.recent_block_payload(&block.hash).is_none());

    mesh.node.block_arrived(block.clone(), SENDER);
    arrivals.keeper.wait_for_background();

    assert_eq!(mined.tip().hash, block.hash, "the block was not placed");
    assert!(
        mesh.has_good_record(SENDER),
        "no good record for the sender"
    );
    assert!(!mesh.is_refused(SENDER));
    assert!(
        mesh.relay.recent_block_payload(&block.hash).is_some(),
        "the block was not passed on: it is not kept ready to hand over"
    );
}

// Go: `holdSenderToBlock` (`peer_standing.go:228` to `233`): the sender of a
// block that stands on the newest block and breaks a rule is refused, and
// `banPeer` tells the owner. Through the mesh the owner's sentence is the
// mesh's to keep.
#[test]
fn through_the_mesh_the_sender_of_a_block_that_breaks_a_rule_is_refused_and_the_owner_told() {
    const SENDER: &str = "203.0.113.31";
    let (mut mined, timestamp) = a_chain_of_blocks(2);
    let (mesh, arrivals) = joined_to_a_mesh(&mined);
    let tip = mined.tip();
    let too_rich = mined.mine_test_block(
        timestamp + 45,
        &test_address("greedy"),
        &[],
        common::cvn("1000"),
    );
    let _ = mesh.take_said();

    mesh.node.block_arrived(too_rich.clone(), SENDER);
    arrivals.keeper.wait_for_background();

    assert_eq!(mined.tip().hash, tip.hash, "the newest block changed");
    assert!(mesh.is_refused(SENDER), "the sender was not refused");
    assert!(!mesh.has_good_record(SENDER));
    assert!(mesh.relay.recent_block_payload(&too_rich.hash).is_none());
    let said = mesh.take_said();
    assert_eq!(said.len(), 1, "what the owner was told: {said:?}");
    let sentence = format!("{:?}", said[0]);
    assert!(
        sentence.contains(&format!(
            "sent block #{}, which stands on this node's newest block and breaks a rule of the chain",
            too_rich.height
        )),
        "{sentence}"
    );
}

// Go: the checker of `queueIncomingTransfer` (`block_relay.go:551` to `555`)
// and `holdSenderToTransfer` (`peer_standing.go:242`): a transfer that is not
// sound in itself is a fault of two points (`faultBadTransfer`), and ten
// points shut an address out. A transfer with nothing in it is not sound in
// itself, so the fifth gets its sender refused, and the first four do not.
#[test]
fn through_the_mesh_five_transfers_that_are_not_sound_in_themselves_get_their_sender_refused() {
    const SENDER: &str = "203.0.113.32";
    let (mined, _) = a_chain_of_blocks(1);
    let (mesh, _arrivals) = joined_to_a_mesh(&mined);
    for sent in 1..=4 {
        mesh.node.transfer_arrived(Transaction::default(), SENDER);
        assert!(!mesh.is_refused(SENDER), "refused after {sent}");
    }
    // Nobody at all is held to anything.
    mesh.node.transfer_arrived(Transaction::default(), "");
    assert!(!mesh.is_refused(SENDER));
    mesh.node.transfer_arrived(Transaction::default(), SENDER);
    assert!(mesh.is_refused(SENDER), "not refused after five");
}

// Go: `placeAfterItsParentFrom` (`block_relay.go:583` to `629`). The parent
// was announced and asked for, so it is in the table of fetches. Its child
// arrives first: it is kept (one place of the table of kept blocks is
// taken) and the newest block does not move. The parent arrives: the kept
// child sees it held within 25 milliseconds, gives its place back and is
// placed on it, and its own sender has the good record for it. The whole
// wait is 2 * blockFetchPatience = 8 seconds; the child must not wait that
// out once its parent is here.
#[test]
fn through_the_mesh_a_block_that_overtook_its_parent_is_kept_and_placed_when_the_parent_comes() {
    const PARENT_FROM: &str = "203.0.113.33";
    const CHILD_FROM: &str = "203.0.113.34";
    let (mut mined, timestamp) = a_chain_of_blocks(2);
    let (mesh, arrivals) = joined_to_a_mesh(&mined);
    let before = mined.tip();
    let (parent, child) = a_parent_and_its_child(&mut mined, timestamp);
    let (line, _far) = a_line();
    mesh.relay.follow_announced_block(
        &line,
        PARENT_FROM,
        &Announcement {
            height: parent.height,
            hash: parent.hash.clone(),
        },
        false,
        Instant::now(),
    );
    assert!(mesh.relay.followed(&parent.hash).is_some(), "set-up");

    mesh.node.block_arrived(child.clone(), CHILD_FROM);
    assert_eq!(mesh.relay.kept_in_all(), 1, "the child is not kept");
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(arrivals.keeper.tip().hash, before.hash);
    assert_eq!(mesh.relay.kept_in_all(), 1);

    let parent_came = Instant::now();
    mesh.node.block_arrived(parent.clone(), PARENT_FROM);
    let keeper = Arc::clone(&arrivals.keeper);
    assert!(
        until(|| keeper.tip().hash == child.hash, Duration::from_secs(3)),
        "the child was not placed within three seconds of its parent: the newest block is #{}",
        keeper.tip().height
    );
    assert!(parent_came.elapsed() < Duration::from_secs(3));
    arrivals.keeper.wait_for_background();
    assert_eq!(mesh.relay.kept_in_all(), 0, "the place was not given back");
    assert!(mesh.has_good_record(PARENT_FROM));
    assert!(
        mesh.has_good_record(CHILD_FROM),
        "the child's sender has no good record: who sent a kept block was forgotten"
    );

    // The child is now the newest block. Say it too was announced and asked
    // for a moment ago, so that it is in the table of fetches. A block that
    // stands on it is not kept: `tip == block.PrevHash` is a parent that is
    // held (`parentIsHeld`, `block_relay.go:595`).
    mesh.relay.follow_announced_block(
        &line,
        CHILD_FROM,
        &Announcement {
            height: child.height,
            hash: child.hash.clone(),
        },
        false,
        Instant::now(),
    );
    let on_the_newest = a_made_up_block(child.height + 1, 'e', &child.hash);
    assert!(
        !arrivals.place_after_its_parent(&on_the_newest, ""),
        "a block that stands on the newest block was kept waiting for it"
    );
    assert_eq!(mesh.relay.kept_in_all(), 0);
}

// The mesh may be gone when the program is ending. Nothing is asked of it
// then, and nothing fails: a block is still placed on the chain.
#[test]
fn with_the_mesh_gone_a_block_is_still_placed_and_nothing_else_is_done() {
    let (mut mined, timestamp) = a_chain_of_blocks(1);
    let (mesh, arrivals) = joined_to_a_mesh(&mined);
    let block = mined.mine_test_block(timestamp + 45, &test_address("next"), &[], 0);
    // The node the mesh holds has the arrivals, and they the mesh only
    // weakly: with the mesh let go, nothing is left of it.
    let side = MeshSide(Arc::downgrade(&mesh));
    drop(mesh);
    assert!(side.0.upgrade().is_none(), "set-up: the mesh is still held");
    assert!(side.note_announced_block_arrived(&block.hash).is_none());
    assert!(
        side.keep_until_parent(&block.prev_hash, &|| false)
            .is_none()
    );
    side.done_keeping(&block.prev_hash);
    side.hold_sender_to_transfer("203.0.113.35", "anything", &|| false);
    side.broadcast_transfer(&Transaction::default());

    arrivals.block_arrived(block.clone(), "203.0.113.35");
    arrivals.keeper.wait_for_background();
    assert_eq!(mined.tip().hash, block.hash);
}

// ---------------------------------------------------------------------------
// b. A wait for a parent that runs out
// ---------------------------------------------------------------------------

// Go: `placeAfterItsParentFrom`, `until := asked.Add(2 * blockFetchPatience)`
// and the loop `for time.Now().Before(until) && !parentIsHeld()`
// (`block_relay.go:590` and `620`). The parent never comes. After eight
// seconds from when it was asked for, the child gives its place back and is
// "placed in the ordinary way": it stands two above the newest block, so a
// pass is asked for (`ProcessIncomingNetworkBlock`, `blockchain_core.go:160`)
// and the newest block stays.
//
// The child was itself announced and asked for. Go: the owner is told that
// it is kept, and nothing more of it. That is mended in the Rust program
// (number 90 in `PARITY.md`): when the wait is over the owner is told that
// it was not placed. It stays marked as arrived, as in the Go program: it
// stands two above the newest block, no copy of it can be placed until a
// pass has run, and the pass that is asked for fetches it.
#[test]
fn a_kept_block_whose_parent_never_comes_is_dealt_with_when_the_wait_is_over() {
    let (mut mined, timestamp) = a_chain_of_blocks(2);
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, near } = arriving(&keeper);
    let before = mined.tip();
    let (parent, child) = a_parent_and_its_child(&mut mined, timestamp);
    let (line, _far) = a_line();
    let asked = Instant::now();
    near.relay.follow_announced_block(
        &line,
        "203.0.113.40",
        &Announcement {
            height: parent.height,
            hash: parent.hash.clone(),
        },
        false,
        asked,
    );
    assert_eq!(
        announced(&near, &line, "203.0.113.41", &child, asked),
        Follow::AskNow
    );
    let _ = keeper.take_said();

    arrivals.block_arrived(child.clone(), "203.0.113.41");
    assert_eq!(near.relay.kept_in_all(), 1, "the child is not kept");
    assert!(
        near.relay.followed(&child.hash).expect("followed").arrived,
        "while it is kept it is marked as arrived"
    );
    // Half-way through the wait it is still kept.
    std::thread::sleep(BLOCK_FETCH_PATIENCE);
    assert_eq!(near.relay.kept_in_all(), 1, "let go after half the wait");

    keeper.wait_for_background();
    let waited = asked.elapsed();
    assert!(
        waited >= 2 * BLOCK_FETCH_PATIENCE - Duration::from_millis(200)
            && waited < 2 * BLOCK_FETCH_PATIENCE + Duration::from_secs(4),
        "the wait was {waited:?}, with twice the patience at {:?}",
        2 * BLOCK_FETCH_PATIENCE
    );
    assert_eq!(near.relay.kept_in_all(), 0, "the place was not given back");
    assert_eq!(keeper.tip().hash, before.hash, "the newest block changed");
    assert!(!near.is_banned("203.0.113.41"));
    // The Go program's answer here is the first sentence alone: number 90
    // in `PARITY.md`.
    assert_eq!(
        told_of_asked_blocks(&keeper, child.height),
        vec![
            AskedBlockOutcome::KeptForItsParent,
            AskedBlockOutcome::NotPlaced {
                bytes: block_size_bytes(mined.network(), &child)
            }
        ]
    );
    assert!(
        near.relay.followed(&child.hash).expect("followed").arrived,
        "a kept block that is left to a pass is no longer marked as arrived"
    );
    assert!(
        a_pass_was_asked_for(&keeper),
        "the child was dropped: no pass was asked for a block two above the newest"
    );
}

// Not the Go program's. Found by the third round of outside review, part R13,
// N-12: one address that announced eight blocks, and then sent two blocks
// on each of them before they came, had all sixteen kept, each by a thread
// that looks every 25 milliseconds for its parent, of the 64 kept in all.
// Now two are kept for one address. The others are dealt with at once as
// blocks that fit nowhere, which costs their sender nothing (they could be
// honest: this node may be behind) and asks for one pass between them. A
// block from another address that overtook its parent is still kept, and
// placed when the parent comes.
#[test]
fn of_blocks_that_overtook_their_parents_two_are_kept_for_one_address_and_another_s_are_placed() {
    const FLOOD: &str = "203.0.113.60";
    const HONEST_PARENT_FROM: &str = "203.0.113.61";
    const HONEST_CHILD_FROM: &str = "203.0.113.62";
    let (mut mined, timestamp) = a_chain_of_blocks(2);
    let (mesh, arrivals) = joined_to_a_mesh(&mined);
    let tip = mined.tip();
    let (line, _far) = a_line();
    let now = Instant::now();
    for parent in 0..8u8 {
        let parent_hash = format!("{:064x}", 0xa000 + u32::from(parent));
        assert_eq!(
            mesh.relay.follow_announced_block(
                &line,
                FLOOD,
                &Announcement {
                    height: tip.height + 1,
                    hash: parent_hash.clone(),
                },
                false,
                now,
            ),
            Follow::AskNow,
            "set-up: parent {parent}"
        );
        for child in 0..2u8 {
            let mut block = a_made_up_block(tip.height + 2, 'c', &parent_hash);
            block.hash = format!("{:064x}", 0xc000 + u32::from(parent) * 2 + u32::from(child));
            mesh.node.block_arrived(block, FLOOD);
        }
    }
    assert_eq!(
        mesh.relay.kept_in_all(),
        2,
        "blocks from one address are kept for their parents past two"
    );
    assert!(
        !mesh.is_refused(FLOOD),
        "the sender was held to blocks that could be honest"
    );
    assert_eq!(
        mesh.standing.lock().unwrap().faults().get(FLOOD),
        None,
        "the sender has fault points for blocks that could be honest"
    );

    // Another address's block, whose parent is on its way, is kept and
    // placed when the parent comes.
    let (parent, child) = a_parent_and_its_child(&mut mined, timestamp);
    mesh.relay.follow_announced_block(
        &line,
        HONEST_PARENT_FROM,
        &Announcement {
            height: parent.height,
            hash: parent.hash.clone(),
        },
        false,
        Instant::now(),
    );
    mesh.node.block_arrived(child.clone(), HONEST_CHILD_FROM);
    assert_eq!(mesh.relay.kept_in_all(), 3, "the honest child is not kept");
    mesh.node.block_arrived(parent.clone(), HONEST_PARENT_FROM);
    let keeper = Arc::clone(&arrivals.keeper);
    assert!(
        until(|| keeper.tip().hash == child.hash, Duration::from_secs(3)),
        "the honest child was not placed when its parent came"
    );
    // A pass was asked for, once, for all those that fit nowhere.
    assert!(a_pass_was_asked_for(&keeper));
    assert_eq!(mesh.relay.kept_in_all(), 0, "a place was not given back");
}

// ---------------------------------------------------------------------------
// c. The second door, asked by itself
// ---------------------------------------------------------------------------

// Go: `ProcessIncomingNetworkBlock` (`blockchain_core.go:123` to `171`). It
// is reached from `placeWireBlock` only for a block that neither stands on
// the newest block nor beside it, so its last lines are never reached that
// way. Asked by itself, a block on the newest block is placed and passed on
// (`placeOnTip` and `BroadcastNewBlock`, line 168), and nobody is held to it.
#[test]
fn by_the_second_door_a_block_on_the_newest_block_is_placed_and_passed_on() {
    let (mut mined, timestamp) = a_chain_of_blocks(2);
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, near } = arriving(&keeper);
    let block = mined.mine_test_block(timestamp + 45, &test_address("next"), &[], 0);

    arrivals.process_incoming_network_block(&block);
    keeper.wait_for_background();

    assert_eq!(keeper.tip().hash, block.hash, "the block was not placed");
    assert_eq!(hashes_passed_on(&near), vec![block.hash.clone()]);
    assert!(!a_pass_was_asked_for(&keeper), "a pass was asked for");
}

// Go: line 168 again: `placeOnTip(incomingBlock)` must say yes before the
// block is passed on. A block on the newest block that breaks a rule is not
// placed and not passed on, and by this door nobody is held to it.
#[test]
fn by_the_second_door_a_block_that_breaks_a_rule_is_neither_placed_nor_passed_on() {
    let (mut mined, timestamp) = a_chain_of_blocks(2);
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, near } = arriving(&keeper);
    let tip = mined.tip();
    let too_rich = mined.mine_test_block(
        timestamp + 45,
        &test_address("greedy"),
        &[],
        common::cvn("1000"),
    );

    arrivals.process_incoming_network_block(&too_rich);
    keeper.wait_for_background();

    assert_eq!(keeper.tip().hash, tip.hash, "the newest block changed");
    assert!(hashes_passed_on(&near).is_empty());
    assert!(!a_pass_was_asked_for(&keeper), "a pass was asked for");
}

// Go: lines 164 to 167: a block one above the newest block that names
// another parent starts a pass, and is not placed.
#[test]
fn by_the_second_door_a_block_one_above_on_another_parent_asks_for_a_pass() {
    let (mut mined, timestamp) = a_chain_of_blocks(2);
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, near } = arriving(&keeper);
    let tip = mined.tip();
    let mut elsewhere = mined.mine_test_block(timestamp + 45, &test_address("next"), &[], 0);
    elsewhere.prev_hash = "c".repeat(64);

    arrivals.process_incoming_network_block(&elsewhere);
    keeper.wait_for_background();

    assert_eq!(keeper.tip().hash, tip.hash);
    assert!(hashes_passed_on(&near).is_empty());
    assert!(a_pass_was_asked_for(&keeper), "no pass was asked for");
}

// Go: lines 124 to 126 and 150 to 152: the first block, a block below
// nought and a block below the newest are left alone: no pass is asked for
// and the newest block stays.
#[test]
fn by_the_second_door_the_first_block_and_a_block_below_the_newest_are_left_alone() {
    let (mined, _) = a_chain_of_blocks(3);
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, near } = arriving(&keeper);
    let tip = mined.tip();
    let first = keeper.block_at(0).expect("the first block");
    for (height, hash) in [(0, 'a'), (-1, 'b'), (1, 'c')] {
        arrivals.process_incoming_network_block(&a_made_up_block(height, hash, &first.hash));
    }
    keeper.wait_for_background();
    assert_eq!(keeper.tip().hash, tip.hash);
    assert!(hashes_passed_on(&near).is_empty());
    assert!(!a_pass_was_asked_for(&keeper), "a pass was asked for");
}

// Go: lines 146 to 149: another block at the newest height starts a pass.
#[test]
fn by_the_second_door_another_block_at_the_newest_height_asks_for_a_pass() {
    let (mined, _) = a_chain_of_blocks(3);
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, .. } = arriving(&keeper);
    let tip = mined.tip();
    arrivals.process_incoming_network_block(&a_made_up_block(tip.height, 'a', &"b".repeat(64)));
    assert_eq!(keeper.tip().hash, tip.hash);
    assert!(a_pass_was_asked_for(&keeper), "no pass was asked for");
}

// Go: line 146 again, `incomingBlock.Hash != currentTip.Hash`: the newest
// block itself is no other block, and nothing is asked.
#[test]
fn by_the_second_door_the_newest_block_sent_again_asks_for_nothing() {
    let (mined, _) = a_chain_of_blocks(3);
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, near } = arriving(&keeper);
    let tip = mined.tip();
    arrivals.process_incoming_network_block(&tip);
    keeper.wait_for_background();
    assert_eq!(keeper.tip().hash, tip.hash);
    assert!(hashes_passed_on(&near).is_empty());
    assert!(!a_pass_was_asked_for(&keeper), "a pass was asked for");
}

// Go: lines 160 to 163: a block two above the newest starts a pass.
#[test]
fn by_the_second_door_a_block_two_above_the_newest_asks_for_a_pass() {
    let (mined, _) = a_chain_of_blocks(3);
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, .. } = arriving(&keeper);
    let tip = mined.tip();
    arrivals.process_incoming_network_block(&a_made_up_block(tip.height + 2, 'a', &"b".repeat(64)));
    assert_eq!(keeper.tip().hash, tip.hash);
    assert!(a_pass_was_asked_for(&keeper), "no pass was asked for");
}

// ---------------------------------------------------------------------------
// d. When a block has been stored
// ---------------------------------------------------------------------------

// Go: the end of `SaveBlockToStorageInternal` (`database_core.go:591`):
// `if atomic.LoadInt32(&IsSyncingActive) == 0 && len(block.Transactions) > 0
// { inBackground(func() { BroadcastNewBlock(block) }) }`. A block with its
// transactions is passed on; one with none is not.
#[test]
fn a_block_that_was_stored_is_passed_on_if_it_holds_any_transaction() {
    let (mined, _) = a_chain_of_blocks(2);
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, near } = arriving(&keeper);
    let tip = mined.tip();
    assert!(
        !tip.transactions.is_empty(),
        "set-up: a block with its reward"
    );

    arrivals.block_stored(&a_made_up_block(tip.height + 1, 'a', &tip.hash));
    keeper.wait_for_background();
    assert!(
        hashes_passed_on(&near).is_empty(),
        "a block with no transaction was passed on"
    );

    arrivals.block_stored(&tip);
    keeper.wait_for_background();
    assert_eq!(hashes_passed_on(&near), vec![tip.hash.clone()]);
    // Asked again, networking passes it on no second time
    // (`rememberBlockPassedOn`).
    arrivals.block_stored(&tip);
    keeper.wait_for_background();
    assert_eq!(hashes_passed_on(&near).len(), 1);
}

// ---------------------------------------------------------------------------
// e. While the chain is being changed
// ---------------------------------------------------------------------------

/// Runs `asked` on a thread of its own and says whether it came back
/// within two seconds.
fn comes_back(asked: impl FnOnce() + Send + 'static) -> bool {
    let (done, waited) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        asked();
        let _ = done.send(());
    });
    waited.recv_timeout(Duration::from_secs(2)).is_ok()
}

/// What a test saw the first time it found the chain being changed.
#[derive(Clone, Debug, Default)]
struct SeenWhileChanging {
    tried: bool,
    missed_before: bool,
    door_came_back: bool,
    missed_after_the_door: bool,
    placing_came_back: bool,
    missed_after_placing: bool,
}

// No test can set "the chain is being changed" by hand, as the Go tests do
// with `IsSyncingActive`. So the state is reached the way a node reaches it:
// a pass downloads blocks from another node, and from the second request on
// the chain is being changed. What is tried is tried from that node's answer.
//
// Go: `ProcessIncomingNetworkBlock` (`blockchain_core.go:131` to `135`): "A
// pass is comparing chains; it will fetch whatever this block belongs to":
// nothing is asked and nothing noted. That is mended in the Rust program:
// the block is noted as missed there too (number 88 in `PARITY.md`).
// `placeWireBlock` (line 271 to 274): the block is noted as missed, and
// nothing else is done with it. And the end of
// `SaveBlockToStorageInternal` (`database_core.go:591`): a block stored
// while the chain is being changed is not passed on.
#[test]
fn while_a_pass_changes_the_chain_a_block_is_left_to_it_and_what_is_stored_is_not_passed_on() {
    let mut mined = start_test_node("devnet");
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, near } = arriving(&keeper);
    // The node is three blocks behind another, which holds three more.
    let full = mined.build_test_chain(6);
    mined.roll_back_to(3);
    let peer = StandIn::honest("seed", &full);
    // One block in each answer, so that there are many requests.
    *peer.batch_size.lock().unwrap() = 1;
    let seen = Arc::new(Mutex::new(SeenWhileChanging::default()));
    let stored = full[1].clone();
    assert!(!stored.transactions.is_empty(), "set-up");
    {
        let (seen, arrivals, keeper, stored) = (
            Arc::clone(&seen),
            Arc::clone(&arrivals),
            Arc::clone(&keeper),
            stored.clone(),
        );
        peer.on_request(move |path, _| {
            if path != "/blocks/batch" || !keeper.is_changing() || seen.lock().unwrap().tried {
                return;
            }
            let mut now = SeenWhileChanging {
                tried: true,
                missed_before: keeper.requests.has_missed(),
                ..SeenWhileChanging::default()
            };
            // By the second door, a block far above the newest: it would
            // ask for a pass at any other time.
            let far = a_made_up_block(keeper.height() + 5, 'a', &"b".repeat(64));
            let door = Arc::clone(&arrivals);
            now.door_came_back = comes_back(move || {
                door.process_incoming_network_block(&far);
            });
            now.missed_after_the_door = keeper.requests.has_missed();
            // Placed in the ordinary way, a block below the newest.
            let low = a_made_up_block(1, 'c', &"d".repeat(64));
            let placing = Arc::clone(&arrivals);
            now.placing_came_back = comes_back(move || {
                placing.place_wire_block(&low, "203.0.113.50");
            });
            now.missed_after_placing = keeper.requests.has_missed();
            arrivals.block_stored(&stored);
            *seen.lock().unwrap() = now;
        });
    }
    mined.as_only_seed(&peer);

    assert!(keeper.run_one_pass(), "the pass did not run");
    keeper.wait_for_background();

    let seen = seen.lock().unwrap().clone();
    assert!(
        seen.tried,
        "set-up: the chain was never found being changed"
    );
    assert!(!seen.missed_before, "set-up: a block was noted as missed");
    assert!(seen.door_came_back, "the second door did not come back");
    // The Go program's answer here is "not noted": number 88 in
    // `PARITY.md`, mended in the Rust program.
    assert!(
        seen.missed_after_the_door,
        "by the second door a block dropped while the chain was being changed was not noted as missed"
    );
    assert!(seen.placing_came_back, "placing did not come back");
    assert!(
        seen.missed_after_placing,
        "a block that could not be placed while the chain was being changed was not noted as missed"
    );
    assert!(
        hashes_passed_on(&near).is_empty(),
        "a block stored while the chain was being changed was passed on"
    );
    assert!(!near.is_banned("203.0.113.50"));
    // Neither door asked for a pass because of a block: a request made now
    // is not turned away as one made within thirty seconds of another.
    assert!(
        !a_pass_was_asked_for(&keeper),
        "a pass was asked for while the chain was being changed"
    );
}

// ---------------------------------------------------------------------------
// f. A rival of the newest block that this node cannot check
// ---------------------------------------------------------------------------

// Go: `placeWireBlock`, lines 315 to 329. A rival that beats the newest
// block is checked with `judgeBlock`. Where a coin it spends cannot be read
// in this node's own file, the verdict is `blockOwnDamage`: the owner is told
// (`sayBlockTrouble`), the newest block stays, no race is counted, and
// `holdSenderToBlock` holds the sender to nothing, since the verdict is not
// `blockBreaksARule`.
#[test]
fn a_rival_this_node_cannot_check_is_held_against_nobody_and_the_owner_is_told() {
    const SENDER: &str = "203.0.113.60";
    let mut mined = start_test_node("devnet");
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, near } = arriving(&keeper);
    let key = generate_key_pair();
    let timestamp = mined.network().genesis_timestamp + 100;
    let first = mined.extend_test_chain(timestamp, &key.address, &[]);
    mined.follow();
    let spendable = mined
        .shadow
        .chain
        .spendable_coins(&key.address, &HashSet::new());
    let transfer = build_signed_transfer(
        mined.network(),
        &key.private_key,
        &key.public_key,
        &test_address("dest"),
        cvn("49"),
        cvn("1"),
        &spendable,
        DATED,
    )
    .unwrap_or_else(|error| panic!("{error}"));
    // Two blocks for the same place: one that spends the coin, and a plain
    // one that loses to it by the rule of rivals.
    let rival = mined.mine_test_block(timestamp + 45, &test_address("miner"), &[transfer], 0);
    let mut tried = 0;
    let loser = loop {
        let plain = mined.mine_test_block(
            timestamp + 45,
            &test_address(&format!("loser-{tried}")),
            &[],
            0,
        );
        if sibling_wins(&rival, &plain) {
            break plain;
        }
        tried += 1;
        assert!(tried < 200, "set-up: no block that loses was found");
    };
    mined.node.hold(&loser);
    assert_eq!(keeper.judge(&rival), Verdict::Sound, "set-up: the rival");
    // The coin the rival spends can no longer be read.
    let coin = coin_key(&first.transactions[0].id, 0);
    keeper
        .with_file(|chain| chain.raw_set(Table::Coins, coin.as_bytes(), Some(b"{corrupt")))
        .expect("the file can be written");
    let _ = keeper.take_said();

    arrivals.block_arrived(rival.clone(), SENDER);
    keeper.wait_for_background();

    assert_eq!(keeper.tip().hash, loser.hash, "the newest block changed");
    assert!(!near.is_banned(SENDER), "the sender was refused");
    assert!(!near.has_good_record(SENDER));
    assert_eq!(
        arrivals.races.count(loser.height).0,
        0,
        "a race was counted"
    );
    let said = keeper.take_said();
    assert_eq!(said.len(), 1, "what the owner was told: {said:?}");
    assert!(
        matches!(said[0], Said::OwnDamage(_)),
        "the owner was told {:?}",
        said[0]
    );
}

// ---------------------------------------------------------------------------
// g. A chain of the first block alone
// ---------------------------------------------------------------------------

// Go: `processWireBlockFrom` and `ProcessIncomingNetworkBlock` both begin
// `if incomingBlock.Index <= 0 { return }`: "the genesis block is never
// taken from the network". On a chain of several blocks a block at height
// nought is below the newest and would be left alone anyway. On a chain of
// the first block alone it stands beside the newest block, with the same
// (empty) parent, and only that first line keeps it from being taken for a
// rival, or for another branch.
#[test]
fn on_a_chain_of_the_first_block_alone_another_first_block_is_never_looked_at() {
    const SENDER: &str = "203.0.113.70";
    let mined = start_test_node("devnet");
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, near } = arriving(&keeper);
    let first = mined.tip();
    assert_eq!(
        first.height, 0,
        "set-up: the chain has more than its first block"
    );
    let _ = keeper.take_said();
    for hash in ['0', 'f'] {
        let other = a_made_up_block(0, hash, &first.prev_hash);
        arrivals.block_arrived(other.clone(), SENDER);
        arrivals.process_incoming_network_block(&other);
    }
    keeper.wait_for_background();
    assert_eq!(keeper.tip().hash, first.hash, "the first block changed");
    assert_eq!(arrivals.races.count(0).0, 0, "a race was counted");
    let said = keeper.take_said();
    assert!(said.is_empty(), "the owner was told {said:?}");
    assert!(!near.is_banned(SENDER));
    assert!(!a_pass_was_asked_for(&keeper), "a pass was asked for");
}

// ---------------------------------------------------------------------------
// h. Whether a block carries bad work, at three edges
// ---------------------------------------------------------------------------

// Go: `blockCarriesBadWork` (`security_harness.go:105` to `112`). A block is
// judged against the newest block (`b.Index == tip.Index+1`) or as its rival
// (`b.Index == tip.Index`), and at no other height. A block one below the
// newest that names the newest block's parent attaches nowhere and is held
// against nobody, whatever it claims; the same block at the newest height is
// a rival that claims the wrong difficulty.
#[test]
fn a_block_below_the_newest_that_names_the_newest_block_s_parent_is_not_judged() {
    let (mined, _) = a_chain_of_blocks(3);
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, .. } = arriving(&keeper);
    let tip = mined.tip();
    let mut below = a_made_up_block(tip.height - 1, 'a', &tip.prev_hash);
    below.difficulty = tip.difficulty + 7;
    assert!(
        !arrivals.block_carries_bad_work(&below),
        "a block below the newest was judged as its rival"
    );
    let mut beside = below.clone();
    beside.height = tip.height;
    assert!(
        arrivals.block_carries_bad_work(&beside),
        "set-up: the same block beside the newest is not held to be bad work"
    );
}

// Go: line 124, `if b.Difficulty != expected || b.Hash != CalculateHash(b)
// { return true }`. The difficulty a block claims must be the one asked, not
// merely one its work meets: a block that claims one more than is asked, and
// did the work for that, carries bad work all the same.
#[test]
fn a_block_that_claims_more_difficulty_than_is_asked_carries_bad_work_though_it_did_the_work() {
    let (mut mined, timestamp) = a_chain_of_blocks(2);
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, .. } = arriving(&keeper);
    let sound = mined.mine_test_block(timestamp + 45, &test_address("next"), &[], 0);
    assert!(!arrivals.block_carries_bad_work(&sound), "set-up");
    let mut harder = sound.clone();
    harder.difficulty += 1;
    let harder = mined.shadow.mined(harder);
    assert_eq!(harder.hash, block_hash(mined.network(), &harder), "set-up");
    assert!(
        mined.shadow.proof_valid(&harder),
        "set-up: the block did not do the work it claims"
    );
    assert!(
        arrivals.block_carries_bad_work(&harder),
        "a block that claims a difficulty that is not asked of it was let by"
    );
}

// Go: line 115, `expected = CalculateNextDifficulty(parent, b.Timestamp)`:
// the difficulty asked is the one for the block's own date. During the first
// twenty blocks of a network a block's date changes nothing
// (`heartbeatLaunchBlocks`), so the chain here is longer, and the block is
// dated where ten minutes more would ask another difficulty of it.
#[test]
fn the_difficulty_asked_of_a_block_is_the_one_for_its_own_date() {
    // Blocks five seconds apart, so that more is asked than at the start,
    // and a late block can be asked less.
    let mut mined = start_test_node("devnet");
    let mut timestamp = mined.network().genesis_timestamp + 100;
    for _ in 0..30 {
        timestamp += 5;
        mined.extend_test_chain(timestamp, &test_address("early"), &[]);
    }
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, .. } = arriving(&keeper);
    let asked = |at: i64| keeper.with_chain(|chain| chain.next_difficulty(at));
    assert_ne!(
        asked(timestamp + 5),
        Some(mined.network().initial_difficulty),
        "set-up: no more is asked than of the first block"
    );
    let dated = (0..400)
        .map(|step| timestamp + 5 + step * 150)
        .find(|at| asked(*at) != asked(*at + 600))
        .expect("set-up: a date at which ten minutes more ask another difficulty");
    let sound = mined.mine_test_block(dated, &test_address("next"), &[], 0);
    assert_eq!(Some(sound.difficulty), asked(dated), "set-up");
    assert!(
        !arrivals.block_carries_bad_work(&sound),
        "a sound block was held to the difficulty of another date"
    );
}

// ---------------------------------------------------------------------------
// i. What a reviewer found untested
// ---------------------------------------------------------------------------

// Go: the four `log.Printf` lines of `processWireBlockFrom`
// (`blockchain_core.go:242`, `251` and `258` to `262`) and the `fmt.Printf`
// of `placeWireBlock` (line 335). `%.1f` of a duration in seconds, `%d` of
// the size, and `%.16s` of an identifier, which leaves a shorter one whole.
// The two durations are different, so that one cannot stand for the other.
#[test]
fn the_sentences_of_an_arrival_are_written_as_the_go_program_writes_them() {
    let parcel = char::from_u32(0x1f4e6).expect("a sign");
    let round_again = char::from_u32(0x1f504).expect("a sign");
    let asked = |after: u64, outcome: AskedBlockOutcome| {
        Said::AskedBlock {
            height: 7,
            after: Duration::from_millis(after),
            outcome,
        }
        .to_string()
    };
    assert_eq!(
        asked(1260, AskedBlockOutcome::LeftToThePass),
        format!(
            "{parcel} [RELAY] Block #7 arrived 1.3 seconds after it was asked for. The chain is being changed, so the pass will fetch it."
        )
    );
    assert_eq!(
        asked(2710, AskedBlockOutcome::KeptForItsParent),
        format!(
            "{parcel} [RELAY] Block #7 arrived 2.7 seconds after it was asked for. It is kept until its parent is in place."
        )
    );
    assert_eq!(
        asked(
            2710,
            AskedBlockOutcome::Placed {
                bytes: 300_000,
                took: Duration::from_millis(440),
            }
        ),
        format!(
            "{parcel} [RELAY] Block #7 (300000 bytes) arrived 2.7 seconds after it was asked for. Checking and storing it took 0.4 seconds."
        )
    );
    assert_eq!(
        asked(60, AskedBlockOutcome::NotPlaced { bytes: 512 }),
        format!(
            "{parcel} [RELAY] Block #7 (512 bytes) arrived 0.1 seconds after it was asked for. It was not placed on top of the chain."
        )
    );
    assert_eq!(
        Said::TipSwitch {
            height: 9,
            adopted: "a".repeat(64),
            local: "short".to_string(),
        }
        .to_string(),
        format!(
            "{round_again} [TIP SWITCH] Height 9: adopted competing block aaaaaaaaaaaaaaaa (more work or lower hash) over local short"
        )
    );
    assert_eq!(
        Said::Race("as it was made".to_string()).to_string(),
        "as it was made"
    );
}

// Go: `latestTipID` (`database_core.go:300` to `322`). The identifier of the
// newest block is read from the small record of total work kept under its
// height (`entry.Hash`), whatever else the record says; and from the block
// itself where there is no such record, where it cannot be read as one, or
// where it names nothing. So a file whose record names another block is
// gone by, as the Go program goes by it.
#[test]
fn the_newest_block_s_identifier_is_read_from_the_record_of_work_and_else_from_the_block() {
    let (mined, _) = a_chain_of_blocks(3);
    let keeper = Arc::clone(&mined.node.keeper);
    let tip = mined.tip();
    let key = height_key(tip.height);
    let set = |record: Option<&[u8]>| {
        keeper
            .with_file(|chain| chain.raw_set(Table::Work, key.as_bytes(), record))
            .expect("the file can be written");
    };
    assert_eq!(keeper.tip_id(), (tip.height, tip.hash.clone()));

    set(Some(br#"{"h":"another","w":"no number at all"}"#));
    assert_eq!(keeper.tip_id(), (tip.height, "another".to_string()));

    let from_the_block: [Option<&[u8]>; 5] = [
        Some(br#"{"h":"","w":"1"}"#),
        Some(br#"{"w":"1"}"#),
        Some(br#"{"h":7,"w":"1"}"#),
        Some(b"{corrupt"),
        None,
    ];
    for record in from_the_block {
        set(record);
        assert_eq!(
            keeper.tip_id(),
            (tip.height, tip.hash.clone()),
            "with the record {:?}",
            record.map(String::from_utf8_lossy)
        );
    }
}

// Go: `blockCarriesBadWork` (`security_harness.go:100` to `112`). A newest
// block that cannot be read is an empty block (`tip.Hash == ""`), and
// nothing is judged against it. The parent of the newest block that cannot
// be read is an empty block too, and its empty identifier is not the one a
// rival names (`attaches = parent.Hash == b.PrevHash`).
#[test]
fn nothing_is_judged_against_a_newest_block_or_a_parent_that_cannot_be_read() {
    let (mined, timestamp) = a_chain_of_blocks(3);
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, .. } = arriving(&keeper);
    let tip = mined.tip();
    let mut on_the_newest = a_made_up_block(tip.height + 1, 'a', &tip.hash);
    on_the_newest.difficulty = tip.difficulty + 7;
    on_the_newest.timestamp = timestamp + 45;
    let mut beside = a_made_up_block(tip.height, 'b', &tip.prev_hash);
    beside.difficulty = tip.difficulty + 7;
    beside.timestamp = tip.timestamp;
    assert!(arrivals.block_carries_bad_work(&on_the_newest), "set-up");
    assert!(arrivals.block_carries_bad_work(&beside), "set-up");
    let spoil = |height: i64| {
        keeper
            .with_file(|chain| {
                chain.raw_set(
                    Table::Blocks,
                    height_key(height).as_bytes(),
                    Some(b"{corrupt"),
                )
            })
            .expect("the file can be written");
    };

    spoil(tip.height - 1);
    assert!(
        !arrivals.block_carries_bad_work(&beside),
        "a rival was judged against a parent that cannot be read"
    );
    spoil(tip.height);
    assert!(
        !arrivals.block_carries_bad_work(&on_the_newest),
        "a block was judged against a newest block that cannot be read"
    );
    assert!(!arrivals.block_carries_bad_work(&beside));
}

// ---------------------------------------------------------------------------
// j. Mended in the Rust program
// ---------------------------------------------------------------------------
//
// The tests below are not worked out from the Go code alone. Each holds a
// place where the Rust program does otherwise than the Go program, on
// purpose, and names the number the Go program's way has in `PARITY.md`.

/// Notes that `from` announced a block down a connection at a moment, and
/// says what is to be done about it.
fn announced(
    near: &RealNeighbours,
    line: &Arc<Line>,
    from: &str,
    block: &Block,
    at: Instant,
) -> Follow {
    near.relay.follow_announced_block(
        line,
        from,
        &Announcement {
            height: block.height,
            hash: block.hash.clone(),
        },
        false,
        at,
    )
}

/// What the owner was told of a block that was asked for, for each block
/// by its height, in the order it was said.
fn told_of_asked_blocks(keeper: &Keeper, height: i64) -> Vec<AskedBlockOutcome> {
    keeper
        .take_said()
        .into_iter()
        .filter_map(|said| match said {
            Said::AskedBlock {
                height: of,
                outcome,
                ..
            } if of == height => Some(outcome),
            _ => None,
        })
        .collect()
}

/// Networking that notes every time it is asked to pass a block on, and
/// then does as the tests' networking does.
struct CountsWhatItIsAsked {
    inner: RealNeighbours,
    asked_to_pass_on: Mutex<Vec<String>>,
}

impl Networking for CountsWhatItIsAsked {
    fn note_announced_block_arrived(&self, hash: &str) -> Option<Duration> {
        self.inner.note_announced_block_arrived(hash)
    }
    fn forget_announced_block_arrived(&self, height: i64, hash: &str) {
        self.inner.forget_announced_block_arrived(height, hash);
    }
    fn keep_until_parent(
        &self,
        parent: &str,
        parent_is_held: &dyn Fn() -> bool,
    ) -> Option<Instant> {
        self.inner.keep_until_parent(parent, parent_is_held)
    }
    fn done_keeping(&self, parent: &str) {
        self.inner.done_keeping(parent);
    }
    fn hold_sender_to_block(&self, from: &str, height: i64, placed: bool, verdict: Verdict) {
        self.inner
            .hold_sender_to_block(from, height, placed, verdict);
    }
    fn hold_sender_to_transfer(
        &self,
        from: &str,
        refusal: &str,
        sound_in_itself: &dyn Fn() -> bool,
    ) {
        self.inner
            .hold_sender_to_transfer(from, refusal, sound_in_itself);
    }
    fn broadcast_block(&self, block: &Block) {
        self.asked_to_pass_on
            .lock()
            .unwrap()
            .push(block.hash.clone());
        self.inner.broadcast_block(block);
    }
    fn broadcast_transfer(&self, transfer: &Transaction) {
        self.inner.broadcast_transfer(transfer);
    }
    fn send_winner_back(&self, from: &str, winner: &Block) {
        self.inner.send_winner_back(from, winner);
    }
}

/// The rest of a node with nobody to catch up from, which does when a block
/// is stored what a node does: it hands the block to the arrivals
/// (`joined.rs`, `Others::block_stored`).
struct TellsArrivalsWhatIsStored {
    arrivals: OnceLock<Weak<Arrivals>>,
}

impl Others for TellsArrivalsWhatIsStored {
    fn tiers(&self) -> Vec<Vec<String>> {
        vec![vec![], vec![], vec![]]
    }
    fn chain_status(&self, _source: &str) -> (i64, Option<BigUint>) {
        (0, None)
    }
    fn block_hash(&self, _source: &str, _height: i64) -> Option<String> {
        None
    }
    fn block_batch(&self, _source: &str, _start: i64) -> (Vec<Block>, bool) {
        (Vec::new(), false)
    }
    fn block_stored(&self, block: &Block) {
        if let Some(arrivals) = self.arrivals.get().and_then(Weak::upgrade) {
            arrivals.block_stored(block);
        }
    }
}

/// Two sound blocks for the place above the newest block: the one that
/// loses by the rule of rivals, and the one that wins.
fn a_loser_and_a_winner(mined: &mut Mined, timestamp: i64) -> (Block, Block) {
    let one = mined.mine_test_block(timestamp + 45, &test_address("one"), &[], 0);
    let other = mined.mine_test_block(timestamp + 45, &test_address("other"), &[], 0);
    assert_ne!(one.hash, other.hash, "set-up: two different blocks");
    // `sibling_wins(held, came)` says that the block held stays.
    if sibling_wins(&one, &other) {
        (other, one)
    } else {
        (one, other)
    }
}

// Number 87. Go: a block placed on the newest block is asked to be passed
// on twice: by the store (`SaveBlockToStorageInternal`,
// `database_core.go:591`) and by the placing (`placeWireBlock`,
// `blockchain_core.go:286`), and `BroadcastNewBlock` does it once. Here it
// is asked once, by the placing. A rival that takes the newest block's
// place is asked once in both programs, by the store.
//
// The node here is one whose store tells the arrivals, as a real node's
// does. Blocks 1 and 2 arrive and are placed; then the loser of two rivals
// for block 3, which is placed, and the winner, which takes its place. Four
// blocks, four requests, in that order.
#[test]
fn a_block_placed_on_the_newest_block_is_asked_to_be_passed_on_once() {
    const SENDER: &str = "203.0.113.80";
    let (mut mined, timestamp) = a_chain_of_blocks(2);
    let (loser, winner) = a_loser_and_a_winner(&mut mined, timestamp);
    let chain = mined.local_chain();

    let folder = tempfile::tempdir().expect("a folder for the test");
    let file = StoredChain::open(folder.path().join("chain.redb"), mined.network().clone())
        .expect("a new chain file");
    let others = Arc::new(TellsArrivalsWhatIsStored {
        arrivals: OnceLock::new(),
    });
    let keeper = Arc::new(Keeper::new(
        file,
        Box::new(support::NoRandomX),
        1,
        Arc::clone(&mined.node.clock) as Arc<dyn Clock>,
        Arc::clone(&others) as Arc<dyn Others>,
        "cvn_devnet.db",
    ));
    let near = Arc::new(CountsWhatItIsAsked {
        inner: RealNeighbours::new(),
        asked_to_pass_on: Mutex::new(Vec::new()),
    });
    let arrivals = Arc::new(Arrivals::new(
        Arc::clone(&keeper),
        Arc::new(Races::new()),
        Arc::clone(&near) as Arc<dyn Networking>,
    ));
    assert!(others.arrivals.set(Arc::downgrade(&arrivals)).is_ok());

    let mut want = Vec::new();
    for block in [&chain[1], &chain[2], &loser, &winner] {
        arrivals.block_arrived(block.clone(), SENDER);
        keeper.wait_for_background();
        assert_eq!(
            keeper.tip().hash,
            block.hash,
            "set-up: block #{} was not placed",
            block.height
        );
        want.push(block.hash.clone());
        assert_eq!(
            *near.asked_to_pass_on.lock().unwrap(),
            want,
            "how often networking was asked to pass blocks on, after block #{}",
            block.height
        );
    }
    assert_eq!(hashes_passed_on(&near.inner), want, "what was passed on");
}

/// Has a block placed while the chain is held still for a reader. The
/// placing takes its look at the newest block and then waits for the chain
/// to be let go; meanwhile `change` is made to the chain, as another part
/// of the node would have made it with the chain held still. It says what
/// came of the placing.
fn placed_while_the_newest_block_changes(
    keeper: &Arc<Keeper>,
    arrivals: &Arc<Arrivals>,
    block: &Block,
    from: &str,
    change: impl FnOnce(),
) -> Placing {
    let mut change = Some(change);
    let mut placing = None;
    Chain::held_still(&**keeper, &mut || {
        let (arrivals, block, from) = (Arc::clone(arrivals), block.clone(), from.to_string());
        placing = Some(std::thread::spawn(move || {
            arrivals.place_wire_block(&block, &from)
        }));
        // Long enough for the placing to have looked at the newest block
        // and to be waiting for the chain.
        std::thread::sleep(Duration::from_millis(500));
        if let Some(change) = change.take() {
            change();
        }
    });
    placing
        .expect("the placing was started")
        .join()
        .expect("the placing ended")
}

// Number 89. Go: `placeWireBlock` looks at the newest block
// (`blockchain_core.go:275` to `277`), and `placeOnTipJudged` looks again
// with the chain held still (line 202). If another block was placed in
// between, the block is "not judged" and dropped: not noted as missed, and
// no pass is asked for (line 203 to 205). Here a pass is asked for, as it
// is for a block one above the newest that names another parent.
//
// Two sound blocks stand on the newest block. The placing of the first
// has looked; the second is stored; the first then finds the newest block
// changed. It is not placed, nobody is held to it, and a pass is asked.
#[test]
fn a_block_whose_newest_block_changed_before_it_was_checked_is_fetched_again() {
    const SENDER: &str = "203.0.113.81";
    let (mut mined, timestamp) = a_chain_of_blocks(2);
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, near } = arriving(&keeper);
    let first = mined.mine_test_block(timestamp + 45, &test_address("one"), &[], 0);
    let second = mined.mine_test_block(timestamp + 45, &test_address("other"), &[], 0);

    let came_of_it =
        placed_while_the_newest_block_changes(&keeper, &arrivals, &first, SENDER, || {
            assert!(keeper.store(&second), "set-up: the other block");
        });

    assert_eq!(came_of_it, Placing::NotPlaced);
    assert_eq!(keeper.tip().hash, second.hash, "the newest block");
    assert!(!near.is_banned(SENDER) && !near.has_good_record(SENDER));
    assert!(hashes_passed_on(&near).is_empty());
    assert!(
        a_pass_was_asked_for(&keeper),
        "the block was dropped: no pass was asked for"
    );
}

// Number 89 again: if what was placed in between is this very block, from
// another node, there is nothing to fetch, and no pass is asked for.
#[test]
fn a_block_that_another_copy_of_was_placed_meanwhile_asks_for_nothing() {
    const SENDER: &str = "203.0.113.82";
    let (mut mined, timestamp) = a_chain_of_blocks(2);
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, near } = arriving(&keeper);
    let block = mined.mine_test_block(timestamp + 45, &test_address("one"), &[], 0);

    let came_of_it =
        placed_while_the_newest_block_changes(&keeper, &arrivals, &block, SENDER, || {
            assert!(keeper.store(&block), "set-up: the other copy");
        });

    assert_eq!(came_of_it, Placing::NotPlaced);
    assert_eq!(keeper.tip().hash, block.hash, "the newest block");
    assert!(!near.has_good_record(SENDER));
    assert!(
        !a_pass_was_asked_for(&keeper),
        "a pass was asked for a block the chain holds"
    );
}

// Number 89, for a rival. Go: `placeWireBlock`, lines 304 to 337: with the
// chain held still the newest block is read again (`liveTip`), and if it
// is no longer the block the rival beat, the rival is dropped unjudged. Here
// a pass is asked for.
//
// The newest block is the loser of two rivals. The placing of the winner
// has looked and found that it wins; then the next block is stored on the
// loser. The winner is not judged, no race is counted, and a pass is asked.
#[test]
fn a_rival_whose_newest_block_changed_before_it_was_checked_is_fetched_again() {
    const SENDER: &str = "203.0.113.83";
    let (mut mined, timestamp) = a_chain_of_blocks(2);
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, near } = arriving(&keeper);
    let (loser, winner) = a_loser_and_a_winner(&mut mined, timestamp);
    mined.node.hold(&loser);
    let next = mined.mine_test_block(timestamp + 90, &test_address("next"), &[], 0);
    assert_eq!(
        next.prev_hash, loser.hash,
        "set-up: the next block's parent"
    );
    let _ = keeper.take_said();

    let came_of_it =
        placed_while_the_newest_block_changes(&keeper, &arrivals, &winner, SENDER, || {
            assert!(keeper.store(&next), "set-up: the next block");
        });

    assert_eq!(came_of_it, Placing::NotPlaced);
    assert_eq!(keeper.tip().hash, next.hash, "the newest block");
    assert_eq!(keeper.hash_at(loser.height), loser.hash);
    assert!(!near.is_banned(SENDER) && !near.has_good_record(SENDER));
    assert_eq!(arrivals.races.count(next.height).0, 0, "a race was counted");
    let said = keeper.take_said();
    assert!(said.is_empty(), "the owner was told {said:?}");
    assert!(
        a_pass_was_asked_for(&keeper),
        "the rival was dropped: no pass was asked for"
    );
}

// Number 90. Go: `noteAnnouncedBlockArrived` (`block_relay.go:458`) marks a
// block as arrived when a copy comes in, before it is known whether the
// copy can be placed, and from then on nobody else is asked for it. Here a
// copy that could be neither placed nor kept takes the mark off again,
// unless it is left to a pass.
//
// A block on the newest block was announced and asked for. Its copy comes,
// dated further ahead than this node's clock allows: it is not judged and
// not placed, nobody is held to it and no pass is asked for. Another copy
// may be good in a moment. The block is followed still and is not marked
// as arrived, so the next node that announces it is put in turn to be asked
// (the Go program does nothing about that announcement). A block that is
// placed stays marked, and nobody else is asked for it.
#[test]
fn an_announced_block_that_could_not_be_placed_may_be_asked_of_another_node() {
    const FIRST: &str = "203.0.113.84";
    const SECOND: &str = "203.0.113.85";
    let (mut mined, timestamp) = a_chain_of_blocks(2);
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, near } = arriving(&keeper);
    let before = mined.tip();
    let soon = keeper.clock.unix() + HEARTBEAT_MAX_FUTURE_DRIFT_SECONDS + 3600;
    let early = mined.mine_test_block(soon, &test_address("early"), &[], 0);
    let next = mined.mine_test_block(timestamp + 45, &test_address("next"), &[], 0);
    let (line, _far) = a_line();
    let (other_line, _other_far) = a_line();
    let _ = keeper.take_said();

    assert_eq!(
        announced(&near, &line, FIRST, &early, Instant::now()),
        Follow::AskNow
    );
    arrivals.block_arrived(early.clone(), FIRST);
    keeper.wait_for_background();
    assert_eq!(keeper.tip().hash, before.hash, "the newest block changed");
    assert!(!near.is_banned(FIRST) && !near.has_good_record(FIRST));
    assert_eq!(
        told_of_asked_blocks(&keeper, early.height),
        vec![AskedBlockOutcome::NotPlaced {
            bytes: block_size_bytes(mined.network(), &early)
        }]
    );
    let followed = near.relay.followed(&early.hash).expect("it is followed");
    assert!(
        !followed.arrived,
        "a copy that could not be placed left the block marked as arrived"
    );
    assert_eq!(
        announced(&near, &other_line, SECOND, &early, Instant::now()),
        Follow::AskLater,
        "the next node that announces it is not put in turn to be asked"
    );
    assert!(
        !a_pass_was_asked_for(&keeper),
        "a pass was asked for a block dated ahead of the clock"
    );

    // Another block for the same place was announced too. The copy that
    // comes is placed, the block stays marked, and the next announcement
    // of it asks nothing.
    assert_eq!(
        announced(&near, &line, FIRST, &next, Instant::now()),
        Follow::AskNow
    );
    arrivals.block_arrived(next.clone(), FIRST);
    keeper.wait_for_background();
    assert_eq!(keeper.tip().hash, next.hash, "set-up: the block was placed");
    assert!(near.relay.followed(&next.hash).expect("followed").arrived);
    assert_eq!(
        announced(&near, &other_line, SECOND, &next, Instant::now()),
        Follow::Nothing
    );
}

// Number 90, where the mend stops. A block two above the newest was
// announced and asked for. Its copy comes: it fits nowhere, the node is
// behind, and a pass is asked for. No copy of it can be placed until a pass
// has run, and the pass fetches it. So it stays marked as arrived, as in
// the Go program, and the next node that announces it is asked nothing:
// asked, it would send a whole copy that is dropped in the same way.
#[test]
fn an_announced_block_far_above_the_newest_is_left_to_a_pass_and_asked_of_nobody_else() {
    const FIRST: &str = "203.0.113.92";
    const SECOND: &str = "203.0.113.93";
    let (mut mined, timestamp) = a_chain_of_blocks(2);
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, near } = arriving(&keeper);
    let before = mined.tip();
    let (_parent, child) = a_parent_and_its_child(&mut mined, timestamp);
    let (line, _far) = a_line();
    let (other_line, _other_far) = a_line();
    let _ = keeper.take_said();

    assert_eq!(
        announced(&near, &line, FIRST, &child, Instant::now()),
        Follow::AskNow
    );
    arrivals.block_arrived(child.clone(), FIRST);
    keeper.wait_for_background();
    assert_eq!(keeper.tip().hash, before.hash, "the newest block changed");
    assert_eq!(
        told_of_asked_blocks(&keeper, child.height),
        vec![AskedBlockOutcome::NotPlaced {
            bytes: block_size_bytes(mined.network(), &child)
        }]
    );
    assert!(
        near.relay.followed(&child.hash).expect("followed").arrived,
        "a block left to a pass is no longer marked as arrived"
    );
    assert_eq!(
        announced(&near, &other_line, SECOND, &child, Instant::now()),
        Follow::Nothing,
        "the next node that announces a block left to a pass is asked for it"
    );
    assert!(
        a_pass_was_asked_for(&keeper),
        "no pass was asked for a block two above the newest"
    );
}

// Number 90, where the mend stops, while a pass changes the chain. The
// state is reached as in the test of section e: a pass downloads blocks
// from another node, one in each answer, and what is tried is tried from
// that node's answer.
//
// A block was announced and asked for, and its copy comes while the chain
// is being changed (`processWireBlockFrom`, `blockchain_core.go:240`): it
// is noted as missed and the owner is told it is left to the pass. No copy
// can be placed until the pass ends, so it stays marked as arrived, as in
// the Go program, and the next node that announces it is asked nothing.
#[test]
fn an_announced_block_that_comes_while_a_pass_changes_the_chain_is_asked_of_nobody_else() {
    const FIRST: &str = "203.0.113.94";
    const SECOND: &str = "203.0.113.95";
    let mut mined = start_test_node("devnet");
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, near } = arriving(&keeper);
    let full = mined.build_test_chain(6);
    mined.roll_back_to(3);
    let peer = StandIn::honest("seed", &full);
    *peer.batch_size.lock().unwrap() = 1;
    // The newest block of the other node's chain: the pass fetches it last.
    let newest = full.last().expect("a chain").clone();
    let (line, _far) = a_line();
    let (other_line, _other_far) = a_line();
    // What was found the first time the chain was being changed: whether
    // the block was marked as arrived afterwards, what the second
    // announcement led to, and whether a block was noted as missed.
    let seen: Arc<Mutex<Option<(bool, Follow, bool)>>> = Arc::new(Mutex::new(None));
    {
        let (seen, arrivals, keeper, near) = (
            Arc::clone(&seen),
            Arc::clone(&arrivals),
            Arc::clone(&keeper),
            Arc::clone(&near),
        );
        let newest = newest.clone();
        peer.on_request(move |path, _| {
            if path != "/blocks/batch" || !keeper.is_changing() || seen.lock().unwrap().is_some() {
                return;
            }
            let first = announced(&near, &line, FIRST, &newest, Instant::now());
            assert_eq!(first, Follow::AskNow, "set-up: the first announcement");
            arrivals.block_arrived(newest.clone(), FIRST);
            let marked = near.relay.followed(&newest.hash).expect("followed").arrived;
            let second = announced(&near, &other_line, SECOND, &newest, Instant::now());
            *seen.lock().unwrap() = Some((marked, second, keeper.requests.has_missed()));
        });
    }
    mined.as_only_seed(&peer);

    assert!(keeper.run_one_pass(), "the pass did not run");
    keeper.wait_for_background();

    let (marked, second, missed) = seen
        .lock()
        .unwrap()
        .clone()
        .expect("set-up: the chain was never found being changed");
    assert!(missed, "the block was not noted as missed");
    assert!(
        marked,
        "a block that came while the chain was being changed is no longer marked as arrived"
    );
    assert_eq!(
        second,
        Follow::Nothing,
        "the next node that announces a block left to the pass is asked for it"
    );
    assert_eq!(
        told_of_asked_blocks(&keeper, newest.height),
        vec![AskedBlockOutcome::LeftToThePass]
    );
    assert!(!near.is_banned(FIRST));
    assert_eq!(keeper.tip().hash, newest.hash, "the pass fetched the block");
}

// Number 90, the sentence. Go: `processWireBlockFrom` says of a block that
// was asked for and is kept for its parent that it is kept
// (`blockchain_core.go:251`), and nothing more of it, whatever becomes of
// it. Here it gets its sentence when its wait ends.
//
// Parent and child were both announced and asked for. The child comes
// first and is kept: one sentence. The parent comes and is placed, and the
// child on it: the child's second sentence says it was checked and stored,
// with its size.
#[test]
fn a_block_asked_for_and_kept_for_its_parent_is_said_to_be_placed_when_its_wait_ends() {
    const FROM: &str = "203.0.113.86";
    let (mut mined, timestamp) = a_chain_of_blocks(2);
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, near } = arriving(&keeper);
    let (parent, child) = a_parent_and_its_child(&mut mined, timestamp);
    let (line, _far) = a_line();
    for block in [&parent, &child] {
        assert_eq!(
            announced(&near, &line, FROM, block, Instant::now()),
            Follow::AskNow
        );
    }
    let _ = keeper.take_said();

    arrivals.block_arrived(child.clone(), FROM);
    assert_eq!(near.relay.kept_in_all(), 1, "the child is not kept");
    arrivals.block_arrived(parent.clone(), FROM);
    keeper.wait_for_background();
    assert_eq!(keeper.tip().hash, child.hash, "the child was not placed");

    let said = keeper.take_said();
    let told = |height: i64| -> Vec<&AskedBlockOutcome> {
        said.iter()
            .filter_map(|said| match said {
                Said::AskedBlock {
                    height: of,
                    outcome,
                    ..
                } if *of == height => Some(outcome),
                _ => None,
            })
            .collect()
    };
    let of_the_child = told(child.height);
    assert_eq!(
        of_the_child.len(),
        2,
        "what was said of the child: {said:?}"
    );
    assert_eq!(*of_the_child[0], AskedBlockOutcome::KeptForItsParent);
    assert!(
        matches!(
            of_the_child[1],
            AskedBlockOutcome::Placed { bytes, .. }
                if *bytes == block_size_bytes(mined.network(), &child)
        ),
        "how the child ended: {:?}",
        of_the_child[1]
    );
    assert!(matches!(
        told(parent.height)[..],
        [AskedBlockOutcome::Placed { .. }]
    ));
    // It was placed, so it stays marked as arrived.
    assert!(near.relay.followed(&child.hash).expect("followed").arrived);
}

// Number 91. Go: `processWireBlockFrom`, `blockchain_core.go:258` to `261`:
// "Checking and storing it took" is said whenever the newest block is the
// block afterwards (`latestTipID`), whoever placed it. Here it is said only
// when this arrival placed it.
//
// A block was announced and asked for. Before its copy comes, another part
// of the node has stored the same block. The copy that comes places
// nothing: the owner is told it was not placed, and its sender earns no
// good record. The chain holds the block, so it stays marked as arrived.
// The next block, which this arrival does place, gets the other sentence.
#[test]
fn checking_and_storing_is_said_only_of_a_block_this_arrival_placed() {
    const SENDER: &str = "203.0.113.87";
    let (mut mined, timestamp) = a_chain_of_blocks(2);
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, near } = arriving(&keeper);
    let (line, _far) = a_line();
    let (other_line, _other_far) = a_line();
    let block = mined.mine_test_block(timestamp + 45, &test_address("next"), &[], 0);
    assert_eq!(
        announced(&near, &line, SENDER, &block, Instant::now()),
        Follow::AskNow
    );
    mined.node.hold(&block);
    let _ = keeper.take_said();

    arrivals.block_arrived(block.clone(), SENDER);
    keeper.wait_for_background();
    assert_eq!(keeper.tip().hash, block.hash);
    assert_eq!(
        told_of_asked_blocks(&keeper, block.height),
        vec![AskedBlockOutcome::NotPlaced {
            bytes: block_size_bytes(mined.network(), &block)
        }]
    );
    assert!(!near.has_good_record(SENDER));
    assert!(near.relay.followed(&block.hash).expect("followed").arrived);
    assert_eq!(
        announced(&near, &other_line, "203.0.113.88", &block, Instant::now()),
        Follow::Nothing
    );

    let next = mined.mine_test_block(timestamp + 90, &test_address("after"), &[], 0);
    assert_eq!(
        announced(&near, &line, SENDER, &next, Instant::now()),
        Follow::AskNow
    );
    arrivals.block_arrived(next.clone(), SENDER);
    keeper.wait_for_background();
    assert_eq!(keeper.tip().hash, next.hash);
    let told = told_of_asked_blocks(&keeper, next.height);
    assert!(
        matches!(told[..], [AskedBlockOutcome::Placed { .. }]),
        "what was said of a block this arrival placed: {told:?}"
    );
    assert!(near.has_good_record(SENDER));
}

// Number 92. Go: `parentIsHeld` (`block_relay.go:596` to `599`): `tip ==
// block.PrevHash || height >= block.Index`. A parent counts as held when
// the chain is at or above the block's height, on whatever branch. Here a
// parent is held when the block the chain holds at the height below is the
// one the block names.
//
// The chain is three blocks high. A block at height 3 names a parent that
// is on another branch, and that parent was asked for seven and a half
// seconds ago, so the wait for it has half a second left. By the Go
// program's count the parent is held (3 >= 3) and the block is not kept.
// Here it is kept for that half second; then, its parent still not held,
// it is dealt with as a block that fits nowhere: another block at the
// newest height asks for a pass.
//
// A rival of the newest block, whose parent is held below the newest and
// was asked for a moment ago, is not kept, in either program.
#[test]
fn a_parent_is_held_only_if_the_chain_holds_it_at_the_height_below() {
    let (mined, _) = a_chain_of_blocks(3);
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, near } = arriving(&keeper);
    let tip = mined.tip();
    let (line, _far) = a_line();

    let held_parent = keeper.block_at(tip.height - 1).expect("the block below");
    assert_eq!(
        announced(&near, &line, "203.0.113.89", &held_parent, Instant::now()),
        Follow::AskNow
    );
    let rival = a_made_up_block(tip.height, 'd', &held_parent.hash);
    assert!(
        !arrivals.place_after_its_parent(&rival, ""),
        "a rival of the newest block was kept waiting for a parent that is held"
    );
    assert_eq!(near.relay.kept_in_all(), 0);

    let parent_elsewhere = a_made_up_block(tip.height - 1, 'a', &"b".repeat(64));
    let asked = Instant::now()
        .checked_sub(2 * BLOCK_FETCH_PATIENCE - Duration::from_millis(500))
        .expect("a moment that long ago");
    assert_eq!(
        announced(&near, &line, "203.0.113.91", &parent_elsewhere, asked),
        Follow::AskNow
    );
    let block = a_made_up_block(tip.height, 'c', &parent_elsewhere.hash);
    let came = Instant::now();
    arrivals.block_arrived(block.clone(), "203.0.113.90");
    assert_eq!(
        near.relay.kept_in_all(),
        1,
        "a block whose parent is on another branch was not kept for it"
    );
    keeper.wait_for_background();
    assert!(
        came.elapsed() >= Duration::from_millis(300),
        "the wait was not waited out"
    );
    assert_eq!(near.relay.kept_in_all(), 0, "the place was not given back");
    assert_eq!(keeper.tip().hash, tip.hash, "the newest block changed");
    assert!(
        a_pass_was_asked_for(&keeper),
        "the block was not dealt with as one that fits nowhere"
    );
}

// A mend to both programs (11 December 2026). Go: `placeWireBlock` dropped a
// rival that lost to the newest block and said nothing to whoever sent it,
// and a block is passed on only once, so a node on the losing block heard no
// more until the next block was found (seen on the development network on 6
// December 2026: 50 seconds on the losing block). Whoever sent the loser is
// now sent the winner. Nothing is asked of networking for a loser that came
// from nobody known.
#[test]
fn the_winner_is_sent_back_to_whoever_sent_the_block_that_lost_to_it() {
    const SENDER: &str = "203.0.113.90";
    let (mut mined, timestamp) = a_chain_of_blocks(2);
    let keeper = Arc::clone(&mined.node.keeper);
    let Arriving { arrivals, near } = arriving(&keeper);
    let (loser, winner) = a_loser_and_a_winner(&mut mined, timestamp);
    mined.node.hold(&winner);
    let _ = keeper.take_said();

    assert_eq!(
        arrivals.place_wire_block(&loser, SENDER),
        Placing::LostToTheNewest
    );
    keeper.wait_for_background();
    assert_eq!(keeper.tip().hash, winner.hash, "the newest block");
    assert_eq!(
        *near.winners_sent_back.lock().unwrap(),
        vec![(SENDER.to_string(), winner.hash.clone())],
        "what was sent back, and to whom"
    );
    assert!(
        near.blocks_passed_on.lock().unwrap().is_empty(),
        "the winner was passed on to everyone"
    );
    assert!(!near.is_banned(SENDER), "the sender of a sound rival");

    assert_eq!(
        arrivals.place_wire_block(&loser, ""),
        Placing::LostToTheNewest
    );
    keeper.wait_for_background();
    assert_eq!(
        near.winners_sent_back.lock().unwrap().len(),
        1,
        "a loser from nobody known was answered"
    );
}
