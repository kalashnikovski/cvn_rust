//! One pass of catching up: comparing this node's chain with another
//! node's, and following the other if it proves more work.
//!
//! What another node says about itself is a claim, not a fact. A pass asks
//! the node that claims the best chain where the two chains part, and takes
//! this node's own blocks off only once the other branch has shown more
//! work than they hold. It then adds the other node's blocks one after
//! another, each checked against every rule. If what it ends with is worse
//! than what it gave up, it puts the node's own blocks back.
//!
//! A source that claimed a better chain owes one. If the pass ends with the
//! chain no better and the fault was not this node's, the source is set
//! aside for a while. A source one of whose blocks broke a rule is held to
//! this too, whatever it sent before that block.
//!
//! This is `TriggerActiveReSyncPass` of the Go program's `sync_pass.go`,
//! with what starts a pass. None of it is a rule of the chain.

use std::sync::Arc;
use std::time::Instant;

use cvn_core::chain::Verdict;
use cvn_core::records::Damage;
use cvn_core::wire::Block;
use cvn_net::asks::{is_wire_source, wire_source_host};
use cvn_net::sync::{
    AfterMiss, CHAIN_COMPARISONS_PER_PASS, Probed, SYNC_PASS_LIMIT, find_common_ancestor,
};

use crate::keeper::Keeper;
use crate::own_damage::{block_dated_just_ahead, rollback_trouble};
use crate::said::Said;

/// How a pass ended, for what becomes of its source.
#[derive(Debug, Default)]
struct Ending {
    /// The pass ended without a verdict on the source's chain, and the
    /// source is not held to it.
    blameless: bool,
    /// A block could not be checked or stored on account of this node's
    /// own file.
    own_trouble: bool,
    /// A block this pass fetched from the source has been stored.
    stored_from_source: bool,
    /// A block this pass fetched from the source broke a rule while it
    /// stood on the block this node holds at the height below: the block
    /// itself is at fault. A block that was not judged, because it names
    /// another block below it or is dated ahead, does not count here.
    sent_a_block_not_valid: bool,
    /// The source sent no blocks from a height it had reported, and that
    /// height.
    no_blocks_came: bool,
    no_blocks_from: i64,
}

/// Gives back what a pass holds, however the pass ends: the proofs worked
/// out ahead, the node standing still, and "a pass is running".
struct GivenBack<'a>(&'a Keeper);

impl Drop for GivenBack<'_> {
    fn drop(&mut self) {
        self.0.proofs.release();
        // Whatever this pass paused, this pass resumes.
        self.0.set_changing(false);
        self.0.requests.end_pass();
    }
}

impl Keeper {
    /// Runs one pass, unless one is already running, and then starts
    /// whatever is to follow it.
    pub fn trigger_pass(self: &Arc<Self>) {
        if self.run_one_pass() {
            self.catch_up_after_missed_block();
        }
    }

    /// Runs one pass, unless one is already running, and says whether it
    /// ran. What is to follow it is left to whoever called.
    pub fn run_one_pass(&self) -> bool {
        if !self.requests.begin_pass() {
            return false;
        }
        let _given_back = GivenBack(self);
        self.pass();
        true
    }

    /// Starts a pass because a block arrived that does not fit on this
    /// node's chain, unless one was started that way a moment ago.
    pub fn request_pass_for_block(self: &Arc<Self>) {
        if self.requests.request_for_block(self.clock.unix()) {
            let keeper = Arc::clone(self);
            self.in_background(move || keeper.trigger_pass());
        }
    }

    /// Starts a pass for a block that was dropped while a pass ran: now,
    /// or, when one was started for the same reason a moment ago, once the
    /// spacing has run out.
    pub fn catch_up_after_missed_block(self: &Arc<Self>) {
        match self.requests.after_missed_block(self.clock.unix_nanos()) {
            AfterMiss::Nothing => {}
            AfterMiss::Wait(wait) => {
                let keeper = Arc::clone(self);
                self.in_background(move || {
                    std::thread::sleep(wait);
                    keeper.requests.waited();
                    keeper.catch_up_after_missed_block();
                });
            }
            AfterMiss::Start => {
                let keeper = Arc::clone(self);
                self.in_background(move || keeper.trigger_pass());
            }
        }
    }

    fn pass(&self) {
        let start_tip = self.tip();
        if self
            .own_damage
            .block_check_held_off(&start_tip.hash, self.clock.instant())
        {
            // This node lately could not check or store a block on top of
            // the one it still has on top, because of its own file, and
            // said so. Comparing chains again now would fetch the same
            // blocks and stop at the same place.
            return;
        }
        let start_work = match self.total_work_checked() {
            Ok(work) => work,
            Err(Damage(why)) => {
                // A node that cannot say how much work its own chain holds
                // does not go looking for a better one. It would take any
                // chain for better, and set aside the node that offered it
                // when nothing came of it.
                self.say(Said::CannotCountOwnWork { why });
                return;
            }
        };
        let tiers = self.others.tiers();
        let (source, claimed_height) = self.sources.choose_as_time_passes(
            &tiers,
            start_tip.height,
            start_work,
            || self.clock.instant(),
            |gateway| {
                let asked_at = self.clock.instant();
                let (height, work) = self.others.chain_status(gateway);
                Probed {
                    height,
                    work,
                    answered_in: self.clock.instant().saturating_duration_since(asked_at),
                }
            },
        );
        if source.is_empty() {
            return;
        }
        self.say(Said::Comparing {
            source: source.clone(),
            height: claimed_height,
        });
        self.set_height_heard(claimed_height);
        // A node asked down its own connection has now had its turn.
        self.others.note_wire_source_chosen(&source);
        // The time a pass may take is counted from here, once a source is
        // chosen: asking many that are not there could use it all up.
        let deadline = self.clock.instant() + SYNC_PASS_LIMIT;

        let mut ending = Ending::default();
        self.follow(
            &source,
            claimed_height,
            &start_tip,
            start_work,
            deadline,
            &mut ending,
        );
        self.settle_with(&source, claimed_height, start_work, &ending);
    }

    /// What becomes of the source when the pass is over.
    fn settle_with(&self, source: &str, claimed_height: i64, start_work: u128, ending: &Ending) {
        let now = self.clock.instant();
        let grew = self.total_work() > start_work;
        if grew && ending.stored_from_source && is_wire_source(source) {
            // A node asked down its own connection delivered blocks this
            // node placed: its address has a good record. Only for a block
            // that was fetched from it and stored. That the chain grew
            // while it had its turn is not enough: the block may have come
            // from a neighbour meanwhile.
            self.others.note_good_block_from(wire_source_host(source));
        }
        // Go: a source whose chain breaks a rule part-way, after at least
        // one sound block, ends the pass with more work than it began
        // with, so it "delivered"; it is chosen again at the next pass,
        // sends the bad block again, and is set aside then. Here the pass
        // that finds the bad block is settled as one in which the source
        // did not deliver: number 64 in `PARITY.md`. Only for a block that
        // breaks a rule. A pass that ends on a block that was not judged
        // is settled as the Go program settles it.
        if grew && !ending.sent_a_block_not_valid {
            // Go: the source is remembered "for delivering" whenever the
            // chain holds more work than when the pass began, whoever the
            // blocks came from. Here only a source from which this pass
            // fetched a block and stored it is remembered, as an address's
            // good record is kept: number 63 in `PARITY.md`.
            if ending.stored_from_source {
                self.sources.note_delivered(source, now);
            }
        } else if ending.blameless {
        } else if self.others.wire_source_gave_no_answer(source) {
            // It was busy, or an answer was lost. That says nothing about
            // its chain, and it is not set aside; it has had its turn.
            self.say(Said::WireUnanswered {
                source: source.to_string(),
            });
        } else if ending.no_blocks_came && self.sources.excuse_once(source, now) {
            self.say(Said::ExcusedOnce {
                source: source.to_string(),
                claimed: claimed_height,
                from: ending.no_blocks_from,
            });
            self.requests.note_missed();
        } else {
            self.sources.forget_delivery(source);
            let sentence = self.sources.set_aside(
                source,
                "claimed a better chain and did not deliver one",
                now,
            );
            self.say(Said::SetAside(sentence));
        }
    }

    /// The pass once its source is chosen.
    fn follow(
        &self,
        source: &str,
        claimed_height: i64,
        start_tip: &Block,
        start_work: u128,
        deadline: Instant,
        ending: &mut Ending,
    ) {
        let source_name = || source.to_string();
        let reorg_limit = self.network().economics.reorg_limit_blocks;

        // How far back to look for the point where the chains part. A node
        // never replaces more of its own blocks than the limit, so there
        // is no reason to look further back than that.
        //
        // The comparison is made over the network, and takes a moment. The
        // point it finds is where the source's chain parts from this chain
        // as it was when the comparison began. If a block arrived from a
        // neighbour meanwhile, that point is one below the newest block
        // although the two chains never parted. So the point is only acted
        // on if the newest block is still the one the comparison was made
        // against. If it is not, the chains are compared again as they now
        // are.
        let mut compared_with = start_tip.clone();
        let mut tries = 1;
        let (ancestor, tip, still) = loop {
            let lowest = self
                .download
                .lowest_replaceable_ancestor(compared_with.height, reorg_limit);
            let found = find_common_ancestor(
                lowest,
                compared_with.height,
                |height| self.hash_at(height),
                |height| self.others.block_hash(source, height),
            );
            let Some(ancestor) = found else {
                // A lost request proves nothing about the source's chain.
                // The pass ends without a verdict, and the source is not
                // blamed for it.
                self.say(Said::StoppedAnswering {
                    source: source_name(),
                });
                ending.blameless = true;
                return;
            };
            if ancestor < 0 {
                if lowest > 0 {
                    self.say(Said::PartsTooFarBack {
                        source: source_name(),
                        limit: reorg_limit,
                        database_file: self.database_file.clone(),
                    });
                } else {
                    self.say(Said::SharesNoBlock {
                        source: source_name(),
                    });
                }
                return;
            }
            let still = self.hold_still();
            let tip = self.tip();
            if tip.hash == compared_with.hash {
                break (ancestor, tip, still); // the chain stays held still
            }
            drop(still);
            if tries >= CHAIN_COMPARISONS_PER_PASS {
                // Blocks keep arriving faster than the chains can be
                // compared. That is no fault of the source; the next pass
                // starts afresh.
                self.say(Said::KeptChanging {
                    source: source_name(),
                });
                ending.blameless = true;
                self.requests.note_missed();
                return;
            }
            compared_with = tip;
            tries += 1;
        };

        // The chain is held still from here.
        let mut removed: Vec<Block> = Vec::new();
        if ancestor < tip.height {
            let depth = self.download.counted_reorg_depth(tip.height, ancestor);
            if !self.network().reorg_depth_allowed(depth) {
                drop(still);
                self.say(Said::PartsBeyondLimit {
                    source: source_name(),
                    depth,
                    limit: reorg_limit,
                });
                return;
            }
            if self
                .own_damage
                .rollback_held_off(ancestor, self.clock.instant())
            {
                // This node lately could not take its own blocks off this
                // far down, because of its own file, and said so. What
                // stopped it is still there. The source is not at fault.
                drop(still);
                ending.blameless = true;
                return;
            }
            // Switching would discard this node's blocks above the shared
            // one. Do it only if the other branch proves more work than
            // those blocks hold.
            let our_tip_work = self.work_through_checked(tip.height);
            let our_ancestor_work = self.work_through_checked(ancestor);
            let (our_tip_work, our_ancestor_work) = match (our_tip_work, our_ancestor_work) {
                (Ok(tip_work), Ok(ancestor_work)) => (tip_work, ancestor_work),
                (Err(Damage(why)), _) | (_, Err(Damage(why))) => {
                    // A node that cannot say how much work its own chain
                    // holds cannot say that another holds more. It keeps
                    // its chain. This is no fault of the source.
                    drop(still);
                    self.say(Said::KeepingUncounted {
                        source: source_name(),
                        why,
                    });
                    ending.blameless = true;
                    return;
                }
            };
            // The work of this node's own branch. Below nought only if the
            // node's own records of work run backwards.
            //
            // Go: any branch then counts as proving more, a branch of no
            // blocks too; the node takes its own blocks off, finds nothing
            // better and puts them back. Here records that run backwards
            // are this node's own damage, like records that cannot be
            // read: the other branch does not win by them, no block is
            // taken off, and the owner is told (number 66 in `PARITY.md`).
            let Some(our_branch_work) = our_tip_work.checked_sub(our_ancestor_work) else {
                drop(still);
                self.say(Said::KeepingUncounted {
                    source: source_name(),
                    why: format!(
                        "this node's records give less work through its newest block, #{}, than through block #{ancestor} below it: this node's database is damaged",
                        tip.height
                    ),
                });
                ending.blameless = true;
                return;
            };
            let ancestor_hash = self.hash_at(ancestor);
            drop(still);
            // The other node is asked for its blocks as this goes. Nobody
            // is kept from writing to the file meanwhile.
            let (their_work, theirs_wins) = self.reading().measure_candidate_branch(
                &mut |start| self.others.block_batch(source, start).0,
                ancestor,
                &ancestor_hash,
                claimed_height,
                our_branch_work,
                &self.proofs,
            );
            if !theirs_wins {
                self.say(Said::KeepingOurs {
                    source: source_name(),
                    theirs: their_work,
                    ancestor,
                    ours: our_branch_work as i128,
                });
                return;
            }
            let still = self.hold_still();
            if self.tip().hash != tip.hash {
                // The newest block moved while the other branch was being
                // measured. Start over on the next pass; this is no fault
                // of the source. The next pass follows in seconds.
                drop(still);
                self.say(Said::ChangedWhileMeasured {
                    source: source_name(),
                });
                ending.blameless = true;
                self.requests.note_missed();
                return;
            }
            self.say(Said::Switching {
                source: source_name(),
                ancestor,
                count: tip.height - ancestor,
            });
            self.pause_for_chain_change();
            removed = self.roll_back_to(ancestor);
            if removed.is_empty() {
                // Not one block came off. The rollback takes all of them
                // or none, and something this node needs to undo one of
                // its own blocks is missing or cannot be read. The pass
                // ends here, blames nobody, and remembers.
                drop(still);
                self.own_damage
                    .note_rollback_refused(ancestor, self.clock.instant());
                self.say_own_damage("rollback", &rollback_trouble(ancestor));
                ending.blameless = true;
                self.say(Said::NothingChanged {
                    height: self.tip().height,
                });
                return;
            }
            self.download.note_replaced_blocks();
            drop(still);
        } else {
            drop(still);
        }

        while self.clock.instant() < deadline {
            let tip_when_asked = self.tip();
            let next = tip_when_asked.height + 1;
            if next > claimed_height {
                break;
            }
            let (mut batch, mut answered) = self.others.block_batch(source, next);
            if batch.is_empty() && answered {
                // It answered, with no blocks from a height it had
                // reported. If it still reports that height, the answer is
                // asked for once more: a node that was changing its chain a
                // moment ago may be done by now.
                let (height_now, _) = self.others.chain_status(source);
                if height_now >= next {
                    (batch, answered) = self.others.block_batch(source, next);
                } else {
                    answered = false; // it no longer claims the block at all
                }
            }
            if batch.is_empty() {
                // No answer, or a source that no longer holds what it
                // reported, may be excused once. One that goes on reporting
                // the block and goes on sending nothing is not.
                ending.no_blocks_came = !answered;
                ending.no_blocks_from = next;
                break;
            }
            if claimed_height - next > 100 {
                // The bar is drawn here, as the blocks arrive.
                self.say(Said::Downloading {
                    next,
                    claimed: claimed_height,
                });
            }
            // Only now, with blocks in hand to add, is the rest of the node
            // asked to stand still.
            self.pause_for_chain_change();
            // The blocks are taken a few at a time. The proofs of each few
            // are worked out on several cores, with the chain free, and
            // then those blocks are checked and stored one after another.
            let at_once = match self.proofs.at_once(self.network()) {
                0 => batch.len(),
                at_once => at_once,
            };
            let mut stands_on = tip_when_asked.hash;
            let (mut refused, mut moved) = (false, false);
            let mut from = 0;
            while from < batch.len() && !refused && !moved {
                let part = &batch[from..(from + at_once).min(batch.len())];
                self.prepare_proofs(part);
                let still = self.hold_still();
                let tip_now = self.tip();
                if tip_now.hash != stands_on {
                    // The newest block changed while these blocks were on
                    // their way. If the new one is among the blocks just
                    // fetched, they still fit and the pass goes on. If it
                    // is not, they belong on a block this node no longer
                    // has on top, and checking them would find the first
                    // "not valid" and blame a source that sent nothing
                    // wrong. The pass ends without a verdict and another
                    // follows.
                    let expected = batch
                        .iter()
                        .any(|block| block.height == tip_now.height && block.hash == tip_now.hash);
                    if !expected {
                        drop(still);
                        self.say(Said::ChangedOnTheWay {
                            source: source_name(),
                        });
                        ending.blameless = true;
                        self.requests.note_missed();
                        moved = true;
                        break;
                    }
                }
                for block in part {
                    if block.height != self.tip().height + 1 {
                        continue;
                    }
                    let mut verdict = self.judge(block);
                    if verdict == Verdict::Sound && !self.store(block) {
                        // Found sound, with the chain held still, and yet
                        // not stored: this node's own trouble.
                        verdict = Verdict::OwnDamage;
                    }
                    if verdict != Verdict::Sound {
                        // A block that fails here because this node took
                        // the very same block another way a moment ago is
                        // no fault of the source.
                        //
                        // Go: a block that carries no identifier, at a
                        // height where this node holds no block, is passed
                        // over here too: "no identifier" is taken to equal
                        // "no block". Here a block with no identifier is
                        // never taken for one already held; it is a block
                        // that fails (number 65 in `PARITY.md`).
                        if !block.hash.is_empty() && self.hash_at(block.height) == block.hash {
                            continue;
                        }
                        if verdict == Verdict::OwnDamage {
                            // The source sent nothing wrong and is not set
                            // aside for it.
                            self.say(Said::OwnFileInTheWay {
                                height: block.height,
                                source: source_name(),
                            });
                            self.say_block_trouble(block);
                            ending.own_trouble = true;
                            ending.blameless = true;
                        } else if verdict == Verdict::NotJudged
                            && block_dated_just_ahead(block.timestamp, self.clock.unix())
                        {
                            // Dated a little ahead of this node's clock. A
                            // node whose clock runs a few seconds ahead of
                            // this one took the same block rightly.
                            self.say(Said::DatedAhead {
                                height: block.height,
                                source: source_name(),
                            });
                            ending.blameless = true;
                        } else {
                            self.say(Said::NotValid {
                                height: block.height,
                                source: source_name(),
                            });
                            // Number 64 in `PARITY.md` holds the source to
                            // this block only if the block itself is at
                            // fault. One that was not judged may only name
                            // another block below it than this node holds:
                            // an honest source that replaced its newest
                            // blocks between two answers sends such a
                            // block, and the next pass finds where the two
                            // chains now part.
                            ending.sent_a_block_not_valid = verdict == Verdict::BreaksARule;
                        }
                        refused = true;
                        break;
                    }
                    ending.stored_from_source = true;
                }
                stands_on = self.tip().hash;
                drop(still);
                from += at_once;
            }
            // Stop if the batch moved this node nowhere, rather than asking
            // for it again.
            if moved || refused || self.tip().height < next {
                break;
            }
        }

        let mut put_back = true;
        if !removed.is_empty() && self.total_work() < start_work {
            // The other branch did not hold up under full checking (or the
            // source went away), and what this node has now is worse than
            // what it gave up.
            self.say(Said::Restoring {
                count: removed.len(),
                ancestor,
            });
            let still = self.hold_still();
            self.restore(ancestor, &removed);
            put_back = self.tip().hash == tip.hash;
            drop(still);
        }
        if ending.own_trouble && put_back {
            // The wait before the next try is counted against the block
            // this node has on top now that the pass is over. If the
            // blocks could not be put back, nothing is held off: the next
            // pass is what recovers.
            self.own_damage
                .note_block_not_checkable(&self.tip().hash, self.clock.instant());
        }
        self.say(Said::Finished {
            height: self.tip().height,
        });
    }

    /// Works out, on several cores, the proofs of a few blocks that are
    /// about to be checked and added, and reports how many it prepared.
    pub(crate) fn prepare_proofs(&self, part: &[Block]) -> usize {
        // What to work out is read from the chain; the working out itself
        // is done with the file let go.
        let wanted = self.proofs.wanted(self.reading(), part, self.clock.unix());
        match wanted {
            Some(wanted) => self.proofs.work_out(&wanted),
            None => 0,
        }
    }
}
