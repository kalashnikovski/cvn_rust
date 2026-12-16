//! `SEED_HOSTS.md` tells the public which machines are the network's seeds,
//! where each is and who runs it. Every miner's node connects to them, so
//! the page must name exactly the seeds the program has.
//!
//! Translated from `node/seed_hosts_page_test.go` of the Go program, which
//! holds the same page to the Go program's list. The page read here
//! is this repository's own (until 16 December 2026, a copy of the Go
//! repository's in `vectors/pages/`).

use std::collections::HashSet;
use std::path::PathBuf;

use cvn_net::params::{NetParams, PUBLIC_SEED_HOSTS};

/// Go: `TestTheSeedHostsPageListsExactlyTheSeedsInTheProgram`.
#[test]
fn the_seed_hosts_page_lists_exactly_the_seeds_in_the_program() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../SEED_HOSTS.md");
    let page = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
        .replace('\r', "");
    let in_program: HashSet<&str> = PUBLIC_SEED_HOSTS.into_iter().collect();

    // The rows of the table "The seeds today": | Place | `address` | Run by |
    let mut on_page: HashSet<String> = HashSet::new();
    for line in page.split('\n') {
        let cells: Vec<&str> = line.split('|').collect();
        if cells.len() != 5 {
            continue;
        }
        let address = cells[2].trim();
        if !address.starts_with('`') || !address.ends_with('`') {
            continue;
        }
        let address = address.trim_matches('`');
        assert!(
            !cells[1].trim().is_empty() && !cells[3].trim().is_empty(),
            "SEED_HOSTS.md: the seed {address} must have a place and the name of who runs it"
        );
        assert!(
            on_page.insert(address.to_string()),
            "SEED_HOSTS.md lists the seed {address} twice"
        );
        assert!(
            in_program.contains(address),
            "SEED_HOSTS.md lists {address}, which is not a seed in the program"
        );
    }
    for host in PUBLIC_SEED_HOSTS {
        assert!(
            on_page.contains(host),
            "the program's seed {host} is not in the table of SEED_HOSTS.md"
        );
    }
    assert!(!PUBLIC_SEED_HOSTS.is_empty(), "the program has no seeds");

    // Which network has them: in the Go program the CVN Testnet's seeds are
    // the public list, and the development network has none of its own.
    assert_eq!(
        NetParams::cvn_testnet().seed_hosts,
        PUBLIC_SEED_HOSTS.map(str::to_string).to_vec()
    );
    assert!(NetParams::devnet().seed_hosts.is_empty());
}
