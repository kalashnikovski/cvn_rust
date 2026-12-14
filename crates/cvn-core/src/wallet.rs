//! The wallet's side of a transfer: which coins an address can spend, and
//! putting together a transfer and signing it.
//!
//! Nothing here decides what is valid. A transfer built here is checked by
//! the same rules as any other before it is handed back.

use std::collections::HashSet;

use crate::address::{
    AddressError, SHARED_SIGNERS, address_of_public_key, address_of_shared_keys,
    looks_like_address, shared_keys,
};
use crate::amount::{Amount, AmountError, MAX_AMOUNT_UNITS, add_units, format_units};
use crate::chain::Chain;
use crate::economics::TX_MAX_INPUTS;
use crate::json::{self, GoList, JsonError, Reader};
use crate::network::Network;
use crate::signature::{SigningError, public_key_of, sign};
use crate::transfer::{
    Coin, SHARED_TRANSFER_VERSION, TransferError, check_begun_shared_transfer,
    check_transfer_standalone, coin_key, transaction_id,
};
use crate::wire::{Input, Output, Transaction, read_amount};

/// One unspent coin owned by an address.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SpendableCoin {
    /// The transaction that made the coin.
    pub tx_id: String,
    /// Which of that transaction's outputs it is.
    pub index: i64,
    /// What spending the coin gives: its amount and anything a sweep has set
    /// aside on it. It is the figure a transfer must state.
    pub amount: Amount,
    /// The part of `amount` that a sweep has set aside on the coin. It is
    /// its owner's until the block named by `sweep_at`.
    pub held_units: i64,
    /// The block at whose end the sweep will next change this coin if it
    /// has not been spent by then. Nought only on a network that does not
    /// sweep, and for the coin of the first block.
    pub sweep_at: i64,
}

impl SpendableCoin {
    /// The coin as a node writes it for a wallet. What is set aside and the
    /// block of the next sweep are left out where they are nought, so a coin
    /// no sweep has touched is written as it always was.
    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"tx_id\":");
        crate::json::write_text(&mut out, &self.tx_id);
        out.push_str(&format!(
            ",\"output_index\":{},\"amount\":{}",
            self.index,
            self.amount.units()
        ));
        if self.held_units != 0 {
            out.push_str(&format!(",\"held_units\":{}", self.held_units));
        }
        if self.sweep_at != 0 {
            out.push_str(&format!(",\"sweep_at\":{}", self.sweep_at));
        }
        out.push('}');
        out
    }
}

/// A list of coins as a node writes it for a wallet.
pub fn spendable_coins_to_json(coins: &[SpendableCoin]) -> String {
    let written: Vec<String> = coins.iter().map(SpendableCoin::to_json).collect();
    format!("[{}]", written.join(","))
}

/// Reads a node's list of an address's coins, as the Go wallet's JSON
/// library reads it (`json.Unmarshal` into `[]SpendableCoin`). That
/// reader's habits hold: a name is matched whatever its capitals, a field
/// given twice is read twice, a field not known is passed over, `null` in
/// place of the list gives no coins, and an amount that is not a number in
/// plain digits gives a coin that cannot be spent.
pub fn read_spendable_coins(data: &[u8]) -> Result<Vec<SpendableCoin>, JsonError> {
    let mut reader = Reader::new(data)?;
    let mut list: GoList<SpendableCoin> = GoList::default();
    json::read_list(&mut reader, &mut list, "coins", |reader, into| {
        json::read_object(reader, "coins", |reader, name| {
            if json::names_field(name, "tx_id") {
                json::read_text(reader, &mut into.tx_id, "tx_id")
            } else if json::names_field(name, "output_index") {
                json::read_i64(reader, &mut into.index, "output_index")
            } else if json::names_field(name, "amount") {
                read_amount(reader, &mut into.amount);
                Ok(())
            } else if json::names_field(name, "held_units") {
                json::read_i64(reader, &mut into.held_units, "held_units")
            } else if json::names_field(name, "sweep_at") {
                json::read_i64(reader, &mut into.sweep_at, "sweep_at")
            } else {
                Ok(())
            }
        })
    })?;
    Ok(list.to_vec())
}

/// Why a wallet could not build a transfer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WalletError {
    #[error("invalid recipient address")]
    InvalidRecipient,
    #[error("amount must be at least {} CVN", format_units(*.0))]
    AmountTooSmall(i64),
    #[error("fee cannot be negative")]
    NegativeFee,
    #[error(transparent)]
    Address(#[from] AddressError),
    #[error(transparent)]
    Amount(#[from] AmountError),
    #[error(
        "this amount needs more than {limit} coins in one transfer; the largest {limit} add up to {} CVN, so send it in smaller parts",
        format_units(*.gathered), limit = TX_MAX_INPUTS
    )]
    NeedsTooManyCoins { gathered: i64 },
    #[error(
        "not enough coins are ready to spend: this needs {} CVN and {} CVN are ready. If you have just combined your coins or sent a transfer, your coins are tied up in it until the next block confirms it, usually within a minute or two. Your balance is not lost; try again after the next block",
        format_units(*.needed), format_units(*.ready)
    )]
    NotEnoughReady { needed: i64, ready: i64 },
    #[error(transparent)]
    Signing(#[from] SigningError),
    #[error("keys do not produce a valid signature: {0}")]
    KeysDoNotSign(TransferError),
    #[error("combining needs at least two coins")]
    CombiningNeedsTwoCoins,
    #[error("no coins were given")]
    NoCoinsGiven,
    #[error("one transfer can spend at most {max} coins", max = TX_MAX_INPUTS)]
    TooManyCoinsGiven,
    #[error("coin {0} cannot be spent")]
    CoinCannotBeSpent(String),
    #[error(
        "these coins add up to {} CVN, which is not enough to pay a fee of {} CVN and leave a coin",
        format_units(*.total), format_units(*.fee)
    )]
    NotEnoughToLeaveACoin { total: i64, fee: i64 },
    #[error("this network has no shared addresses")]
    NoSharedAddressesHere,
    #[error(
        "these are not the keys of a shared address: three public keys of 128 lower-case hex digits each, in rising order, with a bar between"
    )]
    NotSharedKeys,
    #[error("this is not a transfer from a shared address")]
    NotASharedTransfer,
    #[error("this transfer was changed after it was made; do not sign it: {0}")]
    SharedTransferChanged(TransferError),
    #[error("this key is not one of the three keys of the shared address")]
    NotOneOfTheKeys,
    #[error("this key has already signed the transfer")]
    AlreadySigned,
    #[error("nobody has signed this transfer yet; the holder who made it signs first")]
    NotBegun,
    #[error("the transfer already has the two signatures it needs")]
    AlreadyHasTwo,
    /// Why a gift could not go with a transfer (`giving.rs`).
    #[error(transparent)]
    Gift(#[from] crate::giving::GiftError),
}

/// Whether a coin is recorded with figures that can be used: an amount that
/// is nought or more, and nothing less than nought set aside.
pub fn coin_record_is_sound(coin: &Coin) -> bool {
    coin.amount.is_valid_fee() && (0..=MAX_AMOUNT_UNITS).contains(&coin.held_units)
}

impl Network {
    /// The block at whose end the sweep will next change a coin if it has
    /// not been spent by then.
    pub fn next_sweep_height(&self, coin: &Coin) -> i64 {
        if !self.sweeps() || coin.age < 1 {
            return 0;
        }
        coin.age.wrapping_add(self.economics.sweep_interval_blocks)
    }
}

impl Chain {
    /// The unspent coins of an address, largest first, leaving out any that
    /// a waiting transfer is already spending (`pending` holds their names).
    pub fn spendable_coins(&self, address: &str, pending: &HashSet<String>) -> Vec<SpendableCoin> {
        self.network().spendable_coins_among(
            self.coins().map(|(key, coin)| (key.as_str(), coin)),
            address,
            pending,
        )
    }
}

impl Network {
    /// The coins of an address among the coins given, which come in the
    /// order of their names as bytes: largest first, leaving out any that a
    /// waiting transfer is already spending (Go: `ListSpendableCoins`).
    pub fn spendable_coins_among<'a>(
        &self,
        all: impl Iterator<Item = (&'a str, &'a Coin)>,
        address: &str,
        pending: &HashSet<String>,
    ) -> Vec<SpendableCoin> {
        let address = address.trim();
        let mut coins = Vec::new();
        if address.is_empty() {
            return coins;
        }
        for (key, coin) in all {
            coins.extend(self.spendable_coin(key, coin, address, pending));
        }
        sort_spendable(&mut coins);
        coins
    }

    /// One coin as an address's wallet is told of it, if it is that
    /// address's to spend and no waiting transfer is spending it. The
    /// address is given without spaces round it.
    pub fn spendable_coin(
        &self,
        key: &str,
        coin: &Coin,
        address: &str,
        pending: &HashSet<String>,
    ) -> Option<SpendableCoin> {
        // What counts is what spending the coin gives. A coin a sweep has
        // set aside whole has an amount of nought and is still its owner's
        // to spend.
        let worth = Amount::from_units(coin.spend_units());
        if coin.recipient.trim() != address
            || !coin_record_is_sound(coin)
            || !worth.is_spendable()
            || pending.contains(key)
        {
            return None;
        }
        let (tx_id, index) = key
            .rsplit_once('_')
            .filter(|(tx_id, _)| !tx_id.is_empty())?;
        let index = index.parse::<i64>().ok()?;
        Some(SpendableCoin {
            tx_id: tx_id.to_string(),
            index,
            amount: worth,
            held_units: coin.held_units,
            sweep_at: self.next_sweep_height(coin),
        })
    }
}

/// Puts an address's coins in the order a wallet is given them: largest
/// first, and of two of one amount the one whose transaction's name comes
/// first. They must come in the order of their names as bytes.
pub fn sort_spendable(coins: &mut [SpendableCoin]) {
    coins.sort_by(|a, b| {
        b.amount
            .units()
            .cmp(&a.amount.units())
            .then_with(|| a.tx_id.cmp(&b.tx_id))
    });
}

/// Names a coin to spend and states its amount, which the sender signs.
pub fn wallet_input(coin: &SpendableCoin) -> Input {
    Input {
        source_tx_id: coin.tx_id.clone(),
        index: coin.index,
        signature: String::new(),
        amount_units: coin.amount.units(),
    }
}

/// Turns chosen inputs and outputs into a signed transfer dated `timestamp`.
#[allow(clippy::too_many_arguments)]
pub fn sign_transfer(
    network: &Network,
    private_key_hex: &str,
    public_key_hex: &str,
    sender: &str,
    inputs: Vec<Input>,
    outputs: Vec<Output>,
    fee_units: i64,
    timestamp: i64,
) -> Result<Transaction, WalletError> {
    let mut tx = Transaction {
        version: 1,
        inputs: GoList::from(inputs),
        outputs: GoList::from(outputs),
        public_key: public_key_hex.to_string(),
        timestamp,
        fee: Amount::from_units(fee_units),
        witness: sender.to_string(),
        ..Transaction::default()
    };
    tx.id = transaction_id(network, &tx);
    let (r, s) = sign(private_key_hex, &tx.id)?;
    tx.signature = format!("{r}|{s}");
    check_transfer_standalone(network, &tx).map_err(WalletError::KeysDoNotSign)?;
    Ok(tx)
}

/// Puts together and signs a transfer that pays `amount_units` to
/// `recipient` and `fee_units` to the miner, with change back to the sender.
/// The coins are taken in the order given until they cover the payment.
#[allow(clippy::too_many_arguments)]
pub fn build_signed_transfer(
    network: &Network,
    private_key_hex: &str,
    public_key_hex: &str,
    recipient: &str,
    amount_units: i64,
    fee_units: i64,
    coins: &[SpendableCoin],
    timestamp: i64,
) -> Result<Transaction, WalletError> {
    let recipient = recipient.trim();
    if !looks_like_address(recipient) {
        return Err(WalletError::InvalidRecipient);
    }
    let minimum = network.minimum_output_units();
    if amount_units < minimum {
        return Err(WalletError::AmountTooSmall(minimum));
    }
    if fee_units < 0 {
        return Err(WalletError::NegativeFee);
    }
    let sender = address_of_public_key(public_key_hex)?;
    let (inputs, outputs, fee_units) =
        choose_payment(network, &sender, recipient, amount_units, fee_units, coins)?;
    sign_transfer(
        network,
        private_key_hex,
        public_key_hex,
        &sender,
        inputs,
        outputs,
        fee_units,
        timestamp,
    )
}

/// The coins a payment spends and what it pays, with change back to the
/// sender: the coins are taken in the order given until they cover the
/// payment. Returns the fee too, which takes in any change too small to be
/// a coin. The recipient, the amount and the fee have been looked at.
fn choose_payment(
    network: &Network,
    sender: &str,
    recipient: &str,
    amount_units: i64,
    fee_units: i64,
    coins: &[SpendableCoin],
) -> Result<(Vec<Input>, Vec<Output>, i64), WalletError> {
    let minimum = network.minimum_output_units();
    let needed = add_units(amount_units, fee_units)?;
    let mut inputs = Vec::new();
    let mut gathered = 0i64;
    for coin in coins {
        if inputs.len() >= TX_MAX_INPUTS {
            break;
        }
        if !coin.amount.is_spendable() {
            continue;
        }
        inputs.push(wallet_input(coin));
        gathered = gathered.wrapping_add(coin.amount.units());
        if gathered >= needed {
            break;
        }
    }
    if gathered < needed {
        return Err(if inputs.len() >= TX_MAX_INPUTS {
            WalletError::NeedsTooManyCoins { gathered }
        } else {
            WalletError::NotEnoughReady {
                needed,
                ready: gathered,
            }
        });
    }
    let mut outputs = vec![Output {
        recipient: recipient.to_string(),
        amount: Amount::from_units(amount_units),
    }];
    let mut fee_units = fee_units;
    // Change too small to be a coin is left for the miner as part of the
    // fee, so the wallet never builds a transfer the network would refuse.
    let change = gathered - needed;
    if change >= minimum {
        outputs.push(Output {
            recipient: sender.to_string(),
            amount: Amount::from_units(change),
        });
    } else {
        fee_units += change;
    }
    Ok((inputs, outputs, fee_units))
}

/// Puts together a transfer from the address three keys share: it pays
/// `amount_units` to `recipient` and `fee_units` to the miner, with change
/// back to the shared address. It has its identifier and no signature yet;
/// two of the three keys sign it, one after the other
/// ([`sign_shared_transfer`]). `keys_text` is the three public keys as the
/// address is made from them (`address::shared_keys_text`).
pub fn build_shared_transfer(
    network: &Network,
    keys_text: &str,
    recipient: &str,
    amount_units: i64,
    fee_units: i64,
    coins: &[SpendableCoin],
    timestamp: i64,
) -> Result<Transaction, WalletError> {
    if network.shared_addresses_from.is_none() {
        return Err(WalletError::NoSharedAddressesHere);
    }
    let recipient = recipient.trim();
    if !looks_like_address(recipient) {
        return Err(WalletError::InvalidRecipient);
    }
    if amount_units < network.minimum_output_units() {
        return Err(WalletError::AmountTooSmall(network.minimum_output_units()));
    }
    if fee_units < 0 {
        return Err(WalletError::NegativeFee);
    }
    let sender = address_of_shared_keys(keys_text).ok_or(WalletError::NotSharedKeys)?;
    let (inputs, outputs, fee_units) =
        choose_payment(network, &sender, recipient, amount_units, fee_units, coins)?;
    start_shared_transfer(network, keys_text, inputs, outputs, fee_units, timestamp)
}

/// Turns chosen inputs and outputs into a transfer from the address three
/// keys share, dated `timestamp`, with its identifier and no signature
/// yet. Nothing is looked at but the keys: the rules look at the rest
/// when the second signature is added.
pub fn start_shared_transfer(
    network: &Network,
    keys_text: &str,
    inputs: Vec<Input>,
    outputs: Vec<Output>,
    fee_units: i64,
    timestamp: i64,
) -> Result<Transaction, WalletError> {
    if network.shared_addresses_from.is_none() {
        return Err(WalletError::NoSharedAddressesHere);
    }
    let sender = address_of_shared_keys(keys_text).ok_or(WalletError::NotSharedKeys)?;
    let mut tx = Transaction {
        version: SHARED_TRANSFER_VERSION,
        inputs: GoList::from(inputs),
        outputs: GoList::from(outputs),
        public_key: keys_text.to_string(),
        timestamp,
        fee: Amount::from_units(fee_units),
        witness: sender,
        // Three places, all empty.
        signature: ",,".to_string(),
        ..Transaction::default()
    };
    tx.id = transaction_id(network, &tx);
    Ok(tx)
}

/// How many of its keys have signed a transfer from a shared address, or
/// nothing if its signatures are not written in three places.
pub fn shared_signatures_made(tx: &Transaction) -> Option<usize> {
    if tx.version != SHARED_TRANSFER_VERSION {
        return None;
    }
    // Three places and no more, counted as they are read: no list is made
    // of a text that may be nothing but commas.
    let mut places = tx.signature.split(',');
    let mut made = 0;
    for _ in 0..crate::address::SHARED_KEYS {
        if !places.next()?.is_empty() {
            made += 1;
        }
    }
    places.next().is_none().then_some(made)
}

/// Adds one key's signature to a transfer from a shared address, in that
/// key's place.
///
/// The transfer is looked at first: its sender must be the address its
/// three keys make and its identifier must be its own, so that what the
/// holder of the key was shown (who is paid, how much, from which coins)
/// is what the key signs. With the first signature it is checked as a
/// begun transfer is ([`check_begun_shared_transfer`]); with the second
/// it is complete, and is checked by the rules as any other before it is
/// handed back.
pub fn sign_shared_transfer(
    network: &Network,
    tx: &Transaction,
    private_key_hex: &str,
) -> Result<Transaction, WalletError> {
    if network.shared_addresses_from.is_none() {
        return Err(WalletError::NoSharedAddressesHere);
    }
    let made = shared_signatures_made(tx).ok_or(WalletError::NotASharedTransfer)?;
    let keys = shared_keys(&tx.public_key).ok_or(WalletError::NotASharedTransfer)?;
    if address_of_shared_keys(&tx.public_key).as_deref() != Some(tx.witness.as_str()) {
        return Err(WalletError::SharedTransferChanged(
            TransferError::SenderField,
        ));
    }
    if tx.id != transaction_id(network, tx) {
        return Err(WalletError::SharedTransferChanged(
            TransferError::IdMismatch,
        ));
    }
    let own = public_key_of(private_key_hex)?;
    let place = keys
        .iter()
        .position(|key| *key == own)
        .ok_or(WalletError::NotOneOfTheKeys)?;
    let mut places: Vec<String> = tx.signature.split(',').map(str::to_string).collect();
    if !places[place].is_empty() {
        return Err(WalletError::AlreadySigned);
    }
    if made >= SHARED_SIGNERS {
        return Err(WalletError::AlreadyHasTwo);
    }
    let (r, s) = sign(private_key_hex, &tx.id)?;
    places[place] = format!("{r}|{s}");
    let mut signed = tx.clone();
    signed.signature = places.join(",");
    if made + 1 == SHARED_SIGNERS {
        check_transfer_standalone(network, &signed).map_err(WalletError::KeysDoNotSign)?;
    } else {
        // The first signature is given to nothing a node would not take
        // either, as far as can be told without the coins (the third
        // round of outside review, part R10, F-06).
        check_begun_shared_transfer(network, &signed).map_err(WalletError::KeysDoNotSign)?;
    }
    Ok(signed)
}

/// Builds one transfer that spends every coin given and pays their total,
/// less the fee, back to the owner as a single coin. It needs two coins at
/// least.
pub fn build_signed_combine(
    network: &Network,
    private_key_hex: &str,
    public_key_hex: &str,
    fee_units: i64,
    coins: &[SpendableCoin],
    timestamp: i64,
) -> Result<Transaction, WalletError> {
    if coins.len() < 2 {
        return Err(WalletError::CombiningNeedsTwoCoins);
    }
    build_transfer_to_self(
        network,
        private_key_hex,
        public_key_hex,
        fee_units,
        coins,
        timestamp,
    )
}

/// Builds one transfer that spends every coin given and pays their total,
/// less the fee, back to the owner as a single new coin. One coin is enough.
/// A coin made this way has a new date, and anything a sweep had set aside
/// on the coins spent is its owner's again.
pub fn build_signed_renewal(
    network: &Network,
    private_key_hex: &str,
    public_key_hex: &str,
    fee_units: i64,
    coins: &[SpendableCoin],
    timestamp: i64,
) -> Result<Transaction, WalletError> {
    build_transfer_to_self(
        network,
        private_key_hex,
        public_key_hex,
        fee_units,
        coins,
        timestamp,
    )
}

/// Builds one transfer that spends every coin given and pays their total,
/// less the fee, back to the owner's own address as one coin. Combining and
/// renewing are both this.
fn build_transfer_to_self(
    network: &Network,
    private_key_hex: &str,
    public_key_hex: &str,
    fee_units: i64,
    coins: &[SpendableCoin],
    timestamp: i64,
) -> Result<Transaction, WalletError> {
    let owner = address_of_public_key(public_key_hex)?;
    let (inputs, outputs) = to_self(network, &owner, fee_units, coins)?;
    sign_transfer(
        network,
        private_key_hex,
        public_key_hex,
        &owner,
        inputs,
        outputs,
        fee_units,
        timestamp,
    )
}

/// The inputs and the one output of a transfer that spends every coin given
/// and pays their total, less the fee, back to `owner` as one coin.
fn to_self(
    network: &Network,
    owner: &str,
    fee_units: i64,
    coins: &[SpendableCoin],
) -> Result<(Vec<Input>, Vec<Output>), WalletError> {
    if coins.is_empty() {
        return Err(WalletError::NoCoinsGiven);
    }
    if coins.len() > TX_MAX_INPUTS {
        return Err(WalletError::TooManyCoinsGiven);
    }
    if fee_units < 0 {
        return Err(WalletError::NegativeFee);
    }
    let mut inputs = Vec::with_capacity(coins.len());
    let mut total = 0i64;
    for coin in coins {
        if !coin.amount.is_spendable() {
            return Err(WalletError::CoinCannotBeSpent(coin_key(
                &coin.tx_id,
                coin.index,
            )));
        }
        total = add_units(total, coin.amount.units())?;
        inputs.push(wallet_input(coin));
    }
    let left = total.wrapping_sub(fee_units);
    if left < network.minimum_output_units() {
        return Err(WalletError::NotEnoughToLeaveACoin {
            total,
            fee: fee_units,
        });
    }
    let outputs = vec![Output {
        recipient: owner.to_string(),
        amount: Amount::from_units(left),
    }];
    Ok((inputs, outputs))
}

/// Puts together a transfer that spends every coin given of the address
/// three keys share and pays their total, less the fee, back to that
/// address as one coin. It needs two coins at least. It has its identifier
/// and no signature yet, as [`build_shared_transfer`] leaves one.
pub fn build_shared_combine(
    network: &Network,
    keys_text: &str,
    fee_units: i64,
    coins: &[SpendableCoin],
    timestamp: i64,
) -> Result<Transaction, WalletError> {
    if coins.len() < 2 {
        return Err(WalletError::CombiningNeedsTwoCoins);
    }
    build_shared_renewal(network, keys_text, fee_units, coins, timestamp)
}

/// Puts together a transfer that spends every coin given of the address
/// three keys share and pays their total, less the fee, back to that
/// address as one new coin, with a new date. One coin is enough. It has
/// its identifier and no signature yet.
pub fn build_shared_renewal(
    network: &Network,
    keys_text: &str,
    fee_units: i64,
    coins: &[SpendableCoin],
    timestamp: i64,
) -> Result<Transaction, WalletError> {
    if network.shared_addresses_from.is_none() {
        return Err(WalletError::NoSharedAddressesHere);
    }
    let owner = address_of_shared_keys(keys_text).ok_or(WalletError::NotSharedKeys)?;
    let (inputs, outputs) = to_self(network, &owner, fee_units, coins)?;
    start_shared_transfer(network, keys_text, inputs, outputs, fee_units, timestamp)
}
