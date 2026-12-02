//! How a node reaches the network.
//!
//! So far this holds one part, the one that stands by itself: asking the
//! home router to let other nodes in (`router`). The messages between nodes,
//! taking blocks in and comparing chains come here as they are ported.

pub mod router;
