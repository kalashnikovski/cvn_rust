//! What a pool asks of a miner, and how a block's reward is divided among
//! the miners in the block itself.

use std::time::{Duration, Instant};

use cvn_core::address::{ADDRESS_PREFIX, complete_older_address};
use cvn_pool::work::{
    MinerPace, RewardLimits, ShareSettings, next_share_difficulty, reward_outputs,
};
use cvn_pool::{Part, PoolRecord, window_work};

const CVN: i64 = 100_000_000;
/// The smallest part a block pays itself: a hundredth of a coin.
const FLOOR: i64 = 1_000_000;
const LIMITS: RewardLimits = RewardLimits {
    min_output_units: 10_000,
    max_outputs: 50,
};

fn address(number: u32) -> String {
    complete_older_address(&format!("{ADDRESS_PREFIX}{number:040x}")).expect("an address")
}

fn pool() -> String {
    address(999_999)
}

fn part(number: u32, units: i64) -> Part {
    Part {
        address: address(number),
        units,
        work: units,
        in_block: false,
    }
}

fn settings() -> ShareSettings {
    ShareSettings::default()
}

// ---------------------------------------------------------------------------
// A miner's own difficulty
// ---------------------------------------------------------------------------

// Go: `poolNextShareDifficulty`. One share every thirty seconds is the aim:
// a miner that did 600,000 of work in a minute does 10,000 a second, and is
// asked for 300,000.
#[test]
fn a_miner_is_asked_for_what_it_does_in_thirty_seconds() {
    let next = next_share_difficulty(&settings(), 100_000, 600_000, 6, 60.0, 10_000_000);
    assert_eq!(next, 300_000);
}

#[test]
fn a_step_is_never_more_than_four_times_up_or_down() {
    // A hundred times faster than asked: four times up, no more.
    let up = next_share_difficulty(&settings(), 100_000, 60_000_000, 6, 6.0, i64::MAX);
    assert_eq!(up, 400_000);
    // Nothing at all in two minutes: it is slower than one share's worth,
    // and a quarter is the lowest step.
    let down = next_share_difficulty(&settings(), 100_000, 0, 0, 120.0, i64::MAX);
    assert_eq!(down, 25_000);
}

#[test]
fn a_miner_is_never_asked_for_less_than_the_least_or_more_than_the_network() {
    let least = next_share_difficulty(&settings(), 4_000, 0, 0, 120.0, 1_000_000);
    assert_eq!(least, 2_500);
    let ceiling = next_share_difficulty(&settings(), 100_000, 60_000_000, 6, 6.0, 150_000);
    assert_eq!(ceiling, 150_000);
}

#[test]
fn a_change_of_less_than_a_fifth_is_not_made() {
    // 3,900 a second for thirty seconds is 117,000: within a fifth.
    let steady = next_share_difficulty(&settings(), 100_000, 234_000, 2, 60.0, i64::MAX);
    assert_eq!(steady, 100_000);
    // 4,100 a second is 123,000: more than a fifth.
    let changed = next_share_difficulty(&settings(), 100_000, 246_000, 2, 60.0, i64::MAX);
    assert_eq!(changed, 123_000);
}

// Go: `poolMiner.begin`, `noteShare`, `takeChanged`.
#[test]
fn a_miners_difficulty_is_looked_at_again_after_six_shares() {
    let start = Instant::now();
    let mut pace = MinerPace::default();
    pace.begin(&settings(), start);
    assert_eq!(pace.asked(), 50_000);
    assert!(!pace.take_changed());
    // Six shares in six seconds: far faster than one in thirty.
    for second in 1..=5 {
        pace.note_share(
            &settings(),
            50_000,
            start + Duration::from_secs(second),
            i64::MAX,
        );
        assert_eq!(pace.asked(), 50_000, "not before the sixth");
    }
    pace.note_share(
        &settings(),
        50_000,
        start + Duration::from_secs(6),
        i64::MAX,
    );
    assert_eq!(pace.asked(), 200_000);
    assert!(pace.take_changed(), "the change is told");
    assert!(!pace.take_changed(), "and told once");
}

// Go: `poolMiner.easeIfQuiet`.
#[test]
fn a_miner_that_sends_nothing_for_two_minutes_is_asked_for_less() {
    let start = Instant::now();
    let mut pace = MinerPace::default();
    pace.begin(&settings(), start);
    pace.ease_if_quiet(&settings(), start + Duration::from_secs(119), i64::MAX);
    assert_eq!(pace.asked(), 50_000);
    pace.ease_if_quiet(&settings(), start + Duration::from_secs(120), i64::MAX);
    assert_eq!(pace.asked(), 12_500);
    assert!(pace.take_changed());
    // The next period begins at that moment.
    pace.ease_if_quiet(&settings(), start + Duration::from_secs(200), i64::MAX);
    assert_eq!(pace.asked(), 12_500);
}

// Go: `shareDifficultyFor`.
#[test]
fn a_job_asks_a_miner_for_its_own_difficulty_or_the_networks_if_that_is_lower() {
    let mut pace = MinerPace::default();
    pace.begin(&settings(), Instant::now());
    assert_eq!(pace.share_difficulty_for(&settings(), 1_000_000), 50_000);
    assert_eq!(pace.share_difficulty_for(&settings(), 32), 32);
    // A miner that never began is asked for the least.
    assert_eq!(
        MinerPace::default().share_difficulty_for(&settings(), 1_000_000),
        2_500
    );
}

// ---------------------------------------------------------------------------
// The reward divided in the block
// ---------------------------------------------------------------------------

// Go: `poolRewardOutputs`.
#[test]
fn with_no_shares_the_block_pays_the_miner_the_work_was_made_for() {
    let divided = reward_outputs(&[], &pool(), &address(1), 50 * CVN, FLOOR, LIMITS);
    assert_eq!(divided.outputs, vec![(address(1), 50 * CVN)]);
    assert_eq!(divided.pool_units, 0);
    assert_eq!(divided.division.len(), 1);
    assert!(divided.division[0].in_block);
    assert_eq!(divided.division[0].work, 0);
}

#[test]
fn every_part_that_is_large_enough_is_paid_by_the_block_and_the_pool_needs_no_output() {
    let parts = [part(1, 30 * CVN), part(2, 15 * CVN), part(3, 5 * CVN)];
    let divided = reward_outputs(&parts, &pool(), &address(1), 50 * CVN, FLOOR, LIMITS);
    assert_eq!(
        divided.outputs,
        vec![
            (address(1), 30 * CVN),
            (address(2), 15 * CVN),
            (address(3), 5 * CVN)
        ]
    );
    assert_eq!((divided.pool_output, divided.pool_units), (0, 0));
    assert!(divided.division.iter().all(|part| part.in_block));
}

#[test]
fn a_part_below_the_floor_goes_to_the_pools_output_and_is_owed() {
    let small = FLOOR - 1;
    let parts = [part(1, 50 * CVN - small), part(2, small)];
    let divided = reward_outputs(&parts, &pool(), &address(1), 50 * CVN, FLOOR, LIMITS);
    assert_eq!(
        divided.outputs,
        vec![(address(1), 50 * CVN - small), (pool(), small)]
    );
    assert_eq!((divided.pool_output, divided.pool_units), (1, small));
    assert!(divided.division[0].in_block);
    assert!(!divided.division[1].in_block);
    assert_eq!(divided.division[1].units, small);
}

#[test]
fn what_is_left_for_the_pool_and_is_too_small_to_be_a_coin_goes_to_the_largest_part() {
    let dust = LIMITS.min_output_units - 1;
    let parts = [part(1, 30 * CVN), part(2, 20 * CVN - dust), part(3, dust)];
    let divided = reward_outputs(&parts, &pool(), &address(1), 50 * CVN, FLOOR, LIMITS);
    assert_eq!(
        divided.outputs,
        vec![(address(1), 30 * CVN + dust), (address(2), 20 * CVN - dust)]
    );
    assert_eq!(divided.pool_units, 0);
    // The part that could not be paid is not in the division: nothing is
    // owed for it.
    assert_eq!(divided.division.len(), 2);
    assert_eq!(divided.division[0].units, 30 * CVN + dust);
}

#[test]
fn with_more_than_fifty_addresses_forty_nine_are_paid_and_the_pool_carries_the_rest() {
    let parts: Vec<Part> = (1..=60).map(|number| part(number, CVN)).collect();
    let divided = reward_outputs(&parts, &pool(), &address(1), 60 * CVN, FLOOR, LIMITS);
    assert_eq!(divided.outputs.len(), 50);
    assert_eq!(divided.outputs[49], (pool(), 11 * CVN));
    assert_eq!((divided.pool_output, divided.pool_units), (49, 11 * CVN));
    assert_eq!(
        divided.division.iter().filter(|part| part.in_block).count(),
        49
    );
    assert_eq!(divided.division.len(), 60);
    let paid: i64 = divided.outputs.iter().map(|(_, units)| units).sum();
    assert_eq!(paid, 60 * CVN);
}

#[test]
fn exactly_fifty_addresses_are_all_paid_by_the_block() {
    let parts: Vec<Part> = (1..=50).map(|number| part(number, CVN)).collect();
    let divided = reward_outputs(&parts, &pool(), &address(1), 50 * CVN, FLOOR, LIMITS);
    assert_eq!(divided.outputs.len(), 50);
    assert_eq!(divided.pool_units, 0);
    assert!(divided.outputs.iter().all(|(to, _)| *to != pool()));
}

#[test]
fn the_pools_own_address_has_no_part_paid_beside_its_output() {
    let parts = [part(1, 30 * CVN), part(999_999, 20 * CVN)];
    let divided = reward_outputs(&parts, &pool(), &address(1), 50 * CVN, FLOOR, LIMITS);
    assert_eq!(
        divided.outputs,
        vec![(address(1), 30 * CVN), (pool(), 20 * CVN)]
    );
    assert!(!divided.division[1].in_block);
}

#[test]
fn a_reward_too_small_to_be_a_coin_pays_nobody() {
    let divided = reward_outputs(
        &[],
        &pool(),
        &address(1),
        LIMITS.min_output_units - 1,
        FLOOR,
        LIMITS,
    );
    assert!(divided.outputs.is_empty());
    assert!(divided.division.is_empty());
}

// ---------------------------------------------------------------------------
// The division of a block found now
// ---------------------------------------------------------------------------

// Go: `poolRecord.division`.
#[test]
fn the_division_follows_the_shares_as_they_come() {
    let folder = tempfile::tempdir().expect("a folder for the test");
    let record = PoolRecord::open(folder.path().join("pool_devnet.db"), 1_000).expect("a record");
    let window = window_work(1_000);
    assert_eq!(window, 2_000);

    let (parts, total) = record.division(window, 50 * CVN);
    assert!(parts.is_empty(), "nothing to divide by yet");
    assert_eq!(total, 0);

    record
        .add_share(&address(1), 600, 1_001, 1_000)
        .expect("a share");
    let (parts, total) = record.division(window, 50 * CVN);
    assert_eq!(total, 600);
    assert_eq!(parts.len(), 1);
    assert_eq!(
        (parts[0].address.clone(), parts[0].units),
        (address(1), 50 * CVN)
    );

    record
        .add_share(&address(2), 200, 1_002, 1_000)
        .expect("a share");
    let (parts, total) = record.division(window, 50 * CVN);
    assert_eq!(total, 800);
    assert_eq!(parts[0].address, address(1), "most work first");
    assert_eq!(parts[0].units + parts[1].units, 50 * CVN);
    assert_eq!(parts[1].units, 50 * CVN / 4);

    // Asked again with nothing new, and asked of another reward.
    assert_eq!(record.division(window, 50 * CVN).0, parts);
    let (other, _) = record.division(window, 40 * CVN);
    assert_eq!(other[1].units, 10 * CVN);
}
