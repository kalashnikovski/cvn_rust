//! The text wallet.
//!
//! Started with `--wallet`. It works in any terminal on Linux and Windows
//! and never opens the chain file, so it can run in one terminal while the
//! miner runs in another. Everything it shows comes from a node over HTTP:
//! the node on this machine first, then the public seeds.
//!
//! This is the Go program's `wallet.go`, question for question and line for
//! line.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use cvn_core::address::{
    address_of_public_key, address_of_shared_keys, looks_like_address, shared_keys,
    shared_keys_text,
};
use cvn_core::amount::{format_units, parse_cvn};
use cvn_core::choosing::{
    RENEW_HORIZON_BLOCKS, RENEW_URGENT_BLOCKS, describe_blocks_away, describe_coin_dates,
    earliest_sweep_block, plan_combine, plan_renewal,
};
use cvn_core::economics::TX_MAX_INPUTS;
use cvn_core::giving::{GiftError, gift_from_what_was_typed};
use cvn_core::go_json;
use cvn_core::json::number_as_g;
use cvn_core::recovery::{
    SAVED_KEY_FILE, SAVED_KEY_MIN_PASSWORD, key_from_recovery_words, private_key_bytes,
    public_key_as_go, recovery_words_lines, trimmed_as_go,
};
use cvn_core::renewals::RenewalWaiting;
use cvn_core::wallet::SpendableCoin;
use cvn_core::wire::Transaction;

use crate::actions::{
    BEGUN_TRANSFER_MAX_BYTES, Wallet, begun_shared_transfer, describe_shared_transfer,
    shared_transfer_file_name,
};
use crate::keys::{KeyFile, RandomBytes, new_key_pair};
use crate::nodes::Nodes;
use zeroize::Zeroizing;

const RULE: &str = "====================================================================";
const LINE: &str = "--------------------------------------------------------------------";
const KEY_PROMPT: &str =
    "Private key, 24 recovery words, or the saved key's password (not shown while typing): ";

/// Stops the terminal showing what is typed, for a private key or a
/// password. It gives what puts the terminal back as it was, and whether
/// it could hide anything: input that is not a terminal (a pipe, a file)
/// has nothing to switch off.
pub type HideTyping<'a> = &'a dyn Fn() -> (Box<dyn FnOnce()>, bool);

/// The text wallet, with what lies outside it.
pub struct TextWallet<'a> {
    pub wallet: Wallet<'a>,
    pub keys: KeyFile<'a>,
    /// The command line the program was started with.
    pub args: &'a [String],
    /// The page a node on this machine tells its own state on.
    pub status_url: String,
    /// The settings file, `miner_config.json`.
    pub settings_file: PathBuf,
    /// Writes a new mining address to the settings file.
    pub save_miner_address: &'a dyn Fn(&str) -> Result<(), String>,
    pub random_bytes: RandomBytes<'a>,
    /// How many seconds this machine's time is ahead of UTC.
    pub east_of_utc: i64,
    pub hide_typing: HideTyping<'a>,
}

/// What is typed and what is shown.
struct Terminal<'a> {
    typed: &'a mut dyn BufRead,
    screen: &'a mut dyn Write,
    hide_typing: HideTyping<'a>,
    /// The input has come to its end: nobody is there to answer.
    ended: bool,
}

impl Terminal<'_> {
    /// Writes without ending the line.
    fn show(&mut self, text: &str) {
        let _ = write!(self.screen, "{text}");
        let _ = self.screen.flush();
    }

    /// Writes a line.
    fn say(&mut self, line: &str) {
        let _ = writeln!(self.screen, "{line}");
        let _ = self.screen.flush();
    }

    /// One line of what is typed, as the bytes it came in, without the
    /// blank space at its ends (Go: `strings.TrimSpace`).
    fn line_as_typed(&mut self) -> Vec<u8> {
        // A line may be a key or a password, so what was read is wiped
        // once the line has been taken out of it.
        let mut raw = Zeroizing::new(Vec::new());
        if !matches!(self.typed.read_until(b'\n', &mut raw), Ok(read) if read > 0) {
            self.ended = true;
        }
        trimmed_as_go(&raw).to_vec()
    }

    /// One line of what is typed, as text. A byte that is no UTF-8 is
    /// shown as the mark for one.
    fn line(&mut self) -> String {
        String::from_utf8_lossy(&self.line_as_typed()).into_owned()
    }

    /// Asks a question and gives the answer.
    fn ask(&mut self, prompt: &str) -> String {
        self.show(prompt);
        self.line()
    }

    /// Whether a question was answered with a plain yes.
    fn yes(&mut self, question: &str) -> bool {
        matches!(self.ask(question).to_lowercase().as_str(), "y" | "yes")
    }

    /// Asks for a private key or a password and does not show it as it is
    /// typed or pasted, on Windows as on Linux. A key left on the screen is
    /// a key in every screenshot of that screen (Go: `readSecretLine`).
    ///
    /// It is given as the bytes it came in. A password is locked with and
    /// tried as it was typed: a terminal that is not set to UTF-8 gives
    /// bytes that are no text, and the Go program uses them as they came.
    ///
    /// What was typed is given in what wipes it when it is let go of
    /// (round-2 review, part 4 F-02). The Go program wipes nothing.
    fn ask_unseen(&mut self, prompt: &str) -> Zeroizing<Vec<u8>> {
        self.show(prompt);
        let (restore, hidden) = (self.hide_typing)();
        // The terminal is put back however the reading ends.
        let restore = PutBack(Some(restore));
        let line = Zeroizing::new(self.line_as_typed());
        drop(restore);
        if hidden {
            self.say("");
        }
        line
    }
}

/// What puts the terminal back as it was, done when this is let go of.
struct PutBack(Option<Box<dyn FnOnce()>>);

impl Drop for PutBack {
    fn drop(&mut self) {
        if let Some(put_back) = self.0.take() {
            put_back();
        }
    }
}

/// The address this machine mines to (Go: `walletAddressFromConfig`). It
/// asks, in order: a `--miner-address` given on the command line, the miner
/// running on this machine (which knows the address it was started with),
/// and last the settings file. The file alone is not reliable: a miner
/// started with `--miner-address` ignores it.
pub fn machine_address(wallet: &TextWallet) -> String {
    machine_address_from(
        wallet.args,
        &wallet.wallet.nodes,
        &wallet.status_url,
        &wallet.settings_file,
    )
}

/// [`machine_address`], for any wallet: the command line, the nodes it
/// asks, the page a node on this machine tells its state on, and the
/// settings file.
pub fn machine_address_from(
    args: &[String],
    nodes: &Nodes,
    status_url: &str,
    settings_file: &Path,
) -> String {
    let given = args
        .windows(2)
        .filter(|pair| pair[0] == "--miner-address")
        .map(|pair| pair[1].trim())
        .find(|address| !address.is_empty());
    if let Some(address) = given {
        return address.to_string();
    }
    if let Some(address) = nodes.miner_address_of_running_node(status_url) {
        return address;
    }
    // No more of the file is taken in than a settings file can be: a
    // larger one is no settings file, and the node refuses it.
    use std::io::Read;
    let mut raw = Vec::new();
    let read = std::fs::File::open(settings_file).and_then(|file| {
        file.take(go_json::SETTINGS_FILE_MAX_SIZE as u64 + 1)
            .read_to_end(&mut raw)
    });
    if read.is_err() || raw.len() > go_json::SETTINGS_FILE_MAX_SIZE {
        return String::new();
    }
    // Go: the file is read as a list of texts, so one setting in it that
    // is no text (a number, `true`, the list of nodes) and none of it is
    // read: the wallet says the machine has no address, though the node
    // started in the same folder mines to the address in that very file.
    // Here the address is read as the node reads it: a setting that is no
    // text is passed over, and the others stand (number 111 in
    // `PARITY.md`, mended on Nikola's word of 6 December 2026).
    let Ok(settings) = go_json::read_map(&raw) else {
        return String::new();
    };
    let address = match settings.get("miner_address") {
        Some(go_json::Value::Text(text)) => text.trim(),
        _ => "",
    };
    if address.contains("UNCONFIGURED") {
        return String::new();
    }
    address.to_string()
}

impl TextWallet<'_> {
    /// The menu. It ends when the person chooses to leave.
    ///
    /// Go: at the end of what is typed (a closed terminal, or input from a
    /// file that has run out) the menu is shown again and again without
    /// end, asking the nodes each time. Here the wallet closes (see
    /// `PARITY.md`).
    pub fn run(&self, typed: &mut dyn BufRead, screen: &mut dyn Write) {
        let mut terminal = Terminal {
            typed,
            screen,
            hide_typing: self.hide_typing,
            ended: false,
        };
        let t = &mut terminal;
        loop {
            let own_address = machine_address(self);
            t.say("");
            t.say(RULE);
            t.say("💎 COVENANT STANDARD (CVN) TEXT WALLET");
            t.say(RULE);
            if own_address.is_empty() {
                t.say(" This machine has no address yet (no miner_config.json here).");
            } else {
                t.say(&format!(" This machine's address: {own_address}"));
            }
            match self.wallet.nodes.chain_height() {
                Some(height) => t.say(&format!(" Network height: #{height}")),
                None => t.say(
                    " ⚠️  No node could be reached. Start your miner or check your connection.",
                ),
            }
            t.say(LINE);
            t.say(" 1. Show a balance");
            t.say(" 2. Send CVN");
            t.say(" 3. Combine my coins");
            t.say(" 4. Renew my coins (before their seven-year date)");
            t.say(" 5. Create a new wallet");
            t.say(" 6. Recovery words and saved key");
            // The Go program's menu ends here. A network that has shared
            // addresses, which none of the Go program's has, gets one
            // line more.
            let shared = self.wallet.network.shared_addresses_from.is_some();
            if shared {
                t.say(" 7. Shared address (three keys, any two sign)");
                t.say(" 8. Exit");
            } else {
                t.say(" 7. Exit");
            }
            t.say(RULE);

            let chosen = t.ask(if shared {
                "Choose 1-8: "
            } else {
                "Choose 1-7: "
            });
            match chosen.as_str() {
                "7" if shared => self.shared_menu(t),
                "8" if shared => {
                    t.say("Wallet closed.");
                    return;
                }
                "1" => self.show_balance(t, &own_address),
                "2" => self.send(t),
                "3" => self.combine(t),
                "4" => self.renew(t),
                "5" => self.create(t, &own_address),
                "6" => self.keys_menu(t),
                "7" | "q" | "exit" => {
                    t.say("Wallet closed.");
                    return;
                }
                _ => {}
            }
            if t.ended {
                t.say("Wallet closed.");
                return;
            }
        }
    }

    /// The key a person typed, the public key that goes with it, and its
    /// address. Nothing, with the reason shown, when it is no key.
    ///
    /// The private key is wiped from memory when whoever asked is done
    /// with it (the third round of outside review, part R10, F-04).
    fn key_typed(
        &self,
        t: &mut Terminal,
        prompt: &str,
    ) -> Option<(Zeroizing<String>, String, String)> {
        let typed = t.ask_unseen(prompt);
        let (private_key, public_key) = match self.keys.signing_key_from(&typed) {
            Ok((private_key, public_key)) => (Zeroizing::new(private_key), public_key),
            Err(why) => {
                t.say(&format!("❌ {why}"));
                return None;
            }
        };
        match address_of_public_key(&public_key) {
            Ok(address) => Some((private_key, public_key, address)),
            Err(why) => {
                t.say(&format!("❌ {why}"));
                None
            }
        }
    }

    /// A fee as it was typed: nought for nothing typed. Nothing, with the
    /// reason shown, when it is no fee.
    fn fee_typed(&self, t: &mut Terminal, prompt: &str) -> Option<i64> {
        let text = t.ask(prompt);
        if text.is_empty() {
            return Some(0);
        }
        match parse_cvn(&text) {
            Ok(fee_units) => Some(fee_units),
            Err(_) => {
                t.say(
                    "❌ The fee must be zero or a positive number, with at most 8 decimal places.",
                );
                None
            }
        }
    }

    /// What three holders of one address do: show a public key, make the
    /// address, begin a transfer (to someone, or one that combines or renews
    /// the address's own coins), and sign one another began and send it.
    /// The Go program has none of this.
    fn shared_menu(&self, t: &mut Terminal) {
        loop {
            t.say("");
            t.say(LINE);
            t.say(" SHARED ADDRESS");
            t.say(" A shared address belongs to three keys. Any two of them together can");
            t.say(" spend its coins; no one of them can alone, and losing one key loses");
            t.say(" nothing. Each holder keeps their own private key to themselves.");
            t.say(LINE);
            t.say(" 1. Show my public key (to give to the other two holders)");
            t.say(" 2. Make a shared address from three public keys");
            t.say(" 3. Begin a transfer from a shared address (first signature)");
            t.say(" 4. Sign a transfer another holder began, and send it");
            t.say(" 5. Combine the coins of a shared address into one (first signature)");
            t.say(" 6. Renew the coins of a shared address (first signature)");
            t.say(" 7. Back");
            match t.ask("Choose 1-7: ").as_str() {
                "1" => self.shared_show_public_key(t),
                "2" => self.shared_make_address(t),
                "3" => self.shared_begin(t),
                "4" => self.shared_sign_and_send(t),
                "5" => self.shared_to_itself(t, false),
                "6" => self.shared_to_itself(t, true),
                "7" | "q" | "exit" => return,
                _ => {}
            }
            if t.ended {
                return;
            }
        }
    }

    fn shared_show_public_key(&self, t: &mut Terminal) {
        let Some((_, public_key, address)) = self.key_typed(t, KEY_PROMPT) else {
            return;
        };
        t.say("\n Your public key. It is safe to give to the other holders; it spends nothing:");
        t.say(&format!(" {public_key}"));
        t.say(&format!(" (It is the key of your own address, {address}.)"));
    }

    /// The three keys of a shared address as a person gives them: pasted
    /// as the one line this wallet printed when the address was made, or
    /// typed one after another in any order.
    fn shared_keys_typed(&self, t: &mut Terminal) -> Option<String> {
        let first =
            t.ask("\nThe keys line of the shared address, or the first of the three public keys: ");
        if first.contains('|') {
            if shared_keys(&first).is_none() {
                t.say("❌ That is not the keys line of a shared address: three public keys with a bar between, as this wallet printed them when the address was made.");
                return None;
            }
            return Some(first);
        }
        let second = t.ask("The second public key: ");
        let third = t.ask("The third public key: ");
        match shared_keys_text([&first, &second, &third]) {
            Ok(text) => Some(text),
            Err(why) => {
                t.say(&format!("❌ {why}."));
                None
            }
        }
    }

    fn shared_make_address(&self, t: &mut Terminal) {
        let Some(keys_text) = self.shared_keys_typed(t) else {
            return;
        };
        let Some(address) = address_of_shared_keys(&keys_text) else {
            return;
        };
        t.say("\n The shared address. Coins are sent to it like to any other:");
        t.say(&format!(" {address}"));
        t.say("\n Its keys line. EVERY holder must keep a copy: the coins cannot be spent");
        t.say(" without it, and the address alone does not tell it. It is not secret.");
        t.say(&format!(" {keys_text}"));
        t.say("\n Before any coins are sent there, each holder should make the address");
        t.say(" from the three keys on their own machine and see that it is this one.");
    }

    fn shared_begin(&self, t: &mut Terminal) {
        let Some(keys_text) = self.shared_keys_typed(t) else {
            return;
        };
        let Some(sender) = address_of_shared_keys(&keys_text) else {
            return;
        };
        t.say(&format!(" Shared address: {sender}"));
        let recipient = t.ask("Recipient address (CVN_...): ");
        if !looks_like_address(&recipient) {
            t.say("❌ That is not a valid CVN address.");
            return;
        }
        let amount_units = match parse_cvn(&t.ask("Amount of CVN to send: ")) {
            Ok(units) if units >= 1 => units,
            _ => {
                t.say("❌ The amount must be a number greater than zero, with at most 8 decimal places.");
                return;
            }
        };
        let Some(fee_units) = self.fee_typed(t, "Voluntary fee (press Enter for 0): ") else {
            return;
        };
        let Some((private_key, _, _)) = self.key_typed(t, KEY_PROMPT) else {
            return;
        };
        // Giving, asked after the key as it is for a transfer of one's
        // own (`send`), and looked at the same way.
        let mut gift_to = t.ask(
            "Give something to another address in the same transfer? Its address (press Enter for none): ",
        );
        let mut gift_units = 0i64;
        if !gift_to.is_empty() {
            let refused = if !looks_like_address(&gift_to) {
                Some(GiftError::NotAnAddress)
            } else if gift_to == sender.trim() {
                Some(GiftError::ToTheSender)
            } else {
                let gift_text = t.ask(
                    "How much to give: an amount in CVN, or a share of the amount such as 10%: ",
                );
                let network = self.wallet.network;
                match gift_from_what_was_typed(
                    network,
                    &gift_to,
                    &gift_text,
                    &recipient,
                    amount_units,
                ) {
                    Ok((to, units)) => {
                        (gift_to, gift_units) = (to, units);
                        None
                    }
                    Err(why) => Some(why),
                }
            };
            if let Some(why) = refused {
                t.say(&format!("❌ {why}. Nothing was signed."));
                return;
            }
        }
        t.say(&format!("\n{LINE}"));
        t.say(&format!(" From:   {sender} (shared)"));
        t.say(&format!(" To:     {recipient}"));
        t.say(&format!(" Amount: {} CVN", format_units(amount_units)));
        if gift_units > 0 {
            t.say(&format!(
                " Gift:   {} CVN to {gift_to}",
                format_units(gift_units)
            ));
        }
        t.say(&format!(" Fee:    {} CVN", format_units(fee_units)));
        if gift_units > 0 {
            t.say(&format!(
                " In all: {} CVN leaves the shared address (and change of less than {} CVN, if there is any)",
                format_units(
                    amount_units
                        .wrapping_add(gift_units)
                        .wrapping_add(fee_units)
                ),
                format_units(self.wallet.network.minimum_output_units())
            ));
        }
        t.say(LINE);
        if !t.yes("Sign this transfer as the first of two? Nothing is sent yet. (y/n): ") {
            t.say("Nothing was signed.");
            return;
        }
        let begun = if gift_units > 0 {
            self.wallet.start_shared_transfer_with_gift(
                &private_key,
                &keys_text,
                &recipient,
                amount_units,
                &gift_to,
                gift_units,
                fee_units,
            )
        } else {
            self.wallet.start_shared_transfer(
                &private_key,
                &keys_text,
                &recipient,
                amount_units,
                fee_units,
            )
        };
        let begun = match begun {
            Ok(begun) => begun,
            Err(why) => {
                t.say(&format!("❌ Not signed: {why}"));
                return;
            }
        };
        self.shared_write_begun(t, &begun);
    }

    /// Begins a transfer that pays a shared address its own coins back as
    /// one: combining them, or renewing those near their date. Like any
    /// transfer from the address it is only begun here, and a second
    /// holder signs and sends it.
    fn shared_to_itself(&self, t: &mut Terminal, renewing: bool) {
        let Some(keys_text) = self.shared_keys_typed(t) else {
            return;
        };
        let Some(sender) = address_of_shared_keys(&keys_text) else {
            return;
        };
        t.say(&format!(" Shared address: {sender}"));
        let mut everything = false;
        if renewing {
            // First, a renewal this wallet sent some days ago that no
            // miner has taken: it is offered again with a fee.
            match self.wallet.shared_renewal_waiting(&keys_text) {
                Ok(waiting) if waiting.any() => {
                    if self.shared_renew_again(t, &keys_text, &waiting) {
                        return;
                    }
                }
                Ok(_) => {}
                Err(why) => {
                    t.say(&format!("❌ {why}"));
                    return;
                }
            }
            t.say(" A coin not moved for seven years is swept. Renewing sends the coins");
            t.say(" back to the shared address as one new coin with a new seven-year count.");
            everything = matches!(
                t.ask("Renew every coin, or only those within a year of their date? (a = every coin, Enter = those near their date): ")
                    .to_lowercase()
                    .as_str(),
                "a" | "all"
            );
        } else {
            t.say(" Combining sends the smallest coins of the address, 200 at most, back to");
            t.say(" it as one coin. Where more are left, do it again once this is in a block.");
        }
        let Some(fee_units) = self.fee_typed(t, "Voluntary fee (press Enter for 0): ") else {
            return;
        };
        let Some((private_key, _, _)) = self.key_typed(t, KEY_PROMPT) else {
            return;
        };
        let question = if renewing {
            "Sign a transfer that renews these coins, as the first of two? Nothing is sent yet. (y/n): "
        } else {
            "Sign a transfer that combines these coins, as the first of two? Nothing is sent yet. (y/n): "
        };
        if !t.yes(question) {
            t.say("Nothing was signed.");
            return;
        }
        let begun = if renewing {
            (self.wallet).start_shared_renewal(&private_key, &keys_text, fee_units, everything)
        } else {
            (self.wallet).start_shared_combine(&private_key, &keys_text, fee_units)
        };
        let begun = match begun {
            Ok(begun) => begun,
            Err(why) => {
                t.say(&format!("❌ Not signed: {why}"));
                return;
            }
        };
        t.say(&format!("\n{LINE}"));
        for line in describe_shared_transfer(&begun) {
            t.say(&format!(" {line}"));
        }
        t.say(LINE);
        self.shared_write_begun(t, &begun);
        if renewing {
            t.say("   The coins are renewed only once another holder has signed this and it is");
            t.say("   in a block. The wallet that sends it notes it, and offers there to begin");
            t.say("   it again with a fee if no miner has taken it in three days.");
        }
    }

    /// Offers to begin again, with a fee, a renewal of a shared address's
    /// coins that this wallet sent and no miner took. True if the matter
    /// was settled here, whether or not anything was signed; false if the
    /// holder left it and goes on to renew as usual.
    fn shared_renew_again(
        &self,
        t: &mut Terminal,
        keys_text: &str,
        waiting: &RenewalWaiting,
    ) -> bool {
        let now = (self.wallet.now)();
        t.say(&format!(
            "\n ⚠️  {}.",
            waiting.describe(now, self.east_of_utc)
        ));
        let answer = t.ask(&format!(
            " Begin it again? Press Enter for a fee of {} CVN, type another fee, or type n to leave it: ",
            format_units(waiting.proposed_fee_units())
        ));
        if matches!(answer.to_lowercase().as_str(), "n" | "no") {
            t.say(" Left as it is.");
            return false;
        }
        let mut fee_units = waiting.proposed_fee_units();
        if !answer.is_empty() {
            match parse_cvn(&answer) {
                Ok(typed) if typed > 0 => fee_units = typed,
                Ok(_) => {
                    t.say(" A second try with no fee is the same as renewing again. Nothing was signed: choose this line once more, type n here, and renew as usual.");
                    return true;
                }
                Err(_) => {
                    t.say("❌ The fee must be a positive number, with at most 8 decimal places. Nothing was signed.");
                    return true;
                }
            }
        }
        let Some((private_key, _, _)) = self.key_typed(t, KEY_PROMPT) else {
            return true;
        };
        if !t.yes(&format!(
            "Sign a transfer that renews these coins again with a fee of {} CVN, as the first of two? Nothing is sent yet. (y/n): ",
            format_units(fee_units)
        )) {
            t.say("Nothing was signed.");
            return true;
        }
        // Of the coins just told of: the node is not asked again.
        let begun = match (self.wallet).start_shared_renewal_again_of(
            &private_key,
            keys_text,
            fee_units,
            waiting,
        ) {
            Ok(begun) => begun,
            Err(why) => {
                t.say(&format!("❌ Not signed: {why}"));
                return true;
            }
        };
        t.say(&format!("\n{LINE}"));
        for line in describe_shared_transfer(&begun) {
            t.say(&format!(" {line}"));
        }
        t.say(LINE);
        self.shared_write_begun(t, &begun);
        true
    }

    /// Writes a transfer one holder began to a file beside the settings
    /// file, and says where it is and what to do with it.
    fn shared_write_begun(&self, t: &mut Terminal, begun: &Transaction) {
        let name = shared_transfer_file_name(begun);
        let path = self
            .settings_file
            .parent()
            .unwrap_or(Path::new("."))
            .join(name);
        match std::fs::write(&path, begun.to_json()) {
            Ok(()) => {
                t.say("✅ Signed by one key. Nothing has been sent.");
                t.say(&format!(
                    "   The transfer is in the file {}",
                    path.display()
                ));
                t.say("   Give that file to another holder. It holds no private key. They choose");
                t.say("   \"Sign a transfer another holder began\" in this menu, and it is sent.");
            }
            Err(why) => t.say(&format!(
                "❌ Signed, but the file {} could not be written: {why}. Nothing was sent.",
                path.display()
            )),
        }
    }

    /// Reads a transfer another holder began from a file, as the name was
    /// typed or beside the settings file.
    fn shared_transfer_from_file(&self, t: &mut Terminal) -> Option<Transaction> {
        use std::io::Read;
        /// A transfer of the most coins and payments is well under this.
        const LARGEST: u64 = BEGUN_TRANSFER_MAX_BYTES as u64;
        let typed = t.ask("\nThe file of the transfer another holder began: ");
        let typed = typed.trim_matches('"');
        if typed.is_empty() {
            t.say("❌ No file given.");
            return None;
        }
        let beside = self
            .settings_file
            .parent()
            .unwrap_or(Path::new("."))
            .join(typed);
        let mut raw = Vec::new();
        let read = std::fs::File::open(typed)
            .or_else(|_| std::fs::File::open(&beside))
            .and_then(|file| file.take(LARGEST + 1).read_to_end(&mut raw));
        if let Err(why) = read {
            t.say(&format!("❌ The file could not be read: {why}."));
            return None;
        }
        match begun_shared_transfer(self.wallet.network, &raw) {
            Ok(begun) => Some(begun),
            Err(why) => {
                t.say(&format!("❌ Not signed: {why}."));
                None
            }
        }
    }

    fn shared_sign_and_send(&self, t: &mut Terminal) {
        // Nothing of it is shown, and no key is asked for, unless it is
        // what one holder signed: what is shown is then what is signed.
        let Some(begun) = self.shared_transfer_from_file(t) else {
            return;
        };
        t.say(&format!("\n{LINE}"));
        for line in describe_shared_transfer(&begun) {
            t.say(&format!(" {line}"));
        }
        t.say(LINE);
        t.say(" Check the address and the amount with the holder who began it, by voice");
        t.say(" or in person, before you sign.");
        let Some((private_key, _, _)) = self.key_typed(t, KEY_PROMPT) else {
            return;
        };
        if !t.yes("Sign and send this transfer? It cannot be undone. (y/n): ") {
            t.say("Nothing was sent.");
            return;
        }
        match self.wallet.complete_shared_transfer(&private_key, &begun) {
            Err(why) => t.say(&format!("❌ Not sent: {why}")),
            Ok(transfer) => t.say(&format!(
                "✅ Sent. Transfer ID: {}\n   It will confirm in one of the next blocks.",
                transfer.id
            )),
        }
    }

    fn show_balance(&self, t: &mut Terminal, own_address: &str) {
        let prompt = if own_address.is_empty() {
            "Address to check: "
        } else {
            "Address to check (press Enter for this machine's address): "
        };
        let mut address = t.ask(prompt);
        if address.is_empty() {
            address = own_address.to_string();
        }
        if address.is_empty() {
            t.say("❌ No address given.");
            return;
        }
        let nodes = &self.wallet.nodes;
        let Some(balance) = nodes.balance(&address) else {
            t.say("❌ No node answered. Start your miner or check your connection.");
            return;
        };
        t.say(&format!(
            "\n💰 Balance of {address}\n   {} CVN",
            number_as_g(balance)
        ));
        let Ok((coins, _)) = nodes.spendable_coins(&address) else {
            return;
        };
        let spendable = coins
            .iter()
            .fold(0i64, |sum, coin| sum.wrapping_add(coin.amount.units()));
        t.say(&format!(
            "   Ready to spend now: {} CVN in {} coin(s)",
            format_units(spendable),
            coins.len()
        ));
        if coins.len() > TX_MAX_INPUTS {
            t.say(&format!(
                "   One transfer can spend at most {TX_MAX_INPUTS} coins. \"Combine my coins\" in the menu merges them into fewer, larger coins."
            ));
        }
        let height = nodes.chain_height();
        for line in describe_coin_dates(
            self.wallet.network,
            &coins,
            height.unwrap_or(0),
            height.is_some(),
        ) {
            t.say(&format!("   {line}"));
        }
        // A renewal this wallet sent with no fee some days ago, whose coins
        // are still as they were.
        let now = (self.wallet.now)();
        let waiting = self.wallet.record.not_gone_through(&address, &coins, now);
        if waiting.any() {
            t.say(&format!(
                "   ⚠️  {}.",
                waiting.describe(now, self.east_of_utc)
            ));
            t.say("   \"Renew my coins\" in the menu offers to do that.");
        }
    }

    fn send(&self, t: &mut Terminal) {
        let network = self.wallet.network;
        let recipient = t.ask("\nRecipient address (CVN_...): ");
        if !looks_like_address(&recipient) {
            t.say("❌ That is not a valid CVN address.");
            return;
        }
        let amount_units = match parse_cvn(&t.ask("Amount of CVN to send: ")) {
            Ok(units) if units >= 1 => units,
            _ => {
                t.say("❌ The amount must be a number greater than zero, with at most 8 decimal places.");
                return;
            }
        };
        let Some(fee_units) = self.fee_typed(t, "Voluntary fee (press Enter for 0): ") else {
            return;
        };
        let Some((private_key, public_key, sender)) = self.key_typed(t, KEY_PROMPT) else {
            return;
        };

        // Giving is the sender's choice each time: nothing is suggested and
        // nothing is remembered. It is asked after the key, which is typed
        // unseen, and never before it: the question before the key has
        // always been the fee, and anyone answering from habit must not
        // find a question whose answer is shown where the key used to go.
        // What is typed here is never shown back if it is not an address.
        let mut gift_to = t.ask(
            "Give something to another address in the same transfer? Its address (press Enter for none): ",
        );
        let mut gift_units = 0i64;
        if !gift_to.is_empty() {
            if !looks_like_address(&gift_to) {
                t.say(&format!(
                    "❌ {}. Nothing was sent.",
                    GiftError::NotAnAddress
                ));
                return;
            }
            if gift_to == sender.trim() {
                t.say(&format!("❌ {}. Nothing was sent.", GiftError::ToTheSender));
                return;
            }
            let gift_text =
                t.ask("How much to give: an amount in CVN, or a share of the amount such as 10%: ");
            match gift_from_what_was_typed(network, &gift_to, &gift_text, &recipient, amount_units)
            {
                Ok((to, units)) => (gift_to, gift_units) = (to, units),
                Err(why) => {
                    t.say(&format!("❌ {why}. Nothing was sent."));
                    return;
                }
            }
        }

        t.say(&format!("\n{LINE}"));
        t.say(&format!(" From:   {sender}"));
        t.say(&format!(" To:     {recipient}"));
        t.say(&format!(" Amount: {} CVN", format_units(amount_units)));
        if gift_units > 0 {
            t.say(&format!(
                " Gift:   {} CVN to {gift_to}",
                format_units(gift_units)
            ));
        }
        t.say(&format!(" Fee:    {} CVN", format_units(fee_units)));
        if gift_units > 0 {
            t.say(&format!(
                " In all: {} CVN leaves this wallet (and change of less than {} CVN, if there is any)",
                format_units(
                    amount_units
                        .wrapping_add(gift_units)
                        .wrapping_add(fee_units)
                ),
                format_units(network.minimum_output_units())
            ));
        }
        t.say(LINE);
        if !t.yes("Send this transfer? It cannot be undone. (y/n): ") {
            t.say("Nothing was sent.");
            return;
        }

        let sent = if gift_units > 0 {
            self.wallet.send_transfer_with_gift(
                &private_key,
                &public_key,
                &recipient,
                amount_units,
                &gift_to,
                gift_units,
                fee_units,
            )
        } else {
            self.wallet.send_transfer(
                &private_key,
                &public_key,
                &recipient,
                amount_units,
                fee_units,
            )
        };
        match sent {
            Err(why) => t.say(&format!("❌ Not sent: {why}")),
            Ok(transfer) if gift_units > 0 => t.say(&format!(
                "✅ Sent, with {} CVN given to {gift_to}. Transfer ID: {}\n   It will confirm in one of the next blocks.",
                format_units(gift_units),
                transfer.id
            )),
            Ok(transfer) => t.say(&format!(
                "✅ Sent. Transfer ID: {}\n   It will confirm in one of the next blocks.",
                transfer.id
            )),
        }
    }

    /// Sends back to their own address the coins that are near their
    /// seven-year date, and those with a fifth set aside. Each becomes a
    /// new coin with a new seven-year count and nothing set aside.
    fn renew(&self, t: &mut Terminal) {
        t.say("");
        t.say(" A coin that has not been spent for seven years has a fifth of its value");
        t.say(" set aside, or all of it if it is too small to lose a fifth. What is set");
        t.say(" aside stays yours for seven more years and then goes to the vault.");
        t.say(" Spending the coin, even to your own address, makes it a new coin with a");
        t.say(" new seven-year count, and takes back anything that was set aside on it.");
        t.say(" Renewing sends back to your own address the coins that are within a year");
        t.say(" of their date and those with something set aside. No fee is needed. Your");
        t.say(" balance does not change, apart from any fee you choose to pay.");
        t.say("");

        let Some((private_key, public_key, address)) = self.key_typed(t, KEY_PROMPT) else {
            return;
        };
        let nodes = &self.wallet.nodes;
        // The coins are asked for once. What is shown below, and what is
        // signed after the yes, are both of this one answer.
        let (coins, gateway) = match nodes.spendable_coins(&address) {
            Ok(answered) => answered,
            Err(why) => {
                t.say(&format!("❌ {why}"));
                return;
            }
        };
        // First, a renewal sent some days ago that has not gone through:
        // the wallet offers to send it again with a small fee.
        let now = (self.wallet.now)();
        if self.renew_again(
            t,
            &private_key,
            &public_key,
            &address,
            (&coins, &gateway),
            now,
        ) {
            return;
        }
        let earliest = earliest_sweep_block(&coins);
        if earliest == 0 {
            t.say(&format!(
                "\n {address} holds no coin with a seven-year date. There is nothing to renew."
            ));
            return;
        }
        let Some(height) = nodes.chain_height() else {
            t.say("❌ No node could say what the newest block is. Start your miner or check your connection.");
            return;
        };
        let away = describe_blocks_away(earliest.wrapping_sub(height));
        let mut everything = false;
        let mut groups = plan_renewal(&coins, height, RENEW_HORIZON_BLOCKS);
        if groups.is_empty() {
            t.say(&format!(
                "\n No coin of {address} is within a year of its date."
            ));
            t.say(&format!(
                " The earliest is the end of block #{earliest}, {away} from now. Nothing needs renewing yet."
            ));
            if !t.yes("Renew every coin anyway? (y/n): ") {
                t.say("Nothing was sent.");
                return;
            }
            everything = true;
            groups = plan_renewal(&coins, height, 0);
        }
        if earliest.wrapping_sub(height) <= RENEW_URGENT_BLOCKS {
            t.say(
                "\n A date is less than two days away. A renewal with no fee waits its turn when",
            );
            t.say(" blocks are full; a small fee, such as 0.001, makes sure it is mined in time.");
        }
        let Some(fee_units) = self.fee_typed(t, "Voluntary fee per transfer (press Enter for 0): ")
        else {
            return;
        };
        let renewing: usize = groups.iter().map(Vec::len).sum();
        let taking_back = groups
            .iter()
            .flatten()
            .fold(0i64, |sum, coin| sum.wrapping_add(coin.held_units));
        t.say(&format!("\n{LINE}"));
        t.say(&format!(" Wallet:          {address}"));
        t.say(&format!(" Coins to renew:  {renewing} of {}", coins.len()));
        if taking_back > 0 {
            t.say(&format!(
                " To take back:    {} CVN that had been set aside on them",
                format_units(taking_back)
            ));
        }
        t.say(&format!(
            " Earliest date:   end of block #{earliest}, {away} from now"
        ));
        t.say(&format!(
            " Transfers:       {}, each back to this same address as one new coin",
            groups.len()
        ));
        t.say(&format!(
            " Total fee:       {} CVN",
            format_units(fee_units.wrapping_mul(groups.len() as i64))
        ));
        t.say(LINE);
        if !t.yes("Renew these coins? (y/n): ") {
            t.say("Nothing was sent.");
            return;
        }
        let (result, stopped) = self.wallet.renew_coins_of(
            &private_key,
            &public_key,
            fee_units,
            everything,
            &coins,
            &gateway,
            Some(height),
        );
        if !result.transfers.is_empty() {
            t.say(&format!(
                "✅ {}",
                result.summary(&self.wallet.record.shown_path())
            ));
        }
        if let Err(why) = stopped {
            t.say(&format!("❌ {why}"));
        }
    }

    /// Deals with a renewal this wallet sent some days ago whose coins are
    /// still as they were. It says so, asks what fee a second try should
    /// pay, shows what would be sent and what it would cost in all, and
    /// sends it only on a plain yes. It reports whether the matter was
    /// dealt with here; when there was no such renewal, or the owner chose
    /// to leave it, it reports false and renewing goes on as usual (Go:
    /// `textWalletRenewAgain`).
    fn renew_again(
        &self,
        t: &mut Terminal,
        private_key: &str,
        public_key: &str,
        address: &str,
        (coins, gateway): (&[SpendableCoin], &str),
        now: i64,
    ) -> bool {
        let waiting = self.wallet.record.not_gone_through(address, coins, now);
        if !waiting.any() {
            return false;
        }
        t.say(&format!(
            "\n ⚠️  {}.",
            waiting.describe(now, self.east_of_utc)
        ));
        let answer = t.ask(&format!(
            " Send it again? Press Enter for a fee of {} CVN for each transfer, type another fee, or type n to leave it: ",
            format_units(waiting.proposed_fee_units())
        ));
        if matches!(answer.to_lowercase().as_str(), "n" | "no") {
            t.say(" Left as it is.");
            return false;
        }
        let mut fee_units = waiting.proposed_fee_units();
        if !answer.is_empty() {
            match parse_cvn(&answer) {
                Err(_) => {
                    t.say("❌ The fee must be a positive number, with at most 8 decimal places. Nothing was sent.");
                    return true;
                }
                Ok(0) => {
                    t.say(" A second try with no fee is the same as renewing again. Nothing was sent: choose \"Renew my coins\" once more, type n here, and renew as usual.");
                    return true;
                }
                Ok(typed) => fee_units = typed,
            }
        }
        t.say(&format!("\n{LINE}"));
        t.say(&format!(" Wallet:              {address}"));
        t.say(&format!(" Coins to send again: {}", waiting.coins.len()));
        t.say(&format!(
            " Transfers:           {}, each back to this same address as one new coin",
            waiting.transfers()
        ));
        t.say(&format!(
            " Fee for each:        {} CVN",
            format_units(fee_units)
        ));
        t.say(&format!(
            " Total fee:           {} CVN",
            format_units(waiting.total_fee_units(fee_units))
        ));
        t.say(LINE);
        if !t.yes("Send this renewal again? (y/n): ") {
            t.say("Nothing was sent.");
            return true;
        }
        let (result, stopped) =
            self.wallet
                .renew_again_of(private_key, public_key, fee_units, now, coins, gateway);
        if !result.transfers.is_empty() {
            t.say(&format!(
                "✅ {}",
                result.summary(&self.wallet.record.shown_path())
            ));
        }
        if let Err(why) = stopped {
            t.say(&format!("❌ {why}"));
        }
        true
    }

    /// Merges a wallet's many coins into a few large ones.
    fn combine(&self, t: &mut Terminal) {
        t.say("");
        t.say(" A wallet holds its balance as separate coins: a miner receives one for");
        t.say(&format!(
            " every block won. One transfer can spend at most {TX_MAX_INPUTS} of them. Combining"
        ));
        t.say(" sends your coins back to your own address as a few large coins. Your");
        t.say(" balance does not change, apart from any fee you choose to pay.");
        t.say("");

        let Some((private_key, public_key, address)) = self.key_typed(t, KEY_PROMPT) else {
            return;
        };
        // The coins are asked for once. What is shown below, and what is
        // signed after the yes, are both of this one answer.
        let (coins, gateway) = match self.wallet.nodes.spendable_coins(&address) {
            Ok(answered) => answered,
            Err(why) => {
                t.say(&format!("❌ {why}"));
                return;
            }
        };
        let groups = plan_combine(&coins);
        if groups.is_empty() {
            t.say(&format!(
                "\n {address} holds {} coin(s) ready to spend. There is nothing to combine.",
                coins.len()
            ));
            return;
        }
        let Some(fee_units) = self.fee_typed(t, "Voluntary fee per transfer (press Enter for 0): ")
        else {
            return;
        };
        let combining: usize = groups.iter().map(Vec::len).sum();
        t.say(&format!("\n{LINE}"));
        t.say(&format!(" Wallet:        {address}"));
        t.say(&format!(" Coins now:     {}", coins.len()));
        t.say(&format!(
            " Coins after:   {}",
            coins.len() - combining + groups.len()
        ));
        t.say(&format!(
            " Transfers:     {}, each back to this same address",
            groups.len()
        ));
        t.say(&format!(
            " Total fee:     {} CVN",
            format_units(fee_units.wrapping_mul(groups.len() as i64))
        ));
        t.say(LINE);
        if !t.yes("Combine these coins? (y/n): ") {
            t.say("Nothing was sent.");
            return;
        }
        let (result, stopped) =
            self.wallet
                .combine_coins_of(&private_key, &public_key, fee_units, &coins, &gateway);
        if !result.transfers.is_empty() {
            t.say(&format!("✅ {}", result.summary()));
        }
        if let Err(why) = stopped {
            t.say(&format!("❌ {why}"));
        }
    }

    fn create(&self, t: &mut Terminal, own_address: &str) {
        let Some((private_key, public_key, address)) = new_key_pair(self.random_bytes) else {
            t.say("❌ Could not create a wallet: this machine gave no random numbers");
            return;
        };
        t.say(&format!("\n{RULE}"));
        t.say(" NEW WALLET");
        t.say(RULE);
        t.say(&format!(" Address (safe to share):  {address}"));
        t.say(&format!(" Public key:               {public_key}"));
        t.say(&format!(" PRIVATE KEY (keep secret): {private_key}"));
        for line in recovery_words_lines(&private_key) {
            t.say(&line);
        }
        t.say(LINE);
        t.say(" ⚠️  Write the 24 words down now, on paper, in order. They are the");
        t.say("    private key written another way, with a check that catches a");
        t.say("    wrong word. Nothing is saved anywhere, and without the words or");
        t.say("    the key the coins at this address can never be spent.");
        t.say(RULE);

        let question = if own_address.is_empty() {
            "Use this address for mining on this machine? (y/n): ".to_string()
        } else {
            format!(
                "Replace this machine's mining address ({own_address}) with the new one? (y/n): "
            )
        };
        if !t.yes(&question) {
            t.say("miner_config.json was left as it is.");
            return;
        }
        if let Err(why) = (self.save_miner_address)(&address) {
            t.say(&format!("❌ Could not write miner_config.json: {why}"));
            return;
        }
        t.say("✅ Saved. Restart the miner for it to pay rewards to the new address.");
    }

    /// The menu for keeping a key: its recovery words, and a copy on this
    /// computer locked with a password.
    ///
    /// Go: one key can be saved. Here more can, each under a password of
    /// its own. With none or one saved, every line is the Go program's.
    fn keys_menu(&self, t: &mut Terminal) {
        t.say("");
        let saved = self.keys.addresses();
        match saved.as_slice() {
            [] => t.say(" No key is saved on this computer."),
            [address] => t.say(&format!(
                " A key is saved on this computer for {address} (in {SAVED_KEY_FILE})."
            )),
            several => {
                t.say(&format!(
                    " {} keys are saved on this computer (in {SAVED_KEY_FILE}), each under its own password:",
                    several.len()
                ));
                for (place, address) in several.iter().enumerate() {
                    t.say(&format!("   {}. {address}", place + 1));
                }
            }
        }
        t.say(" a. Show the 24 recovery words of a private key");
        t.say(" b. Check recovery words I have written down");
        t.say(" c. Save a key on this computer, locked with a password");
        t.say(" d. Remove the saved key from this computer");
        t.say(" (anything else goes back)");
        match t.ask("Choose a-d: ").to_lowercase().as_str() {
            "a" => {
                let typed = t.ask_unseen(KEY_PROMPT);
                let (private_key, public_key) = match self.keys.signing_key_from(&typed) {
                    Ok((private_key, public_key)) => (Zeroizing::new(private_key), public_key),
                    Err(why) => {
                        t.say(&format!("❌ {why}"));
                        return;
                    }
                };
                // The address is shown with the words, so that words
                // written down for the wrong key are noticed before they
                // are relied on.
                let address = address_of_public_key(&public_key).unwrap_or_default();
                t.say("");
                t.say(&format!(
                    " These are the words for the address {}",
                    address.trim()
                ));
                t.say(" Check that it is your address before you write them down.");
                for line in recovery_words_lines(&private_key) {
                    t.say(&line);
                }
                t.say(" Write them on paper, in order. Anyone who has them has the coins.");
            }
            "b" => {
                let typed = t.ask_unseen(
                    "The 24 words, with spaces between them (not shown while typing): ",
                );
                let private_key = match key_from_recovery_words(&String::from_utf8_lossy(&typed)) {
                    Ok(key) => key,
                    Err(why) => {
                        t.say(&format!("❌ {why}."));
                        return;
                    }
                };
                let public_key =
                    match private_key_bytes(&private_key).and_then(|key| public_key_as_go(&key)) {
                        Ok(key) => key,
                        Err(why) => {
                            t.say(&format!("❌ {why}"));
                            return;
                        }
                    };
                let address = address_of_public_key(&public_key).unwrap_or_default();
                t.say(&format!(
                    "✅ The words are right. They are the key of {}",
                    address.trim()
                ));
            }
            "c" => {
                let typed = t.ask_unseen(
                    "Private key or 24 recovery words to save (not shown while typing): ",
                );
                let private_key = match self.keys.signing_key_from(&typed) {
                    Ok((private_key, _)) => Zeroizing::new(private_key),
                    Err(why) => {
                        t.say(&format!("❌ {why}"));
                        return;
                    }
                };
                let password = t.ask_unseen(&format!(
                    "Choose a password, at least {SAVED_KEY_MIN_PASSWORD} characters (not shown while typing): "
                ));
                if password != t.ask_unseen("The same password again: ") {
                    t.say("❌ The two passwords were not the same. Nothing was saved.");
                    return;
                }
                match self.keys.save(&private_key, &password, self.random_bytes) {
                    Err(why) => t.say(&format!("❌ {why}. Nothing was saved.")),
                    Ok(address) => {
                        t.say(&format!(
                            "✅ Saved in {SAVED_KEY_FILE}, locked with your password, for {address}"
                        ));
                        t.say("   From now on, where a wallet asks for the private key you can type the password.");
                        t.say("   This file is not a backup. If this computer is lost, or the password forgotten,");
                        t.say("   only the 24 recovery words (or the private key) on paper bring the coins back.");
                        let now = self.keys.addresses().len();
                        if now > 1 {
                            t.say(&format!(
                                "   {now} keys are saved here now. The password you type picks the key: each has its own."
                            ));
                        }
                    }
                }
            }
            "d" if saved.len() > 1 => self.remove_one_of(t, &saved),
            "d" => {
                if self.keys.address().is_none() {
                    t.say("There is no saved key to remove.");
                    return;
                }
                if !t.yes("Remove the saved key? Make sure you have the recovery words on paper first. (y/n): ") {
                    t.say("The saved key was left as it is.");
                    return;
                }
                match self.keys.remove() {
                    Err(why) => t.say(&format!("❌ {why}")),
                    Ok(()) => t.say("✅ The saved key was removed from this computer."),
                }
            }
            _ => {}
        }
    }

    /// Removes one of several saved keys, or all of them, as its owner
    /// chooses. The Go program has no such question: it saves one key.
    fn remove_one_of(&self, t: &mut Terminal, saved: &[String]) {
        let chosen = t
            .ask(&format!(
                "Which saved key? Its number (1-{}), or all: ",
                saved.len()
            ))
            .to_lowercase();
        if chosen == "all" {
            if !t.yes(&format!(
                "Remove all {} saved keys? Make sure you have the recovery words of each on paper first. (y/n): ",
                saved.len()
            )) {
                t.say("The saved keys were left as they are.");
                return;
            }
            match self.keys.remove() {
                Err(why) => t.say(&format!("❌ {why}")),
                Ok(()) => t.say("✅ The saved keys were removed from this computer."),
            }
            return;
        }
        let address = match chosen.parse::<usize>() {
            Ok(number) if (1..=saved.len()).contains(&number) => &saved[number - 1],
            _ => {
                t.say("❌ That is not one of the saved keys. Nothing was removed.");
                return;
            }
        };
        if !t.yes(&format!(
            "Remove the saved key of {address}? Make sure you have its recovery words on paper first. (y/n): "
        )) {
            t.say("The saved keys were left as they are.");
            return;
        }
        match self.keys.remove_one(address) {
            Err(why) => t.say(&format!("❌ {why}")),
            Ok(true) => t.say(&format!(
                "✅ The saved key of {address} was removed from this computer."
            )),
            Ok(false) => t.say("❌ That key is no longer saved here. Nothing was removed."),
        }
    }
}
