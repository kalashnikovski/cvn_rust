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

/// While typing is hidden on Windows: this mark, and with it the mode the
/// console had before. Nought otherwise.
#[cfg(windows)]
static CONSOLE_TO_PUT_BACK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(windows)]
const TYPING_IS_HIDDEN: u64 = 1 << 32;

/// What Windows has this program do at Ctrl-C, Ctrl-Break and when its
/// console is closed: if typing is hidden, the console is put back as it
/// was. The program then ends as it would have.
#[cfg(windows)]
unsafe extern "system" fn show_typing_again(_kind: u32) -> i32 {
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_INPUT_HANDLE, SetConsoleMode};
    let was = CONSOLE_TO_PUT_BACK.swap(0, Ordering::SeqCst);
    if was & TYPING_IS_HIDDEN != 0 {
        // SAFETY: the handle is the one the system gives this program for
        // what is typed, and the mode is the one the console had.
        unsafe { SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), was as u32) };
    }
    // Not dealt with: the system goes on to end the program.
    0
}

/// Stops the console showing what is typed, for a private key or a
/// password (Go: `hideTyping`). It gives what puts the console back as it
/// was, and whether it could hide anything: input that is not a console (a
/// pipe, a file) has nothing to switch off.
///
/// Go: a program ended with Ctrl-C at the prompt leaves the console
/// showing nothing that is typed. Here the console is put back then too
/// (the second outside review, part 4, F-08; see `PARITY.md`).
#[cfg(windows)]
pub fn hide_typing() -> (Box<dyn FnOnce()>, bool) {
    use std::os::windows::io::AsRawHandle;
    use std::sync::Once;
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::System::Console::{
        ENABLE_ECHO_INPUT, GetConsoleMode, SetConsoleCtrlHandler, SetConsoleMode,
    };
    static WATCHED: Once = Once::new();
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
    CONSOLE_TO_PUT_BACK.store(TYPING_IS_HIDDEN | u64::from(mode), Ordering::SeqCst);
    // SAFETY: the function named is this program's own and stays for as
    // long as the program runs.
    WATCHED.call_once(|| unsafe {
        SetConsoleCtrlHandler(Some(show_typing_again), 1);
    });
    let put_back = move || {
        CONSOLE_TO_PUT_BACK.store(0, Ordering::SeqCst);
        // SAFETY: the handle is the one the system gave this program for
        // what is typed, and the mode is the one the console had.
        unsafe { SetConsoleMode(console, mode) };
    };
    (Box::new(put_back), true)
}

/// On Linux: whether typing is hidden at this moment.
#[cfg(target_os = "linux")]
static TYPING_HIDDEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What Linux has this program do when it is told to end (Ctrl-C, another
/// program's word, or its terminal closed): if typing is hidden, the
/// terminal is told to show it again. The program then ends as it would
/// have, unless its end waits for something (`tell_of_the_end`): then the
/// word is written down for the thread that sees to that, which ends the
/// program in a moment. A second word ends it at once. Nothing is done here
/// that may not be done in the middle of anything else.
#[cfg(target_os = "linux")]
extern "C" fn at_the_word_to_end(told: libc::c_int) {
    use std::sync::atomic::Ordering;
    if TYPING_HIDDEN.swap(false, Ordering::SeqCst) {
        // SAFETY: the settings are read into a place of this function's
        // own and written back with one thing changed; the system refuses
        // both calls where what is typed comes from no terminal.
        unsafe {
            let mut terminal: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(0, &mut terminal) == 0 {
                terminal.c_lflag |= libc::ECHO;
                libc::tcsetattr(0, libc::TCSANOW, &terminal);
            }
        }
    }
    if THE_END_IS_WATCHED.load(Ordering::SeqCst)
        && TOLD_TO_END_WITH
            .compare_exchange(0, told, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    {
        return;
    }
    // SAFETY: the system is told to do what it does of itself, and the
    // program is told the same again.
    unsafe {
        libc::signal(told, libc::SIG_DFL);
        libc::raise(told);
    }
}

/// Stops the terminal showing what is typed, for a private key or a
/// password (Go: `hideTyping`). It gives what puts the terminal back as it
/// was, and whether it could hide anything.
///
/// Go: a program ended with Ctrl-C at the prompt leaves the terminal
/// showing nothing that is typed. On Linux the terminal is put back then
/// too (the second outside review, part 4, F-08; see `PARITY.md`).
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
    #[cfg(target_os = "linux")]
    {
        use std::sync::atomic::Ordering;
        TYPING_HIDDEN.store(true, Ordering::SeqCst);
        heed_the_word_to_end();
    }
    let put_back = move || {
        #[cfg(target_os = "linux")]
        TYPING_HIDDEN.store(false, std::sync::atomic::Ordering::SeqCst);
        stty("echo");
    };
    (Box::new(put_back), true)
}

/// How long the end of the program waits for what is to be done first.
/// Windows ends a program whose window is closed after five seconds,
/// whatever it is doing.
#[cfg_attr(not(any(test, windows, target_os = "linux")), allow(dead_code))]
const THE_END_WAITS: std::time::Duration = std::time::Duration::from_millis(4500);

/// Has the word to end passed on to `ending`, and the program end only
/// when what was to be done first is done, or was waited for long enough.
/// It then ends as it would have.
///
/// The Go program has nothing to do at its end, and is ended by the system
/// in the middle of whatever it is doing. This one is, too, until this is
/// asked for (`PORTING.md`, follow-up 19).
#[cfg(windows)]
pub fn tell_of_the_end(ending: std::sync::Arc<cvn_node::start::ending::Ending>) {
    use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
    if ENDING.set(ending).is_ok() {
        // SAFETY: the function named is this program's own and stays for
        // as long as the program runs.
        unsafe { SetConsoleCtrlHandler(Some(do_what_is_left_to_do), 1) };
    }
}

/// What is told when the program is told to end.
#[cfg(any(windows, target_os = "linux"))]
static ENDING: std::sync::OnceLock<std::sync::Arc<cvn_node::start::ending::Ending>> =
    std::sync::OnceLock::new();

/// What Windows has this program do when it is told to end (Ctrl-C, a
/// closed window, a user who logs off). Windows runs it on a thread of its
/// own, beside everything else, so it may wait.
#[cfg(windows)]
unsafe extern "system" fn do_what_is_left_to_do(_kind: u32) -> i32 {
    if let Some(ending) = ENDING.get() {
        ending.tell();
        ending.wait_for_the_work(THE_END_WAITS);
    }
    // Not dealt with: the system goes on to end the program.
    0
}

/// On Linux: whether the end waits for anything, and the word the program
/// was told to end with, or nought while it was told nothing.
#[cfg(target_os = "linux")]
static THE_END_IS_WATCHED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);
#[cfg(target_os = "linux")]
static TOLD_TO_END_WITH: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// Has Linux call `at_the_word_to_end` when the program is told to end: by
/// Ctrl-C, by another program's word, or by the closing of the terminal it
/// runs in.
///
/// The last, the hangup, was not listened for, and a node whose terminal
/// was closed ended at once and left its ports passed to the machine (the
/// third round of outside review, part R13, N-07 (e)). A program started to
/// pay the hangup no heed (`nohup`) goes on paying it none, as it did.
#[cfg(target_os = "linux")]
fn heed_the_word_to_end() {
    static HEEDED: std::sync::Once = std::sync::Once::new();
    let at_the_word = at_the_word_to_end as extern "C" fn(libc::c_int) as libc::sighandler_t;
    // SAFETY: the function named is this program's own and stays for as
    // long as the program runs, and what the system did before is put back
    // just as it was given.
    HEEDED.call_once(|| unsafe {
        libc::signal(libc::SIGINT, at_the_word);
        libc::signal(libc::SIGTERM, at_the_word);
        if libc::signal(libc::SIGHUP, at_the_word) == libc::SIG_IGN {
            libc::signal(libc::SIGHUP, libc::SIG_IGN);
        }
    });
}

/// On Linux what is done at the word may do next to nothing, so it only
/// writes the word down. A thread that looks ten times a second passes it
/// on, waits for what is to be done first, and then has the system end the
/// program as the word would have.
#[cfg(target_os = "linux")]
pub fn tell_of_the_end(ending: std::sync::Arc<cvn_node::start::ending::Ending>) {
    use std::sync::atomic::Ordering;
    if ENDING.set(ending).is_err() {
        return;
    }
    let watching = std::thread::Builder::new()
        .name("the end".to_string())
        .spawn(|| {
            let told = loop {
                std::thread::sleep(std::time::Duration::from_millis(100));
                let told = TOLD_TO_END_WITH.load(Ordering::SeqCst);
                if told != 0 {
                    break told;
                }
            };
            if let Some(ending) = ENDING.get() {
                ending.tell();
                ending.wait_for_the_work(THE_END_WAITS);
            }
            // SAFETY: the system is told to do what it does of itself, and
            // the program is told the same again.
            unsafe {
                libc::signal(told, libc::SIG_DFL);
                libc::raise(told);
            }
            // Not come to: the word ends the program.
            std::process::exit(128 + told);
        });
    // With nobody to pass the word on, the program ends at once as before.
    if watching.is_ok() {
        THE_END_IS_WATCHED.store(true, Ordering::SeqCst);
        heed_the_word_to_end();
    }
}

/// Has the end be told after a fault that ends the program, and waits for
/// what is to be done first as long as at any other end, and no longer.
/// Nothing is waited for where the end waits for nothing.
///
/// A fault ended the program at once, with 2 as a Go program's does, and a
/// node whose router forwarded its ports left them passed to the machine:
/// for good, where the router grants only mappings that never run out (the
/// third round of outside review, part R13, N-07 (f)). Nothing here can
/// fall over in its turn: the word is two plain values under a lock that a
/// fault cannot leave unusable, and the wait has an end.
#[cfg(any(windows, target_os = "linux"))]
pub fn tell_of_the_end_after_a_fault() {
    if let Some(ending) = ENDING.get() {
        ending.tell();
        ending.wait_for_the_work(THE_END_WAITS);
    }
}

/// Elsewhere a fault ends the program at once, as it always did.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn tell_of_the_end_after_a_fault() {}

/// Elsewhere the program ends as it always did. The Linux code could serve
/// macOS and the BSDs too, but it needs the `libc` crate, which this
/// program takes on Linux alone, and no release is built for them (the
/// third round of outside review, part R13, N-07 (e), left there).
#[cfg(not(any(windows, target_os = "linux")))]
pub fn tell_of_the_end(_ending: std::sync::Arc<cvn_node::start::ending::Ending>) {}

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

// ---------------------------------------------------------------------------
// A worker tied to one processor thread
// ---------------------------------------------------------------------------

/// Ties the thread that calls it to the processor thread of this number,
/// and says whether it did (Go: `setCurrentThreadCPU`). A machine with
/// more than 64 processor threads is left alone on Windows, which splits
/// those into groups this call does not reach.
#[cfg(windows)]
pub fn tie_this_thread_to(processor: usize) -> bool {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadAffinityMask};
    if processor >= 64 {
        return false;
    }
    // SAFETY: the call takes a handle and a number and keeps neither; the
    // handle is the one the system gives for the calling thread.
    unsafe { SetThreadAffinityMask(GetCurrentThread(), 1usize << processor) != 0 }
}

#[cfg(target_os = "linux")]
pub fn tie_this_thread_to(processor: usize) -> bool {
    if processor >= libc::CPU_SETSIZE as usize {
        return false;
    }
    // SAFETY: a set of processors is plain bits, for which all noughts is
    // a set of none; the number is inside the set (looked at above); and
    // the system reads the set for its true size and keeps nothing.
    unsafe {
        let mut only: libc::cpu_set_t = std::mem::zeroed();
        libc::CPU_SET(processor, &mut only);
        libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), &only) == 0
    }
}

/// Elsewhere a thread is left where the system puts it.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn tie_this_thread_to(_processor: usize) -> bool {
    false
}

// ---------------------------------------------------------------------------
// Memory in large pages
// ---------------------------------------------------------------------------

/// Memory the system gave in large pages, for the items of a mining table.
/// It is given back when this is let go of.
#[cfg(any(windows, target_os = "linux"))]
struct LargePages {
    at: std::ptr::NonNull<[u64; 8]>,
    items: usize,
    /// How many bytes the system gave: the items' bytes, made up to whole
    /// large pages.
    #[cfg_attr(windows, allow(dead_code))]
    bytes: usize,
}

// SAFETY: the memory is this value's alone from the moment the system
// gives it until it is given back, and nothing about it belongs to the
// thread that asked. It is reached only through `&self` and `&mut self`,
// so the usual rules keep readers and a writer apart.
#[cfg(any(windows, target_os = "linux"))]
unsafe impl Send for LargePages {}
#[cfg(any(windows, target_os = "linux"))]
unsafe impl Sync for LargePages {}

#[cfg(any(windows, target_os = "linux"))]
impl cvn_randomx::Memory for LargePages {
    fn items(&self) -> &[[u64; 8]] {
        // SAFETY: `at` is where the system gave `bytes` bytes of memory
        // that can be read and written, all noughts to begin with (any
        // bits are a number), on a page's boundary; `items` of 64 bytes
        // each are no more than `bytes` (`large_memory` saw to that); and
        // the memory lives as long as `self`.
        unsafe { std::slice::from_raw_parts(self.at.as_ptr(), self.items) }
    }

    fn items_mut(&mut self) -> &mut [[u64; 8]] {
        // SAFETY: as above, and `&mut self` says nobody else is reading.
        unsafe { std::slice::from_raw_parts_mut(self.at.as_ptr(), self.items) }
    }
}

#[cfg(any(windows, target_os = "linux"))]
impl cvn_randomx::Working for LargePages {
    fn bytes(&mut self) -> &mut [u8] {
        // SAFETY: the same memory as in `items` above, seen as its bytes:
        // 64 for each item, which are no more than the system gave, and
        // any bits are a byte. `&mut self` says nobody else is reading.
        unsafe { std::slice::from_raw_parts_mut(self.at.as_ptr().cast::<u8>(), self.items * 64) }
    }
}

#[cfg(any(windows, target_os = "linux"))]
impl Drop for LargePages {
    fn drop(&mut self) {
        // SAFETY: the memory is given back once, to the system that gave
        // it, by the address it gave; nothing borrowed from `self` is left
        // when it is dropped.
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};
            VirtualFree(self.at.as_ptr().cast(), 0, MEM_RELEASE);
        }
        #[cfg(target_os = "linux")]
        unsafe {
            libc::munmap(self.at.as_ptr().cast(), self.bytes);
        }
    }
}

/// Switches on, for this program, the right to lock pages in memory, if
/// the account has it. Windows gives large pages to no program that has
/// not. An account is given the right by an administrator ("Lock pages in
/// memory" in the Local Security Policy), and has it from its next
/// signing in; nothing here gives it. Whether it worked shows when the
/// memory is asked for (Go: `enableLockMemoryPrivilege`).
#[cfg(windows)]
fn switch_on_the_right_to_lock_pages() {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, LUID};
    use windows_sys::Win32::Security::{
        AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED,
        TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
    };
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    let name: Vec<u16> = "SeLockMemoryPrivilege\0".encode_utf16().collect();
    let mut token: HANDLE = std::ptr::null_mut();
    let mut right = LUID {
        LowPart: 0,
        HighPart: 0,
    };
    // SAFETY: everything written to is this function's own; the name ends
    // in a nought as the system asks; and the token is closed once, only
    // if it was opened.
    unsafe {
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        ) == 0
        {
            return;
        }
        if LookupPrivilegeValueW(std::ptr::null(), name.as_ptr(), &mut right) != 0 {
            let asked = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES {
                    Luid: right,
                    Attributes: SE_PRIVILEGE_ENABLED,
                }],
            };
            AdjustTokenPrivileges(
                token,
                0,
                &asked,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            );
        }
        CloseHandle(token);
    }
}

/// Memory in large pages for this many items of a mining table, all
/// noughts, or nothing where the system does not give it (Go:
/// `LargePageAllocator.AllocMemory`). The processor keeps a short list of
/// where pages are; a table of 2 GiB is half a million ordinary pages and
/// a thousand large ones, and only the thousand fit the list.
#[cfg(windows)]
pub fn large_memory(items: usize) -> Option<Box<dyn cvn_randomx::Memory>> {
    Some(Box::new(large_pages(items)?))
}

#[cfg(windows)]
fn large_pages(items: usize) -> Option<LargePages> {
    use windows_sys::Win32::System::Memory::{
        GetLargePageMinimum, MEM_COMMIT, MEM_LARGE_PAGES, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc,
    };
    static ASKED: std::sync::Once = std::sync::Once::new();
    ASKED.call_once(switch_on_the_right_to_lock_pages);
    // SAFETY: the call takes nothing and gives a number.
    let page = unsafe { GetLargePageMinimum() };
    let wanted = items.checked_mul(64)?;
    if page == 0 || wanted == 0 {
        return None;
    }
    // Large pages are given whole.
    let bytes = wanted.checked_next_multiple_of(page)?;
    // SAFETY: the system is asked for new memory anywhere it likes; no
    // memory of the program's is named.
    let at = unsafe {
        VirtualAlloc(
            std::ptr::null(),
            bytes,
            MEM_COMMIT | MEM_RESERVE | MEM_LARGE_PAGES,
            PAGE_READWRITE,
        )
    };
    let at = std::ptr::NonNull::new(at.cast::<[u64; 8]>())?;
    Some(LargePages { at, items, bytes })
}

/// On Linux large pages are given only where some were set aside (Go: the
/// same call, with the same flags).
#[cfg(target_os = "linux")]
pub fn large_memory(items: usize) -> Option<Box<dyn cvn_randomx::Memory>> {
    Some(Box::new(large_pages(items)?))
}

#[cfg(target_os = "linux")]
fn large_pages(items: usize) -> Option<LargePages> {
    /// The usual size of a large page, which a length asked for must be
    /// whole numbers of.
    const LARGE_PAGE: usize = 2 << 20;
    let wanted = items.checked_mul(64)?;
    if wanted == 0 {
        return None;
    }
    let bytes = wanted.checked_next_multiple_of(LARGE_PAGE)?;
    // SAFETY: the system is asked for new memory anywhere it likes,
    // belonging to no file; no memory of the program's is named.
    let at = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            bytes,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_HUGETLB | libc::MAP_POPULATE,
            -1,
            0,
        )
    };
    if at == libc::MAP_FAILED {
        return None;
    }
    let at = std::ptr::NonNull::new(at.cast::<[u64; 8]>())?;
    Some(LargePages { at, items, bytes })
}

/// Elsewhere there is none to be had.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn large_memory(_items: usize) -> Option<Box<dyn cvn_randomx::Memory>> {
    None
}

/// Memory of so many bytes in large pages, all noughts, for the 2 MiB a
/// mining thread hashes in, or nothing where the system does not give it
/// or the bytes are not whole runs of 64 (Go: the same allocator, asked by
/// `NewVM` when the dataset got large pages).
#[cfg(any(windows, target_os = "linux"))]
pub fn large_working_memory(bytes: usize) -> Option<Box<dyn cvn_randomx::Working>> {
    if !bytes.is_multiple_of(64) {
        return None;
    }
    Some(Box::new(large_pages(bytes / 64)?))
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn large_working_memory(_bytes: usize) -> Option<Box<dyn cvn_randomx::Working>> {
    None
}

// ---------------------------------------------------------------------------
// Memory the processor may run
// ---------------------------------------------------------------------------

/// Memory the system gave for a mining thread's programs, written out as
/// the processor's own code, to be run in, seen at two places: at one it
/// can be written and not run, at the other run and not written. No place
/// in the program is ever both. A program is written at the first and run
/// at the second, and the system is asked nothing in between, which is
/// what makes this the quicker kind (see [`RunnableMemory`] for the other).
/// Both sights of it are given back when this is let go of.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
struct TwoViews {
    written_at: std::ptr::NonNull<u8>,
    run_at: std::ptr::NonNull<u8>,
    bytes: usize,
}

// SAFETY: `hold` says yes only when it has written exactly the bytes it
// was given at `written_at`, which is the same memory `run_at` shows, and
// `start` is `run_at`, where the system lets the processor run. Nothing
// but `hold` writes there, and the memory is given back only when the
// value is let go. The processor is made to forget what it had read of
// the place before the new bytes, as its makers ask of code written at
// one address and run at another.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
unsafe impl cvn_randomx::Runnable for TwoViews {
    fn hold(&mut self, code: &[u8]) -> bool {
        if code.len() > self.bytes {
            return false;
        }
        // SAFETY: the memory at `written_at` is this value's own, `bytes`
        // long, which is no less than the code, and can be written; the
        // code is elsewhere, so the two do not overlap. The instruction
        // after it is in every processor of this kind, changes nothing
        // the program keeps, and has the processor finish all it had
        // begun and begin afresh.
        #[allow(unused_unsafe)]
        unsafe {
            std::ptr::copy_nonoverlapping(code.as_ptr(), self.written_at.as_ptr(), code.len());
            let _ = std::arch::x86_64::__cpuid(0);
        }
        true
    }

    fn start(&self) -> *const u8 {
        self.run_at.as_ptr()
    }
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
impl Drop for TwoViews {
    fn drop(&mut self) {
        // SAFETY: each sight of the memory is given back once, to the
        // system that gave it, by the address it gave; nothing borrowed
        // from `self` is left when it is dropped.
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::Memory::{MEMORY_MAPPED_VIEW_ADDRESS, UnmapViewOfFile};
            for at in [self.written_at, self.run_at] {
                UnmapViewOfFile(MEMORY_MAPPED_VIEW_ADDRESS {
                    Value: at.as_ptr().cast(),
                });
            }
        }
        #[cfg(target_os = "linux")]
        unsafe {
            for at in [self.written_at, self.run_at] {
                libc::munmap(at.as_ptr().cast(), self.bytes);
            }
        }
    }
}

/// Memory of so many bytes seen at two places, or nothing where the system
/// does not give it so.
#[cfg(all(target_arch = "x86_64", windows))]
fn two_views(bytes: usize) -> Option<TwoViews> {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Memory::{
        CreateFileMappingW, FILE_MAP_EXECUTE, FILE_MAP_READ, FILE_MAP_WRITE, MapViewOfFile,
        PAGE_EXECUTE_READWRITE, UnmapViewOfFile,
    };
    let size = u32::try_from(bytes).ok().filter(|size| *size != 0)?;
    // SAFETY: the system is asked for new memory of its own, belonging to
    // no file and with no name, and for two sights of it wherever it
    // likes; no memory of the program's is named. What may be done with
    // the memory at most is said once (written and run), and each sight
    // is then given less: one to write, one to run. The handle is closed
    // once, and a sight that was given is given back if the other is not.
    unsafe {
        let memory = CreateFileMappingW(
            INVALID_HANDLE_VALUE,
            std::ptr::null(),
            PAGE_EXECUTE_READWRITE,
            0,
            size,
            std::ptr::null(),
        );
        if memory.is_null() {
            return None;
        }
        let written = MapViewOfFile(memory, FILE_MAP_WRITE, 0, 0, bytes);
        let run = MapViewOfFile(memory, FILE_MAP_READ | FILE_MAP_EXECUTE, 0, 0, bytes);
        // The sights keep the memory; the handle is not needed again.
        CloseHandle(memory);
        match (
            std::ptr::NonNull::new(written.Value.cast::<u8>()),
            std::ptr::NonNull::new(run.Value.cast::<u8>()),
        ) {
            (Some(written_at), Some(run_at)) => Some(TwoViews {
                written_at,
                run_at,
                bytes,
            }),
            _ => {
                for given in [written, run] {
                    if !given.Value.is_null() {
                        UnmapViewOfFile(given);
                    }
                }
                None
            }
        }
    }
}

#[cfg(all(target_arch = "x86_64", target_os = "linux"))]
fn two_views(bytes: usize) -> Option<TwoViews> {
    let length = libc::off_t::try_from(bytes)
        .ok()
        .filter(|length| *length != 0)?;
    // SAFETY: the system is asked for new memory of its own, kept as a
    // file that has no name anywhere and is this program's alone, and for
    // two sights of it wherever it likes: one to write, one to run. No
    // memory of the program's is named, the name handed in ends in a
    // nought, the file is closed once, and a sight that was given is
    // given back if the other is not.
    unsafe {
        let file = libc::memfd_create(c"cvn mining programs".as_ptr(), libc::MFD_CLOEXEC);
        if file < 0 {
            return None;
        }
        let sight = |may: libc::c_int| {
            let at = libc::mmap(std::ptr::null_mut(), bytes, may, libc::MAP_SHARED, file, 0);
            if at == libc::MAP_FAILED {
                None
            } else {
                std::ptr::NonNull::new(at.cast::<u8>())
            }
        };
        let (written, run) = if libc::ftruncate(file, length) == 0 {
            (
                sight(libc::PROT_READ | libc::PROT_WRITE),
                sight(libc::PROT_READ | libc::PROT_EXEC),
            )
        } else {
            (None, None)
        };
        // The sights keep the memory; the file is not needed again.
        libc::close(file);
        match (written, run) {
            (Some(written_at), Some(run_at)) => Some(TwoViews {
                written_at,
                run_at,
                bytes,
            }),
            _ => {
                for given in [written, run].into_iter().flatten() {
                    libc::munmap(given.as_ptr().cast(), bytes);
                }
                None
            }
        }
    }
}

/// Memory the system gave for a mining thread's programs to be run in,
/// seen at one place. At any moment it can be written or it can be run,
/// never both: the system is asked to change it over before a program is
/// written and again before it is run. That asking stops every thread of
/// the program for a moment, and with many threads mining it costs about a
/// fifth of the hashes, so this kind is used only where the system will
/// not give [`TwoViews`]. It is given back when this is let go of.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
struct RunnableMemory {
    at: std::ptr::NonNull<u8>,
    bytes: usize,
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
impl RunnableMemory {
    /// Has the system let the memory be run and not written, or written
    /// and not run, and says whether it did.
    fn let_it_be_run(&self, run: bool) -> bool {
        // SAFETY: the memory named is this value's own, all of it, from
        // the address the system gave; nothing else of the program's is
        // touched, and `before` is this function's own.
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::Memory::{
                PAGE_EXECUTE_READ, PAGE_READWRITE, VirtualProtect,
            };
            let mut before = 0;
            let as_asked = if run {
                PAGE_EXECUTE_READ
            } else {
                PAGE_READWRITE
            };
            VirtualProtect(self.at.as_ptr().cast(), self.bytes, as_asked, &mut before) != 0
        }
        #[cfg(target_os = "linux")]
        unsafe {
            let as_asked = if run {
                libc::PROT_READ | libc::PROT_EXEC
            } else {
                libc::PROT_READ | libc::PROT_WRITE
            };
            libc::mprotect(self.at.as_ptr().cast(), self.bytes, as_asked) == 0
        }
    }
}

// SAFETY: `hold` says yes only when it has written exactly the bytes it
// was given at `at`, where `start` points, and the system has then let the
// memory be run. From then until `hold` is called again the memory cannot
// be written by anyone, this value included, and it is given back only
// when the value is let go.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
unsafe impl cvn_randomx::Runnable for RunnableMemory {
    fn hold(&mut self, code: &[u8]) -> bool {
        if code.len() > self.bytes || !self.let_it_be_run(false) {
            return false;
        }
        // SAFETY: the memory at `at` is this value's own, `bytes` long,
        // which is no less than the code; the system has just let it be
        // written; and the code is elsewhere, so the two do not overlap.
        unsafe {
            std::ptr::copy_nonoverlapping(code.as_ptr(), self.at.as_ptr(), code.len());
        }
        self.let_it_be_run(true)
    }

    fn start(&self) -> *const u8 {
        self.at.as_ptr()
    }
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
impl Drop for RunnableMemory {
    fn drop(&mut self) {
        // SAFETY: the memory is given back once, to the system that gave
        // it, by the address it gave; nothing borrowed from `self` is left
        // when it is dropped.
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::Memory::{MEM_RELEASE, VirtualFree};
            VirtualFree(self.at.as_ptr().cast(), 0, MEM_RELEASE);
        }
        #[cfg(target_os = "linux")]
        unsafe {
            libc::munmap(self.at.as_ptr().cast(), self.bytes);
        }
    }
}

/// The memory a miner is given for programs to be run in: of the kind seen
/// at two places where the system gives that, and of the kind changed over
/// where it does not. Code held for good, which is a key's programs
/// ([`cvn_randomx::made_items::ItemCode`]), is held in memory of the kind changed over
/// whatever kind this is, and the two sights are given back: the code is
/// written once, so the asking costs nothing to speak of, and the kind seen
/// at two places would keep a place where it can be written for as long
/// as the code is kept (the third round of outside review, part R12, F-03).
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
enum GivenMemory {
    TwoViews(TwoViews),
    ChangedOver(RunnableMemory),
}

// SAFETY: each kind keeps the promise of `Runnable` itself, and every call
// is handed to the kind this is. Where `hold_for_good` changes the kind,
// the memory of the new kind has just said yes to the code, and `start` is
// then that memory's.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
unsafe impl cvn_randomx::Runnable for GivenMemory {
    fn hold(&mut self, code: &[u8]) -> bool {
        match self {
            GivenMemory::TwoViews(memory) => cvn_randomx::Runnable::hold(memory, code),
            GivenMemory::ChangedOver(memory) => cvn_randomx::Runnable::hold(memory, code),
        }
    }

    fn hold_for_good(&mut self, code: &[u8]) -> bool {
        let GivenMemory::TwoViews(two) = self else {
            return self.hold(code);
        };
        // Where the system will not give memory of the other kind, or it
        // will not hold the code, nothing is held, and the programs are
        // carried out the plain way.
        let Some(mut changed) = changed_over(two.bytes) else {
            return false;
        };
        if !cvn_randomx::Runnable::hold(&mut changed, code) {
            return false;
        }
        *self = GivenMemory::ChangedOver(changed);
        true
    }

    fn start(&self) -> *const u8 {
        match self {
            GivenMemory::TwoViews(memory) => cvn_randomx::Runnable::start(memory),
            GivenMemory::ChangedOver(memory) => cvn_randomx::Runnable::start(memory),
        }
    }
}

/// Memory of so many bytes for a mining thread's programs to be run in as
/// the processor's own code, or nothing where the system does not give it
/// (Go: `pageAllocator` with `PageReadWriteExecute`; there one place in
/// memory can be written and run at once, here none ever can). It is
/// memory seen at two places where the system gives that, and memory
/// changed over where it does not.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
pub fn runnable_memory(bytes: usize) -> Option<Box<dyn cvn_randomx::Runnable>> {
    if let Some(memory) = two_views(bytes) {
        return Some(Box::new(GivenMemory::TwoViews(memory)));
    }
    Some(Box::new(GivenMemory::ChangedOver(changed_over(bytes)?)))
}

/// Memory of so many bytes that is changed over between being written and
/// being run. It is given to be written, and is run only after `hold` has
/// changed it over.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
fn changed_over(bytes: usize) -> Option<RunnableMemory> {
    if bytes == 0 {
        return None;
    }
    // SAFETY: the system is asked for new memory anywhere it likes,
    // belonging to no file; no memory of the program's is named.
    #[cfg(windows)]
    let at = unsafe {
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAlloc,
        };
        VirtualAlloc(
            std::ptr::null(),
            bytes,
            MEM_COMMIT | MEM_RESERVE,
            PAGE_READWRITE,
        )
    };
    #[cfg(target_os = "linux")]
    let at = unsafe {
        let at = libc::mmap(
            std::ptr::null_mut(),
            bytes,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        );
        if at == libc::MAP_FAILED {
            std::ptr::null_mut()
        } else {
            at
        }
    };
    let at = std::ptr::NonNull::new(at.cast::<u8>())?;
    Some(RunnableMemory { at, bytes })
}

/// The code is for one kind of processor, and elsewhere there is no such
/// memory to be had.
#[cfg(not(all(target_arch = "x86_64", any(windows, target_os = "linux"))))]
pub fn runnable_memory(_bytes: usize) -> Option<Box<dyn cvn_randomx::Runnable>> {
    None
}

// ---------------------------------------------------------------------------
// How much memory is free
// ---------------------------------------------------------------------------

/// How much of the machine's memory is free for programs to use now, where
/// the system says (Go: `availableMemoryBytes`). A miner makes its table
/// of the whole dataset only where there is room for it.
#[cfg(windows)]
pub fn free_memory() -> Option<u64> {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..MEMORYSTATUSEX::default()
    };
    // SAFETY: what is written to is this function's own, and its true size
    // is in it, as the system asks.
    let learned = unsafe { GlobalMemoryStatusEx(&mut status) };
    (learned != 0).then_some(status.ullAvailPhys)
}

/// On Linux, what the system itself reckons programs can still use
/// without it resorting to its disk.
#[cfg(target_os = "linux")]
pub fn free_memory() -> Option<u64> {
    memory_available(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

/// Elsewhere it is not known.
#[cfg(not(any(windows, target_os = "linux")))]
pub fn free_memory() -> Option<u64> {
    None
}

/// The memory available by Linux's own account of its memory
/// (`/proc/meminfo`), in bytes: the line `MemAvailable:`, which is in
/// units of 1,024 bytes.
#[cfg_attr(not(any(test, target_os = "linux")), allow(dead_code))]
fn memory_available(meminfo: &str) -> Option<u64> {
    let line = meminfo
        .lines()
        .find(|line| line.starts_with("MemAvailable:"))?;
    let kilobytes: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kilobytes.wrapping_mul(1024))
}

// ---------------------------------------------------------------------------
// The fast miner must never outlive this program
// ---------------------------------------------------------------------------

/// Before another program is started: on Linux the system is asked to stop
/// it whenever this program ends, for any reason (Go: `prepareChildProcess`,
/// `Pdeathsig`). Nothing elsewhere.
#[cfg(target_os = "linux")]
pub fn end_with_this_program(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    // This program's number, taken before the other is split off.
    let this_program = std::process::id();
    // SAFETY: what runs between the fork and the start of the other program
    // is two calls of the system's, which take numbers and touch no memory
    // of this program's.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM as libc::c_ulong) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            // Go: nothing more. Had this program ended between the split
            // and the asking, the system would have nothing left to tell
            // of, and the other program would run on for ever. Its parent
            // is then no longer this program, and it is not started (the
            // second outside review, part 2, F-05).
            if libc::getppid() as u32 != this_program {
                return Err(std::io::Error::other(
                    "the node ended while the fast miner was being started",
                ));
            }
            Ok(())
        });
    }
}

#[cfg(not(target_os = "linux"))]
pub fn end_with_this_program(_command: &mut std::process::Command) {}

/// Once another program runs: on Windows it is put in a "job" that the
/// system closes, ending that program with it, when this program exits for
/// any reason, including being closed or killed (Go: `bindChildProcess`).
/// Nothing elsewhere. If the job cannot be made the other program runs on
/// without it, as in the Go program.
///
/// It says whether the other program is in the job. Go: the answer of
/// `AssignProcessToJobObject` is thrown away, so a fast miner that could
/// not be put in the job runs on untied and nobody is told.
#[cfg(windows)]
pub fn bind_to_this_program(child: &std::process::Child) -> bool {
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };
    // The job, as a number so that it can be kept; nought if none could be
    // made. It is never closed: the system closes it when this program ends,
    // which is what ends the other program.
    static JOB: OnceLock<usize> = OnceLock::new();
    let job = *JOB.get_or_init(|| {
        // SAFETY: the job is made with no name and no settings of its own;
        // the limits handed over are this function's own, zeroed (every
        // field of them is a number) and of the size given.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return 0;
            }
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let set = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                std::mem::size_of_val(&limits) as u32,
            );
            if set == 0 {
                CloseHandle(job);
                return 0;
            }
            job as usize
        }
    });
    if job == 0 {
        return false;
    }
    // SAFETY: the job is the one made above, and the other program's handle
    // is held by `child` for as long as this call lasts.
    unsafe { AssignProcessToJobObject(job as HANDLE, child.as_raw_handle() as HANDLE) != 0 }
}

/// Elsewhere there is nothing to tie: on Linux the system was asked before
/// the start (`end_with_this_program`).
#[cfg(not(windows))]
pub fn bind_to_this_program(_child: &std::process::Child) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    // A thread asks to be tied to a processor thread and is: on Windows
    // the system says, when a thread is tied again, where it was allowed
    // before, and that is the one processor thread it was tied to. The
    // test ties a thread of its own, which ends with it.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_thread_is_tied_to_the_processor_thread_asked_for() {
        std::thread::spawn(|| {
            assert!(tie_this_thread_to(0), "the first processor thread");
            #[cfg(windows)]
            {
                use windows_sys::Win32::System::Threading::{
                    GetCurrentThread, SetThreadAffinityMask,
                };
                // SAFETY: as in `tie_this_thread_to`.
                let before = unsafe { SetThreadAffinityMask(GetCurrentThread(), 1) };
                assert_eq!(before, 1, "the thread was allowed elsewhere");
            }
            #[cfg(target_os = "linux")]
            {
                // SAFETY: as in `cores_allowed`.
                let allowed = unsafe {
                    let mut allowed: libc::cpu_set_t = std::mem::zeroed();
                    assert_eq!(
                        libc::sched_getaffinity(
                            0,
                            std::mem::size_of::<libc::cpu_set_t>(),
                            &mut allowed
                        ),
                        0
                    );
                    libc::CPU_COUNT(&allowed)
                };
                assert_eq!(allowed, 1, "the thread was allowed elsewhere");
            }
            // A processor thread no machine has.
            assert!(!tie_this_thread_to(usize::MAX));
            assert!(!tie_this_thread_to(100_000));
        })
        .join()
        .expect("the thread");
    }

    // Where the system gives large pages, the memory is for as many items
    // as were asked for, all noughts, and can be written from end to end.
    // Where it gives none (the account has not the right, or none are set
    // aside) the test says nothing: that is no fault of the program's.
    #[test]
    fn memory_in_large_pages_holds_the_items_asked_for() {
        // Something over one large page, so that the making up is tried.
        let items = (2 << 20) / 64 + 5;
        assert!(large_memory(0).is_none());
        let Some(mut memory) = large_memory(items) else {
            println!("this system gave no large pages");
            return;
        };
        assert_eq!(memory.items().len(), items);
        assert!(memory.items().iter().all(|item| *item == [0u64; 8]));
        for (number, item) in memory.items_mut().iter_mut().enumerate() {
            *item = [number as u64; 8];
        }
        assert_eq!(memory.items()[0], [0u64; 8]);
        assert_eq!(memory.items()[items - 1], [(items - 1) as u64; 8]);
        // Given back and asked for again, it is all noughts again.
        drop(memory);
        let again = large_memory(items).expect("large pages a second time");
        assert!(again.items().iter().all(|item| *item == [0u64; 8]));
    }

    // The same for the 2 MiB a mining thread hashes in: as many bytes as
    // were asked for, all noughts, written from end to end. Bytes that
    // are not whole runs of 64 are not given.
    #[test]
    fn memory_in_large_pages_to_hash_in_holds_the_bytes_asked_for() {
        assert!(large_working_memory(0).is_none());
        assert!(large_working_memory((2 << 20) + 1).is_none());
        let Some(mut memory) = large_working_memory(2 << 20) else {
            println!("this system gave no large pages");
            return;
        };
        assert_eq!(memory.bytes().len(), 2 << 20);
        assert!(memory.bytes().iter().all(|byte| *byte == 0));
        memory.bytes().fill(0xa5);
        assert_eq!(memory.bytes()[0], 0xa5);
        assert_eq!(memory.bytes()[(2 << 20) - 1], 0xa5);
    }

    // Memory for programs to be run in holds what it is given and the
    // processor runs it: a function of six bytes that gives a number, and
    // then another in its place, which is run and not the first. Where
    // it is run it can be run and not written, with both kinds of memory;
    // the kind seen at two places is run at another place than it is
    // written at. Code longer than the memory is refused, and no memory
    // at all is not given. A miner is given the kind seen at two places.
    #[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
    #[test]
    fn memory_to_run_code_in_runs_what_it_holds_and_cannot_be_written_where_it_is_run() {
        use cvn_randomx::Runnable;
        assert!(runnable_memory(0).is_none());
        assert!(two_views(0).is_none());
        assert!(changed_over(0).is_none());
        let two = two_views(4096).expect("memory seen at two places");
        assert_ne!(two.written_at, two.run_at);
        let one = changed_over(4096).expect("memory that is changed over");
        let given_a_miner = runnable_memory(4096).expect("memory the processor may run");
        let kinds: [Box<dyn Runnable>; 3] = [Box::new(two), Box::new(one), given_a_miner];
        for mut memory in kinds {
            for number in [42u8, 7, 200] {
                // mov eax, number; ret
                assert!(memory.hold(&[0xb8, number, 0, 0, 0, 0xc3]));
                // SAFETY: `hold` said yes, so `start` is where those six
                // bytes are and may be run. They are a whole function that
                // takes nothing, touches nothing but the register its
                // number is given back in, and returns.
                let given = unsafe {
                    let function: extern "sysv64" fn() -> u32 = std::mem::transmute(memory.start());
                    function()
                };
                assert_eq!(given, u32::from(number));
                #[cfg(windows)]
                {
                    use windows_sys::Win32::System::Memory::{
                        MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READ, VirtualQuery,
                    };
                    // SAFETY: the system writes what it knows of the
                    // memory into `known`, which is this test's own and of
                    // the size it is told.
                    let known = unsafe {
                        let mut known: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
                        let size = std::mem::size_of::<MEMORY_BASIC_INFORMATION>();
                        assert_eq!(VirtualQuery(memory.start().cast(), &mut known, size), size);
                        known
                    };
                    assert_eq!(known.Protect, PAGE_EXECUTE_READ);
                }
            }
            assert!(!memory.hold(&[0xc3; 4097]));
        }
    }

    // Code held for good, which is a key's programs written once as a
    // thread fills the table, is held in memory changed over, whatever
    // kind a miner is given: once it is held it can be run, and there is
    // no place left where it can be written. The kind seen at two places
    // keeps a place to write for as long as it is kept (the third round of
    // outside review, part R12, F-03).
    #[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
    #[test]
    fn code_held_for_good_leaves_no_place_where_it_can_be_written() {
        use cvn_randomx::Runnable;
        let kinds: [Box<dyn Runnable>; 3] = [
            runnable_memory(4096).expect("memory the processor may run"),
            Box::new(GivenMemory::TwoViews(
                two_views(4096).expect("memory seen at two places"),
            )),
            Box::new(GivenMemory::ChangedOver(
                changed_over(4096).expect("memory that is changed over"),
            )),
        ];
        for mut memory in kinds {
            // mov eax, 42; ret
            assert!(memory.hold_for_good(&[0xb8, 42, 0, 0, 0, 0xc3]));
            // SAFETY: as in the test above.
            let given = unsafe {
                let function: extern "sysv64" fn() -> u32 = std::mem::transmute(memory.start());
                function()
            };
            assert_eq!(given, 42);
            #[cfg(windows)]
            {
                use windows_sys::Win32::System::Memory::{
                    MEM_PRIVATE, MEMORY_BASIC_INFORMATION, PAGE_EXECUTE_READ, VirtualQuery,
                };
                // SAFETY: as in the test above.
                let known = unsafe {
                    let mut known: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
                    let size = std::mem::size_of::<MEMORY_BASIC_INFORMATION>();
                    assert_eq!(VirtualQuery(memory.start().cast(), &mut known, size), size);
                    known
                };
                assert_eq!(known.Protect, PAGE_EXECUTE_READ);
                // Memory of the program's own, not a sight of memory that
                // may be seen elsewhere too.
                assert_eq!(known.Type, MEM_PRIVATE);
            }
            #[cfg(target_os = "linux")]
            {
                // The system's list of this program's memory says of the
                // place: run and read, not written, the program's own (not
                // shared with another sight), and belonging to no file.
                let at = memory.start() as usize;
                let maps = std::fs::read_to_string("/proc/self/maps").expect("the list");
                let line = maps
                    .lines()
                    .find(|line| {
                        let range = line.split_whitespace().next().unwrap_or_default();
                        let (low, high) = range.split_once('-').unwrap_or_default();
                        let (low, high) = (
                            usize::from_str_radix(low, 16).unwrap_or(usize::MAX),
                            usize::from_str_radix(high, 16).unwrap_or(0),
                        );
                        (low..high).contains(&at)
                    })
                    .expect("the place is listed");
                let parts: Vec<&str> = line.split_whitespace().collect();
                assert_eq!(parts[1], "r-xp", "{line}");
                assert_eq!(parts.len(), 5, "{line}");
            }
        }
    }

    // Where the kind seen at two places is written, it can be written and
    // not run.
    #[cfg(all(target_arch = "x86_64", windows))]
    #[test]
    fn memory_seen_at_two_places_cannot_be_run_where_it_is_written() {
        use windows_sys::Win32::System::Memory::{
            MEMORY_BASIC_INFORMATION, PAGE_READWRITE, VirtualQuery,
        };
        let two = two_views(4096).expect("memory seen at two places");
        // SAFETY: the system writes what it knows of the memory into
        // `known`, which is this test's own and of the size it is told.
        let known = unsafe {
            let mut known: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
            let size = std::mem::size_of::<MEMORY_BASIC_INFORMATION>();
            assert_eq!(
                VirtualQuery(two.written_at.as_ptr().cast(), &mut known, size),
                size
            );
            known
        };
        assert_eq!(known.Protect, PAGE_READWRITE);
    }

    // Go: `availableMemoryBytes` of `memory_linux.go`.
    #[test]
    fn the_memory_free_is_read_from_linuxs_own_account() {
        let meminfo = "MemTotal:       32780012 kB\nMemFree:          812344 kB\nMemAvailable:   20480000 kB\nBuffers:           1024 kB\n";
        assert_eq!(memory_available(meminfo), Some(20_480_000 * 1024));
        assert_eq!(memory_available("MemTotal: 5 kB\n"), None);
        assert_eq!(memory_available("MemAvailable:\n"), None);
        assert_eq!(memory_available("MemAvailable: much kB\n"), None);
        assert_eq!(memory_available(""), None);
    }

    // The system this is built for says how much is free, and it is not
    // nothing.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn this_machine_says_how_much_memory_is_free() {
        assert!(free_memory().is_some_and(|free| free > 0));
    }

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

    // The second outside review, part 4, F-08: Ctrl-C at a prompt for a
    // password left the console showing nothing that was typed after the
    // program had ended. A console is needed to see it, and a test has
    // none, so this test starts itself again in a console of its own.
    // There it hides the typing as the wallet does at a password prompt,
    // and sends itself Ctrl-C. Of the things a program is to do at Ctrl-C
    // the system does the one named last first, so one named before the
    // typing was hidden looks at the console after the program's own has
    // run, and writes down what it found.
    #[cfg(windows)]
    const IN_A_CONSOLE_OF_ITS_OWN: &str = "CVN_TEST_TYPING_AFTER_CTRL_C";

    #[cfg(windows)]
    static FOUND_WRITTEN_TO: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

    #[cfg(windows)]
    unsafe extern "system" fn write_down_whether_typing_shows(_kind: u32) -> i32 {
        use windows_sys::Win32::System::Console::{
            ENABLE_ECHO_INPUT, GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE,
        };
        let mut mode = 0;
        // SAFETY: the number written to is this function's own.
        let asked = unsafe { GetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), &mut mode) } != 0;
        let found = match (asked, mode & ENABLE_ECHO_INPUT != 0) {
            (false, _) => "the console would not say",
            (true, true) => "typing shows",
            (true, false) => "typing is hidden",
        };
        if let Some(file) = FOUND_WRITTEN_TO.get() {
            let _ = std::fs::write(file, found);
        }
        // Not dealt with: the program ends, as it does at Ctrl-C.
        0
    }

    /// What the test below runs in a console of its own. Run as a test
    /// among the others it does nothing.
    #[cfg(windows)]
    #[test]
    fn at_a_prompt_in_a_console_of_its_own() {
        use std::os::windows::io::IntoRawHandle;
        use windows_sys::Win32::System::Console::{
            CTRL_C_EVENT, GenerateConsoleCtrlEvent, STD_INPUT_HANDLE, SetConsoleCtrlHandler,
            SetStdHandle,
        };
        let Some(file) = std::env::var_os(IN_A_CONSOLE_OF_ITS_OWN) else {
            return;
        };
        let file = std::path::PathBuf::from(file);
        let _ = FOUND_WRITTEN_TO.set(file.clone());
        let Ok(console) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("CONIN$")
        else {
            let _ = std::fs::write(&file, "there is no console");
            return;
        };
        // SAFETY: the handle is the console's own and is never closed, and
        // the function named is one of this program's.
        unsafe {
            SetStdHandle(STD_INPUT_HANDLE, console.into_raw_handle());
            // A program started by one that pays Ctrl-C no heed pays it
            // none either, until it says otherwise.
            SetConsoleCtrlHandler(None, 0);
            SetConsoleCtrlHandler(Some(write_down_whether_typing_shows), 1);
        }
        let (put_back, hidden) = hide_typing();
        if !hidden {
            let _ = std::fs::write(&file, "the typing could not be hidden");
            return;
        }
        // The program waits for a password, and never comes to put the
        // console back itself.
        std::mem::forget(put_back);
        // SAFETY: nothing is handed over but two numbers.
        unsafe { GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0) };
        std::thread::sleep(std::time::Duration::from_secs(10));
        let _ = std::fs::write(&file, "Ctrl-C did not end the program");
    }

    #[cfg(windows)]
    #[test]
    fn ctrl_c_at_a_password_prompt_leaves_the_console_showing_what_is_typed() {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        const CREATE_NEW_CONSOLE: u32 = 0x10;
        let folder =
            std::env::temp_dir().join(format!("cvn_typing_after_ctrl_c_{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder for the test");
        let file = folder.join("found.txt");
        let mut in_its_own_console = Command::new(std::env::current_exe().expect("this test"))
            .args([
                "--exact",
                "machine::tests::at_a_prompt_in_a_console_of_its_own",
                "--nocapture",
            ])
            .env(IN_A_CONSOLE_OF_ITS_OWN, &file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NEW_CONSOLE)
            .show_window(0)
            .spawn()
            .expect("the test starts itself again");
        let ended = in_its_own_console.wait().expect("it ends");
        let found = std::fs::read_to_string(&file).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(found, "typing shows", "it ended with {ended}");
        // And it ended as a program does at Ctrl-C, not of itself.
        assert!(!ended.success(), "{ended}");
    }

    // `PORTING.md`, follow-up 19: a node told to end asks its router to
    // forward its ports no longer, and for that the end has to wait a
    // moment. The Go program is ended by the system in the middle of
    // whatever it is doing. To see it this test starts itself again, as
    // the one above does, has something to do at the end, and is told to
    // end as a program is: by Ctrl-C on Windows, by the word of another
    // program on Linux.
    #[cfg(any(windows, target_os = "linux"))]
    const TOLD_TO_END_WITH_WORK_LEFT: &str = "CVN_TEST_TOLD_TO_END_WITH_WORK_LEFT";
    /// On Linux, the word the program below is told to end with, by its
    /// number: the word of another program (SIGTERM) where nothing is said.
    #[cfg(target_os = "linux")]
    const TOLD_TO_END_BY: &str = "CVN_TEST_TOLD_TO_END_BY";

    /// What the test below runs as a program of its own. Run as a test
    /// among the others it does nothing.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn told_to_end_with_something_left_to_do() {
        use cvn_node::start::ending::Ending;
        let Some(file) = std::env::var_os(TOLD_TO_END_WITH_WORK_LEFT) else {
            return;
        };
        let file = std::path::PathBuf::from(file);
        #[cfg(windows)]
        // SAFETY: nothing is handed over but two numbers. A program started
        // by one that pays Ctrl-C no heed pays it none either, until it
        // says otherwise.
        unsafe {
            windows_sys::Win32::System::Console::SetConsoleCtrlHandler(None, 0);
        }
        let ending = Ending::new();
        let work = ending.work();
        tell_of_the_end(std::sync::Arc::clone(&ending));
        {
            let (ending, file) = (std::sync::Arc::clone(&ending), file.clone());
            std::thread::spawn(move || {
                while ending.sleep(std::time::Duration::from_secs(60)) {}
                // What is done at the end takes a moment.
                std::thread::sleep(std::time::Duration::from_millis(300));
                let _ = std::fs::write(&file, "the work was done");
                drop(work);
            });
        }
        #[cfg(windows)]
        // SAFETY: nothing is handed over but two numbers.
        unsafe {
            use windows_sys::Win32::System::Console::{CTRL_C_EVENT, GenerateConsoleCtrlEvent};
            GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0);
        }
        #[cfg(target_os = "linux")]
        // SAFETY: this program is told to end, as `kill` tells one.
        unsafe {
            let told = std::env::var(TOLD_TO_END_BY)
                .ok()
                .and_then(|told| told.parse().ok())
                .unwrap_or(libc::SIGTERM);
            libc::kill(libc::getpid(), told);
        }
        std::thread::sleep(std::time::Duration::from_secs(10));
        let _ = std::fs::write(&file, "the word did not end the program");
    }

    /// Starts the test above as a program of its own, told to end with
    /// `told` on Linux, and gives how it ended, what it wrote down, and how
    /// long it took.
    #[cfg(any(windows, target_os = "linux"))]
    fn told_to_end_on_its_own(
        told: Option<i32>,
    ) -> (std::process::ExitStatus, String, std::time::Duration) {
        use std::process::{Command, Stdio};
        let folder = std::env::temp_dir().join(format!(
            "cvn_told_to_end_{}_{}",
            std::process::id(),
            told.unwrap_or_default()
        ));
        std::fs::create_dir_all(&folder).expect("a folder for the test");
        let file = folder.join("found.txt");
        let mut of_its_own = Command::new(std::env::current_exe().expect("this test"));
        of_its_own
            .args([
                "--exact",
                "machine::tests::told_to_end_with_something_left_to_do",
                "--nocapture",
            ])
            .env(TOLD_TO_END_WITH_WORK_LEFT, &file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(target_os = "linux")]
        if let Some(told) = told {
            of_its_own.env(TOLD_TO_END_BY, told.to_string());
        }
        #[cfg(windows)]
        {
            let _ = told;
            use std::os::windows::process::CommandExt;
            const CREATE_NEW_CONSOLE: u32 = 0x10;
            of_its_own.creation_flags(CREATE_NEW_CONSOLE).show_window(0);
        }
        let began = std::time::Instant::now();
        let ended = of_its_own
            .spawn()
            .expect("the test starts itself again")
            .wait()
            .expect("it ends");
        let took = began.elapsed();
        let found = std::fs::read_to_string(&file).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&folder);
        (ended, found, took)
    }

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_program_told_to_end_does_what_is_left_to_do_and_then_ends_as_told() {
        let (ended, found, took) = told_to_end_on_its_own(None);
        assert_eq!(found, "the work was done", "it ended with {ended}");
        // It ended as a program does that is told to, not of itself, and
        // as soon as the work was done.
        assert!(!ended.success(), "{ended}");
        assert!(took < THE_END_WAITS, "it took {took:?}");
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::process::ExitStatusExt;
            assert_eq!(ended.signal(), Some(libc::SIGTERM), "{ended}");
        }
    }

    /// What the test below runs as a program of its own: one with something
    /// to do at the end, that falls over. Run as a test among the others it
    /// does nothing.
    #[cfg(any(windows, target_os = "linux"))]
    const FALLS_OVER_WITH_WORK_LEFT: &str = "CVN_TEST_FALLS_OVER_WITH_WORK_LEFT";

    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn falls_over_with_something_left_to_do() {
        use cvn_node::start::ending::Ending;
        let Some(file) = std::env::var_os(FALLS_OVER_WITH_WORK_LEFT) else {
            return;
        };
        let file = std::path::PathBuf::from(file);
        crate::end_the_program_on_a_fault();
        let ending = Ending::new();
        let work = ending.work();
        tell_of_the_end(std::sync::Arc::clone(&ending));
        {
            let ending = std::sync::Arc::clone(&ending);
            std::thread::spawn(move || {
                while ending.sleep(std::time::Duration::from_secs(60)) {}
                std::thread::sleep(std::time::Duration::from_millis(300));
                let _ = std::fs::write(&file, "the work was done");
                drop(work);
            });
        }
        panic!("a fault that nothing catches");
    }

    // The third round of outside review, part R13, N-07 (f). A fault that
    // nothing catches ends the program with 2, as a Go program's does, and
    // it ended so at once: a node whose router forwarded its ports left
    // them passed to the machine, for good where the router grants only
    // mappings that never run out. The end is told first, and waited for a
    // moment as at any other end.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_program_that_falls_over_does_what_is_left_to_do_and_then_ends_with_two() {
        use std::process::{Command, Stdio};
        let folder = std::env::temp_dir().join(format!("cvn_falls_over_{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("a folder for the test");
        let file = folder.join("found.txt");
        let began = std::time::Instant::now();
        let ended = Command::new(std::env::current_exe().expect("this test"))
            .args([
                "--exact",
                "machine::tests::falls_over_with_something_left_to_do",
                "--nocapture",
            ])
            .env(FALLS_OVER_WITH_WORK_LEFT, &file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("the test starts itself again");
        let took = began.elapsed();
        let found = std::fs::read_to_string(&file).unwrap_or_default();
        let _ = std::fs::remove_dir_all(&folder);
        assert_eq!(found, "the work was done", "it ended with {ended}");
        assert_eq!(ended.code(), Some(crate::ENDED_BY_A_FAULT), "{ended}");
        assert!(took < THE_END_WAITS, "it took {took:?}");
    }

    // The third round of outside review, part R13, N-07 (e). A node whose
    // terminal is closed is told to end by the hangup (SIGHUP), and that
    // word was not listened for: the node ended at once and left its ports
    // passed to the machine.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_program_whose_terminal_is_closed_does_what_is_left_to_do_and_then_ends_as_told() {
        use std::os::unix::process::ExitStatusExt;
        let (ended, found, took) = told_to_end_on_its_own(Some(libc::SIGHUP));
        assert_eq!(found, "the work was done", "it ended with {ended}");
        assert_eq!(ended.signal(), Some(libc::SIGHUP), "{ended}");
        assert!(took < THE_END_WAITS, "it took {took:?}");
    }
}
