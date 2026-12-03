//! Catching up when the program starts, and blocks taken on one node's
//! word.
//!
//! The download at the start is a series of ordinary passes, so everything
//! a pass does to avoid being misled applies here too. It carries on for as
//! long as a seed (or a node the owner named) claims a better chain and
//! each pass brings this node closer. It does not wait on the claims of
//! any other node: one of those could claim a height it will never deliver
//! and keep this node from ever starting to mine.
//!
//! The blocks a node downloads at the start came from one source, usually
//! a seed, and nobody else has vouched for them yet. So they are not
//! counted against the limit on replacing blocks until a node that is not
//! a seed has shown that it holds the same chain (see
//! `cvn_net::sync::Download`). A private node asks nobody but the seeds:
//! for it two different seeds settle the download.
//!
//! This is the rest of the Go program's `sync_pass.go`, and the look its
//! watchdog takes once a minute (`blockchain_core.go`).

use std::collections::HashSet;
use std::sync::Arc;

use cvn_core::chain::peer_chain_is_better;
use cvn_net::sync::{
    DOWNLOAD_SETTLE_EVERY, INITIAL_DOWNLOAD_MAX_PASSES, INITIAL_DOWNLOAD_OTHER_PASSES,
    height_to_settle_on, seeds_that_hold, stored_download_height,
};

use crate::keeper::Keeper;
use crate::said::Said;

/// How far ahead another node must be for the watchdog to start a pass. A
/// node one or two blocks ahead is ordinary, and is left to the blocks
/// that are on their way.
pub const LAG_THRESHOLD_BLOCKS: i64 = 3;

impl Keeper {
    /// Catches up with the network when the program starts, before mining
    /// begins.
    pub fn run_initial_download(self: &Arc<Self>) {
        self.say(Said::CatchingUp);
        self.begin_initial_download();
        for _ in 0..INITIAL_DOWNLOAD_MAX_PASSES {
            let before = self.total_work();
            self.trigger_pass();
            if self.total_work() <= before {
                break; // nothing gained: nobody had anything better, or it did not hold up
            }
            self.say_download_progress();
            if !self.trusted_source_claims_better() {
                break;
            }
        }
        // The seeds have nothing more to give. Before this node settles on
        // what they gave it, it asks the other nodes it knows of, a few
        // times at most: a seed is a convenience, not an authority, and if
        // another node proves more work, that is the chain to follow.
        for _ in 0..INITIAL_DOWNLOAD_OTHER_PASSES {
            let before = self.total_work();
            self.trigger_pass();
            if self.total_work() <= before {
                break;
            }
            self.say_download_progress();
        }
        self.try_settle_initial_download();
        self.say(Said::StartingAt {
            height: self.tip().height,
        });
    }

    /// Says how far the download has got, with a bar when the height the
    /// other node reported is known.
    fn say_download_progress(&self) {
        self.say(Said::Progress {
            height: self.tip().height,
            target: self.height_heard(),
        });
    }

    /// Whether a seed, or a node the owner named, claims a chain better
    /// than this one.
    pub fn trusted_source_claims_better(&self) -> bool {
        let tiers = self.others.tiers();
        let Some(trusted) = tiers.first() else {
            return false;
        };
        let (our_height, our_work) = (self.tip().height, self.total_work());
        for gateway in trusted {
            if self.sources.is_set_aside(gateway, self.clock.instant()) {
                continue;
            }
            let (height, work) = self.others.chain_status(gateway);
            if peer_chain_is_better(height, work.as_ref(), our_height, our_work) {
                return true;
            }
        }
        false
    }

    /// Called when the program starts catching up. If an earlier run ended
    /// before its download was settled, the height that run started from
    /// still stands.
    pub fn begin_initial_download(&self) {
        let height = self.tip().height;
        self.with_file(|chain| {
            let stored = chain
                .unsettled_download_from()
                .and_then(|text| stored_download_height(&text));
            let from = self.download.begin(height, stored);
            let _ = chain.set_unsettled_download_from(Some(from));
        });
    }

    /// Ends the exemption for blocks received from now on.
    fn settle_initial_download(&self, vouched_by: &str) {
        let tip = self.tip().height;
        let was_open = self.download.settle(tip);
        self.with_file(|chain| {
            let _ = chain.set_unsettled_download_from(None);
        });
        if was_open {
            self.say(Said::Settled {
                vouched_by: vouched_by.to_string(),
                tip,
            });
        }
    }

    /// The nodes this one knows of, other than the seeds: those the owner
    /// named, those that have delivered blocks, those remembered from
    /// earlier runs, those connected now, and those that cannot be called
    /// but can be asked down a connection that is open.
    pub fn nodes_that_are_not_seeds(&self) -> Vec<String> {
        let seeds: HashSet<String> = self.others.seed_urls().into_iter().collect();
        let mut seen: HashSet<String> = HashSet::new();
        let mut others = Vec::new();
        let mut tiers = vec![self.others.operator_sources()];
        tiers.extend(self.others.tiers());
        for source in tiers.into_iter().flatten() {
            if !seeds.contains(&source) && seen.insert(source.clone()) {
                others.push(source);
            }
        }
        others
    }

    /// Asks the nodes that are not seeds whether they hold this node's
    /// chain, and settles the download if one does. It asks about a block
    /// a little below the newest, so that a block still on its way round
    /// the network does not look like a disagreement.
    pub fn try_settle_initial_download(&self) {
        let (open, from, replaced) = self.download.standing();
        if !open {
            return;
        }
        let tip = self.tip().height;
        // "Nothing was downloaded" holds only if no block was replaced
        // either. A node that gave up blocks of its own for a shorter
        // chain with more work stands no higher than it began, and yet
        // holds blocks it took on somebody's word.
        if tip <= from && !replaced {
            self.settle_initial_download("Nothing was downloaded, so nobody else need hold");
            return;
        }
        let height = height_to_settle_on(tip, from);
        let ours = self.hash_at(height);
        if ours.is_empty() {
            return;
        }
        for source in self.nodes_that_are_not_seeds() {
            if self.others.block_hash(&source, height).as_deref() == Some(ours.as_str()) {
                self.settle_initial_download("A node that is not a seed holds");
                return;
            }
        }
        // A private node asks nobody but the seeds: two different seeds
        // settle it.
        if self.others.is_private()
            && seeds_that_hold(
                &self.others.seed_urls(),
                height,
                &ours,
                |seed| self.others.skip_seed_on_this_machine(seed),
                |seed, height| self.others.block_hash(seed, height),
            ) >= 2
        {
            self.settle_initial_download("Two seeds hold");
        }
    }

    /// Keeps trying until the download is settled.
    pub fn run_download_settler(&self) {
        loop {
            std::thread::sleep(DOWNLOAD_SETTLE_EVERY);
            self.try_settle_initial_download();
            if !self.download.standing().0 {
                return;
            }
        }
    }

    /// One look of the safety net for a node that has silently fallen
    /// behind or onto a side branch: it asks these nodes for their height
    /// and starts a pass if any is well ahead, or holds more work without
    /// being longer. It says whether it started one. The program takes
    /// this look once a minute.
    pub fn look_for_lag(self: &Arc<Self>, gateways: &[String]) -> bool {
        if self.is_changing() {
            return false;
        }
        let local_height = {
            let _still = self.hold_still();
            self.tip().height
        };
        let local_work = self.total_work();
        for gateway in gateways {
            let (remote_height, remote_work) = self.others.chain_status(gateway);
            let far_behind = remote_height >= local_height + LAG_THRESHOLD_BLOCKS;
            // A chain can hold more work without being longer.
            let more_work = remote_work.is_some_and(|work| {
                remote_height > 0 && remote_height <= local_height && work > local_work.into()
            });
            if !far_behind && !more_work {
                continue;
            }
            let said = if far_behind {
                Said::FarBehind {
                    gateway: gateway.clone(),
                    theirs: remote_height,
                    ours: local_height,
                }
            } else {
                Said::MoreWorkElsewhere {
                    gateway: gateway.clone(),
                    theirs: remote_height,
                    ours: local_height,
                }
            };
            self.say(said);
            let keeper = Arc::clone(self);
            self.in_background(move || keeper.trigger_pass());
            return true;
        }
        false
    }
}
