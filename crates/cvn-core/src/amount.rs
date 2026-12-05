//! Amounts of CVN, held as whole units.
//!
//! Every amount in the rules is a whole number of units, 100,000,000 to one
//! CVN. Nothing in the rules uses fractions. Decimal CVN numbers appear only
//! where a person reads or types one.

use std::fmt;

/// The number of smallest units in one CVN.
pub const UNITS_PER_CVN: i64 = 100_000_000;

/// The largest amount any rule will accept or add up.
pub const MAX_AMOUNT_UNITS: i64 = 2_100_000_000 * UNITS_PER_CVN;

/// Why an amount could not be read or added.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AmountError {
    #[error("no amount given")]
    Missing,
    #[error("{} is not a number", quoted(.0))]
    NotANumber(String),
    #[error("CVN has at most 8 decimal places")]
    TooManyDecimals,
    #[error("that is more CVN than can exist")]
    MoreThanCanExist,
    #[error("amounts add up to more than can exist")]
    SumTooLarge,
}

/// A quantity of CVN held as whole units.
///
/// An amount read from a message that was not written as plain digits is
/// kept as "unusable": reading the message does not fail, and the rules then
/// refuse whatever carries it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Amount {
    units: i64,
    unusable: bool,
}

impl Amount {
    /// An amount of this many units.
    pub const fn from_units(units: i64) -> Self {
        Amount {
            units,
            unusable: false,
        }
    }

    /// The value of an amount that could not be read.
    pub const fn unusable() -> Self {
        Amount {
            units: 0,
            unusable: true,
        }
    }

    /// The amount as a whole number of units. Nought for an unusable one.
    pub const fn units(self) -> i64 {
        self.units
    }

    /// Whether this may be the amount of a coin: at least one unit and no
    /// more than can exist.
    pub fn is_spendable(self) -> bool {
        !self.unusable && (1..=MAX_AMOUNT_UNITS).contains(&self.units)
    }

    /// Whether this may be a fee: nought or more, and no more than can exist.
    pub fn is_valid_fee(self) -> bool {
        !self.unusable && (0..=MAX_AMOUNT_UNITS).contains(&self.units)
    }

    /// The amount as it goes into hashes and signatures.
    pub fn hash_text(self) -> String {
        self.units.to_string()
    }

    /// An amount as it stands in a message: the text of a JSON number.
    /// Anything but plain digits within range gives an unusable amount.
    pub fn from_message_number(literal: &str) -> Self {
        match parse_whole_units(literal.trim()) {
            Some(units) => Amount::from_units(units),
            None => Amount::unusable(),
        }
    }
}

impl fmt::Display for Amount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&format_units(self.units))
    }
}

/// Reads plain digits: no sign, decimal point, exponent or quotes.
fn parse_whole_units(text: &str) -> Option<i64> {
    if text.is_empty() || text.len() > 19 || !text.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    text.parse::<i64>()
        .ok()
        .filter(|units| *units <= MAX_AMOUNT_UNITS)
}

/// Adds two amounts in units, refusing totals no real balance can reach.
pub fn add_units(a: i64, b: i64) -> Result<i64, AmountError> {
    if a < 0 || b < 0 || a > MAX_AMOUNT_UNITS || b > MAX_AMOUNT_UNITS || a + b > MAX_AMOUNT_UNITS {
        return Err(AmountError::SumTooLarge);
    }
    Ok(a + b)
}

/// Writes units as a CVN number with up to eight decimals.
///
/// The lowest number there is has no positive twin, and what is written for
/// it is odd. That is what the Go program writes, and no amount in the rules
/// can be that number.
pub fn format_units(units: i64) -> String {
    let (sign, units) = if units < 0 {
        ("-", units.wrapping_neg())
    } else {
        ("", units)
    };
    let (whole, fraction) = (units / UNITS_PER_CVN, units % UNITS_PER_CVN);
    if fraction == 0 {
        return format!("{sign}{whole}");
    }
    format!("{sign}{whole}.{fraction:08}")
        .trim_end_matches('0')
        .to_string()
}

/// Reads an amount typed by a person, such as "1000", "0.5" or
/// "12.00000001", into units exactly. It never goes through a floating-point
/// number, so what was typed is what is sent.
pub fn parse_cvn(text: &str) -> Result<i64, AmountError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(AmountError::Missing);
    }
    let (whole, fraction, has_point) = match text.split_once('.') {
        Some((whole, fraction)) => (whole, fraction, true),
        None => (text, "", false),
    };
    // Go: `ParseCVN` reads a point with no digit on either side of it as
    // nought, since an empty whole part and an empty fraction each count as
    // "0". That is mended here: a point alone is not a number. ".5" and "5."
    // are read as before. (Number 9 in `PARITY.md`.)
    if has_point && whole.is_empty() && fraction.is_empty() {
        return Err(AmountError::NotANumber(text.to_string()));
    }
    let whole = if whole.is_empty() { "0" } else { whole };
    let mut fraction = if has_point && fraction.is_empty() {
        "0"
    } else {
        fraction
    };
    if !whole
        .bytes()
        .chain(fraction.bytes())
        .all(|c| c.is_ascii_digit())
    {
        return Err(AmountError::NotANumber(text.to_string()));
    }
    if fraction.len() > 8 {
        if !fraction[8..].trim_matches('0').is_empty() {
            return Err(AmountError::TooManyDecimals);
        }
        fraction = &fraction[..8];
    }
    if whole.len() > 11 {
        return Err(AmountError::MoreThanCanExist);
    }
    let whole: i64 = whole
        .parse()
        .map_err(|_| AmountError::NotANumber(text.to_string()))?;
    let fraction: i64 = if fraction.is_empty() {
        0
    } else {
        // At most eight digits, all checked above.
        format!("{fraction:0<8}").parse().unwrap_or(0)
    };
    // Checked before multiplying: eleven digits of whole coins can be more
    // than the numbers used here hold.
    if whole > MAX_AMOUNT_UNITS / UNITS_PER_CVN {
        return Err(AmountError::MoreThanCanExist);
    }
    let units = whole * UNITS_PER_CVN + fraction;
    if units > MAX_AMOUNT_UNITS {
        return Err(AmountError::MoreThanCanExist);
    }
    Ok(units)
}

/// Whether Go's `%q` writes a character as an escape though it is no
/// control character: a space that is not the plain one, a character that
/// only steers how others are laid out (a zero-width space, a soft hyphen,
/// a mark of reading direction, a tag), and one for private use. These
/// kinds are fixed lists in Unicode and are written out here. One kind is
/// not: a code that stands for no character yet. Go escapes those by its
/// own table of the year, and this program shows them as they are.
fn shown_as_an_escape(c: char) -> bool {
    matches!(
        c as u32,
        // Spaces and separators other than the plain space.
        0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000
        // Characters that only steer the layout.
        | 0xad | 0x600..=0x605 | 0x61c | 0x6dd | 0x70f | 0x890 | 0x891 | 0x8e2 | 0x180e
        | 0x200b..=0x200f | 0x202a..=0x202e | 0x2060..=0x2064 | 0x2066..=0x206f | 0xfeff
        | 0xfff9..=0xfffb | 0x110bd | 0x110cd | 0x13430..=0x1343f | 0x1bca0..=0x1bca3
        | 0x1d173..=0x1d17a | 0xe0001 | 0xe0020..=0xe007f
        // Private use.
        | 0xe000..=0xf8ff | 0xf0000..=0xffffd | 0x100000..=0x10fffd
    )
}

/// A text in double quotes, as the Go program shows one in a message to a
/// person. Characters that cannot be shown are written as escapes.
pub fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{7}' => out.push_str("\\a"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{b}' => out.push_str("\\v"),
            c if c.is_control() && (c as u32) < 0x80 => {
                out.push_str(&format!("\\x{:02x}", c as u32))
            }
            c if c.is_control() || shown_as_an_escape(c) => {
                if (c as u32) < 0x10000 {
                    out.push_str(&format!("\\u{:04x}", c as u32))
                } else {
                    out.push_str(&format!("\\U{:08x}", c as u32))
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
