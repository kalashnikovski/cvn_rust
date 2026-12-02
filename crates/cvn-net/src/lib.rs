//! How a node reaches the network.
//!
//! So far this holds two parts: asking the home router to let other nodes in
//! (`router`), and a message on the wire (`wire`, with the room large
//! messages share in `room` and a network's own settings in `params`).
//! What the messages say, taking blocks in and comparing chains come here
//! as they are ported.

pub mod params;
pub mod room;
pub mod router;
pub mod wire;
