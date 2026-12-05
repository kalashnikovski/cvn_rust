//! The Go program's tests of giving, combining and renewing, translated (see
//! `TRANSLATING.md` for the rules). They are the tests that need neither a
//! node over HTTP, nor a terminal, nor a file.
//!
//! The Go files they come from, all in `E:\cvn_node\node`: `giving_test.go`
//! (`giving.rs`), `combine_test.go` (`combine.rs`) and `renew_test.go`
//! (`renew.rs`). `helpers.rs` holds what these tests share, named after the
//! Go helpers it stands for.
//!
//! Translated elsewhere, because they need a node, and so are not here:
//!
//! - `TestCombineOnAChain` (`combine_test.go`): `cvn-node\tests\go_waiting\combine.rs`,
//!   in full.
//! - `TestAGiftIsOneMoreOutputOfAnOrdinaryTransfer`,
//!   `TestAGiftSpendsTheSameCoinsAsTheSameSumWithoutOne` and
//!   `TestTheTextWalletAsksAboutAGiftOnlyAfterTheKey` (`giving_test.go`):
//!   `cvn-node\tests\go_waiting\wallet_gifts.rs`, in full. They hand a
//!   transfer to a node's waiting transfers (`Keeper::admit_transfer`), and the
//!   last asks a node from the text wallet.
//! - `renew_record_test.go`'s `TestARenewalThatDidNotGoThroughIsSentAgainWithAFee`,
//!   `TestARenewalIsSentEvenIfItsNoteCannotBeWritten`,
//!   `TestARenewalOfManyCoinsIsNotedAndSentAgainWhole` and
//!   `TestTheTextWalletSendsARenewalAgainOnlyOnAPlainYes`:
//!   `cvn-node\tests\go_waiting\wallet_renewals.rs`, in full.
//!
//! Left out, each with what it needs that this crate cannot give:
//!
//! - `TestTheWindowWalletGivesOnlyWhenBothFieldsAreFilled`,
//!   `TestWhatIsTypedAsAGiftsAddressIsNeverShownBack` and
//!   `TestTheWindowWalletShowsTheGiftInFiguresBeforeSending`
//!   (`giving_test.go`): the window wallet (`App`, `SendWithGiftSubmit`,
//!   `GiftPreview`), which the Rust program does not have. The second asks the
//!   window wallet first and the text wallet after, and is left out whole.
//! - Nothing of `renew_record_test.go` here: the record file of renewals is in
//!   `cvn-wallet\tests\go_wallet`; `TestTheWindowWalletAsksBeforeSendingARenewalAgain`
//!   is the window wallet's and is left out.

#[path = "../common/mod.rs"]
mod common;

mod combine;
mod giving;
mod helpers;
mod renew;
