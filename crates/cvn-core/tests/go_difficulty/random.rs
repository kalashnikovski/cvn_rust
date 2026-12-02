//! Made-up numbers for the simulations.
//!
//! The Go tests draw them with `math/rand`, and Rust cannot repeat Go's run
//! of numbers. This is a small generator of its own (SplitMix64). A seed
//! gives the same run every time, but not the run the Go test saw, so the
//! figures the simulations produce differ a little from Go's. The limits the
//! tests check are the Go tests' own.

pub struct Random {
    state: u64,
}

impl Random {
    pub fn new(seed: i64) -> Self {
        Random { state: seed as u64 }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A number from 0 up to, but not including, 1 (Go: `Float64`).
    pub fn float64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// A number drawn from the exponential distribution with a mean of 1
    /// (Go: `ExpFloat64`). It is the wait for a block, in units of the mean.
    pub fn exp_float64(&mut self) -> f64 {
        -(1.0 - self.float64()).ln()
    }
}
