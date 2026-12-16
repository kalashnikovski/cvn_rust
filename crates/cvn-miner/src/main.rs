//! The program: a node and miner of Covenant Standard.
//!
//! Everything it does is in the crate `cvn-node` (`start`). What is here
//! hands that the machine it runs on: the command line, the environment,
//! the folder it was started in, the screen, the clock, the RandomX engine
//! and the internet.

mod machine;

use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

use cvn_core::pow::{MiningMode, RandomX};
use cvn_net::bitcoin_peers::{BitcoinSetting, BitcoinSources, TheInternet};
use cvn_node::keeper::{Clock, MachineClock};
use cvn_node::start::join_check::JOIN_RETRY_EVERY;
use cvn_node::start::run::{Program, run};
use cvn_node::start::typing::WipedTyping;
use cvn_node::start::voice::Voice;
use cvn_node::start::wallet::{OverHttp, WalletWorld};
use cvn_randomx::miner::{Machine, Mode};
use cvn_randomx::{Maker, Miner, Settings, Verifier};

/// The engine blocks are checked with, and the engine a miner hashes
/// with: the same hashes, over the whole dataset where the machine has
/// the memory for it.
struct Engine(Arc<Verifier>, Miner);

fn maker_of(published: bool) -> Maker {
    if published {
        Maker::Published
    } else {
        Maker::AsGo
    }
}

impl RandomX for Engine {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.0.hash(key, input)
    }

    fn hash_published(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.0.hash_published(key, input)
    }

    fn mine(&self, published: bool, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.1.hash_as(maker_of(published), key, input)
    }

    fn mining_mode(&self) -> Option<MiningMode> {
        self.1.mode().map(|mode| match mode {
            Mode::FullMemory => MiningMode::FullMemory,
            Mode::FullMemoryLargePages => MiningMode::FullMemoryLargePages,
            Mode::LowMemory => MiningMode::LowMemory,
        })
    }

    fn settle_worker(&self, worker: usize) -> bool {
        self.1.settle_worker(worker)
    }

    fn makers_agree(&self, key: &[u8]) -> bool {
        cvn_randomx::makers_agree(key)
    }

    fn hash_each(&self, published: bool, key: &[u8], inputs: &[&[u8]]) -> Option<Vec<[u8; 32]>> {
        self.0.hash_each_as(maker_of(published), key, inputs)
    }

    fn hash_quick(&self, published: bool, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.0.hash_quick_as(maker_of(published), key, input)
    }
}

/// A setting of the environment by its name, empty when it is not set.
fn setting(name: &str) -> String {
    std::env::var_os(name)
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// A miner that never makes the whole dataset, for a test.
#[cfg(test)]
fn miner_with_little_memory() -> Miner {
    Miner::new(
        Settings::cvn(),
        Machine {
            setting: Box::new(|_| String::new()),
            free_memory: Box::new(|| Some(0)),
            threads: 1,
            announce: Box::new(|_| {}),
            large_memory: Box::new(|_| None),
            large_working_memory: Arc::new(|_| None),
            tie_thread: Box::new(|_| false),
            runnable_memory: Arc::new(|_| None),
        },
    )
}

/// The codes that put the cursor at the top of the screen and wipe from
/// there to its end. The window is drawn over at once, so the screen is
/// never seen empty.
const TO_THE_TOP_AND_WIPE: &str = "\x1b[H\x1b[J";

/// How the terminal is cleared before the window is drawn again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Clearing {
    /// By codes written to the screen itself.
    ByCodes,
    /// By the system's own command for it, as the Go program does.
    ByTheSystemsCommand,
}

/// How to clear a terminal that does, or does not, take codes.
///
/// The Go program always starts the system's command (`cmd /c cls`, or
/// `clear`). Starting a program takes a moment, and on a machine whose
/// every processor thread is mining it takes long enough to see: the
/// window stood empty for about half a second each time it was drawn.
/// Codes are written by this program itself and take no time.
fn clearing(takes_codes: bool) -> Clearing {
    if takes_codes {
        Clearing::ByCodes
    } else {
        Clearing::ByTheSystemsCommand
    }
}

/// Clears the terminal in the way given.
fn clear_screen(how: Clearing) {
    if how == Clearing::ByCodes {
        use std::io::Write;
        let mut screen = std::io::stdout().lock();
        let _ = screen.write_all(TO_THE_TOP_AND_WIPE.as_bytes());
        let _ = screen.flush();
        return;
    }
    let mut clear = if cfg!(windows) {
        let mut cmd = Command::new("cmd");
        cmd.args(["/c", "cls"]);
        cmd
    } else {
        Command::new("clear")
    };
    let _ = clear.stdin(Stdio::null()).stderr(Stdio::null()).status();
}

/// What the program ends with after a fault in it, as a Go program does.
const ENDED_BY_A_FAULT: i32 = 2;

/// Whether a fault in the thread of this name ends the whole program.
///
/// In the Go program a fault that nothing catches ends the program with 2,
/// whichever part it happened in: a node is never left half running, with
/// its window still drawn and one of its loops gone. In Rust such a fault
/// ends only its own thread, so the program is ended here. The one
/// exception is Go's too: its library catches a fault while a page is
/// served, closes that one connection and serves on. The other is the full
/// check of a chain file, which reports a fault in itself as its answer (Go:
/// `recover` in `replayChainFile`).
fn fault_ends_the_program(thread: Option<&str>) -> bool {
    thread != Some(cvn_node::web::CONNECTION_THREAD)
        && thread != Some(cvn_node::start::backups::CHECK_THREAD)
}

/// Has every fault said as Rust says it, and then the program ended where
/// the Go program ends. What is to be done at the end is done first, as at
/// any other end, within the moment the end waits (the third round of
/// outside review, part R13, N-07 (f)).
fn end_the_program_on_a_fault() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |fault| {
        usual(fault);
        if fault_ends_the_program(std::thread::current().name()) {
            machine::tell_of_the_end_after_a_fault();
            std::process::exit(ENDED_BY_A_FAULT);
        }
    }));
}

/// The engine blocks are checked with. It is given this machine's memory
/// to run, so that the proofs worked out ahead for a download have a
/// key's programs run as the processor's own code where that can be had.
/// A new block's proof, asked for alone, is worked out the plain way.
/// With the setting `CVN_NO_JIT` it is given none and makes no code, as
/// the miner makes none: every proof is then worked out the plain way.
fn checking_engine(setting: &dyn Fn(&str) -> String) -> Verifier {
    let plain = Verifier::new(Settings::cvn());
    if !setting("CVN_NO_JIT").is_empty() {
        return plain;
    }
    plain.with_runnable_memory(Arc::new(machine::runnable_memory))
}

fn main() {
    end_the_program_on_a_fault();
    // The program carries on unchanged if the console cannot be told.
    // A console that was told, and any terminal that is no Windows
    // console, takes codes; the window is then cleared by codes.
    let told = machine::switch_colours_on(&std::io::stdout());
    let takes_codes =
        told || (cfg!(not(windows)) && machine::a_person_is_watching(&std::io::stdout()));
    let how_to_clear = clearing(takes_codes);
    let args: Vec<String> = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let clock: Arc<dyn Clock> = Arc::new(MachineClock);
    let verifier = Arc::new(checking_engine(&setting));
    let warmer = Arc::clone(&verifier);
    // The time shown is UTC: Rust's own library does not say how far the
    // machine's time is from it (`PORTING.md`, follow-up 18).
    let voice = Arc::new(Voice::new(
        Arc::clone(&clock),
        0,
        Box::new(std::io::stdout()),
        Box::new(std::io::stderr()),
    ));
    // The speed test says how the engine mines itself, and writes no log.
    let measuring_only = args.iter().any(|arg| arg == "--randomx-bench");
    let announcer = Arc::clone(&voice);
    let miner = Miner::new(
        Settings::cvn(),
        Machine {
            setting: Box::new(setting),
            free_memory: Box::new(machine::free_memory),
            threads: machine::cores(),
            announce: Box::new(move |line| {
                if !measuring_only {
                    announcer.announce(line);
                }
            }),
            large_memory: Box::new(machine::large_memory),
            large_working_memory: Arc::new(machine::large_working_memory),
            tie_thread: Box::new(machine::tie_this_thread_to),
            runnable_memory: Arc::new(machine::runnable_memory),
        },
    );
    let program = Program {
        args,
        getenv: Arc::new(setting),
        folder: std::env::current_dir().unwrap_or_default(),
        program_folder: std::env::current_exe()
            .ok()
            .and_then(|program| program.parent().map(|folder| folder.to_path_buf())),
        voice,
        clock,
        engine: Arc::new(Engine(verifier, miner)),
        make_ready: Arc::new(move |key, published| warmer.make_ready_as(maker_of(published), key)),
        cores: machine::cores(),
        on_screen: machine::a_person_is_watching(&std::io::stdout()),
        // Not known: Rust's own library does not say how many lines the
        // terminal shows either. The window then shows twelve lines.
        terminal_rows: Arc::new(|| 0),
        clear_screen: Arc::new(move || clear_screen(how_to_clear)),
        bitcoin: Arc::new(TheInternet::default()) as Arc<dyn BitcoinSources>,
        bitcoin_setting: BitcoinSetting::default(),
        // Drawn into memory that is wiped once they are handed on: they
        // may be a key (the fourth round of outside review, part R14-5).
        random_bytes: Arc::new(|| {
            let mut bytes = zeroize::Zeroizing::new([0u8; 32]);
            getrandom::fill(&mut bytes[..]).ok()?;
            Some(*bytes)
        }),
        join_retry_every: JOIN_RETRY_EVERY,
        look_up: Arc::new(cvn_net::private::numbers_of_a_name),
        wallet_world: WalletWorld {
            web: Arc::new(OverHttp),
            typed: Mutex::new(Box::new(WipedTyping::new(std::io::stdin()))),
            hide_typing: Arc::new(machine::hide_typing),
        },
        fast_miner: cvn_node::start::fast_miner::OfTheMachine {
            before_start: Arc::new(machine::end_with_this_program),
            after_start: Arc::new(machine::bind_to_this_program),
            ..cvn_node::start::fast_miner::OfTheMachine::plain()
        },
        watch_for_the_end: Arc::new(machine::tell_of_the_end),
    };
    std::process::exit(run(Arc::new(program)));
}

/// The node the tests of `cvn-node` start, here for a pool.
#[cfg(test)]
#[path = "../../cvn-node/tests/support/mod.rs"]
mod support;

#[cfg(test)]
mod pool_tests;

#[cfg(test)]
mod tests {
    /// A terminal that takes codes is cleared by codes, with no program
    /// started for it: starting one left the window empty for a moment
    /// on a machine busy mining. The codes go to the top and wipe; they do
    /// not scroll, and they clear nothing above the screen.
    #[test]
    fn a_terminal_that_takes_codes_is_cleared_without_starting_a_program() {
        assert_eq!(super::clearing(true), super::Clearing::ByCodes);
        assert_eq!(super::clearing(false), super::Clearing::ByTheSystemsCommand);
        assert_eq!(super::TO_THE_TOP_AND_WIPE, "\x1b[H\x1b[J");
    }

    use super::*;

    #[test]
    fn a_fault_ends_the_program_unless_it_is_in_the_serving_of_one_page() {
        assert!(fault_ends_the_program(Some("janitor")));
        assert!(fault_ends_the_program(Some("main")));
        assert!(fault_ends_the_program(Some("web server")));
        assert!(fault_ends_the_program(None));
        assert!(!fault_ends_the_program(Some("web connection")));
        assert!(!fault_ends_the_program(Some("backup check")));
        assert_eq!(ENDED_BY_A_FAULT, 2);
    }

    // The engine blocks are checked with can have a key's programs as the
    // processor's own code where this machine gives memory to run, and
    // gives the hashes the plain engine gives, alone and several together.
    #[test]
    fn the_checking_engine_makes_a_keys_programs_into_code() {
        let key = b"a key the checking engine is asked under";
        let engine = checking_engine(&|_| String::new());
        let plain = Verifier::new(Settings::cvn());
        assert_eq!(engine.hash(key, b"a block"), plain.hash(key, b"a block"));
        assert!(engine.hash(key, b"a block").is_some());
        let inputs: [&[u8]; 3] = [b"a block", b"the next", b"and another"];
        assert_eq!(
            engine.hash_each_as(Maker::AsGo, key, &inputs),
            plain.hash_each_as(Maker::AsGo, key, &inputs)
        );
        let memory_is_given = machine::runnable_memory(4096).is_some();
        assert_eq!(engine.makes_code_for(key), Some(memory_is_given));
        assert_eq!(plain.makes_code_for(key), Some(false));
        if cfg!(all(
            target_arch = "x86_64",
            any(windows, target_os = "linux")
        )) {
            assert!(memory_is_given);
        }
    }

    // An owner who would have the program make no code at all sets
    // `CVN_NO_JIT`, to anything. The engine blocks are checked with then
    // makes none either, asks this machine for no memory to run, and
    // gives the same hashes.
    #[test]
    fn with_cvn_no_jit_set_the_checking_engine_makes_no_code() {
        let key = b"a key the checking engine is asked under";
        let asked_for = std::sync::Mutex::new(Vec::new());
        let engine = checking_engine(&|name| {
            asked_for.lock().unwrap().push(name.to_string());
            if name == "CVN_NO_JIT" {
                "1".to_string()
            } else {
                String::new()
            }
        });
        assert_eq!(*asked_for.lock().unwrap(), ["CVN_NO_JIT"]);
        let with_code = checking_engine(&|_| String::new());
        let inputs: [&[u8]; 3] = [b"a block", b"the next", b"and another"];
        for maker in [Maker::AsGo, Maker::Published] {
            let plainly = engine.hash_each_as(maker, key, &inputs);
            assert!(plainly.is_some());
            assert_eq!(plainly, with_code.hash_each_as(maker, key, &inputs));
        }
        assert_eq!(
            engine.hash(key, b"a block"),
            with_code.hash(key, b"a block")
        );
        // Asked once the key's memory is made: before that nothing is known.
        assert_eq!(engine.makes_code_for(key), Some(false));
    }

    // A network may name a height from which a RandomX key's programs are
    // made as published RandomX makes them (`published_randomx_from`). The
    // engine handed to the node must hand that on to the real engine: for
    // the key number 25 in `PARITY.md` names, the two ways give two hashes.
    #[test]
    fn the_engine_hands_on_both_ways_of_making_a_keys_programs() {
        let engine = Engine(
            Arc::new(Verifier::new(Settings::cvn())),
            miner_with_little_memory(),
        );
        let key = b"CVN search for a key, number 2380390";
        let as_go = engine.hash(key, b"a block").expect("a hash");
        let published = engine.hash_published(key, b"a block").expect("a hash");
        assert_ne!(as_go, published);
        assert_eq!(engine.hash(key, b"a block"), Some(as_go));
        // Several at once go the same two ways, each to its own.
        let two: [&[u8]; 2] = [b"a block", b"another block"];
        let another = engine.hash(key, b"another block").expect("a hash");
        assert_eq!(
            engine.hash_each(false, key, &two),
            Some(vec![as_go, another])
        );
        let another = engine
            .hash_published(key, b"another block")
            .expect("a hash");
        assert_eq!(
            engine.hash_each(true, key, &two),
            Some(vec![published, another])
        );
        // This checking engine was given no memory to run code in, so it
        // has no quick way; one that was hands it on, each way to its own.
        assert_eq!(engine.hash_quick(false, key, b"a block"), None);
        let quick = Engine(
            Arc::new(checking_engine(&|_| String::new())),
            miner_with_little_memory(),
        );
        let given = machine::runnable_memory(4096).is_some();
        for (way, hash) in [(false, as_go), (true, published)] {
            assert_eq!(
                quick.hash_quick(way, key, b"a block"),
                given.then_some(hash)
            );
        }
        // A miner's hash goes the same two ways, and is the checking
        // engine's hash.
        assert_eq!(engine.mining_mode(), None);
        assert_eq!(engine.mine(false, key, b"a block"), Some(as_go));
        assert_eq!(engine.mine(true, key, b"a block"), Some(published));
        assert_eq!(engine.mining_mode(), Some(MiningMode::LowMemory));
    }
}
