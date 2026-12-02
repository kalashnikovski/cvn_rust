//! The Go program's tests of the block and transfer format, of addresses, of
//! the limits on what is read, of the mining blob, and of Bitcoin anchors,
//! translated. Each module is one Go test file and each test names the Go
//! test it was made from.

#[path = "../common/mod.rs"]
mod common;

mod address;
mod anchor_wait;
mod audit_transfer;
mod bitcoin_headers;
mod block_format;
mod decode_limits;
mod genesis;
mod log_noise;
mod round7_fixes;
mod stratum;
