//! What is typed, read so that nothing of it stays behind once it is taken.
//!
//! A password, a private key or the recovery words are typed where the
//! program asks for them. Read through a buffer of the usual kind, what
//! was typed stays in that buffer after the line is taken, until more
//! typing comes to lie over it (the third round of outside review, part
//! R11, P-03; the Go program reads the same way). Here the buffer is wiped
//! as each part of it is taken, and when it is let go of.

use std::io::{BufRead, Read};

use zeroize::{Zeroize, Zeroizing};

/// How much is read from what is typed at once. It is more than the
/// buffer of the standard input itself holds, so that the standard input
/// hands what it reads straight here and keeps no copy of its own.
pub const READ_AT_ONCE: usize = 64 * 1024;

/// A reader of what is typed that wipes what it has given out.
pub struct WipedTyping<R> {
    from: R,
    buffer: Zeroizing<Vec<u8>>,
    /// Where what has not been given out begins, and where it ends.
    taken: usize,
    filled: usize,
}

impl<R: Read> WipedTyping<R> {
    pub fn new(from: R) -> Self {
        WipedTyping {
            from,
            buffer: Zeroizing::new(vec![0u8; READ_AT_ONCE]),
            taken: 0,
            filled: 0,
        }
    }

    /// The whole buffer, given out or not: for the tests, which look for
    /// what should have been wiped.
    pub fn whole_buffer(&self) -> &[u8] {
        &self.buffer
    }
}

impl<R: Read> Read for WipedTyping<R> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        let held = self.fill_buf()?;
        let count = held.len().min(into.len());
        into[..count].copy_from_slice(&held[..count]);
        self.consume(count);
        Ok(count)
    }
}

impl<R: Read> BufRead for WipedTyping<R> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        if self.taken >= self.filled {
            (self.taken, self.filled) = (0, 0);
            self.filled = self.from.read(&mut self.buffer)?;
        }
        Ok(&self.buffer[self.taken..self.filled])
    }

    fn consume(&mut self, count: usize) {
        let until = self.taken.saturating_add(count).min(self.filled);
        self.buffer[self.taken..until].zeroize();
        self.taken = until;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_typed_is_wiped_from_the_buffer_once_it_is_taken() {
        let mut typed = WipedTyping::new(&b"a password of the pool\nYES\n"[..]);
        let mut line = Vec::new();
        typed.read_until(b'\n', &mut line).expect("a line");
        assert_eq!(line, b"a password of the pool\n");
        let held = typed.whole_buffer();
        assert!(
            !held.windows(8).any(|part| part == b"password"),
            "the password stayed in the buffer"
        );
        let mut next = Vec::new();
        typed.read_until(b'\n', &mut next).expect("a line");
        assert_eq!(next, b"YES\n");
        assert!(typed.whole_buffer().iter().all(|byte| *byte == 0));
        let mut rest = Vec::new();
        assert_eq!(typed.read_to_end(&mut rest).expect("the end"), 0);
    }
}
