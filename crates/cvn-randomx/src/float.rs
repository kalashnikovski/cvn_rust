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

use std::hint::select_unpredictable;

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

// Three results in four of a program are rounded some other way than to
// the nearest, and whether such a result has to be moved is as good as
// chance. A processor guesses ahead at every turn code takes and loses the
// time of many instructions when it guesses wrong, so what follows takes
// no turn on that: the compiler is told the choice cannot be guessed
// (`select_unpredictable`), and picks one of two numbers without a turn.
// Left to itself it made a turn of it in some builds and not in others,
// and a hash took half as long again, or twice as long, for no change
// that could be seen in the code. The mode itself changes about once in
// 256 instructions, so turns are taken on it, and are guessed rightly.
// (Written so on 11 December 2026, each step measured;
// `tests/rounding_as_before.rs` holds it, bit for bit, against the
// arithmetic as it stood.)

/// A number too small to hold in full (its exponent is the lowest there is)
/// is taken for nought, with its sign.
#[inline(always)]
fn no_tiny(x: f64) -> f64 {
    const SIGN: u64 = 1 << 63;
    if x.abs() < f64::MIN_POSITIVE {
        f64::from_bits(x.to_bits() & SIGN)
    } else {
        x
    }
}

/// What rounding to the nearest left out of a sum: `a + b` exactly, less
/// the rounded sum `c`.
#[inline(always)]
fn sum_residue(a: f64, b: f64, c: f64) -> f64 {
    let delta_a = a - (c - b);
    let delta_b = b - (c - a);
    delta_a + delta_b
}

/// What rounding to the nearest left out of a product: `a * b` exactly,
/// less the rounded product `c`.
#[inline(always)]
fn product_residue(a: f64, b: f64, c: f64) -> f64 {
    a.mul_add(b, -c)
}

/// What is added to the bits of `c` to make it the next number below it:
/// one less for a number above nought, one more otherwise.
#[inline(always)]
fn step_down(c: f64) -> u64 {
    1u64.wrapping_sub(u64::from(c > 0.0) << 1)
}

/// What is added to the bits of `c` to make it the next number above it.
#[inline(always)]
fn step_up(c: f64) -> u64 {
    1u64.wrapping_sub(u64::from(c < 0.0) << 1)
}

/// `c`, a result rounded to the nearest, made the result rounded as
/// asked. `residue` is what the rounding left out: the exact result less
/// `c`. `nearer` says whether the exact result is nearer nought than `c`.
#[inline(always)]
fn moved(c: f64, residue: f64, nearer: bool, mode: Rounding) -> f64 {
    // Which way what was left out points is as good as chance, and the
    // compiler is told so, that it makes no turn of it.
    // The mode changes seldom, and the turn on it is guessed rightly.
    let step = match mode {
        Rounding::Nearest => 0,
        Rounding::Down => select_unpredictable(residue < 0.0, step_down(c), 0),
        Rounding::Up => select_unpredictable(residue > 0.0, step_up(c), 0),
        // The next number nearer nought has bits one less, whatever its
        // sign.
        Rounding::TowardsNought => select_unpredictable(nearer, u64::MAX, 0),
    };
    f64::from_bits(c.to_bits().wrapping_add(step))
}

/// A result of any sign rounded as asked.
#[inline(always)]
fn rounded(c: f64, residue: f64, mode: Rounding) -> f64 {
    let nearer = ((residue > 0.0) & (c < 0.0)) | ((residue < 0.0) & (c > 0.0));
    moved(c, residue, nearer, mode)
}

/// The same for a result that is never below nought.
#[inline(always)]
fn rounded_positive(c: f64, residue: f64, mode: Rounding) -> f64 {
    moved(c, residue, residue < 0.0, mode)
}

/// `a + b`, rounded as asked.
#[inline(always)]
pub fn add(a: f64, b: f64, mode: Rounding) -> f64 {
    let (a, b) = (no_tiny(a), no_tiny(b));
    let c = a + b;
    // A sum that is exactly nought is minus nought when rounding down,
    // unless both numbers added were plus nought. Rounded to the nearest
    // it comes out as plus nought, so it is put right here. It is rare,
    // and so a turn the processor guesses rightly.
    if c == 0.0 && mode == Rounding::Down {
        return if a.to_bits() == 0 && b.to_bits() == 0 {
            0.0
        } else {
            -0.0
        };
    }
    if mode == Rounding::Nearest {
        return no_tiny(c);
    }
    no_tiny(rounded(c, sum_residue(a, b, c), mode))
}

/// `a - b`, rounded as asked: `a` and minus `b`, added.
#[inline(always)]
pub fn sub(a: f64, b: f64, mode: Rounding) -> f64 {
    add(a, -b, mode)
}

/// `a * b`, rounded as asked. In a program both are above nought.
#[inline(always)]
pub fn mul(a: f64, b: f64, mode: Rounding) -> f64 {
    let (a, b) = (no_tiny(a), no_tiny(b));
    let c = a * b;
    if mode == Rounding::Nearest {
        return no_tiny(c);
    }
    no_tiny(rounded_positive(c, product_residue(a, b, c), mode))
}

/// `a / b`, rounded as asked. In a program both are above nought.
#[inline(always)]
pub fn div(a: f64, b: f64, mode: Rounding) -> f64 {
    let (a, b) = (no_tiny(a), no_tiny(b));
    let c = a / b;
    // What is left out of the quotient shows in a - c * b.
    if mode == Rounding::Nearest {
        return no_tiny(c);
    }
    no_tiny(rounded_positive(c, -product_residue(c, b, a), mode))
}

/// The square root of `a`, rounded as asked.
#[inline(always)]
pub fn sqrt(a: f64, mode: Rounding) -> f64 {
    let a = no_tiny(a);
    let c = a.sqrt();
    // What is left out of the root shows in a - c * c.
    if mode == Rounding::Nearest {
        return no_tiny(c);
    }
    no_tiny(rounded_positive(c, -product_residue(c, c, a), mode))
}
