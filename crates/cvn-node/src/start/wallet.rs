//! The text wallet, started with `--wallet`.
//!
//! The wallet itself is in the `cvn-wallet` crate. This is where it is
//! given what it needs of the program: the nodes it asks, the files in the
//! folder the program was started in, the screen and what is typed.

use std::io::{BufRead, Write};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use cvn_core::recovery::PasswordLock;
use cvn_net::known::sync_url;
use cvn_wallet::actions::Wallet;
use cvn_wallet::keys::KeyFile;
use cvn_wallet::nodes::{Answer, Nodes, Web};
use cvn_wallet::record::RenewalRecord;
use cvn_wallet::text::TextWallet;

use super::chosen;
use super::places::Chosen;
use super::run::Program;
use super::voice::Voice;

/// Stops the terminal showing what is typed. It gives what puts the
/// terminal back as it was, and whether it could hide anything.
pub type HideTyping = Arc<dyn Fn() -> (Box<dyn FnOnce()>, bool) + Send + Sync>;

/// What the text wallet needs of the machine.
pub struct WalletWorld {
    /// The way to a node.
    pub web: Arc<dyn Web + Send + Sync>,
    /// What is typed (the standard input).
    pub typed: Mutex<Box<dyn BufRead + Send>>,
    pub hide_typing: HideTyping,
}

/// Nodes asked over HTTP, as `cvn_net::wallet_web` asks them.
pub struct OverHttp;

fn answer((status, body, whole): cvn_net::wallet_web::Answer) -> Answer {
    Answer {
        status,
        body,
        whole,
    }
}

impl Web for OverHttp {
    fn get(&self, url: &str, within: Duration, at_most: u64) -> Option<Answer> {
        cvn_net::wallet_web::get(url, within, at_most).map(answer)
    }

    fn get_where_asked(&self, url: &str, within: Duration, at_most: u64) -> Option<Answer> {
        cvn_net::wallet_web::get_where_asked(url, within, at_most).map(answer)
    }

    fn post_json(
        &self,
        url: &str,
        body: &[u8],
        within: Duration,
        at_most: u64,
    ) -> Result<Answer, String> {
        cvn_net::wallet_web::post_json(url, body, within, at_most).map(answer)
    }

    fn post_json_with_headers(
        &self,
        url: &str,
        body: &[u8],
        headers: &[(&str, &str)],
        within: Duration,
        at_most: u64,
    ) -> Result<(Answer, Vec<(String, String)>), String> {
        cvn_net::wallet_web::post_json_with_headers(url, body, headers, within, at_most)
            .map(|(answered, came_with)| (answer(answered), came_with))
    }
}

impl WalletWorld {
    /// The world of a wallet nobody is at: no node answers, nothing is
    /// typed and nothing is hidden. For the tests of everything else.
    pub fn nobody_there() -> Self {
        struct NoNodes;
        impl Web for NoNodes {
            fn get(&self, _: &str, _: Duration, _: u64) -> Option<Answer> {
                None
            }
            fn post_json(&self, _: &str, _: &[u8], _: Duration, _: u64) -> Result<Answer, String> {
                Err("there is no node".to_string())
            }
        }
        WalletWorld {
            web: Arc::new(NoNodes),
            typed: Mutex::new(Box::new(std::io::empty())),
            hide_typing: Arc::new(|| (Box::new(|| {}), false)),
        }
    }
}

/// What the program prints, as something to write to.
struct OnScreen<'a>(&'a Voice);

impl Write for OnScreen<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.write_on_screen(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The nodes a wallet asks, in order: the node on this machine first, at
/// its usual port and at the one it falls back to, then the seeds (Go:
/// `walletNodeGateways`).
pub fn wallet_gateways(chosen: &Chosen) -> Vec<String> {
    let mut gateways = vec![
        format!("http://localhost:{}", chosen.net.sync_port),
        format!("http://localhost:{}", chosen.places.sync_fallback_port),
    ];
    gateways.extend(
        chosen
            .net
            .seed_hosts
            .iter()
            .map(|host| sync_url(host, chosen.net.sync_port)),
    );
    gateways
}

/// The page a node on this machine tells its own state on (Go:
/// `localStatusURL`).
pub fn local_status_url(chosen: &Chosen) -> String {
    format!("http://localhost:{}/status", chosen.places.status_port)
}

/// Opens the text wallet in this terminal and gives the program's answer
/// when the person leaves it (Go: `RunTextWallet`). It never starts a node,
/// so it can run beside the miner.
pub fn run_text_wallet(program: &Program, chosen: &Chosen) -> i32 {
    let world = &program.wallet_world;
    let now = || program.clock.unix();
    let random_bytes = || (program.random_bytes)();
    let hide_typing = || (world.hide_typing)();
    let save_miner_address = |address: &str| {
        chosen::save_miner_address(&program.folder, address).map_err(|why| why.to_string())
    };
    let wallet = TextWallet {
        wallet: Wallet {
            network: &chosen.network,
            nodes: Nodes {
                web: world.web.as_ref(),
                gateways: wallet_gateways(chosen),
            },
            record: RenewalRecord::in_folder(&program.folder),
            now: &now,
        },
        keys: KeyFile::in_folder(&program.folder, &PasswordLock),
        args: &program.args,
        status_url: local_status_url(chosen),
        settings_file: program.folder.join(chosen::SETTINGS_FILE),
        save_miner_address: &save_miner_address,
        random_bytes: &random_bytes,
        east_of_utc: program.voice.east_of_utc(),
        hide_typing: &hide_typing,
    };
    let mut typed = world.typed.lock().unwrap_or_else(PoisonError::into_inner);
    wallet.run(typed.as_mut(), &mut OnScreen(&program.voice));
    0
}
