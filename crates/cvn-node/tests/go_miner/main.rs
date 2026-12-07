//! The Go program's own tests of what a miner decides, translated (see
//! `crates\cvn-core\tests\TRANSLATING.md` for the rules).
//!
//! The piece is `miner.rs` and `built_in_miner.rs` of this crate, which are
//! the Go files `builtin_miner.go`, `mining_readiness.go` and (for
//! `miningThreads`) `fast_miner.go`, and `start\fast_miner.rs`, which is the
//! rest of `fast_miner.go`. The Go files with the tests, all in
//! `E:\cvn_node\node`, and what became of each test that calls a function of
//! those:
//!
//! | Go test | Rust test | Notes |
//! |---|---|---|
//! | `mining_readiness_test.go` `TestMiningHoldDecision` | `mining_readiness::mining_hold_decision` | all ten cases and both checks |
//! | `mining_readiness_test.go` `TestHeartbeatRetarget` | not here: `cvn-core\tests\go_difficulty\mining_readiness.rs` | it tests the difficulty rule, not the miner |
//! | `miner_status_test.go` `TestTheMinerWindowSaysWhatTheNodeIsDoing` | `miner_status::the_miner_window_says_what_the_node_is_doing` | the Go globals (`IsSyncingActive`, `MiningHoldActive`, `networkHeightHeard`) are a `MiningHold` and the `catching_up` argument |
//! | `miner_status_test.go` `TestTheShortStatusFitsTheHeading` | `miner_status::the_short_status_fits_the_heading` | the held case gives no reason, as the Go case leaves whatever reason an earlier test left; the short answer is the same |
//! | `miner_status_test.go` `TestAverageOfLast` | `miner_status::average_of_last_gives_the_average_of_the_newest_readings` | all |
//! | `miner_status_test.go` `TestProgressBar` | `miner_status::progress_bar_draws_done_out_of_total` | all (`progress_bar` is `said.rs`, used by `status`) |
//! | `miner_status_test.go` `TestTheFastMinersRetriesAreNotShown` | `miner_status::the_fast_miners_retries_are_not_shown` | all; the times are moments counted from one the test takes, where Go counts from a date |
//! | `audit_fairlaunch_test.go` `TestNobodyCanHoldMinersBackForLong` | `audit_fairlaunch::nobody_can_hold_miners_back_for_long` | all; `onNetwork` has nothing to choose (no network is read) |
//! | `audit_fairlaunch_test.go` `TestAnAnchorDatedAheadIdlesNobody` | `audit_fairlaunch::an_anchor_dated_ahead_idles_nobody` | all; `resolveGenesisAnchor` is `resolve_genesis_anchor`, with a folder of its own for `t.Chdir(t.TempDir())` |
//! | `audit_launch_test.go` `TestMinerDoesNotIdleForFutureDatedBlocks` | `audit_launch::miner_does_not_idle_for_future_dated_blocks` | all |
//! | `audit_round3_test.go` `TestANodeAtTheStartCountsAsAnAnswer` | `audit_round3::a_node_at_the_start_counts_as_an_answer` | in part: the last check, that `miningReadinessGateways` lists seeds alone, needs the node's knowledge of seeds and of nodes reached before (`reachableSeedSyncURLs`, `cachedPeerHTTPGateways`), which `miner.rs` does not hold. The gateways are handed to `probe_peer_heights` and what asking each gives stands in for `probeChain` |
//! | `audit_round5_test.go` `TestMinersClaimALateBlockHalvingAsEarlyAsAllowed` | `audit_round5::miners_claim_a_late_block_halving_as_early_as_allowed` | all; `storePlainBlocks` writes into the database in Go and into a `ChainHistory` of its own here |
//! | `fast_miner_test.go` `TestFastMinerCommandLine` | `fast_miner::fast_miner_command_line` | all, and the whole command line spelt out |
//! | `fast_miner_test.go` `TestFastMinerOutputIsUnderstood` | `fast_miner::fast_miner_output_is_understood` | all |
//! | `fast_miner_test.go` `TestOnlyTheCVNEditionIsAccepted` | `fast_miner::only_the_cvn_edition_is_accepted` | all; a folder of the test's own is handed over where Go changes folder |
//! | `fast_miner_test.go` `TestFastMinerStandIn` | `fast_miner::fast_miner_stand_in` | the part of the fast miner, played by the test program started a second time, as in Go |
//! | `fast_miner_test.go` `TestFastMinerIsRunAndItsSpeedIsShown` | `fast_miner::fast_miner_is_run_and_its_speed_is_shown` | all; the node's engine stands in for RandomX (the stand-in logs in and mines nothing) |
//! | `fast_miner_test.go` `TestFastMinerThatNeverConnectsIsStopped` | `fast_miner::fast_miner_that_never_connects_is_stopped` | all |
//! | `fast_miner_test.go` `TestBuiltInMinerTakesOverWhenTheFastMinerKeepsFailing` | `fast_miner::built_in_miner_takes_over_when_the_fast_miner_keeps_failing` | all, and what the owner is told |
//! | `round7_fixes_test.go` `TestRound7AFastMinerThatKeepsStoppingIsGivenUpOn` | `fast_miner::a_fast_miner_that_keeps_stopping_is_given_up_on` | all |
//! | `round7_fixes_test.go` `TestRound7TheTimeToConnectWaitsWhileTheNodeWaitsForTheClock` | `fast_miner::the_time_to_connect_waits_while_the_node_lets_no_miner_in` | in part: what the node says of itself is a stand-in that lets no miner in for five seconds, where Go dates a block ahead of the clock |
//! | `fast_miner_test.go` `TestChosenMiner`, `TestMiningAddressMustBeARealWallet`, `TestMiningCanBeSwitchedOff`, `TestTheFastMinerIsUsedWhenItsFolderIsThere`, `TestTheFastMinerIsFoundOneFolderFurtherDown`, `TestASettingsFileThatCannotBeReadIsSaidSo` | not here: `tests\start.rs` and `tests\start_by_hand.rs` | they test what the owner chose (`start\chosen.rs`) |
//! | `fees_test.go` `TestTheMinersOwnBlockClaimsEveryFee` | `fees::the_miners_own_block_claims_every_fee` | all |
//! | `fees_test.go` `TestTheMinersOwnBlockWithFeesAndAVaultPayoutIsTaken` | `fees::the_miners_own_block_with_fees_and_a_vault_payout_is_taken` | all |
//! | `fees_test.go` `TestADividedRewardPaysOutTheFeesToo` | `fees::a_divided_reward_pays_out_the_fees_too` | all |
//! | `fees_test.go` `TestAfterEmissionABlockPaysItsFeesAndNoMore` | `fees::after_emission_a_block_pays_its_fees_and_no_more` | all |
//! | `fees_test.go` the other seven tests | not here: `cvn-core\tests\go_rewards\fees.rs` | they test the rule about fees and never call the miner |
//! | `paid_share_test.go` `TestTheMinersOwnCrowdedBlockKeepsTheRuleAndIsTaken` and `TestTheMinersOwnFullBlockKeepsTheRuleByBytes` (the two that call `buildBlockContents`) | not here: `go_waiting\paid_share.rs` | already translated there, with the transfers `transfers_for_block_on` chooses and the block mined by the test chain, since `build_block_contents` was not in the program then. What they check of the choice of transfers is checked there |
//! | `chosen_dates_sim_test.go` `TestChoosingDatesDoesNotPayTheLargestMiner` | `chosen_dates_sim::choosing_dates_does_not_pay_the_largest_miner` | all of its checks; the random numbers are those of `random.rs` (see below) |
//! | `chosen_dates_sim_test.go` `TestChosenDatesTable`, `TestRound5DatePatterns` | left out | each skips itself unless `CVN_CHOSEN_DATES_TABLE` is set, and only prints tables |
//! | `pool_test.go` (`mineThroughPool`, which calls `minerBlockDate`) | left out | it is a helper of the pool's tests, which need the pool and its work server |
//! | `answer_key_miner_test.go` | not here: `tests\miner.rs` | it writes the answers that test holds `miner.rs` to; it is not a test of the miner |
//!
//! What could not be carried over:
//!
//! - The random numbers of `chosen_dates_sim_test.go`: Rust cannot repeat
//!   Go's `math/rand`; `random.rs` (of `go_difficulty`) is a generator of its
//!   own. The limits are the Go test's.
//! - `miningReadinessGateways` (see `audit_round3`).
//! - `Params.Economics = ...` after the chain is made (`fees_test.go`): the
//!   settings are given before the chain is made, which is the same while the
//!   first block does not depend on them (it does not).
//!
//! The tests that need a node use `node.rs` of `go_pass` for the node and the
//! miner's copy of its chain; `build_block_contents` is given what the
//! built-in miner gives it (`built_in_miner.rs`), where Go's
//! `buildBlockContents` reads the node's state itself.

#[path = "../../../cvn-core/tests/common/mod.rs"]
mod common;
#[path = "../go_pass/node.rs"]
mod node;
#[allow(dead_code)]
#[path = "../../../cvn-core/tests/go_difficulty/random.rs"]
mod random;
#[path = "../support/mod.rs"]
mod support;

mod audit_fairlaunch;
mod audit_launch;
mod audit_round3;
mod audit_round5;
mod chosen_dates_sim;
mod fast_miner;
mod fees;
mod miner_status;
mod mining_readiness;
