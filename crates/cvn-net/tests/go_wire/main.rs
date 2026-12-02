//! Tests of a message on the wire, translated one for one from the Go
//! program's tests (see `crates\cvn-core\tests\TRANSLATING.md` for the rules).
//!
//! The Go files, all in `E:\cvn_node\node`:
//!
//! - `frame_room_test.go`: `frame_room.rs`
//! - `room_share_test.go`: `room_share.rs`
//! - `fuzz_frame_test.go`: `fuzz_frame.rs`
//! - `decode_limits_test.go` (one test): `decode_limits.rs`
//! - `round13_fixes_test.go` (the table of message allowances only):
//!   `limiters.rs`
//!
//! Go's `net.Pipe()` is a pair of real `TcpStream`s on `127.0.0.1` here (see
//! `common::pipe`). A test that needs a part of the Go program that is not
//! ported yet (`serveInboundConnection`, `roomShareFor`, `isSeedHost`,
//! `limitKey` as a global, the list of seeds, the helpers of `peer_standing.go`)
//! is left out, or carried over in part with a stand-in that its doc comment
//! names.

mod common;
mod decode_limits;
mod frame_room;
mod fuzz_frame;
mod limiters;
mod room_share;
