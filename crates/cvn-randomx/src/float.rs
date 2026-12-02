//! Arithmetic in the four rounding modes.
//!
//! A RandomX program can change how results are rounded: to the nearest
//! number, down, up, or towards nought. A processor does this with a switch
//! of its own. Rust has no such switch that is safe to use, so each result
//! is first worked out rounded to the nearest, which is exact to the last
//! digit on every machine. Then what the rounding left out is worked out
//! exactly, and if it points the other way from the mode asked for, the
//! result is moved to the next number in that direction.
//!
//! The Go program does the same on machines where it cannot set the
//! processor's switch, and these functions follow it, with two things put
//! right that its version leaves wrong (it is not the version the Go node
//! runs on ordinary processors, where it sets the switch):
//!
//! - A sum that is exactly nought is minus nought when rounding down.
//! - RandomX sets the processor to take a number too small to hold in full
//!   for nought, as an operand and as a result. No RandomX program can make
//!   such a number, but the functions do the same, so that they agree with
//!   the processor on every number they were tried on.
//!
//! They are right for the numbers a RandomX program can hold, where results
//! may grow too large to hold. They are not a general replacement for the
//! switch.

/// How results are rounded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rounding {
    /// To the nearest number, and to the even one of two equally near.
    Nearest = 0,
    /// Down, towards minus infinity.
    Down = 1,
    /// Up, towards plus infinity.
    Up = 2,
    /// Towards nought.
    TowardsNought = 3,
}

impl Rounding {
    /// The mode two bits stand for.
    pub fn from_bits(bits: u64) -> Self {
        match bits & 3 {
            0 => Rounding::Nearest,
            1 => Rounding::Down,
            2 => Rounding::Up,
            _ => Rounding::TowardsNought,
        }
    }
}

/// A number too small to hold in full (its exponent is the lowest there is)
/// is taken for nought, with its sign.
fn no_tiny(x: f64) -> f64 {
    const EXPONENT: u64 = 0x7ff << 52;
    const SIGN: u64 = 1 << 63;
    if x.to_bits() & EXPONENT == 0 {
        f64::from_bits(x.to_bits() & SIGN)
    } else {
        x
    }
}

/// What rounding to the nearest left out of a sum: `a + b` exactly, less
/// the rounded sum `c`.
fn sum_residue(a: f64, b: f64, c: f64) -> f64 {
    let delta_a = a - (c - b);
    let delta_b = b - (c - a);
    delta_a + delta_b
}

/// What rounding to the nearest left out of a product: `a * b` exactly,
/// less the rounded product `c`.
fn product_residue(a: f64, b: f64, c: f64) -> f64 {
    a.mul_add(b, -c)
}

/// The next number below `c`, if the exact result is below it.
fn next_down_if(residue: f64, c: f64) -> f64 {
    if residue < 0.0 {
        let step = if c > 0.0 { u64::MAX } else { 1 };
        f64::from_bits(c.to_bits().wrapping_add(step))
    } else {
        c
    }
}

/// The next number above `c`, if the exact result is above it.
fn next_up_if(residue: f64, c: f64) -> f64 {
    if residue > 0.0 {
        let step = if c < 0.0 { u64::MAX } else { 1 };
        f64::from_bits(c.to_bits().wrapping_add(step))
    } else {
        c
    }
}

/// The next number nearer nought than `c`, if the exact result is nearer
/// nought.
fn next_towards_nought_if(residue: f64, c: f64) -> f64 {
    let nearer = (residue > 0.0 && c < 0.0) || (residue < 0.0 && c > 0.0);
    f64::from_bits(c.to_bits().wrapping_sub(u64::from(nearer)))
}

/// The same for a result that is never below nought.
fn next_towards_nought_if_positive(residue: f64, c: f64) -> f64 {
    f64::from_bits(c.to_bits().wrapping_sub(u64::from(residue < 0.0)))
}

/// `a + b`, rounded as asked.
pub fn add(a: f64, b: f64, mode: Rounding) -> f64 {
    let (a, b) = (no_tiny(a), no_tiny(b));
    let c = a + b;
    no_tiny(match mode {
        Rounding::Nearest => c,
        // A sum that is exactly nought is minus nought when rounding down,
        // unless both numbers added were plus nought. Rounded to the
        // nearest it comes out as plus nought, so it is put right here.
        Rounding::Down if c == 0.0 => {
            if a.to_bits() == 0 && b.to_bits() == 0 {
                0.0
            } else {
                -0.0
            }
        }
        Rounding::Down => next_down_if(sum_residue(a, b, c), c),
        Rounding::Up => next_up_if(sum_residue(a, b, c), c),
        Rounding::TowardsNought => next_towards_nought_if(sum_residue(a, b, c), c),
    })
}

/// `a - b`, rounded as asked: `a` and minus `b`, added.
pub fn sub(a: f64, b: f64, mode: Rounding) -> f64 {
    add(a, -b, mode)
}

/// `a * b`, rounded as asked. In a program both are above nought.
pub fn mul(a: f64, b: f64, mode: Rounding) -> f64 {
    let (a, b) = (no_tiny(a), no_tiny(b));
    let c = a * b;
    no_tiny(match mode {
        Rounding::Nearest => c,
        Rounding::Down => next_down_if(product_residue(a, b, c), c),
        Rounding::Up => next_up_if(product_residue(a, b, c), c),
        Rounding::TowardsNought => next_towards_nought_if_positive(product_residue(a, b, c), c),
    })
}

/// `a / b`, rounded as asked. In a program both are above nought.
pub fn div(a: f64, b: f64, mode: Rounding) -> f64 {
    let (a, b) = (no_tiny(a), no_tiny(b));
    let c = a / b;
    no_tiny(match mode {
        Rounding::Nearest => c,
        // What is left out of the quotient shows in a - c * b.
        Rounding::Down => next_down_if(-product_residue(c, b, a), c),
        Rounding::Up => next_up_if(-product_residue(c, b, a), c),
        Rounding::TowardsNought => next_towards_nought_if_positive(-product_residue(c, b, a), c),
    })
}

/// The square root of `a`, rounded as asked.
pub fn sqrt(a: f64, mode: Rounding) -> f64 {
    let a = no_tiny(a);
    let c = a.sqrt();
    no_tiny(match mode {
        Rounding::Nearest => c,
        // What is left out of the root shows in a - c * c.
        Rounding::Down => next_down_if(-product_residue(c, c, a), c),
        Rounding::Up => next_up_if(-product_residue(c, c, a), c),
        Rounding::TowardsNought => next_towards_nought_if_positive(-product_residue(c, c, a), c),
    })
}
