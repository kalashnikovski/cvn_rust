//! The signing program: builds and signs transfers without a connection.
//! See `Cargo.toml` for what it is for.
//!
//! It takes the commands of the Go repository's `exchange_example.py` and
//! builds, from the same coins, payments, fee and date, the same transfer
//! to the letter (`tests/by_hand.rs` holds it to that script's answers).
//! Where the two differ:
//!
//! - A network this program does not know is refused. The script signs
//!   for any name it is given.
//! - A transfer is checked by the rules a node checks it by
//!   (`check_transfer_standalone`), not by a second writing of them.
//! - A new key's file may be opened by its owner alone on Windows too.
//! - What was not done is said beside the output, not in it, so that an
//!   output sent on to a file never holds a refusal.
//!
//! Nothing a key's file holds is ever written out, whether the file holds
//! a key or not, and a key read is wiped from memory when it has been
//! used.

use std::collections::HashSet;
use std::io::Write;
use std::path::Path;

use cvn_core::address::{
    address_checksum, address_of_public_key, address_of_shared_keys, looks_like_address,
    shared_keys_text,
};
use cvn_core::amount::{Amount, MAX_AMOUNT_UNITS, add_units, format_units, parse_cvn};
use cvn_core::economics::{TX_MAX_INPUTS, TX_MAX_OUTPUTS};
use cvn_core::hash::{hex_lower, is_lower_hex, sha256};
use cvn_core::network::Network;
use cvn_core::signature::{is_lower_form, public_key_of, sign, verify_signature};
use cvn_core::transfer::{TransferError, check_transfer_standalone, transaction_id};
use cvn_core::wallet::{
    SpendableCoin, build_shared_renewal, read_spendable_coins, sign_shared_transfer, sign_transfer,
    start_shared_transfer, wallet_input,
};
use cvn_core::wire::{Input, Output, Transaction, decode_transfer_from_peer, transaction_to_json};
use cvn_wallet::actions::{begun_shared_transfer, describe_shared_transfer};
use cvn_wallet::keys::{RandomBytes, new_key_pair};
use cvn_wallet::record::write_new_private;
use zeroize::Zeroizing;

/// What the program takes from the machine it runs on.
pub struct Outside<'a> {
    /// The time, in seconds since 1970, a transfer built now is dated.
    pub now: &'a dyn Fn() -> i64,
    /// Thirty-two bytes nobody could guess, or nothing if the machine
    /// gives none.
    pub random_bytes: RandomBytes<'a>,
}

/// What the program says when it is asked nothing, or for help.
const HELP: &str = "\
cvn_sign builds and signs CVN transfers. It opens no connection: the coins
come from a file and the signed transfer goes to the output, so it can run
on a machine with no network. EXCHANGE_GUIDE.md says how to use it.

  cvn_sign selftest
      Checks every step against answers worked out by the node.
  cvn_sign new-key FILE
      Makes a new key in a new file, which only its owner may open. The
      key is never shown. A file that is there is never written over.
  cvn_sign address FILE
      The address of the key in a file.
  cvn_sign check ADDRESS
      Whether a text is a CVN address. Ends with 0 if it is, 1 if not.
  cvn_sign build --network NAME --key FILE --coins FILE [--fee CVN]
                 --pay ADDRESS=CVN [--pay ADDRESS=CVN ...]
      Builds and signs a transfer. The coins' file is a node's answer to
      /utxos?address=A for the key's address. The transfer alone is the
      output: hand it to a node's POST /transaction. What it spends, pays
      and leaves as a fee is said beside it.
  cvn_sign verify --network NAME FILE
      Whether the transfer in a file is sound, as far as can be told
      without the chain. Ends with 0 if it is, 1 if not.

An address three keys share, of which any two spend. The test network has
such addresses from its first block; on a network that has none, the last
three of these refuse.

  cvn_sign public-key FILE
      The public key of the key in a file, to give to the other holders.
      It spends nothing.
  cvn_sign shared-address KEY KEY KEY
      The address three public keys share, and on the next line its keys
      line, which every holder keeps: the coins are not spent without it.
  cvn_sign build-shared --network NAME --keys KEYSLINE --key FILE
                 --coins FILE [--fee CVN] --pay ADDRESS=CVN [--pay ...]
      Builds a transfer from the shared address and signs it with one of
      its keys. The output is not yet a transfer a node takes: it goes to
      the holder of another of the keys.
  cvn_sign renew-shared --network NAME --keys KEYSLINE --key FILE
                 --coins FILE [--fee CVN]
      Builds a transfer that pays nobody: every coin in the file (200 at
      most) comes back to the shared address as one new coin, with a new
      seven-year count. Combining its coins and renewing them are both
      this. It is signed with one of the keys and goes to the holder of
      another, as the output of build-shared does.
  cvn_sign sign-shared --network NAME --key FILE FILE
      Adds the second signature to the transfer in a file, which another
      holder began. What it pays is said beside the output; read it, and
      hand the output to a node only if it is what was agreed.

Amounts are in CVN, with up to 8 decimal places. A key's file holds the
private key as 64 characters of 0-9 and a-f on one line.
";

/// Which options each command takes, and how many other words.
const COMMANDS: [(&str, &[&str], usize); 11] = [
    ("public-key", &[], 1),
    ("shared-address", &[], 3),
    (
        "build-shared",
        &["network", "keys", "key", "coins", "fee", "pay"],
        0,
    ),
    (
        "renew-shared",
        &["network", "keys", "key", "coins", "fee"],
        0,
    ),
    ("sign-shared", &["network", "key"], 1),
    ("selftest", &[], 0),
    ("new-key", &[], 1),
    ("address", &[], 1),
    ("check", &[], 1),
    ("build", &["network", "key", "coins", "fee", "pay"], 0),
    ("verify", &["network"], 1),
];

/// Why something was not done, in words for whoever asked.
type NotDone = String;

/// Does what the words after the program's name ask, and gives the answer
/// the program ends with: 0 done, 1 "no" (an address or a transfer that
/// is not sound, or a check of itself that does not agree), 2 not done.
pub fn run(
    arguments: &[String],
    outside: &Outside,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    match asked(arguments, outside, out, err) {
        Ok(answer) => answer,
        Err(why) => {
            let _ = writeln!(err, "Not done: {why}");
            2
        }
    }
}

/// The words after a command, sorted into its options, its payments and
/// the rest.
#[derive(Default)]
struct Words {
    options: Vec<(String, String)>,
    pays: Vec<String>,
    plain: Vec<String>,
}

impl Words {
    fn option(&self, name: &str) -> Option<&str> {
        self.options
            .iter()
            .find(|(given, _)| given == name)
            .map(|(_, value)| value.as_str())
    }

    fn needed(&self, command: &str, name: &str) -> Result<&str, NotDone> {
        self.option(name)
            .ok_or_else(|| format!("{command} needs --{name}"))
    }
}

fn sort_words(command: &str, known: &[&str], rest: &[String]) -> Result<Words, NotDone> {
    let mut words = Words::default();
    let mut rest = rest.iter();
    while let Some(word) = rest.next() {
        let Some(name) = word.strip_prefix("--") else {
            words.plain.push(word.clone());
            continue;
        };
        if !known.contains(&name) {
            return Err(format!("{word} is not an option of {command}"));
        }
        let value = rest
            .next()
            .filter(|value| !value.starts_with("--"))
            .ok_or_else(|| format!("{word} needs a value after it"))?;
        if name == "pay" {
            words.pays.push(value.clone());
        } else if words.option(name).is_some() {
            return Err(format!("{word} was given twice"));
        } else {
            words.options.push((name.to_string(), value.clone()));
        }
    }
    Ok(words)
}

fn asked(
    arguments: &[String],
    outside: &Outside,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<i32, NotDone> {
    let Some((command, rest)) = arguments.split_first() else {
        return said(out, HELP);
    };
    if matches!(command.as_str(), "-h" | "--help" | "help") {
        return said(out, HELP);
    }
    let Some((_, known, names)) = COMMANDS.iter().find(|(name, _, _)| name == command) else {
        return Err(format!(
            "{command} is not a command this program knows. Run it with --help."
        ));
    };
    let words = sort_words(command, known, rest)?;
    if words.plain.len() != *names {
        return Err(format!(
            "{command} takes {names} name{} after it; see --help",
            if *names == 1 { "" } else { "s" }
        ));
    }
    match command.as_str() {
        "selftest" => selftest(out),
        "new-key" => new_key(&words.plain[0], outside, out),
        "address" => {
            let key = read_key(&words.plain[0])?;
            said(out, &format!("{}\n", address_of_key(&key)?))
        }
        "check" => {
            if looks_like_address(&words.plain[0]) {
                said(out, "That is a CVN address.\n")
            } else {
                said(out, "That is NOT a CVN address.\n").map(|_| 1)
            }
        }
        "build" => build(&words, outside, out, err),
        "public-key" => {
            let key = read_key(&words.plain[0])?;
            let public_key = public_key_of(&key).map_err(|why| why.to_string())?;
            said(out, &format!("{public_key}\n"))
        }
        "shared-address" => {
            let plain = &words.plain;
            let (address, keys_line) = shared_address(&plain[0], &plain[1], &plain[2])?;
            said(out, &format!("{address}\n{keys_line}\n"))
        }
        "build-shared" => build_shared(&words, outside, out, err),
        "renew-shared" => renew_shared(&words, outside, out, err),
        "sign-shared" => sign_shared(&words, out, err),
        _ => verify(&words, out),
    }
}

/// Writes to the output and answers 0.
fn said(out: &mut dyn Write, text: &str) -> Result<i32, NotDone> {
    out.write_all(text.as_bytes())
        .map_err(|why| format!("the output could not be written ({})", why.kind()))?;
    Ok(0)
}

/// The most of a file that is read for a list of coins or a transfer.
/// The most coins a transfer spends, as a node lists them, are well
/// under it.
const FILE_MAX_BYTES: usize = 8 * 1024 * 1024;

/// The most of a file that is read for a key: a key is one line of 64
/// characters.
const KEY_FILE_MAX_BYTES: usize = 4096;

/// A file's bytes. If it cannot be read, only its name and the kind of
/// failure are said.
fn read_file(path: &str) -> Result<Zeroizing<Vec<u8>>, NotDone> {
    read_file_up_to(path, FILE_MAX_BYTES)
}

/// A file's bytes, of which no more than `most` are read: a larger file,
/// or one that has no end, is refused and not taken into memory (the
/// third round of outside review, part R10, F-03). The room for it is
/// taken once, so that what is read lies in one place and is wiped from
/// it.
fn read_file_up_to(path: &str, most: usize) -> Result<Zeroizing<Vec<u8>>, NotDone> {
    use std::io::Read;
    let not_read = |why: std::io::Error| format!("{path} could not be read ({})", why.kind());
    let mut file = std::fs::File::open(Path::new(path)).map_err(not_read)?;
    // A small file is not given the room of the largest.
    let room = match file.metadata() {
        Ok(about) => usize::try_from(about.len()).map_or(most, |length| length.min(most)),
        Err(_) => most,
    };
    let mut held = Zeroizing::new(vec![0u8; room + 1]);
    let mut read = 0;
    loop {
        if read == held.len() {
            if read > most {
                return Err(format!(
                    "{path} is larger than anything this program reads ({most} bytes at most)"
                ));
            }
            // The file grew, or said nothing of its length: room for the
            // most is taken, and what was read is wiped where it lay.
            let mut larger = Zeroizing::new(vec![0u8; most + 1]);
            larger[..read].copy_from_slice(&held);
            held = larger;
        }
        match file.read(&mut held[read..]) {
            Ok(0) => break,
            Ok(more) => read += more,
            Err(why) if why.kind() == std::io::ErrorKind::Interrupted => {}
            Err(why) => return Err(not_read(why)),
        }
    }
    held.truncate(read);
    Ok(held)
}

/// Reads a key's file. Nothing of what the file holds is ever shown,
/// whether it holds a key or not.
fn read_key(path: &str) -> Result<Zeroizing<String>, NotDone> {
    let held = read_file_up_to(path, KEY_FILE_MAX_BYTES)?;
    let mut key = Zeroizing::new(String::with_capacity(64));
    if let Ok(text) = std::str::from_utf8(&held) {
        let text = text.trim();
        if text.len() == 64 {
            key.extend(text.chars().map(|c| c.to_ascii_lowercase()));
        }
    }
    if !is_lower_hex(&key, 64) {
        return Err(format!(
            "{path} does not hold a private key (64 characters of 0-9 and a-f on one line)"
        ));
    }
    Ok(key)
}

/// The address a private key pays from.
fn address_of_key(private_key_hex: &str) -> Result<String, NotDone> {
    let public_key = public_key_of(private_key_hex).map_err(|why| why.to_string())?;
    address_of_public_key(&public_key).map_err(|why| why.to_string())
}

/// `new-key FILE`: a key from the operating system's own randomness, in a
/// new file that only its owner may open. The key is never shown.
fn new_key(path: &str, outside: &Outside, out: &mut dyn Write) -> Result<i32, NotDone> {
    let (private_key, _, address) =
        new_key_pair(outside.random_bytes).ok_or("this machine gave no random numbers")?;
    // The line is given its room before the key is put in it, so that the
    // key is not left behind where a smaller room was (F-04).
    let private_key = Zeroizing::new(private_key);
    let mut line = Zeroizing::new(String::with_capacity(private_key.len() + 1));
    line.push_str(&private_key);
    line.push('\n');
    write_new_private(Path::new(path), line.as_bytes()).map_err(|why| {
        if why.kind() == std::io::ErrorKind::AlreadyExists {
            format!("{path} is there already, and a key is never written over a file")
        } else {
            format!("{path} could not be written ({})", why.kind())
        }
    })?;
    said(
        out,
        &format!(
            "The key is in {path} and was not shown. Keep that file safe, and a copy of it safer.\nIts address: {address}\n"
        ),
    )
}

/// Reads the sender's coins as a node's `/utxos` lists them, and refuses
/// a list any coin of which is not as a node writes it. Amounts are whole
/// units; one in CVN, or with a decimal point, is refused and never
/// rounded. `null` in place of the list is no coins.
fn read_coins(data: &[u8]) -> Result<Vec<SpendableCoin>, NotDone> {
    const NOT_A_COIN: &str = "a coin in the list is not as a node's /utxos writes it: tx_id, output_index and amount, the amount in whole units";
    let is_a_list = data
        .iter()
        .find(|byte| !byte.is_ascii_whitespace())
        .is_some_and(|byte| *byte == b'[');
    let coins = match read_spendable_coins(data) {
        Ok(coins) if is_a_list || coins.is_empty() => coins,
        Err(_) if is_a_list => return Err(NOT_A_COIN.to_string()),
        _ => return Err("the coins must be a list, as a node's /utxos answers".to_string()),
    };
    let mut named = HashSet::new();
    for coin in &coins {
        if coin.tx_id.is_empty() || coin.index < 0 || !coin.amount.is_spendable() {
            return Err(NOT_A_COIN.to_string());
        }
        if !named.insert((coin.tx_id.as_str(), coin.index)) {
            return Err(format!(
                "the coin {}:{} is in the list twice",
                coin.tx_id, coin.index
            ));
        }
    }
    Ok(coins)
}

/// Builds and signs a transfer dated `timestamp`.
///
/// Each coin is spent whole; its amount already counts anything a sweep
/// has set aside on it, and is the figure the transfer must state. Every
/// coin a transfer spends must belong to the one key that signs it. The
/// largest coins are spent first. What is left over goes back to the
/// sender as one more coin. Change smaller than the smallest coin cannot
/// be made into a coin and is added to the fee, as the wallet does. A
/// transfer makes at most 50 coins, so with 50 payments there is no room
/// for change: the coins must then add up exactly, and anything else is
/// refused and not given away.
pub fn build_transfer(
    network: &Network,
    private_key_hex: &str,
    coins: &[SpendableCoin],
    payments: &[(String, i64)],
    fee_units: i64,
    timestamp: i64,
) -> Result<Transaction, NotDone> {
    let public_key = public_key_of(private_key_hex).map_err(|why| why.to_string())?;
    let sender = address_of_public_key(&public_key).map_err(|why| why.to_string())?;
    let (inputs, outputs, fee_units) = choose(network, &sender, coins, payments, fee_units)?;
    sign_transfer(
        network,
        private_key_hex,
        &public_key,
        &sender,
        inputs,
        outputs,
        fee_units,
        timestamp,
    )
    .map_err(|why| format!("the transfer just built is not valid: {why}"))
}

/// The coins a transfer spends and the coins it makes, and its fee with
/// any change too small to be a coin added to it. See [`build_transfer`].
fn choose(
    network: &Network,
    sender: &str,
    coins: &[SpendableCoin],
    payments: &[(String, i64)],
    fee_units: i64,
) -> Result<(Vec<Input>, Vec<Output>, i64), NotDone> {
    if payments.is_empty() || payments.len() > TX_MAX_OUTPUTS {
        return Err(format!("a transfer makes 1 to {TX_MAX_OUTPUTS} coins"));
    }
    let minimum = network.minimum_output_units();
    let mut needed = fee_units;
    if !Amount::from_units(fee_units).is_valid_fee() {
        return Err("a fee is a whole number of units, nought or more".to_string());
    }
    for (address, units) in payments {
        if !looks_like_address(address) {
            return Err(format!("{address} is not a CVN address"));
        }
        if !(minimum..=MAX_AMOUNT_UNITS).contains(units) {
            return Err(format!(
                "a payment must be at least {} CVN, in whole units",
                format_units(minimum)
            ));
        }
        needed = add_units(needed, *units).map_err(|why| why.to_string())?;
    }
    let mut largest_first: Vec<&SpendableCoin> = coins.iter().collect();
    largest_first.sort_by(|a, b| {
        (b.amount.units().cmp(&a.amount.units()))
            .then_with(|| a.tx_id.cmp(&b.tx_id))
            .then_with(|| a.index.cmp(&b.index))
    });
    let (mut inputs, mut gathered) = (Vec::new(), 0i64);
    for coin in largest_first {
        if gathered >= needed || inputs.len() >= TX_MAX_INPUTS {
            break;
        }
        inputs.push(wallet_input(coin));
        gathered = add_units(gathered, coin.amount.units()).map_err(|why| why.to_string())?;
    }
    if gathered < needed {
        return Err(format!(
            "this needs {} CVN and the coins given add up to {} CVN in the {} largest",
            format_units(needed),
            format_units(gathered),
            inputs.len()
        ));
    }
    let mut outputs: Vec<Output> = payments
        .iter()
        .map(|(address, units)| Output {
            recipient: address.clone(),
            amount: Amount::from_units(*units),
        })
        .collect();
    let mut fee_units = fee_units;
    let change = gathered - needed;
    if change >= minimum {
        if outputs.len() >= TX_MAX_OUTPUTS {
            return Err(format!(
                "{} CVN would be left over and a transfer with {TX_MAX_OUTPUTS} payments has no room for change. Make {} payments, or fewer, in one transfer",
                format_units(change),
                TX_MAX_OUTPUTS - 1
            ));
        }
        outputs.push(Output {
            recipient: sender.to_string(),
            amount: Amount::from_units(change),
        });
    } else {
        fee_units += change;
    }
    Ok((inputs, outputs, fee_units))
}

/// The address three public keys share, and its keys line.
pub fn shared_address(first: &str, second: &str, third: &str) -> Result<(String, String), NotDone> {
    let keys_line = shared_keys_text([first, second, third]).map_err(|why| why.to_string())?;
    let address =
        address_of_shared_keys(&keys_line).ok_or("those are not three public keys".to_string())?;
    Ok((address, keys_line))
}

/// Builds a transfer from the address three keys share, dated
/// `timestamp`, and signs it with one of its keys. The coins are chosen
/// and the change is made as [`build_transfer`] does it, the change going
/// back to the shared address. What comes back has one of the two
/// signatures it needs.
pub fn build_shared_transfer(
    network: &Network,
    private_key_hex: &str,
    keys_line: &str,
    coins: &[SpendableCoin],
    payments: &[(String, i64)],
    fee_units: i64,
    timestamp: i64,
) -> Result<Transaction, NotDone> {
    let sender = address_of_shared_keys(keys_line).ok_or(
        "--keys is not the keys line of a shared address: three public keys with a bar between, as shared-address writes it",
    )?;
    let (inputs, outputs, fee_units) = choose(network, &sender, coins, payments, fee_units)?;
    let begun = start_shared_transfer(network, keys_line, inputs, outputs, fee_units, timestamp)
        .map_err(|why| why.to_string())?;
    sign_shared_transfer(network, &begun, private_key_hex).map_err(|why| why.to_string())
}

/// Builds a transfer that pays the address three keys share its own coins
/// back as one new coin, dated `timestamp`, and signs it with one of its
/// keys. Every coin given is spent, 200 at most. Combining the coins of a
/// shared address and renewing them are both this.
pub fn build_shared_to_itself(
    network: &Network,
    private_key_hex: &str,
    keys_line: &str,
    coins: &[SpendableCoin],
    fee_units: i64,
    timestamp: i64,
) -> Result<Transaction, NotDone> {
    if address_of_shared_keys(keys_line).is_none() {
        return Err(
            "--keys is not the keys line of a shared address: three public keys with a bar between, as shared-address writes it"
                .to_string(),
        );
    }
    if !Amount::from_units(fee_units).is_valid_fee() {
        return Err("a fee is a whole number of units, nought or more".to_string());
    }
    let begun = build_shared_renewal(network, keys_line, fee_units, coins, timestamp)
        .map_err(|why| why.to_string())?;
    sign_shared_transfer(network, &begun, private_key_hex).map_err(|why| why.to_string())
}

/// Adds the second signature to a transfer another holder began, given as
/// that holder's output. Returns the finished transfer and what it pays,
/// line by line. A transfer that is not what one holder signed is not
/// signed.
pub fn sign_shared_transfer_begun(
    network: &Network,
    private_key_hex: &str,
    begun: &[u8],
) -> Result<(Transaction, Vec<String>), NotDone> {
    let begun = begun_shared_transfer(network, begun).map_err(|why| why.to_string())?;
    let pays = describe_shared_transfer(&begun);
    let signed =
        sign_shared_transfer(network, &begun, private_key_hex).map_err(|why| why.to_string())?;
    Ok((signed, pays))
}

/// `build-shared`: the half-signed transfer alone goes to the output.
fn build_shared(
    words: &Words,
    outside: &Outside,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<i32, NotDone> {
    const COMMAND: &str = "build-shared";
    let network = Network::named(words.needed(COMMAND, "network")?).map_err(|e| e.to_string())?;
    let keys_line = words.needed(COMMAND, "keys")?;
    let (key, coins) = (
        words.needed(COMMAND, "key")?,
        words.needed(COMMAND, "coins")?,
    );
    let coins = read_coins(&read_file(coins)?)?;
    if words.pays.is_empty() {
        return Err("build-shared needs at least one --pay ADDRESS=AMOUNT".to_string());
    }
    let payments = (words.pays.iter())
        .map(|pay| payment(pay))
        .collect::<Result<Vec<_>, _>>()?;
    let fee = parse_cvn(words.option("fee").unwrap_or("0")).map_err(|why| why.to_string())?;
    let key = read_key(key)?;
    let begun = build_shared_transfer(
        &network,
        &key,
        keys_line,
        &coins,
        &payments,
        fee,
        (outside.now)(),
    )?;
    drop(key);
    said(out, &format!("{}\n", transaction_to_json(&begun)))?;
    for line in describe_shared_transfer(&begun) {
        let _ = writeln!(err, "{line}");
    }
    let _ = writeln!(
        err,
        "Signed by one key of the two it needs. No node takes it yet: give it to the holder of another of the keys, for sign-shared."
    );
    Ok(0)
}

/// `renew-shared`: the half-signed transfer alone goes to the output.
fn renew_shared(
    words: &Words,
    outside: &Outside,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<i32, NotDone> {
    const COMMAND: &str = "renew-shared";
    let network = Network::named(words.needed(COMMAND, "network")?).map_err(|e| e.to_string())?;
    let keys_line = words.needed(COMMAND, "keys")?;
    let (key, coins) = (
        words.needed(COMMAND, "key")?,
        words.needed(COMMAND, "coins")?,
    );
    let coins = read_coins(&read_file(coins)?)?;
    let fee = parse_cvn(words.option("fee").unwrap_or("0")).map_err(|why| why.to_string())?;
    let key = read_key(key)?;
    let begun = build_shared_to_itself(&network, &key, keys_line, &coins, fee, (outside.now)())?;
    drop(key);
    said(out, &format!("{}\n", transaction_to_json(&begun)))?;
    for line in describe_shared_transfer(&begun) {
        let _ = writeln!(err, "{line}");
    }
    let _ = writeln!(
        err,
        "Signed by one key of the two it needs. No node takes it yet: give it to the holder of another of the keys, for sign-shared."
    );
    Ok(0)
}

/// `sign-shared`: the finished transfer alone goes to the output, and
/// what it pays is said beside it.
fn sign_shared(words: &Words, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, NotDone> {
    const COMMAND: &str = "sign-shared";
    let network = Network::named(words.needed(COMMAND, "network")?).map_err(|e| e.to_string())?;
    let key = words.needed(COMMAND, "key")?;
    let begun = read_file(&words.plain[0])?;
    let key = read_key(key)?;
    let (signed, pays) = sign_shared_transfer_begun(&network, &key, &begun)?;
    drop(key);
    said(out, &format!("{}\n", transaction_to_json(&signed)))?;
    for line in pays {
        let _ = writeln!(err, "{line}");
    }
    let _ = writeln!(
        err,
        "Signed by two keys. Hand it to a node's POST /transaction only if this is what was agreed."
    );
    Ok(0)
}

/// One `--pay ADDRESS=AMOUNT`, the amount in CVN.
fn payment(pay: &str) -> Result<(String, i64), NotDone> {
    let (address, amount) = pay
        .split_once('=')
        .ok_or("--pay is written ADDRESS=AMOUNT, the amount in CVN")?;
    let units = parse_cvn(amount).map_err(|why| why.to_string())?;
    Ok((address.to_string(), units))
}

/// `build`: the transfer alone goes to the output, so that it can be sent
/// on to a file. What it does is said beside it.
fn build(
    words: &Words,
    outside: &Outside,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<i32, NotDone> {
    let network = words.needed("build", "network")?;
    let (key, coins) = (
        words.needed("build", "key")?,
        words.needed("build", "coins")?,
    );
    let network = Network::named(network).map_err(|why| why.to_string())?;
    let coins = read_coins(&read_file(coins)?)?;
    if words.pays.is_empty() {
        return Err("build needs at least one --pay ADDRESS=AMOUNT".to_string());
    }
    let payments = (words.pays.iter())
        .map(|pay| payment(pay))
        .collect::<Result<Vec<_>, _>>()?;
    let fee = parse_cvn(words.option("fee").unwrap_or("0")).map_err(|why| why.to_string())?;
    let key = read_key(key)?;
    let transfer = build_transfer(&network, &key, &coins, &payments, fee, (outside.now)())?;
    drop(key);
    let paid: i64 = payments.iter().map(|(_, units)| units).sum();
    let spent: i64 = transfer.inputs.iter().map(|coin| coin.amount_units).sum();
    let fee = transfer.fee.units();
    let many = |count: usize, one: &str, more: &str| {
        format!("{count} {}", if count == 1 { one } else { more })
    };
    said(out, &format!("{}\n", transaction_to_json(&transfer)))?;
    let _ = writeln!(
        err,
        "Spends {} worth {} CVN: pays {} CVN to {}, returns {} CVN to the sender, and leaves a fee of {} CVN.",
        many(transfer.inputs.len(), "coin", "coins"),
        format_units(spent),
        format_units(paid),
        many(payments.len(), "address", "addresses"),
        format_units(spent - paid - fee),
        format_units(fee),
    );
    Ok(0)
}

/// What is wrong with a transfer that can be told without the chain: its
/// shape, its identifier and its signature, by the rules a node checks a
/// transfer by before it looks at the coins. Nothing, if it is sound.
pub fn what_is_wrong_with(network: &Network, data: &[u8]) -> Option<String> {
    let transfer = match decode_transfer_from_peer(data) {
        Ok(transfer) => transfer,
        Err(why) => return Some(format!("it cannot be read ({why})")),
    };
    match check_transfer_standalone(network, &transfer) {
        Ok(_) => None,
        Err(TransferError::IdMismatch) => Some(
            "its identifier does not match its contents (or it was made for another network)"
                .to_string(),
        ),
        Err(why) => Some(why.to_string()),
    }
}

fn verify(words: &Words, out: &mut dyn Write) -> Result<i32, NotDone> {
    let network = Network::named(words.needed("verify", "network")?).map_err(|e| e.to_string())?;
    let data = read_file(&words.plain[0])?;
    match what_is_wrong_with(&network, &data) {
        None => said(
            out,
            "The transfer is sound, as far as can be told without the chain.\n",
        ),
        Some(problem) => said(out, &format!("The transfer is NOT sound: {problem}\n")).map(|_| 1),
    }
}

/// A transfer exactly as the Go node wrote it. From the project's answer
/// key, made by the node's own code at commit beae5f9 of the Go
/// repository with the published test key.
const NODE_TRANSFER: &str = concat!(
    r#"{"version":1,"tx_id":"TX_eea5943c3b3a5d2c4639c7d82bf6d92b7ad33b4f23cf07421d14f860f2d1ea55","inpu"#,
    r#"ts":[{"source_tx_id":"TX_COINBASE_H1_36d74c56ca351e5626be3b7506c2aa2abf2341395b836e8f90e6ade10a1"#,
    r#"1c324","output_index":0,"signature":"","amount_units":5000000000}],"outputs":[{"recipient":"CVN_"#,
    r#"96ecce3d989a93f3507b61ce8247a2cc4a8807245a26f85b","amount":5000000000}],"signature":"0cf3e3f048f"#,
    r#"e8856e431a6e55c21294c594f1870d8b128a70e0e0b38d2765c25|6ac676f4b2046471fff83389e21af3f4ea683ad007"#,
    r#"dd622c3b461346c76fc2e0","public_key":"4d28d4e3447fbaae8e0f9316a4db67a04984061ae4925c45454bf65f0f"#,
    r#"d567d36147bc1e1bb3f0e78295caad8db3a49c5d20f054b3098cfbf5ffe994b1a1f88e","timestamp":1794614500,""#,
    r#"free_will_offering":0,"data_size_kb":0,"witness":"CVN_55b255da6a9986f38d1c06ce4fdadc753ebe36d44c"#,
    r#"532fdc"}"#,
);

/// `selftest`: known answers from the Go node's own code (its answer key,
/// made at commit beae5f9), the ones `exchange_example.py` checks itself
/// by. The key used is a published test key that must never hold coins:
/// its private key is the SHA-256 of a sentence.
fn selftest(out: &mut dyn Write) -> Result<i32, NotDone> {
    const PUBLIC_KEY: &str = "4d28d4e3447fbaae8e0f9316a4db67a04984061ae4925c45454bf65f0fd567d36147bc1e1bb3f0e78295caad8db3a49c5d20f054b3098cfbf5ffe994b1a1f88e";
    const ADDRESS: &str = "CVN_55b255da6a9986f38d1c06ce4fdadc753ebe36d44c532fdc";
    const OTHER: &str = "CVN_96ecce3d989a93f3507b61ce8247a2cc4a8807245a26f85b";
    const R: &str = "8056b67e4ddf78f3bd10f4c6e49b41aadad0bd96e7428c96e780a760513a0a84";
    const S: &str = "2228d72d41dc195d0465976da95dc440d2a34ec99da05f953cf3041ca88b8a2e";
    // The number of points on the curve less `S`.
    const S_MIRRORED: &str = "ddd728d1be23e6a3fb9a689256a23bbeea43abe409773eefb6c6c6a653d79b23";
    let private_key = Zeroizing::new(hex_lower(&sha256(
        b"CVN answer key, never to hold coins: alice",
    )));
    let message = format!("TX_{}", "ab".repeat(32));
    let (devnet, testnet) = (Network::devnet(), Network::cvn_testnet());
    let yes = |it: bool| it.to_string();
    let or_why = |it: Result<String, String>| it.unwrap_or_else(|why| format!("refused: {why}"));
    let signed = |message: &str| {
        or_why(
            sign(&private_key, message)
                .map(|(r, s)| format!("{r}|{s}"))
                .map_err(|why| why.to_string()),
        )
    };
    let mut checks: Vec<(&str, String, String)> = vec![
        (
            "a public key from a private key",
            or_why(public_key_of(&private_key).map_err(|why| why.to_string())),
            PUBLIC_KEY.to_string(),
        ),
        (
            "an address from a public key",
            or_why(address_of_public_key(PUBLIC_KEY).map_err(|why| why.to_string())),
            ADDRESS.to_string(),
        ),
        (
            "the check digits of an address",
            address_checksum(&"0".repeat(40)),
            "2024c2a7".to_string(),
        ),
        (
            "a true address is taken",
            yes(looks_like_address(ADDRESS)),
            yes(true),
        ),
        (
            "an address with one digit changed is refused",
            yes(looks_like_address(&format!(
                "{}d",
                &ADDRESS[..ADDRESS.len() - 1]
            ))),
            yes(false),
        ),
        (
            "an address in capitals is refused",
            yes(looks_like_address(&format!(
                "CVN_{}",
                ADDRESS[4..].to_uppercase()
            ))),
            yes(false),
        ),
        ("a signature", signed(&message), format!("{R}|{S}")),
        (
            "that signature is good",
            yes(verify_signature(PUBLIC_KEY, &message, R, S) && is_lower_form(S)),
            yes(true),
        ),
        (
            "its mirror image, equally true in arithmetic, is refused",
            yes(is_lower_form(S_MIRRORED)),
            yes(false),
        ),
        (
            "an amount read exactly",
            or_why(
                parse_cvn("12.00000001")
                    .map(|units| units.to_string())
                    .map_err(|why| why.to_string()),
            ),
            "1200000001".to_string(),
        ),
    ];
    let coin = |units: i64| SpendableCoin {
        tx_id: "TX_COINBASE_H1_36d74c56ca351e5626be3b7506c2aa2abf2341395b836e8f90e6ade10a11c324"
            .to_string(),
        index: 0,
        amount: Amount::from_units(units),
        ..SpendableCoin::default()
    };
    let built = build_transfer(
        &devnet,
        &private_key,
        &[coin(5_000_000_000)],
        &[(OTHER.to_string(), 2_000_000_000)],
        100_000,
        1_794_615_756,
    );
    let built_text = or_why(
        built
            .as_ref()
            .map(transaction_to_json)
            .map_err(Clone::clone),
    );
    let sound = |network: &Network, text: &str| {
        what_is_wrong_with(network, text.as_bytes()).unwrap_or_default()
    };
    checks.extend([
        (
            "a transfer built here passes its own check",
            sound(&devnet, &built_text),
            String::new(),
        ),
        (
            "its change goes back to the sender",
            built.as_ref().map_or(String::new(), |transfer| {
                (transfer.outputs.iter().last()).map_or(String::new(), |change| {
                    format!("{} {}", change.recipient, change.amount.units())
                })
            }),
            format!("{ADDRESS} 2999900000"),
        ),
        (
            "made for one network, it is refused on another",
            yes(sound(&testnet, &built_text).is_empty()),
            yes(false),
        ),
        (
            "the guide's worked example has the identifier the guide gives",
            built
                .as_ref()
                .map_or(String::new(), |transfer| transfer.id.clone()),
            "TX_652286d7986d03ec8fc87b21ffdacc71ffc8319d1bbc6a4455dd482339355aa5".to_string(),
        ),
    ]);
    // A whole transfer exactly as the node wrote it, from the same answer
    // key ("one coin paid whole to one address, with no fee").
    let node_wrote = decode_transfer_from_peer(NODE_TRANSFER.as_bytes()).unwrap_or_default();
    checks.extend([
        (
            "a transfer's identifier, as the node worked it out",
            transaction_id(&devnet, &node_wrote),
            "TX_eea5943c3b3a5d2c4639c7d82bf6d92b7ad33b4f23cf07421d14f860f2d1ea55".to_string(),
        ),
        (
            "the node's transfer is found sound",
            sound(&devnet, NODE_TRANSFER),
            String::new(),
        ),
        (
            "the same transfer signed here is the node's, to the letter",
            signed(&node_wrote.id),
            node_wrote.signature.clone(),
        ),
        (
            "the node's transfer written out again is the node's, to the letter",
            transaction_to_json(&node_wrote),
            NODE_TRANSFER.to_string(),
        ),
        (
            "an amount with a decimal point where units belong is refused",
            yes(sound(
                &devnet,
                &NODE_TRANSFER.replace("\"amount\":5000000000", "\"amount\":5000000000.0"),
            )
            .is_empty()),
            yes(false),
        ),
        (
            "fifty payments with change left over are refused, not paid to the miner",
            yes(build_transfer(
                &devnet,
                &private_key,
                &[coin(10_000_000_000)],
                &vec![(ADDRESS.to_string(), 100_000_000); 50],
                0,
                1,
            )
            .is_err()),
            yes(true),
        ),
    ]);
    let mut text = String::new();
    let mut failed = 0;
    for (name, got, wanted) in &checks {
        if got == wanted {
            text.push_str(&format!("PASS  {name}\n"));
        } else {
            failed += 1;
            text.push_str(&format!(
                "FAIL  {name}\n      got    {got}\n      wanted {wanted}\n"
            ));
        }
    }
    text.push('\n');
    if failed == 0 {
        text.push_str("Every step agrees.\n");
    } else {
        text.push_str(&format!("{failed} steps do NOT agree.\n"));
    }
    said(out, &text).map(|_| i32::from(failed != 0))
}
