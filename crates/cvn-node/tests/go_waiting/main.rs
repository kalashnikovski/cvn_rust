//! The Go program's tests of the transfers a node keeps waiting for a block
//! (the Go program's mempool), translated one for one (see
//! `crates\cvn-core\tests\TRANSLATING.md` for the rules).
//!
//! The piece is the part of the Go file `tx_rules.go` headed "Mempool", which
//! is the Rust file `waiting.rs` of this crate and, joined to a node's chain,
//! `Keeper::admit_transfer`, `Keeper::transfers_for_block`,
//! `Keeper::transfers_for_block_on`, `Keeper::roll_back_to` and
//! `Keeper::place_on_tip`. `node.rs` of `go_pass` stands in for the Go helpers
//! of a node with a miner beside it; `helpers.rs` here holds what only these
//! tests need. The Go files with the tests, all in `E:\cvn_node\node`:
//!
//! - `block_filling_test.go`: `block_filling.rs`. All 3 in full.
//! - `audit_policy_test.go`: `audit_policy.rs`. `TestAFeeGetsIntoAFullMempool`
//!   in full, with one step reached another way (see its comment).
//! - `audit_round3_test.go`: `audit_round3.rs`. 5 in full. The two tests of a
//!   full pool write entries into the table and call `makeRoomInMempool`;
//!   they are done with real transfers (see the top of that file).
//! - `paid_share_test.go`: `paid_share.rs`. 6 in full. The miner's block is
//!   the transfers `Keeper::transfers_for_block_on` chooses and a block mined
//!   with them. `TestARivalBlockThatBreaksTheRuleChangesNothing` is already in
//!   `cvn-core\tests\go_sweep\paid_share.rs`, as are the tests of the rule
//!   itself; the fuzz test is not translated.
//! - `block_format_test.go`: `block_format.rs`. `TestBlockSizeLimit`, in
//!   full, with a node for each size limit.
//! - `address_test.go`: `address.rs`. `TestCoinsCanOnlyBeMadeOutToAnAddress`.
//! - `combine_test.go`: `combine.rs`. `TestCombineOnAChain`, in part:
//!   `planCombine` is not in the Rust program.
//! - `held_fifth_test.go`: `held_fifth.rs`. `TestATransferSignedBeforeADate`
//!   and `TestARenewalThatWaitedPastTheSecondDateIsDropped` in full, and the
//!   part about waiting of `TestRemovingABlockThatSpentTheCoinPutsItsFifthBack`.
//! - `small_coin_review_test.go`: `small_coin_review.rs`.
//!   `TestAWaitingTransferForASmallCoinTheSweepTakesIsDropped` in full and
//!   `TestRemovingABlockThatSpentASmallCoinSetAsideWholePutsItBack` in part
//!   (the backup at its end is left out).
//!
//! Left out, and what each needs that the Rust program does not have:
//!
//! - `TestTheMinersOwnBlockClaimsEveryFee`,
//!   `TestTheMinersOwnBlockWithFeesAndAVaultPayoutIsTaken`,
//!   `TestADividedRewardPaysOutTheFeesToo` and
//!   `TestAfterEmissionABlockPaysItsFeesAndNoMore` (`fees_test.go`): what they
//!   test is the reward the miner writes into its own block
//!   (`buildBlockContents`, `buildBlockContentsDivided`), which is the miner
//!   and is not in the Rust program. The transfers it carries are the ones
//!   `transfers_for_block` chooses, which `paid_share.rs` and others ask.
//! - `TestAGiftIsOneMoreOutputOfAnOrdinaryTransfer` (`giving_test.go`):
//!   `BuildSignedTransferWithGift`, the wallet's gift, is not in
//!   `cvn_core::wallet`. `TestTheTextWalletAsksAboutAGiftOnlyAfterTheKey`,
//!   `TestTheWindowWalletGivesOnlyWhenBothFieldsAreFilled` and
//!   `TestWhatIsTypedAsAGiftsAddressIsNeverShownBack` need the wallets and
//!   sending a transfer to a node.
//! - `TestTheWalletRenewsFreeAndSaysWhatItTakesBack` and
//!   `TestTheWindowWalletRenewsAndCombinesFreeUnlessAFeeIsNamed`
//!   (`held_fifth_test.go`), `TestARenewalOfManyCoinsIsNotedAndSentAgainWhole`,
//!   `TestARenewalThatDidNotGoThroughIsSentAgainWithAFee`,
//!   `TestARenewalIsSentEvenIfItsNoteCannotBeWritten`,
//!   `TestTheRecordOfRenewalsKeepsOnlyTheNewestNotes`,
//!   `TestTheTextWalletSendsARenewalAgainOnlyOnAPlainYes` and
//!   `TestTheWindowWalletAsksBeforeSendingARenewalAgain`
//!   (`renew_record_test.go`): the wallet, its notes and its window, and
//!   sending a transfer to a node over HTTP.
//! - `TestAnOwnerSeesAndRenewsACoinSetAsideWholeThroughTheNode`
//!   (`small_coin_outside_review_test.go`): the node's web pages (`syncAPI()`)
//!   and the wallet.
//! - `TestATransferSentByHandFromThePoolsAddress` (`pool_backup_test.go`) and
//!   `TestPoolPaysWhatIsOwed`, `TestPoolPaymentNeverSignedIsUndone`,
//!   `TestPoolPayCommandSignsAndSends` (`pool_pay_test.go`): the pool.
//! - `FuzzABlockFilledFromAnyMempoolKeepsTheRule` (`paid_share_test.go`): a
//!   fuzz test, not run by `go test`.

#[path = "../../../cvn-core/tests/common/mod.rs"]
mod common;
#[path = "../go_pass/node.rs"]
mod node;
#[path = "../support/mod.rs"]
mod support;

mod address;
mod audit_policy;
mod audit_round3;
mod block_filling;
mod block_format;
mod combine;
mod held_fifth;
mod helpers;
mod paid_share;
mod small_coin_review;
