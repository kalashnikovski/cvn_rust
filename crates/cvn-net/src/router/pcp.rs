//! Asking the router by PCP, the Port Control Protocol (RFC 6887).
//!
//! This is not in the Go program. PCP is the newer of the two protocols a
//! node falls back on when the router gives nothing by UPnP, and is asked
//! first: a router that speaks only the older one, NAT-PMP, answers a PCP
//! request by saying so, on the same port.

use std::net::{Ipv4Addr, Ipv6Addr};

use super::{
    FallbackError, GRANTED_FOR_NO_TIME, Held, LEASE_SECONDS, Round, Settings, Way, ask_gateway,
    can_be_an_outside_address,
};

/// The version byte of a PCP message.
const VERSION: u8 = 2;
/// The operation that makes a mapping.
const OP_MAP: u8 = 1;
/// Set, beside the operation, in an answer.
const ANSWER: u8 = 0x80;
/// The number TCP has among the internet's protocols.
const TCP: u8 = 6;
/// The length of a request to make a mapping, and of its answer.
const MAP_LENGTH: usize = 60;
/// The longest answer the standard allows.
const LONGEST_ANSWER: usize = 1100;

/// What the router granted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Granted {
    /// The router's outside address.
    pub external_ip: Ipv4Addr,
    /// How long the mappings are kept, in seconds: the shortest of them.
    pub lifetime: u32,
    /// The number each port's mapping was asked with, in the ports' order.
    /// A router gives a mapping back only to whoever names its number.
    pub nonces: Vec<[u8; 12]>,
}

/// Why PCP gave nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PcpError {
    /// The router said nothing.
    NotSpoken,
    /// The router said it speaks an older version: NAT-PMP is to be tried.
    OlderProtocol,
    /// The router speaks PCP and gave nothing.
    Failed(FallbackError),
}

impl From<FallbackError> for PcpError {
    fn from(error: FallbackError) -> Self {
        PcpError::Failed(error)
    }
}

/// The request to forward a TCP port to this machine for `lifetime` seconds.
/// `nonce` is twelve bytes of the client's choosing that the answer must
/// repeat. A lifetime of nought gives the mapping back.
pub fn map_request(
    client: Ipv4Addr,
    nonce: [u8; 12],
    internal_port: u16,
    suggested_external_port: u16,
    lifetime: u32,
) -> [u8; MAP_LENGTH] {
    let mut request = [0u8; MAP_LENGTH];
    request[0] = VERSION;
    request[1] = OP_MAP;
    // Bytes 2 and 3 are reserved and stay nought.
    request[4..8].copy_from_slice(&lifetime.to_be_bytes());
    // An IPv4 address is written as the IPv6 address that stands for it.
    request[8..24].copy_from_slice(&client.to_ipv6_mapped().octets());
    request[24..36].copy_from_slice(&nonce);
    request[36] = TCP;
    // Bytes 37 to 39 are reserved and stay nought.
    request[40..42].copy_from_slice(&internal_port.to_be_bytes());
    request[42..44].copy_from_slice(&suggested_external_port.to_be_bytes());
    // No outside address is asked for: "any IPv4 address" is written so.
    request[44..60].copy_from_slice(&Ipv4Addr::UNSPECIFIED.to_ipv6_mapped().octets());
    request
}

/// What a result code means, in the standard's names.
fn refusal(code: u8) -> String {
    let meaning = match code {
        1 => "unsupported version",
        2 => "not authorized: the router has port mapping switched off",
        3 => "malformed request",
        4 => "unsupported request",
        5 => "unsupported option",
        6 => "malformed option",
        7 => "network failure: the router has no outside address",
        8 => "no resources: the router can make no more mappings",
        9 => "unsupported protocol",
        10 => "this machine has as many mappings as the router allows it",
        11 => "the router cannot give that outside port or address",
        12 => "address mismatch: something between this machine and the router changes addresses",
        13 => "too many remote peers",
        _ => "an error it does not name",
    };
    format!("{meaning} (result {code})")
}

/// Asks the router to forward one TCP port, and returns the outside port and
/// address it gave and for how many seconds. Nothing more is asked once the
/// program is ending (`round`).
#[allow(clippy::too_many_arguments)]
fn map_tcp(
    settings: &Settings,
    gateway: Ipv4Addr,
    local_ip: Ipv4Addr,
    nonce: [u8; 12],
    internal_port: u16,
    suggested_external_port: u16,
    lifetime: u32,
    round: &Round,
) -> Result<(u16, Ipv6Addr, u32), PcpError> {
    let request = map_request(
        local_ip,
        nonce,
        internal_port,
        suggested_external_port,
        lifetime,
    );
    let answers = |datagram: &[u8]| {
        if datagram.len() < 4 {
            return false;
        }
        // A router that speaks only NAT-PMP answers in NAT-PMP's form.
        if datagram[0] == 0 {
            return true;
        }
        // Any other answer is the request sent back at its full length
        // with the router's word in it (RFC 6887), a refusal too. So it
        // must carry this request's nonce, protocol and port. Anything
        // else answers another request, or is somebody's guess. The same
        // standard has a client pass over an answer of more than 1,100
        // bytes, or of a length that is not a whole number of four bytes.
        datagram[1] == ANSWER | OP_MAP
            && datagram.len() >= MAP_LENGTH
            && datagram.len() <= LONGEST_ANSWER
            && datagram.len().is_multiple_of(4)
            && datagram[24..36] == nonce
            && datagram[36] == TCP
            && datagram[40..42] == internal_port.to_be_bytes()
    };
    let Some(answer) = ask_gateway(settings, gateway, local_ip, &request, answers, round)? else {
        return Err(PcpError::NotSpoken);
    };
    if answer[0] != VERSION {
        return Err(PcpError::OlderProtocol);
    }
    match answer[3] {
        0 if answer.len() >= MAP_LENGTH => {
            let mut address = [0u8; 16];
            address.copy_from_slice(&answer[44..60]);
            let granted = u32::from_be_bytes([answer[4], answer[5], answer[6], answer[7]]);
            // A mapping granted for no time does not exist. (Asking for no
            // time is how a mapping is given back, and is answered so.)
            if lifetime != 0 && granted == 0 {
                return Err(FallbackError::Refused {
                    way: Way::Pcp,
                    reason: GRANTED_FOR_NO_TIME.to_string(),
                }
                .into());
            }
            Ok((
                u16::from_be_bytes([answer[42], answer[43]]),
                Ipv6Addr::from(address),
                granted,
            ))
        }
        // A router that speaks another version of PCP may speak NAT-PMP.
        1 => Err(PcpError::OlderProtocol),
        code => Err(FallbackError::Refused {
            way: Way::Pcp,
            reason: refusal(code),
        }
        .into()),
    }
}

/// Asks the router to forward every one of `ports` to this machine, each to
/// the outside port of the same number. Each port the router grants is
/// written down in `round`, with the number it was asked with, so that it
/// can be given back if a later one is refused.
pub(crate) fn map_ports(
    settings: &Settings,
    gateway: Ipv4Addr,
    local_ip: Ipv4Addr,
    ports: &[u16],
    round: &Round,
) -> Result<Granted, PcpError> {
    let mut shortest = u32::MAX;
    let mut external_ip = Ipv4Addr::UNSPECIFIED;
    let mut nonces = Vec::with_capacity(ports.len());
    // What is given back is given back whatever comes.
    let to_its_end = Round::to_its_end();
    for port in ports {
        // The nonce is what lets the router tell a renewal from somebody
        // else's request for the same port, and lets this node tell the
        // router's answer from a forged one. A node keeps none from one
        // start to the next, so every request is a fresh one to the router.
        let mut nonce = [0u8; 12];
        getrandom::fill(&mut nonce).map_err(|_| FallbackError::NoLanSocket)?;
        let (given, address, lifetime) = map_tcp(
            settings,
            gateway,
            local_ip,
            nonce,
            *port,
            *port,
            LEASE_SECONDS,
            round,
        )?;
        if given != *port {
            // Nobody calls a node on any port but its own. What the router
            // offered is given back; if that fails it lapses by itself.
            let _ = map_tcp(settings, gateway, local_ip, nonce, *port, 0, 0, &to_its_end);
            return Err(FallbackError::PortTaken {
                wanted: *port,
                given,
            }
            .into());
        }
        // A mapping this node will not use is given back, as one to
        // another port is; if that fails it lapses by itself.
        let give_back = || {
            let _ = map_tcp(settings, gateway, local_ip, nonce, *port, 0, 0, &to_its_end);
        };
        let Some(address) = address.to_ipv4_mapped() else {
            give_back();
            return Err(FallbackError::Refused {
                way: Way::Pcp,
                reason: format!("the router gave an address of another kind ({address})"),
            }
            .into());
        };
        if !can_be_an_outside_address(address) {
            give_back();
            return Err(FallbackError::Refused {
                way: Way::Pcp,
                reason: format!(
                    "the router gave an outside address that is no address ({address})"
                ),
            }
            .into());
        }
        round.granted(
            *port,
            Held::Pcp {
                gateway,
                nonces: vec![nonce],
            },
        );
        external_ip = address;
        shortest = shortest.min(lifetime);
        nonces.push(nonce);
    }
    Ok(Granted {
        external_ip,
        lifetime: shortest,
        nonces,
    })
}

/// Gives the mappings of `ports` back, each named by the number it was
/// asked with, and says whether the router agreed for all of them.
pub fn give_ports_back(
    settings: &Settings,
    gateway: Ipv4Addr,
    local_ip: Ipv4Addr,
    ports: &[u16],
    nonces: &[[u8; 12]],
) -> bool {
    if nonces.len() != ports.len() {
        return false;
    }
    // RFC 6887, section 15: a lifetime of nought and no outside port, under
    // the mapping's own number. Every port is asked for, also after one the
    // router refused or did not answer for.
    ports.iter().zip(nonces).fold(true, |all, (port, nonce)| {
        let agreed = map_tcp(
            settings,
            gateway,
            local_ip,
            *nonce,
            *port,
            0,
            0,
            &Round::to_its_end(),
        )
        .is_ok();
        all && agreed
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_is_laid_out_as_the_standard_draws_it() {
        let nonce = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        let request = map_request(Ipv4Addr::new(192, 168, 1, 50), nonce, 18080, 18080, 3600);
        // RFC 6887, section 7.1: the header every request begins with.
        let mut want = vec![
            2, // version
            1, // a request (top bit clear) to make a mapping
            0, 0, // reserved
            0, 0, 0x0E, 0x10, // lifetime, 3600 seconds
            // The client's address, 192.168.1.50, as ::ffff:192.168.1.50.
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 192, 168, 1, 50,
        ];
        // Section 11.1: what follows in a request to make a mapping.
        want.extend_from_slice(&nonce);
        want.extend_from_slice(&[
            6, // TCP
            0, 0, 0, // reserved
            0x46, 0xA0, // inside port 18080
            0x46, 0xA0, // suggested outside port 18080
            // No outside address asked for: ::ffff:0.0.0.0.
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0, 0,
        ]);
        assert_eq!(request.to_vec(), want);
        assert_eq!(request.len(), 60);
    }
}
