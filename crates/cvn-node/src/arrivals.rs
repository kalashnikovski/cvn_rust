//! What a node makes of a block or a transfer that came from another node.
//!
//! This is `processWireBlockFrom`, `placeWireBlock` and
//! `ProcessIncomingNetworkBlock` of `blockchain_core.go`,
//! `placeAfterItsParentFrom` and the checker of `queueIncomingTransfer` in
//! `block_relay.go`, and `blockCarriesBadWork` of `security_harness.go`.
//!
//! A block that came has passed networking's first look. Here it is put
//! where it belongs: on top of the chain, beside the newest block as its
//! rival, kept a moment for a parent that is on its way, or nowhere, in
//! which case the node compares chains with others. Whoever sent it is
//! held to what the check of it found.
//!
//! Nothing here is a rule of the chain. Whether a block is sound is the
//! chain's to say (`Keeper::judge`), and which of two rivals wins is
//! `cvn_core::block::sibling_wins`.

use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use cvn_core::block::{block_size_bytes, sibling_wins};
use cvn_core::chain::Verdict;
use cvn_core::difficulty::is_heartbeat_height;
use cvn_core::transfer::check_transfer_standalone;
use cvn_core::wire::{Block, Transaction};
use cvn_net::chain::Node;
use cvn_net::mesh::Mesh;

use crate::keeper::Keeper;
use crate::races::Races;
use crate::said::{AskedBlockOutcome, Said};

/// How often a block kept for its parent looks whether the parent has come.
const PARENT_LOOKED_FOR_EVERY: Duration = Duration::from_millis(25);

/// What placing a block asks of networking: the tables of blocks asked for
/// and kept, the standing of addresses, and sending on.
pub trait Networking: Send + Sync {
    /// A copy of a block has come in. If it is one this node asked for
    /// after an announcement, how long ago it was first asked for (Go:
    /// `noteAnnouncedBlockArrived`).
    fn note_announced_block_arrived(&self, hash: &str) -> Option<Duration>;
    /// Whether a block that has overtaken its parent is kept until the
    /// parent is in place, and if so, the moment the wait runs out (see
    /// `cvn_net::relay::Relay::keep_until_parent`).
    fn keep_until_parent(&self, parent: &str, parent_is_held: &dyn Fn() -> bool)
    -> Option<Instant>;
    /// Gives back the place of a block that was kept for its parent.
    fn done_keeping(&self, parent: &str);
    /// Holds whoever sent a block to what came of it (Go:
    /// `holdSenderToBlock`).
    fn hold_sender_to_block(&self, from: &str, height: i64, placed: bool, verdict: Verdict);
    /// Holds whoever sent a transfer that was not taken to why it was not
    /// (Go: `holdSenderToTransfer`).
    fn hold_sender_to_transfer(
        &self,
        from: &str,
        refusal: &str,
        sound_in_itself: &dyn Fn() -> bool,
    );
    /// Passes a block on (Go: `BroadcastNewBlock`).
    fn broadcast_block(&self, block: &Block);
    /// Passes a transfer on (Go: `BroadcastNewTransaction`).
    fn broadcast_transfer(&self, transfer: &Transaction);
}

/// Networking as a node has it: the mesh, which may be gone when the
/// program is ending.
pub struct MeshSide<N: Node>(pub Weak<Mesh<N>>);

impl<N: Node> Networking for MeshSide<N> {
    fn note_announced_block_arrived(&self, hash: &str) -> Option<Duration> {
        self.0
            .upgrade()?
            .relay
            .note_announced_block_arrived(hash, Instant::now())
    }

    fn keep_until_parent(
        &self,
        parent: &str,
        parent_is_held: &dyn Fn() -> bool,
    ) -> Option<Instant> {
        self.0
            .upgrade()?
            .relay
            .keep_until_parent(parent, parent_is_held, Instant::now())
    }

    fn done_keeping(&self, parent: &str) {
        if let Some(mesh) = self.0.upgrade() {
            mesh.relay.done_keeping(parent);
        }
    }

    fn hold_sender_to_block(&self, from: &str, height: i64, placed: bool, verdict: Verdict) {
        if let Some(mesh) = self.0.upgrade() {
            mesh.hold_sender_to_block(from, height, placed, verdict);
        }
    }

    fn hold_sender_to_transfer(
        &self,
        from: &str,
        refusal: &str,
        sound_in_itself: &dyn Fn() -> bool,
    ) {
        if let Some(mesh) = self.0.upgrade() {
            mesh.hold_sender_to_transfer(from, refusal, sound_in_itself);
        }
    }

    fn broadcast_block(&self, block: &Block) {
        if let Some(mesh) = self.0.upgrade() {
            mesh.broadcast_block(block);
        }
    }

    fn broadcast_transfer(&self, transfer: &Transaction) {
        if let Some(mesh) = self.0.upgrade() {
            mesh.broadcast_transfer(transfer);
        }
    }
}

/// The part of a node that takes in what other nodes send.
pub struct Arrivals {
    pub keeper: Arc<Keeper>,
    pub races: Arc<Races>,
    pub neighbours: Arc<dyn Networking>,
}

impl Arrivals {
    pub fn new(keeper: Arc<Keeper>, races: Arc<Races>, neighbours: Arc<dyn Networking>) -> Self {
        Arrivals {
            keeper,
            races,
            neighbours,
        }
    }

    /// Whether a block that claims to stand on this node's newest block,
    /// or beside it, is certainly one no honest node could pass on: its
    /// identifier is not its own, it claims the wrong difficulty, or its
    /// proof of work does not meet that difficulty (Go:
    /// `blockCarriesBadWork`). All three follow from the block and its
    /// parent alone, never from this node's clock. A block that does
    /// neither cannot be judged here and is never held against anyone.
    pub fn block_carries_bad_work(&self, block: &Block) -> bool {
        let keeper = &self.keeper;
        // While the chain is being changed, what is read from it may be
        // half-way between two states, and nothing is certain enough to
        // hold against anyone.
        if keeper.is_changing() || !is_heartbeat_height(block.height) {
            return false;
        }
        // The chain is held still while the block this one builds on, and
        // the difficulty asked of it, are read.
        let expected = {
            let _still = keeper.read_still();
            if keeper.is_changing() {
                return false;
            }
            keeper.reading().difficulty_asked_of(block)
        };
        let Some(expected) = expected else {
            return false;
        };
        keeper
            .reading()
            .work_is_false(block, expected, &keeper.proofs)
    }

    /// Deals with a block that came from another node. `from` is the
    /// address it came from, which is held to what the check of the block
    /// finds; it is empty when there is nobody to hold (Go:
    /// `processWireBlockFrom`).
    pub fn block_arrived(self: &Arc<Self>, block: Block, from: &str) {
        if block.height <= 0 {
            return; // the first block is never taken from the network
        }
        let keeper = &self.keeper;
        // For a block this node asked for after an announcement, the owner
        // is told how long it took to come and how long to check and
        // store. Without those two figures a slow block cannot be told
        // from a slow node.
        let asked = self.neighbours.note_announced_block_arrived(&block.hash);
        let say = |after: Duration, outcome: AskedBlockOutcome| {
            keeper.say(Said::AskedBlock {
                height: block.height,
                after,
                outcome,
            });
        };
        if keeper.is_changing() {
            // The chain is being changed and this block cannot be placed
            // now. It is not kept, but it is not forgotten either: the
            // pass asks again as soon as it ends.
            keeper.requests.note_missed();
            if let Some(after) = asked {
                say(after, AskedBlockOutcome::LeftToThePass);
            }
            return;
        }
        // A block whose parent this node has asked another for, and which
        // has not come yet, is kept for a moment and placed once the
        // parent is here.
        if self.place_after_its_parent(&block, from) {
            if let Some(after) = asked {
                say(after, AskedBlockOutcome::KeptForItsParent);
            }
            return;
        }
        let began = Instant::now();
        self.place_wire_block(&block, from);
        if let Some(after) = asked {
            // How long it took is read before the block is measured, as
            // the Go program reads it.
            let took = (keeper.tip_id().1 == block.hash).then(|| began.elapsed());
            let bytes = block_size_bytes(keeper.network(), &block);
            let outcome = match took {
                Some(took) => AskedBlockOutcome::Placed { bytes, took },
                None => AskedBlockOutcome::NotPlaced { bytes },
            };
            say(after, outcome);
        }
    }

    /// Deals with a block that has overtaken its parent, and says whether
    /// it took the block (Go: `placeAfterItsParentFrom`). A large block is
    /// announced and then fetched, which takes one exchange longer than a
    /// small block that is simply sent. So when a small block follows a
    /// large one closely, the small one can arrive first. If its parent is
    /// one this node asked for a moment ago, the block is kept until the
    /// parent is in place, or until the wait for the parent has run out,
    /// and is then placed in the ordinary way.
    pub fn place_after_its_parent(self: &Arc<Self>, block: &Block, from: &str) -> bool {
        // The wait is for the parent to be held, not for it to be the
        // newest block. A rival of the newest block has a parent that is
        // held and is not the newest.
        let parent_is_held = {
            let keeper = Arc::clone(&self.keeper);
            let (parent, height) = (block.prev_hash.clone(), block.height);
            move || {
                let (tip_height, tip_hash) = keeper.tip_id();
                tip_hash == parent || tip_height >= height
            }
        };
        let Some(until) = self
            .neighbours
            .keep_until_parent(&block.prev_hash, &parent_is_held)
        else {
            return false;
        };
        let (arrivals, block, from) = (Arc::clone(self), block.clone(), from.to_string());
        self.keeper.in_background(move || {
            while Instant::now() < until && !parent_is_held() {
                std::thread::sleep(PARENT_LOOKED_FOR_EVERY);
            }
            arrivals.neighbours.done_keeping(&block.prev_hash);
            arrivals.place_wire_block(&block, &from);
        });
        true
    }

    /// Puts a block that arrived from another node where it belongs: on
    /// top of the chain, beside the newest block as its rival, or nowhere,
    /// in which case the node compares chains with others (Go:
    /// `placeWireBlock`).
    pub fn place_wire_block(self: &Arc<Self>, block: &Block, from: &str) {
        let keeper = &self.keeper;
        if keeper.is_changing() {
            keeper.requests.note_missed();
            return;
        }
        let tip = keeper.tip_while_still();
        if block.height == tip.height.wrapping_add(1) {
            if block.prev_hash != tip.hash {
                keeper.request_pass_for_block();
                return;
            }
            let (placed, verdict) = keeper.place_on_tip_judged(block);
            self.neighbours
                .hold_sender_to_block(from, block.height, placed, verdict);
            if placed {
                self.pass_on(block);
            }
            return;
        }
        if block.height == tip.height && block.hash != tip.hash && block.prev_hash == tip.prev_hash
        {
            // Two blocks on the same parent. More work wins, then the
            // lower identifier; every node applies the same rule, so they
            // all settle on one block. If the block that came wins, it
            // takes the newest block's place now. The loser is simply
            // dropped. Networking has already checked this block's proof
            // of work against the parent the two share, so it is a real
            // rival and the height is counted as a race.
            if sibling_wins(&tip, block) {
                self.note_race(block.height, tip.height, &tip.hash, &block.hash);
                return;
            }
            let Some((adopted, verdict)) = self.take_the_place_of(&tip, block) else {
                // A pass began changing the chain since the check above.
                // The newest block is the pass's to change now.
                keeper.requests.note_missed();
                return;
            };
            self.neighbours
                .hold_sender_to_block(from, block.height, adopted, verdict);
            if adopted {
                self.note_race(block.height, tip.height, &block.hash, &tip.hash);
                keeper.say(Said::TipSwitch {
                    height: block.height,
                    adopted: block.hash.clone(),
                    local: tip.hash.clone(),
                });
            }
            return;
        }
        self.process_incoming_network_block(block);
    }

    /// Checks a rival that beats the newest block and stores it in the
    /// newest block's place, with the chain held still. It says whether
    /// the rival was stored and what the check of it found; nothing at all
    /// if a pass has begun changing the chain. A rival is left alone, and
    /// not judged, if the newest block is no longer the one it beat.
    fn take_the_place_of(&self, tip: &Block, rival: &Block) -> Option<(bool, Verdict)> {
        let keeper = &self.keeper;
        let _still = keeper.hold_still();
        if keeper.is_changing() {
            return None;
        }
        let (mut adopted, mut verdict) = (false, Verdict::NotJudged);
        if keeper.tip().hash == tip.hash {
            verdict = keeper.judge(rival);
            if verdict == Verdict::Sound {
                adopted = keeper.store(rival);
                if !adopted {
                    // Found sound and yet not stored: this node's own
                    // trouble, as when a block is placed on the newest.
                    // (The rival beat the newest block by the same count
                    // the store uses, so the store did not turn it away as
                    // the weaker of the two.)
                    verdict = Verdict::OwnDamage;
                }
            }
            if verdict == Verdict::OwnDamage {
                // The owner is told. Nothing is held off for it: a rival
                // of the newest block starts no comparison of chains, and
                // the next block on top of the newest is checked as usual.
                keeper.say_block_trouble(rival);
            }
        }
        Some((adopted, verdict))
    }

    /// What is left for a block that neither stands on the newest block
    /// nor beside it on the same parent (Go: `ProcessIncomingNetworkBlock`).
    pub fn process_incoming_network_block(self: &Arc<Self>, block: &Block) {
        if block.height <= 0 {
            return; // the first block is never taken from the network
        }
        let keeper = &self.keeper;
        // The Go program waits here for the chain to stand still, before
        // it looks whether a pass is changing it.
        let _ = keeper.tip_while_still();
        if keeper.is_changing() {
            // A pass is comparing chains; it will fetch whatever this
            // block belongs to.
            return;
        }
        let tip = keeper.tip_while_still();
        // A different block at this node's own height that does not share
        // the newest block's parent belongs to another branch. Which
        // branch to follow is decided by total work, in the pass, never by
        // which block arrived or was dated first; the newest block is not
        // touched here.
        if block.height == tip.height && block.hash != tip.hash {
            keeper.request_pass_for_block();
            return;
        }
        if block.height < tip.height {
            return;
        }
        // A block that does not attach to the newest block cannot be
        // checked in full here: its difficulty depends on a parent this
        // node does not hold. It has passed the first look, so it is taken
        // as a sign that this node is behind or on a side branch, and the
        // pass compares chains.
        if block.height > tip.height.wrapping_add(1) {
            keeper.request_pass_for_block();
            return;
        }
        if block.height == tip.height.wrapping_add(1) && block.prev_hash != tip.hash {
            keeper.request_pass_for_block();
            return;
        }
        if block.height == tip.height.wrapping_add(1) && keeper.place_on_tip(block) {
            self.pass_on(block);
        }
    }

    /// A transfer came from another node. Only one that passes the full
    /// checks is kept and passed on; one already held is not passed on
    /// again; and the sender of one that is refused is held to it (Go: the
    /// checker of `queueIncomingTransfer`).
    pub fn transfer_arrived(&self, transfer: Transaction, from: &str) {
        match self.keeper.admit_transfer(transfer.clone()) {
            Ok(()) => self.neighbours.broadcast_transfer(&transfer),
            Err(refusal) => {
                let network = self.keeper.network();
                self.neighbours
                    .hold_sender_to_transfer(from, &refusal.to_string(), &|| {
                        check_transfer_standalone(network, &transfer).is_ok()
                    });
            }
        }
    }

    /// What follows when a block has been stored, whoever stored it: it is
    /// passed on, unless the chain is being changed (Go: the end of
    /// `SaveBlockToStorageInternal`). A block stored while catching up is
    /// one the network already has. This is what a node's
    /// `Others::block_stored` does. It is called with the chain held still,
    /// and waits for nothing: the sending is done on a thread of its own.
    ///
    /// So a rival that takes the newest block's place is passed on by
    /// this, and a block placed on the newest block is asked to be passed
    /// on twice, of which networking does one.
    pub fn block_stored(&self, block: &Block) {
        if !self.keeper.is_changing() && !block.transactions.is_empty() {
            self.pass_on(block);
        }
    }

    /// Passes a block on, on a thread of its own.
    fn pass_on(&self, block: &Block) {
        let (neighbours, block) = (Arc::clone(&self.neighbours), block.clone());
        self.keeper
            .in_background(move || neighbours.broadcast_block(&block));
    }

    /// Counts a height at which two valid blocks stood on one parent, and
    /// tells the owner once for a height.
    fn note_race(&self, height: i64, tip_height: i64, kept: &str, lost: &str) {
        let sentence = self
            .races
            .note(height, tip_height, kept, lost, self.keeper.clock.unix());
        if let Some(sentence) = sentence {
            self.keeper.say(Said::Race(sentence));
        }
    }
}
