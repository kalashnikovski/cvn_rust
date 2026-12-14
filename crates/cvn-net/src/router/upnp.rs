//! Asking the router by UPnP.
//!
//! A port of the Go program's `nat_traversal.go`: the same search on the
//! home network, the same reading of the router's description, the same two
//! requests. The node searches for the router, reads where its "WAN
//! connection" service is to be asked, asks it to forward each port for an
//! hour, and asks for the router's outside address.
//!
//! In two things it is stricter than the Go program, on purpose (numbers 42
//! and 43 in `PARITY.md`). Where this machine's router is known, only an
//! answer from the router's own address is believed, and the requests go
//! only to the address the description was read from. And the outside
//! address the router gives is taken only if it is an address a router can
//! have.

use std::collections::HashSet;
use std::io::Read;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::time::Instant;

use quick_xml::events::Event;

use super::{Held, LEASE_SECONDS, Round, Settings, can_be_an_outside_address, default_gateway};

/// Why UPnP gave nothing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UpnpError {
    #[error("cannot open a LAN socket")]
    NoLanSocket,
    #[error("no UPnP router answered; UPnP is probably switched off on the router")]
    NoRouterAnswered,
    #[error("router refused port {port}: {reason}")]
    Refused { port: u16, reason: String },
    #[error("the node is ending")]
    Ended,
}

/// What a router may call itself in answer to the search.
const SEARCH_TARGETS: [&str; 4] = [
    "urn:schemas-upnp-org:device:InternetGatewayDevice:1",
    "urn:schemas-upnp-org:service:WANIPConnection:1",
    "urn:schemas-upnp-org:service:WANIPConnection:2",
    "urn:schemas-upnp-org:service:WANPPPConnection:1",
];

/// What a router that forwards the ports by UPnP said, and where it is
/// asked: that is needed again to have it stop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Granted {
    /// The router's outside address as the router reports it, or an empty
    /// text if the router does not say.
    pub external_ip: String,
    /// Where the router's WAN connection service is asked.
    pub control_url: String,
    /// The name of that service.
    pub service_type: String,
}

/// Finds the router and asks it to forward every one of `ports`. Each port
/// the router grants is written down in `round`, so that it can be given
/// back if a later one is refused. Once the program is ending nothing more
/// is asked.
pub(crate) fn map_ports(
    settings: &Settings,
    local_ip: Ipv4Addr,
    ports: &[u16],
    round: &Round,
) -> Result<Granted, UpnpError> {
    let (control_url, service_type) = discover_gateway_in(settings, local_ip, round)?;
    for port in ports {
        let refused = |reason| UpnpError::Refused {
            port: *port,
            reason,
        };
        add_port_mapping(
            settings,
            &control_url,
            &service_type,
            *port,
            local_ip,
            round,
        )
        .ok_or(UpnpError::Ended)?
        .map_err(refused)?;
        round.granted(
            *port,
            Held::Upnp {
                control_url: control_url.clone(),
                service_type: service_type.clone(),
            },
        );
    }
    let external_ip = external_ip(settings, &control_url, &service_type, round);
    if round.has_ended() {
        return Err(UpnpError::Ended);
    }
    Ok(Granted {
        external_ip: external_ip.unwrap_or_default(),
        control_url,
        service_type,
    })
}

/// Asks the router to stop forwarding every one of `ports`, and says
/// whether it agreed for all of them. The router is asked where it was
/// asked to forward them; it is not searched for again.
pub fn give_ports_back(
    settings: &Settings,
    control_url: &str,
    service_type: &str,
    ports: &[u16],
) -> bool {
    // Every port is asked for, also after one the router refused.
    ports.iter().fold(true, |all, port| {
        // WANIPConnection:1, 2.4.17: any caller, the outside port, TCP.
        let arguments = format!(
            "<NewRemoteHost></NewRemoteHost><NewExternalPort>{port}</NewExternalPort><NewProtocol>TCP</NewProtocol>"
        );
        let agreed = soap_call(
            settings,
            control_url,
            service_type,
            "DeletePortMapping",
            &arguments,
            &Round::to_its_end(),
        )
        .is_some_and(|answer| answer.is_ok_and(|(status, _)| status == 200));
        all && agreed
    })
}

/// Sends a search out on the home network and returns the control URL and
/// service type of the first router that answers.
pub fn discover_gateway(
    settings: &Settings,
    local_ip: Ipv4Addr,
) -> Result<(String, String), UpnpError> {
    discover_gateway_in(settings, local_ip, &Round::to_its_end())
}

/// [`discover_gateway`], which stops once the program is ending.
fn discover_gateway_in(
    settings: &Settings,
    local_ip: Ipv4Addr,
    round: &Round,
) -> Result<(String, String), UpnpError> {
    if round.has_ended() {
        return Err(UpnpError::Ended);
    }
    let socket = UdpSocket::bind((local_ip, 0)).map_err(|_| UpnpError::NoLanSocket)?;
    for target in SEARCH_TARGETS {
        let search = format!(
            "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {target}\r\n\r\n"
        );
        let _ = socket.send_to(search.as_bytes(), settings.ssdp_address);
    }

    // This machine's router, found as it is for PCP and NAT-PMP. Nothing
    // when the system does not say which it is.
    let gateway = settings.gateway.or_else(default_gateway);
    let until = Instant::now() + settings.ssdp_wait;
    let mut tried = HashSet::new();
    let mut buffer = [0u8; 4096];
    loop {
        // Nothing is waited for once the program is ending: no answer to the
        // search grants anything.
        if round.has_ended() {
            return Err(UpnpError::Ended);
        }
        let Some(left) = round.next_wait(Some(until), &mut None) else {
            break;
        };
        if socket.set_read_timeout(Some(left)).is_err() {
            break;
        }
        let (length, sender) = match socket.recv_from(&mut buffer) {
            Ok(heard) => heard,
            // Waited as long as was said; the next wait is looked at.
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                ) =>
            {
                continue;
            }
            Err(_) => break,
        };
        let location = ssdp_header(&String::from_utf8_lossy(&buffer[..length]), "location");
        if location.is_empty() || !tried.insert(location.clone()) {
            continue;
        }
        if !is_believed(settings, gateway, sender.ip(), &location) {
            continue;
        }
        match fetch_control_url(settings, &location, round) {
            Some(Ok(found)) => return Ok(found),
            Some(Err(_)) => {}
            None => return Err(UpnpError::Ended),
        }
    }
    Err(UpnpError::NoRouterAnswered)
}

/// Whether an answer to the search is believed to be the router's. `sender`
/// is the address it came from, `location` where it says its description is
/// read, and `gateway` this machine's router, if the system says which it
/// is.
///
/// Go: `discoverUPnPGateway` believes any device with a home address that
/// answers the search and serves its own description, so anybody on the
/// home network can pass for the router. That is mended here (number 42 in
/// `PARITY.md`): where this machine's router is known, only an answer from
/// the router's own address is believed. Where it is not known, the Go
/// program's rule is all there is to go by, and is kept.
fn is_believed(
    settings: &Settings,
    gateway: Option<Ipv4Addr>,
    sender: IpAddr,
    location: &str,
) -> bool {
    // Only a description served by the device on the home network that
    // answered is believed.
    let served_by_the_sender = hostname(location).is_some_and(|host| host == sender.to_string());
    let is_the_router = gateway.is_none_or(|gateway| sender == IpAddr::V4(gateway));
    served_by_the_sender && (settings.behind_nat)(sender) && is_the_router
}

/// The value of a header in an answer to the search, or an empty text. The
/// header's name is matched whatever its capitals.
pub fn ssdp_header(response: &str, name: &str) -> String {
    response
        .split("\r\n")
        .filter_map(|line| line.split_once(':'))
        .find(|(header, _)| !header.is_empty() && header.trim().eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim().to_string())
        .unwrap_or_default()
}

/// One exchange with the router over HTTP. Any status is an answer: a
/// router says "no" with a status of 500 and the reason in the body.
///
/// Go: `http.Client` goes wherever an answer redirects it, up to ten times,
/// so a description or a request can be led to another machine after the
/// host it was sent to was checked. That is mended here (number 42 in
/// `PARITY.md`): no redirect is followed. A redirect is an answer like any
/// other, and one that is not taken.
fn http_agent(settings: &Settings) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(settings.http_timeout))
        .http_status_as_error(false)
        .max_redirects(0)
        .build()
        .into()
}

/// Reads the router's description of itself and returns the control URL and
/// the type of its WAN connection service. Nothing comes back where the
/// program ended first (`Round::unless_it_ends`).
fn fetch_control_url(
    settings: &Settings,
    location: &str,
    round: &Round,
) -> Option<Result<(String, String), String>> {
    let (settings, location) = (settings.clone(), location.to_string());
    round.unless_it_ends(move || fetch_control_url_now(&settings, &location))
}

fn fetch_control_url_now(settings: &Settings, location: &str) -> Result<(String, String), String> {
    let mut response = http_agent(settings)
        .get(location)
        .call()
        .map_err(|error| error.to_string())?;
    if response.status().is_redirection() {
        // Not followed, and whatever came with it is no description (number
        // 42 in `PARITY.md`, see `http_agent`).
        return Err(format!(
            "the description at {location} is said to be elsewhere (HTTP {})",
            response.status().as_u16()
        ));
    }
    let mut body = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(1 << 20)
        .read_to_end(&mut body)
        .map_err(|error| error.to_string())?;
    control_url_from_description(location, &body)
}

/// Finds, in a router's description of itself, the first service that is a
/// WAN connection and has a control URL, and works out that URL in full.
/// `location` is where the description was read from.
///
/// The description is gone through tag by tag, as the Go program does. A
/// text counts for the tag that was opened last and not closed since; what
/// stands between a closing tag and the next opening one counts for nothing.
pub fn control_url_from_description(
    location: &str,
    body: &[u8],
) -> Result<(String, String), String> {
    let text = String::from_utf8_lossy(body);
    let mut reader = quick_xml::Reader::from_str(&text);
    reader.config_mut().expand_empty_elements = true;

    let (mut url_base, mut element) = (String::new(), String::new());
    let (mut service_type, mut control_path) = (String::new(), String::new());
    let (mut found_type, mut found_path) = (String::new(), String::new());
    let mut said = String::new();
    while let Ok(event) = reader.read_event() {
        // What was said since the last tag counts for the tag open then.
        let tag_or_end = matches!(event, Event::Start(_) | Event::End(_) | Event::Eof);
        if tag_or_end {
            let told = std::mem::take(&mut said);
            let told = told.trim();
            if !told.is_empty() {
                match element.as_str() {
                    "URLBase" => url_base = told.to_string(),
                    "serviceType" => service_type = told.to_string(),
                    "controlURL" => control_path = told.to_string(),
                    _ => {}
                }
            }
        }
        match event {
            Event::Start(tag) => {
                element = tag.local_name().as_ref().to_string();
                if element == "service" {
                    service_type.clear();
                    control_path.clear();
                }
            }
            Event::End(tag) => {
                let is_wan_connection = service_type.contains(":WANIPConnection:")
                    || service_type.contains(":WANPPPConnection:");
                if tag.local_name().as_ref() == "service"
                    && found_type.is_empty()
                    && is_wan_connection
                    && !control_path.is_empty()
                {
                    found_type = service_type.clone();
                    found_path = control_path.clone();
                }
                element.clear();
            }
            Event::Text(part) => said.push_str(&part),
            Event::CData(part) => said.push_str(&part),
            Event::GeneralRef(reference) => {
                if let Some(character) = character_of(&reference) {
                    said.push(character);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if found_type.is_empty() {
        return Err("router description lists no WAN connection service".to_string());
    }
    let mut base = location.to_string();
    if hostname(location).is_none() {
        return Err(format!(
            "{location} is not an address a description can be read from"
        ));
    }
    // A base the description names is used only if it is on the same host.
    if !url_base.is_empty()
        && hostname(&url_base).is_some_and(|host| Some(host) == hostname(location))
    {
        base = url_base;
    }
    let control = resolve(&base, &found_path)
        .ok_or_else(|| format!("{found_path} is not a place on {base}"))?;
    // Go: `upnpFetchControlURL` sends the requests wherever the description
    // says, on any machine. That is mended here (number 42 in `PARITY.md`):
    // the requests go only to the address the description was read from. A
    // description that points them at another machine is not followed.
    if hostname(&control) != hostname(location) {
        return Err(format!(
            "the description at {location} points requests at another machine ({control})"
        ));
    }
    Ok((control, found_type))
}

/// The character an XML reference stands for: one of the five named ones, or
/// a character given by its number.
fn character_of(reference: &str) -> Option<char> {
    match reference {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let number = reference.strip_prefix('#')?;
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => number.parse().ok()?,
            };
            char::from_u32(code)
        }
    }
}

/// The parts of an address like `http://192.168.1.1:5000/rootDesc.xml`.
struct Parts<'a> {
    scheme: &'a str,
    /// The host with its port, and anything before an `@`.
    authority: &'a str,
    /// From the first `/` up to a `?` or `#`.
    path: &'a str,
}

fn parts(url: &str) -> Option<Parts<'_>> {
    let (scheme, rest) = url.split_once("://")?;
    if !is_scheme(scheme) {
        return None;
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let after = &rest[authority_end..];
    let path_end = after.find(['?', '#']).unwrap_or(after.len());
    Some(Parts {
        scheme,
        authority: &rest[..authority_end],
        path: &after[..path_end],
    })
}

fn is_scheme(text: &str) -> bool {
    text.starts_with(|first: char| first.is_ascii_alphabetic())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

/// The host an address names, without its port.
pub fn hostname(url: &str) -> Option<&str> {
    let authority = parts(url)?.authority;
    let host_and_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = match host_and_port.strip_prefix('[') {
        Some(bracketed) => bracketed.split_once(']')?.0,
        None => match host_and_port.rsplit_once(':') {
            Some((host, port)) if port.bytes().all(|c| c.is_ascii_digit()) => host,
            _ => host_and_port,
        },
    };
    (!host.is_empty()).then_some(host)
}

/// Takes `.` and `..` steps out of a path.
fn without_dot_steps(path: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    let steps: Vec<&str> = path.split('/').collect();
    for (place, step) in steps.iter().enumerate() {
        let last = place + 1 == steps.len();
        match *step {
            "." => {
                if last {
                    kept.push("");
                }
            }
            ".." => {
                if kept.len() > 1 {
                    kept.pop();
                }
                if last {
                    kept.push("");
                }
            }
            step => kept.push(step),
        }
    }
    kept.join("/")
}

/// Works out the address a reference found at `base` points to: an address
/// in full, a path from the top of the same host, or a path beside the base.
/// This covers what a router's description holds; it is not every case of
/// the standard for addresses.
pub fn resolve(base: &str, reference: &str) -> Option<String> {
    if reference
        .split_once(':')
        .is_some_and(|(scheme, _)| is_scheme(scheme))
    {
        return Some(reference.to_string());
    }
    let base_parts = parts(base)?;
    let (scheme, authority) = (base_parts.scheme, base_parts.authority);
    if reference.starts_with("//") {
        return Some(format!("{scheme}:{reference}"));
    }
    if reference.is_empty() {
        return Some(format!("{scheme}://{authority}{}", base_parts.path));
    }
    let rest_at = reference.find(['?', '#']).unwrap_or(reference.len());
    let (path, rest) = reference.split_at(rest_at);
    let whole_path = if path.is_empty() {
        base_parts.path.to_string()
    } else if path.starts_with('/') {
        without_dot_steps(path)
    } else {
        // Beside the base: everything up to its last `/`, then the path.
        let folder_end = base_parts.path.rfind('/').map_or(0, |at| at + 1);
        let folder = if folder_end == 0 {
            "/"
        } else {
            &base_parts.path[..folder_end]
        };
        without_dot_steps(&format!("{folder}{path}"))
    };
    Some(format!("{scheme}://{authority}{whole_path}{rest}"))
}

/// Asks the router's WAN connection service to do one thing, and returns the
/// status it answered with and what it said. Nothing comes back where the
/// program ended first (`Round::unless_it_ends`).
fn soap_call(
    settings: &Settings,
    control_url: &str,
    service_type: &str,
    action: &str,
    arguments: &str,
    round: &Round,
) -> Option<Result<(u16, String), String>> {
    let settings = settings.clone();
    let [control_url, service_type, action, arguments] =
        [control_url, service_type, action, arguments].map(str::to_string);
    round.unless_it_ends(move || {
        soap_call_now(&settings, &control_url, &service_type, &action, &arguments)
    })
}

fn soap_call_now(
    settings: &Settings,
    control_url: &str,
    service_type: &str,
    action: &str,
    arguments: &str,
) -> Result<(u16, String), String> {
    let envelope = format!(
        "<?xml version=\"1.0\"?>\
         <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\">\
         <s:Body><u:{action} xmlns:u=\"{service_type}\">{arguments}</u:{action}></s:Body></s:Envelope>"
    );
    let mut response = http_agent(settings)
        .post(control_url)
        .header("Content-Type", "text/xml; charset=\"utf-8\"")
        .header("SOAPAction", format!("\"{service_type}#{action}\""))
        .send(envelope.as_str())
        .map_err(|error| error.to_string())?;
    let status = response.status().as_u16();
    let mut body = Vec::new();
    // What could be read is used, as far as it goes.
    let _ = response
        .body_mut()
        .as_reader()
        .take(1 << 16)
        .read_to_end(&mut body);
    Ok((status, String::from_utf8_lossy(&body).into_owned()))
}

/// Asks the router to forward one TCP port to this machine for an hour.
/// Nothing comes back where the program ended before the router answered.
fn add_port_mapping(
    settings: &Settings,
    control_url: &str,
    service_type: &str,
    port: u16,
    local_ip: Ipv4Addr,
    round: &Round,
) -> Option<Result<(), String>> {
    let attempt = |lease_seconds: u32| {
        let arguments = format!(
            "<NewRemoteHost></NewRemoteHost><NewExternalPort>{port}</NewExternalPort><NewProtocol>TCP</NewProtocol>\
             <NewInternalPort>{port}</NewInternalPort><NewInternalClient>{local_ip}</NewInternalClient><NewEnabled>1</NewEnabled>\
             <NewPortMappingDescription>Covenant Standard node</NewPortMappingDescription><NewLeaseDuration>{lease_seconds}</NewLeaseDuration>"
        );
        soap_call(
            settings,
            control_url,
            service_type,
            "AddPortMapping",
            &arguments,
            round,
        )
    };
    let (mut status, mut body) = match attempt(LEASE_SECONDS)? {
        Ok(answer) => answer,
        Err(error) => return Some(Err(error)),
    };
    if status != 200 && body.contains("<errorCode>725</errorCode>") {
        // This router only accepts mappings without an expiry.
        (status, body) = match attempt(0)? {
            Ok(answer) => answer,
            Err(error) => return Some(Err(error)),
        };
    }
    if status != 200 {
        let described = body
            .split_once("<errorDescription>")
            .and_then(|(_, after)| {
                after
                    .split_once("</errorDescription>")
                    .map(|(description, _)| description)
            });
        return Some(Err(match described {
            Some(description) => description.to_string(),
            None => format!("HTTP {status}"),
        }));
    }
    Some(Ok(()))
}

/// The router's outside address as the router reports it. Nothing if the
/// router does not say, or says something that cannot be its address, or
/// the program ended before it said.
fn external_ip(
    settings: &Settings,
    control_url: &str,
    service_type: &str,
    round: &Round,
) -> Option<String> {
    let (status, body) = soap_call(
        settings,
        control_url,
        service_type,
        "GetExternalIPAddress",
        "",
        round,
    )?
    .ok()?;
    if status != 200 {
        return None;
    }
    let start = body.find("<NewExternalIPAddress>")?;
    let end = body
        .find("</NewExternalIPAddress>")
        .filter(|end| *end >= start)?;
    let from = start + "<NewExternalIPAddress>".len();
    // Go: `upnpGetExternalIP` takes whatever stands between the tags for the
    // node's outside address, without a look at it, and the owner is shown
    // it. That is mended here (number 43 in `PARITY.md`): what stands there
    // must be an address, and one a router can have, as by PCP and NAT-PMP.
    // Anything else is taken as not said.
    let said: Ipv4Addr = body.get(from..end)?.trim().parse().ok()?;
    can_be_an_outside_address(said).then(|| said.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_of_the_search_answer_is_found_whatever_its_capitals() {
        let answer = "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=120\r\nLocation:  http://192.168.1.1:5000/rootDesc.xml \r\nST: x\r\n\r\n";
        assert_eq!(
            ssdp_header(answer, "location"),
            "http://192.168.1.1:5000/rootDesc.xml"
        );
        assert_eq!(
            ssdp_header(answer, "LOCATION"),
            "http://192.168.1.1:5000/rootDesc.xml"
        );
        assert_eq!(ssdp_header(answer, "usn"), "");
        // A line that begins with a colon has no name.
        assert_eq!(ssdp_header(": x\r\nlocation: y", "location"), "y");
    }

    #[test]
    fn the_host_of_an_address_is_read_without_its_port() {
        for (url, host) in [
            ("http://192.168.1.1:5000/rootDesc.xml", Some("192.168.1.1")),
            ("http://192.168.1.1/rootDesc.xml", Some("192.168.1.1")),
            ("http://192.168.1.1", Some("192.168.1.1")),
            ("http://user@10.0.0.138:49152/x?y", Some("10.0.0.138")),
            ("http://[fe80::1]:5000/x", Some("fe80::1")),
            ("192.168.1.1:5000/x", None),
            ("http:///x", None),
            ("", None),
        ] {
            assert_eq!(hostname(url), host, "{url}");
        }
    }

    #[test]
    fn a_reference_is_worked_out_against_where_it_was_found() {
        let base = "http://192.168.1.1:5000/desc/root.xml";
        for (reference, want) in [
            ("/ctl/IPConn", "http://192.168.1.1:5000/ctl/IPConn"),
            ("ctl/IPConn", "http://192.168.1.1:5000/desc/ctl/IPConn"),
            ("../ctl/IPConn", "http://192.168.1.1:5000/ctl/IPConn"),
            ("./ctl", "http://192.168.1.1:5000/desc/ctl"),
            (
                "http://192.168.1.1:49152/upnp/control/WANIPConn1",
                "http://192.168.1.1:49152/upnp/control/WANIPConn1",
            ),
            ("//192.168.1.1:80/ctl", "http://192.168.1.1:80/ctl"),
            (
                "/ctl?service=1&x=2",
                "http://192.168.1.1:5000/ctl?service=1&x=2",
            ),
            ("?x=1", "http://192.168.1.1:5000/desc/root.xml?x=1"),
            ("", "http://192.168.1.1:5000/desc/root.xml"),
            ("/a/../../b", "http://192.168.1.1:5000/b"),
        ] {
            assert_eq!(
                resolve(base, reference).as_deref(),
                Some(want),
                "{reference}"
            );
        }
        // A base with no path at all.
        assert_eq!(
            resolve("http://10.0.0.1", "ctl").as_deref(),
            Some("http://10.0.0.1/ctl")
        );
        assert_eq!(resolve("not an address", "/ctl"), None);
    }

    /// A description as a common home router gives it, cut down: the device
    /// lists a service that is not a WAN connection first, and the WAN
    /// connection two devices deep.
    const DESCRIPTION: &str = r#"<?xml version="1.0"?>
<root xmlns="urn:schemas-upnp-org:device-1-0">
 <specVersion><major>1</major><minor>0</minor></specVersion>
 <device>
  <deviceType>urn:schemas-upnp-org:device:InternetGatewayDevice:1</deviceType>
  <serviceList>
   <service>
    <serviceType>urn:schemas-upnp-org:service:Layer3Forwarding:1</serviceType>
    <controlURL>/ctl/L3F</controlURL>
   </service>
  </serviceList>
  <deviceList><device><deviceList><device>
   <serviceList>
    <service>
     <serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType>
     <serviceId>urn:upnp-org:serviceId:WANIPConn1</serviceId>
     <controlURL>/ctl/IPConn?a=1&amp;b=2</controlURL>
     <eventSubURL>/evt/IPConn</eventSubURL>
    </service>
    <service>
     <serviceType>urn:schemas-upnp-org:service:WANPPPConnection:1</serviceType>
     <controlURL>/ctl/PPPConn</controlURL>
    </service>
   </serviceList>
  </device></deviceList></device></deviceList>
 </device>
</root>"#;

    #[test]
    fn the_first_wan_connection_service_of_a_description_is_the_one_asked() {
        let found = control_url_from_description(
            "http://192.168.1.1:5000/rootDesc.xml",
            DESCRIPTION.as_bytes(),
        );
        assert_eq!(
            found,
            Ok((
                "http://192.168.1.1:5000/ctl/IPConn?a=1&b=2".to_string(),
                "urn:schemas-upnp-org:service:WANIPConnection:1".to_string()
            ))
        );
    }

    #[test]
    fn a_base_named_in_the_description_is_used_only_on_the_same_host() {
        let with_base = |base: &str| {
            DESCRIPTION.replace(
                "<specVersion>",
                &format!("<URLBase>{base}</URLBase><specVersion>"),
            )
        };
        let same_host = with_base("http://192.168.1.1:49152/");
        assert_eq!(
            control_url_from_description(
                "http://192.168.1.1:5000/rootDesc.xml",
                same_host.as_bytes()
            )
            .map(|(url, _)| url)
            .as_deref(),
            Ok("http://192.168.1.1:49152/ctl/IPConn?a=1&b=2")
        );
        // A base on another host would send the requests somewhere else.
        let other_host = with_base("http://203.0.113.9:49152/");
        assert_eq!(
            control_url_from_description(
                "http://192.168.1.1:5000/rootDesc.xml",
                other_host.as_bytes()
            )
            .map(|(url, _)| url)
            .as_deref(),
            Ok("http://192.168.1.1:5000/ctl/IPConn?a=1&b=2")
        );
    }

    // Number 42 in `PARITY.md`. The Go program follows each of these.
    #[test]
    fn a_description_that_points_requests_at_another_machine_is_not_followed() {
        let location = "http://192.168.1.1:5000/rootDesc.xml";
        let naming = |control: &str| {
            let description = DESCRIPTION.replace("/ctl/IPConn?a=1&amp;b=2", control);
            control_url_from_description(location, description.as_bytes()).map(|(url, _)| url)
        };
        assert_eq!(
            naming("http://192.168.1.50:5000/ctl/IPConn"),
            Err(
                "the description at http://192.168.1.1:5000/rootDesc.xml points requests at another machine (http://192.168.1.50:5000/ctl/IPConn)"
                    .to_string()
            )
        );
        for elsewhere in [
            "http://203.0.113.9/ctl/IPConn",
            "//192.168.1.50:5000/ctl/IPConn",
            // The router's address before an `@` is a name to log in with,
            // not the machine asked.
            "http://192.168.1.1@192.168.1.50/ctl/IPConn",
            "http://192.168.1.10:5000/ctl/IPConn",
            "http://192.168.1.1.example/ctl/IPConn",
        ] {
            assert!(naming(elsewhere).is_err(), "{elsewhere} was followed");
        }
        // A place written in full on the router itself is followed, on
        // whatever port.
        assert_eq!(
            naming("http://192.168.1.1:49152/ctl/IPConn").as_deref(),
            Ok("http://192.168.1.1:49152/ctl/IPConn")
        );
        assert_eq!(
            naming("//192.168.1.1/ctl/IPConn").as_deref(),
            Ok("http://192.168.1.1/ctl/IPConn")
        );
    }

    // Number 42 in `PARITY.md`. The Go program believes the second and the
    // third of these, which come from a device that is not the router.
    #[test]
    fn where_the_router_is_known_only_an_answer_from_its_address_is_believed() {
        // The rule of a node: only a home address is a router's.
        let settings = Settings::default();
        let router = Ipv4Addr::new(192, 168, 1, 1);
        let from = |address: &str| address.parse::<IpAddr>().expect("an address");
        let at_the_router = "http://192.168.1.1:5000/rootDesc.xml";
        let at_another = "http://192.168.1.50:5000/rootDesc.xml";
        assert!(is_believed(
            &settings,
            Some(router),
            from("192.168.1.1"),
            at_the_router
        ));
        // Another device of the home network that serves its own
        // description, and one that names the router's.
        assert!(!is_believed(
            &settings,
            Some(router),
            from("192.168.1.50"),
            at_another
        ));
        assert!(!is_believed(
            &settings,
            Some(router),
            from("192.168.1.50"),
            at_the_router
        ));
        // The router itself, naming a description on another machine.
        assert!(!is_believed(
            &settings,
            Some(router),
            from("192.168.1.1"),
            at_another
        ));
        // A router that is known and has no home address is still not
        // believed.
        assert!(!is_believed(
            &settings,
            Some(Ipv4Addr::new(203, 0, 113, 1)),
            from("203.0.113.1"),
            "http://203.0.113.1/rootDesc.xml"
        ));
    }

    // Where the system does not say which machine the router is, there is
    // only the Go program's rule to go by: a device with a home address that
    // serves its own description.
    #[test]
    fn where_the_router_is_not_known_a_device_of_the_home_network_is_believed_as_in_go() {
        let settings = Settings::default();
        let from = |address: &str| address.parse::<IpAddr>().expect("an address");
        assert!(is_believed(
            &settings,
            None,
            from("192.168.1.50"),
            "http://192.168.1.50:5000/rootDesc.xml"
        ));
        assert!(!is_believed(
            &settings,
            None,
            from("192.168.1.50"),
            "http://192.168.1.1:5000/rootDesc.xml"
        ));
        assert!(!is_believed(
            &settings,
            None,
            from("203.0.113.9"),
            "http://203.0.113.9/rootDesc.xml"
        ));
    }

    #[test]
    fn a_description_with_no_wan_connection_service_gives_nothing() {
        let none = DESCRIPTION
            .replace("WANIPConnection", "SomethingElse")
            .replace("WANPPPConnection", "SomethingElse");
        assert_eq!(
            control_url_from_description("http://192.168.1.1:5000/rootDesc.xml", none.as_bytes()),
            Err("router description lists no WAN connection service".to_string())
        );
        // A WAN connection service with no control URL is passed over.
        let no_url = DESCRIPTION.replace("<controlURL>/ctl/IPConn?a=1&amp;b=2</controlURL>", "");
        assert_eq!(
            control_url_from_description("http://192.168.1.1:5000/rootDesc.xml", no_url.as_bytes())
                .map(|(url, kind)| (url, kind.contains("WANPPPConnection"))),
            Ok(("http://192.168.1.1:5000/ctl/PPPConn".to_string(), true))
        );
        assert!(
            control_url_from_description("http://192.168.1.1/x", b"not a description").is_err()
        );
    }
}
