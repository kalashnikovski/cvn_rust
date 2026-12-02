//! launch_rules_test.go

use std::collections::HashSet;

use cvn_core::amount::format_units;
use cvn_core::difficulty::{
    HEARTBEAT_MAX_DIFFICULTY, HEARTBEAT_MIN_DIFFICULTY, HEARTBEAT_STALL_AFTER_SECONDS,
    HEARTBEAT_STALL_STEP_SECONDS, HEARTBEAT_TARGET_SECONDS, retarget_anchored,
};
use cvn_core::network::{Economics, PowAlgorithm};
use cvn_core::wallet::build_signed_transfer;

use crate::common::{cvn, generate_key_pair, network, start_test_chain_with, test_address};
use crate::random::Random;

/// Go: TestDevnetUsesLaunchRules
#[test]
fn devnet_uses_launch_rules() {
    let network = network("devnet");
    assert!(
        cvn_core::difficulty::is_heartbeat_height(1) && cvn_core::block::is_tx_fork_height(1),
        "on devnet the difficulty rule and transfer validation must apply from block 1"
    );
    assert!(
        network.relief_not_inherited
            && network.exponential_steps
            && network.economics == Economics::launch(),
        "devnet must run the launch rules: late-block relief not inherited, exponential difficulty steps, and the launch reward schedule"
    );
    assert!(
        network.pow_algorithm_at(1) == PowAlgorithm::RandomX
            && network.pow_algorithm_at(5_000_000) == PowAlgorithm::RandomX
            && network.min_difficulty_at(1) == 5000,
        "devnet must mine with RandomX from block 1, with a minimum difficulty of 5,000"
    );
    assert!(
        network.key_epoch_blocks == 1920
            && network.key_lag_blocks == network.economics.reorg_limit_blocks,
        "the RandomX key must change daily and sit beyond the reorganisation limit"
    );
    assert!(
        network.block_reward_units(0) == 0
            && network.block_reward_units(1) == cvn("50")
            && network.block_reward_units(4_905_600) == cvn("50")
            && network.block_reward_units(4_905_601) == cvn("25"),
        "devnet rewards do not follow the launch schedule"
    );
    assert!(
        network.block_reward_units(34_339_200) == cvn("0.78125")
            && network.block_reward_units(34_339_201) == 0,
        "the launch schedule must end after block 34,339,200"
    );
}

/// A whole emission, in miniature: three epochs of four blocks, then nothing.
///
/// Go: TestRewardScheduleOnAChain
#[test]
fn reward_schedule_on_a_chain() {
    // Go changes Params.Economics after the chain is made; the reward
    // schedule does not touch the first block, so it is given beforehand.
    let mut chain = start_test_chain_with("devnet", |network| {
        network.economics = Economics {
            block_seconds: 45,
            epoch_blocks: 4,
            emission_epochs: 3,
            initial_reward_units: cvn("50"),
            sweep_interval_blocks: 0,
            sweep_divisor: 0,
            vault_payout_blocks: 0,
            min_output_units: 0,
            reorg_limit_blocks: 0,
        };
    });
    let network = chain.network().clone();
    let key = generate_key_pair();
    let miner = key.address.clone();

    let mut timestamp = network.genesis_timestamp + 100;
    let want_rewards = [
        "50", "50", "50", "50", "25", "25", "25", "25", "12.5", "12.5", "12.5", "12.5",
    ];
    for (i, want) in want_rewards.iter().enumerate() {
        timestamp += 45;
        let block = chain.extend_test_chain(timestamp, &miner, &[]);
        let got = block.transactions[0].outputs[0].amount.units();
        assert_eq!(
            got,
            cvn(want),
            "block #{} pays {}, want {want}",
            i + 1,
            format_units(got)
        );
    }
    let got = chain.balance_of(&miner);
    let want = network.economics.total_supply_units();
    assert!(
        got == want && got == cvn("350"),
        "after the last rewarded block {} CVN exist, want {}",
        format_units(got),
        format_units(want)
    );

    // Emission is over. A block may not create anything...
    timestamp += 45;
    let greedy = chain.mine_test_block(timestamp, &miner, &[], 1);
    assert!(
        !(chain.validates(&greedy) && chain.store(greedy)),
        "a block created one unit after emission ended"
    );
    // ...a block with no reward and no fees pays nothing and is still valid...
    let empty = chain.extend_test_chain(timestamp, &miner, &[]);
    assert_eq!(
        empty.transactions[0].outputs.len(),
        0,
        "a block with nothing to pay has {} outputs",
        empty.transactions[0].outputs.len()
    );
    // ...and a block with transfers pays its miner exactly their fees.
    let transfer = build_signed_transfer(
        &network,
        &key.private_key,
        &key.public_key,
        &test_address("someone"),
        cvn("10"),
        cvn("0.3"),
        &chain.chain.spendable_coins(&miner, &HashSet::new()),
        // The Go wallet dates a transfer by the clock.
        chain.now,
    )
    .expect("the wallet builds the transfer");
    timestamp += 45;
    let fee_block = chain.extend_test_chain(timestamp, &test_address("fee_miner"), &[transfer]);
    let got = fee_block.transactions[0].outputs[0].amount.units();
    assert_eq!(
        got,
        cvn("0.3"),
        "after emission the miner received {}, want exactly the 0.3 fee",
        format_units(got)
    );
    let total = chain.balance_of(&miner)
        + chain.balance_of(&test_address("someone"))
        + chain.balance_of(&test_address("fee_miner"));
    assert_eq!(
        total,
        cvn("350"),
        "total supply is {} after emission ended, want 350",
        format_units(total)
    );
}

/// Go: TestAnchoredRetarget
#[test]
fn anchored_retarget() {
    // Go does not choose a network here; it runs on the one it starts with,
    // the CVN Testnet.
    let steps = network("cvn_testnet").exponential_steps;
    let retarget = |parent_difficulty, parent_solve, gap, drift| {
        retarget_anchored(
            steps,
            parent_difficulty,
            parent_solve,
            gap,
            drift,
            HEARTBEAT_MIN_DIFFICULTY,
        )
    };
    const D: i64 = 90_000_000;
    let target = HEARTBEAT_TARGET_SECONDS;
    let on_schedule = retarget(D, target, 10, 0);
    assert_eq!(
        on_schedule, D,
        "on target and on schedule, difficulty moved to {on_schedule}"
    );
    let ahead = retarget(D, target, 10, -900); // 20 blocks ahead of schedule
    let behind = retarget(D, target, 10, 900);
    assert!(
        ahead > D && behind < D,
        "ahead of schedule must raise difficulty ({ahead}) and behind must lower it ({behind})"
    );
    // The correction is capped at a step of 0.01 per block however large the
    // drift: e^0.01 and e^-0.01 times the difficulty.
    let far_ahead = retarget(D, target, 10, -100_000_000);
    let far_behind = retarget(D, target, 10, 100_000_000);
    assert!(
        far_ahead == 90_904_515 && far_behind == 89_104_485,
        "capped correction gives {far_ahead} and {far_behind}, want 90904515 and 89104485"
    );
    // It still works at the lowest difficulty, where rounding could hide it.
    let got = retarget(HEARTBEAT_MIN_DIFFICULTY * 2, 1, 10, 0);
    assert!(
        got > HEARTBEAT_MIN_DIFFICULTY * 2,
        "a fast block at low difficulty did not raise it ({got})"
    );
    // Limits and stall relief behave as in the plain rule.
    let got = retarget(D, target, HEARTBEAT_STALL_AFTER_SECONDS, 0);
    assert_eq!(
        got,
        D / 2,
        "at the stall threshold difficulty should halve, got {got}"
    );
    let got = retarget(D, 100_000, 100_000_000, 100_000_000);
    assert_eq!(
        got, HEARTBEAT_MIN_DIFFICULTY,
        "difficulty fell below the minimum: {got}"
    );
    let got = retarget(HEARTBEAT_MAX_DIFFICULTY, 1, 10, -100_000_000);
    assert_eq!(
        got, HEARTBEAT_MAX_DIFFICULTY,
        "difficulty rose above the maximum: {got}"
    );
}

/// Mines `blocks` blocks against a hashrate (hashes per second, which may
/// change over time) and returns the average seconds per block and how far
/// the chain ended from its schedule. Finding a block is random, as in real
/// mining, and difficulty eases during a long wait exactly as the rule says.
/// The seed makes every run identical.
///
/// (Go: simulateChain. The numbers drawn differ from Go's; see random.rs.)
fn simulate_chain(
    steps: bool,
    anchored: bool,
    blocks: i64,
    hashrate: impl Fn(i64) -> f64,
    seed: i64,
) -> (f64, i64) {
    let mut random = Random::new(seed);
    let mut difficulty = (hashrate(0) * HEARTBEAT_TARGET_SECONDS as f64) as i64;
    let mut parent_solve = HEARTBEAT_TARGET_SECONDS;
    let mut elapsed = 0i64; // seconds since block 1

    let next = |difficulty: i64, parent_solve: i64, gap: i64, drift: i64| {
        // the rule without its schedule term, for comparison
        let drift = if anchored { drift } else { 0 };
        retarget_anchored(
            steps,
            difficulty,
            parent_solve,
            gap,
            drift,
            HEARTBEAT_MIN_DIFFICULTY,
        )
    };
    for i in 1..blocks {
        let drift = elapsed - (i - 1) * HEARTBEAT_TARGET_SECONDS;
        let rate = hashrate(i);
        // Work left to do, in units of "expected hashes at difficulty 1".
        let mut remaining = random.exp_float64();
        let waited;
        let (mut segment_start, mut segment_end) = (0i64, HEARTBEAT_STALL_AFTER_SECONDS);
        loop {
            let segment_difficulty = next(difficulty, parent_solve, segment_start, drift) as f64;
            let needed = remaining * segment_difficulty / rate;
            if needed < (segment_end - segment_start) as f64 {
                waited = segment_start as f64 + needed;
                break;
            }
            remaining -= (segment_end - segment_start) as f64 * rate / segment_difficulty;
            (segment_start, segment_end) =
                (segment_end, segment_end + HEARTBEAT_STALL_STEP_SECONDS);
        }
        let gap = (waited.ceil() as i64).max(1);
        difficulty = next(difficulty, parent_solve, gap, drift);
        parent_solve = gap;
        elapsed += gap;
    }
    (
        elapsed as f64 / (blocks - 1) as f64,
        elapsed - (blocks - 1) * HEARTBEAT_TARGET_SECONDS,
    )
}

/// Go: TestBlockTimeAveragesExactlyTheTarget
#[test]
fn block_time_averages_exactly_the_target() {
    let steps = network("cvn_testnet").exponential_steps;
    const BLOCKS: i64 = 300_000; // about five months of blocks
    let steady = |_: i64| 2_000_000.0;

    let (plain_average, plain_drift) = simulate_chain(steps, false, BLOCKS, steady, 1);
    let (anchored_average, anchored_drift) = simulate_chain(steps, true, BLOCKS, steady, 1);
    println!(
        "steady hashrate: without the schedule term {plain_average:.2} s per block (ends {:.1} days ahead of schedule); with it {anchored_average:.3} s (ends {anchored_drift} s from schedule)",
        -(plain_drift as f64) / 86400.0
    );

    assert!(
        plain_average <= 44.9,
        "without the schedule term the rule was expected to run fast; it averaged {plain_average:.2} s"
    );
    assert!(
        (anchored_average - 45.0).abs() <= 0.05,
        "anchored rule averaged {anchored_average:.3} s per block, want 45"
    );
    assert!(
        (-3600..=3600).contains(&anchored_drift),
        "anchored chain ended {anchored_drift} s from its schedule, want within an hour"
    );
}

/// Go: TestBlockTimeRecoversFromHashrateSwings
#[test]
fn block_time_recovers_from_hashrate_swings() {
    let steps = network("cvn_testnet").exponential_steps;
    const BLOCKS: i64 = 300_000;
    // Hashrate quadruples a third of the way in, then falls to a quarter of
    // its starting level.
    let swings = |block: i64| {
        if block < BLOCKS / 3 {
            2_000_000.0
        } else if block < 2 * BLOCKS / 3 {
            8_000_000.0
        } else {
            500_000.0
        }
    };
    let (average, drift) = simulate_chain(steps, true, BLOCKS, swings, 2);
    println!("hashrate x4 then /16: {average:.3} s per block, ends {drift} s from schedule");
    assert!(
        (average - 45.0).abs() <= 0.05,
        "averaged {average:.3} s per block across hashrate swings, want 45"
    );
    assert!(
        (-3600..=3600).contains(&drift),
        "ended {drift} s from schedule after hashrate swings, want within an hour"
    );

    // Several different random runs all land on the target.
    for seed in 10..15 {
        let (got, _) = simulate_chain(steps, true, 100_000, |_| 2_000_000.0, seed);
        assert!(
            (got - 45.0).abs() <= 0.1,
            "seed {seed}: averaged {got:.3} s per block, want 45"
        );
    }
}
