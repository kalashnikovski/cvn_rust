//! The wallet of Covenant Standard (CVN).
//!
//! A wallet never opens the chain file, so it can run in one terminal while
//! the miner runs in another. Everything it shows comes from a node over
//! HTTP: the node on this machine first, then the public seeds.
//!
//! - [`nodes`] asks a node for a balance, an address's coins and the newest
//!   block, and hands a signed transfer in.
//! - [`record`] keeps the wallet's notes of renewals it sent, in a file.
//! - [`keys`] keeps a key on this computer, locked with a password, and
//!   makes a new key.
//! - [`actions`] sends, gives, combines and renews.
//! - [`text`] is the menu of the text wallet (`--wallet`).
//!
//! Which coins are chosen, how a gift is read and how a transfer is put
//! together and signed are in `cvn-core` (`choosing`, `giving`, `renewals`,
//! `wallet`), where they are written once. This is a second writing of the
//! Go program's `wallet.go`, `combine.go`, `renew.go`, `renew_record.go`
//! and the wallet's part of `tx_rules.go`, `giving.go` and `app.go`, and is
//! held to that program's answers (see `PARITY.md` at the top of the
//! repository).

pub mod actions;
pub mod keys;
pub mod nodes;
pub mod record;
pub mod text;
pub mod window;
