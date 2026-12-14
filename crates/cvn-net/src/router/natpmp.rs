//! Asking the router by NAT-PMP (RFC 6886).
//!
//! This is not in the Go program. It is the older of the two protocols a
//! node falls back on when the router gives nothing by UPnP. A request is
//! one small datagram to port 5351 of the router, and the answer one small
//! datagram back.

use std::net::Ipv4Addr;

use super::{
    FallbackError, GRANTED_FOR_NO_TIME, Held, LEASE_SECONDS, Round, Settings, Way, ask_gateway,
    can_be_an_outside_address,
};

/// The version byte of every NAT-PMP message.
const VERSION: u8 = 0;
/// "What is your outside address?"
const OP_EXTERNAL_ADDRESS: u8 = 0;
/// "Forward this TCP port."
const OP_MAP_TCP: u8 = 2;
/// Added to the operation in an answer.
const ANSWER: u8 = 128;

/// What the router granted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Granted {
    /// The router's outside address, if it said.
    pub external_ip: Option<Ipv4Addr>,
    /// How long the mappings are kept, in seconds: the shortest of them.
    pub lifetime: u32,
}

/// The request for the router's outside address: two bytes.
pub fn external_address_request() -> [u8; 2] {
    [VERSION, OP_EXTERNAL_ADDRESS]
}

/// The request to forward a TCP port for `lifetime` seconds. A lifetime of
/// nought, with a suggested outside port of nought, gives a mapping back.
pub fn map_tcp_request(
    internal_port: u16,
    suggested_external_port: u16,
    lifetime: u32,
) -> [u8; 12] {
    let mut request = [0u8; 12];
    request[0] = VERSION;
    request[1] = OP_MAP_TCP;
    // Bytes 2 and 3 are reserved and stay nought.
    request[4..6].copy_from_slice(&internal_port.to_be_bytes());
    request[6..8].copy_from_slice(&suggested_external_port.to_be_bytes());
    request[8..12].copy_from_slice(&lifetime.to_be_bytes());
    request
}

/// What a result code means, in the standard's words.
fn refusal(code: u16) -> String {
    let meaning = match code {
        1 => "unsupported version",
        2 => "not authorized: the router has port mapping switched off",
        3 => "network failure: the router has no outside address",
        4 => "out of resources: the router can make no more mappings",
        5 => "unsupported request",
        _ => "an error it does not name",
    };
    format!("{meaning} (result {code})")
}

fn refused(code: u16) -> FallbackError {
    FallbackError::Refused {
        way: Way::NatPmp,
        reason: refusal(code),
    }
}

/// Whether a datagram is the router's answer to the operation `op`: either
/// the answer in full, or the short one a router gives when it speaks
/// another version.
fn answers(op: u8, least: usize) -> impl Fn(&[u8]) -> bool {
    move |datagram: &[u8]| {
        datagram.len() >= 4
            && datagram[0] == VERSION
            && ((datagram[1] == ANSWER + op
                && (datagram.len() >= least || result_of(datagram) != 0))
                || (datagram[1] == 0 && result_of(datagram) == 1))
    }
}

fn result_of(datagram: &[u8]) -> u16 {
    u16::from_be_bytes([datagram[2], datagram[3]])
}

/// Asks the router to forward one TCP port, and returns the outside port it
/// gave and for how many seconds. Nothing more is asked once the program is
/// ending (`round`).
fn map_tcp(
    settings: &Settings,
    gateway: Ipv4Addr,
    local_ip: Ipv4Addr,
    internal_port: u16,
    suggested_external_port: u16,
    lifetime: u32,
    round: &Round,
) -> Result<(u16, u32), FallbackError> {
    let request = map_tcp_request(internal_port, suggested_external_port, lifetime);
    let for_this_port = |datagram: &[u8]| {
        answers(OP_MAP_TCP, 16)(datagram)
            // An answer for another port is an answer to another request.
            && (datagram.len() < 16 || datagram[8..10] == internal_port.to_be_bytes())
    };
    let Some(answer) = ask_gateway(settings, gateway, local_ip, &request, for_this_port, round)?
    else {
        return Err(FallbackError::NotSpoken);
    };
    match result_of(&answer) {
        0 if answer.len() >= 16 => {
            let granted = u32::from_be_bytes([answer[12], answer[13], answer[14], answer[15]]);
            // A mapping granted for no time does not exist. (Asking for no
            // time is how a mapping is given back, and is answered so.)
            if lifetime != 0 && granted == 0 {
                return Err(FallbackError::Refused {
                    way: Way::NatPmp,
                    reason: GRANTED_FOR_NO_TIME.to_string(),
                });
            }
            Ok((u16::from_be_bytes([answer[10], answer[11]]), granted))
        }
        code => Err(refused(code)),
    }
}

/// Asks the router for its outside address.
fn external_address(
    settings: &Settings,
    gateway: Ipv4Addr,
    local_ip: Ipv4Addr,
    round: &Round,
) -> Result<Ipv4Addr, FallbackError> {
    let request = external_address_request();
    let answers = answers(OP_EXTERNAL_ADDRESS, 12);
    let Some(answer) = ask_gateway(settings, gateway, local_ip, &request, answers, round)? else {
        return Err(FallbackError::NotSpoken);
    };
    match result_of(&answer) {
        0 if answer.len() >= 12 && answer[1] == ANSWER + OP_EXTERNAL_ADDRESS => {
            let address = Ipv4Addr::new(answer[8], answer[9], answer[10], answer[11]);
            if !can_be_an_outside_address(address) {
                return Err(FallbackError::Refused {
                    way: Way::NatPmp,
                    reason: format!(
                        "the router gave an outside address that is no address ({address})"
                    ),
                });
            }
            Ok(address)
        }
        code => Err(refused(code)),
    }
}

/// Asks the router to forward every one of `ports` to this machine, each to
/// the outside port of the same number. Each port the router grants is
/// written down in `round`, so that it can be given back if a later one is
/// refused.
pub(crate) fn map_ports(
    settings: &Settings,
    gateway: Ipv4Addr,
    local_ip: Ipv4Addr,
    ports: &[u16],
    round: &Round,
) -> Result<Granted, FallbackError> {
    let mut shortest = u32::MAX;
    for port in ports {
        let (given, lifetime) = map_tcp(
            settings,
            gateway,
            local_ip,
            *port,
            *port,
            LEASE_SECONDS,
            round,
        )?;
        if given != *port {
            // Nobody calls a node on any port but its own. What the router
            // offered is given back; if that fails it lapses by itself.
            let to_its_end = Round::to_its_end();
            let _ = map_tcp(settings, gateway, local_ip, *port, 0, 0, &to_its_end);
            return Err(FallbackError::PortTaken {
                wanted: *port,
                given,
            });
        }
        round.granted(*port, Held::NatPmp { gateway });
        shortest = shortest.min(lifetime);
    }
    let external_ip = external_address(settings, gateway, local_ip, round);
    if round.has_ended() {
        return Err(FallbackError::Ended);
    }
    Ok(Granted {
        // A router that maps ports and will not say its address is still
        // forwarding them.
        external_ip: external_ip.ok(),
        lifetime: shortest,
    })
}

/// Gives the mappings of `ports` back, and says whether the router agreed
/// for all of them.
pub fn give_ports_back(
    settings: &Settings,
    gateway: Ipv4Addr,
    local_ip: Ipv4Addr,
    ports: &[u16],
) -> bool {
    // RFC 6886, section 3.4: no outside port and a lifetime of nought. Every
    // port is asked for, also after one the router refused.
    ports.iter().fold(true, |all, port| {
        let to_its_end = Round::to_its_end();
        let agreed = map_tcp(settings, gateway, local_ip, *port, 0, 0, &to_its_end).is_ok();
        all && agreed
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_requests_are_laid_out_as_the_standard_draws_them() {
        // RFC 6886, section 3.2: version 0, operation 0.
        assert_eq!(external_address_request(), [0, 0]);
        // Section 3.3: version, operation 2 for TCP, two reserved bytes,
        // the inside port, the suggested outside port, the lifetime, each
        // with its most significant byte first. Port 18080 is 0x46A0, and
        // 3600 seconds is 0x00000E10.
        assert_eq!(
            map_tcp_request(18080, 18080, 3600),
            [0, 2, 0, 0, 0x46, 0xA0, 0x46, 0xA0, 0, 0, 0x0E, 0x10]
        );
        // Giving a mapping back: no outside port and a lifetime of nought.
        assert_eq!(
            map_tcp_request(18081, 0, 0),
            [0, 2, 0, 0, 0x46, 0xA1, 0, 0, 0, 0, 0, 0]
        );
    }

    #[test]
    fn only_an_answer_to_the_request_is_taken_for_one() {
        let to_a_mapping = answers(OP_MAP_TCP, 16);
        // The answer in full.
        assert!(to_a_mapping(&[
            0, 130, 0, 0, 0, 0, 0, 9, 0x46, 0xA0, 0x46, 0xA0, 0, 0, 0x0E, 0x10
        ]));
        // A refusal may be short.
        assert!(to_a_mapping(&[0, 130, 0, 2, 0, 0, 0, 9]));
        // The answer of a router that speaks another version.
        assert!(to_a_mapping(&[0, 0, 0, 1, 0, 0, 0, 9]));
        // An answer to another operation, a request, a success cut short,
        // another version, and too little to be anything.
        assert!(!to_a_mapping(&[0, 128, 0, 0, 0, 0, 0, 9, 203, 0, 113, 7]));
        assert!(!to_a_mapping(&[
            0, 2, 0, 0, 0x46, 0xA0, 0x46, 0xA0, 0, 0, 0x0E, 0x10
        ]));
        assert!(!to_a_mapping(&[0, 130, 0, 0, 0, 0, 0, 9]));
        assert!(!to_a_mapping(&[
            2, 130, 0, 0, 0, 0, 0, 9, 0, 0, 0, 0, 0, 0, 0, 0
        ]));
        assert!(!to_a_mapping(&[0, 130, 0]));
    }
}
