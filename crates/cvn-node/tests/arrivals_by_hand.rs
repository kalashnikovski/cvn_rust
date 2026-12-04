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
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use cvn_core::block::{block_hash, sibling_wins};
use cvn_core::chain::Verdict;
use cvn_core::records::height_key;
use cvn_core::transfer::coin_key;
use cvn_core::wallet::build_signed_transfer;
use cvn_core::wire::{Block, Transaction};
use cvn_net::chain::{Chain, Node};
use cvn_net::mesh::Mesh;
use cvn_net::params::NetParams;
use cvn_net::relay::BLOCK_FETCH_PATIENCE;
use cvn_net::standing::Standing;
use cvn_net::talk::Announcement;
use cvn_node::arrivals::{Arrivals, MeshSide, Networking};
use cvn_node::races::Races;
use cvn_node::said::AskedBlockOutcome;
use cvn_node::{Keeper, Said};
use cvn_store::Table;

use common::{cvn, generate_key_pair, test_address};
use helpers::DATED;
use neighbours::{Arriving, a_line, arriving};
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

    arrivals.block_arrived(child.clone(), "203.0.113.41");
    assert_eq!(near.relay.kept_in_all(), 1, "the child is not kept");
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
    assert!(
        a_pass_was_asked_for(&keeper),
        "the child was dropped: no pass was asked for a block two above the newest"
    );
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
// nothing is asked and nothing noted. `placeWireBlock` (line 271 to 274):
// the block is noted as missed, and nothing else is done with it. And the
// end of `SaveBlockToStorageInternal` (`database_core.go:591`): a block
// stored while the chain is being changed is not passed on.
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
            now.door_came_back = comes_back(move || door.process_incoming_network_block(&far));
            now.missed_after_the_door = keeper.requests.has_missed();
            // Placed in the ordinary way, a block below the newest.
            let low = a_made_up_block(1, 'c', &"d".repeat(64));
            let placing = Arc::clone(&arrivals);
            now.placing_came_back =
                comes_back(move || placing.place_wire_block(&low, "203.0.113.50"));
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
    assert!(
        !seen.missed_after_the_door,
        "by the second door a pass was asked for while the chain was being changed"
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
