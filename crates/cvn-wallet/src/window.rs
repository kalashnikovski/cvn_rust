//! What a wallet in a window is asked, and what it answers.
//!
//! This is the Go program's `App` (`app.go`), call for call and sentence
//! for sentence. A screen calls these and shows what comes back; nothing
//! here draws anything, so the same answers can be held to the Go
//! program's without a window. Like the text wallet it never opens the
//! chain file: everything it shows comes from a node over HTTP, the node on
//! this machine first and then the public seeds.
//!
//! An answer to the person begins with a word the screen reads: `SUCCESS: `,
//! `REJECTED: `, `GIFT: `, `NOT THROUGH: ` or `NOTHING DUE: `.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use cvn_core::address::{
    address_form_description, address_of_public_key, address_of_shared_keys, shared_keys_text,
};
use cvn_core::amount::{format_units, parse_cvn};
use cvn_core::giving::{gift_from_what_was_typed, gift_in_words};
use cvn_core::go_json::Value;
use cvn_core::json::quoted;
use cvn_core::wallet::{SpendableCoin, WalletError};
use cvn_core::wire::Transaction;

use zeroize::Zeroizing;

use crate::actions::{
    ActionError, RenewResult, Wallet, begun_shared_transfer, describe_shared_transfer,
    shared_transfer_file_name,
};
use crate::keys::KeyFile;
use crate::nodes::whole_number_of;
use crate::text::machine_address_from;

const AMOUNT_REFUSED: &str =
    "REJECTED: Enter an amount greater than zero, with at most 8 decimal places.";
const FEE_REFUSED: &str =
    "REJECTED: The fee must be zero or a positive number, with at most 8 decimal places.";

/// What the owner was last asked about sending a renewal again: whose it
/// was, the coins the node had named, the node, and the fee the question
/// named for each transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskedAgain {
    pub address: String,
    pub coins: Vec<SpendableCoin>,
    pub gateway: String,
    pub fee_units: i64,
}

/// Where a window keeps what it last asked about sending a renewal again,
/// from the question to its answer. A wallet is made for each call and
/// holds nothing afterwards, so this is kept beside it.
///
/// The Go window keeps nothing: when the owner says yes it asks the node
/// for the coins again, and sends whatever the node names the second time
/// (the second outside review, part 4, F-01).
#[derive(Debug, Default)]
pub struct AskedAgainKept(Mutex<Option<AskedAgain>>);

impl AskedAgainKept {
    fn keep(&self, asked: Option<AskedAgain>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = asked;
    }

    fn take(&self) -> Option<AskedAgain> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

/// The wallet behind a window, with what lies outside it.
pub struct WindowWallet<'a> {
    pub wallet: Wallet<'a>,
    pub keys: KeyFile<'a>,
    /// The command line the program was started with.
    pub args: &'a [String],
    /// The page a node on this machine tells its own state on.
    pub status_url: String,
    /// The settings file, `miner_config.json`.
    pub settings_file: PathBuf,
    /// How many seconds this machine's time is ahead of UTC.
    pub east_of_utc: i64,
    /// What the owner was last asked about sending a renewal again.
    pub asked_again: &'a AskedAgainKept,
}

/// A fee as it was typed: nought for nothing typed. Nothing when it is no
/// fee.
fn fee_typed(text: &str) -> Option<i64> {
    if text.trim().is_empty() {
        return Some(0);
    }
    parse_cvn(text).ok()
}

/// An amount as it was typed, if it is one unit or more.
fn amount_typed(text: &str) -> Option<i64> {
    parse_cvn(text).ok().filter(|units| *units >= 1)
}

/// Why a transfer was not sent, as the screen shows it.
///
/// A recipient that is no address is not shown back. The Go window writes
/// what was typed in quotes at the head of the sentence, and what is typed
/// into that box by mistake may be a private key, which the screen would
/// then show (the second outside review, part 4, F-05). The rest of the
/// sentence is the Go program's. The text wallet does not show it back
/// either, in either program.
fn refusal_in_words(why: &ActionError) -> String {
    match why {
        ActionError::NotAnAddress(_) => format!(
            "what was typed as the recipient is not a CVN wallet address on this network. An address is {}. Check it against the one you were given, character by character. Nothing was sent",
            address_form_description()
        ),
        other => other.to_string(),
    }
}

impl WindowWallet<'_> {
    /// The newest block as a node tells it, and this machine's address, as
    /// a JSON text (Go: `GetLocalNodeTelemetry`). The names come in the
    /// order of the alphabet, as Go writes a map.
    pub fn telemetry(&self) -> String {
        let address = machine_address_from(
            self.args,
            &self.wallet.nodes,
            &self.status_url,
            &self.settings_file,
        );
        let (mut height, mut hash, mut synced) = (0, String::new(), false);
        if let Some(block) = self.wallet.nodes.get_json("/block") {
            let told = match block.get("current_height") {
                Some(Value::Number(told)) => *told,
                _ => 0.0,
            };
            height = whole_number_of(told);
            synced = told > 0.0;
            if let Some(Value::Text(text)) = block.get("block_hash") {
                hash = text.clone();
            }
        }
        format!(
            "{{\"block_hash\":{},\"current_height\":{height},\"difficulty\":0,\"is_synced\":{synced},\"miner_address\":{}}}",
            quoted(&hash),
            quoted(&address)
        )
    }

    /// An address's confirmed balance in CVN, and nought when no node
    /// could say (Go: `FetchWalletBalanceQuery`).
    pub fn balance(&self, address: &str) -> f64 {
        let address = address.trim();
        if address.is_empty() {
            return 0.0;
        }
        self.wallet.nodes.balance(address).unwrap_or(0.0)
    }

    /// The key a person typed and the public key that goes with it, or the
    /// answer that refuses it. `asked_for` ends the sentence shown when
    /// nothing was typed.
    ///
    /// The private key is wiped from memory when whoever asked is done
    /// with it (the third round of outside review, part R10, F-04).
    fn key_typed(
        &self,
        typed: &str,
        asked_for: &str,
    ) -> Result<(Zeroizing<String>, String), String> {
        let typed = typed.trim();
        if typed.is_empty() {
            return Err(format!(
                "REJECTED: Enter the private key of the wallet {asked_for}."
            ));
        }
        self.keys
            .signing_key_from(typed.as_bytes())
            .map(|(private_key, public_key)| (Zeroizing::new(private_key), public_key))
            .map_err(|why| format!("REJECTED: {why}"))
    }

    /// The key a person typed to send with, the public key that goes with
    /// it and the address it sends from; or the answer that refuses it.
    fn sender_typed(&self, typed: &str) -> Result<(Zeroizing<String>, String, String), String> {
        let (private_key, public_key) = self.key_typed(typed, "you are sending from")?;
        let sender =
            address_of_public_key(&public_key).map_err(|why| format!("REJECTED: {why}"))?;
        Ok((private_key, public_key, sender))
    }

    /// Whether this network has addresses that three keys share. The
    /// screen shows what follows only where it has. The Go program's
    /// window has none of it.
    pub fn shared_here(&self) -> bool {
        self.wallet.network.shared_addresses_from.is_some()
    }

    /// The public key of the key typed, for its holder to give to the
    /// other two holders of a shared address. It spends nothing.
    pub fn shared_public_key(&self, key: &str) -> String {
        match self.key_typed(key, "whose public key you want to show") {
            Ok((_, public_key)) => format!("SUCCESS: {public_key}"),
            Err(refusal) => refusal,
        }
    }

    /// The address three public keys share, and after a line end its keys
    /// line, which every holder keeps: the coins are not spent without it.
    pub fn shared_address(&self, first: &str, second: &str, third: &str) -> String {
        if !self.shared_here() {
            return format!("REJECTED: {}.", WalletError::NoSharedAddressesHere);
        }
        let keys_text = match shared_keys_text([first.trim(), second.trim(), third.trim()]) {
            Ok(text) => text,
            Err(why) => return format!("REJECTED: {why}."),
        };
        match address_of_shared_keys(&keys_text) {
            Some(address) => format!("SUCCESS: {address}\n{keys_text}"),
            None => format!("REJECTED: {}.", WalletError::NotSharedKeys),
        }
    }

    /// Begins a transfer from a shared address and signs it with one of
    /// its keys. Nothing is sent. The answer names the file the transfer
    /// was written to and, after a line end, holds the transfer itself,
    /// for another holder to sign and send.
    #[allow(clippy::too_many_arguments)]
    pub fn shared_begin(
        &self,
        keys: &str,
        recipient: &str,
        amount: &str,
        fee: &str,
        gift_to: &str,
        gift: &str,
        key: &str,
    ) -> String {
        let Some(amount_units) = amount_typed(amount) else {
            return AMOUNT_REFUSED.to_string();
        };
        let Some(fee_units) = fee_typed(fee) else {
            return FEE_REFUSED.to_string();
        };
        let recipient = recipient.trim();
        if recipient.is_empty() {
            return "REJECTED: Enter a recipient address.".to_string();
        }
        if keys.trim().is_empty() {
            return "REJECTED: Enter the keys line of the shared address.".to_string();
        }
        // With both gift fields empty there is no gift; with one filled
        // nothing is guessed, as for a transfer of one's own.
        let (gift_to, gift_units) = match gift_from_what_was_typed(
            self.wallet.network,
            gift_to,
            gift,
            recipient,
            amount_units,
        ) {
            Ok(gift) => gift,
            Err(why) => return format!("REJECTED: {why}. Nothing was signed."),
        };
        let (private_key, _) = match self.key_typed(key, "you are signing with") {
            Ok(key) => key,
            Err(refusal) => return refusal,
        };
        let begun = if gift_units > 0 {
            self.wallet.start_shared_transfer_with_gift(
                &private_key,
                keys,
                recipient,
                amount_units,
                &gift_to,
                gift_units,
                fee_units,
            )
        } else {
            self.wallet.start_shared_transfer(
                &private_key,
                keys,
                recipient,
                amount_units,
                fee_units,
            )
        };
        let begun = match begun {
            Ok(begun) => begun,
            Err(why) => return format!("REJECTED: {}", refusal_in_words(&why)),
        };
        self.begun_answer(&begun, "")
    }

    /// Begins a transfer that pays a shared address its own coins back as
    /// one new coin, and signs it with one of its keys. `what` is
    /// "combine" for the smallest coins of the address, "renew" for those
    /// within a year of their date, "all" for every coin with a date, or
    /// "again" for a renewal this wallet sent that no miner has taken in
    /// three days, with the fee given: with none given nothing is signed,
    /// and the answer says the fee the wallet proposes.
    /// Nothing is sent: the answer is as [`WindowWallet::shared_begin`]'s,
    /// and says in its first line what the transfer spends.
    pub fn shared_to_itself(&self, keys: &str, fee: &str, what: &str, key: &str) -> String {
        let Some(fee_units) = fee_typed(fee) else {
            return FEE_REFUSED.to_string();
        };
        if keys.trim().is_empty() {
            return "REJECTED: Enter the keys line of the shared address.".to_string();
        }
        let what = what.trim();
        if !matches!(what, "combine" | "renew" | "all" | "again") {
            return "REJECTED: Choose to combine the coins or to renew them.".to_string();
        }
        // A renewal begun again takes a fee, and the fee signed is one
        // the holder typed: with none typed nothing is signed, no key is
        // asked for, and they are told what the wallet proposes (the third
        // round of outside review, part R10, F-02: the proposed fee was
        // signed under a question that said the fee was nought).
        if what == "again" && fee_units <= 0 {
            return match (self.wallet).shared_renewal_waiting(keys) {
                Ok(waiting) if waiting.coins.is_empty() => format!(
                    "REJECTED: {}",
                    refusal_in_words(&ActionError::NoRenewalWaiting)
                ),
                Ok(waiting) => format!(
                    "REJECTED: Nothing was signed. A renewal is begun again with a fee, since it did not go through without a larger one: the wallet proposes a fee of {} CVN. Enter the fee you agree to in the fee box and choose this again.",
                    format_units(waiting.proposed_fee_units())
                ),
                Err(why) => format!("REJECTED: {}", refusal_in_words(&why)),
            };
        }
        let (private_key, _) = match self.key_typed(key, "you are signing with") {
            Ok(key) => key,
            Err(refusal) => return refusal,
        };
        let begun = if what == "combine" {
            (self.wallet).start_shared_combine(&private_key, keys, fee_units)
        } else if what == "again" {
            (self.wallet).start_shared_renewal_again(&private_key, keys, fee_units)
        } else {
            (self.wallet).start_shared_renewal(&private_key, keys, fee_units, what == "all")
        };
        let begun = match begun {
            Ok(begun) => begun,
            Err(why) => return format!("REJECTED: {}", refusal_in_words(&why)),
        };
        let back: i64 = (begun.outputs.iter())
            .map(|output| output.amount.units())
            .sum();
        let spends = format!(
            " It spends {} coin(s) of the shared address and pays {} CVN back to it as one new coin, with a fee of {} CVN. The coins are {} only once a second holder has signed it and it is in a block.",
            begun.inputs.len(),
            format_units(back),
            format_units(begun.fee.units()),
            if what == "combine" {
                "combined"
            } else {
                "renewed"
            }
        );
        self.begun_answer(&begun, &spends)
    }

    /// The answer for a transfer one holder began: where it was written,
    /// and after a line end the transfer itself.
    fn begun_answer(&self, begun: &Transaction, spends: &str) -> String {
        let written = begun.to_json();
        let path = self
            .settings_file
            .parent()
            .unwrap_or(std::path::Path::new("."))
            .join(shared_transfer_file_name(begun));
        let kept = match std::fs::write(&path, &written) {
            Ok(()) => format!("It is also in the file {}.", path.display()),
            Err(why) => format!("It could not be written to a file ({why}); copy it from here."),
        };
        format!(
            "SUCCESS: Signed by one key. Nothing has been sent.{spends} Give the transfer below to another holder to sign and send. It holds no private key. {kept}\n{written}"
        )
    }

    /// What a transfer another holder began pays, a line for each thing,
    /// for the holder asked to sign it second.
    pub fn shared_preview(&self, transfer: &str) -> String {
        match begun_shared_transfer(self.wallet.network, transfer.trim().as_bytes()) {
            Ok(begun) => format!("SUCCESS: {}", describe_shared_transfer(&begun).join("\n")),
            Err(why) => format!("REJECTED: {why}."),
        }
    }

    /// Adds the second signature to a transfer another holder began, and
    /// hands it to a node.
    pub fn shared_sign_and_send(&self, transfer: &str, key: &str) -> String {
        let begun = match begun_shared_transfer(self.wallet.network, transfer.trim().as_bytes()) {
            Ok(begun) => begun,
            Err(why) => return format!("REJECTED: {why}."),
        };
        let (private_key, _) = match self.key_typed(key, "you are signing with") {
            Ok(key) => key,
            Err(refusal) => return refusal,
        };
        match self.wallet.complete_shared_transfer(&private_key, &begun) {
            Err(why) => format!("REJECTED: {}", refusal_in_words(&why)),
            Ok(transfer) => format!(
                "SUCCESS: Transfer {}... sent from {}. It will confirm in one of the next blocks.",
                shortened(&transfer.id),
                transfer.witness
            ),
        }
    }

    /// Builds and signs a transfer on this machine and hands the finished
    /// transfer to a node. The private key is used for this one transfer
    /// only: it is not saved, logged or sent anywhere (Go:
    /// `BroadcastLocalTransactionSubmit`).
    pub fn send(&self, recipient: &str, amount: &str, fee: &str, key: &str) -> String {
        let Some(amount_units) = amount_typed(amount) else {
            return AMOUNT_REFUSED.to_string();
        };
        let Some(fee_units) = fee_typed(fee) else {
            return FEE_REFUSED.to_string();
        };
        let recipient = recipient.trim();
        if recipient.is_empty() {
            return "REJECTED: Enter a recipient address.".to_string();
        }
        let (private_key, public_key, sender) = match self.sender_typed(key) {
            Ok(key) => key,
            Err(refusal) => return refusal,
        };
        match self.wallet.send_transfer(
            &private_key,
            &public_key,
            recipient,
            amount_units,
            fee_units,
        ) {
            Err(why) => format!(
                "REJECTED: {} (sending from {sender})",
                refusal_in_words(&why)
            ),
            Ok(transfer) => format!(
                "SUCCESS: Transfer {}... sent from {sender}. It will confirm in one of the next blocks.",
                shortened(&transfer.id)
            ),
        }
    }

    /// Sends a transfer like [`WindowWallet::send`] and, in the same
    /// transfer, gives something to a second address the sender has named:
    /// `gift` is an amount in CVN, or a share of the amount sent such as
    /// "10%". The gift is in addition to the amount. With both gift fields
    /// empty this is an ordinary transfer, and with only one filled nothing
    /// is sent (Go: `SendWithGiftSubmit`).
    pub fn send_with_gift(
        &self,
        recipient: &str,
        amount: &str,
        fee: &str,
        gift_to: &str,
        gift: &str,
        key: &str,
    ) -> String {
        if gift_to.trim().is_empty() && gift.trim().is_empty() {
            return self.send(recipient, amount, fee, key);
        }
        let Some(amount_units) = amount_typed(amount) else {
            return AMOUNT_REFUSED.to_string();
        };
        let Some(fee_units) = fee_typed(fee) else {
            return FEE_REFUSED.to_string();
        };
        let recipient = recipient.trim();
        if recipient.is_empty() {
            return "REJECTED: Enter a recipient address.".to_string();
        }
        let (gift_to, gift_units) = match gift_from_what_was_typed(
            self.wallet.network,
            gift_to,
            gift,
            recipient,
            amount_units,
        ) {
            Ok(gift) => gift,
            Err(why) => return format!("REJECTED: {why}. Nothing was sent."),
        };
        let (private_key, public_key, sender) = match self.sender_typed(key) {
            Ok(key) => key,
            Err(refusal) => return refusal,
        };
        match self.wallet.send_transfer_with_gift(
            &private_key,
            &public_key,
            recipient,
            amount_units,
            &gift_to,
            gift_units,
            fee_units,
        ) {
            Err(why) => format!(
                "REJECTED: {} (sending from {sender})",
                refusal_in_words(&why)
            ),
            Ok(transfer) => format!(
                "SUCCESS: Transfer {}... sent from {sender}: {} CVN to the recipient and {} CVN given to {gift_to}. It will confirm in one of the next blocks.",
                shortened(&transfer.id),
                format_units(amount_units),
                format_units(gift_units)
            ),
        }
    }

    /// Works out, without sending anything and without any key, what a
    /// transfer with a gift would give and what would leave the wallet in
    /// all, so that the screen can show the sender those figures before
    /// asking them to agree. The answer begins `GIFT: ` and is followed by
    /// the sentence to show, or begins `REJECTED: ` with the reason nothing
    /// can be given as typed (Go: `GiftPreview`).
    pub fn gift_preview(
        &self,
        recipient: &str,
        amount: &str,
        fee: &str,
        gift_to: &str,
        gift: &str,
    ) -> String {
        let network = self.wallet.network;
        let Some(amount_units) = amount_typed(amount) else {
            return AMOUNT_REFUSED.to_string();
        };
        let Some(fee_units) = fee_typed(fee) else {
            return FEE_REFUSED.to_string();
        };
        let (gift_to, gift_units) =
            match gift_from_what_was_typed(network, gift_to, gift, recipient, amount_units) {
                Ok(gift) => gift,
                Err(why) => return format!("REJECTED: {why}. Nothing was sent."),
            };
        if gift_units == 0 {
            return "REJECTED: No gift was named. Nothing was sent.".to_string();
        }
        format!(
            "GIFT: {}",
            gift_in_words(network, amount_units, gift_units, fee_units, &gift_to)
        )
    }

    /// Sends the coins of a wallet that are within a year of their
    /// seven-year date, and those with a fifth set aside at such a date,
    /// back to the wallet's own address. With `mode` "all", every coin is
    /// renewed.
    ///
    /// If a renewal this wallet sent with no fee has not gone through after
    /// some days, the answer begins `NOT THROUGH: ` and nothing is sent.
    /// The screen then asks, and calls again with "again" (send that
    /// renewal again, with the fee the question named) or "skip" (leave it
    /// and renew as usual) (Go: `RenewCoinsSubmit`).
    pub fn renew(&self, fee: &str, key: &str, mode: &str) -> String {
        // What was asked is answered by the next call to renew, whatever
        // it is, and is not kept beyond it.
        let asked = self.asked_again.take();
        let Some(fee_units) = fee_typed(fee) else {
            return FEE_REFUSED.to_string();
        };
        let (private_key, public_key) = match self.key_typed(key, "whose coins you want to renew") {
            Ok(key) => key,
            Err(refusal) => return refusal,
        };
        let mode = mode.trim();
        let now = (self.wallet.now)();
        match mode {
            "again" => {
                // The yes is to what was asked: those coins, at that node,
                // for that fee. The node is not asked again. Where nothing
                // was asked of this wallet, the node is asked now, as the
                // Go window always does.
                let asked = asked.filter(|asked| {
                    address_of_public_key(&public_key).is_ok_and(|address| address == asked.address)
                });
                let (result, stopped) = match asked {
                    Some(asked) => self.wallet.renew_again_of(
                        &private_key,
                        &public_key,
                        if fee_units <= 0 {
                            asked.fee_units
                        } else {
                            fee_units
                        },
                        now,
                        &asked.coins,
                        &asked.gateway,
                    ),
                    None => self
                        .wallet
                        .renew_again(&private_key, &public_key, fee_units, now),
                };
                return self.renewed(&result, stopped, false);
            }
            "" => {
                // A renewal sent some days ago that has not gone through.
                // Asked plainly, the wallet first says so and sends nothing.
                // An address that cannot be worked out, or no node to ask,
                // is passed over here: the renewal below says what is wrong.
                let waiting = address_of_public_key(&public_key)
                    .ok()
                    .and_then(|address| {
                        let (coins, gateway) =
                            self.wallet.nodes.spendable_coins(address.trim()).ok()?;
                        let waiting = self.wallet.record.not_gone_through(&address, &coins, now);
                        Some((waiting, address, coins, gateway))
                    })
                    .filter(|(waiting, ..)| waiting.any());
                if let Some((waiting, address, coins, gateway)) = waiting {
                    self.asked_again.keep(Some(AskedAgain {
                        address,
                        coins,
                        gateway,
                        fee_units: waiting.proposed_fee_units(),
                    }));
                    return format!(
                        "NOT THROUGH: {}. {}",
                        waiting.describe(now, self.east_of_utc),
                        waiting.question(waiting.proposed_fee_units())
                    );
                }
            }
            _ => {}
        }
        let (result, stopped) =
            self.wallet
                .renew_coins(&private_key, &public_key, fee_units, mode == "all");
        self.renewed(&result, stopped, true)
    }

    /// The answer after a renewal. Nothing being near its date is not a
    /// failure, and an ordinary renewal says so plainly.
    fn renewed(
        &self,
        result: &RenewResult,
        stopped: Result<(), ActionError>,
        ordinary: bool,
    ) -> String {
        match stopped {
            Err(why) if result.transfers.is_empty() => {
                let why = why.to_string();
                if ordinary && why.contains("Nothing needs renewing yet") {
                    format!("NOTHING DUE: {why}")
                } else {
                    format!("REJECTED: {why}")
                }
            }
            stopped => {
                let mut answer = format!(
                    "SUCCESS: {}",
                    result.summary(&self.wallet.record.shown_path())
                );
                if let Err(why) = stopped {
                    answer.push_str(&format!(" Then it stopped: {why}"));
                }
                answer
            }
        }
    }

    /// Merges the many coins of a wallet into a few large ones by sending
    /// them back to the wallet's own address (Go: `CombineCoinsSubmit`).
    pub fn combine(&self, fee: &str, key: &str) -> String {
        let Some(fee_units) = fee_typed(fee) else {
            return FEE_REFUSED.to_string();
        };
        let (private_key, public_key) = match self.key_typed(key, "whose coins you want to combine")
        {
            Ok(key) => key,
            Err(refusal) => return refusal,
        };
        let (result, stopped) = self
            .wallet
            .combine_coins(&private_key, &public_key, fee_units);
        match stopped {
            Err(why) if result.transfers.is_empty() => format!("REJECTED: {why}"),
            stopped => {
                let mut answer = format!("SUCCESS: {}", result.summary());
                if let Err(why) = stopped {
                    answer.push_str(&format!(" Then it stopped: {why}"));
                }
                answer
            }
        }
    }
}

/// The first 19 characters of a transfer's name, which is what the window
/// shows of it.
fn shortened(id: &str) -> &str {
    id.get(..19).unwrap_or(id)
}
