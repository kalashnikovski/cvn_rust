//! What the wallet tells when it cannot open (number 113 in `PARITY.md`).
//!
//! A wallet built for release has no terminal of its own, so the lines it
//! says before its window opens are read by nobody: started from its icon
//! in a folder whose settings file has a mistake in it, or on a network
//! that is none, it showed no window and no word. The Go window does the
//! same. Here those lines are shown in a small window of the system's own,
//! mended on Nikola's word of 6 December 2026.
//!
//! The small window needs neither the screen nor the web view, so it is
//! shown too when it is the wallet's own window that could not be opened.
//! It is Windows that has it, the one system the wallet in a window is
//! published for; on another system the lines are said to the terminal, as
//! before, and nothing more.

/// The name the small window carries: the wallet's own.
pub const TITLE: &str = "Covenant Standard (CVN) Wallet";

/// The words of the small window: that the wallet did not open, and then
/// every line the program said, as it said them and in their order.
pub fn words(said: &[String]) -> String {
    let mut words = String::from("The wallet did not open.");
    if !said.is_empty() {
        words.push_str("\n\n");
        words.push_str(&said.join("\n"));
    }
    words
}

/// A text as Windows reads one: in units of 16 bits, with a nought at its
/// end. A nought inside the text would end it early, and what came after
/// would not be shown, so one is written as a space.
#[cfg_attr(not(windows), allow(dead_code))]
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16()
        .map(|unit| if unit == 0 { u16::from(b' ') } else { unit })
        .chain(std::iter::once(0))
        .collect()
}

/// Shows the small window, and comes back when it is closed.
#[cfg(windows)]
pub fn tell(said: &[String]) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MB_ICONERROR, MB_OK, MB_SETFOREGROUND, MessageBoxW,
    };

    let (text, title) = (wide(&words(said)), wide(TITLE));
    // SAFETY: both texts end with a nought and live until the call comes
    // back, and a small window may be shown with no window that owns it.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}

/// On another system than Windows the lines were said to the terminal, and
/// nothing more is shown.
#[cfg(not(windows))]
pub fn tell(_: &[String]) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(said: &[&str]) -> Vec<String> {
        said.iter().map(|line| line.to_string()).collect()
    }

    #[test]
    fn the_words_are_every_line_the_program_said_in_their_order() {
        let said = lines(&[
            "NETWORK: cvn_devnet",
            "This network has no seeds.",
            "miner_config.json could not be read",
        ]);
        assert_eq!(
            words(&said),
            "The wallet did not open.\n\nNETWORK: cvn_devnet\nThis network has no seeds.\nminer_config.json could not be read"
        );
    }

    #[test]
    fn with_nothing_said_the_words_still_say_the_wallet_did_not_open() {
        assert_eq!(words(&[]), "The wallet did not open.");
    }

    #[test]
    fn a_text_for_windows_ends_with_a_nought_and_holds_no_other() {
        assert_eq!(wide("ab"), [u16::from(b'a'), u16::from(b'b'), 0]);
        // A nought inside would cut off everything after it.
        assert_eq!(
            wide("a\0b"),
            [u16::from(b'a'), u16::from(b' '), u16::from(b'b'), 0]
        );
        // A letter outside the first 65,536 is two units.
        assert_eq!(wide("\u{1F6A8}").len(), 3);
    }

    /// `main` is run by no test, since it ends the program. So it is read
    /// here: wherever it ends the program, the line before tells why.
    #[test]
    fn wherever_main_ends_the_program_it_tells_why_first() {
        let main: Vec<&str> = include_str!("main.rs").lines().map(str::trim).collect();
        let ends: Vec<usize> = (0..main.len())
            .filter(|at| main[*at] == "std::process::exit(1);")
            .collect();
        assert_eq!(ends.len(), 2, "where main ends the program");
        for at in ends {
            assert!(
                main[at - 1].starts_with("not_opened::tell(&"),
                "line {at}: {}",
                main[at - 1]
            );
        }
    }

    /// What the program says when it refuses to start is what the small
    /// window is given: the last of its lines is the reason.
    #[test]
    fn a_wallet_refused_at_its_start_has_its_reason_in_the_words() {
        let folder = tempfile::tempdir().expect("a folder");
        let args = lines(&["cvn_wallet", "--network", "no-such-network"]);
        let (said, chosen) = crate::machine::start(&args, &|_| String::new(), folder.path());
        assert!(chosen.is_none(), "a network that is none is refused");
        let reason = said.last().expect("the reason");
        assert!(words(&said).ends_with(reason.as_str()), "{}", words(&said));
        assert!(words(&said).starts_with("The wallet did not open.\n\n"));
    }
}
