//! The Go program's tests of the difficulty rule, the launch rules, the key
//! height rule, block work and the race between blocks of one height,
//! translated.
//!
//! Each test names the Go test it was made from, and each module is named for
//! the Go test file it comes from.

#[path = "../common/mod.rs"]
mod common;

mod audit_launch;
mod audit_round2;
mod audit_round3;
mod audit_round5;
mod chain_work;
mod exponential_steps;
mod hopping_sim;
mod launch_rules;
mod mining_readiness;
mod pow;
mod random;
mod relief_not_inherited;
