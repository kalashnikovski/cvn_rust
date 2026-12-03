//! How the address in a request is read: the path, its escapes, the
//! question after it, and the cleaned path a request is sent on to.
//!
//! Other programs depend on what a node makes of an odd address (a path
//! with two slashes, a letter written as `%69`, a question with a `;` in
//! it), so this follows the Go library the Go program is built with
//! (`net/url`, and the path cleaning of `net/http`) rule for rule. Every
//! rule here has an answer of the Go program in `vectors/pages.json`.
//!
//! Paths and questions are bytes, not text: a caller may send any byte
//! from `0x80` up, and the Go program keeps them as they came.

use std::net::Ipv6Addr;

/// How many parts, between `&` signs, a question may have and still be
/// read.
pub const QUERY_PARTS_AT_MOST: usize = 10_000;

/// What an address in a request line was read as (Go: `url.URL`, as
/// `url.ParseRequestURI` fills it).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Address {
    /// The scheme in small letters, if the whole address was given.
    pub scheme: String,
    /// The host and port of a whole address.
    pub host: String,
    /// The path with its escapes undone.
    pub path: Vec<u8>,
    /// The path as it came, kept only where writing `path` out again would
    /// not give the same bytes.
    pub raw_path: Vec<u8>,
    /// What follows the first `?`, as it came.
    pub raw_query: Vec<u8>,
}

/// Where a byte stands: in a path, in the host of a whole address, or in a
/// part of the question.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Path,
    Host,
    /// The name after the percent sign in an IPv6 address that is good
    /// on one network only.
    Zone,
    Query,
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Whether a byte must be written as an escape (Go: `shouldEscape`).
fn should_escape(byte: u8, place: Place) -> bool {
    if byte.is_ascii_alphanumeric() {
        return false;
    }
    // What a host may hold beside letters, digits and the four below.
    if matches!(place, Place::Host | Place::Zone) && b"!$&'()*+,;=:[]<>\"".contains(&byte) {
        return false;
    }
    match byte {
        b'-' | b'_' | b'.' | b'~' => false,
        b'$' | b'&' | b'+' | b',' | b'/' | b':' | b';' | b'=' | b'?' | b'@' => match place {
            Place::Path => byte == b'?',
            Place::Query | Place::Host | Place::Zone => true,
        },
        _ => true,
    }
}

/// Undoes the escapes of a path, a host or a part of a question, or says
/// that one of them is no escape (Go: `unescape`).
fn unescape(text: &[u8], place: Place) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len());
    let mut at = 0;
    while at < text.len() {
        match text[at] {
            b'%' => {
                let high = text.get(at + 1).copied().and_then(hex_value)?;
                let low = text.get(at + 2).copied().and_then(hex_value)?;
                // In a host only bytes from 0x80 up may be written as
                // escapes, and "%25".
                if place == Place::Host && high < 8 && &text[at..at + 3] != b"%25" {
                    return None;
                }
                // In the name of a zone an escape may stand only for a
                // byte that could have been written as it is, or a space.
                let byte = high << 4 | low;
                if place == Place::Zone
                    && &text[at..at + 3] != b"%25"
                    && byte != b' '
                    && should_escape(byte, Place::Host)
                {
                    return None;
                }
                out.push(high << 4 | low);
                at += 3;
            }
            b'+' if place == Place::Query => {
                out.push(b' ');
                at += 1;
            }
            byte => {
                if matches!(place, Place::Host | Place::Zone)
                    && byte < 0x80
                    && should_escape(byte, Place::Host)
                {
                    return None;
                }
                out.push(byte);
                at += 1;
            }
        }
    }
    Some(out)
}

/// Writes a path with escapes where the Go library puts them (Go:
/// `escape(s, encodePath)`).
pub fn escape_path(path: &[u8]) -> Vec<u8> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = Vec::with_capacity(path.len());
    for &byte in path {
        if should_escape(byte, Place::Path) {
            out.push(b'%');
            out.push(HEX[usize::from(byte >> 4)]);
            out.push(HEX[usize::from(byte & 15)]);
        } else {
            out.push(byte);
        }
    }
    out
}

/// Whether a path as it came is one way of writing a path with escapes
/// (Go: `validEncoded`).
fn valid_encoded(raw: &[u8]) -> bool {
    raw.iter()
        .all(|&byte| b"!$&'()*+,;=:@[]%".contains(&byte) || !should_escape(byte, Place::Path))
}

/// A port as it may follow a host: nothing, or a colon and digits.
fn valid_optional_port(port: &[u8]) -> bool {
    match port.split_first() {
        None => true,
        Some((b':', digits)) => digits.iter().all(u8::is_ascii_digit),
        Some(_) => false,
    }
}

/// Reads the host of a whole address (Go: `parseAuthority`, `parseHost`).
fn parse_authority(scheme: &str, authority: &[u8]) -> Option<String> {
    let host = match authority.iter().rposition(|&byte| byte == b'@') {
        None => authority,
        Some(at) => &authority[at + 1..],
    };
    let host = parse_host(scheme, host)?;
    if let Some(at) = authority.iter().rposition(|&byte| byte == b'@') {
        // A name and password before the host.
        let userinfo = &authority[..at];
        let valid = userinfo
            .iter()
            .all(|&byte| byte.is_ascii_alphanumeric() || b"-._:~!$&'()*+,;=%@".contains(&byte));
        if !valid {
            return None;
        }
        for part in userinfo.splitn(2, |&byte| byte == b':') {
            unescape(part, Place::Path)?;
        }
    }
    Some(host)
}

/// Reads a host and perhaps a port (Go: `parseHost`).
fn parse_host(scheme: &str, host: &[u8]) -> Option<String> {
    match host.iter().rposition(|&byte| byte == b'[') {
        // A bracket anywhere but at the start is no host.
        Some(open) if open > 0 => return None,
        Some(_) => {
            // An IPv6 address in brackets, and perhaps a port.
            let close = host.iter().rposition(|&byte| byte == b']')?;
            let port = &host[close + 1..];
            if !valid_optional_port(port) {
                return None;
            }
            let port = unescape(port, Place::Host)?;
            let inside = &host[1..close];
            let (number, zone) = match inside.windows(3).position(|three| three == b"%25") {
                Some(at) => (&inside[..at], &inside[at..]),
                None => (inside, &inside[inside.len()..]),
            };
            let mut address = unescape(number, Place::Host)?;
            address.extend_from_slice(&unescape(zone, Place::Zone)?);
            // It must be an IPv6 address, with a name after a percent
            // sign if it has a zone, and the name may not be empty.
            let text = std::str::from_utf8(&address).ok()?;
            let (number, zone) = match text.split_once('%') {
                Some((number, zone)) => (number, Some(zone)),
                None => (text, None),
            };
            if zone == Some("") || number.parse::<Ipv6Addr>().is_err() {
                return None;
            }
            let mut whole = b"[".to_vec();
            whole.extend_from_slice(&address);
            whole.push(b']');
            whole.extend_from_slice(&port);
            return Some(String::from_utf8_lossy(&whole).into_owned());
        }
        None => {}
    }
    if let Some(first) = host.iter().position(|&byte| byte == b':') {
        // A port begins at the first colon of a web address, and at the
        // last colon of any other.
        let last = host.iter().rposition(|&byte| byte == b':').unwrap_or(first);
        let at = if scheme == "http" || scheme == "https" {
            first
        } else {
            last
        };
        if !valid_optional_port(&host[at..]) {
            return None;
        }
    }
    let host = unescape(host, Place::Host)?;
    Some(String::from_utf8_lossy(&host).into_owned())
}

/// Reads the address of a request line (Go: `url.ParseRequestURI`), or says
/// it cannot be read. A request for a path is read as a path; `*` is a
/// path of its own.
pub fn parse_request_address(raw: &[u8]) -> Option<Address> {
    if raw.iter().any(|&byte| byte < b' ' || byte == 0x7f) || raw.is_empty() {
        return None;
    }
    let mut address = Address::default();
    if raw == b"*" {
        address.path = b"*".to_vec();
        return Some(address);
    }
    // A scheme, if the address begins with one.
    let mut rest = raw;
    for (at, &byte) in raw.iter().enumerate() {
        match byte {
            byte if byte.is_ascii_alphabetic() => {}
            b'0'..=b'9' | b'+' | b'-' | b'.' => {
                if at == 0 {
                    break;
                }
            }
            b':' => {
                if at == 0 {
                    return None;
                }
                address.scheme = String::from_utf8_lossy(&raw[..at]).to_ascii_lowercase();
                rest = &raw[at + 1..];
                break;
            }
            _ => break,
        }
    }
    // The question: what follows the first `?`.
    if let Some(at) = rest.iter().position(|&byte| byte == b'?') {
        address.raw_query = rest[at + 1..].to_vec();
        rest = &rest[..at];
    }
    if rest.first() != Some(&b'/') {
        // After a scheme, something that is no path is kept apart and the
        // path is empty. Without a scheme it is no request.
        return (!address.scheme.is_empty()).then_some(address);
    }
    if !address.scheme.is_empty() && rest.starts_with(b"//") {
        let authority = &rest[2..];
        let (authority, path) = match authority.iter().position(|&byte| byte == b'/') {
            Some(at) => authority.split_at(at),
            None => (authority, &authority[authority.len()..]),
        };
        address.host = parse_authority(&address.scheme, authority)?;
        rest = path;
    }
    address.path = unescape(rest, Place::Path)?;
    if escape_path(&address.path) != rest {
        address.raw_path = rest.to_vec();
    }
    Some(address)
}

impl Address {
    /// The path written with escapes: as it came if that is one way of
    /// writing it, and as the Go library writes it otherwise (Go:
    /// `URL.EscapedPath`).
    pub fn escaped_path(&self) -> Vec<u8> {
        if !self.raw_path.is_empty()
            && valid_encoded(&self.raw_path)
            && unescape(&self.raw_path, Place::Path).as_deref() == Some(&self.path)
        {
            return self.raw_path.clone();
        }
        if self.path == b"*" {
            return b"*".to_vec();
        }
        escape_path(&self.path)
    }

    /// The first value given for a name in the question, with its escapes
    /// undone, or nothing at all (Go: `URL.Query().Get`). A pair with a
    /// `;` in it, or with something that is no escape, is passed over.
    pub fn query_value(&self, name: &[u8]) -> Vec<u8> {
        // A question of more than ten thousand parts is not read at all
        // (Go: `urlmaxqueryparams`).
        let parts = self.raw_query.iter().filter(|&&byte| byte == b'&').count() + 1;
        if parts > QUERY_PARTS_AT_MOST {
            return Vec::new();
        }
        for pair in self.raw_query.split(|&byte| byte == b'&') {
            if pair.is_empty() || pair.contains(&b';') {
                continue;
            }
            let (key, value) = match pair.iter().position(|&byte| byte == b'=') {
                Some(at) => (&pair[..at], &pair[at + 1..]),
                None => (pair, &pair[pair.len()..]),
            };
            let Some(key) = unescape(key, Place::Query) else {
                continue;
            };
            let Some(value) = unescape(value, Place::Query) else {
                continue;
            };
            if key == name {
                return value;
            }
        }
        Vec::new()
    }
}

/// A path with its doubled slashes, its `.` and its `..` taken out (Go:
/// `path.Clean` for a path that begins with a slash).
fn clean(path: &[u8]) -> Vec<u8> {
    let mut kept: Vec<&[u8]> = Vec::new();
    for part in path.split(|&byte| byte == b'/') {
        match part {
            b"" | b"." => {}
            b".." => {
                kept.pop();
            }
            part => kept.push(part),
        }
    }
    let mut out = Vec::with_capacity(path.len());
    for part in kept {
        out.push(b'/');
        out.extend_from_slice(part);
    }
    if out.is_empty() {
        out.push(b'/');
    }
    out
}

/// The path a request is answered under: cleaned, with a slash at its end
/// kept (Go: `cleanPath` of `net/http`).
pub fn clean_path(path: &[u8]) -> Vec<u8> {
    if path.is_empty() {
        return b"/".to_vec();
    }
    let mut rooted = Vec::with_capacity(path.len() + 1);
    if path[0] != b'/' {
        rooted.push(b'/');
    }
    rooted.extend_from_slice(path);
    let mut cleaned = clean(&rooted);
    if rooted.last() == Some(&b'/') && cleaned != b"/" {
        cleaned.push(b'/');
    }
    cleaned
}

/// The parts of a path between its slashes, each with its escapes undone,
/// as the pages are looked up by (Go: the segments `ServeMux` matches). A
/// path that does not begin with a slash has none.
pub fn segments(escaped_path: &[u8]) -> Option<Vec<Vec<u8>>> {
    let inner = escaped_path.strip_prefix(b"/")?;
    Some(
        inner
            .split(|&byte| byte == b'/')
            .map(|part| unescape(part, Place::Path).unwrap_or_else(|| part.to_vec()))
            .collect(),
    )
}

/// A target as it is written in the `Location` header: bytes from `0x80`
/// up as escapes, in small letters (Go: `hexEscapeNonASCII`).
pub fn hex_escape_non_ascii(text: &[u8]) -> Vec<u8> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = Vec::with_capacity(text.len());
    for &byte in text {
        if byte >= 0x80 {
            out.push(b'%');
            out.push(HEX[usize::from(byte >> 4)]);
            out.push(HEX[usize::from(byte & 15)]);
        } else {
            out.push(byte);
        }
    }
    out
}

/// A text as it is written inside a page (Go: `htmlEscape` of `net/http`).
pub fn html_escape(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for &byte in text {
        match byte {
            b'&' => out.extend_from_slice(b"&amp;"),
            b'<' => out.extend_from_slice(b"&lt;"),
            b'>' => out.extend_from_slice(b"&gt;"),
            b'"' => out.extend_from_slice(b"&#34;"),
            b'\'' => out.extend_from_slice(b"&#39;"),
            byte => out.push(byte),
        }
    }
    out
}
