//! The pool's own transfers, read from the chain, and the blocks it found,
//! held to the chain.
//!
//! Every payment a pool makes is a transfer from the pool's address, and
//! the chain holds them all. The record should know each of them, and there
//! are two ways it may not:
//!
//!   - The record was put back from an older copy. It knows nothing of the
//!     payments made since that copy.
//!   - Somebody with the pool's key sent a transfer by hand, from a wallet.
//!
//! A record that does not know of a payment still shows its amounts as
//! owed, and would pay them a second time. So the pool reads every block
//! for transfers sent from its own address ([`read_chain`]), and does two
//! things with one its record does not know:
//!
//!   - At once: it prepares no payment while such a transfer waits.
//!   - When the transfer is too deep in the chain to be replaced: it takes
//!     the transfer into the record as a payment that has settled. What
//!     each address received, with its share of the fee, comes off what the
//!     record says that address is owed. The coins the transfer spent leave
//!     the record's list, and what it sent back to the pool's address joins
//!     it.
//!
//! An address may have been paid more than the record says it was owed.
//! That is what an older copy looks like: the address earned the difference
//! from blocks found after the copy was made, and their division is not in
//! the copy. What it is owed then becomes nothing, never less than nothing,
//! and the difference is written down with the payment ("beyond"). Nobody
//! is asked to give anything back, and nobody is paid twice.
//!
//! What the record cannot learn from the chain is who did the work for a
//! block. Blocks found after the copy was made pay the pool's address like
//! any other, and the record does not know whose they are. Their rewards
//! stay at the pool's address, outside the record's list of coins, for the
//! pool's operator to settle by hand.
//!
//! The steps and the sentences are the Go program's (`node/pool_chain.go`,
//! and `poolSettle` of `node/pool.go`). Nothing here runs by itself: the
//! program that runs a pool calls [`settle`] and then [`read_chain`] every
//! few seconds, in that order, and says what they give it to say.

use std::collections::{BTreeMap, BTreeSet};

use cvn_core::amount::format_units;
use cvn_core::wire::Block;

use crate::coding::{account_bytes, coin_bytes, coin_key, payment_bytes, payment_key};
use crate::payments::{Payment, PaymentLine, PaymentState, Pays, Spent};
use crate::{
    ACCOUNTS, Account, BlockState, COINS, Coin, META, PAYMENTS, PoolRecord, READ_TO, RecordError,
    State,
};

/// A transfer as a block of the chain holds it: who sent it, what it
/// spends, what it pays and its fee.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenTransfer {
    pub id: String,
    /// The address its sender field names.
    pub sender: String,
    pub fee_units: i64,
    pub inputs: Vec<Spent>,
    pub outputs: Vec<Pays>,
}

/// A block of the chain, as far as a pool looks at it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenBlock {
    pub height: i64,
    pub hash: String,
    pub prev_hash: String,
    /// The identifier of the block's reward transaction, or nothing where
    /// the block has none that pays anybody.
    pub reward_tx: String,
    /// The transfers in the block: every transaction that spends a coin.
    pub transfers: Vec<SeenTransfer>,
}

impl SeenBlock {
    /// What a pool looks at of a block.
    pub fn of(block: &Block) -> Self {
        let reward_tx = block
            .transactions
            .first()
            .filter(|reward| !reward.outputs.is_empty())
            .map(|reward| reward.id.clone())
            .unwrap_or_default();
        let transfers = block
            .transactions
            .iter()
            .filter(|transaction| !transaction.inputs.is_empty())
            .map(|transaction| SeenTransfer {
                id: transaction.id.clone(),
                sender: transaction.witness.clone(),
                fee_units: transaction.fee.units(),
                inputs: transaction
                    .inputs
                    .iter()
                    .map(|input| Spent {
                        txid: input.source_tx_id.clone(),
                        index: input.index,
                        units: input.amount_units,
                    })
                    .collect(),
                outputs: transaction
                    .outputs
                    .iter()
                    .map(|output| Pays {
                        recipient: output.recipient.clone(),
                        units: output.amount.units(),
                    })
                    .collect(),
            })
            .collect();
        SeenBlock {
            height: block.height,
            hash: block.hash.clone(),
            prev_hash: block.prev_hash.clone(),
            reward_tx,
            transfers,
        }
    }
}

/// The chain of the node a pool runs on.
pub trait Chain {
    /// The height of the newest block.
    fn tip_height(&self) -> i64;
    /// The block the chain holds at a height, if it holds one.
    fn block_at(&self, height: i64) -> Option<SeenBlock>;
    /// Whether the node is replacing or extending its chain from another
    /// node now. What stands at a height is not settled meanwhile.
    fn changing(&self) -> bool;
    /// The hash of the block at a height, or nothing.
    fn hash_at(&self, height: i64) -> String {
        self.block_at(height)
            .map(|block| block.hash)
            .unwrap_or_default()
    }
}

/// A transfer the pool's address sent that is not in the record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownTransfer {
    pub transfer: SeenTransfer,
    pub height: i64,
    /// The block it is in.
    pub block: String,
}

/// Whether a transaction in a block is a transfer sent from an address. A
/// valid transfer names its sender in its sender field.
pub fn sent_by(transfer: &SeenTransfer, address: &str) -> bool {
    !transfer.inputs.is_empty() && transfer.sender.trim() == address
}

impl State {
    fn account_as_changed(&self, changed: &BTreeMap<String, Account>, address: &str) -> Account {
        changed
            .get(address)
            .or_else(|| self.accounts.get(address))
            .copied()
            .unwrap_or_default()
    }
}

impl PoolRecord {
    /// Whether a transfer belongs to one of the record's payments.
    pub fn knows_transfer(&self, id: &str) -> bool {
        self.state().payment_tx.contains_key(id)
    }

    /// The transfers that wait to be taken into the record, the lowest in
    /// the chain first.
    pub fn unknown_transfers(&self) -> Vec<UnknownTransfer> {
        let mut waiting: Vec<UnknownTransfer> = self.state().unknown.values().cloned().collect();
        waiting.sort_by(|one, other| {
            one.height
                .cmp(&other.height)
                .then_with(|| one.transfer.id.cmp(&other.transfer.id))
        });
        waiting
    }

    /// How far the record's file says the chain has been read.
    pub fn read_to(&self) -> i64 {
        self.state().read_to
    }

    /// The first height the chain is to be read from now: the first whose
    /// block is not the one read before. `hash_at` gives the hash of the
    /// block the chain holds at a height. A record opened a moment ago has
    /// read nothing in this run, and goes back `depth` blocks from where
    /// its file says it had got to: any of those may have been replaced
    /// since, and a transfer that was waiting there was kept in memory
    /// only.
    pub fn read_from(&self, tip: i64, depth: i64, hash_at: &dyn Fn(i64) -> String) -> i64 {
        let state = self.state();
        if !state.read_begun {
            let mut from = state.read_to.saturating_sub(depth).saturating_add(1);
            // A file that says the chain was read further than the chain
            // goes is wrong, by damage or by somebody's hand, and is not
            // believed: everything since the record's first block is read
            // again. So is everything for a record that has never read the
            // chain and holds blocks: it is older than this reading. A new
            // record starts from now.
            if state.read_to == 0 || state.read_to > tip {
                from = tip.saturating_add(1);
                if state.first_block > 0 {
                    from = from.min(state.first_block);
                }
            }
            return from.max(1);
        }
        let mut height = state.read_memory.min(tip);
        while height >= 1 {
            match state.read_blocks.get(&height) {
                Some(read) if *read != hash_at(height) => height -= 1,
                _ => break,
            }
        }
        height + 1
    }

    /// Writes down what a reading of the chain from `from` to `tip` found:
    /// the block at each height, and the transfers from the pool's address
    /// that the record does not know. Whatever was waiting at those
    /// heights from an earlier reading is dropped first; if it is still in
    /// the chain, it has just been found again.
    pub fn note_read(
        &self,
        from: i64,
        tip: i64,
        depth: i64,
        hashes: BTreeMap<i64, String>,
        found: Vec<UnknownTransfer>,
    ) -> Result<(), RecordError> {
        let mut state = self.state();
        state.unknown.retain(|_, transfer| transfer.height < from);
        for transfer in found {
            if !state.payment_tx.contains_key(&transfer.transfer.id) {
                state.unknown.insert(transfer.transfer.id.clone(), transfer);
            }
        }
        let oldest_kept = tip.saturating_sub(depth.saturating_mul(2));
        state
            .read_blocks
            .retain(|height, _| *height < from && *height >= oldest_kept);
        state.read_blocks.extend(hashes);
        state.read_begun = true;
        state.read_memory = tip;
        self.save_read_to(&mut state, tip)
    }

    /// Writes how far the chain has been read into the file. It never says
    /// more than is safe to start again from: while a transfer waits to be
    /// taken in, the file says the chain was read to just below it.
    fn save_read_to(&self, state: &mut State, tip: i64) -> Result<(), RecordError> {
        let read_to = state
            .unknown
            .values()
            .map(|transfer| transfer.height - 1)
            .fold(tip, i64::min)
            .max(0);
        if read_to == state.read_to {
            return Ok(());
        }
        self.write(|writing| {
            writing
                .open_table(META)?
                .insert(READ_TO, read_to.to_be_bytes().as_slice())?;
            Ok(())
        })?;
        state.read_to = read_to;
        Ok(())
    }

    /// Takes into the record a transfer the pool's address sent and the
    /// record did not know: as a payment that has settled. The transfer
    /// must be too deep in the chain to be replaced. All of it is written
    /// in one step. `None` is returned for a transfer the record knows.
    pub fn adopt_transfer(
        &self,
        found: &UnknownTransfer,
        pools_address: &str,
        chain_height: i64,
        now: i64,
    ) -> Result<Option<Payment>, RecordError> {
        let mut state = self.state();
        let transfer = &found.transfer;
        if state.payment_tx.contains_key(&transfer.id) {
            state.unknown.remove(&transfer.id);
            return Ok(None);
        }
        let too_much = || {
            RecordError(format!(
                "transfer {} pays more than an account can hold",
                transfer.id
            ))
        };
        let mut accounts: BTreeMap<String, Account> = BTreeMap::new();
        // The coins changed or added, and those this transfer spent.
        let mut coins: BTreeMap<String, Coin> = BTreeMap::new();
        let spent: BTreeSet<String> = transfer
            .inputs
            .iter()
            .map(|input| coin_key(&input.txid, input.index))
            .collect();

        // Payments under way that this transfer overtakes. One that was
        // prepared and not signed gives back its amounts and coins, as it
        // does when its time runs out. One that was sent and spends a coin
        // this transfer has spent can never be mined now, and gives them
        // back too: the one case in which a payment that was sent is
        // undone.
        let mut undone: Vec<Payment> = Vec::new();
        for payment in state
            .payments
            .iter()
            .filter(|payment| payment.state.under_way())
        {
            let overtaken = payment.state == PaymentState::Prepared
                || payment
                    .inputs
                    .iter()
                    .any(|input| spent.contains(&coin_key(&input.txid, input.index)));
            if !overtaken {
                continue;
            }
            let mut payment = payment.clone();
            payment.state = PaymentState::Returned;
            payment.decided_at_height = chain_height;
            payment.transfer = None;
            payment.mined_at_height = 0;
            payment.mined_in_block = String::new();
            for line in &payment.lines {
                let mut changed = state.account_as_changed(&accounts, &line.address);
                changed.pending = changed.pending.saturating_sub(line.debit);
                changed.owed = changed.owed.checked_add(line.debit).ok_or_else(too_much)?;
                accounts.insert(line.address.clone(), changed);
            }
            for input in &payment.inputs {
                let key = coin_key(&input.txid, input.index);
                if let Some(coin) = state.coins.get(&key)
                    && coin.held_by == payment.serial
                {
                    coins.insert(
                        key,
                        Coin {
                            held_by: 0,
                            ..coin.clone()
                        },
                    );
                }
            }
            undone.push(payment);
        }

        // The transfer as a payment: one line for each output to another
        // address, in order. What it sent to the pool's own address is the
        // pool's again.
        let mut taken = Payment {
            serial: state.next_payment,
            state: PaymentState::Settled,
            prepared_at: now,
            sent_at: now,
            sent_at_height: found.height,
            fee_units: transfer.fee_units,
            change_units: 0,
            lines: Vec::new(),
            inputs: transfer.inputs.clone(),
            outputs: transfer.outputs.clone(),
            txid: transfer.id.clone(),
            transfer: None,
            mined_at_height: found.height,
            mined_in_block: found.block.clone(),
            decided_at_height: chain_height,
            from_chain: true,
        };
        for (index, output) in transfer.outputs.iter().enumerate() {
            let recipient = output.recipient.trim();
            if recipient == pools_address {
                taken.change_units = taken
                    .change_units
                    .checked_add(output.units)
                    .ok_or_else(too_much)?;
                let coin = Coin {
                    txid: transfer.id.clone(),
                    index: index as i64,
                    units: output.units,
                    held_by: 0,
                };
                coins.insert(coin_key(&coin.txid, coin.index), coin);
                continue;
            }
            taken.lines.push(PaymentLine {
                address: recipient.to_string(),
                debit: 0,
                receives: output.units,
                beyond: 0,
            });
        }
        // The fee falls on the addresses paid, as it does in a payment the
        // pool prepares: equally, the units that do not divide on the
        // first.
        let count = taken.lines.len() as i64;
        if count > 0 {
            let (share, odd) = (taken.fee_units / count, taken.fee_units % count);
            for (place, line) in taken.lines.iter_mut().enumerate() {
                let fee = share + i64::from((place as i64) < odd);
                line.debit = line.receives.checked_add(fee).ok_or_else(too_much)?;
                let mut changed = state.account_as_changed(&accounts, &line.address);
                let comes_off = line.debit.min(changed.owed).max(0);
                line.beyond = line.debit - comes_off;
                changed.owed -= comes_off;
                changed.earned = changed
                    .earned
                    .checked_add(line.beyond)
                    .ok_or_else(too_much)?;
                changed.paid = changed.paid.checked_add(line.debit).ok_or_else(too_much)?;
                accounts.insert(line.address.clone(), changed);
            }
        }

        self.write(|writing| {
            let mut payments = writing.open_table(PAYMENTS)?;
            for payment in undone.iter().chain([&taken]) {
                payments.insert(
                    payment_key(payment.serial).as_slice(),
                    payment_bytes(payment).as_slice(),
                )?;
            }
            let mut kept = writing.open_table(COINS)?;
            for key in &spent {
                kept.remove(key.as_bytes())?;
            }
            for (key, coin) in coins.iter().filter(|(key, _)| !spent.contains(*key)) {
                kept.insert(key.as_bytes(), coin_bytes(coin).as_slice())?;
            }
            let mut written = writing.open_table(ACCOUNTS)?;
            for (address, account) in &accounts {
                written.insert(address.as_bytes(), account_bytes(account).as_slice())?;
            }
            Ok(())
        })?;

        for payment in undone {
            if let Some(held) = state
                .payments
                .iter_mut()
                .find(|held| held.serial == payment.serial)
            {
                *held = payment;
            }
        }
        state.payments.push(taken.clone());
        state.next_payment += 1;
        state.payments_settled += 1;
        state.payment_tx.insert(taken.txid.clone(), taken.serial);
        for key in &spent {
            state.coins.remove(key);
        }
        state
            .coins
            .extend(coins.into_iter().filter(|(key, _)| !spent.contains(key)));
        state.accounts.extend(accounts);
        state.unknown.remove(&transfer.id);
        state.forget_old_payments();
        let read = state.read_memory;
        let _ = self.save_read_to(&mut state, read);
        Ok(Some(taken))
    }
}

/// What a look at the blocks still waiting did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Settled {
    pub confirmed: usize,
    pub lost: usize,
    /// What the pool's operator is to be told, in order.
    pub said: Vec<String>,
}

/// Decides every block the pool found that has waited long enough. A block
/// still on the chain is confirmed, and its parts are owed. A block whose
/// place another block has taken is lost, and nothing is owed for it: its
/// reward never reached the pool. `depth` is how many blocks must stand on
/// a block before it counts: the number of its own blocks a node will
/// never replace.
///
/// Not as the Go program does in one thing: a block that paid the pool's
/// address is not counted while the chain's block at its height shows no
/// reward. The Go program counts it with no coin for what it owes, and its
/// record does not add up from then on.
pub fn settle(record: &PoolRecord, chain: &dyn Chain, depth: i64) -> Settled {
    let mut settled = Settled::default();
    for waiting in record.waiting_blocks() {
        // While the node is replacing or extending its chain from another
        // node, what stands at a height is not settled. Looked at again
        // later.
        if chain.changing() {
            return settled;
        }
        let tip = chain.tip_height();
        let held = chain
            .block_at(waiting.height)
            .filter(|held| held.hash == waiting.hash);
        if tip < waiting.height.saturating_add(depth) || chain.changing() {
            continue;
        }
        let could_not = |why: &dyn std::fmt::Display| {
            format!(
                "⚠️ [POOL] Block #{} could not be settled in the pool's record: {why}",
                waiting.height
            )
        };
        let reward_tx = held
            .as_ref()
            .map(|held| held.reward_tx.as_str())
            .unwrap_or("");
        if held.is_some() && waiting.pool_units > 0 && reward_tx.is_empty() {
            settled.said.push(could_not(
                &"the chain's block at its height shows no reward",
            ));
            continue;
        }
        let decided = match record.decide(
            waiting.height,
            &waiting.hash,
            held.is_some(),
            tip,
            reward_tx,
        ) {
            Err(error) => {
                settled.said.push(could_not(&error));
                continue;
            }
            Ok(None) => continue,
            Ok(Some(decided)) => decided,
        };
        if decided.state == BlockState::Confirmed {
            settled.confirmed += 1;
            let in_block = decided.parts.iter().filter(|part| part.in_block).count();
            settled.said.push(format!(
                "✅ [POOL] Block #{} counts: {depth} blocks stand on it. It paid {} CVN to {in_block} address(es) itself, and {} CVN is now owed to {} more.",
                decided.height,
                format_units(decided.reward_units.saturating_sub(decided.pool_units)),
                format_units(decided.pool_units),
                decided.parts.len() - in_block
            ));
        } else {
            settled.lost += 1;
            settled.said.push(format!(
                "⚠️ [POOL] Block #{} was replaced by another block. Nothing is owed for it.",
                decided.height
            ));
        }
    }
    settled
}

/// What a reading of the chain did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Reading {
    /// How many transfers were taken into the record. When any was, a copy
    /// of the record is to be made soon.
    pub taken_in: usize,
    /// Whether the chain has now been read to its newest block.
    pub read_to_tip: bool,
    /// What the pool's operator is to be told, in order.
    pub said: Vec<String>,
}

/// Reads the blocks the pool has not read yet, takes note of transfers
/// from the pool's address that its record does not know, and takes into
/// the record those that are deep enough. `now` is the moment, in seconds
/// since 1970.
///
/// Not as the Go program does in one thing: the operator is told of a
/// transfer that was not waiting before. The Go program counts those
/// waiting before and after, and says nothing when one went, its block
/// replaced, and another came at the same reading.
pub fn read_chain(
    record: &PoolRecord,
    chain: &dyn Chain,
    pools_address: &str,
    depth: i64,
    now: i64,
) -> Reading {
    let mut reading = Reading::default();
    if chain.changing() {
        return reading;
    }
    let _one_at_a_time = record
        .reading
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tip = chain.tip_height();
    let from = record.read_from(tip, depth, &|height| chain.hash_at(height));
    let mut hashes: BTreeMap<i64, String> = BTreeMap::new();
    let mut found: Vec<UnknownTransfer> = Vec::new();
    // Each block read must follow from the one before it. If the chain
    // changes while it is being read, the reading is thrown away and done
    // again next time.
    let mut previous = if from > 1 {
        chain.hash_at(from - 1)
    } else {
        String::new()
    };
    for height in from..=tip {
        // A download changing the chain under this reading would leave it
        // half of one chain and half of another. It is done again later.
        if chain.changing() {
            return reading;
        }
        let Some(block) = chain.block_at(height) else {
            return reading;
        };
        if block.hash.is_empty()
            || block.height != height
            || (!previous.is_empty() && block.prev_hash != previous)
        {
            return reading;
        }
        previous = block.hash.clone();
        hashes.insert(height, block.hash.clone());
        for transfer in block.transfers {
            if sent_by(&transfer, pools_address) && !record.knows_transfer(&transfer.id) {
                found.push(UnknownTransfer {
                    transfer,
                    height,
                    block: block.hash.clone(),
                });
            }
        }
    }
    let before: BTreeSet<String> = record
        .unknown_transfers()
        .into_iter()
        .map(|waiting| waiting.transfer.id)
        .collect();
    if let Err(error) = record.note_read(from, tip, depth, hashes, found) {
        reading.said.push(format!(
            "⚠️ [POOL] The pool's record could not note how far it has read the chain: {error}"
        ));
        return reading;
    }
    reading.read_to_tip = true;
    let waiting = record.unknown_transfers();
    if waiting
        .iter()
        .any(|waiting| !before.contains(&waiting.transfer.id))
    {
        reading.said.push(format!(
            "⚠️ [POOL] The pool's address has sent {} transfer(s) that the pool's record does not know of, the first in block #{}. No payment is prepared until each is {depth} blocks deep and has been taken into the record, so that nobody is paid twice.",
            waiting.len(),
            waiting[0].height
        ));
    }
    // A block the pool found that is deep enough to count, and has not
    // been counted yet, comes first. A payment found in the chain may have
    // paid for it; counted afterwards, its parts would be owed a second
    // time.
    if !waiting.is_empty()
        && record
            .waiting_blocks()
            .iter()
            .any(|block| tip >= block.height.saturating_add(depth))
    {
        return reading;
    }
    for transfer in &waiting {
        if tip < transfer.height.saturating_add(depth)
            || chain.hash_at(transfer.height) != transfer.block
        {
            continue;
        }
        let id = &transfer.transfer.id;
        match record.adopt_transfer(transfer, pools_address, tip, now) {
            Err(error) => reading.said.push(format!(
                "⚠️ [POOL] Transfer {id} could not be taken into the pool's record: {error}"
            )),
            Ok(None) => {}
            Ok(Some(payment)) => {
                reading.taken_in += 1;
                let beyond = payment
                    .lines
                    .iter()
                    .fold(0i64, |sum, line| sum.saturating_add(line.beyond));
                let mut message = format!(
                    "📒 [POOL] Transfer {id}, sent from the pool's address in block #{}, was not in the pool's record and has been taken into it as payment {}: {} CVN to {} address(es).",
                    transfer.height,
                    payment.serial,
                    format_units(payment.debits()),
                    payment.lines.len()
                );
                if beyond > 0 {
                    message.push_str(&format!(
                        " {} CVN of it was more than the record said those addresses were owed.",
                        format_units(beyond)
                    ));
                }
                reading.said.push(message);
            }
        }
    }
    reading
}
