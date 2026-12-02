//! The Go program's tests of rewards, fees and the vault, translated.
//!
//! The Go files they come from: fees_test.go, vault_test.go,
//! chain_params_test.go, audit_fairlaunch_test.go and reward_outputs_test.go.
//! Each test names the Go test it was made from.

#[path = "../common/mod.rs"]
mod common;

mod audit_fairlaunch;
mod chain_params;
mod fees;
mod reward_outputs;
mod vault;
