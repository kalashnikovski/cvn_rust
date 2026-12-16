//! Paying out from a pool: what the pool's node answers on its local port,
//! and the command that signs (Go: `poolPayAPI`, `startPoolPayListener`
//! and `RunPoolPay`).
//!
//! The pool's key is never on the node. `--pool-pay` is a second run of
//! the program on the pool's own machine: it is given the key, asks the
//! node what is owed, looks each payment over, signs it and hands it back.
//! The node checks each signed transfer against what it prepared before it
//! sends it.
//!
//! The two talk over a port that listens on this machine only (the port
//! for mining work plus one). A request that came through another program
//! on the way, such as a web server put in front of the node, is refused.
//!
//! Go: the command believes whatever answers on that port, and the node
//! answers any program on the machine. Here the node keeps a key beside its
//! record, the command reads it, and each proves every message it sends
//! with it (the third round of outside review, part R11, P-01).

use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use cvn_core::address::address_of_public_key;
use cvn_core::amount::{Amount, format_units};
use cvn_core::network::Network;
use cvn_core::recovery::{PasswordLock, trimmed_as_go};
use cvn_core::wallet::sign_transfer;
use cvn_core::wire::{Input, Output, decode_transfer_from_peer};
use cvn_pool::PoolRecord;
use cvn_pool::local::{
    ANSWERED_BEFORE, NONCE_HEADER, NOT_BY_ITS_ADDRESS, NOT_NOW, NOT_PROVED, NOT_THIS_MACHINE,
    NonceRefused, NoncesTaken, PAY_KEY_FILE, PREPARE_AT_MOST, PROOF_HEADER, Prepared,
    RELEASE_AT_MOST, SIGNED_AT_MOST, TIME_HEADER, TOO_MANY, called_by_its_address, error_reply,
    from_this_machine, is_nonce, is_proof, password_file_too_open, pay_host, pay_port,
    pay_port_names, pay_time, proof_holds, read_release_request, read_signed_reply,
    read_signed_request, release_reply, release_request, reply_proof, request_proof, sent_lately,
    shown_plainly, signed_reply, signed_request,
};
use cvn_pool::pay::{Paying, Settings, Told, no_coin_in_two_payments, payment_looks_right};
use cvn_pool::payments::Payment;
use cvn_wallet::keys::KeyFile;
use cvn_wallet::nodes::{COIN_LIST_LIMIT_BYTES, Web};
use zeroize::Zeroizing;

use super::places::Chosen;
use super::pool::PoolRunning;
use super::run::Program;
use super::voice::Voice;
use super::wallet::HideTyping;
use crate::keeper::Clock;
use crate::pool_node::PoolNode;
use crate::web::{Body, Limits, Request, Response, Serving, Site, serve};

/// How long the command waits for the node's answer.
const ANSWER_WITHIN: Duration = Duration::from_secs(180);

/// "host:port", with an IPv6 host in brackets.
fn joined(host: &str, port: i64) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

// ---------------------------------------------------------------------------
// The key the two prove their messages with
// ---------------------------------------------------------------------------

/// The key the pool's node and its paying command prove their messages to
/// each other with: 32 random bytes, kept in memory that is wiped.
///
/// Go: the paying command believes whatever answers on the port. When the
/// node is stopped, any other program on the machine may take the port and
/// answer with payments to addresses of its own, and a command run by a
/// timer signs them. Any user of the machine may also ask the node to
/// prepare payments and give them back. The node now makes this key beside
/// its record, the command reads it, and each proves every message with it
/// (the third round of outside review, part R11, P-01).
pub type PayKey = Zeroizing<[u8; 32]>;

/// The most a key file is read to: the key is 64 characters and a newline.
const KEY_FILE_AT_MOST: u64 = 4096;

/// Why a key file was not used.
pub enum KeyFileRefused {
    /// It is a link: it is not followed.
    Link,
    NotAFile,
    /// It does not hold 64 hex digits.
    NotAKey,
    /// It could not be read; one that is not there is among these.
    Fault(std::io::Error),
}

/// Whether two looks at a file are at the same file. Where the machine
/// does not say which file a look was at, they are taken to be.
#[cfg(unix)]
fn same_file(named: &std::fs::Metadata, opened: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    named.dev() == opened.dev() && named.ino() == opened.ino()
}

#[cfg(not(unix))]
fn same_file(_: &std::fs::Metadata, _: &std::fs::Metadata) -> bool {
    true
}

/// Reads the 32 bytes a key file holds as 64 hex digits, with nothing but
/// blank space after them.
fn key_from_text(text: &[u8]) -> Option<PayKey> {
    let digits = text.trim_ascii_end();
    if digits.len() != 64 {
        return None;
    }
    let value = |digit: u8| match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        _ => None,
    };
    let mut key = Zeroizing::new([0u8; 32]);
    for (byte, pair) in key.iter_mut().zip(digits.as_chunks::<2>().0) {
        *byte = value(pair[0])? << 4 | value(pair[1])?;
    }
    Some(key)
}

/// Reads a key file: the key, and the file's permissions where the machine
/// writes them as Linux does. A link is not followed, and the file that is
/// read is the one that was looked at by its name.
pub fn read_key_file(path: &Path) -> Result<(PayKey, Option<u32>), KeyFileRefused> {
    read_key_file_as_it_is(path).map(|(key, opened)| (key, permissions_of(&opened)))
}

/// The same: the key, and what the machine says of the file that was read.
fn read_key_file_as_it_is(path: &Path) -> Result<(PayKey, std::fs::Metadata), KeyFileRefused> {
    use std::io::Read;
    let named = std::fs::symlink_metadata(path).map_err(KeyFileRefused::Fault)?;
    if named.file_type().is_symlink() {
        return Err(KeyFileRefused::Link);
    }
    if !named.is_file() {
        return Err(KeyFileRefused::NotAFile);
    }
    let file = std::fs::File::open(path).map_err(KeyFileRefused::Fault)?;
    let opened = file.metadata().map_err(KeyFileRefused::Fault)?;
    // Another file put under the name in the moment between.
    if !opened.is_file() || !same_file(&named, &opened) {
        return Err(KeyFileRefused::NotAFile);
    }
    let most = usize::try_from(KEY_FILE_AT_MOST).unwrap_or(usize::MAX);
    let mut raw = Zeroizing::new(Vec::with_capacity(most.saturating_add(1)));
    file.take(KEY_FILE_AT_MOST.saturating_add(1))
        .read_to_end(&mut raw)
        .map_err(KeyFileRefused::Fault)?;
    if raw.len() > most {
        return Err(KeyFileRefused::NotAKey);
    }
    let key = key_from_text(&raw).ok_or(KeyFileRefused::NotAKey)?;
    Ok((key, opened))
}

/// Why the node does not use a key file that is there, as the machine
/// says who owns it and who may read and write it: nothing if it is the
/// node's user's alone. Where the machine does not write that as Linux
/// does, nothing is said; the node made its own file its owner's alone
/// ([`make_key_file`]).
///
/// The node used whatever file was there, and only the paying command
/// looked at who may read it (the fourth round of outside review, part
/// R14-2).
#[cfg(unix)]
fn key_file_not_its_own(shown: &str, facts: &std::fs::Metadata) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let mode = facts.mode() & 0o777;
    if password_file_too_open(mode) {
        return Some(format!(
            "{shown} may be read or written by users of this machine other than its owner (its permissions are {mode:04o}). Whoever may read it can answer as this node, and whoever may write it can put a key of their own in it. Make it its owner's alone:  chmod 600 {shown}"
        ));
    }
    // SAFETY: `geteuid` reads no memory of this program's and cannot fail.
    let user = unsafe { libc::geteuid() };
    let owner = facts.uid();
    if owner != user {
        return Some(format!(
            "{shown} belongs to another user of this machine (number {owner}), not to the one this node runs as (number {user}). Whoever owns it can put a key of their own in it. Make it this node's user's:  chown {user} {shown}"
        ));
    }
    None
}

#[cfg(not(unix))]
fn key_file_not_its_own(_: &str, _: &std::fs::Metadata) -> Option<String> {
    None
}

/// Makes the key file new: never through a link or over a file that is
/// there, and its owner's alone. On Windows it takes nothing from its
/// folder, and its owner alone may open it; it took what the folder handed
/// down, which outside a user's own folders lets every user of the machine
/// read and change it (the fourth round of outside review, part R14-2).
fn make_key_file(path: &Path, key: &PayKey) -> std::io::Result<()> {
    use std::io::Write;
    let mut file = cvn_wallet::record::new_private_file(path)?;
    // Written straight into memory that is wiped, and of its full length
    // from the first, so that no copy of the key is left behind.
    let mut text = Zeroizing::new(Vec::with_capacity(65));
    for byte in key.iter() {
        text.push(b"0123456789abcdef"[usize::from(byte >> 4)]);
        text.push(b"0123456789abcdef"[usize::from(byte & 15)]);
    }
    text.push(b'\n');
    let written = file.write_all(&text).and_then(|()| file.sync_all());
    if written.is_err() {
        // Half a key would be refused at the next start; none is made anew.
        drop(file);
        let _ = std::fs::remove_file(path);
    }
    written
}

/// The key of the pool's node, kept in `folder`, the folder that holds the
/// pool's record. It is made there if it is not there yet, and is kept
/// from then on: the key, and whether it was made now. Why not, if a key
/// that is there cannot be used.
pub fn pay_key_beside(
    folder: &Path,
    random_bytes: &dyn Fn() -> Option<[u8; 32]>,
) -> Result<(PayKey, bool), String> {
    let path = folder.join(PAY_KEY_FILE);
    let shown = path.display();
    let refused = |why: KeyFileRefused| match why {
        KeyFileRefused::Link => format!(
            "{shown} is a link. The key for the paying command must be a file of its own, and nothing was read through the link"
        ),
        KeyFileRefused::NotAFile => format!("{shown} is not a file"),
        KeyFileRefused::NotAKey => format!(
            "{shown} does not hold a key for the paying command, which is 64 characters of 0 to 9 and a to f"
        ),
        KeyFileRefused::Fault(error) => format!("{shown} could not be read: {error}"),
    };
    let taken = |read: Result<(PayKey, std::fs::Metadata), KeyFileRefused>| {
        let (key, facts) = read.map_err(refused)?;
        match key_file_not_its_own(&shown.to_string(), &facts) {
            Some(why) => Err(why),
            None => Ok((key, false)),
        }
    };
    match read_key_file_as_it_is(&path) {
        Err(KeyFileRefused::Fault(error)) if error.kind() == std::io::ErrorKind::NotFound => {}
        read => return taken(read),
    }
    // Drawn into memory that is wiped, and copied from there into the key
    // (the fourth round of outside review, part R14-5).
    let drawn = Zeroizing::new(random_bytes());
    let Some(drawn) = drawn.as_ref() else {
        return Err(format!(
            "no key for the paying command could be made at {shown}: this machine gave no random numbers"
        ));
    };
    let mut key: PayKey = Zeroizing::new([0; 32]);
    key.copy_from_slice(drawn);
    match make_key_file(&path, &key) {
        Ok(()) => Ok((key, true)),
        // Made by another in the moment between: that one is read.
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            taken(read_key_file_as_it_is(&path))
        }
        Err(error) => Err(format!(
            "no key for the paying command could be made at {shown}: {error}"
        )),
    }
}

// ---------------------------------------------------------------------------
// The node's side
// ---------------------------------------------------------------------------

/// What the pool's node answers to the paying command.
pub struct PayPages {
    pub record: Arc<PoolRecord>,
    pub paying: Arc<Paying>,
    pub node: PoolNode,
    pub clock: Arc<dyn Clock>,
    /// Tells the operator what a request came to, and asks for a copy of
    /// the record where one is called for.
    pub tell: Box<dyn Fn(&Told) + Send + Sync>,
    /// The names this port answers to ([`pay_port_names`]), set once the
    /// port is open and its number known. Until then it answers nobody.
    pub names: OnceLock<Vec<String>>,
    /// The key the paying command proves its messages with, and this port
    /// its answers ([`pay_key_beside`]).
    pub key: PayKey,
    /// The numbers used once of the requests taken in the last minute or
    /// so: a request is taken once (the fourth round of outside review,
    /// part R14-1).
    pub taken: Mutex<NoncesTaken>,
}

fn json(status: u16, text: String) -> Response {
    let mut response = Response::new(status);
    response.set("Content-Type", "application/json");
    response.body = text.into_bytes();
    response.body.push(b'\n');
    response
}

/// The first value of a header, whatever capitals its name came in.
fn header_named<'a>(request: &'a Request, name: &str) -> &'a str {
    request
        .headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map_or("", |(_, value)| value.as_str())
}

impl Site for PayPages {
    fn answer(&self, request: &Request, body: &mut dyn Body) -> Response {
        let path = request.address.path.as_slice();
        if !matches!(path, b"/prepare" | b"/signed" | b"/release") {
            let mut response = Response::new(404);
            response.set("Content-Type", "text/plain; charset=utf-8");
            response.body = b"404 page not found\n".to_vec();
            return response;
        }
        let mut response = self.answered(path, request, body);
        // Every answer to a request that gave a number used once carries
        // the proof that it is this node's, for that request: the paying
        // command believes no other (the third round of outside review,
        // part R11, P-01).
        let nonce = header_named(request, NONCE_HEADER);
        if is_nonce(nonce) {
            let proof = reply_proof(
                &self.key[..],
                &self.node.keeper.network().name,
                &String::from_utf8_lossy(path),
                nonce,
                response.status,
                &response.body,
            );
            response.set(PROOF_HEADER, proof);
        }
        response
    }
}

impl PayPages {
    /// The answer to a request for one of the three pages.
    fn answered(&self, path: &[u8], request: &Request, body: &mut dyn Body) -> Response {
        if !from_this_machine(&request.remote, |name| request.has_header(name)) {
            return json(403, error_reply(NOT_THIS_MACHINE));
        }
        // Before anything of the request is read.
        let by_its_address = self
            .names
            .get()
            .is_some_and(|names| called_by_its_address(&request.host, names));
        if !by_its_address {
            return json(403, error_reply(NOT_BY_ITS_ADDRESS));
        }
        if request.method != "POST" {
            return json(405, String::new());
        }
        // A page open in a browser on this machine can make the browser
        // post here, but not with this content type.
        if !request
            .header("Content-Type")
            .starts_with("application/json")
        {
            return json(415, String::new());
        }
        // Nothing the request holds is read for a request that does not
        // carry a number used once, a time and a proof as the paying
        // command writes them: the node read up to 512 KiB from any
        // program on the machine before it looked (the fourth round of
        // outside review, part R14-3).
        let nonce = header_named(request, NONCE_HEADER);
        let given = header_named(request, PROOF_HEADER);
        let Some(sent) = pay_time(header_named(request, TIME_HEADER))
            .filter(|_| is_nonce(nonce) && is_proof(given))
        else {
            return json(403, error_reply(NOT_PROVED));
        };
        let at_most = match path {
            b"/prepare" => PREPARE_AT_MOST,
            b"/signed" => SIGNED_AT_MOST,
            _ => RELEASE_AT_MOST,
        };
        let Some(body) = body.read_all(at_most) else {
            return if path == b"/release" {
                json(400, String::new())
            } else {
                json(400, error_reply("the request could not be read"))
            };
        };
        // Go: any program on this machine may ask. Only the paying command
        // of this pool may now: it proves each request with the key kept
        // beside the pool's record, and nothing is prepared, taken or given
        // back for a request without that proof (the third round of
        // outside review, part R11, P-01). The proof covers the time the
        // request was sent, and a request is taken within a minute of it
        // and once: the first proof covered no time, and a copy of a
        // request was good for ever (the fourth round, part R14-1).
        let (record, paying, node) = (&self.record, &self.paying, &self.node);
        let network = &node.keeper.network().name;
        let made = request_proof(
            &self.key[..],
            network,
            &String::from_utf8_lossy(path),
            nonce,
            sent,
            &body,
        );
        if !proof_holds(&made, given) {
            return json(403, error_reply(NOT_PROVED));
        }
        let now = self.clock.unix();
        if !sent_lately(sent, now) {
            return json(403, error_reply(NOT_NOW));
        }
        let taken = self
            .taken
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take(nonce, sent, now);
        match taken {
            Ok(()) => {}
            Err(NonceRefused::TakenBefore) => return json(403, error_reply(ANSWERED_BEFORE)),
            Err(NonceRefused::TooMany) => return json(503, error_reply(TOO_MANY)),
        }
        match path {
            b"/prepare" => {
                let settings = &paying.settings;
                let mut reply = Prepared {
                    pool_address: paying.pools_address.clone(),
                    network: network.clone(),
                    minimum_units: settings.minimum_payment_units,
                    fee_units: settings.payment_fee_units,
                    ..Prepared::default()
                };
                let mut told = Told::default();
                let run = paying.prepare(record, node, now, &mut told);
                (self.tell)(&told);
                let status = match run {
                    Ok(run) => {
                        reply.payments = run.payments;
                        reply.reason = run.reason;
                        200
                    }
                    Err(error) => {
                        reply.error = error;
                        503
                    }
                };
                json(status, reply.to_json())
            }
            b"/signed" => {
                let asked = read_signed_request(&body).and_then(|(serial, transfer)| {
                    let signed = decode_transfer_from_peer(transfer.as_bytes()).ok()?;
                    Some((serial, signed))
                });
                let Some((serial, signed)) = asked else {
                    return json(400, error_reply("the request could not be read"));
                };
                let mut told = Told::default();
                let answer = paying.accept_signed(record, node, serial, &signed, now, &mut told);
                (self.tell)(&told);
                json(
                    if answer.is_ok() { 200 } else { 400 },
                    signed_reply(&answer),
                )
            }
            // The command gives back payments it will not sign after all,
            // so that their amounts and coins need not wait out the ten
            // minutes.
            _ => {
                let Some(serials) = read_release_request(&body) else {
                    return json(400, String::new());
                };
                let released = paying.release(record, node, &serials);
                json(200, release_reply(released))
            }
        }
    }
}

/// Opens the port the paying command talks to, on this machine's own
/// address only (Go: `startPoolPayListener`).
pub fn start_pay_listener(
    pool: &Arc<PoolRunning>,
    clock: &Arc<dyn Clock>,
    listen_host: &str,
    stratum_port: i64,
    key: PayKey,
) -> Result<Serving, String> {
    let host = pay_host(listen_host);
    let address = joined(&host, pay_port(stratum_port));
    let telling = Arc::clone(pool);
    let pages = Arc::new(PayPages {
        record: Arc::clone(&pool.record),
        paying: Arc::clone(&pool.paying),
        node: pool.node.clone(),
        clock: Arc::clone(clock),
        tell: Box::new(move |told| telling.tell(told)),
        names: OnceLock::new(),
        key,
        taken: Mutex::new(NoncesTaken::default()),
    });
    let serving = serve(
        &address,
        Arc::clone(&pages) as Arc<dyn Site>,
        Limits::default(),
    )
    .map_err(|error| {
        format!("the pool could not open {address} for the paying command: {error}")
    })?;
    let _ = pages
        .names
        .set(pay_port_names(&host, serving.address().port()));
    Ok(serving)
}

// ---------------------------------------------------------------------------
// The paying command
// ---------------------------------------------------------------------------

/// `--password-file PATH` (Go: the second answer of `poolPayRequested`).
pub fn password_file_requested(args: &[String]) -> String {
    let mut file = String::new();
    for (place, arg) in args.iter().enumerate() {
        if arg == "--password-file"
            && let Some(path) = args.get(place + 1)
        {
            file.clone_from(path);
        }
    }
    file
}

/// `--pay-key-file PATH`: where the key the pool's node keeps is read from.
/// Without it, [`PAY_KEY_FILE`] in the folder systemd hands the command
/// ([`CREDENTIALS_FOLDER_SETTING`]), or else in the folder it is run in.
pub fn pay_key_file_requested(args: &[String]) -> String {
    let mut file = String::new();
    for (place, arg) in args.iter().enumerate() {
        if arg == "--pay-key-file"
            && let Some(path) = args.get(place + 1)
        {
            file.clone_from(path);
        }
    }
    file
}

/// The setting systemd names the folder in that holds the files it hands a
/// service (`LoadCredential=`).
pub const CREDENTIALS_FOLDER_SETTING: &str = "CREDENTIALS_DIRECTORY";

/// The password file's name in that folder. The saved key is
/// `wallet_key.json` there, and the key the pool's node keeps is
/// [`PAY_KEY_FILE`], as in the folder the command is run in.
pub const HANDED_PASSWORD_FILE: &str = "password";

/// The folder systemd hands the paying service its files in, where
/// [`CREDENTIALS_FOLDER_SETTING`] names one. A name that is not a folder is
/// said and passed over.
///
/// Go: the command reads the saved key from the folder it is run in, and
/// the password from the file named; the paying service runs as root to
/// read them in root's folder. Here systemd may hand all three files to a
/// passing user it makes for the service (the third round of outside
/// review, part R11, decided by Nikola on 15 December 2026).
fn handed_folder(talk: &PayCommand) -> Option<Handed> {
    let named = (talk.getenv)(CREDENTIALS_FOLDER_SETTING);
    if named.is_empty() {
        return None;
    }
    let folder = PathBuf::from(&named);
    if folder.is_dir() {
        // Looked at first, and then read from as looked at: the files are
        // read through the path judged, not through the name (the fourth
        // round of outside review, part R16, F-5).
        let looked_at = looked_at(&folder);
        talk.voice.print(&format!(
            " Files not named on the command line are read from {named}, the folder systemd hands this command ({CREDENTIALS_FOLDER_SETTING})."
        ));
        Some(Handed {
            named: folder,
            looked_at,
        })
    } else {
        talk.voice.print(&format!(
            "⚠️ {CREDENTIALS_FOLDER_SETTING} names {named}, which is not a folder. It is passed over."
        ));
        None
    }
}

/// Why a file in the folder systemd hands the paying command is not used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HandedFileOpen {
    /// Users of the machine outside its owner and its group may read it,
    /// write to it or run it.
    ToOthers,
    /// Its group may write to it.
    ToGroupWriting,
    /// Its group may read it, and the folder is not one systemd made for
    /// the command: there only its owner may.
    NotSystemdsFolder,
}

/// Whether a file the paying command takes from the folder systemd hands
/// it, by default, may be used: nothing if it may, why not otherwise.
/// `folder` is the folder's path with every link in it followed,
/// `folder_mode` and `file_mode` their permissions.
///
/// systemd gives the passing user its copies through an ACL where the
/// folder allows one, and the permissions of a file with an ACL show the
/// ACL's mask where its group's are written: such a file reads 0440 though
/// nobody but the passing user may read it. So in a folder systemd made
/// for the command (one under `/run/credentials/` that gives nothing to
/// others) the group may read the file, and nothing more; any right for
/// others, and a group that may write, are refused there too. In any other
/// folder the file is its owner's alone, as a file named by a flag is
/// (Nikola, 15 December 2026).
pub fn handed_file_open_to(
    folder: &Path,
    folder_mode: u32,
    file_mode: u32,
) -> Option<HandedFileOpen> {
    if file_mode & 0o007 != 0 {
        return Some(HandedFileOpen::ToOthers);
    }
    if file_mode & 0o020 != 0 {
        return Some(HandedFileOpen::ToGroupWriting);
    }
    if file_mode & 0o070 == 0 || made_by_systemd(folder, folder_mode) {
        return None;
    }
    Some(HandedFileOpen::NotSystemdsFolder)
}

/// Where systemd makes the folders it hands services their files in.
const SYSTEMDS_CREDENTIALS: &str = "/run/credentials";

/// Whether a folder, its links followed, is one systemd made for a
/// service: inside [`SYSTEMDS_CREDENTIALS`], with no step back up in its
/// path, and giving nothing to others.
fn made_by_systemd(folder: &Path, folder_mode: u32) -> bool {
    let base = Path::new(SYSTEMDS_CREDENTIALS);
    folder.starts_with(base)
        && folder != base
        && !folder
            .components()
            .any(|step| matches!(step, std::path::Component::ParentDir))
        && folder_mode & 0o007 == 0
}

/// The folder systemd hands the command its files in: as named, and, where
/// the machine says, its path with every link followed and its permissions.
struct Handed {
    named: PathBuf,
    looked_at: Option<(PathBuf, u32)>,
}

impl Handed {
    /// The folder the files are read from: the path that was judged, every
    /// link in it followed, where the machine gave one; else the folder as
    /// named. A name that came to stand for another folder after the
    /// judging is not read through (the fourth round of outside review,
    /// part R16, F-5). What the command says names the folder as given.
    fn read_from(&self) -> &Path {
        self.looked_at
            .as_ref()
            .map_or(self.named.as_path(), |(followed, _)| followed.as_path())
    }

    /// Why a file the command takes from here by default, with these
    /// permissions, is not used. A folder whose path and permissions could
    /// not be had is not taken for systemd's.
    fn file_open_to(&self, file_mode: u32) -> Option<HandedFileOpen> {
        match &self.looked_at {
            Some((folder, folder_mode)) => handed_file_open_to(folder, *folder_mode, file_mode),
            None => handed_file_open_to(Path::new(""), 0o777, file_mode),
        }
    }
}

/// The folder's path with every link followed, and its permissions.
#[cfg(unix)]
fn looked_at(folder: &Path) -> Option<(PathBuf, u32)> {
    let followed = std::fs::canonicalize(folder).ok()?;
    let facts = std::fs::symlink_metadata(&followed).ok()?;
    if !facts.is_dir() {
        return None;
    }
    Some((followed, permissions_of(&facts)?))
}

#[cfg(not(unix))]
fn looked_at(_: &Path) -> Option<(PathBuf, u32)> {
    None
}

/// What the command says of a file it took from the folder systemd hands
/// it and did not use.
fn handed_file_refused(voice: &Voice, shown: &str, folder: &Path, mode: u32, why: HandedFileOpen) {
    let first = match why {
        HandedFileOpen::ToOthers => format!(
            "❌ {shown} may be read or written by users of this machine other than its owner and its group (its permissions are {mode:04o})."
        ),
        HandedFileOpen::ToGroupWriting => {
            format!("❌ {shown} may be written by its group (its permissions are {mode:04o}).")
        }
        HandedFileOpen::NotSystemdsFolder => format!(
            "❌ {shown} may be read by its group (its permissions are {mode:04o}), and {} is not a folder systemd made for this command: one under {SYSTEMDS_CREDENTIALS}/ that gives nothing to other users. There it must be its owner's alone.",
            folder.display()
        ),
    };
    voice.print(&format!("{first} Nothing was read from it."));
}

/// The most a password file may hold. A private key is 64 characters,
/// twenty-four recovery words come to some two hundred, and no password a
/// person keeps is near this.
pub const PASSWORD_FILE_AT_MOST: u64 = 4096;

/// The permissions of a file that is open, where the machine writes them
/// as Linux does.
#[cfg(unix)]
fn permissions_of(facts: &std::fs::Metadata) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    Some(facts.permissions().mode() & 0o777)
}

#[cfg(not(unix))]
fn permissions_of(_: &std::fs::Metadata) -> Option<u32> {
    None
}

/// Why a password file was not used.
enum PasswordFileRefused {
    /// Others on this machine may read it: its permissions.
    TooOpen(u32),
    /// Taken from the folder systemd hands the command, it is open to
    /// more than that folder allows: its permissions, and why.
    HandedOpen(u32, HandedFileOpen),
    NotAFile,
    TooLong,
    Fault(std::io::Error),
}

/// Reads a password file: what it holds, and whether who may read it
/// could be looked at on this machine.
///
/// Go: the permissions are asked of the name and the file is then read by
/// its name, whole, whatever its size; between the two the name may have
/// come to stand for another file. Here the file is opened once, what is
/// asked is asked of the open file, and no more is read from it than a
/// key or a password can come to, into memory that is wiped (the third
/// round of outside review, part R11, P-04).
fn read_password_file(
    path: &Path,
    handed: Option<&Handed>,
) -> Result<(Zeroizing<Vec<u8>>, bool), PasswordFileRefused> {
    use std::io::Read;
    let file = std::fs::File::open(path).map_err(PasswordFileRefused::Fault)?;
    let facts = file.metadata().map_err(PasswordFileRefused::Fault)?;
    if !facts.is_file() {
        return Err(PasswordFileRefused::NotAFile);
    }
    let permissions = permissions_of(&facts);
    // A file taken from the folder systemd hands the command is held as
    // that folder allows; any other, its owner's alone.
    if let Some(mode) = permissions {
        match handed {
            Some(handed) => {
                if let Some(why) = handed.file_open_to(mode) {
                    return Err(PasswordFileRefused::HandedOpen(mode, why));
                }
            }
            None if password_file_too_open(mode) => {
                return Err(PasswordFileRefused::TooOpen(mode));
            }
            None => {}
        }
    }
    // Room for all of it from the first, so that nothing read is left
    // behind in memory when the room grows.
    let most = usize::try_from(PASSWORD_FILE_AT_MOST).unwrap_or(usize::MAX);
    let mut raw = Zeroizing::new(Vec::with_capacity(most.saturating_add(1)));
    file.take(PASSWORD_FILE_AT_MOST.saturating_add(1))
        .read_to_end(&mut raw)
        .map_err(PasswordFileRefused::Fault)?;
    if raw.len() > most {
        return Err(PasswordFileRefused::TooLong);
    }
    Ok((raw, permissions.is_some()))
}

/// What the paying command needs of the program and the machine.
pub struct PayCommand<'a> {
    pub voice: &'a Voice,
    pub args: &'a [String],
    /// The folder a saved key is looked for in, where systemd hands the
    /// command no folder of its own ([`CREDENTIALS_FOLDER_SETTING`]).
    pub folder: &'a Path,
    pub clock: &'a dyn Clock,
    pub network: &'a Network,
    /// The way to the pool's node.
    pub web: &'a dyn Web,
    /// What is typed.
    pub typed: &'a Mutex<Box<dyn BufRead + Send>>,
    pub hide_typing: &'a HideTyping,
    /// Where the pool's node listens for this command, as "host:port".
    pub at: String,
    /// Random bytes: a number used once for each request.
    pub random_bytes: &'a dyn Fn() -> Option<[u8; 32]>,
    /// The environment: what a name is set to, or an empty text.
    pub getenv: &'a dyn Fn(&str) -> String,
}

/// Why a request to the pool's node came to nothing.
enum CallFault {
    /// No answer, or none that could be read whole: why.
    Unanswered(String),
    /// An answer without the proof made with the pool's key: it is not the
    /// pool's node that answered.
    NotThePool,
    /// This machine gave no random numbers, so no request could be proved
    /// and none was made.
    NoRandomNumbers,
}

impl PayCommand<'_> {
    /// Hands a message in, proved with the key, and gives the status and
    /// the answer, once the answer is shown to be the pool's node's.
    fn call(&self, key: &PayKey, path: &str, message: &str) -> Result<(u16, Vec<u8>), CallFault> {
        let network = &self.network.name;
        let nonce = (self.random_bytes)()
            .map(|drawn| cvn_core::hash::hex_lower(&drawn))
            .ok_or(CallFault::NoRandomNumbers)?;
        let sent = self.clock.unix();
        let proof = request_proof(&key[..], network, path, &nonce, sent, message.as_bytes());
        // One byte more than the limit is asked for, so that a longer
        // answer shows (the third round of outside review, part R11, M-02;
        // Go: an answer cut off on its way is said to be too long, and one
        // too long is read to the limit and taken for the whole).
        let (answer, came_with) = self
            .web
            .post_json_with_headers(
                &format!("http://{}{path}", self.at),
                message.as_bytes(),
                &[
                    (NONCE_HEADER, &nonce),
                    (TIME_HEADER, &sent.to_string()),
                    (PROOF_HEADER, &proof),
                ],
                ANSWER_WITHIN,
                COIN_LIST_LIMIT_BYTES + 1,
            )
            .map_err(CallFault::Unanswered)?;
        // The pool answers on this machine only. Its answer is read to a
        // limit all the same, as every answer from a node is.
        if !answer.whole {
            return Err(CallFault::Unanswered(
                "the pool's answer was cut off on its way".to_string(),
            ));
        }
        if answer.body.len() as u64 > COIN_LIST_LIMIT_BYTES {
            return Err(CallFault::Unanswered(
                "the pool's answer was longer than any it gives".to_string(),
            ));
        }
        // Go: whatever answers is believed. Nothing of an answer is looked
        // at before it is shown to be the pool's node's, for this request
        // (the third round of outside review, part R11, P-01).
        let given = came_with
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(PROOF_HEADER))
            .map_or("", |(_, value)| value.as_str());
        let made = reply_proof(&key[..], network, path, &nonce, answer.status, &answer.body);
        if !proof_holds(&made, given) {
            return Err(CallFault::NotThePool);
        }
        Ok((answer.status, answer.body))
    }

    /// Gives back payments that will not be signed after all.
    fn release(&self, key: &PayKey, payments: &[Payment]) {
        let serials: Vec<u64> = payments.iter().map(|payment| payment.serial).collect();
        if !serials.is_empty() {
            let _ = self.call(key, "/release", &release_request(&serials));
        }
    }

    /// One line of what is typed, without the blank space at its ends.
    /// Room is made for a line as long as a password file may be first, so
    /// that a password typed is not left behind where the room grew (the
    /// third round of outside review, part R11, P-03).
    fn line_typed(&self) -> Zeroizing<Vec<u8>> {
        let most = usize::try_from(PASSWORD_FILE_AT_MOST).unwrap_or(usize::MAX);
        let mut raw = Zeroizing::new(Vec::with_capacity(most.saturating_add(1)));
        let mut typed = self.typed.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = typed.read_until(b'\n', &mut raw);
        Zeroizing::new(trimmed_as_go(&raw).to_vec())
    }
}

/// `--pool-pay`: signs the payments the pool's node on this machine has
/// prepared and hands them back. It gives the answer the program ends
/// with (Go: `RunPoolPay`).
pub fn run_pool_pay(program: &Program, chosen: &Chosen) -> i32 {
    let world = &program.wallet_world;
    let getenv = |name: &str| program.env(name);
    let command = PayCommand {
        voice: &program.voice,
        args: &program.args,
        folder: &program.folder,
        clock: program.clock.as_ref(),
        network: &chosen.network,
        web: world.web.as_ref(),
        typed: &world.typed,
        hide_typing: &world.hide_typing,
        at: joined(
            &pay_host(&chosen.places.listen_host),
            pay_port(chosen.places.stratum_port),
        ),
        random_bytes: &*program.random_bytes,
        getenv: &getenv,
    };
    if chosen.places.stratum_port <= 0 {
        heading(&command);
        program.voice.print(&format!(
            "❌ {} is not mined with RandomX, so there is no pool on it.",
            chosen.network.name
        ));
        return 1;
    }
    pay_out(&command)
}

fn heading(command: &PayCommand) {
    let line = "=".repeat(68);
    command.voice.print(&line);
    command.voice.print(&format!(
        " PAYING OUT FROM THE POOL ON {}",
        command.network.name.to_uppercase()
    ));
    command.voice.print(&line);
}

/// Prints one transfer the pool's node prepared: the coins it spends, every
/// address it pays and how much, and its change. The addresses have been
/// looked at already ([`payment_looks_right`]); the name of a coin is the
/// node's word, and is shown as plain text.
fn show_payment(voice: &Voice, payment: &Payment) {
    let spent = payment
        .inputs
        .iter()
        .fold(0i64, |sum, coin| sum.saturating_add(coin.units));
    voice.print(&format!(
        " Payment {} spends {} CVN:",
        payment.serial,
        format_units(spent)
    ));
    for coin in &payment.inputs {
        voice.print(&format!(
            "   coin {} #{} of {} CVN",
            shown_plainly(&coin.txid, 100),
            coin.index,
            format_units(coin.units)
        ));
    }
    if payment.lines.is_empty() {
        voice.print(&format!(
            "   pays nobody: it makes one coin of {} CVN of them, at the pool's address",
            format_units(payment.change_units)
        ));
        return;
    }
    for line in &payment.lines {
        voice.print(&format!(
            "   pays {} {} CVN, which is the {} CVN it is owed less its part of the fee",
            shown_plainly(&line.address, 100),
            format_units(line.receives),
            format_units(line.debit)
        ));
    }
    if payment.change_units > 0 {
        voice.print(&format!(
            "   change of {} CVN, back to the pool's address",
            format_units(payment.change_units)
        ));
    }
}

/// Whether the pool's node took a signed transfer, by its answer: the
/// transfer's identifier, or why not.
fn taken(status: u16, answer: &[u8], id: &str) -> Result<String, String> {
    // Go: the status is not looked at. An answer is an acceptance only with
    // the status that says so (the third round of outside review, part R11,
    // P-06).
    if status != 200 {
        return Err(read_signed_reply(answer)
            .err()
            .unwrap_or_else(|| format!("the pool answered with status {status}")));
    }
    // The node gives the identifier of what it took. Any other than this
    // transfer's is no acceptance of it.
    match read_signed_reply(answer)? {
        taken if taken == id => Ok(taken),
        _ => Err("the pool answered for another transfer".to_string()),
    }
}

/// Whether nothing listens at "host:port": a call there is refused. A
/// call that is taken, or that is neither taken nor refused in ten seconds,
/// is something that listens.
fn nothing_listens_at(at: &str) -> bool {
    let Ok(address) = at.parse::<std::net::SocketAddr>() else {
        return true;
    };
    match std::net::TcpStream::connect_timeout(&address, Duration::from_secs(10)) {
        Ok(_) => false,
        Err(error) => error.kind() == std::io::ErrorKind::ConnectionRefused,
    }
}

/// The paying command, with what it needs handed in.
pub fn pay_out(talk: &PayCommand) -> i32 {
    let (voice, network) = (talk.voice, talk.network);
    heading(talk);

    // The folder systemd hands the paying service its files in, if it is
    // given one: the saved key, its password and the key the pool's node
    // keeps are read from there, where no flag names another file, through
    // the path that was judged. A password read from there is a run by a
    // timer, as one read from the file --password-file names is.
    let handed = handed_folder(talk);
    let folder = handed.as_ref().map_or(talk.folder, Handed::read_from);
    let named_password = password_file_requested(talk.args);
    // A password file taken from the folder systemd hands the command is held
    // as that folder allows; one named by a flag, its owner's alone.
    let password_handed = handed.as_ref().filter(|_| named_password.is_empty());
    let password_path = if named_password.is_empty() {
        handed
            .as_ref()
            .map(|handed| handed.read_from().join(HANDED_PASSWORD_FILE))
    } else {
        Some(PathBuf::from(&named_password))
    };
    let password_file = match &handed {
        Some(handed) if named_password.is_empty() => handed
            .named
            .join(HANDED_PASSWORD_FILE)
            .display()
            .to_string(),
        _ => named_password,
    };

    // The key first: nothing is prepared for a command that cannot sign.
    let by_hand = password_path.is_none();
    let typed = if let Some(password_path) = &password_path {
        match read_password_file(password_path, password_handed) {
            Ok((raw, readers_looked_at)) => {
                // Go: on Windows nothing is asked and nothing is said.
                // Windows does not write who may read a file as Linux
                // does, and this program cannot simply ask it; it says so
                // and does not pretend it looked.
                if !readers_looked_at {
                    voice.print(&format!(
                        "⚠️ This program could not check who else on this machine may read {password_file}: it can only on Linux and macOS."
                    ));
                    voice.print("   It opens the pool's key. Keep it where no other user of this machine can read it.");
                }
                Zeroizing::new(trimmed_as_go(&raw).to_vec())
            }
            Err(PasswordFileRefused::TooOpen(mode)) => {
                voice.print(&format!(
                    "❌ {password_file} can be read by other users of this machine (its permissions are {mode:04o})."
                ));
                voice.print(&format!(
                    "   It opens the pool's key. Make it readable by its owner alone and try again:  chmod 600 {password_file}"
                ));
                return 1;
            }
            Err(PasswordFileRefused::HandedOpen(mode, why)) => {
                if let Some(handed) = &handed {
                    handed_file_refused(voice, &password_file, &handed.named, mode, why);
                }
                return 1;
            }
            Err(PasswordFileRefused::NotAFile) => {
                voice.print(&format!(
                    "❌ {password_file} is not a file. Nothing was read from it."
                ));
                return 1;
            }
            Err(PasswordFileRefused::TooLong) => {
                voice.print(&format!(
                    "❌ {password_file} holds more than {PASSWORD_FILE_AT_MOST} bytes, which is more than a key, recovery words or a password come to. Nothing was read from it."
                ));
                return 1;
            }
            Err(PasswordFileRefused::Fault(error)) => {
                voice.print(&format!("❌ {password_file} could not be read: {error}"));
                return 1;
            }
        }
    } else {
        voice.write_on_screen(
            " The pool's private key, its 24 recovery words, or the saved key's password (not shown while typing): "
                .as_bytes(),
        );
        let (restore, hidden) = (talk.hide_typing)();
        let typed = talk.line_typed();
        restore();
        if hidden {
            voice.print("");
        }
        typed
    };
    let keys = KeyFile::in_folder(folder, &PasswordLock);
    let (private_key, public_key) = match keys.signing_key_from(&typed) {
        Ok((private_key, public_key)) => (Zeroizing::new(private_key), public_key),
        Err(error) => {
            voice.print(&format!("❌ {error}"));
            return 1;
        }
    };
    drop(typed);
    let own_address = match address_of_public_key(&public_key) {
        Ok(address) => address.trim().to_string(),
        Err(error) => {
            voice.print(&format!("❌ {error}"));
            return 1;
        }
    };
    // The key the pool's node keeps beside its record: every request is
    // proved with it, and every answer is believed only with its proof
    // (the third round of outside review, part R11, P-01). Whoever can read
    // it can answer as the pool's node, so it is held as the password file
    // is (part R11, P-04).
    let named = pay_key_file_requested(talk.args);
    let key_file = if named.is_empty() {
        folder.join(PAY_KEY_FILE)
    } else {
        PathBuf::from(&named)
    };
    // Taken from the folder systemd hands the command, the key file is held
    // as that folder allows; any other, its owner's alone.
    let key_handed = handed.as_ref().filter(|_| named.is_empty());
    let key_shown = match &handed {
        Some(handed) if named.is_empty() => handed.named.join(PAY_KEY_FILE).display().to_string(),
        _ if named.is_empty() => key_file.display().to_string(),
        _ => named,
    };
    let read = read_key_file(&key_file);
    if let (Ok((_, Some(mode))), Some(handed)) = (&read, key_handed)
        && let Some(why) = handed.file_open_to(*mode)
    {
        handed_file_refused(voice, &key_shown, &handed.named, *mode, why);
        return 1;
    }
    let key = match read {
        Ok((_, Some(mode))) if key_handed.is_none() && password_file_too_open(mode) => {
            voice.print(&format!(
                "❌ {key_shown} can be read or written by other users of this machine (its permissions are {mode:04o})."
            ));
            voice.print(&format!(
                "   With it they could answer as the pool's node. Make it its owner's alone and try again:  chmod 600 {key_shown}"
            ));
            return 1;
        }
        Ok((key, readers_looked_at)) => {
            if readers_looked_at.is_none() {
                voice.print(&format!(
                    "⚠️ This program could not check who else on this machine may read {key_shown}: it can only on Linux and macOS."
                ));
                voice.print("   With it, any program could answer as the pool's node. Keep it where no other user of this machine can read it.");
            }
            key
        }
        Err(KeyFileRefused::Fault(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            voice.print(&format!("❌ There is no {key_shown}."));
            voice.print("   The pool's node makes it beside its record when it starts. Name where it is with --pay-key-file PATH. Nothing was signed.");
            return 1;
        }
        Err(KeyFileRefused::Fault(error)) => {
            voice.print(&format!(
                "❌ {key_shown} could not be read: {error}. Nothing was signed."
            ));
            return 1;
        }
        Err(KeyFileRefused::Link) => {
            voice.print(&format!(
                "❌ {key_shown} is a link. The key the pool's node keeps is read from a file of its own, and nothing was read through the link."
            ));
            return 1;
        }
        Err(KeyFileRefused::NotAFile) => {
            voice.print(&format!(
                "❌ {key_shown} is not a file. Nothing was read from it."
            ));
            return 1;
        }
        Err(KeyFileRefused::NotAKey) => {
            voice.print(&format!(
                "❌ {key_shown} does not hold the key the pool's node makes, which is 64 characters of 0 to 9 and a to f. Nothing was signed."
            ));
            return 1;
        }
    };

    let not_the_pool = || {
        voice.print(&format!(
            "❌ What answers on {} is not this pool's node: its answer does not carry the proof made with {key_shown}.",
            talk.at
        ));
        voice.print(&format!(
            "   Either another program holds the pool's port, or {key_shown} is not the key the pool's node keeps beside its record."
        ));
    };

    let (status, answer) = match talk.call(&key, "/prepare", "{}") {
        Ok(answered) => answered,
        Err(CallFault::NotThePool) => {
            not_the_pool();
            voice.print("   Nothing was signed.");
            return 1;
        }
        // A fault of this machine, not a pool that has not started: a run
        // by the timer says so too (the third round of outside review,
        // part R11, P-01).
        Err(CallFault::NoRandomNumbers) => {
            voice.print("❌ This machine gave no random numbers, and every request to the pool's node needs some. Nothing was signed.");
            return 1;
        }
        Err(CallFault::Unanswered(error)) => {
            // Run by a timer, this is not a fault to be reported as one:
            // the pool has not started yet, or is being restarted. Nothing
            // was prepared, nothing is lost, and the next run tries again.
            // But only where nothing listens on the port: something that
            // takes the call and gives no answer, a program that holds the
            // port or every place on it, would keep the pool from paying
            // without a word out of the ordinary (the fourth round of
            // outside review, part R14-3).
            if !by_hand && nothing_listens_at(&talk.at) {
                voice.print(" The pool on this machine is not running yet, so there is nothing to pay from. Nothing was signed.");
                voice.print(" The next run will try again.");
                return 0;
            }
            if !by_hand {
                voice.print(&format!(
                    "❌ Something holds {}, the pool's port, and gave no answer that could be read ({}).",
                    talk.at,
                    shown_plainly(&error, 500)
                ));
                voice.print("   Either the pool's node is stuck, or another program holds its port. A pool that is not running leaves the port free. Nothing was signed.");
                return 1;
            }
            voice.print(&format!(
                "❌ The pool's node on this machine did not answer ({error})."
            ));
            voice.print("   It must be running, started with --pool, on the same network.");
            return 1;
        }
    };
    let Some(prepared) = Prepared::from_json(&answer) else {
        voice.print("❌ The pool's node could not prepare payments: its answer could not be read. Nothing was signed.");
        return 1;
    };
    if status != 200 || !prepared.error.is_empty() {
        talk.release(&key, &prepared.payments);
        let error = shown_plainly(&prepared.error, 500);
        // The same for a pool that is still catching up with the network.
        if !by_hand
            && (prepared.error.contains("catching up")
                || prepared.error.contains("could not read the chain"))
        {
            voice.print(&format!(
                " The pool is not ready to pay yet: {error}. Nothing was signed."
            ));
            voice.print(" The next run will try again.");
            return 0;
        }
        voice.print(&format!(
            "❌ The pool's node could not prepare payments: {error}"
        ));
        return 1;
    }
    // A pool on another network at this port pays in another coin.
    if prepared.network != network.name {
        talk.release(&key, &prepared.payments);
        voice.print(&format!(
            "❌ The pool on this machine is on {}, and this command was started for {}. Nothing was signed.",
            shown_plainly(&prepared.network, 100),
            network.name
        ));
        return 1;
    }
    if prepared.pool_address != own_address {
        talk.release(&key, &prepared.payments);
        voice.print(&format!("❌ This key belongs to {own_address}."));
        voice.print(&format!(
            "   The pool on this machine pays from {}. Nothing was signed.",
            shown_plainly(&prepared.pool_address, 100)
        ));
        return 1;
    }
    if prepared.payments.is_empty() {
        voice.print(&format!(
            " Nothing to pay: {}.",
            shown_plainly(&prepared.reason, 500)
        ));
        return 0;
    }
    let own_fee = Settings::default().payment_fee_units;
    let (mut total, mut addresses) = (0i64, 0usize);
    for payment in &prepared.payments {
        if let Err(error) = payment_looks_right(
            payment,
            &own_address,
            prepared.fee_units,
            own_fee,
            network.minimum_output_units(),
        ) {
            talk.release(&key, &prepared.payments);
            voice.print(&format!(
                "❌ Payment {} from the pool's node does not hang together ({error}). Nothing was signed.",
                payment.serial
            ));
            return 1;
        }
        total = total.saturating_add(payment.debits());
        addresses += payment.lines.len();
    }
    if let Err(error) = no_coin_in_two_payments(&prepared.payments) {
        talk.release(&key, &prepared.payments);
        voice.print(&format!(
            "❌ The payments from the pool's node do not hang together ({error}). Nothing was signed."
        ));
        return 1;
    }
    voice.print(&format!(
        " {} CVN is to be paid to {addresses} address(es) in {} transfer(s).",
        format_units(total),
        prepared.payments.len()
    ));
    voice.print(&format!(
        " Each transfer carries a fee of {} CVN, shared among the addresses it pays.",
        format_units(prepared.fee_units)
    ));
    if !prepared.reason.is_empty() {
        voice.print(&format!(
            " Not everything that is owed: {}.",
            shown_plainly(&prepared.reason, 500)
        ));
    }
    // Go: the total and how many, and nothing of who is paid. Whoever
    // types YES is shown every transfer first: the coins it spends, every
    // address it pays and how much (the third round of outside review,
    // part R11, P-01). A run by a timer prints the same, for the log.
    for payment in &prepared.payments {
        show_payment(voice, payment);
    }
    if by_hand {
        voice.write_on_screen(b" Type YES to sign and send them: ");
        if talk.line_typed().as_slice() != b"YES" {
            talk.release(&key, &prepared.payments);
            voice.print(" Nothing was signed. The amounts are still owed.");
            return 0;
        }
    }

    let mut failed = 0;
    for payment in &prepared.payments {
        let inputs = payment
            .inputs
            .iter()
            .map(|coin| Input {
                source_tx_id: coin.txid.clone(),
                index: coin.index,
                signature: String::new(),
                amount_units: coin.units,
            })
            .collect();
        let outputs = payment
            .outputs
            .iter()
            .map(|pays| Output {
                recipient: pays.recipient.clone(),
                amount: Amount::from_units(pays.units),
            })
            .collect();
        let signed = sign_transfer(
            network,
            &private_key,
            &public_key,
            &own_address,
            inputs,
            outputs,
            payment.fee_units,
            talk.clock.unix(),
        )
        .map_err(|error| error.to_string());
        let sent = match signed {
            Err(error) => Err(error),
            Ok(signed) => match talk.call(
                &key,
                "/signed",
                &signed_request(payment.serial, &signed.to_json()),
            ) {
                // What answers is not the pool's node after all: nothing
                // more is signed.
                Err(CallFault::NotThePool) => {
                    not_the_pool();
                    voice.print("   Nothing more was signed.");
                    return 1;
                }
                Err(CallFault::NoRandomNumbers) => {
                    Err("this machine gave no random numbers".to_string())
                }
                // No answer that could be read whole: whatever holds the
                // port is not shown to be the pool's node, and is handed
                // nothing more. The rest wait out their ten minutes. It
                // was counted one payment not sent, and the next signed
                // transfer went to the same program (the fourth round of
                // outside review, part R14-4).
                Err(CallFault::Unanswered(error)) => {
                    voice.print(&format!(
                        " ❌ Payment {} was not sent: {}",
                        payment.serial,
                        shown_plainly(&error, 500)
                    ));
                    voice.print(&format!(
                        "   What holds {} gave no answer to it that could be read, so it is not known to be this pool's node. Nothing more was signed.",
                        talk.at
                    ));
                    voice.print(
                        " The payments not sent are owed again, or will be within ten minutes.",
                    );
                    return 1;
                }
                Ok((status, answer)) => taken(status, &answer, &signed.id),
            },
        };
        match sent {
            Err(error) => {
                failed += 1;
                voice.print(&format!(
                    " ❌ Payment {} was not sent: {}",
                    payment.serial,
                    shown_plainly(&error, 500)
                ));
            }
            Ok(id) => voice.print(&format!(
                " ✅ Payment {} sent: {} CVN to {} address(es). Transfer {id}",
                payment.serial,
                format_units(payment.debits()),
                payment.lines.len()
            )),
        }
    }
    if failed > 0 {
        voice.print(&format!(
            " {failed} payment(s) were not sent. Their amounts are owed again, or will be within ten minutes."
        ));
        return 1;
    }
    voice.print(" All sent. Each is settled once its transfer is too deep in the chain to be replaced; the pool page shows it.");
    0
}
