//! Which of a wallet's coins are combined or renewed, and what a wallet says
//! of its coins' seven-year dates.
//!
//! A wallet's balance is held as separate coins. A miner receives a new one
//! for every block won, and one transfer may spend at most
//! [`TX_MAX_INPUTS`] of them. Combining sends coins back to their own
//! address in groups, each group becoming one large coin. Renewing does the
//! same for the coins whose seven-year date is near and for those with
//! something set aside on them: a coin made this way has a new date, and
//! what was set aside on the old one is its owner's again. Neither is
//! anything special to the network: every group is an ordinary transfer
//! from an address to itself.
//!
//! Nothing here builds a transfer (`wallet.rs` does) or asks a node
//! anything. This is the choosing in the Go program's `combine.go` and
//! `renew.go`, and `describeCoinDates` of `wallet.go`.

use crate::amount::format_units;
use crate::economics::TX_MAX_INPUTS;
use crate::network::Network;
use crate::wallet::SpendableCoin;

/// How many transfers one combine or renew action sends at most, so that a
/// single wallet does not fill a block. With 200 coins for each transfer
/// that is 5,000 coins a time; the action can simply be repeated.
pub const COMBINE_MAX_TRANSFERS: usize = 25;

/// How near a coin's sweep date must be for renewing to include it: one
/// year of blocks. A coin further off than that is left alone unless the
/// owner asks for everything to be renewed.
pub const RENEW_HORIZON_BLOCKS: i64 = 365 * 24 * 3600 / 45;

/// How near a coin's date counts as close: two days of blocks. A renewal
/// with no fee waits its turn when blocks are full, so with a date this
/// near the wallet says to check that it went through.
pub const RENEW_URGENT_BLOCKS: i64 = 2 * 24 * 3600 / 45;

/// Sorts a wallet's coins into the groups that will each become one coin.
/// The smallest coins go first, so the clutter is cleared before anything
/// else, and a coin left on its own is not touched (Go: `planCombine`).
pub fn plan_combine(coins: &[SpendableCoin]) -> Vec<Vec<SpendableCoin>> {
    let mut usable: Vec<SpendableCoin> = coins
        .iter()
        .filter(|coin| coin.amount.is_spendable())
        .cloned()
        .collect();
    usable.sort_by(|a, b| {
        a.amount
            .units()
            .cmp(&b.amount.units())
            .then_with(|| a.tx_id.cmp(&b.tx_id))
            .then_with(|| a.index.cmp(&b.index))
    });
    let mut groups = Vec::new();
    let mut rest = usable.as_slice();
    while rest.len() >= 2 && groups.len() < COMBINE_MAX_TRANSFERS {
        let (group, after) = rest.split_at(TX_MAX_INPUTS.min(rest.len()));
        groups.push(group.to_vec());
        rest = after;
    }
    groups
}

/// The soonest sweep block among a wallet's coins, or nought if none of
/// them has one (Go: `earliestSweepBlock`).
pub fn earliest_sweep_block(coins: &[SpendableCoin]) -> i64 {
    let mut earliest = 0;
    for coin in coins {
        if coin.sweep_at > 0 && (earliest == 0 || coin.sweep_at < earliest) {
            earliest = coin.sweep_at;
        }
    }
    earliest
}

/// Picks the coins to renew and sorts them into the groups that will each
/// become one new coin: those whose sweep falls within `horizon_blocks` of
/// `tip_height`, and every coin with something set aside, however far its
/// next date (renewing is how its owner takes that back). With
/// `horizon_blocks` nought or less it is every coin with a sweep date.
/// Soonest date first (Go: `planRenewal`).
pub fn plan_renewal(
    coins: &[SpendableCoin],
    tip_height: i64,
    horizon_blocks: i64,
) -> Vec<Vec<SpendableCoin>> {
    let mut due: Vec<SpendableCoin> = coins
        .iter()
        .filter(|coin| coin.amount.is_spendable() && coin.sweep_at > 0)
        .filter(|coin| {
            !(horizon_blocks > 0
                && coin.held_units == 0
                && coin.sweep_at.wrapping_sub(tip_height) > horizon_blocks)
        })
        .cloned()
        .collect();
    due.sort_by(|a, b| {
        a.sweep_at
            .cmp(&b.sweep_at)
            .then_with(|| a.tx_id.cmp(&b.tx_id))
            .then_with(|| a.index.cmp(&b.index))
    });
    let mut groups = Vec::new();
    let mut rest = due.as_slice();
    while !rest.is_empty() && groups.len() < COMBINE_MAX_TRANSFERS {
        let (group, after) = rest.split_at(TX_MAX_INPUTS.min(rest.len()));
        groups.push(group.to_vec());
        rest = after;
    }
    groups
}

/// Says roughly how long a number of blocks is, for a person: "about 3
/// days", "about 2 years" (Go: `describeBlocksAway`). A block is counted as
/// 45 seconds, whatever the network.
pub fn describe_blocks_away(blocks: i64) -> String {
    if blocks <= 0 {
        return "now".to_string();
    }
    let seconds = blocks.wrapping_mul(45);
    if seconds < 2 * 3600 {
        format!("about {} minutes", seconds.wrapping_add(59) / 60)
    } else if seconds < 2 * 86_400 {
        format!("about {} hours", seconds.wrapping_add(1800) / 3600)
    } else if seconds < 60 * 86_400 {
        format!("about {} days", seconds.wrapping_add(43_200) / 86_400)
    } else if seconds < 2 * 365 * 86_400 {
        format!(
            "about {} months",
            seconds.wrapping_add(15 * 86_400) / (30 * 86_400)
        )
    } else {
        format!(
            "about {} years",
            seconds.wrapping_add(182 * 86_400) / (365 * 86_400)
        )
    }
}

/// Says, for the owner of these coins, what the seven-year sweep has done
/// to them and what it will do next: how much has been set aside and until
/// when it can be taken back, and when the oldest coin that has nothing set
/// aside reaches its date. Coins made by one transfer share a date, so the
/// oldest can be several, some losing a fifth and some too small for that:
/// the line then says both. Of a coin with something set aside it also says
/// what the coin's next date sets aside out of the rest of it. It says
/// nothing when no coin has a date (Go: `describeCoinDates`).
pub fn describe_coin_dates(
    network: &Network,
    coins: &[SpendableCoin],
    height: i64,
    height_known: bool,
) -> Vec<String> {
    let (mut set_aside, mut take_back_by, mut next_first_date) = (0i64, 0i64, 0i64);
    // Of the coins of that date: one loses a fifth; one is too small to
    // lose a fifth, so all of it is set aside. Both can be true.
    let (mut next_takes_a_fifth, mut next_is_set_aside_whole) = (false, false);
    // Of the coins with something set aside: at its next date such a coin
    // has a new part set aside out of what is left of it, a fifth, or all
    // of it where that is too small to lose a fifth. Both can be true. A
    // coin set aside whole has nothing left, and is neither.
    let (mut rest_loses_a_fifth, mut rest_is_set_aside_whole) = (false, false);
    for coin in coins {
        if coin.held_units > 0 {
            set_aside = set_aside.wrapping_add(coin.held_units);
            if coin.sweep_at > 0 && (take_back_by == 0 || coin.sweep_at < take_back_by) {
                take_back_by = coin.sweep_at;
            }
            // The amount is what spending the coin gives, so what is left
            // of the coin is that less what is set aside on it.
            let rest = coin.amount.units().wrapping_sub(coin.held_units);
            if rest > 0 && coin.sweep_at > 0 && network.sweeps() {
                if network.sweep_amounts(rest).1 == 0 {
                    rest_is_set_aside_whole = true;
                } else {
                    rest_loses_a_fifth = true;
                }
            }
        } else if coin.sweep_at > 0 && (next_first_date == 0 || coin.sweep_at <= next_first_date) {
            if coin.sweep_at != next_first_date {
                // An earlier date than any seen: what was noted of the
                // coins of a later date no longer counts.
                next_first_date = coin.sweep_at;
                (next_takes_a_fifth, next_is_set_aside_whole) = (false, false);
            }
            let whole = network.sweeps() && network.sweep_amounts(coin.amount.units()).1 == 0;
            if whole {
                next_is_set_aside_whole = true;
            } else {
                next_takes_a_fifth = true;
            }
        }
    }
    let when = |block: i64| {
        if !height_known {
            return String::new();
        }
        format!(
            ", {} from now",
            describe_blocks_away(block.wrapping_sub(height))
        )
    };
    let mut lines = Vec::new();
    if set_aside > 0 {
        let mut after_its_date =
            String::from("After a coin's date, what was set aside on it goes to the vault");
        after_its_date.push_str(match (rest_loses_a_fifth, rest_is_set_aside_whole) {
            (true, true) => {
                ", and a fifth of what is left of the coin is set aside in its place, or all of it where that is too small to lose a fifth"
            }
            (false, true) => {
                ", and all of what is left of the coin is set aside in its place, because it is too small to lose a fifth"
            }
            (true, false) => {
                ", and a fifth of what is left of the coin is set aside in its place"
            }
            (false, false) => "",
        });
        lines.push(format!(
            "{} CVN of this was set aside at a seven-year date. It is still yours.",
            format_units(set_aside)
        ));
        lines.push(format!(
            "To keep it, spend or renew each coin it is on before that coin's next date. The earliest: before the end of block #{take_back_by}{}. {after_its_date}.",
            when(take_back_by)
        ));
    }
    if next_first_date > 0 {
        let (whose, what, unless) = match (next_is_set_aside_whole, next_takes_a_fifth) {
            (true, true) => (
                "Oldest coins",
                "a fifth of each is set aside, and all of any coin too small to lose a fifth",
                "unless they are spent before then",
            ),
            (true, false) => (
                "Oldest coin",
                "all of it is set aside, because it is too small to lose a fifth",
                "unless it is spent before then",
            ),
            _ => (
                "Oldest coin",
                "a fifth of it is set aside",
                "unless it is spent before then",
            ),
        };
        lines.push(format!(
            "{whose}: at the end of block #{next_first_date}{} {what}, {unless}.",
            when(next_first_date)
        ));
        lines.push(
            "What is set aside can be taken back by renewing in the seven years after; renewing before the date avoids it."
                .to_string(),
        );
    }
    if !lines.is_empty() {
        let mut soonest = take_back_by;
        if next_first_date > 0 && (soonest == 0 || next_first_date < soonest) {
            soonest = next_first_date;
        }
        if height_known && soonest.wrapping_sub(height) <= RENEW_URGENT_BLOCKS {
            lines.push(
                "\"Renew my coins\" in the menu does this in one step. A date is less than two days away: give the renewal a small fee, because one with no fee waits its turn when blocks are full."
                    .to_string(),
            );
        } else {
            lines.push(
                "\"Renew my coins\" in the menu does this in one step, with no fee.".to_string(),
            );
        }
    }
    lines
}
