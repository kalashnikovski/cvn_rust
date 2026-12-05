//! Three things asked of the machine: whether a person is watching what is
//! printed, how many processors there are to mine with, and, on Windows,
//! that the console show colours.

use std::io::IsTerminal;

/// Whether a person is watching what is printed there: whether it goes to
/// a terminal.
///
/// Go: `stdoutIsTerminal` asks whether it goes to a character device. The
/// place where output is thrown away (`NUL`, `/dev/null`) is one, so a
/// node started with its output thrown away drew its window into nothing;
/// the pipe a Git Bash window reads through is none, so no window was
/// drawn there. That is mended here, with Rust's own answer (number 106 in
/// `PARITY.md`).
pub fn a_person_is_watching(printed_to: &impl IsTerminal) -> bool {
    printed_to.is_terminal()
}

/// On Windows, has the console that is printed to take the codes for
/// colours as colours, and says whether it now does. Nothing is changed,
/// and no harm done, where what is printed does not go to a console.
///
/// Go: the program makes a call at its start that is meant to do this and
/// names the wrong handle (11 where -11 is meant), so it does nothing.
/// That is mended here (number 102 in `PARITY.md`).
#[cfg(windows)]
pub fn switch_colours_on(printed_to: &impl std::os::windows::io::AsRawHandle) -> bool {
    use windows_sys::Win32::System::Console::{
        ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, SetConsoleMode,
    };
    let console = printed_to.as_raw_handle();
    let mut mode = 0;
    // SAFETY: the number written to is this function's own. The system
    // refuses both calls for a handle that is no console, or is not open,
    // and then nothing is changed.
    unsafe {
        GetConsoleMode(console, &mut mode) != 0
            && SetConsoleMode(console, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0
    }
}

/// Elsewhere a terminal takes the codes for colours as it is.
#[cfg(not(windows))]
pub fn switch_colours_on<T>(_printed_to: &T) -> bool {
    false
}

/// Stops the console showing what is typed, for a private key or a
/// password (Go: `hideTyping`). It gives what puts the console back as it
/// was, and whether it could hide anything: input that is not a console (a
/// pipe, a file) has nothing to switch off.
#[cfg(windows)]
pub fn hide_typing() -> (Box<dyn FnOnce()>, bool) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Console::{ENABLE_ECHO_INPUT, GetConsoleMode, SetConsoleMode};
    let console = std::io::stdin().as_raw_handle();
    let mut mode = 0;
    // SAFETY: the number written to is this function's own. The system
    // refuses both calls for a handle that is no console, or is not open,
    // and then nothing is changed.
    let hidden = unsafe {
        GetConsoleMode(console, &mut mode) != 0
            && SetConsoleMode(console, mode & !ENABLE_ECHO_INPUT) != 0
    };
    if !hidden {
        return (Box::new(|| {}), false);
    }
    let put_back = move || {
        // SAFETY: the handle is the one the system gave this program for
        // what is typed, and the mode is the one the console had.
        unsafe { SetConsoleMode(console, mode) };
    };
    (Box::new(put_back), true)
}

/// Stops the terminal showing what is typed, for a private key or a
/// password (Go: `hideTyping`). It gives what puts the terminal back as it
/// was, and whether it could hide anything.
#[cfg(not(windows))]
pub fn hide_typing() -> (Box<dyn FnOnce()>, bool) {
    use std::process::{Command, Stdio};
    let stty = |how: &str| {
        Command::new("stty")
            .arg(how)
            .stdin(Stdio::inherit())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|ended| ended.success())
    };
    if !stty("-echo") {
        return (Box::new(|| {}), false);
    }
    let put_back = move || {
        stty("echo");
    };
    (Box::new(put_back), true)
}

/// What Rust's own library counts. It also looks at the share of processor
/// time a container is limited to.
fn cores_as_rust_counts() -> usize {
    std::thread::available_parallelism().map_or(1, |cores| cores.get())
}

/// How many processors this program is allowed to run on (Go:
/// `runtime.NumCPU()`).
///
/// On Windows, Rust's own count does not look at that; if it cannot be
/// learned, the processors the machine has.
#[cfg(windows)]
fn cores_allowed() -> usize {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessAffinityMask};
    let (mut allowed, mut of_the_machine) = (0usize, 0usize);
    // SAFETY: the two numbers written to are this function's own, and the
    // handle is the one the system gives every program for itself.
    let learned =
        unsafe { GetProcessAffinityMask(GetCurrentProcess(), &mut allowed, &mut of_the_machine) };
    if learned != 0 && allowed != 0 {
        return allowed.count_ones() as usize;
    }
    cores_as_rust_counts()
}

/// On Linux, one if it cannot be learned.
#[cfg(target_os = "linux")]
fn cores_allowed() -> usize {
    // Room for 65,536 processors, as in Go's runtime.
    let mut allowed = [0u64; 1024];
    // SAFETY: the list written to is this function's own, and its true
    // size in bytes is given.
    let failed = unsafe {
        libc::sched_getaffinity(
            0,
            std::mem::size_of_val(&allowed),
            allowed.as_mut_ptr().cast(),
        )
    };
    let count: u32 = allowed.iter().map(|part| part.count_ones()).sum();
    if failed != 0 || count == 0 {
        return 1;
    }
    count as usize
}

#[cfg(not(any(windows, target_os = "linux")))]
fn cores_allowed() -> usize {
    cores_as_rust_counts()
}

/// The fewer of the processors a program is allowed and those Rust's own
/// library counts, and never fewer than one.
fn fewer_of(allowed: usize, as_rust_counts: usize) -> usize {
    allowed.min(as_rust_counts).max(1)
}

/// How many processors there are to mine with.
///
/// Go: those the program is allowed to run on, as Go's runtime counts
/// them. The share of processor time a container is limited to is not
/// looked at, so a node in a container given two processors' time on a
/// machine with sixteen mines with sixteen threads. That is mended here:
/// it is the fewer of that count and Rust's own, which does look at the
/// share (number 108 in `PARITY.md`).
pub fn cores() -> usize {
    fewer_of(cores_allowed(), cores_as_rust_counts())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One end of a pipe as a file, which is what can be asked whether it
    /// is a terminal.
    fn as_file(end: std::io::PipeWriter) -> std::fs::File {
        #[cfg(windows)]
        let owned = std::os::windows::io::OwnedHandle::from(end);
        #[cfg(unix)]
        let owned = std::os::fd::OwnedFd::from(end);
        std::fs::File::from(owned)
    }

    fn thrown_away() -> std::fs::File {
        let nowhere = if cfg!(windows) { "NUL" } else { "/dev/null" };
        std::fs::OpenOptions::new()
            .write(true)
            .open(nowhere)
            .expect("the place where output is thrown away")
    }

    fn a_file_of_the_test(name: &str) -> (std::path::PathBuf, std::fs::File) {
        let path = std::env::temp_dir().join(format!("cvn_miner_{name}_{}", std::process::id()));
        let file = std::fs::File::create(&path).expect("a file");
        (path, file)
    }

    // The Go program's answer for the first of these is "a screen": number
    // 106 in `PARITY.md`.
    #[test]
    fn nobody_watches_output_that_is_thrown_away_or_goes_to_a_file_or_a_pipe() {
        assert!(!a_person_is_watching(&thrown_away()));

        let (path, file) = a_file_of_the_test("watching");
        assert!(!a_person_is_watching(&file));
        drop(file);
        let _ = std::fs::remove_file(&path);

        let (_reader, writer) = std::io::pipe().expect("a pipe");
        assert!(!a_person_is_watching(&as_file(writer)));
    }

    // Number 102 in `PARITY.md`. A test has no console to print to, so
    // this holds only that the call changes nothing, and does no harm,
    // where there is none.
    #[test]
    fn switching_colours_on_does_nothing_where_output_is_no_console() {
        assert!(!switch_colours_on(&thrown_away()));

        let (path, mut file) = a_file_of_the_test("colours");
        assert!(!switch_colours_on(&file));
        // The file can still be written to, and holds what was written.
        std::io::Write::write_all(&mut file, b"as before").expect("the file is still open");
        drop(file);
        assert_eq!(std::fs::read(&path).expect("the file"), b"as before");
        let _ = std::fs::remove_file(&path);

        let (mut reader, writer) = std::io::pipe().expect("a pipe");
        let mut writer = as_file(writer);
        assert!(!switch_colours_on(&writer));
        std::io::Write::write_all(&mut writer, b"as before").expect("the pipe is still open");
        drop(writer);
        let mut read = Vec::new();
        std::io::Read::read_to_end(&mut reader, &mut read).expect("the pipe");
        assert_eq!(read, b"as before");
    }

    // Number 108 in `PARITY.md`: a container given two processors' time on
    // a machine with sixteen.
    #[test]
    fn the_processors_mined_with_are_the_fewer_of_those_allowed_and_those_rust_counts() {
        assert_eq!(fewer_of(16, 2), 2);
        assert_eq!(fewer_of(2, 16), 2);
        assert_eq!(fewer_of(4, 4), 4);
        // Never none, whatever the system says.
        assert_eq!(fewer_of(0, 0), 1);

        let counted = cores();
        assert!(counted >= 1);
        assert_eq!(counted, fewer_of(cores_allowed(), cores_as_rust_counts()));
        // A program may be allowed fewer than the machine has, never more.
        assert!(counted <= cores_as_rust_counts());
        assert!(counted <= cores_allowed());
    }
}
