//! The signing program: builds and signs transfers without a connection.
//! See `Cargo.toml` for what it is for.

use std::io::Write;

/// What the program takes from the machine it runs on.
pub struct Outside<'a> {
    /// The time, in seconds since 1970, a transfer built now is dated.
    pub now: &'a dyn Fn() -> i64,
    /// Thirty-two bytes nobody could guess, or nothing if the machine
    /// gives none.
    pub random_bytes: cvn_wallet::keys::RandomBytes<'a>,
}

/// Does what the words after the program's name ask, and gives the answer
/// the program ends with: 0 done, 1 "no" (an address or a transfer that
/// is not sound), 2 not done.
pub fn run(
    _arguments: &[String],
    _outside: &Outside,
    _out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let _ = writeln!(err, "Not done: this program is not written yet.");
    2
}
