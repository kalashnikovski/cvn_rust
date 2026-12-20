//! The files a Windows package starts the programs with, held to the
//! program: since release candidate 25 a package is for the CVN Testnet,
//! and holds no file of the development network.

use std::path::PathBuf;

use cvn_net::params::{NetParams, PUBLIC_SEED_HOSTS};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(name: &str) -> String {
    std::fs::read_to_string(root().join(name)).unwrap_or_else(|why| panic!("{name}: {why}"))
}

// `Check.bat` asks the seeds whether they answer. It cannot ask the program
// which they are, so it holds their addresses itself, and they must be the
// program's.
#[test]
fn check_bat_asks_the_seeds_of_the_cvn_testnet_on_its_port() {
    let check = read("Check.bat");
    let seeds: Vec<&str> = check
        .lines()
        .filter_map(|line| line.trim().strip_prefix("set \"SEEDS="))
        .collect();
    assert_eq!(
        seeds,
        [format!("{}\"", PUBLIC_SEED_HOSTS.join(","))],
        "the seeds Check.bat holds"
    );
    let testnet = NetParams::cvn_testnet();
    assert_eq!(testnet.gossip_port, 18080);
    assert!(
        check.contains("$c.ConnectAsync($h, 18080)"),
        "the port asked"
    );
    assert!(check.contains(":18080 .*LISTENING"), "the port looked at");
    // Nothing of the development network: not its port, not its launcher.
    for gone in ["28080", "Devnet", "devnet", "development network"] {
        assert!(!check.contains(gone), "Check.bat still says {gone:?}");
    }
    assert!(check.contains("Start the miner with LaunchMiner.bat."));
}

#[test]
fn no_launcher_is_for_the_development_network() {
    for gone in ["LaunchMinerDevnet.bat", "LaunchWalletDevnet.bat"] {
        assert!(!root().join(gone).exists(), "{gone} is still here");
    }
    for name in [
        "LaunchMiner.bat",
        "LaunchMinerPublic.bat",
        "LaunchMinerPool.bat",
        "LaunchWallet.bat",
    ] {
        let launcher = read(name);
        for gone in ["Devnet", "devnet", "development network", "2808"] {
            assert!(!launcher.contains(gone), "{name} still says {gone:?}");
        }
    }
}

// Two Windows packages are published: one with the fast miner in it, and
// one without, for a machine whose antivirus program is not to be told to
// leave a folder alone.
#[test]
fn the_release_packs_windows_with_and_without_the_fast_miner() {
    let workflow = read(".github/workflows/release.yml");
    for name in ["cvn_rust_windows.zip", "cvn_rust_windows_no_fast_miner.zip"] {
        // Packed, summed, published and signed.
        assert!(
            workflow.matches(name).count() >= 4,
            "{name} in the release workflow"
        );
    }
    assert!(!workflow.contains("Devnet.bat"));
}
