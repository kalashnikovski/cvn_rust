//! Memory the processor may run, asked of the system.
//!
//! A program made into the processor's own code (see [`crate::made`]) has to
//! be in memory the system lets the processor run. [`runnable_memory`] asks
//! the system for such memory, on the machines this library makes code for:
//! x86-64 under Windows or Linux. Elsewhere it gives nothing, and the
//! programs are run the plain way, with the same answers.
//!
//! A miner and anything that only checks hashes (a pool, a wallet, a block
//! explorer) hand it in the same way:
//!
//! ```
//! use cvn_randomx::{Settings, Verifier, runnable_memory};
//! use std::sync::Arc;
//!
//! let verifier = Verifier::new(Settings::cvn()).with_runnable_memory(Arc::new(runnable_memory));
//! # let _ = verifier;
//! ```
//!
//! This is the one module of the library that asks the system for memory,
//! and so the one that holds `unsafe` code of that kind. No place in memory
//! is ever both written and run.

#![allow(unsafe_code)]

use crate::Runnable;

/// Memory the system gave for a mining thread's programs, written out as
/// the processor's own code, to be run in, seen at two places: at one it
/// can be written and not run, at the other run and not written. No place
/// in the program is ever both. A program is written at the first and run
/// at the second, and the system is asked nothing in between, which is
/// what makes this the quicker kind (see [`ChangedOver`] for the other).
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
unsafe impl Runnable for TwoViews {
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
struct ChangedOver {
    at: std::ptr::NonNull<u8>,
    bytes: usize,
}

#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
impl ChangedOver {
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
unsafe impl Runnable for ChangedOver {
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
impl Drop for ChangedOver {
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
    ChangedOver(ChangedOver),
}

// SAFETY: each kind keeps the promise of `Runnable` itself, and every call
// is handed to the kind this is. Where `hold_for_good` changes the kind,
// the memory of the new kind has just said yes to the code, and `start` is
// then that memory's.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
unsafe impl Runnable for GivenMemory {
    fn hold(&mut self, code: &[u8]) -> bool {
        match self {
            GivenMemory::TwoViews(memory) => Runnable::hold(memory, code),
            GivenMemory::ChangedOver(memory) => Runnable::hold(memory, code),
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
        if !Runnable::hold(&mut changed, code) {
            return false;
        }
        *self = GivenMemory::ChangedOver(changed);
        true
    }

    fn start(&self) -> *const u8 {
        match self {
            GivenMemory::TwoViews(memory) => Runnable::start(memory),
            GivenMemory::ChangedOver(memory) => Runnable::start(memory),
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
pub fn runnable_memory(bytes: usize) -> Option<Box<dyn Runnable>> {
    if let Some(memory) = two_views(bytes) {
        return Some(Box::new(GivenMemory::TwoViews(memory)));
    }
    Some(Box::new(GivenMemory::ChangedOver(changed_over(bytes)?)))
}

/// Memory of so many bytes that is changed over between being written and
/// being run. It is given to be written, and is run only after `hold` has
/// changed it over.
#[cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]
fn changed_over(bytes: usize) -> Option<ChangedOver> {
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
    Some(ChangedOver { at, bytes })
}

/// The code is for one kind of processor, and elsewhere there is no such
/// memory to be had.
#[cfg(not(all(target_arch = "x86_64", any(windows, target_os = "linux"))))]
pub fn runnable_memory(_bytes: usize) -> Option<Box<dyn Runnable>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    // On a machine this library makes no code for, no memory is given, and
    // the programs are run the plain way.
    #[cfg(not(all(target_arch = "x86_64", any(windows, target_os = "linux"))))]
    #[test]
    fn no_memory_is_given_where_no_code_is_made() {
        assert!(runnable_memory(4096).is_none());
        assert!(runnable_memory(0).is_none());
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
}
