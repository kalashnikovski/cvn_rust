//! Tests of what a node holds against and knows of the addresses it deals
//! with, translated one for one from the Go program's tests (see
//! `crates\cvn-core\tests\TRANSLATING.md` for the rules).
//!
//! The Go files, all in `E:\cvn_node\node`:
//!
//! - `peer_standing_test.go`: `peer_standing.rs`
//! - `own_address_test.go`: `own_address.rs`
//! - `round12_fixes_test.go` (the tests about how addresses are read and
//!   named): `round12_fixes.rs`
//! - `round13_fixes_test.go` (the tests about refusals, good records, places
//!   and the files they are kept in): `round13_fixes.rs`
//! - `audit_round2_test.go` (one test): `audit_round2.rs`
//! - `peer_rules_test.go` (one test, in part): `peer_rules.rs`
//!
//! The Go program keeps its tables in shared variables and reads the clock
//! itself. Here each test makes its own `Standing`, `Places` or `OwnHosts`
//! and picks the moment (`common::now`), moving it on itself where the Go
//! test waits. A test that needs a part of the Go program that is not ported
//! (serving a connection, the chain, placing a block, the list of nodes heard
//! from, private nodes, announcements) is left out, or carried over in part;
//! its doc comment says which checks are not made and why.

mod audit_round2;
mod common;
mod own_address;
mod peer_rules;
mod peer_standing;
mod round12_fixes;
mod round13_fixes;
