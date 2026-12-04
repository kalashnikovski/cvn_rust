//! The start of a node: what the owner chose, the order things are started
//! in, the work that goes on for as long as the node runs, and the miner's
//! window.
//!
//! The Go program's `Run` (`main.go`) is one long function over tables any
//! part of the program can reach. Here it is in parts:
//!
//! - `go_json`: the settings file read as Go's library reads it;
//! - `chosen`: the command line, the environment and the settings file;
//! - `places`: the network, with its ports and the names of its files;
//! - `join_check`: asking the other machines for their first block before
//!   a block is mined (`join_check.go`);
//! - `window`: the miner's window (`dashboard.go`);
//! - `voice`: where what the program says goes;
//! - `run`: the order, and the loops.

pub mod chosen;
pub mod go_json;
pub mod join_check;
pub mod places;
pub mod run;
pub mod voice;
pub mod window;
