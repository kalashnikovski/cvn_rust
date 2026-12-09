//! A settings file read as Go's JSON library reads one into a map.
//!
//! The Go program reads `miner_config.json` with `json.Unmarshal` into a
//! `map[string]interface{}`, and when that fails it shows its owner what
//! the library said, with the line the mistake is on. So the Rust program
//! has to fail on the same files, at the same byte, with the same words.
//! `cvn_core::json` reads messages into records, where a field's name is
//! matched without regard to capitals; a map's names are matched exactly,
//! and a later entry of a name replaces an earlier one whatever it holds.
//! That is why this reader is here and not there.
//!
//! The words are those of the library in Go 1.27, which the Go program is
//! built with: its checker was written afresh for that release
//! (`encoding/json/jsontext` and `internal/jsonwire`), and words several
//! mistakes differently from the releases before it. First the whole text
//! is checked, by that checker's steps; then it is read.

use std::collections::BTreeMap;

use crate::amount::quoted;

/// How deep lists and objects may be nested (Go: `maxNestingDepth`).
pub const MAX_NESTING_DEPTH: usize = 10_000;

/// The largest `miner_config.json` that is read. One as the program writes
/// it, with a long list of nodes, is a few thousand bytes. (Go: the file is
/// read whatever its size.)
pub const SETTINGS_FILE_MAX_SIZE: usize = 1024 * 1024;

/// Anything a JSON text can hold.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    List(Vec<Value>),
    Object(BTreeMap<String, Value>),
}

/// What a value holds is let go one after another and not one inside
/// another. A settings file may hold lists inside lists ten thousand deep
/// (the Go library reads that, and so it is read here), and letting those
/// go one inside another needs more of the stack than a thread has.
impl Drop for Value {
    fn drop(&mut self) {
        fn held_by(value: &mut Value, waiting: &mut Vec<Value>) {
            match value {
                Value::List(items) => waiting.append(items),
                Value::Object(entries) => waiting.extend(std::mem::take(entries).into_values()),
                _ => {}
            }
        }
        let mut waiting = Vec::new();
        held_by(self, &mut waiting);
        while let Some(mut value) = waiting.pop() {
            held_by(&mut value, &mut waiting);
        }
    }
}

/// Why a text could not be read into a map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    /// What Go's library says of it (`err.Error()`).
    pub said: String,
    /// For a text that is not JSON: how many bytes had been read when the
    /// mistake was met (Go: `SyntaxError.Offset`). Nothing for a text that
    /// is JSON and cannot be a map of settings.
    pub offset: Option<usize>,
}

// ---------------------------------------------------------------------------
// How Go writes a character in a message
// ---------------------------------------------------------------------------

fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | b'\n')
}

/// One character at the start of `bytes`, and how many bytes it takes, as
/// Go's `utf8.DecodeRune` gives it: a byte that begins no character is one
/// replacement character, and one byte long. Nothing for no bytes.
fn decode_rune(bytes: &[u8]) -> Option<(char, usize)> {
    let first = *bytes.first()?;
    let length = match first {
        0x00..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        _ => 1,
    };
    if let Some(taken) = bytes.get(..length)
        && let Ok(text) = std::str::from_utf8(taken)
        && let Some(character) = text.chars().next()
    {
        return Some((character, length));
    }
    Some((char::REPLACEMENT_CHARACTER, 1))
}

/// Whether `bytes` begin with a whole character, or with what can never
/// become one (Go: `utf8.FullRune`). False for the first bytes of a
/// character that the end has cut short.
fn full_rune(bytes: &[u8]) -> bool {
    let Some(&first) = bytes.first() else {
        return false;
    };
    let (size, low, high) = match first {
        0x00..=0x7f => (1, 0x80, 0xbf),
        0xc2..=0xdf => (2, 0x80, 0xbf),
        0xe0 => (3, 0xa0, 0xbf),
        0xe1..=0xec | 0xee..=0xef => (3, 0x80, 0xbf),
        0xed => (3, 0x80, 0x9f),
        0xf0 => (4, 0x90, 0xbf),
        0xf1..=0xf3 => (4, 0x80, 0xbf),
        0xf4 => (4, 0x80, 0x8f),
        // A byte that begins no character is one, wrong, and whole.
        _ => (1, 0x80, 0xbf),
    };
    if bytes.len() >= size {
        return true;
    }
    if bytes.len() > 1 && !(low..=high).contains(&bytes[1]) {
        return true;
    }
    bytes.len() > 2 && !(0x80..=0xbf).contains(&bytes[2])
}

/// A character as Go writes it between two quotes of either kind, without
/// the quotes: itself if it can be shown, an escape if not.
fn shown(character: char) -> String {
    let in_quotes = quoted(&character.to_string());
    in_quotes[1..in_quotes.len() - 1].to_string()
}

/// The first character of `bytes` in single quotes (Go: `QuoteRune` of
/// `jsonwire`). A byte that begins no character is written as its number.
fn quote_rune(bytes: &[u8]) -> String {
    match decode_rune(bytes) {
        None => "''".to_string(),
        Some((char::REPLACEMENT_CHARACTER, 1)) => format!("'{}x{:x}'", '\\', bytes[0]),
        Some(('\'', _)) => format!("'{}''", '\\'),
        Some(('"', _)) => "'\"'".to_string(),
        Some((character, _)) => format!("'{}'", shown(character)),
    }
}

/// Bytes in double quotes, as Go's `strconv.Quote` writes a text that may
/// hold bytes that are no text.
fn quote_bytes(bytes: &[u8]) -> String {
    let mut out = String::from("\"");
    let mut at = 0;
    while let Some((character, length)) = decode_rune(&bytes[at..]) {
        if character == char::REPLACEMENT_CHARACTER && length == 1 {
            out.push_str(&format!("{}x{:02x}", '\\', bytes[at]));
        } else {
            out.push_str(&shown(character));
        }
        at += length;
    }
    out.push('"');
    out
}

/// Whether Go's `unicode.IsSpace` counts a character as blank space.
fn is_space_as_go(character: char) -> bool {
    matches!(
        character,
        '\t' | '\n' | '\r' | ' ' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{a0}'
    ) || character.is_whitespace()
}

/// An escape that is none, as Go names it in a message: in backquotes if
/// it can be shown so, in double quotes with escapes if not.
fn escape_named(what: &[u8]) -> String {
    let mut needs_escape = false;
    let mut at = 0;
    while let Some((character, length)) = decode_rune(&what[at..]) {
        // A backslash and a double quote are written with a backslash
        // between quotes, and can be shown as they are.
        let cannot_be_shown =
            shown(character) != character.to_string() && !matches!(character, '\\' | '"');
        if character == '`'
            || character == char::REPLACEMENT_CHARACTER
            || is_space_as_go(character)
            || cannot_be_shown
        {
            needs_escape = true;
        }
        at += length;
    }
    if needs_escape {
        quote_bytes(what)
    } else {
        format!("`{}`", String::from_utf8_lossy(what))
    }
}

// ---------------------------------------------------------------------------
// The check
// ---------------------------------------------------------------------------

/// What the checker met.
enum Met {
    /// A character that may not stand where it stands.
    Character(usize, &'static str),
    /// An escape in a text that is none: where it begins, and how long the
    /// part named in the message is.
    Escape(usize, usize),
    /// The text ended too soon.
    End(usize),
    /// Lists and objects nested too deep.
    TooDeep(usize),
}

const AT_VALUE: &str = "looking for beginning of value";
const AT_NAME: &str = "looking for beginning of object key string";
const AFTER_NAME: &str = "after object key";
const AFTER_MEMBER: &str = "after object key:value pair";
const AFTER_ELEMENT: &str = "after array element";
const IN_NUMBER: &str = "in numeric literal";
const IN_TEXT: &str = "in string";
const AFTER_ALL: &str = "after top-level value";

fn skip_space(data: &[u8], mut pos: usize) -> usize {
    while pos < data.len() && is_space(data[pos]) {
        pos += 1;
    }
    pos
}

/// Blank space is passed over; the end of the text there is a mistake.
fn skip_space_to_something(data: &[u8], pos: usize) -> Result<usize, Met> {
    let pos = skip_space(data, pos);
    if pos >= data.len() {
        return Err(Met::End(pos));
    }
    Ok(pos)
}

/// One of the three words, from `pos` (Go: `ConsumeLiteral`).
fn consume_word(data: &[u8], pos: usize, word: &'static str) -> Result<usize, Met> {
    const EXPECTING: [(&str, &[&str]); 3] = [
        (
            "null",
            &[
                "in literal null (expecting 'n')",
                "in literal null (expecting 'u')",
                "in literal null (expecting 'l')",
                "in literal null (expecting 'l')",
            ],
        ),
        (
            "true",
            &[
                "in literal true (expecting 't')",
                "in literal true (expecting 'r')",
                "in literal true (expecting 'u')",
                "in literal true (expecting 'e')",
            ],
        ),
        (
            "false",
            &[
                "in literal false (expecting 'f')",
                "in literal false (expecting 'a')",
                "in literal false (expecting 'l')",
                "in literal false (expecting 's')",
                "in literal false (expecting 'e')",
            ],
        ),
    ];
    let wheres = EXPECTING
        .iter()
        .find(|(name, _)| *name == word)
        .map(|(_, wheres)| *wheres)
        .unwrap_or(&[]);
    for (place, want) in word.bytes().enumerate() {
        match data.get(pos + place) {
            None => return Err(Met::End(data.len())),
            Some(&got) if got != want => {
                return Err(Met::Character(pos + place, wheres[place]));
            }
            Some(_) => {}
        }
    }
    Ok(pos + word.len())
}

/// A text in quotes, from `pos` (Go: `ConsumeStringResumable`, as the
/// checker calls it: bytes that are no text are let pass).
fn consume_text(data: &[u8], pos: usize) -> Result<usize, Met> {
    if data.get(pos) != Some(&b'"') {
        return Err(Met::Character(pos, AT_NAME));
    }
    let mut at = pos + 1;
    loop {
        while at < data.len()
            && data[at] < 0x80
            && data[at] >= b' '
            && !matches!(data[at], b'\\' | b'"')
        {
            at += 1;
        }
        let Some(&c) = data.get(at) else {
            return Err(Met::End(at));
        };
        if c == b'"' {
            return Ok(at + 1);
        }
        match decode_rune(&data[at..]) {
            Some((_, length)) if length > 1 => at += length,
            Some(('\\', _)) => {
                let Some(&escape) = data.get(at + 1) else {
                    return Err(Met::End(at));
                };
                match escape {
                    b'/' | b'"' | b'\\' | b'b' | b'f' | b'n' | b'r' | b't' => at += 2,
                    b'u' => {
                        let rest = &data[at..];
                        if rest.len() < 6 {
                            // The first letters of an escape the end cut
                            // short, or an escape that is none.
                            let could_become_one = rest[2..].iter().all(u8::is_ascii_hexdigit);
                            return Err(if could_become_one {
                                Met::End(at)
                            } else {
                                Met::Escape(at, rest.len())
                            });
                        }
                        if !rest[2..6].iter().all(u8::is_ascii_hexdigit) {
                            return Err(Met::Escape(at, 6));
                        }
                        at += 6;
                    }
                    _ => return Err(Met::Escape(at, 2)),
                }
            }
            Some((char::REPLACEMENT_CHARACTER, _)) => {
                if !full_rune(&data[at..]) {
                    return Err(Met::End(at));
                }
                at += 1;
            }
            _ => return Err(Met::Character(at, IN_TEXT)),
        }
    }
}

/// A number, from `pos` (Go: `ConsumeNumber`). A number the end cuts short
/// is a mistake reported at its first character.
fn consume_number(data: &[u8], pos: usize) -> Result<usize, Met> {
    let digit = |at: usize| data.get(at).is_some_and(u8::is_ascii_digit);
    let mut at = pos;
    if data.get(at) == Some(&b'-') {
        at += 1;
    }
    match data.get(at) {
        None => return Err(Met::End(pos)),
        Some(b'0') => at += 1,
        Some(b'1'..=b'9') => {
            while digit(at) {
                at += 1;
            }
        }
        Some(_) => return Err(Met::Character(at, IN_NUMBER)),
    }
    if data.get(at) == Some(&b'.') {
        at += 1;
        match data.get(at) {
            None => return Err(Met::End(pos)),
            Some(b'0'..=b'9') => {}
            Some(_) => return Err(Met::Character(at, IN_NUMBER)),
        }
        while digit(at) {
            at += 1;
        }
    }
    if matches!(data.get(at), Some(b'e' | b'E')) {
        at += 1;
        if matches!(data.get(at), Some(b'-' | b'+')) {
            at += 1;
        }
        match data.get(at) {
            None => return Err(Met::End(pos)),
            Some(b'0'..=b'9') => {}
            Some(_) => return Err(Met::Character(at, IN_NUMBER)),
        }
        while digit(at) {
            at += 1;
        }
    }
    Ok(at)
}

/// The name of an object's member and its colon, from `pos`, which is not
/// blank space: where its value begins.
fn consume_name(data: &[u8], pos: usize) -> Result<usize, Met> {
    let pos = consume_text(data, pos)?;
    let pos = skip_space_to_something(data, pos)?;
    if data[pos] != b':' {
        return Err(Met::Character(pos, AFTER_NAME));
    }
    skip_space_to_something(data, pos + 1)
}

/// One whole value from `pos`, which is not blank space: where it ends
/// (Go: `consumeValue`, with `consumeObject` and `consumeArray`). What is
/// open is kept in a list, not in the program's own stack, so that a text
/// nested ten thousand deep cannot exhaust it.
fn consume_value(data: &[u8], mut pos: usize) -> Result<usize, Met> {
    // Whether each list or object that is open is an object.
    let mut open: Vec<bool> = Vec::new();
    loop {
        // A value begins at `pos`.
        let mut ended = true;
        match data[pos] {
            b'n' => pos = consume_word(data, pos, "null")?,
            b't' => pos = consume_word(data, pos, "true")?,
            b'f' => pos = consume_word(data, pos, "false")?,
            b'"' => pos = consume_text(data, pos)?,
            b'-' | b'0'..=b'9' => pos = consume_number(data, pos)?,
            opening @ (b'{' | b'[') => {
                if open.len() == MAX_NESTING_DEPTH {
                    return Err(Met::TooDeep(pos));
                }
                let is_object = opening == b'{';
                pos = skip_space_to_something(data, pos + 1)?;
                if data[pos] == if is_object { b'}' } else { b']' } {
                    pos += 1;
                } else {
                    open.push(is_object);
                    if is_object {
                        pos = consume_name(data, pos)?;
                    }
                    ended = false;
                }
            }
            _ => return Err(Met::Character(pos, AT_VALUE)),
        }
        // A value has ended at `pos`: what it stood in goes on or ends.
        while ended {
            let Some(&is_object) = open.last() else {
                return Ok(pos);
            };
            pos = skip_space_to_something(data, pos)?;
            let closing = if is_object { b'}' } else { b']' };
            if data[pos] == b',' {
                pos = skip_space_to_something(data, pos + 1)?;
                if is_object {
                    pos = consume_name(data, pos)?;
                }
                ended = false;
            } else if data[pos] == closing {
                pos += 1;
                open.pop();
            } else {
                return Err(Met::Character(
                    pos,
                    if is_object {
                        AFTER_MEMBER
                    } else {
                        AFTER_ELEMENT
                    },
                ));
            }
        }
    }
}

fn fault_of(data: &[u8], met: Met) -> Fault {
    match met {
        Met::Character(pos, place) => {
            let length = decode_rune(&data[pos..]).map_or(0, |(_, length)| length);
            Fault {
                said: format!("invalid character {} {place}", quote_rune(&data[pos..])),
                offset: Some(pos + length),
            }
        }
        Met::Escape(pos, length) => Fault {
            said: format!(
                "invalid escape sequence {} in string",
                escape_named(&data[pos..pos + length])
            ),
            offset: Some(pos + length),
        },
        Met::End(pos) => Fault {
            said: "unexpected end of JSON input".to_string(),
            offset: Some(pos),
        },
        Met::TooDeep(pos) => Fault {
            said: "exceeded max depth".to_string(),
            offset: Some(pos + 1),
        },
    }
}

/// Checks that a text is one JSON value and nothing more, as Go's library
/// checks it before it reads it.
pub fn check(data: &[u8]) -> Result<(), Fault> {
    let start = skip_space(data, 0);
    if start >= data.len() {
        return Err(fault_of(data, Met::End(data.len())));
    }
    // (Go's checker looks for a colon or a comma before the first value
    // and says of one what it says of any character no value begins with.)
    let end = consume_value(data, start).map_err(|met| fault_of(data, met))?;
    let after = skip_space(data, end);
    if after < data.len() {
        return Err(fault_of(data, Met::Character(after, AFTER_ALL)));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The reading
// ---------------------------------------------------------------------------

fn hex4(bytes: &[u8]) -> Option<u32> {
    let digits = std::str::from_utf8(bytes.get(..4)?).ok()?;
    u32::from_str_radix(digits, 16).ok()
}

/// The text between two quotes, with its escapes undone. `raw` is what
/// stands between the quotes of a text that passed the check. A byte that
/// is no text, and half of a pair of escapes without its other half, each
/// become one replacement character.
fn unquoted(raw: &[u8]) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut at = 0;
    while at < raw.len() {
        if raw[at] != b'\\' {
            let (character, length) =
                decode_rune(&raw[at..]).unwrap_or((char::REPLACEMENT_CHARACTER, 1));
            out.push(character);
            at += length;
            continue;
        }
        at += 1;
        let Some(&escape) = raw.get(at) else { break };
        at += 1;
        match escape {
            b'b' => out.push(char::from(0x08u8)),
            b'f' => out.push(char::from(0x0cu8)),
            b'n' => out.push('\n'),
            b'r' => out.push('\r'),
            b't' => out.push('\t'),
            b'u' => {
                let Some(first) = hex4(&raw[at..]) else { break };
                at += 4;
                if (0xd800..0xdc00).contains(&first) {
                    // The first half of a pair. With its second half it is
                    // one character; without, a replacement character.
                    let second = (raw.get(at) == Some(&b'\\') && raw.get(at + 1) == Some(&b'u'))
                        .then(|| hex4(&raw[at + 2..]))
                        .flatten();
                    match second {
                        Some(second) if (0xdc00..0xe000).contains(&second) => {
                            let whole = 0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00);
                            out.push(char::from_u32(whole).unwrap_or(char::REPLACEMENT_CHARACTER));
                            at += 6;
                        }
                        _ => out.push(char::REPLACEMENT_CHARACTER),
                    }
                } else {
                    out.push(char::from_u32(first).unwrap_or(char::REPLACEMENT_CHARACTER));
                }
            }
            other => out.push(char::from(other)),
        }
    }
    out
}

enum Holder {
    List(Vec<Value>),
    Object(BTreeMap<String, Value>, Option<String>),
}

/// Where a value stands, as Go's library names the place in a message:
/// the names and the places in lists that lead to it, with a dot before
/// each. In a name, a tilde is written `~0` and a slash `~1`.
fn place_of(held: &[Holder]) -> String {
    held.iter()
        .map(|holder| match holder {
            Holder::List(items) => items.len().to_string(),
            Holder::Object(_, name) => name
                .as_deref()
                .unwrap_or_default()
                .replace('~', "~0")
                .replace('/', "~1"),
        })
        .collect::<Vec<_>>()
        .join(".")
}

/// What Go's library says of a number that does not fit.
fn number_does_not_fit(literal: &str, place: &str) -> String {
    if place.is_empty() {
        return format!("json: cannot unmarshal number {literal} into Go value of type float64");
    }
    // A place that ends in a number is taken for a place in a list, and
    // is not called a field.
    let last = place.rsplit('.').next().unwrap_or_default();
    let into_what = if !last.is_empty() && last.bytes().all(|byte| byte.is_ascii_digit()) {
        ""
    } else {
        "Go struct field "
    };
    format!("json: cannot unmarshal number {literal} into {into_what}.{place} of type float64")
}

/// Reads a text that passed the check. The second answer is what is said
/// of the first number that does not fit.
fn read_checked(data: &[u8]) -> (Value, Option<String>) {
    let mut held: Vec<Holder> = Vec::new();
    let mut does_not_fit: Option<String> = None;
    let mut at = 0;
    let mut top = Value::Null;
    while at < data.len() {
        let c = data[at];
        let value = match c {
            b' ' | b'\t' | b'\r' | b'\n' | b',' | b':' => {
                at += 1;
                continue;
            }
            b'{' => {
                held.push(Holder::Object(BTreeMap::new(), None));
                at += 1;
                continue;
            }
            b'[' => {
                held.push(Holder::List(Vec::new()));
                at += 1;
                continue;
            }
            b'}' | b']' => {
                at += 1;
                match held.pop() {
                    Some(Holder::List(items)) => Value::List(items),
                    Some(Holder::Object(entries, _)) => Value::Object(entries),
                    None => continue,
                }
            }
            b'"' => {
                let from = at + 1;
                let mut to = from;
                while to < data.len() && data[to] != b'"' {
                    to += if data[to] == b'\\' { 2 } else { 1 };
                }
                let text = unquoted(&data[from..to.min(data.len())]);
                at = to + 1;
                // In an object with no name waiting, a text is the name.
                if let Some(Holder::Object(_, name @ None)) = held.last_mut() {
                    *name = Some(text);
                    continue;
                }
                Value::Text(text)
            }
            b't' => {
                at += 4;
                Value::Bool(true)
            }
            b'f' => {
                at += 5;
                Value::Bool(false)
            }
            b'n' => {
                at += 4;
                Value::Null
            }
            _ => {
                let from = at;
                while at < data.len()
                    && matches!(data[at], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E')
                {
                    at += 1;
                }
                if at == from {
                    // Not reached for a text that passed the check.
                    at += 1;
                    continue;
                }
                let literal = String::from_utf8_lossy(&data[from..at]).into_owned();
                match literal.parse::<f64>() {
                    Ok(number) if number.is_finite() => Value::Number(number),
                    _ => {
                        if does_not_fit.is_none() {
                            does_not_fit = Some(number_does_not_fit(&literal, &place_of(&held)));
                        }
                        Value::Null
                    }
                }
            }
        };
        match held.last_mut() {
            Some(Holder::List(items)) => items.push(value),
            Some(Holder::Object(entries, name)) => {
                if let Some(name) = name.take() {
                    entries.insert(name, value);
                }
            }
            None => top = value,
        }
    }
    (top, does_not_fit)
}

/// Reads a text into a map, as `json.Unmarshal(raw, &map[string]interface{})`
/// does. A text that holds `null` gives an empty map.
pub fn read_map(data: &[u8]) -> Result<BTreeMap<String, Value>, Fault> {
    check(data)?;
    let first = data.iter().copied().find(|&c| !is_space(c));
    let kind = match first {
        Some(b'{') | Some(b'n') => None,
        Some(b'[') => Some("array"),
        Some(b'"') => Some("string"),
        Some(b't') | Some(b'f') => Some("bool"),
        _ => Some("number"),
    };
    if let Some(kind) = kind {
        return Err(Fault {
            said: format!(
                "json: cannot unmarshal {kind} into Go value of type map[string]interface {{}}"
            ),
            offset: None,
        });
    }
    let (value, does_not_fit) = read_checked(data);
    if let Some(said) = does_not_fit {
        return Err(Fault { said, offset: None });
    }
    let mut value = value;
    match &mut value {
        Value::Object(entries) => Ok(std::mem::take(entries)),
        _ => Ok(BTreeMap::new()),
    }
}

/// Bytes as the text Go's library reads them as: a byte that begins no
/// character is one replacement character.
fn as_text(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    let mut at = 0;
    while let Some((character, length)) = decode_rune(&bytes[at..]) {
        out.push(character);
        at += length;
    }
    out
}

/// What each member of an object holds, exactly as it is written: from the
/// first character of its value to the last, with nothing changed between.
/// `data` is a text that passed the check. A later entry of a name
/// replaces an earlier one, as in [`read_map`]. Nothing for a text that
/// is no object.
///
/// The Go program has no such thing. It is here so that a settings file
/// can be written again with the settings the program does not read still
/// in it (number 97 in `PARITY.md`).
pub fn members_as_written(data: &[u8]) -> BTreeMap<String, String> {
    let mut written = BTreeMap::new();
    let mut pos = skip_space(data, 0);
    if data.get(pos) != Some(&b'{') {
        return written;
    }
    pos = skip_space(data, pos + 1);
    while let Ok(name_end) = consume_text(data, pos) {
        let name = unquoted(&data[pos + 1..name_end - 1]);
        let Ok(from) = consume_name(data, pos) else {
            break;
        };
        let Ok(to) = consume_value(data, from) else {
            break;
        };
        written.insert(name, as_text(&data[from..to]));
        pos = skip_space(data, to);
        if data.get(pos) == Some(&b',') {
            pos = skip_space(data, pos + 1);
        }
    }
    written
}

/// A map written as `json.MarshalIndent(map, "", "  ")` writes one: the
/// names in order, two spaces before each, and no line end after the last
/// brace. Each value is handed over as it is to be written: a text in its
/// quotes, anything else as JSON writes it.
pub fn write_indented(members: &BTreeMap<String, String>) -> String {
    if members.is_empty() {
        return "{}".to_string();
    }
    let mut out = String::from("{\n");
    let last = members.len() - 1;
    for (place, (name, value)) in members.iter().enumerate() {
        out.push_str("  ");
        out.push_str(&crate::json::quoted(name));
        out.push_str(": ");
        out.push_str(value);
        if place != last {
            out.push(',');
        }
        out.push('\n');
    }
    out.push('}');
    out
}
