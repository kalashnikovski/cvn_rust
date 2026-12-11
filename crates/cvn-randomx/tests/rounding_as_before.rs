//! The rounding arithmetic gives, bit for bit, what it gave before it was
//! made quicker.
//!
//! A hash is made of a million of these sums, and three in four of them
//! are rounded some other way than to the nearest. On 11 December 2026
//! they were written again without the turns a processor has to guess at
//! (see `PORTING.md`, "The built-in miner's speed"). `as_before` below is
//! the arithmetic as it stood until then, word for word; it is held
//! against the new on the numbers a program can hold and on many it
//! cannot.

use cvn_randomx::float::{self, Rounding};

/// The arithmetic as it was until 11 December 2026.
#[allow(dead_code)]
mod as_before {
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
    pub fn add(a: f64, b: f64, mode: cvn_randomx::float::Rounding) -> f64 {
        let (a, b) = (no_tiny(a), no_tiny(b));
        let c = a + b;
        no_tiny(match mode {
            cvn_randomx::float::Rounding::Nearest => c,
            // A sum that is exactly nought is minus nought when rounding down,
            // unless both numbers added were plus nought. Rounded to the
            // nearest it comes out as plus nought, so it is put right here.
            cvn_randomx::float::Rounding::Down if c == 0.0 => {
                if a.to_bits() == 0 && b.to_bits() == 0 {
                    0.0
                } else {
                    -0.0
                }
            }
            cvn_randomx::float::Rounding::Down => next_down_if(sum_residue(a, b, c), c),
            cvn_randomx::float::Rounding::Up => next_up_if(sum_residue(a, b, c), c),
            cvn_randomx::float::Rounding::TowardsNought => {
                next_towards_nought_if(sum_residue(a, b, c), c)
            }
        })
    }

    /// `a - b`, rounded as asked: `a` and minus `b`, added.
    pub fn sub(a: f64, b: f64, mode: cvn_randomx::float::Rounding) -> f64 {
        add(a, -b, mode)
    }

    /// `a * b`, rounded as asked. In a program both are above nought.
    pub fn mul(a: f64, b: f64, mode: cvn_randomx::float::Rounding) -> f64 {
        let (a, b) = (no_tiny(a), no_tiny(b));
        let c = a * b;
        no_tiny(match mode {
            cvn_randomx::float::Rounding::Nearest => c,
            cvn_randomx::float::Rounding::Down => next_down_if(product_residue(a, b, c), c),
            cvn_randomx::float::Rounding::Up => next_up_if(product_residue(a, b, c), c),
            cvn_randomx::float::Rounding::TowardsNought => {
                next_towards_nought_if_positive(product_residue(a, b, c), c)
            }
        })
    }

    /// `a / b`, rounded as asked. In a program both are above nought.
    pub fn div(a: f64, b: f64, mode: cvn_randomx::float::Rounding) -> f64 {
        let (a, b) = (no_tiny(a), no_tiny(b));
        let c = a / b;
        no_tiny(match mode {
            cvn_randomx::float::Rounding::Nearest => c,
            // What is left out of the quotient shows in a - c * b.
            cvn_randomx::float::Rounding::Down => next_down_if(-product_residue(c, b, a), c),
            cvn_randomx::float::Rounding::Up => next_up_if(-product_residue(c, b, a), c),
            cvn_randomx::float::Rounding::TowardsNought => {
                next_towards_nought_if_positive(-product_residue(c, b, a), c)
            }
        })
    }

    /// The square root of `a`, rounded as asked.
    pub fn sqrt(a: f64, mode: cvn_randomx::float::Rounding) -> f64 {
        let a = no_tiny(a);
        let c = a.sqrt();
        no_tiny(match mode {
            cvn_randomx::float::Rounding::Nearest => c,
            // What is left out of the root shows in a - c * c.
            cvn_randomx::float::Rounding::Down => next_down_if(-product_residue(c, c, a), c),
            cvn_randomx::float::Rounding::Up => next_up_if(-product_residue(c, c, a), c),
            cvn_randomx::float::Rounding::TowardsNought => {
                next_towards_nought_if_positive(-product_residue(c, c, a), c)
            }
        })
    }
}

const MODES: [Rounding; 4] = [
    Rounding::Nearest,
    Rounding::Down,
    Rounding::Up,
    Rounding::TowardsNought,
];

/// Numbers made up from a count, the same every time.
struct MadeUp(u64);

impl MadeUp {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A number of any kind: any sign, any exponent, any digits.
    fn any(&mut self) -> f64 {
        f64::from_bits(self.next())
    }

    /// A number as an F register holds one: a whole number of 32 bits,
    /// or a sum or difference of a few.
    fn as_f_holds(&mut self) -> f64 {
        let whole = f64::from(self.next() as i32);
        match self.next() % 4 {
            0 => whole,
            1 => whole + f64::from(self.next() as i32) * 4_294_967_296.0,
            2 => whole * 0.5 + f64::from_bits(0x4130_0000_0000_0000 | (self.next() >> 12)),
            _ => -whole,
        }
    }

    /// A number as an E or A register holds one: above nought, with an
    /// exponent a program can give it.
    fn as_e_holds(&mut self) -> f64 {
        let exponent = 0x300 + self.next() % 0x2ff;
        f64::from_bits((exponent << 52) | (self.next() >> 12))
    }

    /// Two numbers close to each other, whose difference is small beside
    /// them.
    fn close_pair(&mut self) -> (f64, f64) {
        let one = self.as_e_holds();
        let steps = self.next() % 5;
        (one, f64::from_bits(one.to_bits() + steps))
    }
}

/// Numbers at the edges: noughts, the smallest and largest there are,
/// what is no number at all.
fn edges() -> Vec<f64> {
    let mut edges = vec![
        0.0,
        -0.0,
        1.0,
        -1.0,
        2.0,
        0.5,
        3.0,
        1.0 / 3.0,
        f64::MAX,
        f64::MIN,
        f64::MIN_POSITIVE,
        -f64::MIN_POSITIVE,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
        f64::EPSILON,
        1.0 + f64::EPSILON,
        1.0 - f64::EPSILON / 2.0,
        4_294_967_296.0,
        -2_147_483_648.0,
        2_147_483_647.0,
    ];
    // Numbers too small to hold in full, and their neighbours.
    for bits in [1u64, 2, 0x000f_ffff_ffff_ffff, 0x0010_0000_0000_0001] {
        edges.push(f64::from_bits(bits));
        edges.push(-f64::from_bits(bits));
    }
    // The largest and the next to it, and numbers whose product or sum
    // is at the edge of what can be held.
    for bits in [
        0x7fef_ffff_ffff_fffeu64,
        0x5fe0_0000_0000_0000,
        0x5ff0_0000_0000_0001,
    ] {
        edges.push(f64::from_bits(bits));
    }
    edges
}

fn same(now: f64, before: f64, what: &str, a: f64, b: f64, mode: Rounding) {
    // Which of the bit patterns that are no number comes out of a sum or
    // product is not laid down, and may change with how the code is built.
    assert!(
        now.to_bits() == before.to_bits() || (now.is_nan() && before.is_nan()),
        "{what} of {a:e} ({:#018x}) and {b:e} ({:#018x}) rounded {mode:?}: now {now:e} ({:#018x}), before {before:e} ({:#018x})",
        a.to_bits(),
        b.to_bits(),
        now.to_bits(),
        before.to_bits()
    );
}

fn held_against_before(a: f64, b: f64) {
    for mode in MODES {
        same(
            float::add(a, b, mode),
            as_before::add(a, b, mode),
            "the sum",
            a,
            b,
            mode,
        );
        same(
            float::sub(a, b, mode),
            as_before::sub(a, b, mode),
            "the difference",
            a,
            b,
            mode,
        );
        same(
            float::mul(a, b, mode),
            as_before::mul(a, b, mode),
            "the product",
            a,
            b,
            mode,
        );
        same(
            float::div(a, b, mode),
            as_before::div(a, b, mode),
            "the quotient",
            a,
            b,
            mode,
        );
        same(
            float::sqrt(a, mode),
            as_before::sqrt(a, mode),
            "the root",
            a,
            a,
            mode,
        );
    }
}

#[test]
fn every_pair_of_numbers_at_the_edges_is_rounded_as_before() {
    let edges = edges();
    for a in &edges {
        for b in &edges {
            held_against_before(*a, *b);
        }
    }
}

#[test]
fn the_numbers_a_program_holds_are_rounded_as_before() {
    let mut made_up = MadeUp(0x9e37_79b9_7f4a_7c15);
    for _ in 0..400_000 {
        let (f, other_f) = (made_up.as_f_holds(), made_up.as_f_holds());
        held_against_before(f, other_f);
        let (e, a) = (made_up.as_e_holds(), made_up.as_e_holds());
        held_against_before(e, a);
        held_against_before(f, a);
        let (one, close) = made_up.close_pair();
        held_against_before(one, close);
        held_against_before(one, -close);
    }
}

#[test]
fn numbers_of_any_kind_are_rounded_as_before() {
    let mut made_up = MadeUp(0xc2b2_ae3d_27d4_eb4f);
    let edges = edges();
    for round in 0..400_000usize {
        let (a, b) = (made_up.any(), made_up.any());
        held_against_before(a, b);
        held_against_before(a, edges[round % edges.len()]);
        held_against_before(edges[round % edges.len()], b);
    }
}
