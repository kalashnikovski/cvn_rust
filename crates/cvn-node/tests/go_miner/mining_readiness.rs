//! Go: mining_readiness_test.go (TestMiningHoldDecision).

use cvn_node::miner::{
    MINING_HOLD_BEHIND_LIMIT, MINING_HOLD_UNREACHABLE_LIMIT, MINING_STALE_TIP_SECONDS,
    decide_mining_hold,
};

/// One case of the table: the arguments of `decideMiningHold` and what it
/// should say.
struct Case {
    name: &'static str,
    tip_height: i64,
    tip_age: i64,
    peer_height: i64,
    peer_answered: bool,
    held_seconds: i64,
    want_hold: bool,
    want_resync: bool,
}

/// Go: TestMiningHoldDecision
#[test]
fn mining_hold_decision() {
    let stale = MINING_STALE_TIP_SECONDS;
    let cases = [
        Case {
            name: "fresh tip: mine, whatever peers say",
            tip_height: 6000,
            tip_age: 30,
            peer_height: 6100,
            peer_answered: true,
            held_seconds: 0,
            want_hold: false,
            want_resync: false,
        },
        Case {
            name: "hours-old tip and the network is far ahead: wait and catch up",
            tip_height: 5134,
            tip_age: 40000,
            peer_height: 6137,
            peer_answered: true,
            held_seconds: 0,
            want_hold: true,
            want_resync: true,
        },
        Case {
            name: "stale tip and a peer is one block ahead: wait and catch up",
            tip_height: 6000,
            tip_age: stale + 40,
            peer_height: 6001,
            peer_answered: true,
            held_seconds: 0,
            want_hold: true,
            want_resync: true,
        },
        Case {
            name: "whole network stalled at our height: mine",
            tip_height: 6000,
            tip_age: 900,
            peer_height: 6000,
            peer_answered: true,
            held_seconds: 0,
            want_hold: false,
            want_resync: false,
        },
        Case {
            name: "stale tip but peers are behind us: mine",
            tip_height: 6000,
            tip_age: 900,
            peer_height: 5990,
            peer_answered: true,
            held_seconds: 0,
            want_hold: false,
            want_resync: false,
        },
        Case {
            name: "stale tip and nobody answers: wait at first",
            tip_height: 6000,
            tip_age: 900,
            peer_height: 0,
            peer_answered: false,
            held_seconds: 10,
            want_hold: true,
            want_resync: false,
        },
        Case {
            name: "stale tip and nobody answers for the full limit: mine anyway",
            tip_height: 6000,
            tip_age: 900,
            peer_height: 0,
            peer_answered: false,
            held_seconds: MINING_HOLD_UNREACHABLE_LIMIT,
            want_hold: false,
            want_resync: false,
        },
        Case {
            name: "peer claims to be ahead but no progress for the full limit: mine, keep trying",
            tip_height: 6000,
            tip_age: 5000,
            peer_height: 999_999,
            peer_answered: true,
            held_seconds: MINING_HOLD_BEHIND_LIMIT,
            want_hold: false,
            want_resync: true,
        },
        Case {
            name: "just under the stale threshold: mine",
            tip_height: 6000,
            tip_age: stale - 1,
            peer_height: 6100,
            peer_answered: true,
            held_seconds: 0,
            want_hold: false,
            want_resync: false,
        },
        Case {
            name: "exactly at the stale threshold with a peer ahead: wait",
            tip_height: 6000,
            tip_age: stale,
            peer_height: 6100,
            peer_answered: true,
            held_seconds: 0,
            want_hold: true,
            want_resync: true,
        },
    ];
    for case in &cases {
        let decision = decide_mining_hold(
            case.tip_height,
            case.tip_age,
            case.peer_height,
            case.peer_answered,
            case.held_seconds,
        );
        assert!(
            decision.hold == case.want_hold && decision.resync == case.want_resync,
            "{}: hold={} resync={}, want hold={} resync={}",
            case.name,
            decision.hold,
            decision.resync,
            case.want_hold,
            case.want_resync
        );
        assert!(
            !(decision.hold && decision.reason.is_empty()),
            "{}: a hold must say why",
            case.name
        );
    }
}
