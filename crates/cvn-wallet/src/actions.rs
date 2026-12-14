//! What a wallet does with a key: send, give, combine and renew.
//!
//! Each action asks a node for the sender's coins, builds and signs what is
//! to be sent, and hands it to that same node. Which coins are chosen and
//! how a transfer is put together are in `cvn-core`; nothing here decides
//! what is valid.

use cvn_core::address::shared_keys;
use cvn_core::address::{
    AddressError, address_form_description, address_of_public_key, address_of_shared_keys,
    looks_like_address,
};
use cvn_core::amount::{format_units, quoted};
use cvn_core::choosing::{
    COMBINE_MAX_TRANSFERS, RENEW_HORIZON_BLOCKS, RENEW_URGENT_BLOCKS, describe_blocks_away,
    earliest_sweep_block, plan_combine, plan_renewal,
};
use cvn_core::giving::{build_shared_transfer_with_gift, build_signed_transfer_with_gift};
use cvn_core::network::Network;
use cvn_core::renewals::RenewalWaiting;
use cvn_core::transfer::{TransferError, check_begun_shared_transfer};
use cvn_core::wallet::{
    SpendableCoin, WalletError, build_shared_combine, build_shared_renewal, build_shared_transfer,
    build_signed_combine, build_signed_renewal, build_signed_transfer, shared_signatures_made,
    sign_shared_transfer,
};
use cvn_core::wire::{Transaction, decode_transfer_from_peer};

use crate::nodes::{Nodes, NodesError};
use crate::record::RenewalRecord;

/// Why an action sent nothing, or stopped part-way.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ActionError {
    /// The rules let coins be sent to any text at all, and coins sent to
    /// something that is not a wallet address are gone for good. A wallet
    /// does not let its user do that by accident.
    #[error(
        "{} is not a CVN wallet address on this network. An address is {}. Check it against the one you were given, character by character. Nothing was sent",
        quoted(.0),
        address_form_description()
    )]
    NotAnAddress(String),
    #[error(transparent)]
    Address(#[from] AddressError),
    #[error(transparent)]
    Nodes(#[from] NodesError),
    #[error(transparent)]
    Wallet(#[from] WalletError),
    #[error("this wallet holds {0} coin(s) ready to spend, so there is nothing to combine")]
    NothingToCombine(usize),
    #[error("this wallet holds no coin with a sweep date, so there is nothing to renew")]
    NoCoinWithADate,
    #[error(
        "no node could say what the newest block is, so the wallet cannot tell which coins are near their date"
    )]
    HeightNotKnown,
    #[error(
        "no coin of this wallet is within a year of its date: the earliest is the end of block #{earliest}, {} away. Nothing needs renewing yet",
        describe_blocks_away(earliest.wrapping_sub(*tip))
    )]
    NothingDueYet { earliest: i64, tip: i64 },
    #[error("no renewal of this wallet is waiting to be sent again")]
    NoRenewalWaiting,
}

/// Why what a holder handed over is not a transfer to add a second
/// signature to.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BegunError {
    #[error("that does not hold a transfer")]
    NotATransfer,
    #[error(
        "that is not a transfer from a shared address with one signature, made for this network, or it was changed after it was signed. Do not sign it. Ask the holder who began it for it again"
    )]
    NotAsSigned,
    #[error(
        "that transfer does not add up: what it says its coins give is not what it pays and its fee together, so no node would take it and the fee it shows is not the one that would be taken. Do not sign it. Ask the holder who began it for it again"
    )]
    DoesNotAddUp,
}

/// The longest text taken for a transfer a holder began. One of the most
/// coins and payments a transfer can have is well under it.
pub const BEGUN_TRANSFER_MAX_BYTES: usize = 256 * 1024;

/// Reads a transfer one holder of a shared address began and signed, as
/// they handed it over. It is given back only if it is what that holder
/// signed: one signature in its place, the sender the address its three
/// keys make, and the identifier the transfer's own on this network. So
/// what a second holder is shown of it is what their key will sign.
pub fn begun_shared_transfer(network: &Network, data: &[u8]) -> Result<Transaction, BegunError> {
    if data.len() > BEGUN_TRANSFER_MAX_BYTES {
        return Err(BegunError::NotATransfer);
    }
    let begun = decode_transfer_from_peer(data).map_err(|_| BegunError::NotATransfer)?;
    // Everything a node would look at that needs no coins, with the one
    // signature by the key of its place: checked here, before the second
    // holder is asked for a key or a password, and not only when the
    // second signature is added (the third round of outside review, part
    // R10, F-01).
    match check_begun_shared_transfer(network, &begun) {
        Ok(_) => {}
        Err(
            TransferError::PaysOutMore { .. }
            | TransferError::FeeMismatch { .. }
            | TransferError::Amount(_),
        ) => return Err(BegunError::DoesNotAddUp),
        Err(_) => return Err(BegunError::NotAsSigned),
    }
    Ok(begun)
}

/// What a transfer from a shared address pays, line by line, for the
/// holder who is asked to sign it second.
pub fn describe_shared_transfer(begun: &Transaction) -> Vec<String> {
    let sender = &begun.witness;
    let mut lines = vec![format!("From:   {sender} (shared)")];
    let mut paid = 0i64;
    // Combining and renewing pay nobody: every coin spent comes back to
    // the shared address as one.
    let to_itself = begun
        .outputs
        .iter()
        .all(|output| &output.recipient == sender);
    for output in begun.outputs.iter() {
        let units = output.amount.units();
        paid = paid.wrapping_add(units);
        if to_itself {
            lines.push(format!(
                "Pays nobody: {} CVN comes back to the shared address as one new coin",
                format_units(units)
            ));
        } else if &output.recipient == sender {
            lines.push(format!(
                "Change: {} CVN back to the shared address",
                format_units(units)
            ));
        } else {
            lines.push(format!("To:     {}", output.recipient));
            lines.push(format!("Amount: {} CVN", format_units(units)));
        }
    }
    lines.push(format!("Fee:    {} CVN", format_units(begun.fee.units())));
    lines.push(format!(
        "In all: {} CVN, from {} coin(s) of the shared address",
        format_units(paid.wrapping_add(begun.fee.units())),
        begun.inputs.len()
    ));
    lines.push(format!("Transfer ID: {}", begun.id));
    // Which of the three keys began it, and all three, so that a holder
    // can see they are the keys the address was made from.
    if let Some(keys) = shared_keys(&begun.public_key) {
        for (place, signature) in begun.signature.split(',').enumerate() {
            if !signature.is_empty() {
                lines.push(format!(
                    "Signed so far: key {} of {}",
                    place + 1,
                    keys.len()
                ));
            }
        }
        for (place, key) in keys.iter().enumerate() {
            lines.push(format!("Key {}: {key}", place + 1));
        }
    }
    lines
}

/// The name of the file a begun transfer is written to.
pub fn shared_transfer_file_name(begun: &Transaction) -> String {
    let short: String = begun
        .id
        .trim_start_matches("TX_")
        .chars()
        .take(12)
        .collect();
    format!("shared_transfer_{short}.json")
}

/// What a combine action did.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CombineResult {
    pub address: String,
    pub coins_before: usize,
    pub coins_combined: usize,
    pub transfers: Vec<Transaction>,
}

impl CombineResult {
    /// How many coins the wallet holds once the transfers confirm.
    pub fn coins_after(&self) -> usize {
        self.coins_before - self.coins_combined + self.transfers.len()
    }

    /// One sentence for the person using the wallet.
    pub fn summary(&self) -> String {
        let transfers = self.transfers.len();
        let mut text = format!(
            "Combined {} coins into {transfers} with {transfers} transfer(s) to {}. The wallet will hold {} coin(s) once they confirm in the next blocks. Wait for that before sending: until then these coins are not ready to spend.",
            self.coins_combined,
            self.address,
            self.coins_after()
        );
        if self.coins_after() > transfers && transfers == COMBINE_MAX_TRANSFERS {
            text.push_str(" Run it again after that to combine the rest.");
        } else if transfers > 1 {
            text.push_str(" Run it once more after that to merge those into one.");
        }
        text
    }
}

/// What a renew action did.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RenewResult {
    pub address: String,
    /// Spendable coins in the wallet before.
    pub coins_held: usize,
    /// Coins sent back to their own address.
    pub coins_renewed: usize,
    /// The earliest sweep block among the wallet's coins before (nought if
    /// none).
    pub earliest_due: i64,
    pub transfers: Vec<Transaction>,
    /// Set when the transfers were sent but the wallet could not write its
    /// note of them. The renewal itself is not affected.
    pub note_problem: Option<String>,
    /// True when this was the second try of a renewal that had not gone
    /// through, and not an ordinary renewal.
    pub sent_again: bool,
    /// How much of what the renewed coins gave had been set aside on them
    /// by a sweep. Once the renewal confirms, it is part of the new coins.
    pub taken_back_units: i64,
    /// True when a coin was sent for renewal with no fee less than two days
    /// before its date.
    pub close_to_date: bool,
}

impl RenewResult {
    /// One sentence for the person using the wallet. `record_path` is where
    /// the wallet keeps its notes of renewals.
    pub fn summary(&self, record_path: &str) -> String {
        let mut text = format!(
            "Renewed {} coin(s) with {} transfer(s) to {}. Once they confirm in the next blocks each is a new coin with a new seven-year count. Wait for that before sending: until then these coins are not ready to spend.",
            self.coins_renewed,
            self.transfers.len(),
            self.address
        );
        if self.taken_back_units > 0 {
            text.push_str(&format!(
                " The new coins then hold the {} CVN that had been set aside on the old ones at a seven-year date.",
                format_units(self.taken_back_units)
            ));
        }
        if self.close_to_date {
            text.push_str(" One of these coins is less than two days from its date, and a transfer with no fee waits its turn when blocks are full. Look again in a few hours: if it has not confirmed, renew again with a small fee.");
        }
        if self.transfers.len() == COMBINE_MAX_TRANSFERS {
            text.push_str(" There may be more to renew: run it again after that.");
        }
        if self.sent_again {
            text.push_str(" Only the renewal that had not gone through was sent again. If other coins are near their date, renew once more for those.");
        }
        if let Some(problem) = &self.note_problem {
            text.push_str(&format!(
                " (The wallet could not write its note of this renewal in {record_path}: {problem}. The renewal is not affected; the wallet will only be unable to remind you if it does not go through.)"
            ));
        }
        text
    }
}

/// A wallet at work: its network, the nodes it asks, its record of
/// renewals and its clock.
pub struct Wallet<'a> {
    pub network: &'a Network,
    pub nodes: Nodes<'a>,
    pub record: RenewalRecord,
    /// The moment, in seconds since 1970.
    pub now: &'a dyn Fn() -> i64,
}

impl Wallet<'_> {
    /// Builds, signs and hands in a transfer in one step (Go:
    /// `SendTransferFromWallet`).
    pub fn send_transfer(
        &self,
        private_key_hex: &str,
        public_key_hex: &str,
        recipient: &str,
        amount_units: i64,
        fee_units: i64,
    ) -> Result<Transaction, ActionError> {
        self.send(
            private_key_hex,
            public_key_hex,
            recipient,
            amount_units,
            None,
            fee_units,
        )
    }

    /// Fetches the sender's coins from a node, builds a transfer with a
    /// gift, signs it and hands it to that node (Go:
    /// `SendTransferWithGiftFromWallet`).
    #[allow(clippy::too_many_arguments)]
    pub fn send_transfer_with_gift(
        &self,
        private_key_hex: &str,
        public_key_hex: &str,
        recipient: &str,
        amount_units: i64,
        gift_to: &str,
        gift_units: i64,
        fee_units: i64,
    ) -> Result<Transaction, ActionError> {
        self.send(
            private_key_hex,
            public_key_hex,
            recipient,
            amount_units,
            Some((gift_to, gift_units)),
            fee_units,
        )
    }

    fn send(
        &self,
        private_key_hex: &str,
        public_key_hex: &str,
        recipient: &str,
        amount_units: i64,
        gift: Option<(&str, i64)>,
        fee_units: i64,
    ) -> Result<Transaction, ActionError> {
        let (private_key_hex, public_key_hex) = (private_key_hex.trim(), public_key_hex.trim());
        let recipient = recipient.trim();
        if !looks_like_address(recipient) {
            return Err(ActionError::NotAnAddress(recipient.to_string()));
        }
        let sender = address_of_public_key(public_key_hex)?;
        let (coins, gateway) = self.nodes.spendable_coins(&sender)?;
        let now = (self.now)();
        let transfer = match gift {
            None => build_signed_transfer(
                self.network,
                private_key_hex,
                public_key_hex,
                recipient,
                amount_units,
                fee_units,
                &coins,
                now,
            )?,
            Some((gift_to, gift_units)) => build_signed_transfer_with_gift(
                self.network,
                private_key_hex,
                public_key_hex,
                recipient,
                amount_units,
                gift_to,
                gift_units,
                fee_units,
                &coins,
                now,
            )?,
        };
        self.nodes.submit(&gateway, &transfer)?;
        Ok(transfer)
    }

    /// Begins a transfer from an address three keys share: asks a node for
    /// the address's coins, puts the transfer together and signs it with
    /// one of the three keys. Nothing is sent. What comes back has one of
    /// the two signatures it needs, and goes to the holder of another of
    /// the keys ([`Wallet::complete_shared_transfer`]). `keys_text` is the
    /// three public keys as the address is made from them.
    pub fn start_shared_transfer(
        &self,
        private_key_hex: &str,
        keys_text: &str,
        recipient: &str,
        amount_units: i64,
        fee_units: i64,
    ) -> Result<Transaction, ActionError> {
        let recipient = recipient.trim();
        if !looks_like_address(recipient) {
            return Err(ActionError::NotAnAddress(recipient.to_string()));
        }
        let keys_text = keys_text.trim();
        let sender = address_of_shared_keys(keys_text).ok_or(WalletError::NotSharedKeys)?;
        let (coins, _) = self.nodes.spendable_coins(&sender)?;
        let transfer = build_shared_transfer(
            self.network,
            keys_text,
            recipient,
            amount_units,
            fee_units,
            &coins,
            (self.now)(),
        )?;
        Ok(sign_shared_transfer(
            self.network,
            &transfer,
            private_key_hex.trim(),
        )?)
    }

    /// Adds the second signature to a transfer another holder began, and
    /// hands it to a node. The holder of this key must have been shown
    /// what the transfer pays and to whom before this is called: the
    /// signature is their agreement to it.
    pub fn complete_shared_transfer(
        &self,
        private_key_hex: &str,
        begun: &Transaction,
    ) -> Result<Transaction, ActionError> {
        // One that nobody has signed would leave here with one signature,
        // and no node takes that.
        if shared_signatures_made(begun) == Some(0) {
            return Err(WalletError::NotBegun.into());
        }
        let transfer = sign_shared_transfer(self.network, begun, private_key_hex.trim())?;
        // No list of coins is asked for: the coins were chosen by the
        // holder who began it.
        self.nodes.submit_to_any(&transfer)?;
        // One that pays the address its own coins back is a renewal (or a
        // combining, which renews too). The wallet that sent it notes it,
        // so that it can say so if no miner has taken it some days later
        // ([`Wallet::start_shared_renewal_again`]). The transfer is sent
        // whether or not the note could be written: the note is only for
        // that reminder.
        let sender = &transfer.witness;
        if (transfer.outputs.iter()).all(|output| &output.recipient == sender) {
            let _ = self.record.note_sent(
                sender,
                std::slice::from_ref(&transfer),
                transfer.fee.units(),
                (self.now)(),
            );
        }
        Ok(transfer)
    }

    /// Begins a transfer from an address three keys share that also gives
    /// to another address, in addition to the amount. As
    /// [`Wallet::start_shared_transfer`]: signed with one key, and nothing
    /// is sent.
    #[allow(clippy::too_many_arguments)]
    pub fn start_shared_transfer_with_gift(
        &self,
        private_key_hex: &str,
        keys_text: &str,
        recipient: &str,
        amount_units: i64,
        gift_to: &str,
        gift_units: i64,
        fee_units: i64,
    ) -> Result<Transaction, ActionError> {
        let recipient = recipient.trim();
        if !looks_like_address(recipient) {
            return Err(ActionError::NotAnAddress(recipient.to_string()));
        }
        let keys_text = keys_text.trim();
        let sender = address_of_shared_keys(keys_text).ok_or(WalletError::NotSharedKeys)?;
        let (coins, _) = self.nodes.spendable_coins(&sender)?;
        let transfer = build_shared_transfer_with_gift(
            self.network,
            keys_text,
            recipient,
            amount_units,
            gift_to,
            gift_units,
            fee_units,
            &coins,
            (self.now)(),
        )?;
        Ok(sign_shared_transfer(
            self.network,
            &transfer,
            private_key_hex.trim(),
        )?)
    }

    /// The renewals of a shared address's coins that this wallet sent at
    /// least three days ago and whose coins a node still lists unspent.
    /// Only the wallet that sent a renewal has a note of it: the holder
    /// who began it has none.
    pub fn shared_renewal_waiting(&self, keys_text: &str) -> Result<RenewalWaiting, ActionError> {
        let owner = address_of_shared_keys(keys_text.trim()).ok_or(WalletError::NotSharedKeys)?;
        let (coins, _) = self.nodes.spendable_coins(&owner)?;
        Ok(self.record.not_gone_through(&owner, &coins, (self.now)()))
    }

    /// Begins again, with a fee, a renewal of a shared address's coins
    /// that has not gone through after three days. `fee_units` nought or
    /// less means the fee the wallet proposes. It spends the coins of
    /// those renewals that are still unspent, soonest date first and 200
    /// at most, and is signed with one key: nothing is sent, and it goes
    /// to another holder as any transfer from the address does. It fails
    /// if no such renewal is waiting.
    pub fn start_shared_renewal_again(
        &self,
        private_key_hex: &str,
        keys_text: &str,
        fee_units: i64,
    ) -> Result<Transaction, ActionError> {
        let keys_text = keys_text.trim();
        if self.network.shared_addresses_from.is_none() {
            return Err(WalletError::NoSharedAddressesHere.into());
        }
        let waiting = self.shared_renewal_waiting(keys_text)?;
        self.start_shared_renewal_again_of(private_key_hex, keys_text, fee_units, &waiting)
    }

    /// [`Wallet::start_shared_renewal_again`], of the renewals a node has
    /// already been asked about ([`Wallet::shared_renewal_waiting`]). A
    /// wallet that showed a holder what waits, and was told to begin it
    /// again, signs that: it does not ask the node a second time, for a
    /// node may say something else then (the third round of outside
    /// review, part R10, F-05).
    pub fn start_shared_renewal_again_of(
        &self,
        private_key_hex: &str,
        keys_text: &str,
        fee_units: i64,
        waiting: &RenewalWaiting,
    ) -> Result<Transaction, ActionError> {
        let keys_text = keys_text.trim();
        if self.network.shared_addresses_from.is_none() {
            return Err(WalletError::NoSharedAddressesHere.into());
        }
        let group = (plan_renewal(&waiting.coins, 0, 0).into_iter().next())
            .ok_or(ActionError::NoRenewalWaiting)?;
        let fee_units = if fee_units <= 0 {
            waiting.proposed_fee_units()
        } else {
            fee_units
        };
        let transfer =
            build_shared_renewal(self.network, keys_text, fee_units, &group, (self.now)())?;
        Ok(sign_shared_transfer(
            self.network,
            &transfer,
            private_key_hex.trim(),
        )?)
    }

    /// Begins combining the coins of an address three keys share: asks a
    /// node for its coins, puts the smallest of them (200 at most) into
    /// one transfer that pays them back to the address as one coin, and
    /// signs it with one of the three keys. Nothing is sent: it goes to
    /// the holder of another of the keys, as any transfer from a shared
    /// address does ([`Wallet::complete_shared_transfer`]). One transfer a
    /// time, since each must go to a second holder; where more coins are
    /// left it is done again once this one is in a block.
    pub fn start_shared_combine(
        &self,
        private_key_hex: &str,
        keys_text: &str,
        fee_units: i64,
    ) -> Result<Transaction, ActionError> {
        let keys_text = keys_text.trim();
        let owner = address_of_shared_keys(keys_text).ok_or(WalletError::NotSharedKeys)?;
        if self.network.shared_addresses_from.is_none() {
            return Err(WalletError::NoSharedAddressesHere.into());
        }
        let (coins, _) = self.nodes.spendable_coins(&owner)?;
        let group = (plan_combine(&coins).into_iter().next())
            .ok_or(ActionError::NothingToCombine(coins.len()))?;
        let transfer =
            build_shared_combine(self.network, keys_text, fee_units, &group, (self.now)())?;
        Ok(sign_shared_transfer(
            self.network,
            &transfer,
            private_key_hex.trim(),
        )?)
    }

    /// Begins renewing the coins of an address three keys share: those
    /// whose date is within a year (every coin with a date, if
    /// `everything` is true), soonest first and 200 at most, go into one
    /// transfer that pays them back to the address as one new coin, signed
    /// with one of the three keys. Nothing is sent, and the coins are
    /// renewed only once a second holder has signed it and it is in a
    /// block. No note is kept here: the wallet that sends it keeps one
    /// ([`Wallet::complete_shared_transfer`]).
    pub fn start_shared_renewal(
        &self,
        private_key_hex: &str,
        keys_text: &str,
        fee_units: i64,
        everything: bool,
    ) -> Result<Transaction, ActionError> {
        let keys_text = keys_text.trim();
        let owner = address_of_shared_keys(keys_text).ok_or(WalletError::NotSharedKeys)?;
        if self.network.shared_addresses_from.is_none() {
            return Err(WalletError::NoSharedAddressesHere.into());
        }
        let (coins, _) = self.nodes.spendable_coins(&owner)?;
        let earliest = earliest_sweep_block(&coins);
        if earliest == 0 {
            return Err(ActionError::NoCoinWithADate);
        }
        let (tip, horizon) = if everything {
            (0, 0)
        } else {
            let tip = (self.nodes.chain_height()).ok_or(ActionError::HeightNotKnown)?;
            (tip, RENEW_HORIZON_BLOCKS)
        };
        let group = (plan_renewal(&coins, tip, horizon).into_iter().next())
            .ok_or(ActionError::NothingDueYet { earliest, tip })?;
        let transfer =
            build_shared_renewal(self.network, keys_text, fee_units, &group, (self.now)())?;
        Ok(sign_shared_transfer(
            self.network,
            &transfer,
            private_key_hex.trim(),
        )?)
    }

    /// Fetches a wallet's coins from a node, combines them in groups and
    /// hands each group's transfer in. `fee_units` is paid for each
    /// transfer. If a transfer is refused part-way, the result lists the
    /// ones already sent (Go: `CombineCoinsFromWallet`).
    pub fn combine_coins(
        &self,
        private_key_hex: &str,
        public_key_hex: &str,
        fee_units: i64,
    ) -> (CombineResult, Result<(), ActionError>) {
        let (private_key_hex, public_key_hex) = (private_key_hex.trim(), public_key_hex.trim());
        let owner = match address_of_public_key(public_key_hex) {
            Ok(owner) => owner,
            Err(why) => return (CombineResult::default(), Err(why.into())),
        };
        let (coins, gateway) = match self.nodes.spendable_coins(&owner) {
            Ok(answered) => answered,
            Err(why) => return (CombineResult::default(), Err(why.into())),
        };
        self.combine_coins_of(private_key_hex, public_key_hex, fee_units, &coins, &gateway)
    }

    /// Combines coins a node has already been asked for, and hands each
    /// group's transfer to that node. A wallet that showed its owner what
    /// combining these coins would do, and was told yes, combines these
    /// coins: it does not ask the node again, for a node may say something
    /// else the second time.
    pub fn combine_coins_of(
        &self,
        private_key_hex: &str,
        public_key_hex: &str,
        fee_units: i64,
        coins: &[SpendableCoin],
        gateway: &str,
    ) -> (CombineResult, Result<(), ActionError>) {
        let (private_key_hex, public_key_hex) = (private_key_hex.trim(), public_key_hex.trim());
        let owner = match address_of_public_key(public_key_hex) {
            Ok(owner) => owner,
            Err(why) => return (CombineResult::default(), Err(why.into())),
        };
        let mut result = CombineResult {
            address: owner,
            coins_before: coins.len(),
            ..CombineResult::default()
        };
        let groups = plan_combine(coins);
        if groups.is_empty() {
            return (result, Err(ActionError::NothingToCombine(coins.len())));
        }
        for group in groups {
            let sent = build_signed_combine(
                self.network,
                private_key_hex,
                public_key_hex,
                fee_units,
                &group,
                (self.now)(),
            )
            .map_err(ActionError::from)
            .and_then(|transfer| {
                self.nodes.submit(gateway, &transfer)?;
                Ok(transfer)
            });
            match sent {
                Ok(transfer) => {
                    result.transfers.push(transfer);
                    result.coins_combined += group.len();
                }
                Err(why) => return (result, Err(why)),
            }
        }
        (result, Ok(()))
    }

    /// Fetches a wallet's coins from a node and sends those whose sweep
    /// date is within a year back to their own address (every coin, if
    /// `everything` is true). `fee_units` is paid for each transfer. If a
    /// transfer is refused part-way, the result lists the ones already sent
    /// (Go: `RenewCoinsFromWallet`).
    pub fn renew_coins(
        &self,
        private_key_hex: &str,
        public_key_hex: &str,
        fee_units: i64,
        everything: bool,
    ) -> (RenewResult, Result<(), ActionError>) {
        let (private_key_hex, public_key_hex) = (private_key_hex.trim(), public_key_hex.trim());
        let owner = match address_of_public_key(public_key_hex) {
            Ok(owner) => owner,
            Err(why) => return (RenewResult::default(), Err(why.into())),
        };
        let (coins, gateway) = match self.nodes.spendable_coins(&owner) {
            Ok(answered) => answered,
            Err(why) => return (RenewResult::default(), Err(why.into())),
        };
        // The newest block is asked for only where there is a coin with a
        // date, as it always was.
        let height = if earliest_sweep_block(&coins) == 0 {
            None
        } else {
            self.nodes.chain_height()
        };
        self.renew_coins_of(
            private_key_hex,
            public_key_hex,
            fee_units,
            everything,
            &coins,
            &gateway,
            height,
        )
    }

    /// Renews coins a node has already been asked for, by the height of
    /// the newest block it has already been asked for (nothing where no
    /// node said), and hands each transfer to that node. A wallet that
    /// showed its owner what renewing these coins would do, and was told
    /// yes, renews these coins: it does not ask the node again, for a node
    /// may say something else the second time.
    #[allow(clippy::too_many_arguments)]
    pub fn renew_coins_of(
        &self,
        private_key_hex: &str,
        public_key_hex: &str,
        fee_units: i64,
        everything: bool,
        coins: &[SpendableCoin],
        gateway: &str,
        height: Option<i64>,
    ) -> (RenewResult, Result<(), ActionError>) {
        let (private_key_hex, public_key_hex) = (private_key_hex.trim(), public_key_hex.trim());
        let owner = match address_of_public_key(public_key_hex) {
            Ok(owner) => owner,
            Err(why) => return (RenewResult::default(), Err(why.into())),
        };
        let mut result = RenewResult {
            address: owner.clone(),
            coins_held: coins.len(),
            earliest_due: earliest_sweep_block(coins),
            ..RenewResult::default()
        };
        if result.earliest_due == 0 {
            return (result, Err(ActionError::NoCoinWithADate));
        }
        let tip = height.unwrap_or(0);
        let horizon = if everything {
            0
        } else if height.is_none() {
            return (result, Err(ActionError::HeightNotKnown));
        } else {
            RENEW_HORIZON_BLOCKS
        };
        let groups = plan_renewal(coins, tip, horizon);
        if groups.is_empty() {
            let nothing_due = ActionError::NothingDueYet {
                earliest: result.earliest_due,
                tip,
            };
            return (result, Err(nothing_due));
        }
        let mut stopped = Ok(());
        for group in groups {
            let sent = build_signed_renewal(
                self.network,
                private_key_hex,
                public_key_hex,
                fee_units,
                &group,
                (self.now)(),
            )
            .map_err(ActionError::from)
            .and_then(|transfer| {
                self.nodes.submit(gateway, &transfer)?;
                Ok(transfer)
            });
            match sent {
                Ok(transfer) => result.transfers.push(transfer),
                Err(why) => {
                    stopped = Err(why);
                    break;
                }
            }
            result.coins_renewed += group.len();
            for coin in &group {
                result.taken_back_units = result.taken_back_units.wrapping_add(coin.held_units);
                if fee_units == 0
                    && height.is_some()
                    && coin.sweep_at.wrapping_sub(tip) <= RENEW_URGENT_BLOCKS
                {
                    result.close_to_date = true;
                }
            }
        }
        // A renewal sent with no fee is written down, so that the wallet
        // can say so if it has not gone through some days later, and offer
        // to send it again with a small fee.
        if fee_units == 0 && !result.transfers.is_empty() {
            result.note_problem = self
                .record
                .note_sent(&owner, &result.transfers, 0, (self.now)())
                .err();
        }
        (result, stopped)
    }

    /// Sends again, with a fee, the renewals of this wallet that have not
    /// gone through after three days. `fee_units` is paid for each
    /// transfer; nought or less means the fee the wallet proposes. It
    /// fails, sending nothing, if no such renewal is waiting. Coins near
    /// their date that were in no such renewal are not touched: that is
    /// what renewing is for (Go: `RenewAgainFromWallet`).
    pub fn renew_again(
        &self,
        private_key_hex: &str,
        public_key_hex: &str,
        fee_units: i64,
        now: i64,
    ) -> (RenewResult, Result<(), ActionError>) {
        let (private_key_hex, public_key_hex) = (private_key_hex.trim(), public_key_hex.trim());
        let owner = match address_of_public_key(public_key_hex) {
            Ok(owner) => owner.trim().to_string(),
            Err(why) => return (RenewResult::default(), Err(why.into())),
        };
        let (coins, gateway) = match self.nodes.spendable_coins(&owner) {
            Ok(answered) => answered,
            Err(why) => return (RenewResult::default(), Err(why.into())),
        };
        self.renew_again_of(
            private_key_hex,
            public_key_hex,
            fee_units,
            now,
            &coins,
            &gateway,
        )
    }

    /// Sends again the renewals that have not gone through, by coins a
    /// node has already been asked for, and hands each transfer to that
    /// node. A wallet that showed its owner what a second try would send,
    /// and was told yes, sends that: it does not ask the node again, for a
    /// node may say something else the second time.
    pub fn renew_again_of(
        &self,
        private_key_hex: &str,
        public_key_hex: &str,
        fee_units: i64,
        now: i64,
        coins: &[SpendableCoin],
        gateway: &str,
    ) -> (RenewResult, Result<(), ActionError>) {
        let (private_key_hex, public_key_hex) = (private_key_hex.trim(), public_key_hex.trim());
        let owner = match address_of_public_key(public_key_hex) {
            Ok(owner) => owner.trim().to_string(),
            Err(why) => return (RenewResult::default(), Err(why.into())),
        };
        let mut result = RenewResult {
            address: owner.clone(),
            coins_held: coins.len(),
            earliest_due: earliest_sweep_block(coins),
            sent_again: true,
            ..RenewResult::default()
        };
        let waiting = self.record.not_gone_through(&owner, coins, now);
        if !waiting.any() {
            return (result, Err(ActionError::NoRenewalWaiting));
        }
        let fee_units = if fee_units <= 0 {
            waiting.proposed_fee_units()
        } else {
            fee_units
        };
        // Every such coin, soonest date first, in groups of the most one
        // transfer can spend.
        let mut stopped = Ok(());
        for group in plan_renewal(&waiting.coins, 0, 0) {
            let sent = build_signed_renewal(
                self.network,
                private_key_hex,
                public_key_hex,
                fee_units,
                &group,
                (self.now)(),
            )
            .map_err(ActionError::from)
            .and_then(|transfer| {
                self.nodes.submit(gateway, &transfer)?;
                Ok(transfer)
            });
            match sent {
                Ok(transfer) => result.transfers.push(transfer),
                Err(why) => {
                    stopped = Err(why);
                    break;
                }
            }
            result.coins_renewed += group.len();
        }
        // What was sent is noted afresh, with its fee, so that the wallet
        // asks again only if this sending too has not gone through in
        // three days.
        if !result.transfers.is_empty() {
            result.note_problem = self
                .record
                .note_sent(&owner, &result.transfers, fee_units, now)
                .err();
        }
        (result, stopped)
    }
}
