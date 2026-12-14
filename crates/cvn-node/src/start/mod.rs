//! The start of a node: what the owner chose, the order things are started
//! in, the work that goes on for as long as the node runs, and the miner's
//! window.
//!
//! The Go program's `Run` (`main.go`) is one long function over tables any
//! part of the program can reach. Here it is in parts:
//!
//! - `go_json`: the settings file read as Go's library reads it;
//! - `backups`: the commands that check and put back a backup of the chain,
//!   and the schedule that makes one (`backup.go`);
//! - `chosen`: the command line, the environment and the settings file;
//! - `places`: the network, with its ports and the names of its files;
//! - `join_check`: asking the other machines for their first block before
//!   a block is mined (`join_check.go`);
//! - `window`: the miner's window (`dashboard.go`);
//! - `fast_miner`: the CVN edition of XMRig, started and read by this
//!   program (`fast_miner.go`);
//! - `voice`: where what the program says goes;
//! - `run`: the order, and the loops.

pub mod backups;
pub mod chosen;
pub mod ending;
pub mod fast_miner;
pub mod join_check;
pub mod newer_release;
/// Go's JSON library reading into a map. It is in `cvn-core`, where the
/// wallet reads a node's answers with it too.
pub use cvn_core::go_json;
pub mod places;
pub mod pool;
pub mod pool_mine;
pub mod pool_pay;
pub mod run;
pub mod speed_test;
pub mod typing;
pub mod voice;
pub mod wallet;
pub mod window;
