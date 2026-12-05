//! The Go program's tests of the wallet's files and of what it reads from a
//! node, translated (see `E:\cvn_rust\crates\cvn-core\tests\TRANSLATING.md`
//! for the rules). The tests of giving, combining and renewing that need no
//! file and no node are in `cvn-core\tests\go_wallet`.
//!
//! The Go files they come from, all in `E:\cvn_node\node`:
//! `renew_record_test.go` (`renew_record.rs`) and `node_answers_test.go`
//! (`node_answers.rs`).
//!
//! Translated in `cvn-node\tests\go_waiting\wallet_renewals.rs`, because they
//! need a chain, its waiting transfers and a node's pages, which only
//! `cvn-node` gives (`cvn-node` depends on this crate), and so are not here:
//! `TestARenewalThatDidNotGoThroughIsSentAgainWithAFee`,
//! `TestARenewalIsSentEvenIfItsNoteCannotBeWritten`,
//! `TestARenewalOfManyCoinsIsNotedAndSentAgainWhole` and
//! `TestTheTextWalletSendsARenewalAgainOnlyOnAPlainYes`, all in full. The last
//! calls `textWalletRenewAgain(ask, ...)` by itself in Go; in Rust the second
//! try is a private step of `TextWallet::run`, so the same answers are played
//! through the whole menu there. (The same answers are also played in the
//! `renew: sent before ...` scripts of `menu_answers.rs`, held against what the
//! Go program printed and asked.)
//!
//! Left out, each with what it needs that this crate does not give:
//!
//! `renew_record_test.go`
//!
//! - `TestTheWindowWalletAsksBeforeSendingARenewalAgain`: the window wallet
//!   (`App`, `RenewCoinsSubmit`), which the Rust program does not have.
//!
//! `node_answers_test.go`
//!
//! - `TestAnAnswerIsDecodedUpToItsLimitAndNoFurther`: calls
//!   `decodeAnswerWithin(reader, limit, &value)` on any reader with any
//!   limit, and counts the bytes read of a reader that never ends. In Rust
//!   the reading is `within` in `nodes.rs`, which is private and takes an
//!   answer already read; how much is read of a connection is in
//!   `cvn_net::wallet_web`, which no test of its own held until
//!   `the_real_way_to_a_node_reads_no_more_than_it_is_asked_for` in
//!   `by_hand.rs`, which reads from a real socket on this machine.
//!
//! `secret_input_test.go`
//!
//! - `TestASecretLineIsReadWithoutATerminal`: calls `readSecretLine(reader,
//!   "")` by itself. In Rust it is `Terminal::ask_unseen` in `text.rs`, a
//!   private part of the menu. What is typed unseen is read, with its blank
//!   space taken off, in every script of `menu_answers.rs` that asks for a
//!   key.
//!
//! `giving_test.go` (the part that is for the text wallet; the rest of the
//! Go file is in `cvn-core\tests\go_wallet`, with what that leaves out)
//!
//! - `TestTheTextWalletAsksAboutAGiftOnlyAfterTheKey` is translated in
//!   `cvn-node\tests\go_waiting\wallet_gifts.rs`, in full, for the same reason
//!   as the tests of renewals above: it needs a chain and its waiting
//!   transfers. Go calls `textWalletSend(ask, keyReader)` by itself, with the
//!   key read from a second reader whose reading is noticed; in Rust the
//!   sending is a private step of `TextWallet::run`, so the answers are played
//!   through the whole menu and the order of the questions is read from them.
//!   The order of the questions (recipient, amount, fee, key, then the gift) is
//!   also held in `menu_answers.rs` by the `send: ...` scripts.
//! - `TestWhatIsTypedAsAGiftsAddressIsNeverShownBack`: left out. It asks the
//!   window wallet (`App`, `SendWithGiftSubmit`, `GiftPreview`) first, which
//!   the Rust program does not have, and the text wallet after.
//!
//! `combine_test.go`, `renew_test.go`: nothing is left to translate here;
//! see `cvn-core\tests\go_wallet\main.rs`.

mod node_answers;
mod renew_record;

use cvn_core::address::address_with_body;
use cvn_core::amount::parse_cvn;
use cvn_core::hash::{hex_lower, sha256};

/// Turns a figure written in CVN, such as "120.25", into units (Go: `cvn`).
pub fn cvn(text: &str) -> i64 {
    parse_cvn(text).unwrap_or_else(|error| panic!("{text:?} is not an amount of CVN: {error}"))
}

/// A well-formed address for a made-up owner, the same one every time for
/// the same name (Go: `testAddress`; the same as `common::test_address` in
/// `cvn-core\tests`).
pub fn test_address(name: &str) -> String {
    address_with_body(&hex_lower(
        &sha256(format!("test owner {name}").as_bytes())[..20],
    ))
}
