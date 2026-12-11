//! What a miner's machine asks of the processor beyond ordinary arithmetic.
//!
//! Three things, each of which gives the very bytes the plain code gives,
//! only sooner:
//!
//! - the instruction that multiplies and adds in one step (`fma`), with
//!   which what a rounding left out of a product is worked out;
//! - the instructions for one round of AES;
//! - a word to the processor that a place in memory will be read soon, so
//!   that it is fetched meanwhile.
//!
//! The first two are not on every processor, so the processor is asked
//! (see [`Help::found`]), and where it has them not the plain code runs.
//! The checking engine never uses them: a node checks blocks with plain
//! arithmetic alone, and checks so every hash its own miner finds before
//! a block is made of it.
//!
//! The `unsafe` this needs is in this file and at the two places that call
//! into code built for such instructions (`vm.rs` and `aes.rs`), each of
//! which says why it is sound. The engine has one more, the call into a
//! program made into the processor's own code (`made.rs`). Everything else
//! is refused it by the `deny` at the top of the crate.

/// Which of the processor's instructions a machine may use. It can be made
/// in two ways only, by asking the processor or with nothing in it, so
/// that a machine holding one that says yes is on a processor that said
/// yes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Help {
    fma: bool,
    aes: bool,
}

impl Help {
    /// What this processor has.
    pub fn found() -> Self {
        #[cfg(target_arch = "x86_64")]
        {
            Help {
                fma: std::arch::is_x86_feature_detected!("fma"),
                aes: std::arch::is_x86_feature_detected!("aes"),
            }
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            Help::none()
        }
    }

    /// Nothing: plain arithmetic alone.
    pub fn none() -> Self {
        Help {
            fma: false,
            aes: false,
        }
    }

    /// Whether the processor said it multiplies and adds in one step.
    pub fn fma(self) -> bool {
        self.fma
    }

    /// Whether the processor said it does rounds of AES.
    pub fn aes(self) -> bool {
        self.aes
    }
}

/// Tells the processor that `place` will be read soon. Nothing is read and
/// nothing changes but how long the reading takes when it comes.
#[inline(always)]
pub(crate) fn fetch_ahead<T>(place: &T) {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
        let at = std::ptr::from_ref(place).cast::<i8>();
        // SAFETY: the instruction reads nothing and writes nothing, and it
        // is in every processor of this kind (it is part of SSE, which
        // x86_64 always has). The address is that of a value the caller
        // borrows.
        #[allow(unsafe_code)]
        unsafe {
            _mm_prefetch::<_MM_HINT_T0>(at);
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = place;
    }
}
