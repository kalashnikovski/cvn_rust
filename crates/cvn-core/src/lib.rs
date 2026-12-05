//! The rules of Covenant Standard (CVN).
//!
//! This crate decides what a valid block and a valid transfer are, and
//! nothing else: it opens no file and no connection. It is a second writing
//! of the rules in the Go program, and is held to that program's answers
//! case by case (see `PARITY.md` at the top of the repository).

pub mod address;
pub mod amount;
pub mod bitcoin;
pub mod bitcoin_chain;
pub mod block;
pub mod calendar;
pub mod chain;
pub mod choosing;
pub mod difficulty;
pub mod economics;
pub mod genesis;
pub mod giving;
pub mod go_json;
pub mod hash;
pub mod json;
pub mod network;
pub mod pow;
pub mod records;
pub mod recovery;
pub mod recovery_wordlist;
pub mod renewals;
pub mod signature;
pub mod transactions_root;
pub mod transfer;
pub mod wallet;
pub mod wire;
