//! The Go program's tests of the sweep and of the paying share of a block,
//! translated.
//!
//! The Go files they come from: sweep_test.go, held_fifth_test.go,
//! small_coin_review_test.go, small_coin_outside_review_test.go,
//! small_coin_sweep_test.go and paid_share_test.go.
//! The helpers those files use come with them, in the module of the Go file
//! that holds them (coins_conserved_test.go and reward_outputs_test.go
//! included). Each test names the Go test it was made from.

#[path = "../common/mod.rs"]
mod common;

mod coins_conserved;
mod held_fifth;
mod paid_share;
mod reward_outputs;
mod small_coin_outside_review;
mod small_coin_review;
mod small_coin_sweep;
mod sweep;
