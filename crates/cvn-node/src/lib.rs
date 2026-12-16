//! The node: the chain it keeps, and how it catches up with the network.
//!
//! The rules are in `cvn_core`, the chain file in `cvn_store`, and what
//! nodes say to each other in `cvn_net`. This crate is where they meet: a
//! chain in a file, held still while it is changed, and the pass that
//! compares it with another node's chain and follows the other if it
//! proves more work.
//!
//! None of it is a rule of the chain. No block is accepted here that the
//! rules would not accept, and none is refused that they would not refuse.

pub mod anchor_wait;
pub mod arrivals;
pub mod balances;
pub mod built_in_miner;
pub mod download;
pub mod genesis_watch;
pub mod joined;
pub mod keeper;
pub mod miner;
pub mod own_damage;
pub mod pages;
pub mod pass;
pub mod pool_node;
pub mod pool_page;
pub mod proofs;
pub mod races;
pub mod said;
pub mod start;
pub mod turns;
pub mod urls;
pub mod waiting;
pub mod web;
pub mod work_server;

pub use keeper::{Clock, Keeper, MachineClock, Others};
pub use said::Said;
