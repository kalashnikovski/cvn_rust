//! How a node reaches the network.
//!
//! So far this holds three parts: asking the home router to let other nodes
//! in (`router`); a message on the wire (`wire`, with the room large
//! messages share in `room` and a network's own settings in `params`); and
//! what a node remembers of the addresses it deals with (`standing`, with
//! the places for nodes that connect in `places`, the nodes it knows of in
//! `known`, its own addresses in `own`, the reading and writing of
//! addresses in `hosts`, and moments on the clock in `moment`). What the
//! messages say, taking blocks in and comparing chains come here as they
//! are ported.

pub mod asks;
pub mod bitcoin_peers;
pub mod chain;
pub mod hosts;
pub mod in_hand;
pub mod known;
pub mod line;
pub mod listen;
pub mod mesh;
pub mod moment;
pub mod own;
pub mod params;
pub mod places;
pub mod private;
pub mod proxy;
pub mod relay;
pub mod room;
pub mod router;
pub mod standing;
pub mod sync;
pub mod talk;
pub mod uplink;
pub mod wallet_web;
mod web_proxy;
pub mod wire;
