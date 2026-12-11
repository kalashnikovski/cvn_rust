//! Go: audit_fairlaunch_test.go (TestThereIsNoNetworkCalledMainnet,
//! TestAScheduledNetworkNamesItsEarliestDate).

use cvn_core::network::{Anchor, Network};

use crate::common::network;

/// Finding: "--network mainnet" quietly chose the first test network. There
/// is no mainnet yet, and the program says so.
///
/// Go: TestThereIsNoNetworkCalledMainnet
#[test]
fn there_is_no_network_called_mainnet() {
    // Nor "testnet": someone who reads "CVN Testnet" and types that must not
    // find themselves on the first test network without a word.
    for name in ["mainnet", "testnet"] {
        if let Ok(chosen) = Network::named_as_go(name) {
            panic!("{name:?} was accepted and chose {}", chosen.name);
        }
    }
}

/// Third review: a Bitcoin header cannot be tied to its height, so the
/// earliest date its block may carry is what keeps an older block from being
/// passed off as the anchor. A release that names a height must name that
/// date too.
///
/// Go: TestAScheduledNetworkNamesItsEarliestDate
#[test]
fn a_scheduled_network_names_its_earliest_date() {
    // check reports what is wrong with the way a network names its start.
    let check = |network: &Network, report: &mut dyn FnMut(String)| {
        if network.anchor.bitcoin_height > 0 && network.anchor.not_before <= 0 {
            report(format!(
                "{} names Bitcoin block {} as its start and no earliest date (Anchor.NotBefore)",
                network.name, network.anchor.bitcoin_height
            ));
        }
        if network.anchor.bitcoin_height > 0 && network.anchor.unscheduled {
            report(format!(
                "{} names a Bitcoin height and is still marked unscheduled",
                network.name
            ));
        }
    };
    for name in ["cvn_testnet", "devnet"] {
        check(&network(name), &mut |fault| panic!("{fault}"));
    }

    // No network names a Bitcoin height yet, so as things stand the check
    // above has nothing to refuse and would pass whatever it looked for. So
    // it is tried here on the launch network's own settings with a start
    // written in, rightly and wrongly. The day a height is written in, a
    // check that has been seen to refuse is what looks at it.
    const HEIGHT: i64 = 990_000;
    const ANNOUNCED: i64 = 1_800_000_000;
    let anchor = |bitcoin_height: i64, not_before: i64, unscheduled: bool| Anchor {
        bitcoin_height,
        not_before,
        unscheduled,
        ..Anchor::default()
    };
    for (what, anchor, faults) in [
        ("no height yet", anchor(0, 0, true), 0),
        (
            "a height and the date it was announced",
            anchor(HEIGHT, ANNOUNCED, false),
            0,
        ),
        ("a height and no earliest date", anchor(HEIGHT, 0, false), 1),
        (
            "a height and an earliest date below nought",
            anchor(HEIGHT, -1, false),
            1,
        ),
        (
            "a height, its date, and the mark of a network not yet scheduled",
            anchor(HEIGHT, ANNOUNCED, true),
            1,
        ),
        (
            "a height, no date, and the mark of a network not yet scheduled",
            anchor(HEIGHT, 0, true),
            2,
        ),
    ] {
        let mut launch = network("cvn_testnet");
        launch.anchor = anchor;
        let mut found = 0;
        check(&launch, &mut |_| found += 1);
        assert!(
            found == faults,
            "a launch network with {what}: the check finds {found} faults, want {faults}"
        );
    }
}
