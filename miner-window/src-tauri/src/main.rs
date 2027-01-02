//! The Covenant Standard (CVN) miner in a window.
//!
//! A program of its own, for someone who has never opened a terminal: it
//! takes an address, starts `cvn_miner` to mine to it alone, shows how the
//! mining goes, and stops the miner. It holds no rule of the chain and no
//! key. Everything that decides what a block is stays in `cvn_miner`, the
//! tested program, which this one starts as a terminal would
//! (`runner.rs`) and reads as any program on this machine may
//! (`figures.rs`).
//!
//! These are the five steps of the mining app (planned 29 December
//! 2026), on Windows: mining alone, mining at a pool with the choice
//! between the built-in miner and the fast one, following a trusted public
//! node for the network's figures, mining alone through a trusted public
//! node to one's own address, and running a pool with a fee setting, a
//! port reachability check, and a server install command generator.

// A program with a window opens no terminal beside it.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod figures;
mod runner;
#[cfg(test)]
mod wiring;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use cvn_node::start::chosen::{fast_miner_unpacked, requested_network_name};
use cvn_node::start::places::select_network;
use serde_json::{Value, json};
use tauri::{Manager, State};

use figures::{Ask, OverHttp, Ports, figures, follow_url, followed};
use runner::{Asked, Runner, command_line, find_miner, looks_like_a_machine, program_name};

/// The window's own settings, in the folder it was started in: the
/// address last mined to and the threads last asked for.
pub const SETTINGS_FILE: &str = "miner_window.json";
/// The miner's settings file, read for the address a person already
/// mines to from this folder, and never written.
const MINERS_SETTINGS_FILE: &str = "miner_config.json";

/// What the screen is told of an asking that came while the last was
/// still going. The screen keeps the figures it has.
pub const STILL_ASKING: &str =
    "the miner is still being asked, and this asking was not begun beside that one";

/// What is said to someone who starts a miner while one runs here that
/// this window did not start.
pub const ONE_RUNS_HERE: &str = "A miner is already running on this machine, started outside this window. Its figures are shown here. Stop it where it was started before starting one here.";

/// How long passes between two askings of a node that is followed: its
/// figures change with a block, every 45 seconds or so, and it is someone
/// else's machine.
pub const FOLLOW_EVERY: Duration = Duration::from_secs(15);

/// What is known of the node that is followed.
#[derive(Default)]
pub struct Following {
    /// When it was last asked, which node, and of which address.
    asked: Option<(Instant, String, String)>,
    /// Counted up each time what is asked changes or is cleared, so an
    /// older asking that finishes late never overwrites a newer one.
    turn: u64,
    /// What a node last said, and which node that was.
    told: Option<(String, Value)>,
}

/// Puts what is to be kept into the window's settings file beside what
/// is there, and writes the file only where that changes it.
fn keep(folder: &Path, changes: Value) {
    let path = folder.join(SETTINGS_FILE);
    let before: Option<Value> = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let mut kept = match &before {
        Some(Value::Object(_)) => before.clone().expect("matched"),
        _ => json!({}),
    };
    if let (Some(kept), Some(changes)) = (kept.as_object_mut(), changes.as_object()) {
        for (name, value) in changes {
            kept.insert(name.clone(), value.clone());
        }
    }
    if before.as_ref() != Some(&kept) {
        let _ = std::fs::write(path, format!("{kept:#}\n"));
    }
}

/// The node last followed from this folder, if one was.
fn saved_follow(folder: &Path) -> String {
    std::fs::read(folder.join(SETTINGS_FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|own| own["follow"].as_str().map(str::to_string))
        .unwrap_or_default()
}

/// What the window works with.
pub struct Machine {
    pub runner: Runner,
    /// The way to the pages of the node on this machine.
    pub ask: Arc<dyn Ask>,
    pub ports: Ports,
    /// The network's name, for the screen.
    pub network: String,
    /// The Stratum work port for this network (e.g. 18083 on cvn_testnet).
    pub work_port: u16,
    /// Why the window cannot mine as it was started, if it cannot.
    pub problem: Option<String>,
    /// What this program was started with, passed on to the miner.
    pub passed_on: Vec<String>,
    /// The folder this program's own file is in.
    pub beside: PathBuf,
    /// The folder this program was started in.
    pub started_in: PathBuf,
    /// How many threads this machine has.
    pub cores: usize,
    /// Whether the node is being asked for its figures now.
    pub asking: AtomicBool,
    /// The pool this window's miner was last started at, or nothing if it
    /// was not started at a pool.
    pub at_pool: Mutex<String>,
    /// The trusted node this window's miner was last started through, or
    /// nothing if it was not started through one.
    pub at_node: Mutex<String>,
    /// When this window started a pool on this machine, its fee percent.
    pub running_pool: Mutex<Option<u8>>,
    /// The node elsewhere that is followed, and its last word.
    pub following: Mutex<Following>,
    /// Holds writes to the window's settings file in order, so a start
    /// and a followed node's answer do not overwrite each other.
    pub kept: Mutex<()>,
}

/// What was last asked for here: the window's own settings first, and
/// with none of them the address the miner's settings hold.
pub fn saved(folder: &Path) -> Asked {
    let read = |name: &str| -> Option<Value> {
        serde_json::from_slice(&std::fs::read(folder.join(name)).ok()?).ok()
    };
    if let Some(own) = read(SETTINGS_FILE) {
        let text = |name: &str| own[name].as_str().unwrap_or("").to_string();
        let threads = own["threads"]
            .as_u64()
            .and_then(|threads| u32::try_from(threads).ok());
        let fee = own["pool_fee_percent"]
            .as_u64()
            .and_then(|v| u8::try_from(v).ok())
            .filter(|v| *v <= 100)
            .unwrap_or(0);
        return Asked {
            address: text("address"),
            threads: threads.unwrap_or(0),
            pool: text("pool"),
            trusted_node: text("trusted_node"),
            run_pool: own["run_pool"].as_bool().unwrap_or(false),
            pool_fee_percent: fee,
            miner: text("miner"),
            fast_miner_path: text("fast_miner_path"),
        };
    }
    let miners = read(MINERS_SETTINGS_FILE);
    let address = miners
        .as_ref()
        .and_then(|miners| miners["miner_address"].as_str())
        .unwrap_or("");
    Asked {
        address: address.to_string(),
        ..Asked::default()
    }
}

impl Machine {
    /// What the screen shows before anything is started.
    pub fn settings(&self) -> Value {
        let saved = saved(&self.started_in);
        let miner = find_miner(&self.beside, &self.started_in);
        // The fast miner is looked for where the miner itself looks: in
        // `xmrig-cvn` in the folder the miner's own file is in.
        let fast_miner_found = fast_miner_unpacked(miner.as_deref().and_then(Path::parent));
        json!({
            "address": saved.address,
            "threads": saved.threads,
            "pool": saved.pool,
            "trusted_node": saved.trusted_node,
            "run_pool": saved.run_pool,
            "pool_fee_percent": saved.pool_fee_percent,
            "miner": saved.miner,
            "fast_miner_path": saved.fast_miner_path,
            "fast_miner_found": fast_miner_found,
            "follow": saved_follow(&self.started_in),
            "cores": self.cores,
            "network": self.network,
            "work_port": self.work_port,
            "problem": self.problem,
            "miner_found": miner.is_some(),
            "miner_name": program_name(),
        })
    }

    /// Starts the miner to mine to an address: alone, or at the pool
    /// asked for.
    pub fn start(&self, asked: &Asked) -> Result<(), String> {
        if let Some(problem) = &self.problem {
            return Err(problem.clone());
        }
        let args = command_line(&self.passed_on, asked)?;
        let place = asked.fast_miner_path.trim();
        if !asked.run_pool
            && !place.is_empty()
            && asked.miner.trim() != "builtin"
            && !Path::new(place).is_file()
        {
            return Err(format!(
                "There is no file at {place}. Give the whole path of the fast miner's own file, or leave the field empty to have it looked for in the folder xmrig-cvn."
            ));
        }
        let program = find_miner(&self.beside, &self.started_in).ok_or_else(|| {
            format!(
                "{} was not found beside this program. Keep the two in one folder, as the release package holds them.",
                program_name()
            )
        })?;
        // A node that answers here and is not this window's is someone's
        // running miner: a second one in the same folder would be refused
        // the chain file, and one elsewhere the ports. One started to mine
        // at a pool beside it would take the machine's work from it.
        if !self.runner.running() && self.ask.page(&self.ports.status_url()).is_some() {
            return Err(ONE_RUNS_HERE.to_string());
        }
        // The miner runs where its chain is kept: beside itself in a
        // package, and in the folder of the source where it was built.
        let folder = if program.parent() == Some(self.beside.as_path()) {
            &self.beside
        } else {
            &self.started_in
        };
        self.runner
            .say(&format!("Starting {} {}", program_name(), args.join(" ")));
        self.runner.start(&program, folder, &args)?;
        *self.at_pool.lock().unwrap_or_else(PoisonError::into_inner) =
            asked.pool.trim().to_string();
        *self.at_node.lock().unwrap_or_else(PoisonError::into_inner) =
            asked.trusted_node.trim().to_string();
        *self
            .running_pool
            .lock()
            .unwrap_or_else(PoisonError::into_inner) =
            asked.run_pool.then_some(asked.pool_fee_percent);
        // What was typed is kept only once it has started a miner.
        {
            let _kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
            keep(
                &self.started_in,
                json!({
                    "address": asked.address.trim(),
                    "threads": asked.threads,
                    "pool": asked.pool.trim(),
                    "trusted_node": asked.trusted_node.trim(),
                    "run_pool": asked.run_pool,
                    "pool_fee_percent": asked.pool_fee_percent,
                    "miner": asked.miner.trim(),
                    "fast_miner_path": asked.fast_miner_path.trim(),
                }),
            );
        }
        Ok(())
    }

    /// Clears a saved node to follow from the window's settings file,
    /// without making a settings file where none exists.
    fn clear_saved_follow(&self) {
        let _kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let still_cleared = self
            .following
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .asked
            .is_none();
        if still_cleared && !saved_follow(&self.started_in).is_empty() {
            keep(&self.started_in, json!({ "follow": "" }));
        }
    }

    /// Whether the node to follow is to be asked now: it is one, and it
    /// was not asked, of this address, within the time between askings.
    /// Saying yes notes the asking and gives its turn, so that it is
    /// begun once and an older asking cannot overwrite it. Clearing the
    /// field forgets any older asking and clears the saved node too.
    pub fn follow_due(&self, follow: &str, address: &str, at: Instant) -> Option<u64> {
        let (follow, address) = (follow.trim(), address.trim());
        if follow.is_empty() {
            {
                let mut following = self
                    .following
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                if following.asked.is_some() || following.told.is_some() {
                    following.asked = None;
                    following.told = None;
                    following.turn += 1;
                }
            }
            self.clear_saved_follow();
            return None;
        }
        if follow_url(follow).is_err() {
            let mut following = self
                .following
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if following.asked.is_some() || following.told.is_some() {
                following.asked = None;
                following.told = None;
                following.turn += 1;
            }
            return None;
        }
        let mut following = self
            .following
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let due = match &following.asked {
            Some((when, of, about)) => {
                of != follow
                    || about != address
                    || at.saturating_duration_since(*when) >= FOLLOW_EVERY
            }
            None => true,
        };
        if due {
            following.turn += 1;
            following.asked = Some((at, follow.to_string(), address.to_string()));
            Some(following.turn)
        } else {
            None
        }
    }

    /// Asks the node to follow and keeps its word for the screen, if no
    /// newer asking or clearing has taken its place meanwhile. A node
    /// that answered for this network is kept for the next time.
    pub fn ask_followed(&self, follow: &str, address: &str, turn: u64) {
        let follow = follow.trim();
        let Ok(base) = follow_url(follow) else {
            return;
        };
        let told = followed(&*self.ask, &base, &self.network, address);
        let good = told["answered"] == true && told["problem"].is_null();
        {
            let mut following = self
                .following
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if following.turn != turn {
                return;
            }
            following.told = Some((follow.to_string(), told));
        }
        if good {
            let _kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
            let still_current = self
                .following
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .turn
                == turn;
            if still_current {
                keep(&self.started_in, json!({ "follow": follow }));
            }
        }
    }

    /// What the screen is told of the node to follow: nothing where none
    /// is named, why where what is named is no node's address, that node's
    /// last word, or that it is being asked.
    fn followed_now(&self, follow: &str) -> Value {
        let follow = follow.trim();
        if follow.is_empty() {
            return Value::Null;
        }
        if let Err(why) = follow_url(follow) {
            return json!({ "of": follow, "problem": why });
        }
        let following = self
            .following
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match &following.told {
            Some((of, told)) if of == follow => {
                let mut told = told.clone();
                told["of"] = json!(follow);
                told
            }
            _ => json!({ "of": follow, "asking": true }),
        }
    }

    /// How things stand now: whether this window's miner runs, the node's
    /// figures, what the node that is followed last said, and the miner's
    /// lines numbered `after` and later.
    pub fn now(&self, address: &str, follow: &str, after: u64) -> Value {
        let mut now = figures(&*self.ask, &self.ports, address);
        let (next, lines) = self.runner.lines_after(after);
        let running = self.runner.running();
        // At a pool or through a trusted node the miner runs no node: the
        // screen is told which, and has the miner's own lines for the rest.
        let pool = if running {
            self.at_pool
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        } else {
            String::new()
        };
        let trusted_node = if running {
            self.at_node
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        } else {
            String::new()
        };
        let running_pool = if running {
            *self
                .running_pool
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        } else {
            None
        };
        now["running"] = json!(running);
        now["pool"] = json!(pool);
        now["trusted_node"] = json!(trusted_node);
        now["running_pool"] = json!(running_pool.is_some());
        now["pool_fee_percent"] = json!(running_pool.unwrap_or(0));
        if now["node"] != true
            && running
            && let Some(hashes) = self.runner.reported_speed()
        {
            now["tells_speed"] = json!(true);
            now["speed"] = json!(hashes);
        }
        now["followed"] = self.followed_now(follow);
        now["next"] = json!(next);
        now["lines"] = json!(lines);
        now
    }
}

/// Has the machine answer away from the thread the window is drawn on.
async fn answered<T: Send + 'static>(
    machine: &Arc<Machine>,
    question: impl FnOnce(&Machine) -> T + Send + 'static,
) -> Result<T, String> {
    let machine = Arc::clone(machine);
    tauri::async_runtime::spawn_blocking(move || question(&machine))
        .await
        .map_err(|fault| fault.to_string())
}

#[tauri::command]
async fn window_settings(machine: State<'_, Arc<Machine>>) -> Result<String, String> {
    answered(&machine, |machine| machine.settings().to_string()).await
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn start_miner(
    machine: State<'_, Arc<Machine>>,
    address: String,
    threads: u32,
    pool: String,
    trusted_node: String,
    run_pool: bool,
    pool_fee_percent: u8,
    miner: String,
    fast_miner_path: String,
) -> Result<(), String> {
    let asked = Asked {
        address,
        threads,
        pool,
        trusted_node,
        run_pool,
        pool_fee_percent,
        miner,
        fast_miner_path,
    };
    answered(&machine, move |machine| machine.start(&asked)).await?
}

/// Checks whether a TCP connection can reach `host` on this network's
/// pool work port (e.g. 18083 on cvn_testnet) within five seconds.
pub fn test_pool_port(host: &str, port: u16) -> Result<String, String> {
    use std::net::{TcpStream, ToSocketAddrs};
    let host = host.trim();
    if host.is_empty() || !looks_like_a_machine(host) {
        return Err(
            "Give the public IP address or domain name of this machine (without a port)."
                .to_string(),
        );
    }
    if host.contains(':') && !host.starts_with('[') {
        return Err(
            "Give the host name or IP address alone; the network's work port is added automatically."
                .to_string(),
        );
    }
    let target = format!("{host}:{port}");
    let addrs: Vec<_> = target
        .to_socket_addrs()
        .map_err(|why| format!("Could not resolve {host}: {why}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("Could not resolve {host}."));
    }
    let timeout = Duration::from_secs(5);
    for addr in addrs {
        if TcpStream::connect_timeout(&addr, timeout).is_ok() {
            return Ok(format!(
                "Port {port} is reachable at {host} ({addr}). Outside miners can connect."
            ));
        }
    }
    Err(format!(
        "Could not reach {target} within 5 seconds. Make sure the pool is running and port {port} (TCP) is forwarded on your router and allowed in your firewall."
    ))
}

#[tauri::command]
async fn check_pool_port(machine: State<'_, Arc<Machine>>, host: String) -> Result<String, String> {
    let port = machine.work_port;
    tauri::async_runtime::spawn_blocking(move || test_pool_port(&host, port))
        .await
        .map_err(|fault| fault.to_string())?
}

#[tauri::command]
async fn stop_miner(machine: State<'_, Arc<Machine>>) -> Result<bool, String> {
    answered(&machine, |machine| machine.runner.stop()).await
}

/// The screen asks this every second or so without waiting for the last
/// answer: an asking that comes while one is going is not begun.
#[tauri::command]
async fn miner_now(
    machine: State<'_, Arc<Machine>>,
    address: String,
    follow: String,
    after: u64,
) -> Result<String, String> {
    // A node elsewhere is asked beside this, never in its way: the
    // screen has its last word meanwhile.
    if let Some(turn) = machine.follow_due(&follow, &address, Instant::now()) {
        let (machine, follow, address) = (Arc::clone(&machine), follow.clone(), address.clone());
        tauri::async_runtime::spawn_blocking(move || machine.ask_followed(&follow, &address, turn));
    }
    answered(&machine, move |machine| {
        if machine.asking.swap(true, Ordering::SeqCst) {
            return Err(STILL_ASKING.to_string());
        }
        let now = machine.now(&address, &follow, after).to_string();
        machine.asking.store(false, Ordering::SeqCst);
        Ok(now)
    })
    .await?
}

/// Puts the machine and the four calls into a window's program. The
/// program and its tests both build it here. A window that is closed
/// stops its miner before it goes.
fn wired<R: tauri::Runtime>(
    builder: tauri::Builder<R>,
    machine: Arc<Machine>,
) -> tauri::Builder<R> {
    builder
        .manage(machine)
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { .. } = event {
                window.state::<Arc<Machine>>().runner.stop();
            }
        })
        .invoke_handler(tauri::generate_handler![
            window_settings,
            start_miner,
            stop_miner,
            miner_now,
            check_pool_port,
        ])
}

fn main() {
    let passed_on: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let getenv = |name: &str| {
        std::env::var_os(name)
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    // Which network, and so which ports the node on this machine answers
    // on, is the node's own code. A network that is not one is told on
    // the screen, where a person can read it, and nothing is started.
    let asked_for = requested_network_name(&passed_on, &getenv);
    let (chosen, problem) = match select_network(&asked_for, &getenv) {
        Ok(chosen) => (chosen, None),
        Err(why) => (
            select_network("", &|_| String::new()).expect("the network the program runs on"),
            Some(format!(
                "This window was started for a network it does not know: {why}"
            )),
        ),
    };
    let beside = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_default();
    let machine = Arc::new(Machine {
        runner: Runner::default(),
        ask: Arc::new(OverHttp),
        ports: Ports {
            status: chosen.places.status_port,
            pages: chosen.net.sync_port,
        },
        network: chosen.network.name.clone(),
        work_port: u16::try_from(chosen.places.stratum_port).unwrap_or(18083),
        problem,
        passed_on,
        beside,
        started_in: std::env::current_dir().unwrap_or_default(),
        cores: std::thread::available_parallelism().map_or(1, usize::from),
        asking: AtomicBool::new(false),
        at_pool: Mutex::default(),
        at_node: Mutex::default(),
        running_pool: Mutex::default(),
        following: Mutex::default(),
        kept: Mutex::default(),
    });
    if let Err(why) = wired(tauri::Builder::default(), machine).run(tauri::generate_context!()) {
        eprintln!("The miner's window could not be opened: {why}");
        std::process::exit(1);
    }
}
