//! Two things asked of the machine the way Go's library asks them, where
//! Rust's own library asks otherwise: whether what is printed goes to a
//! screen, and how many processors there are to mine with.

/// Whether a file is a character device: a terminal, or the place where
/// output is thrown away (Go: `Stat().Mode()&os.ModeCharDevice != 0`, which
/// is how `stdoutIsTerminal` decides whether a person can see what is
/// printed). The Go program so takes `NUL` and `/dev/null` for a screen,
/// and the pipe a Git Bash window reads through for none; Rust's own
/// `is_terminal` says the opposite of both.
#[cfg(windows)]
pub fn is_character_device(file: &impl std::os::windows::io::AsRawHandle) -> bool {
    use windows_sys::Win32::Storage::FileSystem::{FILE_TYPE_CHAR, GetFileType};
    // SAFETY: `GetFileType` reads what kind of thing a handle is and
    // nothing else, and says "unknown" of a handle that is not open.
    unsafe { GetFileType(file.as_raw_handle()) == FILE_TYPE_CHAR }
}

#[cfg(unix)]
pub fn is_character_device(file: &impl std::os::fd::AsFd) -> bool {
    use std::os::unix::fs::FileTypeExt;
    file.as_fd()
        .try_clone_to_owned()
        .and_then(|copy| std::fs::File::from(copy).metadata())
        .is_ok_and(|about| about.file_type().is_char_device())
}

/// What Rust's own library counts. It is Go's count on systems where the
/// two ask the same question.
fn cores_as_rust_counts() -> usize {
    std::thread::available_parallelism().map_or(1, |cores| cores.get())
}

/// How many processors this program may run on (Go: `runtime.NumCPU()`).
///
/// On Windows that is the processors this program is allowed, which
/// Rust's own count does not look at; if that cannot be learned, the
/// processors the machine has.
#[cfg(windows)]
pub fn cores() -> usize {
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

/// On Linux that is the processors this program is allowed, and one if
/// that cannot be learned. Rust's own count also looks at the share of
/// processor time a container is given, which Go's does not.
#[cfg(target_os = "linux")]
pub fn cores() -> usize {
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
pub fn cores() -> usize {
    cores_as_rust_counts()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_output_is_thrown_away_counts_as_a_screen_and_a_file_or_a_pipe_does_not() {
        let nowhere = if cfg!(windows) { "NUL" } else { "/dev/null" };
        let thrown_away = std::fs::OpenOptions::new()
            .write(true)
            .open(nowhere)
            .expect("the place where output is thrown away");
        assert!(is_character_device(&thrown_away));

        let path = std::env::temp_dir().join(format!("cvn_miner_machine_{}", std::process::id()));
        let file = std::fs::File::create(&path).expect("a file");
        assert!(!is_character_device(&file));
        drop(file);
        let _ = std::fs::remove_file(&path);

        let (reader, writer) = std::io::pipe().expect("a pipe");
        assert!(!is_character_device(&writer));
        assert!(!is_character_device(&reader));
    }

    #[test]
    fn the_processors_counted_are_those_this_program_may_run_on() {
        let counted = cores();
        assert!(counted >= 1);
        // A program may be allowed fewer than the machine has, never more.
        if cfg!(windows) {
            assert!(counted <= cores_as_rust_counts());
        }
        // Rust's count is never above the processors allowed.
        if cfg!(target_os = "linux") {
            assert!(counted >= cores_as_rust_counts());
        }
    }
}
