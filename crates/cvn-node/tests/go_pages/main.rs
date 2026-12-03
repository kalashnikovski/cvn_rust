//! The Go program's tests of what a node answers over HTTP, translated one
//! for one (see `crates\cvn-core\tests\TRANSLATING.md` for the rules).
//!
//! The piece is the Go file `http_api.go` (`syncAPI`, `statusAPI`,
//! `explorerPage`, `coinListAllowance`, `askedAsThisMachine`), `block_races.go`,
//! the running balances of `database_core.go` (`ApplyIncrementalDeltaCacheUpdate`,
//! `RebuildStateBalanceCacheInternal`, `SetAsideTotalUnits`) with
//! `recountBalancesIfStale` of `sync_pass.go`: in Rust `pages.rs`, `web.rs`,
//! `races.rs` and `balances.rs` of this crate, and `Keeper::balances`.
//!
//! The Go tests put requests to the pages with a recorder and no connection
//! (`httptest.NewRecorder`); so do these, with `request_from_bytes` and
//! `Pages::answer` and `Pages::status`. No test here goes down a real
//! connection: `tests\pages.rs` does that for every answer the Go program
//! gives. The tests of the wallets that serve a wallet from the node's pages
//! with `httptest.NewServer` are left out (see below).
//!
//! `node.rs` of `go_pass` stands in for the Go helpers of a node with a miner
//! beside it, and `helpers.rs` of `go_waiting` for the helpers of a node on the
//! small economy where a coin is swept after five blocks (`startSweepChain`,
//! `wantCoin`, `aSmallCoin`); `helpers.rs` here holds what only these tests
//! need. One thing differs from the Go helpers and is meant: where a Go test
//! mines with `mineNext` or `extendTestChain`, which store through
//! `SaveBlockToStorageInternal` and so keep the running balances, the block
//! is placed on the node with `Keeper::place_on_tip` (and not stored through
//! the file, as `Mined::extend_test_chain` does), so that the running balances
//! are the ones the node keeps. A Go test that calls `balanceOf` or
//! `RebuildStateBalanceCacheInternal` recounts with `Balances::recount`.
//!
//! The Go files with the tests, all in `E:\cvn_node\node` (23 tests ask the
//! piece directly, and 10 more serve the wallet from the node's pages):
//!
//! - `block_races_test.go`: `block_races.rs`. Its one test, in full.
//! - `explorer_page_test.go`: `explorer_page.rs`. The first two in full, with
//!   the folder of the program reached another way (a file put beside the test
//!   program); the third in part (the program's folder not known cannot be
//!   said).
//! - `peers_page_test.go`: `peers_page.rs`. In part: the nodes heard from
//!   cannot be given to the pages.
//! - `audit_policy_test.go`: `audit_policy.rs`.
//!   `TestBalanceRecountsAreSpacedOut` in full.
//! - `reviewer_notes_test.go`: `reviewer_notes.rs`.
//!   `TestTheCoinListHasAnAllowance` in part: the places for lists in progress
//!   cannot be taken.
//! - `round12_fixes_test.go`: `round12_fixes.rs`.
//!   `TestTheStatusPageTellsTheMiningAddressToThisMachineOnly` in full.
//! - `round13_fixes_test.go`: `round13_fixes.rs`.
//!   `TestAnAddressThatIsShutOutEarnsNothingAndIsAskedNothing` in part: the
//!   page that takes transfers only; the tables of nodes are gossip.
//! - `round6_fixes_test.go`: `round6_fixes.rs`.
//!   `TestARewardIsNotCountedTwiceAfterAFreshCount` in full.
//! - `round7_fixes_test.go`: `round7_fixes.rs`. The three tests that ask the
//!   node's own answers, in full (the stand-in plays back the height and the
//!   work the pages gave, not their bytes).
//! - `place_on_tip_test.go`: `place_on_tip.rs`.
//!   `TestOnlyOneOfManyBlocksOfferedAtOnceIsPlaced` in full.
//! - `sweep_test.go`: `sweep.rs`. `TestUnmovedCoinsAreSwept` and
//!   `TestSweepIsUndoneWithItsBlock` in full, on a node.
//! - `coins_conserved_test.go`: `coins_conserved.rs`.
//!   `TestCoinsAreNeverCreatedOrLost` in full, on a node, with the numbers of
//!   its own generator (as in `cvn-core`).
//! - `held_fifth_test.go`: `held_fifth.rs`. `TestTheFigureOfAllFifthsSetAside`
//!   and `TestRemovingABlockThatSpentTheCoinPutsItsFifthBack` in full.
//! - `small_coin_review_test.go`: `small_coin_review.rs`.
//!   `TestRemovingABlockThatSpentASmallCoinSetAsideWholePutsItBack` in part
//!   (the backup at its end is left out).
//! - `small_coin_outside_review_test.go`: `small_coin_outside_review.rs`.
//!   `TestAnOwnerSeesAndRenewsACoinSetAsideWholeThroughTheNode` in part (the
//!   wallet's own code is left out; the renewal is built and sent by hand).
//!
//! Left out, and what each needs that the Rust program does not have:
//!
//! - `TestRivalBlocksAtACoinsDate` (`held_fifth_test.go`) and
//!   `TestRivalBlocksAtTheSecondDateOfASmallCoin`
//!   (`small_coin_review_test.go`): they offer a rival block for a height the
//!   node already holds and read `SetAsideTotalUnits` after each. The only way
//!   in for such a block is `Keeper::store`, which is private to the crate
//!   (`place_on_tip` takes only a block standing on the newest). Both are in
//!   `cvn-core\tests\go_sweep` on the chain alone, with the chain's own count.
//! - `TestTheWindowWalletGivesOnlyWhenBothFieldsAreFilled`,
//!   `TestWhatIsTypedAsAGiftsAddressIsNeverShownBack` and
//!   `TestTheTextWalletAsksAboutAGiftOnlyAfterTheKey` (`giving_test.go`),
//!   `TestTheWalletRenewsFreeAndSaysWhatItTakesBack` and
//!   `TestTheWindowWalletRenewsAndCombinesFreeUnlessAFeeIsNamed`
//!   (`held_fifth_test.go`), and `TestARenewalThatDidNotGoThroughIsSentAgainWithAFee`,
//!   `TestARenewalIsSentEvenIfItsNoteCannotBeWritten`,
//!   `TestARenewalOfManyCoinsIsNotedAndSentAgainWhole`,
//!   `TestTheTextWalletSendsARenewalAgainOnlyOnAPlainYes` and
//!   `TestTheWindowWalletAsksBeforeSendingARenewalAgain`
//!   (`renew_record_test.go`): they serve a wallet's requests from the node's
//!   pages (`serveWalletFromThisChain`, `serveTheWallet`,
//!   `serveWalletRequests`: `httptest.NewServer(syncAPI())`), and what they ask
//!   is the wallets' own code (the window's and the text prompts, sending a
//!   transfer from a wallet over HTTP, the record of renewals). None of that
//!   is in the Rust program. They are the same tests the earlier folders
//!   (`go_waiting`) leave out for the wallet.
//!
//! Tests of these files that do not ask the piece (they are of the wallet's
//! words, of backups, of the sweep's own rules on a chain, of the gossip) are
//! not here and are named in the folders that have them.

#[path = "../../../cvn-core/tests/common/mod.rs"]
mod common;
#[path = "../go_pass/node.rs"]
mod node;
#[path = "../support/mod.rs"]
mod support;
#[path = "../go_waiting/helpers.rs"]
mod waiting_helpers;

mod audit_policy;
mod block_races;
mod coins_conserved;
mod explorer_page;
mod held_fifth;
mod helpers;
mod peers_page;
mod place_on_tip;
mod reviewer_notes;
mod round12_fixes;
mod round13_fixes;
mod round6_fixes;
mod round7_fixes;
mod small_coin_outside_review;
mod small_coin_review;
mod sweep;
