//! The transfers a node keeps waiting, at each limit.
//!
//! These are not translated from Go tests, and not held to an answer of the
//! Go program. That program reads the machine's clock, so nothing can be
//! asked of it at an exact moment, and two transfers never reach it at the
//! very same one. Here the moment is handed in. Every figure and every
//! comparison below was worked out by hand from the Go code named beside
//! it, in `tx_rules.go`, and not from the Rust.

#[path = "../../cvn-core/tests/common/mod.rs"]
mod common;
#[path = "go_pass/node.rs"]
mod node;
mod support;

use std::cell::Cell;
use std::time::{Duration, Instant};

use cvn_core::amount::Amount;
use cvn_core::block::transaction_size_bytes;
use cvn_core::economics::BLOCK_REWARD_RESERVE_BYTES;
use cvn_core::json::GoList;
use cvn_core::records::height_key;
use cvn_core::transfer::{TransferError, coin_key};
use cvn_core::wire::{Block, Input, Output, Transaction};
use cvn_node::waiting::{
    CoinView, FREE_LANE_MIN_AGE_BLOCKS, Lookup, NotAdmitted, SELECTION_LIFE, WAITING_FREE_SHARE,
    WAITING_MAX_AGE, WAITING_MAX_TRANSACTIONS, Waiting,
};
use cvn_store::Table;

use common::{
    TestChain, TestKey, cvn, generate_key_pair, signed, signed_test_transfer, start_test_chain,
    test_address,
};
use node::start_test_node;

const NANOSECOND: Duration = Duration::from_nanos(1);

/// The table beside a chain of so many blocks, each of which paid a key of
/// its own one coin of 50 CVN. The coins of the last two blocks are under
/// three blocks old when the next block comes; the others are settled.
struct Beside {
    chain: TestChain,
    waiting: Waiting,
    now: Instant,
    keys: Vec<TestKey>,
    /// The transaction that made each key's coin.
    coins: Vec<String>,
}

fn beside(coins: usize, max: usize) -> Beside {
    let mut chain = start_test_chain("devnet");
    let mut timestamp = chain.network().genesis_timestamp + 100;
    let (mut keys, mut made) = (Vec::new(), Vec::new());
    for _ in 0..coins {
        timestamp += 45;
        let key = generate_key_pair();
        let block = chain.extend_test_chain(timestamp, &key.address, &[]);
        made.push(block.transactions[0].id.clone());
        keys.push(key);
    }
    let waiting = Waiting::new();
    waiting.set_max(max);
    waiting.set_free_lane_min_age(3);
    Beside {
        chain,
        waiting,
        // A moment well after the machine started.
        now: Instant::now() + Duration::from_secs(48 * 3600),
        keys,
        coins: made,
    }
}

impl Beside {
    /// A transfer of the nth key's coin that pays so many units as its fee.
    fn spend(&self, n: usize, fee_units: i64) -> Transaction {
        signed_test_transfer(
            self.chain.network(),
            &self.keys[n],
            &self.coins[n],
            cvn("50") - fee_units,
        )
    }

    fn admit(&self, tx: Transaction) -> Result<(), NotAdmitted> {
        let lookup = |key: &str| self.chain.chain.coin(key).cloned();
        self.waiting.admit(
            self.chain.network(),
            tx,
            self.chain.tip().height + 1,
            &lookup,
            self.now,
        )
    }

    fn taken(&self, tx: Transaction) -> String {
        let id = tx.id.clone();
        self.admit(tx)
            .unwrap_or_else(|error| panic!("set-up: the transfer was refused: {error}"));
        id
    }

    fn select(&self, limit: usize) -> Vec<String> {
        let lookup = |key: &str| self.chain.chain.coin(key).cloned();
        self.waiting
            .select_for_block(
                self.chain.network(),
                limit,
                self.chain.tip().height + 1,
                &lookup,
                self.now,
            )
            .0
            .into_iter()
            .map(|tx| tx.id)
            .collect()
    }
}

/// `MempoolMaxAge`, and "if time.Since(arrived) > MempoolMaxAge" in
/// `makeRoomInMempool`: a transfer that has waited two hours exactly keeps
/// its place; a nanosecond more and it makes way for anything, even for a
/// transfer with no claim on a place.
#[test]
fn a_transfer_keeps_its_place_for_two_hours_and_not_a_nanosecond_more() {
    assert_eq!(WAITING_MAX_AGE, Duration::from_secs(7200));
    let mut table = beside(5, 2);
    let first = table.taken(table.spend(0, cvn("1")));
    let second = table.taken(table.spend(1, cvn("1")));
    // A transfer without a fee that spends a young coin.
    let no_claim = table.spend(4, 0);

    table.now += WAITING_MAX_AGE;
    assert_eq!(table.admit(no_claim.clone()), Err(NotAdmitted::Full));
    table.now += NANOSECOND;
    assert_eq!(table.admit(no_claim.clone()), Ok(()));
    // Of the two that have waited too long, the one whose identifier comes
    // first makes way. (The Go program takes whichever its table gives.)
    let (gone, kept) = if first < second {
        (first, second)
    } else {
        (second, first)
    };
    assert!(!table.waiting.holds(&gone));
    assert!(table.waiting.holds(&kept));
    assert!(table.waiting.holds(&no_claim.id));
}

/// The same line in `SelectMempoolTransactionsForBlock`: a transfer that
/// has waited two hours exactly is still put in a block; a nanosecond more
/// and it is dropped.
#[test]
fn a_transfer_is_chosen_for_two_hours_and_dropped_a_nanosecond_later() {
    let mut table = beside(3, 5000);
    let id = table.taken(table.spend(0, cvn("1")));
    table.now += WAITING_MAX_AGE;
    assert_eq!(table.select(10), vec![id.clone()]);
    assert!(table.waiting.holds(&id));
    table.now += NANOSECOND;
    assert_eq!(table.select(10), Vec::<String>::new());
    assert!(!table.waiting.holds(&id), "it is dropped, not passed over");
}

/// `reserved := MempoolMaxTransactions / mempoolFreeShare`: the places kept
/// for transfers without a fee that spend settled coins are a fifth of the
/// table, rounded down. A table of four keeps none; a table of ten keeps
/// two.
#[test]
fn a_fifth_of_the_table_rounded_down_is_kept_for_transfers_without_a_fee() {
    assert_eq!(WAITING_FREE_SHARE, 5);
    assert_eq!(WAITING_MAX_TRANSACTIONS, 5000);
    assert_eq!(FREE_LANE_MIN_AGE_BLOCKS, 1920);

    let table = beside(8, 4);
    for n in 0..4 {
        table.taken(table.spend(n, cvn("1")));
    }
    assert_eq!(
        table.admit(table.spend(4, 0)),
        Err(NotAdmitted::Full),
        "a table of four keeps no place for a transfer without a fee"
    );

    let table = beside(16, 10);
    for n in 0..10 {
        table.taken(table.spend(n, cvn("1") + n as i64));
    }
    assert_eq!(table.admit(table.spend(10, 0)), Ok(()), "the first of two");
    assert_eq!(table.admit(table.spend(11, 0)), Ok(()), "the second of two");
    assert_eq!(
        table.admit(table.spend(12, 0)),
        Err(NotAdmitted::Full),
        "the fifth is taken"
    );
    // The two cheapest paying transfers made way for them.
    let fees: Vec<i64> = table
        .waiting
        .remembered()
        .into_iter()
        .map(|(_, fee, _)| fee)
        .filter(|fee| *fee > 0)
        .collect();
    assert_eq!(fees.len(), 8);
    assert_eq!(*fees.iter().min().unwrap(), cvn("1") + 2);
    // A paying transfer does not take the place of one of them while they
    // hold no more than the fifth ("settledCount > reserved"); it takes
    // the place of a cheaper paying one.
    assert_eq!(table.admit(table.spend(13, cvn("2"))), Ok(()));
    let settled = table
        .waiting
        .remembered()
        .into_iter()
        .filter(|(_, _, settled)| *settled)
        .count();
    assert_eq!(settled, 2);
}

/// `later := func(p pick) bool { return !p.found || arrived.After(p.arrived)
/// || (arrived.Equal(p.arrived) && id > p.id) }`: of two that arrived at the
/// very same moment, the one whose identifier comes last counts as the
/// later. It is the later of the cheapest paying transfers that makes way,
/// the later of the settled ones, and the later of the young ones.
#[test]
fn of_two_that_came_at_the_same_moment_the_later_identifier_makes_way() {
    // Two that pay the same.
    let table = beside(5, 2);
    let a = table.taken(table.spend(0, cvn("1")));
    let b = table.taken(table.spend(1, cvn("1")));
    let (first, last) = if a < b { (a, b) } else { (b, a) };
    assert_eq!(table.admit(table.spend(2, cvn("2"))), Ok(()));
    assert!(table.waiting.holds(&first) && !table.waiting.holds(&last));

    // Two without a fee that spend settled coins, in a table that keeps no
    // place for such: a paying transfer takes the place of the later.
    let table = beside(5, 2);
    let a = table.taken(table.spend(0, 0));
    let b = table.taken(table.spend(1, 0));
    let (first, last) = if a < b { (a, b) } else { (b, a) };
    assert_eq!(table.admit(table.spend(2, cvn("1"))), Ok(()));
    assert!(table.waiting.holds(&first) && !table.waiting.holds(&last));

    // Two without a fee that spend young coins: anything with a claim
    // takes the place of the later.
    let table = beside(5, 2);
    let a = table.taken(table.spend(3, 0));
    let b = table.taken(table.spend(4, 0));
    let (first, last) = if a < b { (a, b) } else { (b, a) };
    assert_eq!(table.admit(table.spend(0, 0)), Ok(()));
    assert!(table.waiting.holds(&first) && !table.waiting.holds(&last));
}

/// The same line, the other way: of two that came a nanosecond apart, the
/// one that came later makes way, whatever their identifiers.
#[test]
fn of_two_that_pay_the_same_the_one_that_came_later_makes_way() {
    for later_one in [0usize, 1] {
        let mut table = beside(5, 2);
        let mut ids = [String::new(), String::new()];
        ids[1 - later_one] = table.taken(table.spend(1 - later_one, cvn("1")));
        table.now += NANOSECOND;
        ids[later_one] = table.taken(table.spend(later_one, cvn("1")));
        assert_eq!(table.admit(table.spend(2, cvn("2"))), Ok(()));
        assert!(table.waiting.holds(&ids[1 - later_one]));
        assert!(!table.waiting.holds(&ids[later_one]));
    }
}

/// `AdmitTransactionToMempool`: the waiting transfers that spend the same
/// coins are taken out before the table is asked whether it is full. An
/// owner who pays more gets the place of their own transfer, even in a
/// table with no room.
#[test]
fn an_owner_who_pays_more_takes_the_place_of_their_own_transfer_in_a_full_table() {
    let table = beside(3, 1);
    let cheap = table.taken(table.spend(0, cvn("1")));
    let dear = table.spend(0, cvn("1") + 1);
    assert_eq!(table.admit(dear.clone()), Ok(()));
    assert!(!table.waiting.holds(&cheap) && table.waiting.holds(&dear.id));
    assert_eq!(table.waiting.len(), 1);
    assert_eq!(table.waiting.fee_of(&dear.id), Some(cvn("1") + 1));
}

/// "if budget := blockTransferBudgetBytes(); budget > 0 &&
/// transactionSizeBytes(tx) > budget": a transfer exactly as large as the
/// room a block has for transfers is taken; one byte less room and it is
/// refused. A network with no limit on its blocks takes any.
#[test]
fn a_transfer_as_large_as_a_blocks_room_is_taken_and_a_byte_less_room_refuses_it() {
    let table = beside(3, 5000);
    let tx = table.spend(0, cvn("1"));
    let size = transaction_size_bytes(table.chain.network(), &tx);
    let lookup = |key: &str| table.chain.chain.coin(key).cloned();
    let admit_with_room = |room: i64| {
        let mut network = table.chain.network().clone();
        network.max_block_bytes = if room == 0 {
            0
        } else {
            room + BLOCK_REWARD_RESERVE_BYTES
        };
        assert_eq!(network.block_transfer_budget_bytes(), room);
        Waiting::new().admit(&network, tx.clone(), 4, &lookup, table.now)
    };
    assert_eq!(admit_with_room(size as i64), Ok(()));
    let refused = admit_with_room(size as i64 - 1);
    assert_eq!(
        refused,
        Err(NotAdmitted::TooLargeForABlock {
            size,
            budget: size as i64 - 1
        })
    );
    assert_eq!(
        refused.unwrap_err().to_string(),
        format!(
            "transfer is {size} bytes, more than a block can hold ({})",
            size - 1
        )
    );
    assert_eq!(admit_with_room(0), Ok(()), "no limit on a block");
}

/// The words a wallet is shown.
#[test]
fn the_words_a_transfer_is_refused_with_are_the_go_programs() {
    assert_eq!(NotAdmitted::AlreadyKnown.to_string(), "already known");
    assert_eq!(
        NotAdmitted::PaysNoMoreThanTheOneWaiting {
            waiting_fee_units: 150_000_000
        }
        .to_string(),
        "these coins are already being spent by a waiting transfer; to replace it, pay a higher fee than its 1.5 CVN"
    );
    assert_eq!(
        NotAdmitted::Full.to_string(),
        "mempool is full; a transfer paying a higher fee than the lowest one waiting would be taken"
    );
    assert_eq!(
        NotAdmitted::Transfer(TransferError::NoInputs).to_string(),
        "transfer spends no coins"
    );
}

/// `selectionLife`, and "time.Since(selectionCache.made) > selectionLife":
/// one choice of transfers is used again for five seconds exactly, for the
/// same newest block and the same number of places.
#[test]
fn one_choice_is_used_again_for_five_seconds_and_not_a_nanosecond_more() {
    assert_eq!(SELECTION_LIFE, Duration::from_secs(5));
    let table = beside(3, 5000);
    let made = Cell::new(0);
    let choose = |tip: &str, limit: usize, now: Instant| {
        table.waiting.selection_for_tip(tip, limit, &|| now, || {
            made.set(made.get() + 1);
            (vec![table.spend(0, made.get())], made.get())
        })
    };
    let start = table.now;
    let (first, fee) = choose("aa", 5, start);
    assert_eq!((made.get(), fee), (1, 1));
    assert_eq!(choose("aa", 5, start + SELECTION_LIFE).0, first);
    assert_eq!(made.get(), 1, "at five seconds exactly it is used again");
    assert_eq!(choose("aa", 5, start + SELECTION_LIFE + NANOSECOND).1, 2);
    assert_eq!(made.get(), 2, "a nanosecond more and a new one is made");
    // The five seconds are counted from when a choice was made.
    let again = start + SELECTION_LIFE + NANOSECOND;
    assert_eq!(choose("aa", 5, again + SELECTION_LIFE).1, 2);
    assert_eq!(choose("bb", 5, again).1, 3, "another newest block");
    assert_eq!(choose("bb", 6, again).1, 4, "another number of places");
    assert_eq!(choose("bb", 6, again).1, 4);
    assert_eq!(made.get(), 4);
}

/// `RemoveConfirmedFromMempool`: "for _, tx := range block.Transactions[1:]".
/// A block's first transaction is its reward, and is not looked at; a
/// block with nothing but its reward takes nothing out.
#[test]
fn a_stored_block_takes_its_transfers_out_and_not_its_first_transaction() {
    let table = beside(4, 5000);
    let ids: Vec<String> = (0..3)
        .map(|n| table.taken(table.spend(n, cvn("1"))))
        .collect();
    let waiting_as_made = table.waiting.transactions();
    let transfer = |id: &String| {
        waiting_as_made
            .iter()
            .find(|tx| &tx.id == id)
            .unwrap()
            .clone()
    };
    table.waiting.remove_confirmed(&Block {
        transactions: vec![transfer(&ids[0])].into(),
        ..Block::default()
    });
    assert_eq!(table.waiting.len(), 3, "a block of one transaction");
    table.waiting.remove_confirmed(&Block {
        transactions: vec![transfer(&ids[0]), transfer(&ids[1])].into(),
        ..Block::default()
    });
    assert!(
        table.waiting.holds(&ids[0]),
        "the first is the reward's place"
    );
    assert!(!table.waiting.holds(&ids[1]));
    assert!(table.waiting.holds(&ids[2]));
    // The coins about to be spent are those of what is left.
    let mut pending: Vec<String> = table.waiting.pending_spends().into_iter().collect();
    pending.sort();
    let mut want = vec![coin_key(&table.coins[0], 0), coin_key(&table.coins[2], 0)];
    want.sort();
    assert_eq!(pending, want);
    table.waiting.clear();
    assert!(table.waiting.is_empty());
}

/// `AdmitTransactionToMempool` reads the coins with `bucketLookup`, which
/// takes a coin it cannot read for no coin. So a node whose file is damaged
/// there refuses the transfer as spending a coin that is not there.
#[test]
fn a_coin_that_cannot_be_read_is_no_coin_to_a_transfer_that_waits() {
    let mut mined = start_test_node("devnet");
    let key = generate_key_pair();
    let timestamp = mined.network().genesis_timestamp + 145;
    let block = mined.extend_test_chain(timestamp, &key.address, &[]);
    let coin = block.transactions[0].id.clone();
    let tx = signed_test_transfer(mined.network(), &key, &coin, cvn("49"));
    let keeper = &mined.node.keeper;
    assert_eq!(keeper.admit_transfer(tx.clone()), Ok(()));
    keeper.waiting.clear();
    keeper
        .with_file(|chain| chain.raw_set(Table::Coins, coin_key(&coin, 0).as_bytes(), Some(b"{")))
        .unwrap();
    let refused = keeper.admit_transfer(tx).unwrap_err();
    assert_eq!(
        refused.to_string(),
        format!(
            "coin {} does not exist or is already spent",
            coin_key(&coin, 0)
        )
    );
}

/// "for id := range replaced { replacedFees += mempoolEntries[id].fee }" and
/// "if feeUnits <= replacedFees": a transfer that spends the coins of two
/// waiting transfers must pay more than both together. More than the dearer
/// of the two is not enough, and neither is exactly their sum.
#[test]
fn a_transfer_takes_the_place_of_two_only_if_it_pays_more_than_both_together() {
    let mut chain = start_test_chain("devnet");
    let key = generate_key_pair();
    let mut timestamp = chain.network().genesis_timestamp + 100;
    let mut coins = Vec::new();
    for _ in 0..2 {
        timestamp += 45;
        let block = chain.extend_test_chain(timestamp, &key.address, &[]);
        coins.push(block.transactions[0].id.clone());
    }
    let waiting = Waiting::new();
    let now = Instant::now();
    let admit = |tx: Transaction| {
        let lookup = |key: &str| chain.chain.coin(key).cloned();
        waiting.admit(chain.network(), tx, chain.tip().height + 1, &lookup, now)
    };
    let first = signed_test_transfer(chain.network(), &key, &coins[0], cvn("49"));
    let second = signed_test_transfer(chain.network(), &key, &coins[1], cvn("49"));
    let (first_id, second_id) = (first.id.clone(), second.id.clone());
    assert_eq!(admit(first), Ok(()));
    assert_eq!(admit(second), Ok(()));
    // One transfer of both coins, paying so many units.
    let both = |fee_units: i64| {
        let tx = Transaction {
            version: 1,
            public_key: key.public_key.clone(),
            timestamp: 1,
            witness: key.address.clone(),
            inputs: GoList::from(
                coins
                    .iter()
                    .map(|coin| Input {
                        source_tx_id: coin.clone(),
                        index: 0,
                        signature: String::new(),
                        amount_units: cvn("50"),
                    })
                    .collect::<Vec<_>>(),
            ),
            outputs: GoList::from(vec![Output {
                recipient: test_address("recipient"),
                amount: Amount::from_units(cvn("100") - fee_units),
            }]),
            fee: Amount::from_units(fee_units),
            ..Transaction::default()
        };
        signed(chain.network(), tx, &key.private_key)
    };
    for fee_units in [cvn("1") + 1, cvn("1.5"), cvn("2")] {
        assert_eq!(
            admit(both(fee_units)),
            Err(NotAdmitted::PaysNoMoreThanTheOneWaiting {
                waiting_fee_units: cvn("2")
            }),
            "paying {fee_units} units"
        );
        assert_eq!(waiting.len(), 2);
    }
    let dearer = both(cvn("2") + 1);
    let dearer_id = dearer.id.clone();
    assert_eq!(admit(dearer), Ok(()));
    assert!(!waiting.holds(&first_id) && !waiting.holds(&second_id));
    assert!(waiting.holds(&dearer_id));
    assert_eq!(waiting.len(), 1);
}

/// "nextHeight := GetLatestBlockInternal().Index + 1" in
/// `AdmitTransactionToMempool`: whether a transfer without a fee spends
/// settled coins is counted from the height of the block it would go into,
/// which is one above the newest. With three blocks asked for, a coin made
/// in block 1 is settled once the newest block is 3, and not while it is 2.
#[test]
fn a_node_counts_a_coins_age_from_the_height_of_the_next_block_when_it_lets_one_in() {
    for (newest, settled) in [(2i64, false), (3, true)] {
        let mut mined = start_test_node("devnet");
        let key = generate_key_pair();
        let mut timestamp = mined.network().genesis_timestamp + 145;
        let block = mined.extend_test_chain(timestamp, &key.address, &[]);
        assert_eq!(block.height, 1);
        let coin = block.transactions[0].id.clone();
        while mined.tip().height < newest {
            timestamp += 45;
            mined.extend_test_chain(timestamp, &test_address("miner"), &[]);
        }
        let tx = signed_test_transfer(mined.network(), &key, &coin, cvn("50"));
        let id = tx.id.clone();
        let keeper = &mined.node.keeper;
        keeper.waiting.set_free_lane_min_age(3);
        assert_eq!(keeper.admit_transfer(tx), Ok(()));
        assert_eq!(
            keeper.waiting.remembered(),
            vec![(id, 0, settled)],
            "with block {newest} the newest"
        );
    }
}

/// "nextHeight := GetLatestBlockInternal().Index + 1" in
/// `SelectMempoolTransactionsForBlock`: a miner counts the same way. Two
/// transfers without a fee wait, of coins made in blocks 1 and 2, and the
/// one of the younger coin came first. With block 4 the newest both coins
/// are three blocks old for block 5, both are settled, and the one that
/// has waited longest is taken. With block 3 the newest only the older coin
/// is settled, and its transfer is taken before the other.
#[test]
fn a_miner_counts_a_coins_age_from_the_height_of_the_next_block() {
    for (newest, takes_the_younger_coins) in [(3i64, false), (4, true)] {
        let mut mined = start_test_node("devnet");
        let (older, younger) = (generate_key_pair(), generate_key_pair());
        let mut timestamp = mined.network().genesis_timestamp + 145;
        let older_coin = mined
            .extend_test_chain(timestamp, &older.address, &[])
            .transactions[0]
            .id
            .clone();
        timestamp += 45;
        let younger_coin = mined
            .extend_test_chain(timestamp, &younger.address, &[])
            .transactions[0]
            .id
            .clone();
        while mined.tip().height < newest {
            timestamp += 45;
            mined.extend_test_chain(timestamp, &test_address("miner"), &[]);
        }
        let of_younger = signed_test_transfer(mined.network(), &younger, &younger_coin, cvn("50"));
        let of_older = signed_test_transfer(mined.network(), &older, &older_coin, cvn("50"));
        let keeper = &mined.node.keeper;
        keeper.waiting.set_free_lane_min_age(3);
        assert_eq!(keeper.admit_transfer(of_younger.clone()), Ok(()));
        mined.node.clock.move_on(Duration::from_secs(1));
        assert_eq!(keeper.admit_transfer(of_older.clone()), Ok(()));
        let (chosen, fee) = keeper.transfers_for_block(1);
        let want = if takes_the_younger_coins {
            &of_younger.id
        } else {
            &of_older.id
        };
        assert_eq!(
            chosen.iter().map(|tx| &tx.id).collect::<Vec<_>>(),
            vec![want],
            "with block {newest} the newest"
        );
        assert_eq!(fee, 0);
    }
}

/// A file whose coins cannot be looked at at all.
struct NoCoins;

impl CoinView for NoCoins {
    fn look(&self, _read: &mut dyn FnMut(Lookup<'_>)) -> bool {
        false
    }
}

/// "if bUTXO == nil { checkErr = fmt.Errorf("coin database missing") }" in
/// `AdmitTransactionToMempool`, and "if bUTXO == nil { return nil }" in
/// `SelectMempoolTransactionsForBlock`. Where the coins cannot be looked at,
/// a transfer is refused with those words, after it has been asked whether
/// it is held already. A miner is given nothing, and nothing is dropped:
/// not a transfer whose coins could not be found, and not one that has
/// waited too long either, since the Go program drops both inside the look.
#[test]
fn where_the_coins_cannot_be_looked_at_nothing_is_let_in_and_nothing_is_dropped() {
    let mut table = beside(4, 5000);
    let held = table.spend(0, cvn("1"));
    table.taken(held.clone());
    let admit = |tx: Transaction, now: Instant| {
        table.waiting.admit(
            table.chain.network(),
            tx,
            table.chain.tip().height + 1,
            &NoCoins,
            now,
        )
    };
    assert_eq!(admit(held, table.now), Err(NotAdmitted::AlreadyKnown));
    let refused = admit(table.spend(1, cvn("1")), table.now).unwrap_err();
    assert_eq!(refused, NotAdmitted::CoinDatabaseMissing);
    assert_eq!(refused.to_string(), "coin database missing");
    assert_eq!(table.waiting.len(), 1);

    let late = table.now + WAITING_MAX_AGE + NANOSECOND;
    let (chosen, fee) = table.waiting.select_for_block(
        table.chain.network(),
        10,
        table.chain.tip().height + 1,
        &NoCoins,
        late,
    );
    assert!(chosen.is_empty());
    assert_eq!(fee, 0);
    assert_eq!(table.waiting.len(), 1, "nothing is dropped without a look");
    // With the coins to look at, the same moment drops it.
    table.now = late;
    assert!(table.select(10).is_empty());
    assert_eq!(table.waiting.len(), 0);
}

/// "nextHeight := GetLatestBlockInternal().Index + 1": the height comes
/// from the newest block as it is read, and a newest block that cannot be
/// read is an empty block of height nought. A transfer without a fee is
/// then judged for block 1, where no coin is old enough, though the node's
/// chain is four blocks high.
#[test]
fn with_a_newest_block_that_cannot_be_read_the_next_block_is_taken_for_the_first() {
    let mut mined = start_test_node("devnet");
    let key = generate_key_pair();
    let mut timestamp = mined.network().genesis_timestamp + 145;
    let coin = mined
        .extend_test_chain(timestamp, &key.address, &[])
        .transactions[0]
        .id
        .clone();
    while mined.tip().height < 4 {
        timestamp += 45;
        mined.extend_test_chain(timestamp, &test_address("miner"), &[]);
    }
    let tx = signed_test_transfer(mined.network(), &key, &coin, cvn("50"));
    let keeper = &mined.node.keeper;
    keeper.waiting.set_free_lane_min_age(3);
    assert_eq!(keeper.admit_transfer(tx.clone()), Ok(()));
    assert_eq!(
        keeper.waiting.remembered(),
        vec![(tx.id.clone(), 0, true)],
        "set-up: with the newest block readable the coin is settled"
    );
    keeper.waiting.clear();
    keeper
        .with_file(|chain| chain.raw_set(Table::Blocks, height_key(4).as_bytes(), Some(b"{")))
        .unwrap();
    assert_eq!(keeper.admit_transfer(tx.clone()), Ok(()));
    assert_eq!(keeper.waiting.remembered(), vec![(tx.id.clone(), 0, false)]);
}

/// "selectionCache.chosen, selectionCache.fee =
/// SelectMempoolTransactionsForBlock(limit)" and only then
/// "selectionCache.made = time.Now()": the five seconds of a choice begin
/// when it has been made, not when it was asked for. Here choosing takes
/// three seconds. Eight seconds after it was asked for the choice is five
/// seconds old and is used again; a nanosecond later it is made afresh.
#[test]
fn the_five_seconds_of_a_choice_begin_once_it_has_been_made() {
    let table = beside(1, 5000);
    let start = table.now;
    let clock = Cell::new(start);
    let made = Cell::new(0);
    let choose = || {
        table
            .waiting
            .selection_for_tip("the newest block", 10, &|| clock.get(), || {
                made.set(made.get() + 1);
                clock.set(clock.get() + Duration::from_secs(3));
                (Vec::new(), 0)
            });
    };
    choose();
    assert_eq!(made.get(), 1);
    clock.set(start + Duration::from_secs(3) + SELECTION_LIFE);
    choose();
    assert_eq!(made.get(), 1, "five seconds after it was made");
    clock.set(start + Duration::from_secs(3) + SELECTION_LIFE + NANOSECOND);
    choose();
    assert_eq!(made.get(), 2, "a nanosecond more");
}
