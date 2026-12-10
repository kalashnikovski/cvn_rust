//! The Go program's tests of a node whose own file is damaged, translated.
//!
//! The Go files they come from: missing_records_test.go,
//! damaged_file_test.go, own_damage_test.go, backup_test.go,
//! backup_replay_test.go and (one test) round13_fixes_test.go. Each test names the Go test
//! it was made from. `TRANSLATING.md`, beside the tests of `cvn-core`, says
//! how Go test code is carried over; `node.rs` here says what stands in for
//! the Go helpers that reach into the file.

#[path = "../../../cvn-core/tests/common/mod.rs"]
mod common;

mod backups;
mod beyond_go;
mod damaged_file;
mod file_check;
mod full_check;
mod missing_records;
mod node;
mod own_damage;
mod sweeps_in_a_backup;
mod unnoticed_changes;
