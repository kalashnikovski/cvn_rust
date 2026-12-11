//! The RandomX speed test, started with `--randomx-bench`
//! (`randomx_bench.go`). It measures how many RandomX hashes a second this
//! machine works out with the engine built into the program, without
//! starting a node or touching any chain. Options:
//!
//!   --threads N    threads to use (default: every processor thread)
//!   --seconds N    how long to measure (default 30)
//!
//! What is measured is the engine a miner hashes with (`RandomX::mine`):
//! over the full dataset, unless `CVN_RANDOMX_LIGHT` is set or the machine
//! has not the memory, as in the Go program. See `PORTING.md` for the
//! lines that differ.

use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{Duration, Instant};

use cvn_core::pow::{MiningMode, RandomX};

use super::voice::Voice;
use crate::built_in_miner::atoi_as_go;

/// The key the speed test hashes under, the Go program's.
pub const SPEED_TEST_KEY: &[u8] = b"CVN speed test key";

/// How long the test measures when it is not told.
pub const SPEED_TEST_SECONDS: i64 = 30;

/// A number given after an option, as the Go speed test reads one
/// (`benchArgument`): the first time the option is followed by a whole
/// number above nought. The form with an equals sign is not read.
pub fn bench_argument(args: &[String], name: &str, fallback: i64) -> i64 {
    for (place, arg) in args.iter().enumerate() {
        if arg == name
            && let Some(next) = args.get(place + 1)
            && let Some(value) = atoi_as_go(next)
            && value > 0
        {
            return value;
        }
    }
    fallback
}

/// A length of time to the tenth of a second, written as Go writes one:
/// `0s`, `400ms`, `1s`, `2.5s`, `1m0.3s`, `1h2m3s`.
pub fn go_duration_in_tenths(length: Duration) -> String {
    let tenths = (length.as_millis() + 50) / 100;
    if tenths == 0 {
        return "0s".to_string();
    }
    if tenths < 10 {
        return format!("{}ms", tenths * 100);
    }
    let (whole, tenth) = (tenths / 10, tenths % 10);
    let (hours, minutes, seconds) = (whole / 3600, whole / 60 % 60, whole % 60);
    let seconds = if tenth == 0 {
        format!("{seconds}s")
    } else {
        format!("{seconds}.{tenth}s")
    };
    if hours > 0 {
        format!("{hours}h{minutes}m{seconds}")
    } else if minutes > 0 {
        format!("{minutes}m{seconds}")
    } else {
        seconds
    }
}

/// How long the speed test measures for. The Go program multiplies the
/// seconds by a thousand million in a 64-bit number, which goes round on
/// itself for a very large count: the same is done here, and a length
/// below nought ends the measuring at once, as it does there.
pub fn measuring_time(seconds: i64) -> Duration {
    let nanoseconds = seconds.wrapping_mul(1_000_000_000);
    Duration::from_nanos(u64::try_from(nanoseconds).unwrap_or(0))
}

/// What a thread of the speed test hashes: 32 bytes, like the block
/// identifier a miner hashes, with the count and the thread's number at
/// the front.
pub fn speed_test_input(count: u32, thread: u32) -> [u8; 32] {
    let mut input = [0u8; 32];
    input[..4].copy_from_slice(&count.to_le_bytes());
    input[4..8].copy_from_slice(&thread.to_le_bytes());
    input
}

/// Runs the speed test and prints the result. `low_memory_asked` is
/// whether `CVN_RANDOMX_LIGHT` is set, and `pinning_asked` whether
/// `CVN_NO_PINNING` is not.
pub fn run_speed_test(
    args: &[String],
    cores: usize,
    engine: &(dyn RandomX + Send + Sync),
    voice: &Voice,
    low_memory_asked: bool,
    pinning_asked: bool,
) {
    let threads = bench_argument(args, "--threads", cores.max(1) as i64);
    let seconds = bench_argument(args, "--seconds", SPEED_TEST_SECONDS);
    let line = "====================================================================";
    voice.print(line);
    voice.print("⚙️  CVN RANDOMX SPEED TEST");
    voice.print(line);
    voice.print(&format!(" Threads: {threads}   Duration: {seconds} s"));

    // The first hash makes the engine ready for the key, which is the
    // set-up.
    let started = Instant::now();
    if engine
        .mine(false, SPEED_TEST_KEY, &speed_test_input(0, 0))
        .is_none()
    {
        voice.print("🚨 Could not prepare RandomX: no memory could be made for the key");
        return;
    }
    // An engine that mines as it checks does so in the low-memory way.
    let mode = match engine.mining_mode() {
        Some(MiningMode::FullMemory) => "full-memory",
        Some(MiningMode::FullMemoryLargePages) => "full-memory, large pages",
        Some(MiningMode::LowMemory) => {
            if !low_memory_asked {
                voice.print(" Not enough memory for the full dataset; measuring low-memory mode.");
            }
            "low-memory"
        }
        None => "low-memory",
    };
    voice.print(&format!(
        " Mode: {mode}   Set-up time: {}",
        go_duration_in_tenths(started.elapsed())
    ));
    // The Go program says so whenever it was not told otherwise, whether
    // or not the system let a thread be tied.
    if pinning_asked {
        voice.print(" Threads pinned to processor threads: yes");
    }
    voice.print(" Measuring...");

    let total = AtomicI64::new(0);
    let failed = AtomicBool::new(false);
    let length = measuring_time(seconds);
    let measured_from = Instant::now();
    std::thread::scope(|scope| {
        for thread in 0..threads {
            let (total, failed) = (&total, &failed);
            let spawned = std::thread::Builder::new()
                .name("speed test".to_string())
                .spawn_scoped(scope, move || {
                    engine.settle_worker(thread as usize);
                    let mut count: u32 = 0;
                    while measured_from.elapsed() < length {
                        let input = speed_test_input(count, thread as u32);
                        if engine.mine(false, SPEED_TEST_KEY, &input).is_none() {
                            failed.store(true, Ordering::SeqCst);
                            return;
                        }
                        total.fetch_add(1, Ordering::SeqCst);
                        count = count.wrapping_add(1);
                    }
                });
            // A thread that cannot be started measures nothing, as a
            // thread of the Go test that gets no machine does.
            if spawned.is_err() {
                failed.store(true, Ordering::SeqCst);
            }
        }
    });
    let elapsed = measured_from.elapsed().as_secs_f64();
    let rate = if elapsed > 0.0 {
        total.load(Ordering::SeqCst) as f64 / elapsed
    } else {
        0.0
    };

    voice.print("--------------------------------------------------------------------");
    if failed.load(Ordering::SeqCst) {
        voice.print(
            " Some threads could not be started or stopped early; the total counts what the others",
        );
        voice.print(
            " hashed, and the figure for a thread is the total over every thread asked for.",
        );
    }
    voice.print(&format!(" Result: {rate:.0} hashes per second in total"));
    voice.print(&format!(
        "         {:.0} hashes per second per thread",
        rate / threads as f64
    ));
    voice.print(line);
}
