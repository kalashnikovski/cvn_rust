//! Helpers the translated tests share.
//!
//! The Go tests keep what a node holds against addresses in shared variables,
//! clear them with `standingOf` and read the clock. Here each test makes its
//! own `Standing` (so nothing needs clearing) and picks its own moments.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use cvn_core::address::address_with_body;
use cvn_core::amount::parse_cvn;
use cvn_core::hash::{hex_lower, sha256};
use cvn_core::signature::public_key_of;
use cvn_net::moment::Moment;
use cvn_net::params::NetParams;
use cvn_net::standing::{Standing, never_refused_keys};

/// The whole second the tests take as "now", in seconds since 1970.
pub const BASE: i64 = 1_796_000_000;

/// The moment the tests take as "now". Go: `time.Now()`.
pub fn now() -> Moment {
    Moment::from_unix(BASE)
}

/// A node that has nothing against or for anyone, whose seeds are the given
/// ones and that was named no other node by its owner. Go: `Params.SeedHosts`
/// set by the test, and `standingOf`.
pub fn standing_with_seeds(seeds: &[&str]) -> Standing {
    let seeds: Vec<String> = seeds.iter().map(|seed| seed.to_string()).collect();
    let never_refused = never_refused_keys(&seeds, &[]);
    Standing::new(move |key| never_refused.contains(key))
}

/// A node on the development network (which has no seeds of its own) that
/// has nothing against or for anyone.
pub fn a_standing() -> Standing {
    let seeds = NetParams::devnet().seed_hosts;
    let never_refused = never_refused_keys(&seeds, &[]);
    Standing::new(move |key| never_refused.contains(key))
}

/// A folder of a test's own, with the files it writes, removed afterwards.
/// Go: `t.TempDir()`.
pub struct Scratch(PathBuf);

impl Scratch {
    pub fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!(
            "cvn_go_standing_{name}_{}_{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("a folder for the test");
        Scratch(folder)
    }

    pub fn path(&self, file: &str) -> String {
        self.0.join(file).to_string_lossy().into_owned()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Turns a figure written in CVN, such as "0.5", into units. Go: `cvn`.
pub fn cvn(text: &str) -> i64 {
    parse_cvn(text).unwrap_or_else(|error| panic!("{text:?} is not an amount of CVN: {error}"))
}

/// A well-formed address for a made-up owner, the same one every time for
/// the same name. Go: `testAddress`.
pub fn test_address(name: &str) -> String {
    address_with_body(&hex_lower(
        &sha256(format!("test owner {name}").as_bytes())[..20],
    ))
}

/// A key pair.
pub struct TestKey {
    pub private_key: String,
    pub public_key: String,
}

/// A fresh key pair. Go: `GenerateKeyPair`. The keys are made from a count,
/// not at random, so that a test that fails fails the same way again.
pub fn generate_key_pair() -> TestKey {
    static MADE: AtomicU64 = AtomicU64::new(0);
    loop {
        let count = MADE.fetch_add(1, Ordering::Relaxed);
        let private_key = hex_lower(&sha256(
            format!("CVN standing test key number {count}").as_bytes(),
        ));
        if let Ok(public_key) = public_key_of(&private_key) {
            return TestKey {
                private_key,
                public_key,
            };
        }
    }
}
