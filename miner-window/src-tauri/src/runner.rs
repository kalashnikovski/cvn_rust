//! Starting `cvn_miner`, hearing what it says, and stopping it.
//!
//! Nothing here knows of a window, and nothing here knows a rule of the
//! chain: the miner is the tested program, run as it is run from a
//! terminal, with its options on the command line.
//!
//! Two things are promised of stopping it. The miner is asked to end
//! first, as Ctrl-C asks it in a terminal, so that it does what it has
//! left to do. And nothing it started is left behind, whether it ended
//! when asked or not, and whether this program ended as it should or not:
//! on Windows the miner and everything it starts (the fast miner) are held
//! in one job, which the system ends when this program lets go of it.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use cvn_core::address::looks_like_address;

/// How many of the miner's lines are kept for the screen.
pub const LINES_KEPT: usize = 400;
/// How long the miner is given to end once it is asked to.
pub const TIME_TO_END: Duration = Duration::from_secs(8);
/// The most threads a person may ask for: more than any machine this is
/// run on has, and small enough to be a figure someone meant.
pub const MOST_THREADS: u32 = 1024;

/// The miner's file name on this system.
pub fn program_name() -> &'static str {
    if cfg!(windows) {
        "cvn_miner.exe"
    } else {
        "cvn_miner"
    }
}

/// Where the miner is: beside this program, as a release package holds
/// the two, then in the folder this program was started in, then where a
/// build from the source leaves it under that folder.
pub fn find_miner(beside: &Path, started_in: &Path) -> Option<PathBuf> {
    [
        beside.join(program_name()),
        started_in.join(program_name()),
        started_in
            .join("target")
            .join("release")
            .join(program_name()),
    ]
    .into_iter()
    .find(|path| path.is_file())
}

/// What a person asks of the window before it starts the miner.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    /// The CVN address to mine to, or the pool's address when running a pool.
    pub address: String,
    /// The number of threads, or nought for the miner to choose.
    pub threads: u32,
    /// The pool to mine at, or nothing to mine alone or through a node.
    pub pool: String,
    /// The trusted public node to mine through, or nothing.
    pub trusted_node: String,
    /// Whether to run a pool on this machine (`--pool ADDRESS`).
    pub run_pool: bool,
    /// Whole percent (0..=100) kept by the pool when `run_pool` is true.
    pub pool_fee_percent: u8,
    /// `builtin`, `xmrig`, or nothing for the miner to choose.
    pub miner: String,
    /// The whole path of the fast miner, or nothing for it to be looked
    /// for where the miner looks.
    pub fast_miner_path: String,
}

/// The options the window sets itself, and so does not take from its own
/// start.
const SET_HERE: [&str; 8] = [
    "--miner-address",
    "--threads",
    "--pool",
    "--pool-fee",
    "--pool-mine",
    "--node-mine",
    "--miner",
    "--xmrig-path",
];

/// Whether what was typed can be the address of a machine, as a pool's or
/// a node's is: a name or a number, with a port or without. Nothing else
/// is passed on or asked, so that nothing typed in such a field is read as
/// an option, or as a page of the window's choosing.
pub fn looks_like_a_machine(pool: &str) -> bool {
    let first = pool.chars().next();
    !pool.is_empty()
        && pool.len() <= 255
        && first.is_some_and(|first| first.is_ascii_alphanumeric() || first == '[')
        && pool
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'))
}

/// The options the miner is started with: what this program was itself
/// started with (a network, for one), then the address to mine to, the
/// number of threads where one was asked for, the pool where one was
/// given, and the miner and the fast miner's place where they were chosen.
///
/// What cannot be right is refused here, in the window's own words,
/// before any program is started: the miner would refuse it too.
pub fn command_line(passed_on: &[String], asked: &Asked) -> Result<Vec<String>, String> {
    let address = asked.address.trim();
    if address.is_empty() {
        return Err("Give the CVN address to mine to. The wallet makes one.".to_string());
    }
    if !looks_like_address(address) {
        return Err(format!(
            "{address} is not a CVN address. Nobody holds a key for it, so coins mined to it could never be spent."
        ));
    }
    if asked.threads > MOST_THREADS {
        return Err(format!(
            "{} threads is more than a machine has.",
            asked.threads
        ));
    }
    for taken in SET_HERE {
        let with_equals = format!("{taken}=");
        if passed_on
            .iter()
            .any(|arg| arg == taken || arg.starts_with(&with_equals))
        {
            return Err(format!(
                "This window was started with {taken}, which it sets itself. Start it without."
            ));
        }
    }
    let pool = asked.pool.trim();
    let trusted_node = asked.trusted_node.trim();
    if asked.run_pool {
        if !pool.is_empty() || !trusted_node.is_empty() {
            return Err(
                "Choose one: mine alone, through a trusted node, at a pool, or run a pool."
                    .to_string(),
            );
        }
        if asked.pool_fee_percent > 100 {
            return Err("Pool fee must be a whole number from 0 to 100 percent.".to_string());
        }
        let mut args = passed_on.to_vec();
        args.extend(["--pool".to_string(), address.to_string()]);
        if asked.pool_fee_percent > 0 {
            args.extend(["--pool-fee".to_string(), asked.pool_fee_percent.to_string()]);
        }
        return Ok(args);
    }
    if !pool.is_empty() && !trusted_node.is_empty() {
        return Err("Choose either a pool or a trusted node, not both.".to_string());
    }
    if !pool.is_empty() && !looks_like_a_machine(pool) {
        return Err(format!(
            "{pool} is not a pool's address. Give the name or the number of the pool's machine, such as pool.example or pool.example:18083, with nothing before or after it."
        ));
    }
    if !trusted_node.is_empty() && !looks_like_a_machine(trusted_node) {
        return Err(format!(
            "{trusted_node} is not a trusted node's address. Give the name or the number of the node's machine, such as node.example or node.example:18083, with nothing before or after it."
        ));
    }
    let miner = asked.miner.trim();
    if !matches!(miner, "" | "builtin" | "xmrig") {
        return Err(format!(
            "{miner} is not a miner. The choices are the built-in miner and the fast miner, the CVN edition of XMRig."
        ));
    }
    if !pool.is_empty() && miner == "builtin" {
        return Err("Only the fast miner, the CVN edition of XMRig, can mine at a pool. Choose it, or mine alone.".to_string());
    }
    if !trusted_node.is_empty() && miner == "builtin" {
        return Err("Only the fast miner, the CVN edition of XMRig, can mine through a trusted node. Choose it, or mine alone.".to_string());
    }
    let place = asked.fast_miner_path.trim();
    let place_used = !place.is_empty() && miner != "builtin";
    if place_used && !Path::new(place).is_absolute() {
        return Err(format!(
            "{place} is not the whole path of the fast miner on this machine. Give the whole path of its file, from the drive or the root down."
        ));
    }

    let mut args = passed_on.to_vec();
    args.extend(["--miner-address".to_string(), address.to_string()]);
    if asked.threads > 0 {
        args.extend(["--threads".to_string(), asked.threads.to_string()]);
    }
    if !pool.is_empty() {
        args.push(format!("--pool-mine={pool}"));
    }
    if !trusted_node.is_empty() {
        args.push(format!("--node-mine={trusted_node}"));
    }
    if !miner.is_empty() {
        args.extend(["--miner".to_string(), miner.to_string()]);
    }
    if place_used {
        args.push(format!("--xmrig-path={place}"));
    }
    Ok(args)
}

/// A line as it is shown: without the codes a terminal reads as colours.
pub fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut letters = line.chars().peekable();
    while let Some(letter) = letters.next() {
        if letter == '\u{1b}' && letters.peek() == Some(&'[') {
            letters.next();
            // The code runs to its first letter.
            for inside in letters.by_ref() {
                if inside.is_ascii_alphabetic() {
                    break;
                }
            }
            continue;
        }
        if letter != '\r' {
            out.push(letter);
        }
    }
    out
}

/// The miner's last lines, each with its number counted from the first
/// line ever said, so that the screen can ask for those it has not had.
#[derive(Debug, Default)]
pub struct Lines {
    /// The number of the next line to come.
    next: u64,
    kept: VecDeque<String>,
}

impl Lines {
    pub fn push(&mut self, line: String) {
        if self.kept.len() == LINES_KEPT {
            self.kept.pop_front();
        }
        self.kept.push_back(line);
        self.next += 1;
    }

    /// The lines numbered `after` and later that are still kept, and the
    /// number to ask with next time.
    pub fn after(&self, after: u64) -> (u64, Vec<String>) {
        let first_kept = self.next - self.kept.len() as u64;
        let skip = usize::try_from(after.saturating_sub(first_kept)).unwrap_or(usize::MAX);
        (self.next, self.kept.iter().skip(skip).cloned().collect())
    }
}

fn locked<T>(held: &Mutex<T>) -> MutexGuard<'_, T> {
    held.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A miner that was started, and the job it is held in.
struct Started {
    child: Child,
    job: job::Job,
}

/// Parses the hashrate (in hashes a second) from a `[POOL]` or `[NODE]`
/// report line printed by `cvn_miner`, such as:
/// `2027/01/02 09:31:26 ⛏️ [POOL] 16.85 kH/s · Accepted Shares 21`.
pub fn parse_reported_speed(line: &str) -> Option<f64> {
    let rest = line
        .split_once("[POOL] ")
        .or_else(|| line.split_once("[NODE] "))?
        .1
        .trim_start();
    let mut parts = rest.split_whitespace();
    let value: f64 = parts.next()?.parse().ok()?;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    let scale = match parts.next()? {
        "H/s" => 1.0,
        "kH/s" => 1e3,
        "MH/s" => 1e6,
        "GH/s" => 1e9,
        _ => return None,
    };
    Some(value * scale)
}

/// The one miner this window runs.
#[derive(Default)]
pub struct Runner {
    started: Mutex<Option<Started>>,
    lines: Arc<Mutex<Lines>>,
    /// The latest hashrate read from `[POOL]` / `[NODE]` report lines while
    /// mining without a local node.
    reported_speed: Arc<Mutex<Option<f64>>>,
}

impl Runner {
    /// Says a line of the window's own among the miner's.
    pub fn say(&self, line: &str) {
        locked(&self.lines).push(line.to_string());
    }

    /// Starts the miner in `folder`, where its chain and its settings are.
    /// One that this window started and that still runs is not started
    /// beside.
    pub fn start(&self, program: &Path, folder: &Path, args: &[String]) -> Result<(), String> {
        let mut started = locked(&self.started);
        if let Some(running) = started.as_mut()
            && matches!(running.child.try_wait(), Ok(None))
        {
            return Err("The miner is running already.".to_string());
        }
        let mut command = Command::new(program);
        command
            .args(args)
            .current_dir(folder)
            // Nobody types to it: what it would ask, it is told on its
            // command line, and a question it still asks ends at once.
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        job::before_start(&mut command);
        let mut child = command
            .spawn()
            .map_err(|why| format!("{} could not be started: {why}", program.display()))?;
        *locked(&self.reported_speed) = None;
        let job = job::Job::holding(&child);
        for said in [
            child
                .stdout
                .take()
                .map(|out| Box::new(out) as Box<dyn Read + Send>),
            child
                .stderr
                .take()
                .map(|out| Box::new(out) as Box<dyn Read + Send>),
        ]
        .into_iter()
        .flatten()
        {
            let lines = Arc::clone(&self.lines);
            let speed = Arc::clone(&self.reported_speed);
            std::thread::spawn(move || {
                // A line that is not UTF-8 is shown as far as it can be.
                for line in BufReader::new(said).split(b'\n').map_while(Result::ok) {
                    let line = plain(&String::from_utf8_lossy(&line));
                    if !line.trim().is_empty() {
                        if let Some(hashes) = parse_reported_speed(&line) {
                            *locked(&speed) = Some(hashes);
                        } else if line.contains("Not connected to the ") {
                            *locked(&speed) = None;
                        }
                        locked(&lines).push(line);
                    }
                }
            });
        }
        *started = Some(Started { child, job });
        Ok(())
    }

    /// Whether the miner this window started is running. One that has
    /// ended by itself is said to have, once, with how it ended.
    pub fn running(&self) -> bool {
        let mut started = locked(&self.started);
        let Some(running) = started.as_mut() else {
            return false;
        };
        match running.child.try_wait() {
            Ok(None) => true,
            ended => {
                let how = match ended {
                    Ok(Some(status)) => status.to_string(),
                    _ => "it could not be asked how".to_string(),
                };
                *started = None;
                *locked(&self.reported_speed) = None;
                drop(started);
                self.say(&format!("The miner ended by itself ({how})."));
                false
            }
        }
    }

    /// Stops the miner this window started, and everything it started.
    /// Says whether there was one to stop.
    pub fn stop(&self) -> bool {
        let Some(mut running) = locked(&self.started).take() else {
            return false;
        };
        if matches!(running.child.try_wait(), Ok(None)) && job::ask_to_end(&running.child) {
            let asked = Instant::now();
            while asked.elapsed() < TIME_TO_END && matches!(running.child.try_wait(), Ok(None)) {
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        // Whatever is left: the miner if it did not end, and anything it
        // started that did not end with it.
        running.job.end();
        let _ = running.child.kill();
        let _ = running.child.wait();
        *locked(&self.reported_speed) = None;
        self.say("The miner was stopped.");
        true
    }

    /// The latest hashrate reported by `[POOL]` or `[NODE]` lines, if any.
    pub fn reported_speed(&self) -> Option<f64> {
        *locked(&self.reported_speed)
    }

    /// The miner's lines numbered `after` and later, and the number to ask
    /// with next time.
    pub fn lines_after(&self, after: u64) -> (u64, Vec<String>) {
        locked(&self.lines).after(after)
    }
}

impl Drop for Runner {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(windows)]
mod job {
    //! A job of the system's that holds the miner and what it starts.

    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command};

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::Console::{
        AttachConsole, CTRL_BREAK_EVENT, FreeConsole, GenerateConsoleCtrlEvent,
        SetConsoleCtrlHandler,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject,
    };
    use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW};

    /// The miner has a console of its own that is not shown, so that no
    /// black window opens beside this one, and is the first of a group of
    /// its own, so that it can be asked to end without this program being
    /// asked too.
    pub fn before_start(command: &mut Command) {
        command.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
    }

    pub struct Job(HANDLE);

    // The handle is the system's name for the job, good on any thread.
    unsafe impl Send for Job {}

    impl Job {
        /// A job that ends everything in it when it is let go of, with
        /// the miner put in it. What the miner starts afterwards is in it
        /// too. Where the system gives no job, the miner still runs, and
        /// is ended alone.
        pub fn holding(child: &Child) -> Job {
            // SAFETY: every pointer handed over is to a value that lives
            // through its call, and the handles are the system's own.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if job.is_null() {
                    return Job(job);
                }
                let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    (&raw const limits).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                );
                AssignProcessToJobObject(job, child.as_raw_handle() as HANDLE);
                Job(job)
            }
        }

        /// Ends everything in the job now.
        pub fn end(&self) {
            if !self.0.is_null() {
                // SAFETY: the handle is this job's, open until it is dropped.
                unsafe { TerminateJobObject(self.0, 1) };
            }
        }
    }

    impl Drop for Job {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: the handle is this job's, and is closed once.
                unsafe { CloseHandle(self.0) };
            }
        }
    }

    /// This program passes over what it sends the miner's console.
    unsafe extern "system" fn passed_over(_what: u32) -> i32 {
        1
    }

    /// Asks the miner to end, as Ctrl-Break asks a program in a terminal:
    /// the miner does what it has left to do and ends. Says whether it
    /// was asked. It cannot be while this program has a console of its
    /// own, as it has when it is run from a terminal to be tried: then
    /// the miner is ended without being asked.
    pub fn ask_to_end(child: &Child) -> bool {
        // SAFETY: the calls take plain numbers and a function that lives
        // as long as the program.
        unsafe {
            if AttachConsole(child.id()) == 0 {
                return false;
            }
            SetConsoleCtrlHandler(Some(passed_over), 1);
            let asked = GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, child.id()) != 0;
            FreeConsole();
            SetConsoleCtrlHandler(Some(passed_over), 0);
            asked
        }
    }
}

#[cfg(not(windows))]
mod job {
    //! Where the system has no jobs: the miner is ended alone. The window
    //! is built for Windows first; the other systems' turn comes with
    //! their package.

    use std::process::{Child, Command};

    pub fn before_start(_command: &mut Command) {}

    pub struct Job;

    impl Job {
        pub fn holding(_child: &Child) -> Job {
            Job
        }

        pub fn end(&self) {}
    }

    pub fn ask_to_end(_child: &Child) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDRESS: &str = "CVN_9444629fa0d3dcbb27dbbcbbebfd91f626984ca86cd1fbf0";

    /// What is asked for to mine alone, with nothing else chosen.
    fn alone(address: &str, threads: u32) -> Asked {
        Asked {
            address: address.to_string(),
            threads,
            ..Asked::default()
        }
    }

    #[test]
    fn the_miner_is_started_with_the_address_and_the_threads_asked_for() {
        let passed_on = vec!["--network".to_string(), "cvn_testnet".to_string()];
        assert_eq!(
            command_line(&passed_on, &alone(&format!("  {ADDRESS} "), 0)).unwrap(),
            ["--network", "cvn_testnet", "--miner-address", ADDRESS]
        );
        assert_eq!(
            command_line(&[], &alone(ADDRESS, 6)).unwrap(),
            ["--miner-address", ADDRESS, "--threads", "6"]
        );
    }

    #[test]
    fn an_address_that_is_none_is_refused_before_anything_is_started() {
        let nothing = command_line(&[], &alone("  ", 0)).unwrap_err();
        assert!(nothing.contains("Give the CVN address"), "{nothing}");
        // One letter of a real address changed: its check no longer holds.
        let mistyped = ADDRESS.replace("9444", "9445");
        let refused = command_line(&[], &alone(&mistyped, 0)).unwrap_err();
        assert!(refused.contains("is not a CVN address"), "{refused}");
        let too_many = command_line(&[], &alone(ADDRESS, MOST_THREADS + 1)).unwrap_err();
        assert!(too_many.contains("more than a machine has"), "{too_many}");
        // What the window sets is not also taken from its own start,
        // however it was written there.
        for taken in [
            vec!["--threads", "2"],
            vec!["--pool-mine", "pool.example"],
            vec!["--pool-mine=pool.example"],
            vec!["--node-mine", "node.example"],
            vec!["--node-mine=node.example"],
            vec!["--miner", "xmrig"],
            vec!["--xmrig-path=C:\\x\\xmrig.exe"],
        ] {
            let taken: Vec<String> = taken.into_iter().map(str::to_string).collect();
            let twice = command_line(&taken, &alone(ADDRESS, 0)).unwrap_err();
            assert!(twice.contains("which it sets itself"), "{twice}");
        }
    }

    #[test]
    fn mining_at_a_pool_is_asked_of_the_miner_with_the_pools_address() {
        let at = |pool: &str, miner: &str| Asked {
            pool: pool.to_string(),
            miner: miner.to_string(),
            ..alone(ADDRESS, 4)
        };
        // The address is joined to the option, so that nothing typed in
        // the field can be read as an option of its own.
        assert_eq!(
            command_line(&[], &at(" pool.example:18083 ", "")).unwrap(),
            [
                "--miner-address",
                ADDRESS,
                "--threads",
                "4",
                "--pool-mine=pool.example:18083"
            ]
        );
        assert!(command_line(&[], &at("173.199.93.189", "xmrig")).is_ok());
        assert!(command_line(&[], &at("[2001:db8::1]:18083", "")).is_ok());
        // Only the fast miner mines at a pool.
        let built_in = command_line(&[], &at("pool.example", "builtin")).unwrap_err();
        assert!(built_in.contains("Only the fast miner"), "{built_in}");
        // What is no address of a machine is refused in the window's words.
        for odd in [
            "--miner=builtin",
            "pool example",
            "http://pool.example",
            "a/b",
            "-x",
        ] {
            let refused = command_line(&[], &at(odd, "")).unwrap_err();
            assert!(
                refused.contains("is not a pool's address"),
                "{odd}: {refused}"
            );
        }
    }

    #[test]
    fn mining_through_a_trusted_node_is_asked_with_the_nodes_address() {
        let through = |node: &str, miner: &str| Asked {
            trusted_node: node.to_string(),
            miner: miner.to_string(),
            ..alone(ADDRESS, 4)
        };
        assert_eq!(
            command_line(&[], &through(" node.example:18083 ", "")).unwrap(),
            [
                "--miner-address",
                ADDRESS,
                "--threads",
                "4",
                "--node-mine=node.example:18083"
            ]
        );
        let built_in = command_line(&[], &through("node.example", "builtin")).unwrap_err();
        assert!(built_in.contains("Only the fast miner"), "{built_in}");
        let both = command_line(
            &[],
            &Asked {
                pool: "pool.example".to_string(),
                trusted_node: "node.example".to_string(),
                ..alone(ADDRESS, 0)
            },
        )
        .unwrap_err();
        assert!(both.contains("not both"), "{both}");
        for odd in ["--miner=builtin", "http://node.example", "a/b", "-x"] {
            let refused = command_line(&[], &through(odd, "")).unwrap_err();
            assert!(
                refused.contains("is not a trusted node's address"),
                "{odd}: {refused}"
            );
        }
    }

    #[test]
    fn running_a_pool_sets_pool_address_and_optional_fee() {
        let mut asked = Asked {
            run_pool: true,
            ..alone(ADDRESS, 0)
        };
        assert_eq!(command_line(&[], &asked).unwrap(), ["--pool", ADDRESS]);
        asked.pool_fee_percent = 2;
        assert_eq!(
            command_line(&[], &asked).unwrap(),
            ["--pool", ADDRESS, "--pool-fee", "2"]
        );
        asked.pool_fee_percent = 101;
        assert!(
            command_line(&[], &asked)
                .unwrap_err()
                .contains("from 0 to 100")
        );
        asked.pool_fee_percent = 0;
        asked.pool = "pool.example".to_string();
        assert!(
            command_line(&[], &asked)
                .unwrap_err()
                .contains("Choose one")
        );
    }

    #[test]
    fn the_miner_chosen_and_the_fast_miners_place_are_passed_on() {
        let with = |miner: &str, path: &str| Asked {
            miner: miner.to_string(),
            fast_miner_path: path.to_string(),
            ..alone(ADDRESS, 0)
        };
        let place = if cfg!(windows) {
            r"C:\cvn\xmrig-cvn\xmrig.exe"
        } else {
            "/opt/cvn/xmrig-cvn/xmrig"
        };
        // Nothing chosen: the miner chooses, as it does from a terminal.
        assert_eq!(
            command_line(&[], &with("", "")).unwrap(),
            ["--miner-address", ADDRESS]
        );
        assert_eq!(
            command_line(&[], &with("builtin", "")).unwrap(),
            ["--miner-address", ADDRESS, "--miner", "builtin"]
        );
        assert_eq!(
            command_line(&[], &with("xmrig", place)).unwrap(),
            [
                "--miner-address",
                ADDRESS,
                "--miner",
                "xmrig",
                &format!("--xmrig-path={place}")
            ]
        );
        // The built-in miner has no use for the fast miner's place.
        assert_eq!(
            command_line(&[], &with("builtin", place)).unwrap(),
            ["--miner-address", ADDRESS, "--miner", "builtin"]
        );
        let unknown = command_line(&[], &with("gpu", "")).unwrap_err();
        assert!(unknown.contains("is not a miner"), "{unknown}");
        // A place is the whole path of a file on this machine.
        for odd in ["xmrig.exe", "--threads=99", "..\\xmrig.exe"] {
            let refused = command_line(&[], &with("xmrig", odd)).unwrap_err();
            assert!(refused.contains("the whole path"), "{odd}: {refused}");
        }
    }

    #[test]
    fn a_line_is_shown_without_a_terminals_colour_codes() {
        assert_eq!(
            plain("\u{1b}[92m [SUCCESS] Block #7\u{1b}[0m\r"),
            " [SUCCESS] Block #7"
        );
        assert_eq!(plain("no codes"), "no codes");
        // A code that never ends takes the rest of the line with it.
        assert_eq!(plain("kept\u{1b}[38;5"), "kept");
    }

    #[test]
    fn reported_speed_is_parsed_from_pool_and_node_lines() {
        assert_eq!(
            parse_reported_speed("2027/01/02 09:31:26 ⛏️ [POOL] 16.85 kH/s · Accepted Shares 21"),
            Some(16_850.0)
        );
        assert_eq!(
            parse_reported_speed("2027/01/02 09:31:26 ⛏️ [NODE] 1234 H/s · Accepted 1"),
            Some(1_234.0)
        );
        assert_eq!(
            parse_reported_speed("[POOL] 1.50 MH/s · Accepted Shares 3"),
            Some(1_500_000.0)
        );
        assert_eq!(
            parse_reported_speed("2027/01/02 09:28:02 ⛏️ [POOL] Connected to the pool."),
            None
        );
        assert_eq!(parse_reported_speed("unrelated line"), None);
    }

    #[test]
    fn the_screen_is_given_the_lines_it_has_not_had() {
        let mut lines = Lines::default();
        assert_eq!(lines.after(0), (0, vec![]));
        for number in 0..3 {
            lines.push(format!("line {number}"));
        }
        assert_eq!(
            lines.after(0),
            (3, vec!["line 0".into(), "line 1".into(), "line 2".into()])
        );
        assert_eq!(lines.after(2), (3, vec!["line 2".to_string()]));
        assert_eq!(lines.after(3), (3, vec![]));
        // Asked with a number past the end, as after this program began
        // anew: nothing, and the number to ask with.
        assert_eq!(lines.after(99), (3, vec![]));
        // More lines than are kept: the oldest go, the numbers go on.
        for number in 3..(LINES_KEPT as u64 + 10) {
            lines.push(format!("line {number}"));
        }
        let (next, kept) = lines.after(0);
        assert_eq!(next, LINES_KEPT as u64 + 10);
        assert_eq!(kept.len(), LINES_KEPT);
        assert_eq!(kept[0], "line 10");
    }

    #[test]
    fn the_miner_is_looked_for_beside_the_window_first() {
        let beside = tempfile::tempdir().unwrap();
        let started_in = tempfile::tempdir().unwrap();
        assert_eq!(find_miner(beside.path(), started_in.path()), None);
        let built = started_in.path().join("target").join("release");
        std::fs::create_dir_all(&built).unwrap();
        std::fs::write(built.join(program_name()), b"").unwrap();
        assert_eq!(
            find_miner(beside.path(), started_in.path()),
            Some(built.join(program_name()))
        );
        std::fs::write(beside.path().join(program_name()), b"").unwrap();
        assert_eq!(
            find_miner(beside.path(), started_in.path()),
            Some(beside.path().join(program_name()))
        );
    }

    /// Waits for something to be so, for as long as a slow machine needs.
    #[cfg(windows)]
    fn until(what: &str, mut so: impl FnMut() -> bool) {
        let began = Instant::now();
        while !so() {
            assert!(began.elapsed() < Duration::from_secs(30), "never: {what}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Whether a process with this number is running.
    #[cfg(windows)]
    fn is_running(pid: &str) -> bool {
        let listed = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .output()
            .expect("tasklist");
        String::from_utf8_lossy(&listed.stdout).contains(&format!("\"{pid}\""))
    }

    /// The stand-in for the miner is the system's own command program,
    /// which says two lines and then starts a program of its own that
    /// would run for minutes: as the miner starts the fast miner.
    #[cfg(windows)]
    #[test]
    fn a_started_program_is_heard_and_stopped_with_everything_it_started() {
        let folder = tempfile::tempdir().unwrap();
        let runner = Runner::default();
        let args: Vec<String> = [
            "/C",
            "echo first line& echo second line 1>&2& ping -n 300 127.0.0.1 >nul",
        ]
        .map(str::to_string)
        .into();
        let program = PathBuf::from(std::env::var("ComSpec").unwrap_or("cmd.exe".to_string()));
        runner.start(&program, folder.path(), &args).unwrap();
        assert!(runner.running());
        // One at a time.
        let beside = runner.start(&program, folder.path(), &args).unwrap_err();
        assert_eq!(beside, "The miner is running already.");
        // What it says is heard, from both of the places it says things.
        until("both lines", || runner.lines_after(0).1.len() == 2);
        let mut heard = runner.lines_after(0).1;
        heard.sort();
        assert_eq!(heard, ["first line", "second line "]);

        // The program it started, found by asking the system whose it is.
        let ours = locked(&runner.started).as_ref().unwrap().child.id();
        let mut started_by_it = String::new();
        until("the program it started", || {
            let asked = Command::new("powershell")
                .args([
                    "-NoProfile",
                    "-Command",
                    &format!(
                        "(Get-CimInstance Win32_Process -Filter \"ParentProcessId={ours} AND Name='PING.EXE'\").ProcessId"
                    ),
                ])
                .output()
                .expect("powershell");
            started_by_it = String::from_utf8_lossy(&asked.stdout).trim().to_string();
            !started_by_it.is_empty()
        });
        assert!(is_running(&started_by_it), "{started_by_it} runs");

        assert!(runner.stop());
        assert!(!runner.running());
        until("the program it started to be gone", || {
            !is_running(&started_by_it)
        });
        assert!(!is_running(&ours.to_string()));
        assert_eq!(
            runner.lines_after(2).1,
            ["The miner was stopped."],
            "the window says so among the lines"
        );
        // Nothing left to stop.
        assert!(!runner.stop());
    }

    #[cfg(windows)]
    #[test]
    fn a_program_that_ends_by_itself_is_said_to_have_ended() {
        let folder = tempfile::tempdir().unwrap();
        let runner = Runner::default();
        let program = PathBuf::from(std::env::var("ComSpec").unwrap_or("cmd.exe".to_string()));
        let args: Vec<String> = ["/C", "echo refused& exit 3"].map(str::to_string).into();
        runner.start(&program, folder.path(), &args).unwrap();
        until("it to end", || !runner.running());
        until("its line", || runner.lines_after(0).1.len() == 2);
        let mut heard = runner.lines_after(0).1;
        heard.sort();
        assert_eq!(heard[1], "refused");
        assert!(
            heard[0].starts_with("The miner ended by itself (") && heard[0].contains('3'),
            "{heard:?}"
        );
        // It can be started again.
        runner.start(&program, folder.path(), &args).unwrap();
    }

    #[test]
    fn a_program_that_is_not_there_is_said_not_to_start() {
        let folder = tempfile::tempdir().unwrap();
        let runner = Runner::default();
        let missing = folder.path().join(program_name());
        let why = runner.start(&missing, folder.path(), &[]).unwrap_err();
        assert!(why.contains("could not be started"), "{why}");
        assert!(!runner.running());
    }
}
