//! Names and addresses, read and written as the Go program reads and writes them.
//!
//! Two nodes that write one machine's address two ways count it as two
//! machines: one refuses it and the other does not, or both keep it twice on
//! a list. So every way an address is read here, and the one way it is
//! written, is the Go program's. That program leans on its own library for
//! this (`net.ParseIP`, `net.SplitHostPort`, `netip.ParseAddr`, `url.Parse`),
//! and what is here follows that library as the Go program is built with it
//! (Go 1.27.4), held to the Go program's answers in `vectors/standing.json`.
//!
//! In two places the Rust program does not follow the Go program, on
//! purpose, and each says so where it is: the name the limits keep for a
//! link-local address or one with a zone (`room::address_key` and
//! `looks_like_limit_key`, number 32 in `PARITY.md`), and
//! an entry of another node's list that names a loopback address or has a
//! zone (`listed_peer_address`, number 40).
//!
//! This is a port of `limitKey` and `looksLikeLimitKey`, `hostOfAddress`,
//! `normalizePeerAddress` and `listedPeerAddress`, and of the parts of Go's
//! library they use.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub use crate::room::address_key as limit_key;

/// An address written as numbers, or nothing. A name is not one, nor is an
/// address with a zone after it or with a nought in front of a number.
pub fn parse_ip(host: &str) -> Option<IpAddr> {
    host.parse().ok()
}

/// The IPv4 address an address is, if it is one: written as IPv4, or as the
/// IPv6 form that stands for an IPv4 address (`::ffff:203.0.113.9`).
pub fn as_v4(ip: IpAddr) -> Option<Ipv4Addr> {
    match ip {
        IpAddr::V4(ip) => Some(ip),
        IpAddr::V6(ip) => ip.to_ipv4_mapped(),
    }
}

/// An address with the IPv6 form of an IPv4 address turned into IPv4.
pub fn unmapped(ip: IpAddr) -> IpAddr {
    as_v4(ip).map_or(ip, IpAddr::V4)
}

/// An IPv6 address as the Go program writes one: small letters, no noughts
/// in front, and the longest run of two or more noughts left out, the first
/// if two are as long.
pub fn v6_text(ip: Ipv6Addr) -> String {
    let groups = ip.segments();
    let (mut run_start, mut run_length) = (groups.len(), 0);
    let mut at = 0;
    while at < groups.len() {
        if groups[at] != 0 {
            at += 1;
            continue;
        }
        let start = at;
        while at < groups.len() && groups[at] == 0 {
            at += 1;
        }
        if at - start >= 2 && at - start > run_length {
            (run_start, run_length) = (start, at - start);
        }
    }
    let mut text = String::new();
    let mut at = 0;
    while at < groups.len() {
        if at == run_start {
            text.push_str("::");
            at += run_length;
            continue;
        }
        if !text.is_empty() && !text.ends_with(':') {
            text.push(':');
        }
        text.push_str(&format!("{:x}", groups[at]));
        at += 1;
    }
    text
}

/// An address as the Go program writes one. One that is an IPv4 address is
/// written as IPv4, however it was read.
pub fn ip_text(ip: IpAddr) -> String {
    match unmapped(ip) {
        IpAddr::V4(ip) => ip.to_string(),
        IpAddr::V6(ip) => v6_text(ip),
    }
}

/// Whether an address is this machine speaking to itself.
pub fn is_loopback(ip: IpAddr) -> bool {
    match unmapped(ip) {
        IpAddr::V4(ip) => ip.octets()[0] == 127,
        IpAddr::V6(ip) => ip == Ipv6Addr::LOCALHOST,
    }
}

/// Whether an address is the one that means no address.
pub fn is_unspecified(ip: IpAddr) -> bool {
    match unmapped(ip) {
        IpAddr::V4(ip) => ip == Ipv4Addr::UNSPECIFIED,
        IpAddr::V6(ip) => ip == Ipv6Addr::UNSPECIFIED,
    }
}

/// Whether an address is one that reaches only the machines on the same
/// link: 169.254.0.0/16, or fe80::/10.
pub fn is_link_local(ip: IpAddr) -> bool {
    match unmapped(ip) {
        IpAddr::V4(ip) => ip.octets()[..2] == [169, 254],
        IpAddr::V6(ip) => ip.segments()[0] & 0xffc0 == 0xfe80,
    }
}

/// Whether an address is one many machines listen on together.
pub fn is_multicast(ip: IpAddr) -> bool {
    match unmapped(ip) {
        IpAddr::V4(ip) => ip.octets()[0] & 0xf0 == 0xe0,
        IpAddr::V6(ip) => ip.octets()[0] == 0xff,
    }
}

/// Whether an address is the one that reaches every machine on the local
/// network at once: 255.255.255.255.
pub fn is_broadcast(ip: IpAddr) -> bool {
    unmapped(ip) == IpAddr::V4(Ipv4Addr::BROADCAST)
}

/// Whether an address is one a home or an office network gives its own
/// machines, which the internet does not reach: 10.0.0.0/8, 172.16.0.0/12,
/// 192.168.0.0/16, the addresses internet providers use for their own
/// address translation (100.64.0.0/10), and fc00::/7.
pub fn is_own_network(ip: IpAddr) -> bool {
    match unmapped(ip) {
        IpAddr::V4(ip) => {
            let [first, second, ..] = ip.octets();
            ip.is_private() || (first == 100 && second & 0xc0 == 64)
        }
        IpAddr::V6(ip) => ip.segments()[0] & 0xfe00 == 0xfc00,
    }
}

/// The two parts of "host:port", or nothing if the text is not of that
/// form. An IPv6 host is in square brackets, which are taken off. Nothing
/// is asked of either part: the port may be empty or not a number.
pub fn split_host_port(text: &str) -> Option<(&str, &str)> {
    let last_colon = text.rfind(':')?;
    let (host, after_host, after_bracket) = if text.starts_with('[') {
        let end = text.find(']')?;
        // The port must follow the bracket at once.
        if end + 1 != last_colon {
            return None;
        }
        (&text[1..end], 1, end + 1)
    } else {
        let host = &text[..last_colon];
        if host.contains(':') {
            return None;
        }
        (host, 0, 0)
    };
    if text[after_host..].contains('[') || text[after_bracket..].contains(']') {
        return None;
    }
    Some((host, &text[last_colon + 1..]))
}

/// "host:port", with square brackets round a host that has a colon in it.
pub fn join_host_port(host: &str, port: &str) -> String {
    if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

/// Whether a name is one `limit_key` gives: an IPv4 address written the
/// plain way, or the first 64 bits of an IPv6 address written the plain way
/// with `/64` after it, or a link-local IPv6 address written the plain way.
///
/// Go: `looksLikeLimitKey` takes no whole IPv6 address, since `limitKey`
/// gives none. Here `limit_key` gives a link-local address whole (number 32
/// in `PARITY.md`, see `room::address_key`), so such a name is one too:
/// without that, what is kept under it would not be read back from a file.
pub fn looks_like_limit_key(key: &str) -> bool {
    if key.is_empty() || limit_key(key) != key {
        return false;
    }
    if let Some(ip) = parse_ip(key) {
        // fe80::/10 is link-local.
        let link_local = matches!(ip, IpAddr::V6(ip) if ip.segments()[0] & 0xffc0 == 0xfe80);
        return as_v4(ip).is_some() || link_local;
    }
    let Some((address, bits)) = key.split_once('/') else {
        return false;
    };
    let Some(IpAddr::V6(ip)) = parse_ip(address) else {
        return false;
    };
    if bits.is_empty() || !bits.bytes().all(|digit| digit.is_ascii_digit()) {
        return false;
    }
    if bits.trim_start_matches('0') != "64" {
        return false;
    }
    let mut groups = ip.segments();
    groups[4..].fill(0);
    format!("{}/64", v6_text(Ipv6Addr::from(groups))) == key
}

/// "ip:port" for an address this node could call, written the one way, or
/// an empty text. A name is not taken, nor this machine's own loopback
/// address, nor an address that means none or many.
pub fn normalize_peer_address(address: &str) -> String {
    let Some((host, port)) = split_host_port(address.trim()) else {
        return String::new();
    };
    let Some(ip) = parse_ip(host) else {
        return String::new();
    };
    if is_loopback(ip) || is_unspecified(ip) || is_multicast(ip) {
        return String::new();
    }
    match port.parse::<i64>() {
        Ok(port) if (1..=65535).contains(&port) => join_host_port(&ip_text(ip), &port.to_string()),
        _ => String::new(),
    }
}

/// One entry of a list of nodes that another node sent: the address written
/// the one way this node writes it, and whether the entry is one to act on.
///
/// A node listens for other nodes on its network's own port, so an entry
/// with any other port is not a node's. A name in place of a number is
/// taken only when it is a seed's, as the seeds are written in the program;
/// `is_seed_host` says so.
///
/// `lives_at_loopback` says that this node was given a loopback address to
/// live at, and so is one of several nodes on one machine, which reach each
/// other through such addresses.
///
/// Go: `listedPeerAddress` takes an entry that names this machine's own
/// loopback address, though the same address is never remembered as a known
/// node; and it drops a zone written after an IPv4 address in its IPv6
/// form, where a zone after any other IPv6 address refuses the entry. Both
/// are mended here: an entry that names a loopback address is passed over,
/// unless this node lives at one itself, and an entry with a zone is
/// refused whichever form its address has (number 40 in `PARITY.md`).
pub fn listed_peer_address(
    text: &str,
    gossip_port: u16,
    lives_at_loopback: bool,
    is_seed_host: impl Fn(&str) -> bool,
) -> (String, bool) {
    let text = text.replace('\r', "");
    let text = text.trim();
    let nothing = (String::new(), false);
    let Some((host, port)) = split_host_port(text) else {
        return nothing;
    };
    if host.is_empty() || text.len() > 255 || port != gossip_port.to_string() {
        return nothing;
    }
    let Some((ip, zone)) = parse_ip_with_zone(host) else {
        return (text.to_string(), is_seed_host(host));
    };
    if !zone.is_empty() || is_unspecified(ip) || is_multicast(ip) {
        return nothing;
    }
    if is_loopback(ip) && !lives_at_loopback {
        return nothing;
    }
    // An IPv4 address written as IPv6 is that IPv4 address.
    (join_host_port(&ip_text(ip), port), true)
}

/// An address that may have a zone after a `%`, as Go's `netip.ParseAddr`
/// reads one. Only an IPv6 address may have a zone, and the zone may not be
/// empty.
fn parse_ip_with_zone(host: &str) -> Option<(IpAddr, &str)> {
    match host.split_once('%') {
        None => parse_ip(host).map(|ip| (ip, "")),
        Some((address, zone)) => match parse_ip(address) {
            // Go looks for the first of `.`, `:` and `%` to tell which kind
            // of address it has. With a dot first it reads an IPv4 address,
            // zone and all, and that fails.
            Some(ip @ IpAddr::V6(_)) if !zone.is_empty() && first_is_colon(address) => {
                Some((ip, zone))
            }
            _ => None,
        },
    }
}

fn first_is_colon(address: &str) -> bool {
    address.find([':', '.']) == address.find(':')
}

/// The host out of "host:port", a web address, or a bare host.
pub fn host_of_address(address: &str) -> String {
    let address = address.trim();
    if address.contains("://") {
        return web_address(address).map_or_else(String::new, |parts| parts.hostname);
    }
    match split_host_port(address) {
        Some((host, _)) => host.to_string(),
        None => address.to_string(),
    }
}

/// What the Go program takes from a web address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebAddress {
    /// The host, without square brackets and without its port.
    pub hostname: String,
    /// The port as it is written, or an empty text.
    pub port: String,
}

/// Reads a web address as Go's `url.Parse` does, as far as its host and
/// port. Nothing is given for an address that function refuses.
pub fn web_address(raw: &str) -> Option<WebAddress> {
    let (before_fragment, fragment) = raw.split_once('#').unwrap_or((raw, ""));
    let host = host_of_web_address(before_fragment)?;
    escapes_are_whole(fragment).then_some(())?;
    // The host and the port are parted at the last colon, if what follows
    // it is a port.
    let (mut hostname, mut port) = (host.as_str(), "");
    if let Some(colon) = host.rfind(':')
        && valid_optional_port(&host[colon..])
    {
        (hostname, port) = (&host[..colon], &host[colon + 1..]);
    }
    if hostname.starts_with('[') && hostname.ends_with(']') {
        hostname = &hostname[1..hostname.len() - 1];
    }
    Some(WebAddress {
        hostname: hostname.to_string(),
        port: port.to_string(),
    })
}

/// The host part of a web address, port and brackets included, with its
/// escapes worked out. Empty for an address that has none.
fn host_of_web_address(raw: &str) -> Option<String> {
    if raw.bytes().any(|byte| byte < b' ' || byte == 0x7f) {
        return None;
    }
    if raw == "*" {
        return Some(String::new());
    }
    let (scheme, rest) = scheme_and_rest(raw)?;
    let rest = if rest.ends_with('?') && rest.matches('?').count() == 1 {
        &rest[..rest.len() - 1]
    } else {
        rest.split_once('?').map_or(rest, |(before, _)| before)
    };
    if !rest.starts_with('/') {
        if !scheme.is_empty() {
            // "mailto:someone": no host.
            return Some(String::new());
        }
        let first_segment = rest.split_once('/').map_or(rest, |(first, _)| first);
        if first_segment.contains(':') {
            return None;
        }
    }
    let mut host = String::new();
    let mut path = rest;
    if (!scheme.is_empty() || !rest.starts_with("///")) && rest.starts_with("//") {
        let authority = &rest[2..];
        let (authority, after) = match authority.find('/') {
            Some(slash) => authority.split_at(slash),
            None => (authority, ""),
        };
        host = host_of_authority(&scheme, authority)?;
        path = after;
    }
    escapes_are_whole(path).then_some(host)
}

/// The scheme of a web address ("http"), in small letters, and what follows
/// its colon. A text with no scheme is all "what follows".
fn scheme_and_rest(raw: &str) -> Option<(String, &str)> {
    for (at, byte) in raw.bytes().enumerate() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' => {}
            b'0'..=b'9' | b'+' | b'-' | b'.' => {
                if at == 0 {
                    return Some((String::new(), raw));
                }
            }
            b':' => {
                if at == 0 {
                    return None;
                }
                return Some((raw[..at].to_ascii_lowercase(), &raw[at + 1..]));
            }
            _ => return Some((String::new(), raw)),
        }
    }
    Some((String::new(), raw))
}

/// The host of "user:password@host:port".
fn host_of_authority(scheme: &str, authority: &str) -> Option<String> {
    let Some(at) = authority.rfind('@') else {
        return host_and_port(scheme, authority);
    };
    let host = host_and_port(scheme, &authority[at + 1..])?;
    let user = &authority[..at];
    let allowed = |c: char| c.is_ascii_alphanumeric() || "-._:~!$&'()*+,;=%@".contains(c);
    (user.chars().all(allowed) && escapes_are_whole(user)).then_some(host)
}

/// "host:port" out of a web address, checked and with its escapes worked
/// out.
fn host_and_port(scheme: &str, host: &str) -> Option<String> {
    match host.rfind('[') {
        Some(0) => {
            // An IPv6 address in square brackets, with a zone if it has one.
            let close = host.rfind(']')?;
            let colon_port = &host[close + 1..];
            if !valid_optional_port(colon_port) {
                return None;
            }
            let inside = &host[1..close];
            let inside = match inside.find("%25") {
                Some(zone) => {
                    unescaped_host(&inside[..zone], false)?
                        + &unescaped_host(&inside[zone..], true)?
                }
                None => unescaped_host(inside, false)?,
            };
            // Only an IPv6 address may stand in square brackets.
            match parse_ip_with_zone(&inside) {
                Some((IpAddr::V6(_), _)) => Some(format!("[{inside}]{colon_port}")),
                _ => None,
            }
        }
        Some(_) => None,
        None => {
            if let Some(first_colon) = host.find(':') {
                // For http and https a host has one colon at most, before
                // its port. Other schemes may have more, and the last one
                // counts.
                let colon = if scheme == "http" || scheme == "https" {
                    first_colon
                } else {
                    host.rfind(':').unwrap_or(first_colon)
                };
                if !valid_optional_port(&host[colon..]) {
                    return None;
                }
            }
            unescaped_host(host, false)
        }
    }
}

/// Nothing, or a colon and digits.
fn valid_optional_port(port: &str) -> bool {
    match port.strip_prefix(':') {
        Some(digits) => digits.bytes().all(|digit| digit.is_ascii_digit()),
        None => port.is_empty(),
    }
}

/// Whether every `%` in a text is followed by two hex digits.
fn escapes_are_whole(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            if at + 2 >= bytes.len()
                || !bytes[at + 1].is_ascii_hexdigit()
                || !bytes[at + 2].is_ascii_hexdigit()
            {
                return false;
            }
            at += 3;
        } else {
            at += 1;
        }
    }
    true
}

/// The characters that may stand in a host as they are.
fn may_stand_in_a_host(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || b"!\"$&'()*+,-.:;<=>[]_~".contains(&byte)
}

/// A host, or the zone of one, with its escapes worked out, or nothing if
/// it holds what a host may not. In a host only a byte that is not plain
/// ASCII may be escaped. In a zone anything may that could have stood there
/// as it is, and a space.
fn unescaped_host(text: &str, zone: bool) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if byte == b'%' {
            if at + 2 >= bytes.len() {
                return None;
            }
            let high = (bytes[at + 1] as char).to_digit(16)?;
            let low = (bytes[at + 2] as char).to_digit(16)?;
            let value = (high << 4 | low) as u8;
            let is_percent = &bytes[at..at + 3] == b"%25";
            if !zone && high < 8 && !is_percent {
                return None;
            }
            if zone && !is_percent && value != b' ' && !may_stand_in_a_host(value) {
                return None;
            }
            out.push(value);
            at += 3;
        } else {
            if byte < 0x80 && !may_stand_in_a_host(byte) {
                return None;
            }
            out.push(byte);
            at += 1;
        }
    }
    // Go keeps whatever bytes come out. Bytes that are not valid text can
    // name no address, and are shown here as the replacement character.
    Some(String::from_utf8_lossy(&out).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_and_port_are_parted_as_go_parts_them() {
        assert_eq!(
            split_host_port("203.0.113.9:18080"),
            Some(("203.0.113.9", "18080"))
        );
        assert_eq!(
            split_host_port("[2001:db8::1]:18080"),
            Some(("2001:db8::1", "18080"))
        );
        assert_eq!(split_host_port("host:"), Some(("host", "")));
        assert_eq!(split_host_port(":80"), Some(("", "80")));
        for refused in [
            "",
            "host",
            "a:b:c",
            "[::1]",
            "[::1]x:80",
            "[::1",
            "::1]:80",
            "a[b:80",
            "[a]b]:80",
            "[::1]:80]",
        ] {
            assert_eq!(split_host_port(refused), None, "{refused:?}");
        }
    }

    // Go: `url.Parse` refuses a web address with no scheme whose first
    // segment holds a colon ("first path segment in URL cannot contain
    // colon"). One with no scheme and no such colon is read as a path, and
    // one with a scheme and no slashes as having no host at all.
    #[test]
    fn a_web_address_with_no_scheme_and_a_colon_in_its_first_part_is_refused() {
        assert_eq!(web_address("1http://h"), None);
        assert_eq!(web_address("1a:b/c"), None);
        let no_host = Some(WebAddress {
            hostname: String::new(),
            port: String::new(),
        });
        assert_eq!(web_address("1a/b:c"), no_host);
        assert_eq!(web_address("a:b/c"), no_host);
    }

    #[test]
    fn the_address_for_every_machine_on_the_network_is_told_apart() {
        for every in ["255.255.255.255", "::ffff:255.255.255.255"] {
            assert!(is_broadcast(parse_ip(every).unwrap()), "{every}");
        }
        for other in ["255.255.255.254", "192.168.1.255", "ff02::1", "::"] {
            assert!(!is_broadcast(parse_ip(other).unwrap()), "{other}");
        }
    }

    // Found by the fourth round of outside review, part R15, E-1: no test
    // held the edges of these ranges, and narrowing fe80::/10 to fe80::/16,
    // or 224.0.0.0/4 to 224.0.0.0/8, went unseen.
    #[test]
    fn an_address_on_this_machines_own_link_is_told_apart() {
        for link in [
            "169.254.0.0",
            "169.254.169.254",
            "169.254.255.255",
            "::ffff:169.254.1.1",
            "fe80::1",
            "febf::1",
            "febf:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
        ] {
            assert!(is_link_local(parse_ip(link).unwrap()), "{link}");
        }
        for other in [
            "169.253.255.255",
            "169.255.0.0",
            "192.168.1.5",
            "fe7f:ffff::1",
            "fec0::1",
            "fd00::1",
            "::1",
        ] {
            assert!(!is_link_local(parse_ip(other).unwrap()), "{other}");
        }
    }

    #[test]
    fn the_address_that_means_none_is_told_apart() {
        for none in ["0.0.0.0", "::", "::ffff:0.0.0.0"] {
            assert!(is_unspecified(parse_ip(none).unwrap()), "{none}");
        }
        for other in ["0.0.0.1", "::1", "127.0.0.1", "1.0.0.0"] {
            assert!(!is_unspecified(parse_ip(other).unwrap()), "{other}");
        }
    }

    #[test]
    fn an_address_many_machines_listen_on_together_is_told_apart() {
        for many in [
            "224.0.0.1",
            "239.255.255.250",
            "::ffff:239.1.2.3",
            "ff02::1",
            "ff05::1:3",
        ] {
            assert!(is_multicast(parse_ip(many).unwrap()), "{many}");
        }
        for other in [
            "223.255.255.255",
            "240.0.0.1",
            "255.255.255.255",
            "fe80::1",
            "2001:db8::1",
        ] {
            assert!(!is_multicast(parse_ip(other).unwrap()), "{other}");
        }
    }

    #[test]
    fn an_address_of_ones_own_network_is_told_apart() {
        for own in [
            "10.0.0.1",
            "10.255.255.255",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.1.5",
            "100.64.0.1",
            "100.127.255.254",
            "::ffff:192.168.1.5",
            "fc00::1",
            "fd12:3456::1",
        ] {
            assert!(is_own_network(parse_ip(own).unwrap()), "{own}");
        }
        for other in [
            "11.0.0.1",
            "172.15.255.255",
            "172.32.0.1",
            "192.169.0.1",
            "100.63.255.255",
            "100.128.0.1",
            "127.0.0.1",
            "169.254.1.1",
            "203.0.113.5",
            "fe80::1",
            "fe00::1",
            "2001:db8::5",
            "::1",
        ] {
            assert!(!is_own_network(parse_ip(other).unwrap()), "{other}");
        }
    }

    #[test]
    fn an_ipv6_address_is_written_the_short_way() {
        for (read, written) in [
            ("2001:DB8:0:0:0:0:0:1", "2001:db8::1"),
            ("::", "::"),
            ("::1", "::1"),
            ("1:2:3:4:5:6:7:0", "1:2:3:4:5:6:7:0"),
            ("0:2:3:4:5:6:7:8", "0:2:3:4:5:6:7:8"),
            ("0:0:1:0:0:1:0:0", "::1:0:0:1:0:0"),
            ("1:0:0:2:0:0:0:3", "1:0:0:2::3"),
            ("fe80::", "fe80::"),
            ("::203.0.113.9", "::cb00:7109"),
        ] {
            let Some(IpAddr::V6(ip)) = parse_ip(read) else {
                panic!("{read} is not an IPv6 address");
            };
            assert_eq!(v6_text(ip), written, "{read}");
        }
    }
}
