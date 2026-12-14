//! Giving: something for a second address in the same transfer.
//!
//! Someone sending coins may give something to a second address in the same
//! transfer: a church, a charity, a friend. It is one more output of an
//! ordinary transfer, chosen by the sender each time they send. The rules of
//! the chain know nothing of it: a transfer with a gift is checked like any
//! other transfer with two recipients.
//!
//! The wallet suggests no address and no amount, remembers nothing between
//! transfers, and with no gift named a transfer is exactly what it always
//! was. A gift cannot be left on by accident.
//!
//! This is the Go program's `giving.go`, less the part that asks a node for
//! the sender's coins and hands the transfer in, which is the wallet's
//! (`cvn-node`).

use crate::address::{
    address_form_description, address_of_public_key, address_of_shared_keys, looks_like_address,
};
use crate::amount::{Amount, MAX_AMOUNT_UNITS, UNITS_PER_CVN, add_units, format_units, parse_cvn};
use crate::economics::TX_MAX_INPUTS;
use crate::network::Network;
use crate::wallet::{
    SpendableCoin, WalletError, sign_transfer, start_shared_transfer, wallet_input,
};
use crate::wire::{Input, Output, Transaction};

/// How finely a share of the amount can be named: hundredths of one per
/// cent.
pub const GIFT_SHARE_STEPS: i64 = 10_000;

/// Why a gift cannot be made. None of these repeats what was typed as the
/// address: a person who pastes something else into that field by mistake,
/// a private key for instance, must not have it shown back to them on a
/// screen.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GiftError {
    #[error("no amount to give was named")]
    NoAmountNamed,
    #[error(
        "the amount to give must be a number of CVN with at most 8 decimal places, or a share of the amount sent such as 10%"
    )]
    NotAnAmount,
    #[error("the smallest amount that can be given is {} CVN", format_units(*.0))]
    TooSmall(i64),
    #[error(
        "a share to give must be more than 0% and at most 100%, with at most two decimal places, such as 10% or 2.5%"
    )]
    NotAShare,
    #[error("a share can only be given of an amount that is being sent")]
    ShareOfNoAmount,
    #[error(
        "{share}% of {} CVN is {} CVN, and the smallest amount that can be given is {} CVN",
        format_units(*.amount), format_units(*.gift), format_units(*.smallest)
    )]
    ShareTooSmall {
        share: String,
        amount: i64,
        gift: i64,
        smallest: i64,
    },
    #[error(
        "what was typed as the address to give to is not a CVN wallet address on this network, so nothing can be given to it. An address is {}",
        address_form_description()
    )]
    NotAnAddress,
    #[error(
        "the gift is for the same address the transfer goes to; send that address the whole amount instead"
    )]
    ToTheRecipient,
    #[error("the gift is for the address it is sent from, which gives nothing to anyone")]
    ToTheSender,
    #[error("an amount to give was named, but no address to give it to. Fill in both, or neither")]
    AmountWithoutAddress,
    #[error("an address to give to was named, but no amount. Fill in both, or neither")]
    AddressWithoutAmount,
    #[error(
        "this amount and gift need more than {limit} coins in one transfer; the largest {limit} add up to {} CVN, so send it in smaller parts",
        format_units(*.gathered), limit = TX_MAX_INPUTS
    )]
    NeedsTooManyCoins { gathered: i64 },
    #[error(
        "not enough coins are ready to spend: the amount, the gift and the fee together need {} CVN and {} CVN are ready. If you have just combined your coins or sent a transfer, your coins are tied up in it until the next block confirms it, usually within a minute or two. Your balance is not lost; try again after the next block",
        format_units(*.needed), format_units(*.ready)
    )]
    NotEnoughReady { needed: i64, ready: i64 },
}

/// Reads what a sender typed as the gift to go with a transfer of
/// `amount_units`: either an amount in CVN ("0.5") or a share of the amount
/// being sent ("10%", with at most two decimal places). It gives the gift in
/// units. A share is rounded down to a whole unit. A gift smaller than the
/// smallest coin cannot be sent, and is refused here with the figures (Go:
/// `ParseGift`).
pub fn parse_gift(network: &Network, text: &str, amount_units: i64) -> Result<i64, GiftError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(GiftError::NoAmountNamed);
    }
    let smallest = network.minimum_output_units();
    let Some(share) = text.strip_suffix('%') else {
        let gift = parse_cvn(text).map_err(|_| GiftError::NotAnAmount)?;
        if gift < smallest {
            return Err(GiftError::TooSmall(smallest));
        }
        return Ok(gift);
    };
    // A share is read with the same care as an amount: "12.5" becomes a
    // whole number of hundred-millionths, which must be a whole number of
    // hundredths of one per cent.
    const UNITS_PER_STEP: i64 = UNITS_PER_CVN * 100 / GIFT_SHARE_STEPS;
    let share_units = match parse_cvn(share) {
        Ok(units) if units > 0 && units % UNITS_PER_STEP == 0 && units <= 100 * UNITS_PER_CVN => {
            units
        }
        _ => return Err(GiftError::NotAShare),
    };
    if amount_units <= 0 || amount_units > MAX_AMOUNT_UNITS {
        return Err(GiftError::ShareOfNoAmount);
    }
    let steps = share_units / UNITS_PER_STEP;
    // amount_units * steps / GIFT_SHARE_STEPS, rounded down, without the
    // product ever leaving the range of the numbers used here.
    let gift = (amount_units / GIFT_SHARE_STEPS) * steps
        + (amount_units % GIFT_SHARE_STEPS) * steps / GIFT_SHARE_STEPS;
    if gift < smallest {
        return Err(GiftError::ShareTooSmall {
            share: share.trim().to_string(),
            amount: amount_units,
            gift,
            smallest,
        });
    }
    Ok(gift)
}

/// Puts together and signs a transfer that pays `amount_units` to
/// `recipient` and `gift_units` to `gift_to`, plus `fee_units` to the miner,
/// with change back to the sender. The gift is in addition to the amount:
/// the recipient receives all of `amount_units` (Go:
/// `BuildSignedTransferWithGift`).
#[allow(clippy::too_many_arguments)]
pub fn build_signed_transfer_with_gift(
    network: &Network,
    private_key_hex: &str,
    public_key_hex: &str,
    recipient: &str,
    amount_units: i64,
    gift_to: &str,
    gift_units: i64,
    fee_units: i64,
    coins: &[SpendableCoin],
    timestamp: i64,
) -> Result<Transaction, WalletError> {
    let (sender, inputs, outputs, fee_units) = gift_payment(
        network,
        || Ok(address_of_public_key(public_key_hex)?),
        recipient,
        amount_units,
        gift_to,
        gift_units,
        fee_units,
        coins,
    )?;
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

/// The coins a transfer with a gift spends and what it pays, with change
/// back to the sender, after everything about it has been looked at in the
/// order the Go program looks. `sender` gives the sender's address, and is
/// asked only once the two addresses paid have been looked at. Returns the
/// sender and the fee too, which takes in any change too small to be a
/// coin.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn gift_payment(
    network: &Network,
    sender: impl FnOnce() -> Result<String, WalletError>,
    recipient: &str,
    amount_units: i64,
    gift_to: &str,
    gift_units: i64,
    fee_units: i64,
    coins: &[SpendableCoin],
) -> Result<(String, Vec<Input>, Vec<Output>, i64), WalletError> {
    let (recipient, gift_to) = (recipient.trim(), gift_to.trim());
    if !looks_like_address(recipient) {
        return Err(WalletError::InvalidRecipient);
    }
    // Coins sent to something that is not a wallet address are gone for
    // good, so the address a gift goes to is held to a wallet address.
    if !looks_like_address(gift_to) {
        return Err(GiftError::NotAnAddress.into());
    }
    let sender = sender()?;
    if gift_to == recipient {
        return Err(GiftError::ToTheRecipient.into());
    }
    if gift_to == sender.trim() {
        return Err(GiftError::ToTheSender.into());
    }
    let smallest = network.minimum_output_units();
    if amount_units < smallest {
        return Err(WalletError::AmountTooSmall(smallest));
    }
    if gift_units < smallest {
        return Err(GiftError::TooSmall(smallest).into());
    }
    if fee_units < 0 {
        return Err(WalletError::NegativeFee);
    }
    let needed = add_units(add_units(amount_units, gift_units)?, fee_units)?;
    // Coins are taken in the order given until they reach, exactly as for a
    // transfer with no gift (`build_signed_transfer`).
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
            GiftError::NeedsTooManyCoins { gathered }
        } else {
            GiftError::NotEnoughReady {
                needed,
                ready: gathered,
            }
        }
        .into());
    }
    let mut outputs = vec![
        Output {
            recipient: recipient.to_string(),
            amount: Amount::from_units(amount_units),
        },
        Output {
            recipient: gift_to.to_string(),
            amount: Amount::from_units(gift_units),
        },
    ];
    // Change too small to be a coin is left for the miner as part of the
    // fee, as in a transfer with no gift.
    let mut fee_units = fee_units;
    let change = gathered - needed;
    if change >= smallest {
        outputs.push(Output {
            recipient: sender.clone(),
            amount: Amount::from_units(change),
        });
    } else {
        fee_units += change;
    }
    Ok((sender, inputs, outputs, fee_units))
}

/// Puts together a transfer from the address three keys share that pays
/// `amount_units` to `recipient` and `gift_units` to `gift_to`, plus
/// `fee_units` to the miner, with change back to the shared address. The
/// gift is looked at as an ordinary transfer's is
/// ([`build_signed_transfer_with_gift`]). It has its identifier and no
/// signature yet (`wallet::build_shared_transfer`).
#[allow(clippy::too_many_arguments)]
pub fn build_shared_transfer_with_gift(
    network: &Network,
    keys_text: &str,
    recipient: &str,
    amount_units: i64,
    gift_to: &str,
    gift_units: i64,
    fee_units: i64,
    coins: &[SpendableCoin],
    timestamp: i64,
) -> Result<Transaction, WalletError> {
    if network.shared_addresses_from.is_none() {
        return Err(WalletError::NoSharedAddressesHere);
    }
    let (_, inputs, outputs, fee_units) = gift_payment(
        network,
        || address_of_shared_keys(keys_text).ok_or(WalletError::NotSharedKeys),
        recipient,
        amount_units,
        gift_to,
        gift_units,
        fee_units,
        coins,
    )?;
    start_shared_transfer(network, keys_text, inputs, outputs, fee_units, timestamp)
}

/// Settles what a sender typed in the two gift fields of a wallet, for a
/// transfer of `amount_units` to `recipient`: the address to give to, and
/// the gift in units. With both empty there is no gift (nought units, and
/// no error). With one filled and the other empty nothing is guessed: it is
/// an error, so that no transfer goes out without the gift its sender
/// meant, or with one they did not (Go: `giftFromWhatWasTyped`).
pub fn gift_from_what_was_typed(
    network: &Network,
    gift_to: &str,
    gift_text: &str,
    recipient: &str,
    amount_units: i64,
) -> Result<(String, i64), GiftError> {
    let (gift_to, gift_text) = (gift_to.trim(), gift_text.trim());
    match (gift_to.is_empty(), gift_text.is_empty()) {
        (true, true) => return Ok((String::new(), 0)),
        (true, false) => return Err(GiftError::AmountWithoutAddress),
        (false, true) => return Err(GiftError::AddressWithoutAmount),
        (false, false) => {}
    }
    if !looks_like_address(gift_to) {
        return Err(GiftError::NotAnAddress);
    }
    if gift_to == recipient.trim() {
        return Err(GiftError::ToTheRecipient);
    }
    let gift_units = parse_gift(network, gift_text, amount_units)?;
    Ok((gift_to.to_string(), gift_units))
}

/// What a wallet shows before a transfer with a gift is sent: the gift as a
/// figure in CVN (a share has been worked out by then), whom it is for, and
/// everything that leaves the wallet. Change too small to be a coin goes to
/// the miner with the fee, as in any transfer; that is known only once the
/// coins are chosen, and is said here in words (Go: `giftInWords`).
pub fn gift_in_words(
    network: &Network,
    amount_units: i64,
    gift_units: i64,
    fee_units: i64,
    gift_to: &str,
) -> String {
    format!(
        "{} CVN will be given to {gift_to}, in addition to the amount. In all {} CVN leaves this wallet: {} CVN to the recipient, {} CVN given and a fee of {} CVN (and, as with any transfer, change of less than {} CVN if there is any).",
        format_units(gift_units),
        format_units(
            amount_units
                .wrapping_add(gift_units)
                .wrapping_add(fee_units)
        ),
        format_units(amount_units),
        format_units(gift_units),
        format_units(fee_units),
        format_units(network.minimum_output_units()),
    )
}
