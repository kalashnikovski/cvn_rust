//! Reading and writing JSON the way the Go program does.
//!
//! Two programs that read the same message differently can come to hold
//! different blocks. So a message is read here exactly as the Go program's
//! own reader reads it, with all of that reader's habits:
//!
//! - A field's name is matched whatever its capitals, and two characters
//!   that are not letters of the alphabet count as letters: the Kelvin sign
//!   as `k` and the long s as `s`.
//! - A field given twice is read twice, in order, into the same place. The
//!   second reading changes only what it mentions, so what the first one set
//!   and the second leaves out stays.
//! - A list read a second time is read over the items already there, item by
//!   item. Items it no longer reaches are cut off but not forgotten: a third
//!   reading that reaches them again finds them as they were.
//! - `null` leaves a number, a text or an object as it was, and empties a
//!   list.
//! - A field the reader does not know is passed over, whatever it holds.
//! - Bytes that are not valid text become the replacement character, one for
//!   each byte.
//!
//! The answer files hold cases for each of these.

use std::collections::BTreeMap;
use std::ops::Deref;

/// How deep objects and lists may be nested in a message.
pub const MAX_DEPTH: usize = 10_000;

/// Why a message could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum JsonError {
    #[error("the message is not well-formed JSON at byte {0}")]
    Syntax(usize),
    #[error("the message ends before it is complete")]
    UnexpectedEnd,
    #[error("the message holds things inside things more than {MAX_DEPTH} deep")]
    TooDeep,
    #[error("the field {0} holds a value of the wrong kind")]
    WrongKind(&'static str),
    #[error("the field {0} holds a number that does not fit it")]
    NumberDoesNotFit(&'static str),
    #[error("the field {0} is not base64")]
    NotBase64(&'static str),
}

// ---------------------------------------------------------------------------
// Checking that a message is well-formed
// ---------------------------------------------------------------------------

fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | b'\n')
}

/// Checks the whole text before any of it is read, as the Go reader does.
/// It keeps its own list of what it is inside of, so a message nested
/// thousands deep cannot exhaust the program's stack.
fn check_well_formed(data: &[u8]) -> Result<(), JsonError> {
    #[derive(Clone, Copy, PartialEq)]
    enum Expect {
        Value,
        ValueOrListEnd,
        NameOrObjectEnd,
        Name,
        Colon,
        CommaOrEnd,
        Nothing,
    }
    let after_value = |inside: &[u8]| {
        if inside.is_empty() {
            Expect::Nothing
        } else {
            Expect::CommaOrEnd
        }
    };

    let mut inside: Vec<u8> = Vec::new();
    let mut expect = Expect::Value;
    let mut at = 0;
    loop {
        while at < data.len() && is_space(data[at]) {
            at += 1;
        }
        let Some(&c) = data.get(at) else {
            return if expect == Expect::Nothing {
                Ok(())
            } else {
                Err(JsonError::UnexpectedEnd)
            };
        };
        match expect {
            Expect::Nothing => return Err(JsonError::Syntax(at)),
            Expect::Value | Expect::ValueOrListEnd => match c {
                b']' if expect == Expect::ValueOrListEnd => {
                    inside.pop();
                    at += 1;
                    expect = after_value(&inside);
                }
                b'{' | b'[' => {
                    inside.push(c);
                    if inside.len() > MAX_DEPTH {
                        return Err(JsonError::TooDeep);
                    }
                    at += 1;
                    expect = if c == b'{' {
                        Expect::NameOrObjectEnd
                    } else {
                        Expect::ValueOrListEnd
                    };
                }
                b'"' => {
                    at = end_of_string(data, at)?;
                    expect = after_value(&inside);
                }
                b'-' | b'0'..=b'9' => {
                    at = end_of_number(data, at)?;
                    expect = after_value(&inside);
                }
                b't' | b'f' | b'n' => {
                    let word: &[u8] = match c {
                        b't' => b"true",
                        b'f' => b"false",
                        _ => b"null",
                    };
                    let rest = &data[at..];
                    if !rest.starts_with(word) {
                        return Err(if word.starts_with(rest) {
                            JsonError::UnexpectedEnd
                        } else {
                            JsonError::Syntax(at)
                        });
                    }
                    at += word.len();
                    expect = after_value(&inside);
                }
                _ => return Err(JsonError::Syntax(at)),
            },
            Expect::NameOrObjectEnd | Expect::Name => match c {
                b'}' if expect == Expect::NameOrObjectEnd => {
                    inside.pop();
                    at += 1;
                    expect = after_value(&inside);
                }
                b'"' => {
                    at = end_of_string(data, at)?;
                    expect = Expect::Colon;
                }
                _ => return Err(JsonError::Syntax(at)),
            },
            Expect::Colon => {
                if c != b':' {
                    return Err(JsonError::Syntax(at));
                }
                at += 1;
                expect = Expect::Value;
            }
            Expect::CommaOrEnd => match (c, inside.last()) {
                (b',', Some(b'{')) => {
                    at += 1;
                    expect = Expect::Name;
                }
                (b',', Some(b'[')) => {
                    at += 1;
                    expect = Expect::Value;
                }
                (b'}', Some(b'{')) | (b']', Some(b'[')) => {
                    inside.pop();
                    at += 1;
                    expect = after_value(&inside);
                }
                _ => return Err(JsonError::Syntax(at)),
            },
        }
    }
}

/// Given the opening quote of a text, returns the place just after its
/// closing quote.
fn end_of_string(data: &[u8], start: usize) -> Result<usize, JsonError> {
    let mut at = start + 1;
    loop {
        match data.get(at) {
            None => return Err(JsonError::UnexpectedEnd),
            Some(b'"') => return Ok(at + 1),
            Some(b'\\') => match data.get(at + 1) {
                None => return Err(JsonError::UnexpectedEnd),
                Some(b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') => at += 2,
                Some(b'u') => {
                    for digit in 2..6 {
                        match data.get(at + digit) {
                            None => return Err(JsonError::UnexpectedEnd),
                            Some(c) if c.is_ascii_hexdigit() => {}
                            Some(_) => return Err(JsonError::Syntax(at + digit)),
                        }
                    }
                    at += 6;
                }
                Some(_) => return Err(JsonError::Syntax(at + 1)),
            },
            Some(c) if *c < 0x20 => return Err(JsonError::Syntax(at)),
            Some(_) => at += 1,
        }
    }
}

/// Given the first character of a number, returns the place just after it.
fn end_of_number(data: &[u8], start: usize) -> Result<usize, JsonError> {
    let mut at = start;
    let digits = |from: usize| -> Result<usize, JsonError> {
        let mut end = from;
        while data.get(end).is_some_and(u8::is_ascii_digit) {
            end += 1;
        }
        if end == from {
            return Err(if from == data.len() {
                JsonError::UnexpectedEnd
            } else {
                JsonError::Syntax(from)
            });
        }
        Ok(end)
    };
    if data.get(at) == Some(&b'-') {
        at += 1;
    }
    // A nought stands alone; any other number starts with 1 to 9.
    at = if data.get(at) == Some(&b'0') {
        at + 1
    } else {
        digits(at)?
    };
    if data.get(at) == Some(&b'.') {
        at = digits(at + 1)?;
    }
    if matches!(data.get(at), Some(b'e' | b'E')) {
        at += 1;
        if matches!(data.get(at), Some(b'+' | b'-')) {
            at += 1;
        }
        at = digits(at)?;
    }
    Ok(at)
}

// ---------------------------------------------------------------------------
// Reading a message that is known to be well-formed
// ---------------------------------------------------------------------------

/// What kind of value comes next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Null,
    Bool,
    Number,
    Text,
    List,
    Object,
}

/// Goes through a message from start to end. The message has been checked
/// before a reader is made, so the reader never meets anything malformed.
pub(crate) struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    /// Checks the whole message and starts at its beginning.
    pub(crate) fn new(data: &'a [u8]) -> Result<Self, JsonError> {
        check_well_formed(data)?;
        Ok(Reader { data, at: 0 })
    }

    fn skip_space(&mut self) {
        while self.data.get(self.at).copied().is_some_and(is_space) {
            self.at += 1;
        }
    }

    /// The next character that is not blank space, without moving past it.
    fn next_byte(&mut self) -> u8 {
        self.skip_space();
        self.data.get(self.at).copied().unwrap_or(b'n')
    }

    pub(crate) fn kind(&mut self) -> Kind {
        match self.next_byte() {
            b'{' => Kind::Object,
            b'[' => Kind::List,
            b'"' => Kind::Text,
            b't' | b'f' => Kind::Bool,
            b'n' => Kind::Null,
            _ => Kind::Number,
        }
    }

    /// Passes over one value, whatever it is and however deep it goes.
    pub(crate) fn skip(&mut self) {
        let mut depth = 0usize;
        loop {
            match self.next_byte() {
                b'"' => self.at = end_of_string(self.data, self.at).unwrap_or(self.data.len()),
                b'{' | b'[' => {
                    depth += 1;
                    self.at += 1;
                    continue;
                }
                b'}' | b']' => {
                    depth = depth.saturating_sub(1);
                    self.at += 1;
                }
                b',' | b':' => {
                    self.at += 1;
                    continue;
                }
                _ => {
                    while self
                        .data
                        .get(self.at)
                        .is_some_and(|c| !is_space(*c) && !matches!(c, b',' | b']' | b'}' | b':'))
                    {
                        self.at += 1;
                    }
                }
            }
            if depth == 0 {
                return;
            }
        }
    }

    /// The value that comes next, as it was written, and passes over it.
    pub(crate) fn raw(&mut self) -> Vec<u8> {
        self.skip_space();
        let start = self.at;
        self.skip();
        self.data[start..self.at].to_vec()
    }

    /// The text of the number that comes next.
    pub(crate) fn number(&mut self) -> &'a str {
        self.skip_space();
        let start = self.at;
        self.at = end_of_number(self.data, start).unwrap_or(self.data.len());
        std::str::from_utf8(&self.data[start..self.at]).unwrap_or("")
    }

    /// The text that comes next, with its escapes worked out. Bytes that are
    /// not valid text become the replacement character, one for each byte,
    /// and so does half of a two-part character that has no other half.
    pub(crate) fn text(&mut self) -> String {
        self.skip_space();
        let end = end_of_string(self.data, self.at).unwrap_or(self.data.len());
        let raw = &self.data[self.at + 1..end.saturating_sub(1)];
        self.at = end;
        unquoted(raw)
    }

    /// Goes through the fields of the object that comes next. `each` is
    /// given every field's name and must read or pass over its value.
    pub(crate) fn fields(
        &mut self,
        mut each: impl FnMut(&mut Self, &str) -> Result<(), JsonError>,
    ) -> Result<(), JsonError> {
        self.skip_space();
        self.at += 1; // the opening brace
        loop {
            match self.next_byte() {
                b'}' => {
                    self.at += 1;
                    return Ok(());
                }
                b',' => self.at += 1,
                _ => {
                    let name = self.text();
                    self.skip_space();
                    self.at += 1; // the colon
                    self.skip_space();
                    let before = self.at;
                    each(self, &name)?;
                    if self.at == before {
                        self.skip();
                    }
                }
            }
        }
    }

    /// Goes through the items of the list that comes next and returns how
    /// many there were. `each` is given every item's place in the list and
    /// must read or pass over it.
    pub(crate) fn items(
        &mut self,
        mut each: impl FnMut(&mut Self, usize) -> Result<(), JsonError>,
    ) -> Result<usize, JsonError> {
        self.skip_space();
        self.at += 1; // the opening bracket
        let mut count = 0;
        loop {
            match self.next_byte() {
                b']' => {
                    self.at += 1;
                    return Ok(count);
                }
                b',' => self.at += 1,
                _ => {
                    let before = self.at;
                    each(self, count)?;
                    if self.at == before {
                        self.skip();
                    }
                    count += 1;
                }
            }
        }
    }

    /// Whether the whole message has been read.
    #[cfg(test)]
    pub(crate) fn at_end(&mut self) -> bool {
        self.skip_space();
        self.at >= self.data.len()
    }
}

/// One character from the front of some bytes, and how many bytes it took.
/// Bytes that do not start a valid character give the replacement character
/// and count as one byte.
fn first_char(bytes: &[u8]) -> (char, usize) {
    let length = match bytes.first() {
        Some(0x00..=0x7f) => 1,
        Some(0xc2..=0xdf) => 2,
        Some(0xe0..=0xef) => 3,
        Some(0xf0..=0xf4) => 4,
        _ => return (char::REPLACEMENT_CHARACTER, 1),
    };
    match bytes
        .get(..length)
        .and_then(|part| std::str::from_utf8(part).ok())
        .and_then(|text| text.chars().next())
    {
        Some(c) => (c, length),
        None => (char::REPLACEMENT_CHARACTER, 1),
    }
}

fn four_hex_digits(bytes: &[u8]) -> Option<u32> {
    let digits = std::str::from_utf8(bytes.get(..4)?).ok()?;
    u32::from_str_radix(digits, 16).ok()
}

/// The inside of a quoted text, with its escapes worked out.
fn unquoted(raw: &[u8]) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut at = 0;
    while at < raw.len() {
        if raw[at] != b'\\' {
            let (c, length) = first_char(&raw[at..]);
            out.push(c);
            at += length;
            continue;
        }
        let escape = raw.get(at + 1).copied().unwrap_or(b'\\');
        at += 2;
        match escape {
            b'b' => out.push('\u{8}'),
            b'f' => out.push('\u{c}'),
            b'n' => out.push('\n'),
            b'r' => out.push('\r'),
            b't' => out.push('\t'),
            b'u' => {
                let first = four_hex_digits(&raw[at..]).unwrap_or(0xfffd);
                at += 4;
                if !(0xd800..=0xdfff).contains(&first) {
                    out.push(char::from_u32(first).unwrap_or(char::REPLACEMENT_CHARACTER));
                    continue;
                }
                // Half of a two-part character. The other half must follow at
                // once, also as an escape; if it does not, this half becomes
                // the replacement character and what follows is read afresh.
                let second = match raw.get(at..at + 2) {
                    Some(b"\\u") => four_hex_digits(&raw[at + 2..]),
                    _ => None,
                };
                match second {
                    Some(second) if first < 0xdc00 && (0xdc00..=0xdfff).contains(&second) => {
                        let joined = 0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00);
                        out.push(char::from_u32(joined).unwrap_or(char::REPLACEMENT_CHARACTER));
                        at += 6;
                    }
                    _ => out.push(char::REPLACEMENT_CHARACTER),
                }
            }
            other => out.push(char::from(other)), // a quote, a backslash or a slash
        }
    }
    out
}

/// Whether a field's name in a message is the name `field`, as the Go reader
/// matches names: capitals do not matter, and the Kelvin sign and the long s
/// pass for `k` and `s`.
pub(crate) fn names_field(name: &str, field: &str) -> bool {
    fn folded(c: char) -> char {
        match c {
            '\u{212a}' => 'K',
            '\u{17f}' => 'S',
            c => c.to_ascii_uppercase(),
        }
    }
    name == field || name.chars().map(folded).eq(field.chars().map(folded))
}

// ---------------------------------------------------------------------------
// Reading each kind of field
// ---------------------------------------------------------------------------

/// Reads a whole number that may be below nought. `null` changes nothing.
pub(crate) fn read_i64(
    reader: &mut Reader,
    into: &mut i64,
    field: &'static str,
) -> Result<(), JsonError> {
    match reader.kind() {
        Kind::Null => reader.skip(),
        Kind::Number => {
            *into = reader
                .number()
                .parse()
                .map_err(|_| JsonError::NumberDoesNotFit(field))?
        }
        _ => return Err(JsonError::WrongKind(field)),
    }
    Ok(())
}

/// Reads a whole number that is nought or more and fits in 32 bits.
pub(crate) fn read_u32(
    reader: &mut Reader,
    into: &mut u32,
    field: &'static str,
) -> Result<(), JsonError> {
    match reader.kind() {
        Kind::Null => reader.skip(),
        Kind::Number => {
            *into = reader
                .number()
                .parse()
                .map_err(|_| JsonError::NumberDoesNotFit(field))?
        }
        _ => return Err(JsonError::WrongKind(field)),
    }
    Ok(())
}

/// How many digits of a number Go's reader looks at first.
const GO_DIGITS_AT_FIRST: usize = 19;
/// How many digits of a number Go's reader keeps when it reads it in full.
const GO_DIGITS_KEPT: usize = 800;

/// An exponent as the Go program counts it.
///
/// Go's reader of numbers goes through an exponent's digits and stops
/// adding them once the figure has reached 10,000
/// (`if e < 10000 { e = e*10 + digit }`). So an exponent of 100000 is read
/// as 10000, and `0.000...1e100000`, which is one, is read as nought.
fn exponent_as_go_counts_it(exponent: &str) -> i64 {
    let (sign, digits) = match exponent.as_bytes().first() {
        Some(b'-') => (-1, &exponent[1..]),
        Some(b'+') => (1, &exponent[1..]),
        _ => (1, exponent),
    };
    let mut counted = 0i64;
    for digit in digits.bytes().filter(u8::is_ascii_digit) {
        if counted < 10_000 {
            counted = counted * 10 + i64::from(digit - b'0');
        }
    }
    sign * counted
}

/// The number nearest to a number written out, or nothing if the text is
/// not one the reader can take. Rust's own reader gives the nearest number
/// there is for any text, however long.
fn nearest(written: &str) -> Option<f64> {
    written.parse().ok()
}

/// A number with a fraction or an exponent, read as the Go program reads
/// it. Nothing for a number the Go program refuses as too large to hold.
///
/// For almost every text this is the nearest number there is, which is what
/// Rust's own reader gives. Go's reader (`strconv.ParseFloat`; in Go 1.27.4
/// the code is `atof64`, `readFloat` and `decimal.set` in
/// `internal/strconv/atof.go`) leaves that in two places, and both are
/// kept, because a transfer's size must be nought: a block one program
/// reads as carrying a size of nought and the other as carrying another
/// size is a block one accepts and the other refuses.
///
/// - An exponent is counted only up to 10,000 (`exponent_as_go_counts_it`).
/// - Go looks first at the first 19 digits. If the number they make and the
///   number one above it come to the same answer, that is the answer. If
///   not, Go reads the text again into a store of 800 digits, and takes the
///   point to stand after the last digit it stored. A number with more than
///   800 digits before its point is then read as a number that many times
///   ten smaller.
///
/// The steps below are Go's, in Go's order.
fn float_as_go_reads_it(number: &str) -> Option<f64> {
    let (negative, unsigned) = match number.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, number),
    };
    let signed = |value: f64| if negative { -value } else { value };
    let (mantissa, exponent) = match unsigned.find(['e', 'E']) {
        Some(at) => (
            &unsigned[..at],
            exponent_as_go_counts_it(&unsigned[at + 1..]),
        ),
        None => (unsigned, 0),
    };
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));

    // The digits from the first that is not nought, and where the point
    // stands among them: so many digits after the first. Below nought when
    // noughts follow the point.
    let leading = whole
        .bytes()
        .chain(fraction.bytes())
        .take_while(|digit| *digit == b'0')
        .count();
    let digits: String = whole
        .chars()
        .chain(fraction.chars())
        .skip(leading)
        .collect();
    if digits.is_empty() {
        return Some(signed(0.0));
    }
    let point = whole.len() as i64 - leading as i64;

    // The first look: the first 19 digits, and ten to what power.
    let first = &digits[..digits.len().min(GO_DIGITS_AT_FIRST)];
    let more_than_first = digits.bytes().skip(first.len()).any(|digit| digit != b'0');
    let power = point + exponent - first.len() as i64;
    // Go answers these two without working the number out. Neither can
    // change an answer: 19 digits times ten to the 311th is too large to
    // hold, and times ten to the minus 346th is too small to tell from
    // nought.
    if power > 310 {
        return None;
    }
    if power < -345 {
        return Some(signed(0.0));
    }
    let first: u64 = first.parse().ok()?;
    let from_first = nearest(&format!("{first}e{power}"))?;
    if !more_than_first || Some(from_first) == nearest(&format!("{}e{power}", first + 1)) {
        return from_first.is_finite().then(|| signed(from_first));
    }

    // The second look: 800 digits, a mark if anything but noughts was left
    // out, and the point after the last digit stored at the latest.
    let kept = &digits[..digits.len().min(GO_DIGITS_KEPT)];
    let more_than_kept = digits.bytes().skip(kept.len()).any(|digit| digit != b'0');
    let point = point.min(GO_DIGITS_KEPT as i64) + exponent;
    let mark = if more_than_kept { "1" } else { "" };
    let value = nearest(&format!("0.{kept}{mark}e{point}"))?;
    value.is_finite().then(|| signed(value))
}

/// Reads a number, as Go's library reads one, and notes when it was
/// written as anything but a plain `0`. `null` changes nothing but is noted. Once noted it stays noted, however often
/// the field is given.
pub(crate) fn read_f64_noting_its_form(
    reader: &mut Reader,
    into: &mut f64,
    oddly_written: &mut bool,
    field: &'static str,
) -> Result<(), JsonError> {
    match reader.kind() {
        Kind::Null => {
            *oddly_written = true;
            reader.skip();
        }
        Kind::Number => {
            let text = reader.number();
            if text != "0" {
                *oddly_written = true;
            }
            *into = float_as_go_reads_it(text).ok_or(JsonError::NumberDoesNotFit(field))?;
        }
        _ => return Err(JsonError::WrongKind(field)),
    }
    Ok(())
}

/// Reads a yes or no. `null` changes nothing.
pub(crate) fn read_bool(
    reader: &mut Reader,
    into: &mut bool,
    field: &'static str,
) -> Result<(), JsonError> {
    match reader.kind() {
        Kind::Null => reader.skip(),
        Kind::Bool => {
            *into = reader.next_byte() == b't';
            reader.skip();
        }
        _ => return Err(JsonError::WrongKind(field)),
    }
    Ok(())
}

/// Reads a text. `null` changes nothing.
pub(crate) fn read_text(
    reader: &mut Reader,
    into: &mut String,
    field: &'static str,
) -> Result<(), JsonError> {
    match reader.kind() {
        Kind::Null => reader.skip(),
        Kind::Text => *into = reader.text(),
        _ => return Err(JsonError::WrongKind(field)),
    }
    Ok(())
}

/// Reads an object, field by field. `null` changes nothing.
pub(crate) fn read_object(
    reader: &mut Reader,
    field: &'static str,
    each: impl FnMut(&mut Reader, &str) -> Result<(), JsonError>,
) -> Result<(), JsonError> {
    match reader.kind() {
        Kind::Null => reader.skip(),
        Kind::Object => reader.fields(each)?,
        _ => return Err(JsonError::WrongKind(field)),
    }
    Ok(())
}

/// Reads a list over the items already in `list`. `null` empties the list.
pub(crate) fn read_list<T: Default>(
    reader: &mut Reader,
    list: &mut GoList<T>,
    field: &'static str,
    mut each: impl FnMut(&mut Reader, &mut T) -> Result<(), JsonError>,
) -> Result<(), JsonError> {
    match reader.kind() {
        Kind::Null => {
            reader.skip();
            *list = GoList::null();
        }
        Kind::List => {
            let count = reader.items(|reader, place| {
                if place >= list.kept.len() {
                    list.kept.push(T::default());
                }
                list.len = list.len.max(place + 1);
                each(reader, &mut list.kept[place])
            })?;
            list.null = false;
            list.len = list.len.min(count);
            if count == 0 {
                list.kept.clear();
            }
        }
        _ => return Err(JsonError::WrongKind(field)),
    }
    Ok(())
}

/// Reads bytes: a text in base64, or a list of numbers from 0 to 255.
pub(crate) fn read_bytes(
    reader: &mut Reader,
    into: &mut GoList<u8>,
    field: &'static str,
) -> Result<(), JsonError> {
    match reader.kind() {
        Kind::Text => {
            let text = reader.text();
            *into =
                GoList::from(base64_decoded(text.as_bytes()).ok_or(JsonError::NotBase64(field))?);
            Ok(())
        }
        _ => read_list(reader, into, field, |reader, byte| match reader.kind() {
            Kind::Null => {
                reader.skip();
                Ok(())
            }
            Kind::Number => {
                *byte = reader
                    .number()
                    .parse()
                    .map_err(|_| JsonError::NumberDoesNotFit(field))?;
                Ok(())
            }
            _ => Err(JsonError::WrongKind(field)),
        }),
    }
}

/// Reads base64 in the standard alphabet. Padding is required, line ends
/// anywhere are passed over, and bits left over in the last digit are let be.
fn base64_decoded(text: &[u8]) -> Option<Vec<u8>> {
    fn value(c: u8) -> Option<u32> {
        Some(u32::from(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        }))
    }
    let mut input = text.iter().copied().filter(|c| !matches!(c, b'\r' | b'\n'));
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    loop {
        let mut digits = [0u32; 4];
        let mut count = 0;
        let mut padded = false;
        while count < 4 {
            let Some(c) = input.next() else { break };
            if c == b'=' {
                // Padding fills a group of two or three digits to four, and
                // nothing may follow it.
                if count < 2 || (count == 2 && input.next() != Some(b'=')) || input.next().is_some()
                {
                    return None;
                }
                padded = true;
                break;
            }
            digits[count] = value(c)?;
            count += 1;
        }
        if count == 0 {
            return Some(out);
        }
        if count == 1 || (count < 4 && !padded) {
            return None;
        }
        let bits = digits[0] << 18 | digits[1] << 12 | digits[2] << 6 | digits[3];
        let [_, first, second, third] = bits.to_be_bytes();
        out.extend_from_slice(&[first, second, third][..count - 1]);
        if count < 4 {
            return Some(out);
        }
    }
}

// ---------------------------------------------------------------------------
// A list as the Go program holds one
// ---------------------------------------------------------------------------

/// A list as the Go program holds one.
///
/// It differs from a plain list in two ways that show in what the program
/// reads and writes. A list that was never given, or was given as `null`, is
/// written as `null`, and an empty one as `[]`. And a list that is read a
/// second time and comes out shorter keeps the items it lost out of sight:
/// if it is read a third time and grows again, they come back as they were.
///
/// In every other way it is used as a slice of its items.
#[derive(Debug, Clone)]
pub struct GoList<T> {
    /// The items, followed by any that an earlier reading left behind.
    kept: Vec<T>,
    len: usize,
    null: bool,
}

impl<T> GoList<T> {
    /// A list that was never given.
    pub const fn null() -> Self {
        GoList {
            kept: Vec::new(),
            len: 0,
            null: true,
        }
    }

    /// Whether the list was never given, or was given as `null`.
    pub fn is_null(&self) -> bool {
        self.null
    }

    /// Adds an item at the end.
    pub fn push(&mut self, item: T) {
        self.kept.truncate(self.len);
        self.kept.push(item);
        self.len += 1;
        self.null = false;
    }

    /// The items, to be changed in place.
    pub fn as_mut_slice(&mut self) -> &mut [T] {
        &mut self.kept[..self.len]
    }
}

impl<T> Default for GoList<T> {
    fn default() -> Self {
        GoList::null()
    }
}

impl<T> From<Vec<T>> for GoList<T> {
    /// A list that holds these items. It is not `null` even when empty.
    fn from(items: Vec<T>) -> Self {
        GoList {
            len: items.len(),
            kept: items,
            null: false,
        }
    }
}

impl<T> Deref for GoList<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.kept[..self.len]
    }
}

impl<T: PartialEq> PartialEq for GoList<T> {
    /// Two lists are the same when they hold the same items and are both
    /// `null` or both not. Items out of sight do not count.
    fn eq(&self, other: &Self) -> bool {
        self.null == other.null && **self == **other
    }
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

/// Writes a text in quotes, with the same escapes the Go program writes.
pub(crate) fn write_text(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{0}'..='\u{1f}' | '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Writes a number that may have a fraction, as the Go program writes one.
pub(crate) fn write_f64(out: &mut String, value: f64) {
    let size = value.abs();
    if size != 0.0 && !(1e-6..1e21).contains(&size) {
        let text = format!("{value:e}");
        let (digits, exponent) = text.split_once('e').unwrap_or((&text, "0"));
        out.push_str(digits);
        out.push('e');
        if !exponent.starts_with('-') {
            out.push('+');
        }
        out.push_str(exponent);
    } else {
        out.push_str(&value.to_string());
    }
}

/// Writes bytes as base64 in the standard alphabet, with padding.
pub(crate) fn write_base64(out: &mut String, bytes: &[u8]) {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    out.push('"');
    for group in bytes.chunks(3) {
        let bits = u32::from(group[0]) << 16
            | u32::from(*group.get(1).unwrap_or(&0)) << 8
            | u32::from(*group.get(2).unwrap_or(&0));
        for digit in 0..4 {
            if digit <= group.len() {
                out.push(char::from(
                    ALPHABET[(bits >> (18 - 6 * digit) & 63) as usize],
                ));
            } else {
                out.push('=');
            }
        }
    }
    out.push('"');
}

// ---------------------------------------------------------------------------
// Small lists a node keeps in files of its own, or is sent by another node
// ---------------------------------------------------------------------------

/// Reads a list of texts, as the Go program reads one. `null` gives an empty
/// list, and a `null` in the list gives an empty text. Anything else that is
/// not a text refuses the whole list.
pub fn read_text_list(data: &[u8]) -> Result<Vec<String>, JsonError> {
    let mut reader = Reader::new(data)?;
    let mut list: GoList<String> = GoList::default();
    read_list(&mut reader, &mut list, "list", |reader, into| {
        read_text(reader, into, "list")
    })?;
    Ok(list.to_vec())
}

/// Reads a list of records, each a text and a whole number under the two
/// names given, as the Go program reads one. The Go reader's habits hold
/// here too: a name is matched whatever its capitals, a field given twice
/// is read twice, a field not known is passed over, and `null` in place of
/// a record gives an empty text and nought.
pub fn read_text_and_number_records(
    data: &[u8],
    text_name: &'static str,
    number_name: &'static str,
) -> Result<Vec<(String, i64)>, JsonError> {
    let mut reader = Reader::new(data)?;
    let mut list: GoList<(String, i64)> = GoList::default();
    read_list(&mut reader, &mut list, "list", |reader, into| {
        read_object(reader, "list", |reader, name| {
            if names_field(name, text_name) {
                read_text(reader, &mut into.0, text_name)
            } else if names_field(name, number_name) {
                read_i64(reader, &mut into.1, number_name)
            } else {
                Ok(())
            }
        })
    })?;
    Ok(list.to_vec())
}

/// One record of [`read_records`]: its whole numbers and its texts, each in
/// the order the names were given.
pub type Record = (Vec<i64>, Vec<String>);

/// Reads a list of records, each holding whole numbers and texts under the
/// names given, as the Go program reads one: a page of Bitcoin blocks from
/// a block explorer. The Go reader's habits hold here too: a name is
/// matched whatever its capitals, a field given twice is read twice, a
/// field not known is passed over, `null` in place of a number or a text
/// leaves it as it was, and `null` in place of a record gives noughts and
/// empty texts. A number with a fraction or an exponent, or one that does
/// not fit 64 bits, refuses the whole list, as does anything of the wrong
/// kind.
pub fn read_records(
    data: &[u8],
    number_names: &[&'static str],
    text_names: &[&'static str],
) -> Result<Vec<Record>, JsonError> {
    let mut reader = Reader::new(data)?;
    let mut list: GoList<Record> = GoList::default();
    read_list(&mut reader, &mut list, "list", |reader, into| {
        into.0.resize(number_names.len(), 0);
        into.1.resize(text_names.len(), String::new());
        read_object(reader, "list", |reader, name| {
            if let Some(place) = number_names
                .iter()
                .position(|field| names_field(name, field))
            {
                read_i64(reader, &mut into.0[place], number_names[place])
            } else if let Some(place) = text_names.iter().position(|field| names_field(name, field))
            {
                read_text(reader, &mut into.1[place], text_names[place])
            } else {
                Ok(())
            }
        })
    })?;
    let mut records = list.to_vec();
    // A `null` in place of a record leaves it as it was made: with nothing
    // in it yet.
    for record in &mut records {
        record.0.resize(number_names.len(), 0);
        record.1.resize(text_names.len(), String::new());
    }
    Ok(records)
}

/// Reads one record that holds a whole number and a text under the two
/// names given, as the Go program reads one: a block's height and
/// identifier in a few words between nodes, or a chain's height and work.
/// The Go reader's habits hold here too: a name is matched whatever its
/// capitals, a field given twice is read twice, a field not known is passed
/// over, and `null` in place of the record gives nought and an empty text.
pub fn read_number_and_text(
    data: &[u8],
    number_name: &'static str,
    text_name: &'static str,
) -> Result<(i64, String), JsonError> {
    let mut reader = Reader::new(data)?;
    let mut record = (0i64, String::new());
    read_object(&mut reader, "record", |reader, name| {
        if names_field(name, number_name) {
            read_i64(reader, &mut record.0, number_name)
        } else if names_field(name, text_name) {
            read_text(reader, &mut record.1, text_name)
        } else {
            Ok(())
        }
    })?;
    Ok(record)
}

/// Reads one record for the text it holds under one name, as the Go
/// program reads one: which block a node holds at a height. The same habits
/// hold as in [`read_number_and_text`].
pub fn read_text_field(data: &[u8], text_name: &'static str) -> Result<String, JsonError> {
    let mut reader = Reader::new(data)?;
    let mut found = String::new();
    read_object(&mut reader, "record", |reader, name| {
        if names_field(name, text_name) {
            read_text(reader, &mut found, text_name)
        } else {
            Ok(())
        }
    })?;
    Ok(found)
}

/// A request as a miner's software sends one: what it asks for, with its
/// number and what it hands over kept as they were written.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Request {
    /// `id`, as written, or nothing if none was given.
    pub id: Option<Vec<u8>>,
    /// `method`. Empty if none was given.
    pub method: String,
    /// `params`, as written, or nothing if none were given.
    pub params: Option<Vec<u8>>,
}

/// Reads a request, as the Go program reads one into a record whose `id`
/// and `params` are kept as raw JSON. The Go reader's habits hold: a name
/// is matched whatever its capitals, a field given twice is read twice, a
/// field not known is passed over, and `null` for the method leaves it
/// empty. `null` for `id` or `params` is kept as the four letters. A method
/// that is not a text, or a message that is no object, refuses the whole.
pub fn read_request(data: &[u8]) -> Result<Request, JsonError> {
    let mut reader = Reader::new(data)?;
    let mut request = Request::default();
    read_object(&mut reader, "request", |reader, name| {
        if names_field(name, "id") {
            request.id = Some(reader.raw());
            Ok(())
        } else if names_field(name, "method") {
            read_text(reader, &mut request.method, "method")
        } else if names_field(name, "params") {
            request.params = Some(reader.raw());
            Ok(())
        } else {
            Ok(())
        }
    })?;
    Ok(request)
}

/// Reads the texts an object holds under the names given, passing over
/// every fault, as the Go program does where it reads into a record of
/// texts and does not look whether that went well. A message that is not
/// well-formed, or is no object, gives empty texts. A field that holds
/// something other than a text is passed over and leaves what an earlier
/// field of that name gave; so does `null`.
pub fn read_texts_leniently(data: &[u8], names: &[&'static str]) -> Vec<String> {
    let mut found = vec![String::new(); names.len()];
    let Ok(mut reader) = Reader::new(data) else {
        return found;
    };
    if reader.kind() != Kind::Object {
        return found;
    }
    let _ = reader.fields(|reader, name| {
        if let Some(place) = names.iter().position(|field| names_field(name, field))
            && reader.kind() == Kind::Text
        {
            found[place] = reader.text();
        }
        Ok(())
    });
    found
}

/// A value of the plain kinds, as it stands in a message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plain {
    Text(String),
    /// A number, as it is written.
    Number(String),
    /// Anything else: a list, an object, or yes or no.
    Other,
}

/// Reads what an object holds under the names given, as the Go program's
/// `json.Unmarshal` into a record finds its fields: a name is matched
/// whatever its capitals, a later field of a name replaces an earlier one,
/// `null` leaves a field as it was, and fields of other names are passed
/// over. Whether each value is of the kind the reader wants is the
/// reader's to say. Anything but an object refuses the whole.
pub fn read_plain_fields(
    data: &[u8],
    names: &[&'static str],
) -> Result<Vec<Option<Plain>>, JsonError> {
    let mut reader = Reader::new(data)?;
    if reader.kind() != Kind::Object {
        return Err(JsonError::WrongKind("object"));
    }
    let mut found = vec![None; names.len()];
    reader.fields(|reader, name| {
        let Some(place) = names.iter().position(|field| names_field(name, field)) else {
            return Ok(());
        };
        match reader.kind() {
            Kind::Null => {}
            Kind::Text => found[place] = Some(Plain::Text(reader.text())),
            Kind::Number => found[place] = Some(Plain::Number(reader.number().to_string())),
            _ => found[place] = Some(Plain::Other),
        }
        Ok(())
    })?;
    Ok(found)
}

/// A value written again as the Go program writes one it kept as raw JSON:
/// without the blank space between its parts, and with the three
/// characters a web page could misread, and the two line separators,
/// written as escapes. Nothing is returned for a value that is not
/// well-formed.
pub fn compacted(raw: &[u8]) -> Option<Vec<u8>> {
    check_well_formed(raw).ok()?;
    let mut out = Vec::with_capacity(raw.len());
    let (mut in_text, mut escaped) = (false, false);
    let mut at = 0;
    while at < raw.len() {
        let c = raw[at];
        if !in_text && is_space(c) {
            at += 1;
            continue;
        }
        if matches!(c, b'<' | b'>' | b'&') {
            out.extend_from_slice(format!("\\u00{c:02x}").as_bytes());
        } else if c == 0xe2
            && raw.get(at + 1) == Some(&0x80)
            && raw.get(at + 2).is_some_and(|last| last & !1 == 0xa8)
        {
            out.extend_from_slice(format!("\\u202{:x}", raw[at + 2] & 0xf).as_bytes());
            at += 2;
        } else {
            out.push(c);
        }
        if in_text {
            if escaped {
                escaped = false;
            } else if c == b'\\' {
                escaped = true;
            } else if c == b'"' {
                in_text = false;
            }
        } else if c == b'"' {
            in_text = true;
        }
        at += 1;
    }
    Some(out)
}

/// Reads an object whose every value is a text into a map, as the Go
/// program's `json.Unmarshal` into a `map[string]string` does. A name is
/// taken exactly as it is written, a later entry of a name replaces an
/// earlier one, and `null` in place of a text gives an empty one. A value
/// of any other kind refuses the whole, wherever it stands, and so does
/// anything but an object in place of the map; `null` there gives an empty
/// map.
pub fn read_text_map(data: &[u8]) -> Result<BTreeMap<String, String>, JsonError> {
    let mut reader = Reader::new(data)?;
    let mut map = BTreeMap::new();
    let mut wrong_kind = false;
    match reader.kind() {
        Kind::Null => {}
        Kind::Object => reader.fields(|reader, name| {
            match reader.kind() {
                Kind::Text => {
                    let text = reader.text();
                    map.insert(name.to_string(), text);
                }
                Kind::Null => {
                    reader.skip();
                    map.insert(name.to_string(), String::new());
                }
                _ => {
                    reader.skip();
                    wrong_kind = true;
                }
            }
            Ok(())
        })?,
        _ => return Err(JsonError::WrongKind("map")),
    }
    if wrong_kind {
        return Err(JsonError::WrongKind("map"));
    }
    Ok(map)
}

/// A number that may have a fraction, as the Go program writes one.
pub fn number(value: f64) -> String {
    let mut out = String::new();
    write_f64(&mut out, value);
    out
}

/// A number as Go's `strconv.FormatFloat(value, 'g', -1, 64)` writes it:
/// the fewest digits that give the same number back, and with an exponent
/// once the number reaches a million or falls below a ten-thousandth. The
/// text wallet writes a balance this way (Go: `formatFloatExact`).
pub fn number_as_g(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "+Inf" } else { "-Inf" }.to_string();
    }
    let text = format!("{value:e}");
    let (digits, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    if value == 0.0 || (-4..6).contains(&exponent) {
        return value.to_string();
    }
    let sign = if exponent < 0 { '-' } else { '+' };
    format!("{digits}e{sign}{:02}", exponent.abs())
}

/// A text in quotes, with the escapes the Go program writes.
pub fn quoted(text: &str) -> String {
    let mut out = String::new();
    write_text(&mut out, text);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reader_passes_over_a_value_of_any_kind_and_stops_at_the_next() {
        let cases = [
            "7",
            "-1.5e3",
            "\"a\\\"b\"",
            "null",
            "true",
            "[]",
            "{}",
            "[1,[2,{\"a\":[3]}],\"]\"]",
            "{\"a\":{\"b\":\"}\"}}",
        ];
        for case in cases {
            let message = format!("[{case} , 42]");
            let mut reader = Reader::new(message.as_bytes()).expect("the message is well-formed");
            let mut second = String::new();
            let count = reader
                .items(|reader, place| {
                    if place == 1 {
                        second = reader.number().to_string();
                    } else {
                        reader.skip();
                    }
                    Ok(())
                })
                .expect("nothing is refused");
            assert_eq!((count, second.as_str()), (2, "42"), "case: {case}");
            assert!(reader.at_end(), "case: {case}");
        }
    }

    #[test]
    fn base64_is_written_with_its_padding() {
        let cases: [(&[u8], &str); 5] = [
            (b"", "\"\""),
            (b"\0", "\"AA==\""),
            (b"\0\x01", "\"AAE=\""),
            (b"\0\x01\x02", "\"AAEC\""),
            (b"hello", "\"aGVsbG8=\""),
        ];
        for (bytes, expected) in cases {
            let mut out = String::new();
            write_base64(&mut out, bytes);
            assert_eq!(out, expected, "bytes: {bytes:?}");
        }
    }
}
