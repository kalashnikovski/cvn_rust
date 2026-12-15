//! What the owner chose: the command line, the environment and the
//! settings file `miner_config.json`.
//!
//! Each function stands for one of the Go program's and reads what it
//! reads, in its order. The environment and the file are handed in, so
//! that a test can stand in for both.

use std::collections::BTreeMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use cvn_core::address::{complete_older_address, looks_like_address};
use cvn_core::amount::quoted;
use cvn_core::hash::lowercase_as_go;
use cvn_core::network::Network;
use cvn_net::hosts::{
    ip_text, is_broadcast, is_link_local, is_loopback, is_multicast, is_own_network,
    is_unspecified, join_host_port, parse_ip, split_host_port, unmapped,
};

use super::go_json::{self, Value};
use crate::anchor_wait::argument_value;
use crate::work_server::address_form_description;

/// The environment: what a name is set to, or an empty text (Go:
/// `os.Getenv`).
pub type Getenv<'a> = &'a dyn Fn(&str) -> String;

/// The name of the settings file. It is looked for in the folder the
/// program was started in.
pub const SETTINGS_FILE: &str = "miner_config.json";

/// Whether the program was started with one option (Go: `hasArgument`).
pub fn has_argument(args: &[String], option: &str) -> bool {
    args.iter().any(|arg| arg == option)
}

/// Every network named on the command line, in the order given: the word
/// after `--network`, which is then no option itself, or what follows
/// `--network=`.
fn networks_named(args: &[String]) -> Vec<&str> {
    let mut named = Vec::new();
    let mut place = 0;
    while place < args.len() {
        if args[place] == "--network" && place + 1 < args.len() {
            named.push(args[place + 1].as_str());
            place += 1;
        } else if let Some(name) = args[place].strip_prefix("--network=") {
            named.push(name);
        }
        place += 1;
    }
    named
}

/// The network asked for on the command line (`--network NAME`) or,
/// failing that, in `CVN_NETWORK` (Go: `requestedNetworkName`). The first
/// one given on the command line counts.
pub fn requested_network_name(args: &[String], getenv: Getenv) -> String {
    match networks_named(args).first() {
        Some(name) => name.to_string(),
        None => getenv("CVN_NETWORK"),
    }
}

/// What the owner is told when `--network` was given more than once and
/// names different networks, or nothing.
///
/// Go: the first one counts and the rest are passed over without a word,
/// where the last counts of every other option. So a node could start on
/// a network its owner did not mean. That is mended here: the program
/// ends (number 95 in `PARITY.md`). The same network named twice, under
/// any of its names, is as before.
pub fn network_named_twice(args: &[String]) -> Option<String> {
    let named = networks_named(args);
    let which =
        |name: &str| Network::named(name).map_or_else(|_| name.to_string(), |network| network.name);
    let first = named.first()?;
    let other = named.iter().find(|name| which(name) != which(first))?;
    Some(format!(
        "--network was given more than once, and names different networks: {} and {}. Give it once",
        quoted(first),
        quoted(other)
    ))
}

/// What the owner is told when seeds were given, with `--seeds` or in
/// `CVN_SEEDS`, on a network that has seeds of its own, or nothing.
///
/// Go: `applySeedOverride` passes them over without a word. They are
/// still not used; the owner is now told so (number 96 in `PARITY.md`).
pub fn seeds_not_used_line(args: &[String], getenv: Getenv, network: &str) -> Option<String> {
    let given = !argument_value(args, "--seeds").trim().is_empty()
        || !getenv("CVN_SEEDS").trim().is_empty();
    given.then(|| {
        format!(
            "🌐 The seeds given with --seeds (or in CVN_SEEDS) are not used: the {network} network has seeds of its own. --seeds is for a network that has none."
        )
    })
}

/// The seeds given with `--seeds HOST,HOST,...` or in `CVN_SEEDS`, and the
/// entries that could not be read (Go: `applySeedOverride`). A network
/// with seeds of its own does not ask.
pub fn seeds_given(args: &[String], getenv: Getenv) -> (Vec<String>, Vec<String>) {
    let mut list = argument_value(args, "--seeds");
    if list.is_empty() {
        list = getenv("CVN_SEEDS");
    }
    let (mut hosts, mut unreadable) = (Vec::new(), Vec::new());
    for host in list.split(',') {
        let host = host.trim();
        if host.is_empty() {
            continue;
        }
        if host.len() <= 253 && !host.contains([' ', '/', ':', '@']) {
            hosts.push(host.to_string());
        } else {
            unreadable.push(host.to_string());
        }
    }
    (hosts, unreadable)
}

/// What is told to someone whose seeds could not be read.
pub fn unreadable_seeds_lines(unreadable: &[String]) -> Vec<String> {
    vec![
        format!(
            "🚨 These addresses given with --seeds (or in CVN_SEEDS) could not be read: {}",
            unreadable.join("   ")
        ),
        "   Give each machine's address alone, with commas between them and nothing else:"
            .to_string(),
        "   no spaces, no port number, no http://. For example:  --seeds 203.0.113.5,203.0.113.9"
            .to_string(),
    ]
}

// ---------------------------------------------------------------------------
// The settings file
// ---------------------------------------------------------------------------

/// What the settings file holds, as far as the program reads it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SettingsFile {
    /// Every setting that is a text, trimmed (Go: `readMinerConfig`).
    pub texts: BTreeMap<String, String>,
    /// The nodes listed under `static_mesh_seeds`, which stand in place of
    /// the seeds as the nodes to ask and keep connections to (Go:
    /// `loadStaticMeshSeeds`). Each is trimmed; none listed is empty.
    pub listed_nodes: Vec<String>,
    /// Every setting that is not a text (a number, a list, `true`), with
    /// its value exactly as it is written in the file. The program reads
    /// none of them but the list of nodes; they are kept so that they can
    /// be written back when the file is written again.
    pub kept_as_written: BTreeMap<String, String>,
}

/// The names the program reads in the settings file.
pub const SETTINGS_NAMES: [&str; 7] = [
    "miner_address",
    ADDRESS_SAVED_BY_KEY,
    "miner",
    "mining",
    POOL_MINE_SETTING,
    "static_mesh_seeds",
    "xmrig_path",
];

impl SettingsFile {
    /// A setting, or an empty text.
    pub fn text(&self, name: &str) -> &str {
        self.texts.get(name).map_or("", String::as_str)
    }
}

/// Reads the settings file. `raw` is what the file holds, or nothing if
/// there is no such file. A file that cannot be read as JSON gives no
/// settings at all, and so does one larger than
/// [`SETTINGS_FILE_MAX_SIZE`].
pub fn read_settings(raw: Option<&[u8]>) -> SettingsFile {
    let mut settings = SettingsFile::default();
    let Some(raw) = raw else {
        return settings;
    };
    if raw.len() > SETTINGS_FILE_MAX_SIZE {
        return settings;
    }
    let Ok(anything) = go_json::read_map(raw) else {
        return settings;
    };
    // Go: an entry of blank space is kept as an empty entry, and a list
    // that holds nothing else still stands in place of the seeds. That is
    // mended here: a blank entry is dropped like an empty one, and a list
    // left empty names no nodes, so the seeds stand (number 99 in
    // `PARITY.md`).
    if let Some(Value::List(listed)) = anything.get("static_mesh_seeds") {
        settings.listed_nodes = nodes_listed(listed).map(str::to_string).collect();
    }
    let mut as_written = go_json::members_as_written(raw);
    for (name, value) in anything {
        if let Value::Text(text) = &value {
            settings.texts.insert(name, text.trim().to_string());
        } else if let Some(written) = as_written.remove(&name) {
            settings.kept_as_written.insert(name, written);
        }
    }
    settings
}

/// The nodes a list under `static_mesh_seeds` names: each text in it,
/// trimmed, but those of blank space. What is no text is passed over.
fn nodes_listed(listed: &[Value]) -> impl Iterator<Item = &str> {
    listed.iter().filter_map(|entry| match entry {
        Value::Text(node) if !node.trim().is_empty() => Some(node.trim()),
        _ => None,
    })
}

/// Whether a text is a port as a person writes one: a number from 1 to
/// 65535, written the plain way.
fn is_plain_port(port: &str) -> bool {
    !port.is_empty()
        && port.len() <= 5
        && port.bytes().all(|digit| digit.is_ascii_digit())
        && !port.starts_with('0')
        && port.parse::<u32>().is_ok_and(|number| number <= 65535)
}

/// Whether a node listed in the settings file is written as one that can
/// be called: `HOST:PORT`, the host a machine's name or number, and an
/// IPv6 number in brackets.
fn is_node_address(node: &str) -> bool {
    let Some((host, port)) = split_host_port(node) else {
        return false;
    };
    let host_is_sound = if node.starts_with('[') {
        parse_ip(host).is_some_and(|ip| ip.is_ipv6())
    } else {
        parse_ip(host).is_some() || looks_like_host_name(host)
    };
    host_is_sound && is_plain_port(port)
}

/// What is wrong with the nodes the settings file lists, if anything.
///
/// Each must be written `HOST:PORT`, and at most [`LISTED_NODES_AT_MOST`]
/// may be listed. A bare name used to stand in place of the network's
/// seeds and fail every call, and a list had no limit, with a thread
/// started for each entry every fifteen seconds (the third round of
/// outside review, part R13, N-10). Such a list is now a mistake in the
/// file, like a missing comma: the start stops on it, and while the node
/// runs the nodes listed stay as they were. The Go program takes any text.
fn listed_nodes_problem(anything: &BTreeMap<String, Value>) -> Option<String> {
    let Some(Value::List(listed)) = anything.get("static_mesh_seeds") else {
        return None;
    };
    let count = nodes_listed(listed).count();
    if count > LISTED_NODES_AT_MOST {
        return Some(format!(
            "{SETTINGS_FILE} lists {count} nodes under static_mesh_seeds, and at most {LISTED_NODES_AT_MOST} are read, so none of it can be used."
        ));
    }
    let wrong = nodes_listed(listed).find(|node| !is_node_address(node))?;
    let shown = if wrong.chars().count() > 64 {
        format!("{}...", wrong.chars().take(64).collect::<String>())
    } else {
        wrong.to_string()
    };
    Some(format!(
        "{SETTINGS_FILE} lists {} under static_mesh_seeds, which is not a node's address and port, so none of it can be used.\n   Write each node as HOST:PORT, such as \"203.0.113.5:28080\", \"seed.example.org:28080\" or \"[2001:db8::5]:28080\".",
        quoted(&shown)
    ))
}

/// One sentence for each name in the settings file that is one of the
/// program's own names written with other capitals, and then one for each
/// of the program's own settings that takes a text and holds something
/// else.
///
/// Go: a name is matched as it is written, so `"Miner"` is not `"miner"`
/// and is passed over without a word. It is still not used; its owner is
/// now told so, and how it must be written (number 100 in `PARITY.md`). A
/// name the program does not know at all gets no sentence.
///
/// Go: a setting that takes a text and holds a number, a list or the like
/// is passed over without a word too. It is still not read, and its owner
/// is now told so (the third round of outside review, part R13, N-17).
/// `"mining"` holding `true` or `false` is read for what it says
/// ([`mining_switched_off`]), and gets no sentence.
pub fn names_with_other_capitals(settings: &SettingsFile) -> Vec<String> {
    let mut sentences = other_capitals(settings);
    sentences.extend(
        settings
            .kept_as_written
            .iter()
            .filter(|(name, _)| SETTINGS_NAMES.contains(&name.as_str()))
            .filter(|(name, _)| *name != "static_mesh_seeds")
            .filter(|(name, written)| {
                !(*name == "mining" && matches!(written.as_str(), "true" | "false"))
            })
            .map(|(name, written)| {
                let shown = if written.chars().count() > 64 {
                    format!("{}...", written.chars().take(64).collect::<String>())
                } else {
                    written.clone()
                };
                format!(
                    "{} in {SETTINGS_FILE} is not read: it is {shown}, and it must be a text, in quotes",
                    quoted(name)
                )
            }),
    );
    sentences
}

/// The first half of [`names_with_other_capitals`].
fn other_capitals(settings: &SettingsFile) -> Vec<String> {
    let mut written: Vec<&String> = settings
        .texts
        .keys()
        .chain(settings.kept_as_written.keys())
        .collect();
    written.sort();
    written
        .into_iter()
        .filter_map(|name| {
            let meant = SETTINGS_NAMES
                .iter()
                .find(|own| name.eq_ignore_ascii_case(own) && name != *own)?;
            Some(format!(
                "{} in miner_config.json is not read: a name must be written as the program writes it, capitals and all. Write it {}",
                quoted(name),
                quoted(meant)
            ))
        })
        .collect()
}

/// The most nodes the settings file may list under `static_mesh_seeds`.
/// A node keeps a connection to each, and asks each every fifteen seconds
/// which nodes it knows of.
pub const LISTED_NODES_AT_MOST: usize = 64;

pub use cvn_core::go_json::SETTINGS_FILE_MAX_SIZE;

/// What the settings file holds, or nothing if there is no such file. No
/// more of it is taken in than shows it to be larger than
/// [`SETTINGS_FILE_MAX_SIZE`]; what is that long is no settings file, and
/// [`settings_problem`] says so.
pub fn read_settings_file(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::Read;
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(why) if why.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(why) => return Err(why),
    };
    let mut raw = Vec::new();
    file.take(SETTINGS_FILE_MAX_SIZE as u64 + 1)
        .read_to_end(&mut raw)?;
    Ok(Some(raw))
}

/// What the owner is told of a settings file that is there and could not
/// be read. The start stops on it, as on one with a mistake in it: its
/// owner wrote it to be used. It used to be taken for no file at all (the
/// third round of outside review, part R13, N-10).
pub fn settings_unreadable(why: &std::io::Error) -> String {
    format!(
        "{SETTINGS_FILE} could not be read ({}: {why}), so none of it can be used. Let the program read it, or move it away.",
        why.kind()
    )
}

/// Reads the settings file from a folder.
pub fn read_settings_in(folder: &Path) -> SettingsFile {
    let raw = read_settings_file(&folder.join(SETTINGS_FILE));
    read_settings(raw.ok().flatten().as_deref())
}

/// What is wrong with the settings file when it is there and cannot be
/// read (Go: `minerConfigProblem`). People are told they may edit that
/// file, and a missing comma is easily made; reading it as empty, without
/// a word, leaves them wondering why their settings do nothing.
pub fn settings_problem(raw: Option<&[u8]>) -> Option<String> {
    let raw = raw?;
    if raw.len() > SETTINGS_FILE_MAX_SIZE {
        return Some(format!(
            "miner_config.json is larger than {} KiB, so none of it is read. A settings file is a few lines.",
            SETTINGS_FILE_MAX_SIZE / 1024
        ));
    }
    if String::from_utf8_lossy(raw).trim().is_empty() {
        return None;
    }
    let fault = match go_json::read_map(raw) {
        Ok(anything) => return listed_nodes_problem(&anything),
        Err(fault) => fault,
    };
    let place = fault.offset.map_or(String::new(), |offset| {
        let read = &raw[..offset.min(raw.len())];
        format!(
            " The mistake is on or just before line {}.",
            1 + read.iter().filter(|&&byte| byte == b'\n').count()
        )
    });
    Some(format!(
        "miner_config.json is not written correctly, so none of it can be used.{place}\n   The usual cause is a missing comma: every line between the {{ and the }} ends with a comma, except the last.\n   It should look like this:\n       {{\n         \"miner_address\": \"CVN_your_address\",\n         \"miner\": \"xmrig\"\n       }}\n   (what the program said: {})",
        fault.said
    ))
}

/// The mark the program leaves beside an address it wrote itself. It names
/// the address, so that changing the address by hand makes the mark stale.
pub const ADDRESS_SAVED_BY_KEY: &str = "address_saved_by";

pub fn address_saved_by_program(address: &str) -> String {
    format!("cvn program: {address}")
}

/// The settings file with a new mining address in it and every other
/// setting as it was (Go: `saveMinerAddress`).
///
/// Go: the file is written again from the texts alone, so every setting
/// that is not a text is gone from it afterwards, the list of nodes under
/// `static_mesh_seeds` among them. That is mended here: each such setting
/// is written back under its name with its value exactly as it stood in
/// the file (number 97 in `PARITY.md`). The texts are written as the Go
/// program writes them.
pub fn settings_with_address(raw: Option<&[u8]>, address: &str) -> String {
    let settings = read_settings(raw);
    let mut texts = settings.texts;
    texts.insert("miner_address".to_string(), address.to_string());
    texts.insert(
        ADDRESS_SAVED_BY_KEY.to_string(),
        address_saved_by_program(address),
    );
    let mut written = settings.kept_as_written;
    written.extend(
        texts
            .iter()
            .map(|(name, text)| (name.clone(), cvn_core::json::quoted(text))),
    );
    go_json::write_indented(&written)
}

/// Writes a new mining address to the settings file in a folder.
///
/// The old file is read as far as [`read_settings_file`] reads one, and
/// one that is there and cannot be read is not written over. The new file
/// is written whole beside it, under a name of its own made afresh, and
/// then moved into its place: the settings file is never seen half
/// written, and a file it was a second name of is left as it was. It was
/// read whole, however long, and written over where it stood (the third
/// round of outside review, part R13, N-18). The Go program writes it over
/// where it stands.
pub fn save_miner_address(folder: &Path, address: &str) -> std::io::Result<()> {
    use std::io::Write;
    let path = folder.join(SETTINGS_FILE);
    let raw = read_settings_file(&path)?;
    let written = settings_with_address(raw.as_deref(), address);
    let new = folder.join(format!("{SETTINGS_FILE}.writing"));
    // What a write cut off before left there is not written through.
    match std::fs::remove_file(&new) {
        Err(why) if why.kind() != std::io::ErrorKind::NotFound => return Err(why),
        _ => {}
    }
    let saved = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&new)
        .and_then(|mut file| {
            file.write_all(written.as_bytes())?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&new, &path));
    if saved.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    saved
}

// ---------------------------------------------------------------------------
// The mining address
// ---------------------------------------------------------------------------

/// The address mining rewards are paid to, and what the owner is told on
/// the way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MinerAddress {
    pub address: String,
    /// Said when an address the program itself saved the older way was
    /// completed.
    pub said: Option<String>,
}

/// The address mining rewards are paid to: `CVN_MINER_ADDRESS`, then
/// `--miner-address`, then the settings file. With none of them it
/// refuses, and says how to make one (Go: `resolveMinerAddress`).
pub fn resolve_miner_address(
    args: &[String],
    getenv: Getenv,
    settings: &SettingsFile,
) -> Result<MinerAddress, String> {
    let mut address = getenv("CVN_MINER_ADDRESS").trim().to_string();
    if address.is_empty() {
        address = argument_value(args, "--miner-address");
    }
    // The address comes from the settings file and carries the mark the
    // program leaves when it writes one. The guide tells people they may
    // edit that file, so being in the file is not enough.
    let mut saved_by_program = false;
    if address.is_empty() {
        address = settings.text("miner_address").to_string();
        saved_by_program = !address.is_empty()
            && settings.text(ADDRESS_SAVED_BY_KEY) == address_saved_by_program(&address);
    }
    if address.is_empty() || address.contains("UNCONFIGURED") {
        return Err("this machine has no mining address.\n   Create a wallet with --generate-wallet (or --wallet) and write its private key down,\n   or start with --miner-address CVN_... to mine to a wallet you already have".to_string());
    }
    // An address the program itself saved before addresses had a checksum
    // is completed, not refused: the checksum follows from the rest of it.
    // An address a person has just typed is never completed. There the
    // check is the point: completing a mistyped address would give it a
    // valid check, and every coin mined would go to an address nobody
    // holds a key for.
    let mut said = None;
    if let Some(full) = complete_older_address(&address) {
        if !saved_by_program {
            return Err(format!(
                "{} is written the older way, without the 8 check characters that addresses on this network end with.\n   The program adds them only to an address it saved itself. It will not add them to one that was typed, on the\n   command line or into miner_config.json, because it could not then catch a typing mistake.\n   Open your wallet on this network (--wallet, or the desktop wallet) and copy the address it shows: {}",
                quoted(&address),
                address_form_description()
            ));
        }
        said = Some(format!(
            "🪪 Addresses on this network end with a check on the rest. Yours is now written {full}"
        ));
        address = full;
    }
    if !looks_like_address(&address) {
        return Err(format!(
            "{} is not a CVN wallet address. Nobody holds a key for it, so coins mined to it could never be spent.\n   Create a wallet with --generate-wallet (or --wallet), or start with --miner-address CVN_...",
            quoted(&address)
        ));
    }
    Ok(MinerAddress { address, said })
}

/// Whether this node was asked not to mine: with `--no-mining` on the
/// command line, `CVN_NO_MINING` in the environment, or `"mining": "off"`
/// in the settings file (Go: `miningSwitchedOff`).
///
/// Go: `"mining": false`, written without quotes, is no text and is passed
/// over, so that the node mines. Here it switches mining off, as
/// `"mining": "false"` does (the third round of outside review, part R13,
/// N-17).
pub fn mining_switched_off(args: &[String], getenv: Getenv, settings: &SettingsFile) -> bool {
    if has_argument(args, "--no-mining") || !getenv("CVN_NO_MINING").is_empty() {
        return true;
    }
    matches!(
        lowercase_as_go(settings.text("mining")).as_str(),
        "off" | "no" | "false" | "none"
    ) || settings
        .kept_as_written
        .get("mining")
        .is_some_and(|written| written == "false")
}

// ---------------------------------------------------------------------------
// Which miner
// ---------------------------------------------------------------------------

/// The two miners.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Miner {
    /// The miner inside this program (Go: `MinerBuiltIn`).
    BuiltIn,
    /// The CVN edition of XMRig (Go: `MinerXMRig`).
    Xmrig,
}

/// The fast miner's file name on this kind of machine.
pub fn fast_miner_file_name() -> &'static str {
    if cfg!(windows) { "xmrig.exe" } else { "xmrig" }
}

/// Whether a fast miner sits in the folder named `xmrig-cvn` beside this
/// program, one level further down, or beside the program itself (Go:
/// `fastMinerUnpacked`). `program_folder` is the folder the program's own
/// file is in, if that could be found out.
pub fn fast_miner_unpacked(program_folder: Option<&Path>) -> bool {
    let Some(folder) = program_folder else {
        return false;
    };
    fast_miner_places(folder)
        .iter()
        .any(|candidate| candidate.metadata().is_ok_and(|found| !found.is_dir()))
}

/// Where the fast miner is looked for inside the program's folder (Go:
/// `fastMinerPlaces`). The download unpacks into a folder of its own named
/// `xmrig-cvn`, so someone who made that folder first and unpacked into it
/// has the miner one level further down; it is found there too.
pub fn fast_miner_places(folder: &Path) -> [PathBuf; 3] {
    let name = fast_miner_file_name();
    [
        folder.join("xmrig-cvn").join(name),
        folder.join("xmrig-cvn").join("xmrig-cvn").join(name),
        folder.join(name),
    ]
}

/// Which miner to use: what was asked for on the command line first, then
/// in `CVN_MINER`, then in the settings file. With nothing asked for it is
/// the fast miner if one has been unpacked beside this program, and the
/// built-in miner if not (Go: `chosenMiner`).
pub fn chosen_miner(
    args: &[String],
    getenv: Getenv,
    settings: &SettingsFile,
    fast_miner_unpacked: bool,
) -> Result<Miner, String> {
    let mut choice = argument_value(args, "--miner");
    if choice.is_empty() {
        choice = getenv("CVN_MINER").trim().to_string();
    }
    if choice.is_empty() {
        choice = settings.text("miner").to_string();
    }
    if choice.is_empty() && fast_miner_unpacked {
        return Ok(Miner::Xmrig);
    }
    match lowercase_as_go(&choice.replace('-', "")).as_str() {
        "" | "builtin" | "cvn" => Ok(Miner::BuiltIn),
        "xmrig" | "xmrigcvn" | "fast" => Ok(Miner::Xmrig),
        _ => Err(format!(
            "{} is not a miner. Use --miner builtin (the miner inside this program) or --miner xmrig (the CVN edition of XMRig)",
            quoted(&choice)
        )),
    }
}

// ---------------------------------------------------------------------------
// A pool, and mining at one
// ---------------------------------------------------------------------------

/// Reads `--pool CVN_ADDRESS` from the command line: the address, or
/// nothing if the option was not given (Go: `poolAddressRequested`).
pub fn pool_address_requested(args: &[String]) -> Result<Option<String>, String> {
    for (place, arg) in args.iter().enumerate() {
        if arg != "--pool" {
            continue;
        }
        if place + 1 >= args.len() || args[place + 1].starts_with("--") {
            return Err(
                "--pool needs the address the pool's blocks are paid to: --pool CVN_..."
                    .to_string(),
            );
        }
        let address = args[place + 1].trim().to_string();
        if !looks_like_address(&address) {
            return Err(format!(
                "--pool was given {}, which is not a CVN wallet address: {}",
                quoted(&address),
                address_form_description()
            ));
        }
        return Ok(Some(address));
    }
    Ok(None)
}

/// The name of the setting that asks a machine to mine at a pool.
pub const POOL_MINE_SETTING: &str = "mine_at_pool";

/// Whether this machine was asked to mine at a pool, and where it was
/// asked: on the command line or in the settings file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolMineAsked {
    /// `--pool-mine`, or the setting's name as the owner is shown it.
    pub asked_by: String,
    /// What was given as the pool's address, as it was written.
    pub given: String,
}

/// A pool's address as a person writes it, "HOST" or "HOST:PORT", in the
/// form a connection is made to, or what the owner is told if it is none
/// (Go: `poolMineTarget`). It is strict about what a host may look like:
/// the text ends up on another program's command line.
pub fn pool_mine_target(text: &str, usual_port: i64) -> Result<String, String> {
    let mut text = text.trim();
    for prefix in ["stratum+tcp://", "stratum://", "tcp://"] {
        if text.len() > prefix.len()
            && text.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
        {
            text = &text[prefix.len()..];
            break;
        }
    }
    let not_one = || {
        format!(
            "{} is not a pool's address. Give the machine's name or number, with or without a port, and nothing else: pool.example.org or pool.example.org:{usual_port}",
            quoted(text)
        )
    };
    let usual = usual_port.to_string();
    let (mut host, mut port) = (text, usual.as_str());
    if text.starts_with('[') {
        // An IPv6 number in brackets, with or without a port.
        if let Some(parts) = split_host_port(text) {
            (host, port) = parts;
        } else if text.ends_with(']') && text.len() > 1 {
            host = &text[1..text.len() - 1];
        } else {
            return Err(not_one());
        }
    } else if text.matches(':').count() == 1 {
        (host, port) = split_host_port(text).ok_or_else(not_one)?;
    }
    if !is_plain_port(port) {
        return Err(not_one());
    }
    if parse_ip(host).is_none() && !looks_like_host_name(host) {
        return Err(not_one());
    }
    Ok(join_host_port(host, port))
}

/// Why no pool can be at an address, in words that follow "that address
/// is", or nothing if one can be. An IPv4 address written in the IPv6 form
/// is judged as IPv4.
fn no_pool_can_be_at(ip: IpAddr) -> Option<String> {
    let v4 = matches!(unmapped(ip), IpAddr::V4(_));
    let (kind, range) = if is_broadcast(ip) {
        (
            "the one for every machine on the local network at once",
            "255.255.255.255",
        )
    } else if is_link_local(ip) {
        (
            "on this machine's own link",
            if v4 { "169.254.0.0/16" } else { "fe80::/10" },
        )
    } else if is_unspecified(ip) {
        ("no address at all", if v4 { "0.0.0.0" } else { "::" })
    } else if is_multicast(ip) {
        (
            "one many machines listen on together",
            if v4 { "224.0.0.0/4" } else { "ff00::/8" },
        )
    } else {
        return None;
    };
    Some(format!("{kind} ({range})"))
}

/// What a pool's address is called when the owner is told of it, with
/// where it was given.
fn pool_address_named(target: &str, asked_by: &str) -> String {
    if asked_by.starts_with("--") {
        format!("{asked_by} {target}")
    } else {
        format!("{target}, given as {asked_by}")
    }
}

/// Whether a machine can mine at the pool `target`, as
/// [`pool_mine_target`] gives it, or what the owner is told if not: an
/// address on this machine's own link (169.254.0.0/16, fe80::/10, where
/// many clouds answer questions about the machine itself, at
/// 169.254.169.254 and on fe80::), no address at all, an address many
/// machines listen on together, or the one for every machine on the local
/// network. No pool can be at any of them, and the miner would open its
/// connection, and ask for the pool's page, there.
///
/// A pool on this computer or on the owner's own network is mined at, and
/// the owner is told in one line where it is, in case that was not meant:
/// that line is given. A pool anywhere else is mined at with nothing said.
/// Two clouds answer questions about the machine at addresses outside its
/// own link, 100.100.100.200 and fd00:ec2::254, but they lie in ranges real
/// pools use (100.64.0.0/10, fc00::/7), which are not refused whole for
/// them: those are mined at, with the line (part R15, L-2).
///
/// A name is looked up once, with `look_up`, and judged by every number it
/// stands for, save an IPv6 link-local one (fe80::/10) when it stands for
/// another a pool can be at (the fourth round of outside review, part R15,
/// L-1). One that cannot be looked up is taken as it always was: the fast
/// miner looks it up itself, and it is not looked at again.
///
/// Go: any address is taken, and nothing is said of it (the third round of
/// outside review, part R13, N-19).
pub fn pool_mine_place(
    target: &str,
    asked_by: &str,
    look_up: &dyn Fn(&str) -> Vec<IpAddr>,
) -> Result<Option<String>, String> {
    let host = split_host_port(target).map_or(target, |(host, _)| host);
    if let Some(ip) = parse_ip(host) {
        if let Some(why) = no_pool_can_be_at(ip) {
            return Err(format!(
                "{}: that address is {why}, where no pool can be. Nothing was started.",
                pool_address_named(target, asked_by)
            ));
        }
        return Ok(pool_place_said(ip, target));
    }
    let numbers = look_up(host);
    // A machine on the owner's own network, given by its name, may answer
    // for it with its IPv6 link-local address beside another (LLMNR,
    // mDNS). Such an answer is left out when the name has an address a pool
    // can be at; any other refused address still refuses the name.
    let has_a_place = numbers.iter().any(|&ip| no_pool_can_be_at(ip).is_none());
    for &ip in &numbers {
        let v6_link_local = matches!(unmapped(ip), IpAddr::V6(_)) && is_link_local(ip);
        if has_a_place && v6_link_local {
            continue;
        }
        if let Some(why) = no_pool_can_be_at(ip) {
            return Err(format!(
                "{}: {host} stands for {}, which is {why}, where no pool can be. Nothing was started.",
                pool_address_named(target, asked_by),
                ip_text(ip)
            ));
        }
    }
    Ok(numbers
        .iter()
        .find_map(|&ip| pool_place_said(ip, &format!("{target}, at {}", ip_text(ip)))))
}

/// The line that tells the owner the pool at `ip` is on this computer or
/// on their own network, or nothing if it is neither. `named` is how the
/// pool's address is written in it.
fn pool_place_said(ip: IpAddr, named: &str) -> Option<String> {
    if is_loopback(ip) {
        Some(format!("📍 The pool is on this computer ({named})."))
    } else if is_own_network(ip) {
        Some(format!(
            "📍 The pool is on your own network ({named}), not on the internet."
        ))
    } else {
        None
    }
}

/// Whether a text is written as the name of a machine: letters, digits and
/// hyphens, in parts separated by dots (Go: `looksLikeHostName`).
///
/// Go: a name may be all digits and dots, so what looks like an IPv4
/// number and is none (`256.1.1.1`, `203.0.113.09`, `1.2.3`) is taken for
/// a machine's name, and so is a single digit. That is mended here: a
/// name whose last part is all digits is no name, since no name on the
/// internet ends so (number 107 in `PARITY.md`). A true IPv4 number is
/// read as a number before this is asked.
pub(crate) fn looks_like_host_name(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    let last = host.rsplit('.').next().unwrap_or_default();
    if last.bytes().all(|c| c.is_ascii_digit()) {
        return false;
    }
    host.split('.').all(|part| {
        !part.is_empty()
            && part.len() <= 63
            && !part.starts_with('-')
            && !part.ends_with('-')
            && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
    })
}

/// The first half of Go's `poolMineRequested`: whether it was asked at
/// all, where, and what was given. The second half reads the pool's
/// address ([`pool_mine_target`]).
pub fn pool_mine_requested(args: &[String], settings: &SettingsFile) -> Option<PoolMineAsked> {
    let (mut given, mut on_command_line) = (String::new(), false);
    for (place, arg) in args.iter().enumerate() {
        if arg == "--pool-mine" {
            (on_command_line, given) = (true, String::new());
            if place + 1 < args.len() && !args[place + 1].starts_with("--") {
                given = args[place + 1].clone();
            }
        } else if let Some(rest) = arg.strip_prefix("--pool-mine=") {
            (on_command_line, given) = (true, rest.to_string());
        }
    }
    if on_command_line {
        return Some(PoolMineAsked {
            asked_by: "--pool-mine".to_string(),
            given,
        });
    }
    let given = settings.text(POOL_MINE_SETTING).to_string();
    if given.is_empty() {
        return None;
    }
    Some(PoolMineAsked {
        asked_by: format!("\"{POOL_MINE_SETTING}\" in miner_config.json"),
        given,
    })
}

/// Whether the program was started to pay out from a pool (Go:
/// `poolPayRequested`).
pub fn pool_pay_requested(args: &[String]) -> bool {
    has_argument(args, "--pool-pay")
}

// ---------------------------------------------------------------------------
// Backups
// ---------------------------------------------------------------------------

/// The backup options on the command line: how many hours lie between two
/// backups and how many are kept, or nothing with `--no-backups` (Go:
/// `backupSettings`). `backups.rs` makes them.
pub fn backup_settings(args: &[String]) -> Option<(i64, i64)> {
    if has_argument(args, "--no-backups") {
        return None;
    }
    let at_least_one = |name: &str, otherwise: i64| match atoi_as_go(&argument_value(args, name)) {
        Some(asked) if asked >= 1 => asked,
        _ => otherwise,
    };
    Some((
        at_least_one("--backup-hours", 24),
        at_least_one("--backup-keep", 7),
    ))
}

/// A whole number as Go's `strconv.ParseInt(text, 10, 64)` reads one:
/// digits with at most one sign before them, and nothing that does not fit
/// 64 bits.
pub fn atoi_as_go(text: &str) -> Option<i64> {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}
