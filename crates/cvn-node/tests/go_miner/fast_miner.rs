//! Go: fast_miner_test.go (TestFastMinerCommandLine, in part).

use cvn_node::built_in_miner::mining_threads;

/// In part. The test checks the command line of the separate fast miner
/// (`fastMinerArguments`) and its speed (`fastMinerHashrate`), which are not
/// in the Rust program. What it checks of `miningThreads` is here: a thread
/// limit of 1 is kept where the machine has more than one, and a limit that
/// is nought, below nought, not a number or more than there are gives every
/// thread.
///
/// Go: TestFastMinerCommandLine
#[test]
fn fast_miner_command_line() {
    let all = std::thread::available_parallelism().map_or(1, usize::from);
    let args = |text: &str| -> Vec<String> {
        ["cvn_node", "--threads", text]
            .iter()
            .map(ToString::to_string)
            .collect()
    };
    if all > 1 {
        let got = mining_threads(&args("1"), all);
        assert_eq!(got, 1, "--threads 1 gave {got}");
    }
    for text in ["0", "-3", "many", "999999"] {
        let got = mining_threads(&args(text), all);
        assert_eq!(
            got, all,
            "--threads {text} gave {got}, want every thread ({all})"
        );
    }
}
