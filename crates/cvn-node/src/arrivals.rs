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

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use cvn_core::block::{block_size_bytes, sibling_wins};
use cvn_core::chain::Verdict;
use cvn_core::difficulty::is_heartbeat_height;
use cvn_core::wire::{Block, Transaction};
use cvn_net::chain::Node;
use cvn_net::mesh::Mesh;
use cvn_net::talk::Announcement;

use crate::keeper::Keeper;
use crate::races::Races;
use crate::said::{AskedBlockOutcome, Said};

/// How often a block kept for its parent looks whether the parent has come.
const PARENT_LOOKED_FOR_EVERY: Duration = Duration::from_millis(25);
/// How many blocks from one address are kept for their parents at once.
pub const KEPT_FOR_PARENTS_PER_ADDRESS: usize = 2;

thread_local! {
    /// Whether this thread is placing a block on the newest block at this
    /// moment, and will itself ask for it to be passed on once it is
    /// placed (see [`Arrivals::block_stored`]).
    static PASSES_ON_WHAT_IT_PLACES: Cell<bool> = const { Cell::new(false) };
}

/// What came of placing a block that arrived.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placing {
    /// This arrival stored it: on the newest block, or in its place.
    Placed,
    /// It stands beside the newest block and lost to it by the rule of
    /// rivals. It was dropped on purpose, and no other copy of it would
    /// fare better.
    LostToTheNewest,
    /// It was not placed, and no copy of it can be placed before a pass
    /// has run: a pass is changing the chain, or the block stands neither
    /// on the newest block nor beside it and a pass was asked for. The
    /// pass fetches whatever the block belongs to.
    LeftToAPass,
    /// It was not placed, for any other reason.
    NotPlaced,
}

/// What placing a block asks of networking: the tables of blocks asked for
/// and kept, the standing of addresses, and sending on.
pub trait Networking: Send + Sync {
    /// A copy of a block has come in. If it is one this node asked for
    /// after an announcement, how long ago it was first asked for (Go:
    /// `noteAnnouncedBlockArrived`).
    fn note_announced_block_arrived(&self, hash: &str) -> Option<Duration>;
    /// Takes that note back, for a copy that could be neither placed nor
    /// kept and is not left to a pass: the nodes that announced the block
    /// and were not asked yet are asked in their turn, and one that
    /// announces it from now on may be asked for it (see
    /// `cvn_net::relay::Relay::forget_announced_block_arrived`).
    fn forget_announced_block_arrived(&self, height: i64, hash: &str);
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
    /// Sends the newest block to whoever sent a block that lost to it by
    /// the rule of rivals (Go: `sendWinnerBack`).
    fn send_winner_back(&self, from: &str, winner: &Block);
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

    fn forget_announced_block_arrived(&self, height: i64, hash: &str) {
        if let Some(mesh) = self.0.upgrade() {
            mesh.forget_announced_block_arrived(&Announcement {
                height,
                hash: hash.to_string(),
            });
        }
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

    fn send_winner_back(&self, from: &str, winner: &Block) {
        if let Some(mesh) = self.0.upgrade() {
            mesh.send_winner_back(from, winner);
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
    /// How many blocks from each address are kept for their parents.
    kept_from: Mutex<HashMap<String, usize>>,
}

impl Arrivals {
    pub fn new(keeper: Arc<Keeper>, races: Arc<Races>, neighbours: Arc<dyn Networking>) -> Self {
        Arrivals {
            keeper,
            races,
            neighbours,
            kept_from: Mutex::default(),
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
            //
            // It stays marked as arrived. Number 90 in `PARITY.md` (see
            // `place_and_tell`) unmarks a copy that could not be placed,
            // but no copy can be placed until the pass ends: unmarked,
            // every address that announces the block meanwhile would be
            // asked for a whole copy, each to be dropped here again.
            if let Some(after) = asked {
                say(after, AskedBlockOutcome::LeftToThePass);
            }
            return;
        }
        // A block whose parent this node has asked another for, and which
        // has not come yet, is kept for a moment and placed once the
        // parent is here.
        if self.keep_for_its_parent(&block, from, asked) {
            if let Some(after) = asked {
                say(after, AskedBlockOutcome::KeptForItsParent);
            }
            return;
        }
        self.place_and_tell(&block, from, asked, false);
    }

    /// Places a block, or deals with it as one that fits nowhere, and for
    /// a block that was asked for after an announcement (`asked` is how
    /// long after) tells the owner how it ended.
    fn place_and_tell(
        self: &Arc<Self>,
        block: &Block,
        from: &str,
        asked: Option<Duration>,
        fits_nowhere: bool,
    ) {
        let began = Instant::now();
        let placing = if fits_nowhere {
            self.place_where_nothing_else_fits(block)
        } else {
            self.place_wire_block(block, from)
        };
        let Some(after) = asked else {
            return;
        };
        // How long it took is read before the block is measured, as the Go
        // program reads it.
        //
        // Go: "Checking and storing it took" is said whenever the newest
        // block is this block afterwards, whoever placed it. That is
        // mended here: it is said only when this arrival placed it (number
        // 91 in `PARITY.md`).
        let took = (placing == Placing::Placed).then(|| began.elapsed());
        let bytes = block_size_bytes(self.keeper.network(), block);
        let outcome = match took {
            Some(took) => AskedBlockOutcome::Placed { bytes, took },
            None => AskedBlockOutcome::NotPlaced { bytes },
        };
        self.keeper.say(Said::AskedBlock {
            height: block.height,
            after,
            outcome,
        });
        // Go: the block was marked as arrived before it was known whether
        // it could be placed, and stays marked, so nobody else is asked
        // for it. That is mended here: a copy that could be neither placed
        // nor kept is unmarked, so that another node may be asked for the
        // block (number 90 in `PARITY.md`). Not one that lost to the
        // newest block by the rule of rivals, nor one the chain holds by
        // now: no other copy would do more. And not one left to a pass,
        // because a pass is changing the chain or because this node is
        // behind or on another branch: no copy can be placed until a pass
        // has run, and the pass fetches the block. Unmarked, it would be
        // asked of every address that announces it meanwhile, a whole copy
        // each time, and each copy dropped again.
        if placing == Placing::NotPlaced && self.keeper.hash_at(block.height) != block.hash {
            self.neighbours
                .forget_announced_block_arrived(block.height, &block.hash);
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
        self.keep_for_its_parent(block, from, None)
    }

    /// [`Arrivals::place_after_its_parent`] for a block that may have been
    /// asked for after an announcement: `asked` is how long after it came.
    fn keep_for_its_parent(
        self: &Arc<Self>,
        block: &Block,
        from: &str,
        asked: Option<Duration>,
    ) -> bool {
        // The wait is for the parent to be held, not for it to be the
        // newest block. A rival of the newest block has a parent that is
        // held and is not the newest.
        //
        // Go: `parentIsHeld` takes the parent for held when the chain is
        // at or above the block's height, on whatever branch. That is
        // mended here: the parent is held when the block the chain holds
        // at the height below is the one this block names as its parent
        // (number 92 in `PARITY.md`). That block is read once for each
        // newest block, not at every look.
        let parent_is_held = {
            let keeper = Arc::clone(&self.keeper);
            let (parent, height) = (block.prev_hash.clone(), block.height);
            let found: Mutex<Option<((i64, String), bool)>> = Mutex::new(None);
            move || {
                let tip = keeper.tip_id();
                if tip.1 == parent {
                    return true;
                }
                let below = height.wrapping_sub(1);
                if tip.0 < below {
                    return false;
                }
                let mut found = found.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some((newest, held)) = &*found
                    && *newest == tip
                {
                    return *held;
                }
                let held = keeper
                    .block_at(below)
                    .is_some_and(|held| held.hash == parent);
                *found = Some((tip, held));
                held
            }
        };
        // So many from one address, by the name its limits are kept by. A
        // block that is not kept is dealt with at once, as one that fits
        // nowhere, and costs its sender nothing: this node may be behind.
        //
        // Go: only two for one parent and 64 in all; one address could
        // have sixteen kept, each by a thread of its own, from the eight
        // blocks it may have begun to be fetched (the third round of
        // outside review, part R13, N-12).
        if !self.take_a_kept_place(from) {
            return false;
        }
        let Some(until) = self
            .neighbours
            .keep_until_parent(&block.prev_hash, &parent_is_held)
        else {
            self.give_back_a_kept_place(from);
            return false;
        };
        let (arrivals, block, from) = (Arc::clone(self), block.clone(), from.to_string());
        self.keeper.in_background(move || {
            while Instant::now() < until && !parent_is_held() {
                std::thread::sleep(PARENT_LOOKED_FOR_EVERY);
            }
            arrivals.neighbours.done_keeping(&block.prev_hash);
            arrivals.give_back_a_kept_place(&from);
            // Go: the block is now placed in the ordinary way, also when
            // its parent never came and the chain has gone another way,
            // and if it was asked for nothing is said of how it ended.
            // That is mended here: a block whose parent is not held is
            // dealt with as a block that fits nowhere (number 92 in
            // `PARITY.md`), and the owner is told how a block that was
            // asked for ended, placed or not (number 90).
            let fits_nowhere = !parent_is_held();
            arrivals.place_and_tell(&block, &from, asked, fits_nowhere);
        });
        true
    }

    /// Takes one of the places an address has for blocks kept for their
    /// parents, and says whether there was one. A block from nobody is not
    /// counted.
    fn take_a_kept_place(&self, from: &str) -> bool {
        if from.is_empty() {
            return true;
        }
        let mut kept = self
            .kept_from
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let held = kept.entry(from.to_string()).or_default();
        if *held >= KEPT_FOR_PARENTS_PER_ADDRESS {
            return false;
        }
        *held += 1;
        true
    }

    /// Gives back a place that [`Arrivals::take_a_kept_place`] took.
    fn give_back_a_kept_place(&self, from: &str) {
        if from.is_empty() {
            return;
        }
        let mut kept = self
            .kept_from
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(held) = kept.get_mut(from) {
            *held = held.saturating_sub(1);
            if *held == 0 {
                kept.remove(from);
            }
        }
    }

    /// Checks a block that stands on the newest block and stores it, as
    /// [`Keeper::place_on_tip_seen`] does. While it does, this thread is
    /// marked as one that passes on what it places.
    fn place_on_tip(&self, block: &Block) -> (bool, Verdict, bool) {
        PASSES_ON_WHAT_IT_PLACES.with(|marked| marked.set(true));
        let came_of_it = self.keeper.place_on_tip_seen(block);
        PASSES_ON_WHAT_IT_PLACES.with(|marked| marked.set(false));
        came_of_it
    }

    /// Puts a block that arrived from another node where it belongs: on
    /// top of the chain, beside the newest block as its rival, or nowhere,
    /// in which case the node compares chains with others (Go:
    /// `placeWireBlock`). It says what came of it.
    pub fn place_wire_block(self: &Arc<Self>, block: &Block, from: &str) -> Placing {
        let keeper = &self.keeper;
        if keeper.is_changing() {
            keeper.requests.note_missed();
            return Placing::LeftToAPass;
        }
        let tip = keeper.tip_while_still();
        if block.height == tip.height.wrapping_add(1) {
            if block.prev_hash != tip.hash {
                keeper.request_pass_for_block();
                return Placing::LeftToAPass;
            }
            let (placed, verdict, newest_changed) = self.place_on_tip(block);
            self.neighbours
                .hold_sender_to_block(from, block.height, placed, verdict);
            if placed {
                self.pass_on(block);
                return Placing::Placed;
            }
            if newest_changed {
                self.newest_block_changed_meanwhile(block);
            }
            return self.not_placed_on_tip(verdict, newest_changed);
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
                // Whoever sent the loser is on it, or was, and would not
                // hear of the winner until the next block: it is sent the
                // winner now (a mend to both programs, 11 December 2026;
                // see `cvn_net::relay::Relay::winner_back_to`).
                if !from.is_empty() {
                    let (neighbours, from) = (Arc::clone(&self.neighbours), from.to_string());
                    self.keeper
                        .in_background(move || neighbours.send_winner_back(&from, &tip));
                }
                return Placing::LostToTheNewest;
            }
            let Some((adopted, verdict, newest_changed)) = self.take_the_place_of(&tip, block)
            else {
                // A pass began changing the chain since the check above.
                // The newest block is the pass's to change now.
                keeper.requests.note_missed();
                return Placing::LeftToAPass;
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
                return Placing::Placed;
            }
            if newest_changed {
                self.newest_block_changed_meanwhile(block);
            }
            return Placing::NotPlaced;
        }
        self.place_where_nothing_else_fits(block)
    }

    /// What is to be said of a block that stood one above the newest block
    /// and was not placed on it. A block that was not judged, with the
    /// newest block unchanged, was either dated ahead of the clock or
    /// turned away because a pass had begun changing the chain since the
    /// look before; the second is left to that pass. (A pass that began
    /// and ended in between is not seen here, and the block is then
    /// counted as not placed, which only lets another node be asked.)
    fn not_placed_on_tip(&self, verdict: Verdict, newest_changed: bool) -> Placing {
        if verdict == Verdict::NotJudged && !newest_changed && self.keeper.is_changing() {
            Placing::LeftToAPass
        } else {
            Placing::NotPlaced
        }
    }

    /// A block could not be placed because the newest block changed
    /// between the placing's look at it and the check with the chain held
    /// still.
    ///
    /// Go: such a block is dropped: not judged, not noted as missed, and
    /// no pass is asked for. That is mended here: a pass is asked for, as
    /// it is for a block one above the newest that names another parent,
    /// so that the block is fetched again (number 89 in `PARITY.md`). If a
    /// pass is running the request notes the block as missed instead. And
    /// nothing is asked if the chain holds this very block by now: another
    /// copy of it was placed in between.
    fn newest_block_changed_meanwhile(&self, block: &Block) {
        if self.keeper.hash_at(block.height) != block.hash {
            self.keeper.request_pass_for_block();
        }
    }

    /// Checks a rival that beats the newest block and stores it in the
    /// newest block's place, with the chain held still. It says whether
    /// the rival was stored and what the check of it found; nothing at all
    /// if a pass has begun changing the chain. A rival is left alone, and
    /// not judged, if the newest block is no longer the one it beat: the
    /// last of the three answers says so.
    fn take_the_place_of(&self, tip: &Block, rival: &Block) -> Option<(bool, Verdict, bool)> {
        let keeper = &self.keeper;
        let _still = keeper.hold_still();
        if keeper.is_changing() {
            return None;
        }
        let (mut adopted, mut verdict) = (false, Verdict::NotJudged);
        let newest_changed = keeper.tip().hash != tip.hash;
        if !newest_changed {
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
        Some((adopted, verdict, newest_changed))
    }

    /// What is left for a block that neither stands on the newest block
    /// nor beside it on the same parent (Go: `ProcessIncomingNetworkBlock`).
    /// It says whether it placed the block.
    pub fn process_incoming_network_block(self: &Arc<Self>, block: &Block) -> bool {
        self.place_where_nothing_else_fits(block) == Placing::Placed
    }

    /// [`Arrivals::process_incoming_network_block`], which says what came
    /// of the block and not only whether it was placed.
    fn place_where_nothing_else_fits(self: &Arc<Self>, block: &Block) -> Placing {
        if block.height <= 0 {
            return Placing::NotPlaced; // the first block is never taken from the network
        }
        let keeper = &self.keeper;
        // The Go program waits here for the chain to stand still, before
        // it looks whether a pass is changing it.
        let _ = keeper.tip_while_still();
        if keeper.is_changing() {
            // A pass is comparing chains; it will fetch whatever this
            // block belongs to.
            //
            // Go: the block is dropped here without being noted as missed,
            // where the placing before it notes it. That is mended here:
            // it is noted as missed, so that the pass asks again as soon
            // as it ends (number 88 in `PARITY.md`).
            keeper.requests.note_missed();
            return Placing::LeftToAPass;
        }
        let tip = keeper.tip_while_still();
        // A different block at this node's own height that does not share
        // the newest block's parent belongs to another branch. Which
        // branch to follow is decided by total work, in the pass, never by
        // which block arrived or was dated first; the newest block is not
        // touched here.
        if block.height == tip.height && block.hash != tip.hash {
            keeper.request_pass_for_block();
            return Placing::LeftToAPass;
        }
        if block.height <= tip.height {
            return Placing::NotPlaced;
        }
        // A block that does not attach to the newest block cannot be
        // checked in full here: its difficulty depends on a parent this
        // node does not hold. It has passed the first look, so it is taken
        // as a sign that this node is behind or on a side branch, and the
        // pass compares chains.
        if block.height > tip.height.wrapping_add(1) {
            keeper.request_pass_for_block();
            return Placing::LeftToAPass;
        }
        if block.prev_hash != tip.hash {
            keeper.request_pass_for_block();
            return Placing::LeftToAPass;
        }
        let (placed, verdict, newest_changed) = self.place_on_tip(block);
        if placed {
            self.pass_on(block);
            return Placing::Placed;
        }
        self.not_placed_on_tip(verdict, newest_changed)
    }

    /// A transfer came from another node. Only one that passes the full
    /// checks is kept and passed on; one already held is not passed on
    /// again; and the sender of one that is refused is held to it (Go: the
    /// checker of `queueIncomingTransfer`).
    pub fn transfer_arrived(&self, transfer: Transaction, from: &str) {
        match self.keeper.admit_transfer_judged(transfer.clone()) {
            Ok(()) => self.neighbours.broadcast_transfer(&transfer),
            Err(refused) => {
                // Go: `holdSenderToTransfer` makes the check of the
                // transfer itself a second time, to decide whether its
                // sender is at fault. That is mended here: the answer of
                // the check made at the door is used (number 93 in
                // `PARITY.md`).
                let sound_in_itself = refused.sound_in_itself;
                self.neighbours
                    .hold_sender_to_transfer(from, &refused.why.to_string(), &|| sound_in_itself);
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
    /// this.
    ///
    /// Go: a block placed on the newest block is asked to be passed on
    /// twice, once here and once by the placing, of which networking does
    /// one. That is mended here: a block this very thread is placing is
    /// left to the placing, which asks once when the block is placed
    /// (number 87 in `PARITY.md`).
    pub fn block_stored(&self, block: &Block) {
        if PASSES_ON_WHAT_IT_PLACES.with(Cell::get) {
            return;
        }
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
