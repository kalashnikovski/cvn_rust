//! Go: fast_miner_test.go (TestFastMinerOutputIsUnderstood,
//! TestOnlyTheCVNEditionIsAccepted, TestFastMinerCommandLine,
//! TestFastMinerStandIn, TestFastMinerIsRunAndItsSpeedIsShown,
//! TestFastMinerThatNeverConnectsIsStopped,
//! TestBuiltInMinerTakesOverWhenTheFastMinerKeepsFailing), and
//! round7_fixes_test.go (TestRound7AFastMinerThatKeepsStoppingIsGivenUpOn,
//! TestRound7TheTimeToConnectWaitsWhileTheNodeWaitsForTheClock, in part).
//!
//! The Go tests start the test program itself a second time to play the
//! part of the fast miner, told which part by `CVN_TEST_STANDIN`. So do
//! these: `fast_miner_stand_in` is that part. The Go tests set the
//! variable for the whole test program; here it is set on the one command,
//! through what is called before a fast miner is started.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_core::network::{PowAlgorithm, PowEra};
use cvn_node::built_in_miner::{MinerSwitches, mining_threads};
use cvn_node::start::chosen::{SettingsFile, fast_miner_file_name};
use cvn_node::start::fast_miner::{
    Around, LINE_SHOWN, OfTheMachine, ReportedSpeed, Times, VERSION_KEPT, VersionOf,
    fast_miner_arguments, fast_miner_message, is_cvn_edition_banner, kept_of_what_it_printed,
    locate_fast_miner, parse_fast_miner_speed, run_fast_miner_once, supervise_fast_miner,
};
use cvn_node::work_server::{WorkServer, WorkSettings};

use crate::common::test_address;
use crate::support::{NoRandomX, start_node_with, test_network};

/// Go: TestFastMinerOutputIsUnderstood
#[test]
fn fast_miner_output_is_understood() {
    let speeds = [
        (
            "[2026-11-14 17:38:28.569]  miner    speed 10s/60s/15m 17859.8 n/a n/a H/s max 17859.8 H/s",
            17859.8,
        ),
        (
            "[2026-11-14 17:40:28.569]  miner    speed 10s/60s/15m 18132.9 18001.5 n/a H/s max 18147.0 H/s",
            18132.9,
        ),
        (
            "[2026-11-14 17:40:28.569]  miner    speed 10s/60s/15m n/a 17500.0 n/a H/s max 18147.0 H/s",
            17500.0,
        ),
    ];
    for (line, want) in speeds {
        let got = parse_fast_miner_speed(line);
        assert_eq!(
            got,
            Some(want),
            "speed read as {got:?}, want {want}: {line}"
        );
    }
    for line in [
        "[2026-11-14 17:38:08.394]  randomx  dataset ready (1126 ms)",
        "[2026-11-14 17:38:28.569]  miner    speed 10s/60s/15m n/a n/a n/a H/s max n/a H/s",
        "",
    ] {
        assert_eq!(
            parse_fast_miner_speed(line),
            None,
            "a speed was read from a line without one: {line:?}"
        );
    }

    let shown = [
        (
            " * HUGE PAGES   permission granted",
            "HUGE PAGES permission granted",
        ),
        (
            "[2026-11-14 17:38:07.269]  randomx  allocated 2336 MB (2080+256) huge pages 100% 1168/1168 +JIT (0 ms)",
            "randomx allocated 2336 MB (2080+256) huge pages 100% 1168/1168 +JIT (0 ms)",
        ),
        (
            "[2026-11-14 17:38:07.269]  msr      FAILED TO APPLY MSR MOD, HASHRATE WILL BE LOW",
            "msr FAILED TO APPLY MSR MOD, HASHRATE WILL BE LOW",
        ),
        (
            "[2026-11-14 17:38:07.269]  net      127.0.0.1:18083 connect error: \"connection refused\"",
            "net 127.0.0.1:18083 connect error: \"connection refused\"",
        ),
        // Any other refusal of the miner's work is still shown.
        (
            "[2026-11-18 01:20:28.101]  cpu      rejected (1/1) diff 13903 \"the block does not meet the difficulty\" (5 ms)",
            "cpu rejected (1/1) diff 13903 \"the block does not meet the difficulty\" (5 ms)",
        ),
        // The processor tuning: a success is shown as well as each kind of
        // failure.
        (
            "[2026-11-16 21:40:02.118]  msr      register values for \"ryzen_19h_zen4\" preset have been set successfully (6 ms)",
            "msr register values for \"ryzen_19h_zen4\" preset have been set successfully (6 ms)",
        ),
        (
            "[2026-11-16 21:02:05.370]  msr      to access MSR registers Administrator privileges required.",
            "msr to access MSR registers Administrator privileges required.",
        ),
        (
            "[2026-11-16 21:02:05.370]  msr      cannot set MSR 0xc0011020 to 0x0004480000000000",
            "msr cannot set MSR 0xc0011020 to 0x0004480000000000",
        ),
        (
            "[2026-11-16 21:02:05.370]  msr      msr kernel module is not available",
            "msr msr kernel module is not available",
        ),
    ];
    for (line, want) in shown {
        let got = fast_miner_message(line);
        assert_eq!(
            got.as_deref(),
            Some(want),
            "{line:?} was shown as {got:?}, want {want:?}"
        );
    }
    for line in [
        " * CPU          AMD Ryzen 9 7950X3D 16-Core Processor (1) 64-bit AES VM",
        " * COMMANDS     'h' hashrate, 'p' pause, 'r' resume, 's' results, 'c' connection",
        "[2026-11-14 17:38:28.569]  miner    speed 10s/60s/15m 17859.8 n/a n/a H/s max 17859.8 H/s",
        "[2026-11-14 17:38:07.268]  cpu      use argon2 implementation AVX-512F",
        // Work the chain had already moved past: not a fault, and not shown.
        "[2026-11-18 01:20:28.101]  cpu      rejected (23/14) diff 13903 \"stale job: the chain has moved on\" (56 ms)",
    ] {
        let message = fast_miner_message(line);
        assert_eq!(
            message, None,
            "a line of no interest reached the dashboard: {message:?}"
        );
    }
}

/// Asks the program itself, as the node does.
fn the_program_itself() -> VersionOf {
    OfTheMachine::plain().version_of
}

/// Go: TestOnlyTheCVNEditionIsAccepted. `t.Chdir(t.TempDir())` is a folder
/// of the test's own, handed over as the folder the program was started in
/// and as the folder the program is in.
#[test]
fn only_the_cvn_edition_is_accepted() {
    assert!(
        is_cvn_edition_banner("XMRig-CVN 6.26.0\n built on Nov 14 2026 with MSVC 2022\n"),
        "the CVN edition was not recognised"
    );
    for banner in [
        "XMRig 6.26.0\n built on Mar 1 2026 with GCC 13.2.0\n",
        "",
        "something else entirely",
    ] {
        assert!(
            !is_cvn_edition_banner(banner),
            "a program that is not the CVN edition was accepted: {banner:?}"
        );
    }
    let folder = tempfile::tempdir().expect("a folder for the test");
    let args = |more: &[&str]| -> Vec<String> {
        std::iter::once("cvn_node")
            .chain(more.iter().copied())
            .map(ToString::to_string)
            .collect()
    };
    let located = |more: &[&str]| {
        locate_fast_miner(
            &args(more),
            &SettingsFile::default(),
            Some(folder.path()),
            folder.path(),
            &the_program_itself(),
        )
    };
    let missing = located(&[]);
    assert!(
        missing
            .as_ref()
            .is_err_and(|why| why.contains("cvn-xmrig/releases")),
        "a missing miner should be reported with where to get it: {missing:?}"
    );
    assert!(
        located(&["--xmrig-path", "nowhere"]).is_err(),
        "a path with no program at it was accepted"
    );
}

/// Not in the Go tests, which have no program at hand that answers
/// `--version`: what the program says of itself decides, wherever the
/// owner pointed.
#[test]
fn a_program_that_is_found_is_asked_which_edition_it_is() {
    let folder = tempfile::tempdir().expect("a folder for the test");
    let beside = folder.path().join("xmrig-cvn");
    std::fs::create_dir_all(&beside).expect("a folder for the miner");
    let miner = beside.join(fast_miner_file_name());
    std::fs::write(&miner, b"a miner").expect("a file for the miner");
    let answers = |answer: Result<&'static str, &'static str>| -> VersionOf {
        Arc::new(move |_: &Path| answer.map(str::to_string).map_err(str::to_string))
    };
    let args = |more: &[&str]| -> Vec<String> {
        std::iter::once("cvn_node")
            .chain(more.iter().copied())
            .map(ToString::to_string)
            .collect()
    };
    let located = |more: &[&str], settings: &SettingsFile, version_of: &VersionOf| {
        locate_fast_miner(
            &args(more),
            settings,
            Some(folder.path()),
            folder.path(),
            version_of,
        )
    };
    let nothing = SettingsFile::default();
    let cvn = answers(Ok(
        "XMRig-CVN 6.26.0\n built on Nov 14 2026 with MSVC 2022\n",
    ));
    // Beside the program, by the folder alone.
    assert_eq!(located(&[], &nothing, &cvn), Ok(miner.clone()));
    // Pointed to by its folder, read from the folder the program was
    // started in, and by its file.
    assert_eq!(
        located(&["--xmrig-path", "xmrig-cvn"], &nothing, &cvn),
        Ok(miner.clone())
    );
    let mut settings = SettingsFile::default();
    settings.texts.insert(
        "xmrig_path".to_string(),
        miner.to_string_lossy().into_owned(),
    );
    assert_eq!(located(&[], &settings, &cvn), Ok(miner.clone()));
    // The command line wins over the settings file.
    assert!(located(&["--xmrig-path", "nowhere"], &settings, &cvn).is_err());

    let standard = located(
        &[],
        &nothing,
        &answers(Ok("XMRig 6.26.0\n built on Mar 1 2026 with GCC 13.2.0\n")),
    );
    assert_eq!(
        standard,
        Err(format!(
            "{} is not the CVN edition of XMRig. The standard XMRig cannot mine CVN; get the CVN edition from https://github.com/kalashnikovski/cvn-xmrig/releases",
            miner.display()
        ))
    );
    let broken = located(&[], &nothing, &answers(Err("exit status 1")));
    assert_eq!(
        broken,
        Err(format!(
            "{} could not be started: exit status 1",
            miner.display()
        ))
    );
    // A file that is no program cannot be asked.
    let asked = located(&[], &nothing, &the_program_itself());
    assert!(
        asked
            .as_ref()
            .is_err_and(|why| why.contains("could not be started")),
        "a file that is no program was taken for the fast miner: {asked:?}"
    );
}

/// Go: TestFastMinerCommandLine
#[test]
fn fast_miner_command_line() {
    let all = std::thread::available_parallelism().map_or(1, usize::from);
    let arguments = fast_miner_arguments("127.0.0.1:18083", "CVN_abc", all, all).join(" ");
    for expected in [
        "-o 127.0.0.1:18083",
        "-u CVN_abc",
        "-a rx/0",
        "--donate-level 0",
        "--no-color",
        "--keepalive",
    ] {
        assert!(
            arguments.contains(expected),
            "the fast miner's command line lacks {expected:?}: {arguments}"
        );
    }
    assert!(
        !arguments.contains("-t "),
        "with every thread in use no thread count should be passed: {arguments}"
    );
    // The whole of it, which the Go test does not spell out.
    assert_eq!(
        arguments,
        "-o 127.0.0.1:18083 -u CVN_abc -a rx/0 --donate-level 0 --no-color --no-title --print-time 10 --retry-pause 3 --keepalive"
    );
    let args = |text: &str| -> Vec<String> {
        ["cvn_node", "--threads", text]
            .iter()
            .map(ToString::to_string)
            .collect()
    };
    if all > 1 {
        let limited = fast_miner_arguments("127.0.0.1:18083", "CVN_abc", 1, all).join(" ");
        assert!(
            limited.ends_with("-t 1"),
            "a thread limit was not passed on: {limited}"
        );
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

    // With nothing asked for, the fast miner stays out of it.
    assert_eq!(
        ReportedSpeed::default().hashrate(&MinerSwitches::default(), Instant::now()),
        None,
        "a fast-miner speed was reported with no fast miner running"
    );
}

// ---------------------------------------------------------------------------
// The stand-in
// ---------------------------------------------------------------------------

/// Not a test. Started as a separate program by the tests below, it plays
/// the part of the fast miner without doing any mining.
///
/// Go: TestFastMinerStandIn
#[test]
fn fast_miner_stand_in() {
    match std::env::var("CVN_TEST_STANDIN")
        .unwrap_or_default()
        .as_str()
    {
        "exit" => std::process::exit(3),
        "idle" => {
            std::thread::sleep(Duration::from_secs(60));
            std::process::exit(0);
        }
        "connect" => {
            let server = std::env::var("CVN_TEST_SERVER").unwrap_or_default();
            let Ok(mut connection) = TcpStream::connect(server) else {
                std::process::exit(4);
            };
            let login = format!(
                r#"{{"id":1,"jsonrpc":"2.0","method":"login","params":{{"login":"{}","pass":"x"}}}}"#,
                std::env::var("CVN_TEST_ADDRESS").unwrap_or_default()
            );
            let mut answer = String::new();
            if writeln!(connection, "{login}").is_err()
                || !BufReader::new(&connection)
                    .read_line(&mut answer)
                    .is_ok_and(|read| read > 0)
            {
                std::process::exit(5);
            }
            // The test program writes the name of this "test" first, with no
            // end to the line: that line is ended here.
            println!();
            println!(" * HUGE PAGES   permission granted");
            println!(
                "[2026-11-14 17:38:28.569]  miner    speed 10s/60s/15m 17500.0 n/a n/a H/s max 17500.0 H/s"
            );
            std::thread::sleep(Duration::from_secs(3));
            std::process::exit(0);
        }
        _ => {}
    }
}

/// What a test holds of a fast miner it runs.
struct StandIn {
    program: PathBuf,
    arguments: Vec<String>,
    around: Arc<Around>,
    announced: Arc<Mutex<Vec<String>>>,
}

/// Go: `standInArguments`. The switches are new, which is the Go test's
/// setting of `IsSyncingActive`, `MiningHoldActive` and
/// `externalMinersConnected` to nought; `fastMinerActive` is set.
fn stand_in(
    mode: &'static str,
    server: &str,
    switches: Arc<MinerSwitches>,
    times: Times,
    lets_miners_in: Box<dyn Fn() -> bool + Send + Sync>,
) -> StandIn {
    stand_in_tied(mode, server, switches, times, lets_miners_in, true)
}

/// [`stand_in`], on a machine that says whether it could tie the fast
/// miner to the node.
fn stand_in_tied(
    mode: &'static str,
    server: &str,
    switches: Arc<MinerSwitches>,
    times: Times,
    lets_miners_in: Box<dyn Fn() -> bool + Send + Sync>,
    tied: bool,
) -> StandIn {
    let program = std::env::current_exe().expect("the test program's own file");
    switches.fast_miner.store(true, Ordering::SeqCst);
    let announced = Arc::new(Mutex::new(Vec::new()));
    let (heard, server) = (Arc::clone(&announced), server.to_string());
    let around = Arc::new(Around {
        switches,
        speed: Arc::new(ReportedSpeed::default()),
        announce: Box::new(move |line| heard.lock().unwrap().push(line.to_string())),
        lets_miners_in,
        machine: OfTheMachine {
            before_start: Arc::new(move |command| {
                command
                    .env("CVN_TEST_STANDIN", mode)
                    .env("CVN_TEST_SERVER", &server)
                    .env("CVN_TEST_ADDRESS", test_address("stand-in miner"));
            }),
            after_start: Arc::new(move |_| tied),
            times,
            ..OfTheMachine::plain()
        },
    });
    StandIn {
        program,
        arguments: [
            "fast_miner::fast_miner_stand_in",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ]
        .iter()
        .map(ToString::to_string)
        .collect(),
        around,
        announced,
    }
}

fn always() -> Box<dyn Fn() -> bool + Send + Sync> {
    Box::new(|| true)
}

/// The fast miner connects, the built-in miner is told to stay idle, and
/// the speed the fast miner reports is what the dashboard shows.
///
/// Go: TestFastMinerIsRunAndItsSpeedIsShown. The node has an engine that
/// stands in for RandomX: the stand-in logs in and mines nothing.
#[test]
fn fast_miner_is_run_and_its_speed_is_shown() {
    let node = start_node_with(
        test_network("devnet", |network| {
            network.pow_schedule = vec![PowEra {
                from_height: 1,
                algorithm: PowAlgorithm::RandomX,
                min_difficulty: 32,
                start_difficulty: 0,
            }];
            network.initial_difficulty = 32;
            network.key_epoch_blocks = 4;
            network.key_lag_blocks = 2;
        }),
        "cvn_devnet.db",
        Box::new(NoRandomX),
        1,
    );
    let switches = Arc::new(MinerSwitches::default());
    let server = WorkServer::new(
        Arc::clone(&node.keeper),
        Arc::clone(&switches),
        &test_address("the node"),
        WorkSettings::default(),
        Box::new(|_| {}),
    );
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port on this machine");
    let address = listener.local_addr().expect("its address").to_string();
    std::thread::spawn(move || server.serve(listener));
    let miner = stand_in(
        "connect",
        &address,
        Arc::clone(&switches),
        Times::default(),
        always(),
    );

    let (finished, ended) = std::sync::mpsc::channel();
    {
        let (program, arguments, around) = (
            miner.program.clone(),
            miner.arguments.clone(),
            Arc::clone(&miner.around),
        );
        std::thread::spawn(move || {
            let _ = finished.send(run_fast_miner_once(&program, &arguments, &around));
        });
    }
    let speed_shown = || miner.around.speed.hashrate(&switches, Instant::now());

    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        if let Some(speed) = speed_shown() {
            assert_eq!(speed, 17500.0, "the speed shown is {speed}, want 17500");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the fast miner never connected or never reported a speed"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        switches.external_miners.load(Ordering::SeqCst),
        1,
        "the node does not count the fast miner as connected"
    );
    // It had connected, so its ending is not "it never connected", which is
    // what the node used to say of every fast miner that stopped.
    let ended = ended
        .recv_timeout(Duration::from_secs(20))
        .expect("the node did not notice the fast miner stopping");
    assert_eq!(
        ended,
        Ok(()),
        "a miner that connected and then ended was reported as: {ended:?}"
    );
    let mut wait = 0;
    while switches.external_miners.load(Ordering::SeqCst) != 0 {
        wait += 1;
        assert!(wait <= 100, "a stopped miner is still counted as connected");
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        speed_shown(),
        None,
        "a speed is still shown after the fast miner stopped"
    );
    // Not in the Go test: the one line worth showing was announced, and
    // the speed line and the test program's own lines were not.
    let character = |code_point: u32| char::from_u32(code_point).expect("a character");
    assert_eq!(
        *miner.announced.lock().unwrap(),
        vec![format!(
            "{}{} [FAST MINER] HUGE PAGES permission granted",
            character(0x26cf),
            character(0xfe0f)
        )]
    );
}

/// A miner that runs but never connects is stopped, not left to idle.
///
/// Go: TestFastMinerThatNeverConnectsIsStopped
#[test]
fn fast_miner_that_never_connects_is_stopped() {
    let times = Times {
        connect_deadline: Duration::from_secs(2),
        ..Times::default()
    };
    let miner = stand_in(
        "idle",
        "",
        Arc::new(MinerSwitches::default()),
        times,
        always(),
    );
    let started = Instant::now();
    let ended = run_fast_miner_once(&miner.program, &miner.arguments, &miner.around);
    assert!(
        ended.is_err(),
        "a miner that never connected was reported as fine"
    );
    let took = started.elapsed();
    assert!(
        took <= Duration::from_secs(20),
        "it took {took:?} to stop a miner that never connected"
    );
}

/// The outside review, round 2, part 2, F-05. Go: `bindChildProcess` throws
/// away the answer of `AssignProcessToJobObject`. A fast miner that could
/// not be tied to the node then runs on after a node that was killed, and
/// nobody was told it might. Here its owner is told, once for each start;
/// the fast miner is run all the same, as in the Go program.
#[test]
fn a_fast_miner_that_could_not_be_tied_to_the_node_is_told_of() {
    const TOLD: &str = "could not be tied to this program";
    let times = Times {
        connect_deadline: Duration::from_secs(2),
        ..Times::default()
    };
    let run = |tied: bool| {
        let miner = stand_in_tied(
            "idle",
            "",
            Arc::new(MinerSwitches::default()),
            times,
            always(),
            tied,
        );
        let _ = run_fast_miner_once(&miner.program, &miner.arguments, &miner.around);
        let announced = miner.announced.lock().unwrap().clone();
        announced.iter().filter(|line| line.contains(TOLD)).count()
    };
    assert_eq!(run(false), 1);
    assert_eq!(run(true), 0);
}

/// REPORT 5 of review round 7. While the node hands out no work no miner
/// can log in, and the time a started fast miner is given to connect used
/// to run on regardless.
///
/// Go: TestRound7TheTimeToConnectWaitsWhileTheNodeWaitsForTheClock, in
/// part. The Go test dates a block ahead of the clock so that the work
/// server refuses work for about five seconds. Here what the node says of
/// itself is a stand-in that lets no miner in for five seconds; that the
/// node's own answer reads the clock, the hold and the catching up is in
/// `start_mining` (`run.rs`), and `work_waits_for_clock` has its own tests.
#[test]
fn the_time_to_connect_waits_while_the_node_lets_no_miner_in() {
    let times = Times {
        connect_deadline: Duration::from_secs(2),
        ..Times::default()
    };
    let refused_for = Duration::from_secs(5);
    let started = Instant::now();
    let miner = stand_in(
        "idle",
        "",
        Arc::new(MinerSwitches::default()),
        times,
        Box::new(move || started.elapsed() >= refused_for),
    );
    let ended = run_fast_miner_once(&miner.program, &miner.arguments, &miner.around);
    let took = started.elapsed();
    assert!(ended.is_err(), "a miner that never connected was fine");
    assert!(
        took >= refused_for,
        "the fast miner was stopped as one that never connected after {took:?}, while the node was still refusing to hand out work"
    );
    assert!(
        took <= Duration::from_secs(30),
        "it took {took:?} to stop a miner that never connected"
    );
}

/// Runs the supervisor on a stand-in that ends at once, and gives what was
/// announced, once the supervisor has given up.
fn supervised_until_given_up(times: Times, at_most: Duration) -> Vec<String> {
    let switches = Arc::new(MinerSwitches::default());
    let miner = stand_in("exit", "", Arc::clone(&switches), times, always());
    let (done, given_up) = std::sync::mpsc::channel();
    {
        let (program, arguments, around) = (
            miner.program.clone(),
            miner.arguments.clone(),
            Arc::clone(&miner.around),
        );
        std::thread::spawn(move || {
            supervise_fast_miner(&program, &arguments, &around);
            let _ = done.send(());
        });
    }
    given_up
        .recv_timeout(at_most)
        .expect("a miner that fails every time was restarted for ever");
    assert!(
        !switches.fast_miner.load(Ordering::SeqCst),
        "the built-in miner was not released after the fast miner failed"
    );
    miner.announced.lock().unwrap().clone()
}

/// A miner that keeps failing is given up on, and the built-in miner is
/// released to do the work.
///
/// Go: TestBuiltInMinerTakesOverWhenTheFastMinerKeepsFailing
#[test]
fn built_in_miner_takes_over_when_the_fast_miner_keeps_failing() {
    let announced = supervised_until_given_up(
        Times {
            restart_pause: Duration::from_millis(50),
            ..Times::default()
        },
        Duration::from_secs(30),
    );
    // Not in the Go test: what the owner is told.
    let warning = format!(
        "{}{} [MINER]",
        char::from_u32(0x26a0).unwrap(),
        char::from_u32(0xfe0f).unwrap()
    );
    let again =
        format!("{warning} The fast miner is not running (exit status 3). Starting it again.");
    assert_eq!(
        announced,
        vec![
            again.clone(),
            again,
            format!(
                "{warning} The fast miner failed 3 times in a row (exit status 3). The built-in miner is taking over."
            ),
        ]
    );
}

/// REPORT 4 of review round 7. A fast miner that ran for more than a
/// minute before it failed, every time, was restarted for ever, and the
/// built-in miner never took over.
///
/// Go: TestRound7AFastMinerThatKeepsStoppingIsGivenUpOn
#[test]
fn a_fast_miner_that_keeps_stopping_is_given_up_on() {
    let announced = supervised_until_given_up(
        Times {
            restart_pause: Duration::from_millis(50),
            // No run is short enough to count as a failure to start.
            quick_failure: Duration::ZERO,
            ..Times::default()
        },
        Duration::from_secs(60),
    );
    assert_eq!(announced.len(), 5, "what was announced: {announced:?}");
    assert!(
        announced.last().is_some_and(|last| last.ends_with(
            "The fast miner stopped 5 times in 10 minutes (exit status 3). The built-in miner is taking over."
        )),
        "what was announced: {announced:?}"
    );
}

/// Not in the Go program, which has no switch to end a node inside a
/// running program: a fast miner that has connected is ended with its node
/// too. It used to be waited on until it ended by itself (the second
/// outside review, part 2, F-06).
#[test]
fn a_fast_miner_that_has_connected_is_ended_with_its_node() {
    let switches = Arc::new(MinerSwitches::default());
    // A miner on this machine is connected from the start, so the
    // stand-in, which only sleeps for a minute, is taken to have connected
    // at the first look.
    switches.external_miners.store(1, Ordering::SeqCst);
    switches.own_machine_miners.store(1, Ordering::SeqCst);
    let miner = stand_in(
        "idle",
        "",
        Arc::clone(&switches),
        Times::default(),
        always(),
    );
    let (told, ended) = std::sync::mpsc::channel();
    let started = Instant::now();
    std::thread::spawn(move || {
        let _ = told.send(run_fast_miner_once(
            &miner.program,
            &miner.arguments,
            &miner.around,
        ));
    });
    std::thread::sleep(Duration::from_secs(2));
    switches.stop.store(true, Ordering::SeqCst);
    let ended = ended.recv_timeout(Duration::from_secs(15));
    assert!(
        ended.is_ok(),
        "the fast miner was still waited on {:?} after its node was ended",
        started.elapsed()
    );
}

// ---------------------------------------------------------------------------
// The second outside review, part 2, F-01, F-02 and F-06: what is taken
// from a program that is not the fast miner it is taken for. The Go
// program does none of this; mended here on Nikola's word.
// ---------------------------------------------------------------------------

#[test]
fn only_so_much_of_what_a_program_prints_for_its_version_is_kept() {
    use std::io::Read;
    // Ten mebibytes, as a broken or false program might print.
    let mut flood = std::io::repeat(b'A').take(10 << 20);
    let kept = kept_of_what_it_printed(&mut flood);
    assert_eq!(kept.len(), VERSION_KEPT);
    assert_eq!(flood.limit(), 0, "the rest was not read to its end");
    // What the CVN edition prints is far shorter, and is kept whole.
    let banner = b"XMRig-CVN 6.22.2\n built on Nov 14 2026 with MSVC\n";
    assert_eq!(kept_of_what_it_printed(&banner[..]), banner);
}

#[test]
fn a_speed_that_is_no_number_of_hashes_is_not_taken() {
    let line = |figures: &str| format!("miner    speed 10s/60s/15m {figures} H/s max 17500.0 H/s");
    for endless in ["inf", "+Inf", "Infinity", "nan"] {
        assert_eq!(
            parse_fast_miner_speed(&line(&format!("{endless} n/a n/a"))),
            None,
            "{endless}"
        );
        // The next figure that is a speed is taken in its place.
        assert_eq!(
            parse_fast_miner_speed(&line(&format!("{endless} 12.5 n/a"))),
            Some(12.5),
            "{endless}"
        );
    }
    assert_eq!(
        parse_fast_miner_speed(&line("17500.0 n/a n/a")),
        Some(17500.0)
    );
}

#[test]
fn a_line_is_shown_without_its_control_characters_and_only_so_long() {
    // Colours, a title for the window, a bell and a backspace.
    assert_eq!(
        fast_miner_message("\u{1b}[1;31merror\u{1b}[0m: \u{1b}]0;a title\u{7}no \u{8}work\u{7}"),
        Some("error: no work".to_string())
    );
    // A title that ends the other way, and an escape with nothing after.
    assert_eq!(
        fast_miner_message("fail\u{1b}]2;x\u{1b}\\ed\u{1b}"),
        Some("failed".to_string())
    );
    // A line a mebibyte long is shown to its first 512 bytes, and never
    // cut inside a character.
    let long = format!("error {}", "\u{e9}".repeat(1 << 19));
    let shown = fast_miner_message(&long).expect("a line worth showing");
    assert!(shown.len() <= LINE_SHOWN, "{} bytes are shown", shown.len());
    assert!(shown.len() > LINE_SHOWN - 4 && shown.starts_with("error \u{e9}"));
    // A line with none of this is shown as it was.
    assert_eq!(
        fast_miner_message(" * HUGE PAGES   permission granted"),
        Some("HUGE PAGES permission granted".to_string())
    );
}

#[test]
fn a_miner_on_another_machine_does_not_stand_for_the_fast_miner_having_connected() {
    let times = Times {
        connect_deadline: Duration::from_secs(2),
        ..Times::default()
    };
    let switches = Arc::new(MinerSwitches::default());
    // A miner of somebody else's is connected, from another machine.
    switches.external_miners.store(1, Ordering::SeqCst);
    let miner = stand_in("idle", "", switches, times, always());
    let started = Instant::now();
    let ended = run_fast_miner_once(&miner.program, &miner.arguments, &miner.around);
    let took = started.elapsed();
    // It is stopped as one that never connected: without the mend it was
    // waited on for the minute it sleeps, and then taken to have been fine.
    assert!(ended.is_err(), "it was taken to have connected");
    assert!(took <= Duration::from_secs(20), "it took {took:?}");
}
