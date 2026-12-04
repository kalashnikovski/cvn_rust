//! The program: a node and miner of Covenant Standard.
//!
//! Everything it does is in the crate `cvn-node` (`start`). What is here
//! hands that the machine it runs on: the command line, the environment,
//! the folder it was started in, the screen, the clock, the RandomX engine
//! and the internet.

mod machine;

use std::process::{Command, Stdio};
use std::sync::Arc;

use cvn_core::pow::RandomX;
use cvn_net::bitcoin_peers::{BitcoinSetting, BitcoinSources, TheInternet};
use cvn_node::keeper::{Clock, MachineClock};
use cvn_node::start::join_check::JOIN_RETRY_EVERY;
use cvn_node::start::run::{Program, run};
use cvn_node::start::voice::Voice;
use cvn_randomx::{Settings, Verifier};

/// The engine blocks are checked with, and mined with until the fast form
/// is ported.
struct Engine(Arc<Verifier>);

impl RandomX for Engine {
    fn hash(&self, key: &[u8], input: &[u8]) -> Option<[u8; 32]> {
        self.0.hash(key, input)
    }
}

/// Clears the terminal, as the Go program does: by the system's own
/// command for it, which is given this program's screen to write to and
/// nothing else.
fn clear_screen() {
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
/// served, closes that one connection and serves on.
fn fault_ends_the_program(thread: Option<&str>) -> bool {
    thread != Some(cvn_node::web::CONNECTION_THREAD)
}

/// Has every fault said as Rust says it, and then the program ended where
/// the Go program ends.
fn end_the_program_on_a_fault() {
    let usual = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |fault| {
        usual(fault);
        if fault_ends_the_program(std::thread::current().name()) {
            std::process::exit(ENDED_BY_A_FAULT);
        }
    }));
}

fn main() {
    end_the_program_on_a_fault();
    let args: Vec<String> = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let clock: Arc<dyn Clock> = Arc::new(MachineClock);
    let verifier = Arc::new(Verifier::new(Settings::cvn()));
    let warmer = Arc::clone(&verifier);
    let program = Program {
        args,
        getenv: Arc::new(|name| {
            std::env::var_os(name)
                .map(|value| value.to_string_lossy().into_owned())
                .unwrap_or_default()
        }),
        folder: std::env::current_dir().unwrap_or_default(),
        program_folder: std::env::current_exe()
            .ok()
            .and_then(|program| program.parent().map(|folder| folder.to_path_buf())),
        // The time shown is UTC: Rust's own library does not say how far
        // the machine's time is from it (`PORTING.md`, follow-up 18).
        voice: Arc::new(Voice::new(
            Arc::clone(&clock),
            0,
            Box::new(std::io::stdout()),
            Box::new(std::io::stderr()),
        )),
        clock,
        engine: Arc::new(Engine(verifier)),
        make_ready: Arc::new(move |key| warmer.make_ready(key)),
        cores: machine::cores(),
        on_screen: machine::is_character_device(&std::io::stdout()),
        // Not known: Rust's own library does not say how many lines the
        // terminal shows either. The window then shows twelve lines.
        terminal_rows: Arc::new(|| 0),
        clear_screen: Arc::new(clear_screen),
        bitcoin: Arc::new(TheInternet::default()) as Arc<dyn BitcoinSources>,
        bitcoin_setting: BitcoinSetting::default(),
        random_bytes: Arc::new(|| {
            let mut bytes = [0u8; 32];
            getrandom::fill(&mut bytes).ok()?;
            Some(bytes)
        }),
        join_retry_every: JOIN_RETRY_EVERY,
    };
    std::process::exit(run(Arc::new(program)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fault_ends_the_program_unless_it_is_in_the_serving_of_one_page() {
        assert!(fault_ends_the_program(Some("janitor")));
        assert!(fault_ends_the_program(Some("main")));
        assert!(fault_ends_the_program(Some("web server")));
        assert!(fault_ends_the_program(None));
        assert!(!fault_ends_the_program(Some("web connection")));
        assert_eq!(ENDED_BY_A_FAULT, 2);
    }
}
