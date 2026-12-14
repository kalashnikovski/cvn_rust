//! Asking the router, tried against pretend routers on this machine.
//!
//! Nothing here touches a real router. A pretend router is a few sockets on
//! the loopback address that answer as a real one would in one particular
//! way: it grants the ports, refuses them, offers another port, speaks only
//! the older protocol, or says nothing. Each test says what it expects the
//! node to send, to conclude and to tell its owner.
//!
//! What the node must send by UPnP is taken from the Go program
//! (`nat_traversal.go`), character for character. What it must send by PCP
//! and NAT-PMP is taken from RFC 6887 and RFC 6886.
//!
//! The loopback address is not an address of a home network, and a node
//! believes only a device on its home network to be its router. So these
//! tests tell the node that the loopback address counts as one, except the
//! tests of that very rule.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cvn_net::router::upnp::UpnpError;
use cvn_net::router::{
    FallbackError, RENEW_INTERVAL, RETRY_INTERVAL, Said, Settings, Setup, Way,
    is_behind_nat_address, keep_ports_mapped, keep_ports_mapped_and_give_them_back, map_ports,
};

const LOCAL: Ipv4Addr = Ipv4Addr::LOCALHOST;
const PORTS: [u16; 2] = [18080, 18081];
/// The outside address the pretend routers say they have.
const OUTSIDE: Ipv4Addr = Ipv4Addr::new(203, 0, 113, 7);

// ---------------------------------------------------------------------------
// A pretend UPnP router
// ---------------------------------------------------------------------------

/// How a pretend UPnP router takes a request to forward a port.
#[derive(Clone, Copy, PartialEq)]
enum Mood {
    Grants,
    /// Refuses a mapping that expires (error 725) and grants one that does
    /// not.
    OnlyWithoutExpiry,
    /// Refuses with "ConflictInMappingEntry" (error 718).
    Refuses,
    /// Refuses with error 718 and no words at all.
    RefusesWithoutWords,
    /// Grants, and will not say its outside address.
    GrantsWithoutSayingItsAddress,
    /// Grants, and says its outside address is one of an internet provider's
    /// own translation.
    BehindCarrierGradeNat,
    /// Grants, and puts this between the tags its outside address is read
    /// from.
    SaysItsAddressIs(&'static str),
    /// Grants the first of the two ports, and refuses the second with
    /// "ConflictInMappingEntry" (error 718).
    RefusesTheSecondPort,
    /// Grants, and when it is asked to forward a port no longer keeps the
    /// connection open and never answers.
    SilentWhenAskedToGiveBack,
    /// Grants the two ports once, and when it is asked for them again keeps
    /// the connection open and never answers.
    SilentWhenAskedAgain,
}

/// One request the pretend router was sent over HTTP.
#[derive(Debug, Clone, PartialEq)]
struct Asked {
    first_line: String,
    soap_action: String,
    content_type: String,
    body: String,
}

struct UpnpRouter {
    /// Where the search is to be sent.
    search_address: SocketAddr,
    /// The port its description is read from and its requests are sent to.
    http_port: u16,
    /// Every search it heard.
    searches: Arc<Mutex<Vec<String>>>,
    /// Every request it was sent over HTTP.
    asked: Arc<Mutex<Vec<Asked>>>,
    /// Where it sends on whoever asks it over HTTP, if anywhere.
    sends_on: Arc<Mutex<SendsOn>>,
}

/// Where a pretend router redirects what it is asked over HTTP. A real
/// router redirects nothing.
#[derive(Default)]
struct SendsOn {
    /// Whoever reads its description, with a status of 302.
    description: Option<String>,
    /// Whoever sends it a request, with a status of 307, which has the
    /// same request sent again to the place named.
    requests: Option<String>,
}

/// Answers with a redirect to `to`.
fn redirect(stream: &mut std::net::TcpStream, status: &str, to: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
}

const DESCRIPTION: &str = r#"<?xml version="1.0"?>
<root xmlns="urn:schemas-upnp-org:device-1-0"><device>
<deviceType>urn:schemas-upnp-org:device:InternetGatewayDevice:1</deviceType>
<deviceList><device><deviceList><device><serviceList><service>
<serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType>
<controlURL>/ctl/IPConn</controlURL>
</service></serviceList></device></deviceList></device></deviceList>
</device></root>"#;

/// One HTTP request: its first line, its headers and its body.
type Request = (String, Vec<(String, String)>, String);

/// Reads one HTTP request.
fn read_request(stream: &mut std::net::TcpStream) -> Option<Request> {
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut raw = Vec::new();
    let mut byte = [0u8; 1];
    while !raw.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte).ok()? == 0 {
            return None;
        }
        raw.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&raw).into_owned();
    let mut lines = head.split("\r\n");
    let first_line = lines.next()?.to_string();
    let headers: Vec<(String, String)> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_string()))
        .collect();
    let length: usize = headers
        .iter()
        .find(|(name, _)| name == "content-length")
        .and_then(|(_, value)| value.parse().ok())
        .unwrap_or(0);
    let mut body = vec![0u8; length];
    stream.read_exact(&mut body).ok()?;
    Some((
        first_line,
        headers,
        String::from_utf8_lossy(&body).into_owned(),
    ))
}

fn answer(stream: &mut std::net::TcpStream, status: &str, body: &str) {
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}

impl UpnpRouter {
    /// Starts a pretend router. `located_at` is the host it names in its
    /// answer to the search as the place its description is read from;
    /// a real router names itself.
    fn start_located_at(mood: Mood, located_at: &str) -> UpnpRouter {
        UpnpRouter::start_as(mood, LOCAL, located_at, "/ctl/IPConn")
    }

    /// Starts a pretend router that answers the search from `answers_from`,
    /// names `located_at` as the host its description is read from, and
    /// names `control` in that description as the place its requests are
    /// sent to. A real router answers from its own address, names itself,
    /// and names a place on itself.
    fn start_as(mood: Mood, answers_from: Ipv4Addr, located_at: &str, control: &str) -> UpnpRouter {
        let search = UdpSocket::bind((answers_from, 0)).expect("a socket for the search");
        // The description is served at the address the answer names, so
        // that a node which went there would find it.
        let host: Ipv4Addr = located_at.parse().expect("an address");
        let http = TcpListener::bind((host, 0)).expect("a socket for HTTP");
        let http_port = http.local_addr().expect("an address").port();
        let location = format!("http://{located_at}:{http_port}/rootDesc.xml");
        let description = DESCRIPTION.replace("/ctl/IPConn", control);
        let router = UpnpRouter {
            search_address: search.local_addr().expect("an address"),
            http_port,
            searches: Arc::default(),
            asked: Arc::default(),
            sends_on: Arc::default(),
        };

        let searches = router.searches.clone();
        std::thread::spawn(move || {
            let mut buffer = [0u8; 2048];
            while let Ok((length, sender)) = search.recv_from(&mut buffer) {
                let heard = String::from_utf8_lossy(&buffer[..length]).into_owned();
                let target = heard
                    .split("\r\n")
                    .find_map(|line| line.strip_prefix("ST: "))
                    .unwrap_or_default()
                    .to_string();
                searches.lock().expect("the list").push(heard);
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=120\r\nST: {target}\r\nLOCATION: {location}\r\nSERVER: pretend\r\n\r\n"
                );
                let _ = search.send_to(answer.as_bytes(), sender);
            }
        });

        let asked = router.asked.clone();
        let sends_on = router.sends_on.clone();
        std::thread::spawn(move || {
            let mut asked_to_forward = 0;
            for stream in http.incoming() {
                let Ok(mut stream) = stream else { continue };
                let Some((first_line, headers, body)) = read_request(&mut stream) else {
                    continue;
                };
                let header = |name: &str| {
                    headers
                        .iter()
                        .find(|(header, _)| header == name)
                        .map(|(_, value)| value.clone())
                        .unwrap_or_default()
                };
                let soap_action = header("soapaction");
                asked.lock().expect("the list").push(Asked {
                    first_line: first_line.clone(),
                    soap_action: soap_action.clone(),
                    content_type: header("content-type"),
                    body: body.clone(),
                });
                let (description_elsewhere, requests_elsewhere) = {
                    let sends_on = sends_on.lock().expect("where it sends on");
                    (sends_on.description.clone(), sends_on.requests.clone())
                };
                if soap_action.ends_with("#AddPortMapping\"") {
                    asked_to_forward += 1;
                }
                if first_line.starts_with("GET /rootDesc.xml ") {
                    match description_elsewhere {
                        Some(to) => redirect(&mut stream, "302 Found", &to),
                        None => answer(&mut stream, "200 OK", &description),
                    }
                } else if let Some(to) = requests_elsewhere {
                    redirect(&mut stream, "307 Temporary Redirect", &to);
                } else if soap_action.ends_with("#AddPortMapping\"")
                    && mood == Mood::SilentWhenAskedAgain
                    && asked_to_forward > PORTS.len()
                {
                    // Held open, unanswered, while it goes on hearing.
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_secs(20));
                        drop(stream);
                    });
                } else if soap_action.ends_with("#AddPortMapping\"") {
                    let expires = !body.contains("<NewLeaseDuration>0</NewLeaseDuration>");
                    let error = |code: u16, description: &str| {
                        format!(
                            "<s:Envelope><s:Body><s:Fault><detail><UPnPError><errorCode>{code}</errorCode><errorDescription>{description}</errorDescription></UPnPError></detail></s:Fault></s:Body></s:Envelope>"
                        )
                    };
                    let second_port =
                        body.contains(&format!("<NewExternalPort>{}</NewExternalPort>", PORTS[1]));
                    match mood {
                        Mood::RefusesTheSecondPort if second_port => answer(
                            &mut stream,
                            "500 Internal Server Error",
                            &error(718, "ConflictInMappingEntry"),
                        ),
                        Mood::Refuses => answer(
                            &mut stream,
                            "500 Internal Server Error",
                            &error(718, "ConflictInMappingEntry"),
                        ),
                        Mood::RefusesWithoutWords => {
                            answer(&mut stream, "500 Internal Server Error", &error(718, ""))
                        }
                        Mood::OnlyWithoutExpiry if expires => answer(
                            &mut stream,
                            "500 Internal Server Error",
                            &error(725, "OnlyPermanentLeasesSupported"),
                        ),
                        _ => answer(
                            &mut stream,
                            "200 OK",
                            "<s:Envelope><s:Body><u:AddPortMappingResponse/></s:Body></s:Envelope>",
                        ),
                    }
                } else if soap_action.ends_with("#DeletePortMapping\"")
                    && mood == Mood::SilentWhenAskedToGiveBack
                {
                    // Held open, unanswered, while it goes on hearing.
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_secs(20));
                        drop(stream);
                    });
                } else if soap_action.ends_with("#DeletePortMapping\"") {
                    answer(
                        &mut stream,
                        "200 OK",
                        "<s:Envelope><s:Body><u:DeletePortMappingResponse/></s:Body></s:Envelope>",
                    );
                } else if soap_action.ends_with("#GetExternalIPAddress\"") {
                    match mood {
                        Mood::GrantsWithoutSayingItsAddress => answer(
                            &mut stream,
                            "500 Internal Server Error",
                            "<s:Envelope><s:Body><s:Fault/></s:Body></s:Envelope>",
                        ),
                        Mood::BehindCarrierGradeNat => answer(
                            &mut stream,
                            "200 OK",
                            "<s:Envelope><s:Body><u:GetExternalIPAddressResponse><NewExternalIPAddress>100.72.3.4</NewExternalIPAddress></u:GetExternalIPAddressResponse></s:Body></s:Envelope>",
                        ),
                        Mood::SaysItsAddressIs(said) => answer(
                            &mut stream,
                            "200 OK",
                            &format!(
                                "<s:Envelope><s:Body><u:GetExternalIPAddressResponse><NewExternalIPAddress>{said}</NewExternalIPAddress></u:GetExternalIPAddressResponse></s:Body></s:Envelope>"
                            ),
                        ),
                        _ => answer(
                            &mut stream,
                            "200 OK",
                            &format!(
                                "<s:Envelope><s:Body><u:GetExternalIPAddressResponse><NewExternalIPAddress> {OUTSIDE} </NewExternalIPAddress></u:GetExternalIPAddressResponse></s:Body></s:Envelope>"
                            ),
                        ),
                    }
                } else {
                    answer(&mut stream, "404 Not Found", "");
                }
            }
        });
        router
    }

    fn start(mood: Mood) -> UpnpRouter {
        UpnpRouter::start_located_at(mood, "127.0.0.1")
    }

    fn asked(&self) -> Vec<Asked> {
        self.asked.lock().expect("the list").clone()
    }
}

// ---------------------------------------------------------------------------
// A pretend router that speaks PCP, NAT-PMP, both or neither
// ---------------------------------------------------------------------------

/// A router listening where PCP and NAT-PMP are spoken. `answer` is given
/// each datagram and returns what is sent back, if anything.
struct MappingRouter {
    address: SocketAddr,
    /// Every datagram it was sent.
    heard: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl MappingRouter {
    fn start(answer: impl Fn(&[u8]) -> Option<Vec<u8>> + Send + 'static) -> MappingRouter {
        MappingRouter::start_answering_from(answer, None)
    }

    /// The same, with its answers sent from another address when one is
    /// given: a stranger answering in the router's place.
    fn start_answering_from(
        answer: impl Fn(&[u8]) -> Option<Vec<u8>> + Send + 'static,
        stranger: Option<Ipv4Addr>,
    ) -> MappingRouter {
        let socket = UdpSocket::bind((LOCAL, 0)).expect("a socket for the router");
        let stranger =
            stranger.map(|ip| UdpSocket::bind((ip, 0)).expect("a socket for the stranger"));
        let router = MappingRouter {
            address: socket.local_addr().expect("an address"),
            heard: Arc::default(),
        };
        let heard = router.heard.clone();
        std::thread::spawn(move || {
            let mut buffer = [0u8; 2048];
            while let Ok((length, sender)) = socket.recv_from(&mut buffer) {
                let datagram = buffer[..length].to_vec();
                let reply = answer(&datagram);
                heard.lock().expect("the list").push(datagram);
                if let Some(reply) = reply {
                    let _ = stranger.as_ref().unwrap_or(&socket).send_to(&reply, sender);
                }
            }
        });
        router
    }

    fn silent() -> MappingRouter {
        MappingRouter::start(|_| None)
    }

    fn heard(&self) -> Vec<Vec<u8>> {
        self.heard.lock().expect("the list").clone()
    }
}

/// A PCP answer to a request to make a mapping: the request's own nonce,
/// protocol and inside port, with the outside port, address, result and
/// lifetime given here (RFC 6887, sections 7.2 and 11.1).
fn pcp_answer(
    request: &[u8],
    result: u8,
    outside_port: u16,
    outside: Ipv4Addr,
    lifetime: u32,
) -> Vec<u8> {
    let mut answer = vec![0u8; 60];
    answer[0] = 2;
    answer[1] = 0x81;
    answer[3] = result;
    answer[4..8].copy_from_slice(&lifetime.to_be_bytes());
    answer[8..12].copy_from_slice(&77u32.to_be_bytes()); // the router's clock
    answer[24..42].copy_from_slice(&request[24..42]);
    answer[42..44].copy_from_slice(&outside_port.to_be_bytes());
    answer[44..60].copy_from_slice(&outside.to_ipv6_mapped().octets());
    answer
}

fn inside_port_of_pcp(request: &[u8]) -> u16 {
    u16::from_be_bytes([request[40], request[41]])
}

/// What a router that speaks PCP and grants what it is asked sends back.
fn pcp_grants(request: &[u8]) -> Option<Vec<u8>> {
    (request[0] == 2).then(|| pcp_answer(request, 0, inside_port_of_pcp(request), OUTSIDE, 3600))
}

/// What a router that speaks only NAT-PMP sends back (RFC 6886, sections
/// 3.2, 3.3 and 3.5). `outside_port` says which outside port it gives for an
/// inside port.
fn natpmp_answer(
    request: &[u8],
    outside_port: impl Fn(u16) -> u16,
    lifetime: u32,
) -> Option<Vec<u8>> {
    let clock = 77u32.to_be_bytes();
    if request[0] != 0 {
        // Another version: "unsupported version", in the short form.
        return Some([&[0, 0, 0, 1][..], &clock].concat());
    }
    match request[1] {
        0 => Some([&[0, 128, 0, 0][..], &clock, &OUTSIDE.octets()].concat()),
        2 => {
            let inside = u16::from_be_bytes([request[4], request[5]]);
            let asked_lifetime =
                u32::from_be_bytes([request[8], request[9], request[10], request[11]]);
            // A request with a lifetime of nought gives a mapping back.
            let (outside, granted) = if asked_lifetime == 0 {
                (0, 0)
            } else {
                (outside_port(inside), lifetime)
            };
            Some(
                [
                    &[0, 130, 0, 0][..],
                    &clock,
                    &inside.to_be_bytes(),
                    &outside.to_be_bytes(),
                    &granted.to_be_bytes(),
                ]
                .concat(),
            )
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Settings for the tests
// ---------------------------------------------------------------------------

/// The rule as a node has it, but for the loopback address, which the
/// pretend routers answer from.
fn the_loopback_address_counts_as_home(ip: IpAddr) -> bool {
    ip.is_loopback() || is_behind_nat_address(ip)
}

/// Settings that send the UPnP search and the PCP and NAT-PMP requests to
/// the given pretend routers, and do not wait long for silence. The node's
/// router is said to be at 127.0.0.1, so the system is never asked which
/// machine its router is, and only a pretend router there is believed.
fn settings(search_address: SocketAddr, mapping_router: SocketAddr) -> Settings {
    Settings {
        ssdp_address: search_address,
        ssdp_wait: Duration::from_millis(300),
        http_timeout: Duration::from_secs(5),
        gateway: Some(LOCAL),
        port_mapping_port: mapping_router.port(),
        first_wait: Duration::from_millis(40),
        tries: 3,
        behind_nat: the_loopback_address_counts_as_home,
    }
}

/// A place a search can be sent where something listens and never answers.
fn nobody_answers_the_search() -> (UdpSocket, SocketAddr) {
    let socket = UdpSocket::bind((LOCAL, 0)).expect("a socket");
    let address = socket.local_addr().expect("an address");
    (socket, address)
}

// ---------------------------------------------------------------------------
// UPnP, as the Go program asks
// ---------------------------------------------------------------------------

#[test]
fn a_router_with_upnp_is_asked_exactly_as_the_go_program_asks_it() {
    let router = UpnpRouter::start(Mood::Grants);
    let fallback = MappingRouter::silent();
    let mapped = map_ports(
        &settings(router.search_address, fallback.address),
        LOCAL,
        &PORTS,
    )
    .expect("the router grants the ports");
    assert_eq!(mapped.way, Way::Upnp);
    assert_eq!(mapped.external_ip, OUTSIDE.to_string());
    assert_eq!(mapped.renew_after, RENEW_INTERVAL);

    // The four searches, as nat_traversal.go writes them.
    let searches = router.searches.lock().expect("the list").clone();
    let wanted: Vec<String> = [
        "urn:schemas-upnp-org:device:InternetGatewayDevice:1",
        "urn:schemas-upnp-org:service:WANIPConnection:1",
        "urn:schemas-upnp-org:service:WANIPConnection:2",
        "urn:schemas-upnp-org:service:WANPPPConnection:1",
    ]
    .iter()
    .map(|target| {
        format!(
            "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {target}\r\n\r\n"
        )
    })
    .collect();
    assert_eq!(searches, wanted);

    // The description is read once, then each port is asked for, then the
    // outside address.
    let asked = router.asked();
    assert_eq!(asked.len(), 4, "{asked:#?}");
    assert!(asked[0].first_line.starts_with("GET /rootDesc.xml "));
    let service = "urn:schemas-upnp-org:service:WANIPConnection:1";
    for (request, port) in asked[1..3].iter().zip(PORTS) {
        assert!(
            request.first_line.starts_with("POST /ctl/IPConn "),
            "{}",
            request.first_line
        );
        assert_eq!(request.soap_action, format!("\"{service}#AddPortMapping\""));
        assert_eq!(request.content_type, "text/xml; charset=\"utf-8\"");
        // The envelope, as nat_traversal.go writes it.
        let wanted = format!(
            "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:AddPortMapping xmlns:u=\"{service}\"><NewRemoteHost></NewRemoteHost><NewExternalPort>{port}</NewExternalPort><NewProtocol>TCP</NewProtocol><NewInternalPort>{port}</NewInternalPort><NewInternalClient>127.0.0.1</NewInternalClient><NewEnabled>1</NewEnabled><NewPortMappingDescription>Covenant Standard node</NewPortMappingDescription><NewLeaseDuration>3600</NewLeaseDuration></u:AddPortMapping></s:Body></s:Envelope>"
        );
        assert_eq!(request.body, wanted);
    }
    assert_eq!(
        asked[3].soap_action,
        format!("\"{service}#GetExternalIPAddress\"")
    );
    assert_eq!(
        asked[3].body,
        format!(
            "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:GetExternalIPAddress xmlns:u=\"{service}\"></u:GetExternalIPAddress></s:Body></s:Envelope>"
        )
    );
    // Where UPnP works, the other two ways are not tried at all.
    assert!(
        fallback.heard().is_empty(),
        "the router was also asked another way"
    );
}

#[test]
fn a_router_that_takes_only_mappings_without_an_expiry_is_asked_again_for_one() {
    let router = UpnpRouter::start(Mood::OnlyWithoutExpiry);
    let fallback = MappingRouter::silent();
    let mapped = map_ports(
        &settings(router.search_address, fallback.address),
        LOCAL,
        &PORTS,
    )
    .expect("the router grants the ports the second time");
    assert_eq!(mapped.way, Way::Upnp);
    let leases: Vec<bool> = router
        .asked()
        .iter()
        .filter(|request| request.soap_action.ends_with("#AddPortMapping\""))
        .map(|request| {
            request
                .body
                .contains("<NewLeaseDuration>0</NewLeaseDuration>")
        })
        .collect();
    // For each port: once for an hour, then once without an expiry.
    assert_eq!(leases, [false, true, false, true]);
}

#[test]
fn a_router_that_will_not_say_its_address_still_forwards_the_ports() {
    let router = UpnpRouter::start(Mood::GrantsWithoutSayingItsAddress);
    let fallback = MappingRouter::silent();
    let mapped = map_ports(
        &settings(router.search_address, fallback.address),
        LOCAL,
        &PORTS,
    )
    .expect("the router grants the ports");
    assert_eq!((mapped.way, mapped.external_ip.as_str()), (Way::Upnp, ""));
}

#[test]
fn a_refusal_by_upnp_is_told_in_the_routers_own_words_and_the_other_ways_are_tried() {
    let router = UpnpRouter::start(Mood::Refuses);
    let fallback = MappingRouter::silent();
    let refused = map_ports(
        &settings(router.search_address, fallback.address),
        LOCAL,
        &PORTS,
    )
    .expect_err("the router refuses");
    assert_eq!(
        refused.upnp,
        UpnpError::Refused {
            port: 18080,
            reason: "ConflictInMappingEntry".to_string()
        }
    );
    assert_eq!(refused.fallback, FallbackError::NotSpoken);
    assert_eq!(
        refused.to_string(),
        "router refused port 18080: ConflictInMappingEntry; the router answers neither PCP nor NAT-PMP"
    );
    // The second port was not asked for after the first was refused.
    let asked_for: usize = router
        .asked()
        .iter()
        .filter(|request| request.soap_action.ends_with("#AddPortMapping\""))
        .count();
    assert_eq!(asked_for, 1);
    assert!(
        !fallback.heard().is_empty(),
        "PCP was not tried after UPnP refused"
    );
}

// Found by a reviewer (review R3, finding 5). A router may refuse with a
// code and no words. The Go program then tells the owner the refusal with
// nothing after the colon, and so must this one: the sentence is the Go
// program's to the character. It used to say "HTTP 500" there.
// Go: `upnpAddPortMapping`, which returns whatever stands between the tags.
#[test]
fn a_refusal_by_upnp_with_no_words_is_told_with_none() {
    let router = UpnpRouter::start(Mood::RefusesWithoutWords);
    let fallback = MappingRouter::silent();
    let refused = map_ports(
        &settings(router.search_address, fallback.address),
        LOCAL,
        &PORTS,
    )
    .expect_err("the router refuses");
    assert_eq!(
        refused.upnp,
        UpnpError::Refused {
            port: 18080,
            reason: String::new()
        }
    );
    assert_eq!(
        refused.to_string(),
        "router refused port 18080: ; the router answers neither PCP nor NAT-PMP"
    );
}

#[test]
fn only_a_device_on_the_home_network_is_believed_to_be_the_router() {
    // The pretend router answers from the loopback address, which is not an
    // address of a home network. With the rule as a node has it, its answer
    // is not believed, and its description is never read.
    let router = UpnpRouter::start(Mood::Grants);
    let fallback = MappingRouter::silent();
    let mut as_a_node_has_it = settings(router.search_address, fallback.address);
    as_a_node_has_it.behind_nat = is_behind_nat_address;
    let refused = map_ports(&as_a_node_has_it, LOCAL, &PORTS).expect_err("nothing is believed");
    assert_eq!(refused.upnp, UpnpError::NoRouterAnswered);
    assert!(
        !router.searches.lock().expect("the list").is_empty(),
        "set-up: the search arrived"
    );
    assert!(
        router.asked().is_empty(),
        "a device that is not on the home network was asked"
    );
}

#[test]
fn a_description_that_lives_on_another_machine_than_the_one_that_answered_is_not_read() {
    // The answer to the search comes from 127.0.0.1 and names 127.0.0.2.
    let router = UpnpRouter::start_located_at(Mood::Grants, "127.0.0.2");
    let fallback = MappingRouter::silent();
    let refused = map_ports(
        &settings(router.search_address, fallback.address),
        LOCAL,
        &PORTS,
    )
    .expect_err("nothing is believed");
    assert_eq!(refused.upnp, UpnpError::NoRouterAnswered);
    assert!(
        router.asked().is_empty(),
        "a description on another machine was read"
    );
}

// Number 42 in `PARITY.md`. The Go program believes any device with a home
// address that answers the search and serves its own description, so
// anybody on the home network can pass for the router. Here the node's
// router is 127.0.0.1, and a device at 127.77.42.1 answers the search,
// serves a description and would grant the ports.
#[test]
fn a_device_of_the_home_network_that_is_not_this_machines_router_is_not_believed() {
    let device = Ipv4Addr::new(127, 77, 42, 1);
    let pretender = UpnpRouter::start_as(Mood::Grants, device, "127.77.42.1", "/ctl/IPConn");
    let fallback = MappingRouter::silent();
    let settings = settings(pretender.search_address, fallback.address);
    assert_eq!(settings.gateway, Some(LOCAL), "set-up: the node's router");
    let refused = map_ports(&settings, LOCAL, &PORTS).expect_err("nothing is believed");
    assert_eq!(refused.upnp, UpnpError::NoRouterAnswered);
    assert_eq!(
        pretender.searches.lock().expect("the list").len(),
        4,
        "set-up: the searches arrived"
    );
    assert!(
        pretender.asked().is_empty(),
        "a device that is not the router was asked: {:#?}",
        pretender.asked()
    );

    // The same device is believed by a node whose router it is: the rule is
    // about which machine the router is, and nothing else here differs.
    let mut its_own_node = settings.clone();
    its_own_node.gateway = Some(device);
    let mapped = map_ports(&its_own_node, LOCAL, &PORTS).expect("the router grants the ports");
    assert_eq!(mapped.way, Way::Upnp);
    assert_eq!(pretender.asked().len(), 4, "{:#?}", pretender.asked());
}

// Number 42 in `PARITY.md`. The Go program sends its requests wherever the
// router's description says, on any machine. Here the router at 127.0.0.1
// names a place on 127.77.42.2, where a machine listens that would grant
// the ports.
#[test]
fn a_description_that_points_requests_at_another_machine_is_not_followed() {
    let elsewhere = UpnpRouter::start_as(
        Mood::Grants,
        Ipv4Addr::new(127, 77, 42, 2),
        "127.77.42.2",
        "/ctl/IPConn",
    );
    let control = format!("http://127.77.42.2:{}/ctl/IPConn", elsewhere.http_port);
    let router = UpnpRouter::start_as(Mood::Grants, LOCAL, "127.0.0.1", &control);
    let fallback = MappingRouter::silent();
    let refused = map_ports(
        &settings(router.search_address, fallback.address),
        LOCAL,
        &PORTS,
    )
    .expect_err("the description is not followed");
    assert_eq!(refused.upnp, UpnpError::NoRouterAnswered);
    // The router's description was read, and that is all that was asked of
    // anybody.
    let asked = router.asked();
    assert_eq!(asked.len(), 1, "{asked:#?}");
    assert!(asked[0].first_line.starts_with("GET /rootDesc.xml "));
    assert!(
        elsewhere.asked().is_empty(),
        "requests were sent to another machine: {:#?}",
        elsewhere.asked()
    );

    // A place written in full on the router itself is followed.
    let honest = UpnpRouter::start_as(Mood::Grants, LOCAL, "127.0.0.1", "/ctl/IPConn");
    let control = format!("http://127.0.0.1:{}/ctl/IPConn", honest.http_port);
    let router = UpnpRouter::start_as(Mood::Grants, LOCAL, "127.0.0.1", &control);
    let mapped = map_ports(
        &settings(router.search_address, fallback.address),
        LOCAL,
        &PORTS,
    )
    .expect("the router grants the ports");
    assert_eq!(mapped.way, Way::Upnp);
    // Each port, and the outside address: on the port the description named.
    assert_eq!(honest.asked().len(), 3, "{:#?}", honest.asked());
}

// Number 42 in `PARITY.md` again. The Go program's HTTP client follows a
// redirect, so the router can lead it to another machine after the host of
// the description was checked. Here no redirect is followed.
//
// The router at 127.0.0.1 answers the search and names itself, and says of
// its description that it is to be read at 127.77.42.3, where a machine
// listens that serves one and would grant the ports. The answer is not
// taken, nothing is asked of the other machine, and no router is found.
#[test]
fn a_description_the_router_says_is_on_another_machine_is_not_fetched_there() {
    let elsewhere = UpnpRouter::start_as(
        Mood::Grants,
        Ipv4Addr::new(127, 77, 42, 3),
        "127.77.42.3",
        "/ctl/IPConn",
    );
    let router = UpnpRouter::start(Mood::Grants);
    router
        .sends_on
        .lock()
        .expect("where it sends on")
        .description = Some(format!(
        "http://127.77.42.3:{}/rootDesc.xml",
        elsewhere.http_port
    ));
    let fallback = MappingRouter::silent();
    let refused = map_ports(
        &settings(router.search_address, fallback.address),
        LOCAL,
        &PORTS,
    )
    .expect_err("a redirect is not a description");
    assert_eq!(refused.upnp, UpnpError::NoRouterAnswered);
    // The router was asked for its description, and that is all that was
    // asked of anybody.
    let asked = router.asked();
    assert_eq!(asked.len(), 1, "{asked:#?}");
    assert!(asked[0].first_line.starts_with("GET /rootDesc.xml "));
    assert!(
        elsewhere.asked().is_empty(),
        "the description was fetched from another machine: {:#?}",
        elsewhere.asked()
    );

    // Set-up: the same router is believed once it redirects nothing.
    *router.sends_on.lock().expect("where it sends on") = SendsOn::default();
    let mapped = map_ports(
        &settings(router.search_address, fallback.address),
        LOCAL,
        &PORTS,
    )
    .expect("the router grants the ports");
    assert_eq!(mapped.way, Way::Upnp);
}

// The same for a request. The router serves its own description, and then
// answers each request with a redirect that has the request sent again to
// 127.77.42.4, where a machine listens that would grant the ports. The
// request is not sent there: the redirect is the router's answer, and it is
// not a grant.
#[test]
fn a_request_the_router_sends_on_to_another_machine_is_not_sent_there() {
    let elsewhere = UpnpRouter::start_as(
        Mood::Grants,
        Ipv4Addr::new(127, 77, 42, 4),
        "127.77.42.4",
        "/ctl/IPConn",
    );
    let router = UpnpRouter::start(Mood::Grants);
    router.sends_on.lock().expect("where it sends on").requests = Some(format!(
        "http://127.77.42.4:{}/ctl/IPConn",
        elsewhere.http_port
    ));
    let fallback = MappingRouter::silent();
    let refused = map_ports(
        &settings(router.search_address, fallback.address),
        LOCAL,
        &PORTS,
    )
    .expect_err("a redirect is not a grant");
    assert_eq!(
        refused.upnp,
        UpnpError::Refused {
            port: 18080,
            reason: "HTTP 307".to_string()
        }
    );
    // The description, and the first port once: nothing after the refusal.
    let asked = router.asked();
    assert_eq!(asked.len(), 2, "{asked:#?}");
    assert!(asked[1].soap_action.ends_with("#AddPortMapping\""));
    assert!(
        elsewhere.asked().is_empty(),
        "a request was sent to another machine: {:#?}",
        elsewhere.asked()
    );
}

// Number 43 in `PARITY.md`. The Go program takes whatever stands between
// the tags of the router's answer for the node's outside address and shows
// it to the owner. Here it must be an address, and one a router can have, as
// by PCP and NAT-PMP (`an_outside_address_that_is_no_address_is_not_believed`
// below). The ports are forwarded all the same, and the address is taken as
// not said.
#[test]
fn what_a_router_says_by_upnp_is_its_outside_address_only_if_it_can_be_one() {
    let fallback = MappingRouter::silent();
    for said in [
        // The same addresses that are not believed by PCP and NAT-PMP.
        "0.0.0.0",
        "127.0.0.1",
        "255.255.255.255",
        "224.0.0.1",
        "0.1.2.3",
        "240.0.0.1",
        "169.254.7.7",
        // And what is no address at all.
        "",
        "not an address",
        "203.0.113.7 or so",
        "203.0.113.7:80",
        "203.0.113",
        "203.0.113.256",
        "203.0.113.07",
        "example.com",
        "2001:db8::1",
        "</s:Body>",
    ] {
        let router = UpnpRouter::start(Mood::SaysItsAddressIs(said));
        let settings = settings(router.search_address, fallback.address);
        let mapped = map_ports(&settings, LOCAL, &PORTS).expect("the router grants the ports");
        assert_eq!(mapped.way, Way::Upnp, "{said:?}");
        assert_eq!(
            mapped.external_ip, "",
            "{said:?} was taken for the node's address"
        );
        // The owner is told the ports are forwarded, and is not shown what
        // the router said.
        let (told, hosts, _) = keep_for(&settings, &a_public_node(), 1);
        assert_eq!(
            told,
            [Said::Mapped {
                ports: "18080-18081".to_string(),
                external_ip: String::new()
            }],
            "{said:?}"
        );
        assert_eq!(hosts, [""], "{said:?}");
    }
    // An address a router can have is taken as before, with the blank space
    // round it taken off: one of the internet, and one of a home network,
    // which a router behind another router has.
    for (said, taken) in [
        ("198.51.100.20", "198.51.100.20"),
        ("\n 198.51.100.20\t", "198.51.100.20"),
        ("192.168.5.5", "192.168.5.5"),
        ("10.0.0.2", "10.0.0.2"),
    ] {
        let router = UpnpRouter::start(Mood::SaysItsAddressIs(said));
        let mapped = map_ports(
            &settings(router.search_address, fallback.address),
            LOCAL,
            &PORTS,
        )
        .expect("the router grants the ports");
        assert_eq!(
            (mapped.way, mapped.external_ip.as_str()),
            (Way::Upnp, taken)
        );
    }
}

#[test]
fn which_addresses_cannot_be_reached_from_the_internet() {
    for (address, behind) in [
        ("10.1.2.3", true),
        ("172.16.0.1", true),
        ("172.31.255.254", true),
        ("172.32.0.1", false),
        ("192.168.1.1", true),
        ("169.254.10.10", true),
        // What internet providers use for their own translation.
        ("100.64.0.1", true),
        ("100.127.255.254", true),
        ("100.128.0.1", false),
        ("100.63.255.255", false),
        ("127.0.0.1", false),
        ("203.0.113.7", false),
        ("8.8.8.8", false),
        ("fc00::1", true),
        ("fd12:3456::1", true),
        ("fe80::1", true),
        ("2001:db8::1", false),
        ("::ffff:192.168.1.1", true),
        ("::ffff:8.8.8.8", false),
    ] {
        let ip: IpAddr = address.parse().expect("an address");
        assert_eq!(is_behind_nat_address(ip), behind, "{address}");
    }
}

// ---------------------------------------------------------------------------
// The fallback: PCP, then NAT-PMP
// ---------------------------------------------------------------------------

#[test]
fn a_router_without_upnp_that_speaks_pcp_forwards_the_ports() {
    let (_quiet, search_address) = nobody_answers_the_search();
    let router = MappingRouter::start(pcp_grants);
    let mapped = map_ports(&settings(search_address, router.address), LOCAL, &PORTS)
        .expect("the router grants the ports by PCP");
    assert_eq!(mapped.way, Way::Pcp);
    assert_eq!(mapped.external_ip, OUTSIDE.to_string());
    // Granted for an hour: asked again after twenty minutes, as with UPnP.
    assert_eq!(mapped.renew_after, RENEW_INTERVAL);

    // One request for each port, laid out as RFC 6887 draws it.
    let heard = router.heard();
    assert_eq!(heard.len(), 2, "{heard:?}");
    for (request, port) in heard.iter().zip(PORTS) {
        assert_eq!(request.len(), 60);
        assert_eq!(
            request[..8],
            [2, 1, 0, 0, 0, 0, 0x0E, 0x10],
            "version, operation, lifetime"
        );
        assert_eq!(
            request[8..24],
            LOCAL.to_ipv6_mapped().octets(),
            "this machine's address"
        );
        assert_eq!(request[36..40], [6, 0, 0, 0], "TCP");
        assert_eq!(request[40..42], port.to_be_bytes(), "the inside port");
        assert_eq!(
            request[42..44],
            port.to_be_bytes(),
            "the outside port asked for"
        );
        assert_eq!(
            request[44..60],
            Ipv4Addr::UNSPECIFIED.to_ipv6_mapped().octets()
        );
    }
    assert_ne!(
        heard[0][24..36],
        heard[1][24..36],
        "the two requests carry the same nonce"
    );
    assert_ne!(heard[0][24..36], [0u8; 12], "the nonce is nought");
}

#[test]
fn a_router_that_speaks_only_nat_pmp_says_so_and_is_asked_that_way() {
    let (_quiet, search_address) = nobody_answers_the_search();
    let router = MappingRouter::start(|request| natpmp_answer(request, |port| port, 3600));
    let mapped = map_ports(&settings(search_address, router.address), LOCAL, &PORTS)
        .expect("the router grants the ports by NAT-PMP");
    assert_eq!(mapped.way, Way::NatPmp);
    assert_eq!(mapped.external_ip, OUTSIDE.to_string());
    assert_eq!(mapped.renew_after, RENEW_INTERVAL);

    // One PCP request, which the router answers with "unsupported version".
    // Then, in NAT-PMP: each port, and the outside address.
    let heard = router.heard();
    assert_eq!(heard.len(), 4, "{heard:?}");
    assert_eq!((heard[0][0], heard[0].len()), (2, 60));
    assert_eq!(
        heard[1],
        [0, 2, 0, 0, 0x46, 0xA0, 0x46, 0xA0, 0, 0, 0x0E, 0x10]
    );
    assert_eq!(
        heard[2],
        [0, 2, 0, 0, 0x46, 0xA1, 0x46, 0xA1, 0, 0, 0x0E, 0x10]
    );
    assert_eq!(heard[3], [0, 0]);
}

#[test]
fn a_router_that_passes_over_pcp_in_silence_is_still_asked_by_nat_pmp() {
    let (_quiet, search_address) = nobody_answers_the_search();
    let router = MappingRouter::start(|request| {
        (request[0] == 0)
            .then(|| natpmp_answer(request, |port| port, 3600))
            .flatten()
    });
    let settings = settings(search_address, router.address);
    let mapped =
        map_ports(&settings, LOCAL, &PORTS).expect("the router grants the ports by NAT-PMP");
    assert_eq!(mapped.way, Way::NatPmp);
    // The PCP request was sent as many times as the settings say, each time
    // the same, before the node gave PCP up.
    let heard = router.heard();
    let pcp: Vec<&Vec<u8>> = heard.iter().filter(|datagram| datagram[0] == 2).collect();
    assert_eq!(pcp.len(), settings.tries as usize);
    assert!(pcp.iter().all(|datagram| datagram == &pcp[0]));
}

#[test]
fn a_router_that_grants_a_shorter_time_is_asked_again_sooner() {
    let (_quiet, search_address) = nobody_answers_the_search();
    let router = MappingRouter::start(|request| {
        (request[0] == 2).then(|| pcp_answer(request, 0, inside_port_of_pcp(request), OUTSIDE, 120))
    });
    let mapped =
        map_ports(&settings(search_address, router.address), LOCAL, &PORTS).expect("granted");
    // Half of the two minutes it was granted for.
    assert_eq!(mapped.renew_after, Duration::from_secs(60));

    let router = MappingRouter::start(|request| natpmp_answer(request, |port| port, 10));
    let mapped =
        map_ports(&settings(search_address, router.address), LOCAL, &PORTS).expect("granted");
    // Never sooner than half a minute, however little was granted.
    assert_eq!(mapped.renew_after, Duration::from_secs(30));
}

#[test]
fn a_refusal_by_pcp_is_told_and_nat_pmp_is_not_tried() {
    let (_quiet, search_address) = nobody_answers_the_search();
    // Result 2: the owner has switched port mapping off on the router.
    let router = MappingRouter::start(|request| {
        (request[0] == 2).then(|| {
            pcp_answer(
                request,
                2,
                inside_port_of_pcp(request),
                Ipv4Addr::UNSPECIFIED,
                1800,
            )
        })
    });
    let refused = map_ports(&settings(search_address, router.address), LOCAL, &PORTS)
        .expect_err("the router refuses");
    assert_eq!(refused.upnp, UpnpError::NoRouterAnswered);
    assert_eq!(
        refused.fallback,
        FallbackError::Refused {
            way: Way::Pcp,
            reason: "not authorized: the router has port mapping switched off (result 2)"
                .to_string()
        }
    );
    let heard = router.heard();
    assert_eq!(
        heard.len(),
        1,
        "the router was asked again after it refused: {heard:?}"
    );
}

#[test]
fn a_refusal_by_nat_pmp_is_told() {
    let (_quiet, search_address) = nobody_answers_the_search();
    let router = MappingRouter::start(|request| match request[0] {
        // A refusal in full: the inside port repeated, no outside port and
        // no lifetime.
        0 if request[1] == 2 => Some(vec![
            0, 130, 0, 2, 0, 0, 0, 77, request[4], request[5], 0, 0, 0, 0, 0, 0,
        ]),
        _ => natpmp_answer(request, |port| port, 3600),
    });
    let refused = map_ports(&settings(search_address, router.address), LOCAL, &PORTS)
        .expect_err("the router refuses");
    assert_eq!(
        refused.fallback,
        FallbackError::Refused {
            way: Way::NatPmp,
            reason: "not authorized: the router has port mapping switched off (result 2)"
                .to_string()
        }
    );
}

#[test]
fn another_outside_port_than_the_one_asked_for_is_of_no_use_and_is_given_back() {
    let (_quiet, search_address) = nobody_answers_the_search();

    // By PCP: the router gives 40000 where 18080 was asked for.
    let router = MappingRouter::start(|request| {
        let lifetime = u32::from_be_bytes([request[4], request[5], request[6], request[7]]);
        (request[0] == 2).then(|| {
            if lifetime == 0 {
                pcp_answer(request, 0, 0, OUTSIDE, 0)
            } else {
                pcp_answer(request, 0, 40000, OUTSIDE, 3600)
            }
        })
    });
    let refused = map_ports(&settings(search_address, router.address), LOCAL, &PORTS)
        .expect_err("another port is no use");
    assert_eq!(
        refused.fallback,
        FallbackError::PortTaken {
            wanted: 18080,
            given: 40000
        }
    );
    let heard = router.heard();
    assert_eq!(heard.len(), 2, "{heard:?}");
    // The second request gives the mapping back: the same nonce and port,
    // a lifetime of nought and no outside port asked for.
    assert_eq!(heard[1][4..8], [0, 0, 0, 0], "the lifetime");
    assert_eq!(
        heard[1][24..42],
        heard[0][24..42],
        "the nonce, the protocol and the inside port"
    );
    assert_eq!(heard[1][42..44], [0, 0], "the outside port");

    // By NAT-PMP: the same.
    let router = MappingRouter::start(|request| natpmp_answer(request, |_| 40000, 3600));
    let refused = map_ports(&settings(search_address, router.address), LOCAL, &PORTS)
        .expect_err("another port is no use");
    assert_eq!(
        refused.fallback,
        FallbackError::PortTaken {
            wanted: 18080,
            given: 40000
        }
    );
    let heard = router.heard();
    assert_eq!(
        heard.last().expect("a datagram"),
        &[0, 2, 0, 0, 0x46, 0xA0, 0, 0, 0, 0, 0, 0]
    );
    assert_eq!(
        refused.to_string(),
        "no UPnP router answered; UPnP is probably switched off on the router; the router offered outside port 40000 in place of 18080: another machine on this network probably holds it"
    );
}

// The third round of outside review, part R13, N-07 (a). A node is of no use
// to others with one of its two ports passed to it, so a router that grants
// the first and refuses the second is asked to give the first back before
// the refusal is told. Before the mend the first stayed passed to the
// machine: for its hour, or for good where the router grants only mappings
// that never run out. The Go program, which asks by UPnP alone, leaves it so.
#[test]
fn a_router_that_grants_the_first_port_and_refuses_the_second_is_asked_to_give_the_first_back() {
    // By UPnP. The refused port is not asked to be given back: a router
    // that holds it for another machine might take that machine's away.
    let router = UpnpRouter::start(Mood::RefusesTheSecondPort);
    let fallback = MappingRouter::silent();
    let refused = map_ports(
        &settings(router.search_address, fallback.address),
        LOCAL,
        &PORTS,
    )
    .expect_err("the router refuses the second port");
    assert_eq!(
        refused.upnp,
        UpnpError::Refused {
            port: PORTS[1],
            reason: "ConflictInMappingEntry".to_string()
        }
    );
    let asked: Vec<String> = router
        .asked()
        .iter()
        .filter(|request| request.soap_action.contains("PortMapping"))
        .map(|request| {
            let action = request.soap_action.rsplit('#').next().unwrap_or_default();
            let port = PORTS
                .iter()
                .find(|port| {
                    request
                        .body
                        .contains(&format!("<NewExternalPort>{port}</NewExternalPort>"))
                })
                .copied()
                .unwrap_or_default();
            format!("{} {port}", action.trim_end_matches('"'))
        })
        .collect();
    assert_eq!(
        asked,
        [
            "AddPortMapping 18080",
            "AddPortMapping 18081",
            "DeletePortMapping 18080"
        ]
    );

    // By PCP: the first port is given back under the number it was asked
    // with.
    let (_quiet, search_address) = nobody_answers_the_search();
    let router = MappingRouter::start(|request| {
        let lifetime = u32::from_be_bytes([request[4], request[5], request[6], request[7]]);
        let port = inside_port_of_pcp(request);
        (request[0] == 2).then(|| match (port, lifetime) {
            // Result 8: the router can make no more mappings.
            (18081, 1..) => pcp_answer(request, 8, 0, Ipv4Addr::UNSPECIFIED, 0),
            (_, 0) => pcp_answer(request, 0, 0, OUTSIDE, 0),
            _ => pcp_answer(request, 0, port, OUTSIDE, 3600),
        })
    });
    let refused = map_ports(&settings(search_address, router.address), LOCAL, &PORTS)
        .expect_err("the router refuses the second port");
    assert!(
        matches!(
            refused.fallback,
            FallbackError::Refused { way: Way::Pcp, .. }
        ),
        "{refused}"
    );
    let heard = router.heard();
    assert_eq!(heard.len(), 3, "{heard:?}");
    assert_eq!(inside_port_of_pcp(&heard[2]), PORTS[0]);
    assert_eq!(heard[2][4..8], [0, 0, 0, 0], "the lifetime");
    assert_eq!(heard[2][24..36], heard[0][24..36], "the nonce");
    assert_eq!(heard[2][42..44], [0, 0], "the outside port");

    // By NAT-PMP.
    let router = MappingRouter::start(|request| {
        let asked_for = |port: u16| request.len() >= 6 && request[4..6] == port.to_be_bytes();
        let lifetime = request.get(8..12).map(|lifetime| lifetime != [0; 4]);
        match request[0] {
            // Result 4: out of resources.
            0 if request[1] == 2 && asked_for(PORTS[1]) && lifetime == Some(true) => Some(vec![
                0, 130, 0, 4, 0, 0, 0, 77, request[4], request[5], 0, 0, 0, 0, 0, 0,
            ]),
            _ => natpmp_answer(request, |port| port, 3600),
        }
    });
    let refused = map_ports(&settings(search_address, router.address), LOCAL, &PORTS)
        .expect_err("the router refuses the second port");
    assert!(
        matches!(
            refused.fallback,
            FallbackError::Refused {
                way: Way::NatPmp,
                ..
            }
        ),
        "{refused}"
    );
    let heard = router.heard();
    assert_eq!(
        heard.last().expect("a datagram"),
        &[0, 2, 0, 0, 0x46, 0xA0, 0, 0, 0, 0, 0, 0],
        "{heard:?}"
    );
}

#[test]
fn an_answer_that_does_not_come_from_the_router_is_passed_over() {
    let (_quiet, search_address) = nobody_answers_the_search();
    // A stranger at 127.0.0.2 answers every request, granting it. The
    // router itself, at 127.0.0.1, says nothing.
    let router = MappingRouter::start_answering_from(
        |request| match request[0] {
            2 => pcp_grants(request),
            _ => natpmp_answer(request, |port| port, 3600),
        },
        Some(Ipv4Addr::new(127, 0, 0, 2)),
    );
    let refused = map_ports(&settings(search_address, router.address), LOCAL, &PORTS)
        .expect_err("a stranger's answer is not the router's");
    assert_eq!(refused.fallback, FallbackError::NotSpoken);
}

// Found by a second reviewer. The standards have a router answer from the
// port it was asked on. Any program on the router's address could answer
// from another port, and used to be believed.
#[test]
fn an_answer_from_another_port_of_the_routers_address_is_passed_over() {
    let (_quiet, search_address) = nobody_answers_the_search();
    let router = MappingRouter::start_answering_from(
        |request| match request[0] {
            2 => pcp_grants(request),
            _ => natpmp_answer(request, |port| port, 3600),
        },
        Some(LOCAL),
    );
    let refused = map_ports(&settings(search_address, router.address), LOCAL, &PORTS)
        .expect_err("an answer from another port is not the router's");
    assert_eq!(refused.fallback, FallbackError::NotSpoken);
}

// Found by a second reviewer. A PCP answer is at most 1,100 bytes and a
// whole number of four bytes (RFC 6887). Since a datagram is read whole,
// whatever its size, one that is neither used to be believed.
#[test]
fn a_pcp_answer_of_a_length_the_standard_does_not_allow_is_passed_over() {
    let (_quiet, search_address) = nobody_answers_the_search();
    for length in [61, 62, 63, 1104] {
        let router = MappingRouter::start(move |request| {
            pcp_grants(request).map(|mut answer| {
                answer.resize(length, 0);
                answer
            })
        });
        let refused = map_ports(&settings(search_address, router.address), LOCAL, &PORTS)
            .expect_err("an answer of that length is no answer");
        assert_eq!(
            refused.fallback,
            FallbackError::NotSpoken,
            "an answer of {length} bytes was believed"
        );
    }
    // Sixty-four bytes and 1,100 are allowed: the answer with room after it
    // for what a router may add.
    for length in [64, 1100] {
        let router = MappingRouter::start(move |request| {
            pcp_grants(request).map(|mut answer| {
                answer.resize(length, 0);
                answer
            })
        });
        let mapped = map_ports(&settings(search_address, router.address), LOCAL, &PORTS)
            .unwrap_or_else(|refused| panic!("an answer of {length} bytes: {refused}"));
        assert_eq!(mapped.way, Way::Pcp);
    }
}

// Found by a reviewer (review R3, finding 3). On Windows a datagram larger
// than the space it is read into is an error, not a datagram cut to fit.
// One such datagram from anybody on the home network used to end the asking,
// before the check of who sent it was reached.
#[test]
fn a_large_datagram_from_a_stranger_does_not_end_the_asking() {
    let (_quiet, search_address) = nobody_answers_the_search();
    let gateway = UdpSocket::bind((LOCAL, 0)).expect("a socket for the router");
    let address = gateway.local_addr().expect("an address");
    let stranger =
        UdpSocket::bind((Ipv4Addr::new(127, 0, 0, 2), 0)).expect("a socket for the stranger");
    std::thread::spawn(move || {
        let mut buffer = [0u8; 2048];
        while let Ok((length, sender)) = gateway.recv_from(&mut buffer) {
            // The stranger gets in first, with more than any answer holds.
            let _ = stranger.send_to(&[0x55; 1200], sender);
            std::thread::sleep(Duration::from_millis(5));
            if let Some(reply) = pcp_grants(&buffer[..length]) {
                let _ = gateway.send_to(&reply, sender);
            }
        }
    });
    let mapped = map_ports(&settings(search_address, address), LOCAL, &PORTS)
        .expect("the router's own answer is still heard");
    assert_eq!(mapped.way, Way::Pcp);
    assert_eq!(mapped.external_ip, OUTSIDE.to_string());
}

// Found by a reviewer (review R3, finding 6). By both standards a mapping
// granted for no time is a mapping that does not exist. The owner used to be
// told the ports were forwarded, and the router asked again every thirty
// seconds.
#[test]
fn a_grant_for_no_time_is_no_grant() {
    let (_quiet, search_address) = nobody_answers_the_search();
    let by_pcp = MappingRouter::start(|request| {
        (request[0] == 2).then(|| pcp_answer(request, 0, inside_port_of_pcp(request), OUTSIDE, 0))
    });
    let refused = map_ports(&settings(search_address, by_pcp.address), LOCAL, &PORTS)
        .expect_err("a grant for no time");
    assert_eq!(
        refused.fallback,
        FallbackError::Refused {
            way: Way::Pcp,
            reason: "the router granted the mapping for no time".to_string()
        }
    );

    let by_nat_pmp = MappingRouter::start(|request| natpmp_answer(request, |port| port, 0));
    let refused = map_ports(&settings(search_address, by_nat_pmp.address), LOCAL, &PORTS)
        .expect_err("a grant for no time");
    assert_eq!(
        refused.fallback,
        FallbackError::Refused {
            way: Way::NatPmp,
            reason: "the router granted the mapping for no time".to_string()
        }
    );
}

// Found by the same reviewer. An outside address that can be nobody's
// address on the internet used to be shown to the owner as the node's
// public address, and kept as the node's own.
#[test]
fn an_outside_address_that_is_no_address_is_not_believed() {
    let (_quiet, search_address) = nobody_answers_the_search();
    for outside in [
        Ipv4Addr::UNSPECIFIED,
        Ipv4Addr::LOCALHOST,
        Ipv4Addr::BROADCAST,
        Ipv4Addr::new(224, 0, 0, 1),
        // Found by a second reviewer: an address of the network that means
        // "this one", one of the range nobody is given, and one a machine
        // gives itself when nobody gives it one.
        Ipv4Addr::new(0, 1, 2, 3),
        Ipv4Addr::new(240, 0, 0, 1),
        Ipv4Addr::new(169, 254, 7, 7),
    ] {
        let router = MappingRouter::start(move |request| {
            (request[0] == 2)
                .then(|| pcp_answer(request, 0, inside_port_of_pcp(request), outside, 3600))
        });
        let refused = map_ports(&settings(search_address, router.address), LOCAL, &PORTS)
            .expect_err("no address");
        assert_eq!(
            refused.fallback,
            FallbackError::Refused {
                way: Way::Pcp,
                reason: format!(
                    "the router gave an outside address that is no address ({outside})"
                )
            }
        );
        // The router did open the port. It is given back, as a port of
        // another number is: the same nonce and port, and no time.
        let heard = router.heard();
        assert_eq!(heard.len(), 2, "{outside}: {heard:?}");
        assert_eq!(heard[1][4..8], [0, 0, 0, 0], "{outside}: the lifetime");
        assert_eq!(
            heard[1][24..42],
            heard[0][24..42],
            "{outside}: the nonce, the protocol and the inside port"
        );

        // By NAT-PMP the address is asked for apart from the mapping. The
        // ports are forwarded all the same, and the address is taken as not
        // said.
        let router = MappingRouter::start(move |request| match (request[0], request[1]) {
            (0, 0) => Some([&[0, 128, 0, 0, 0, 0, 0, 77][..], &outside.octets()].concat()),
            _ => natpmp_answer(request, |port| port, 3600),
        });
        let mapped = map_ports(&settings(search_address, router.address), LOCAL, &PORTS)
            .expect("the ports are forwarded");
        assert_eq!(mapped.way, Way::NatPmp);
        assert_eq!(
            mapped.external_ip, "",
            "{outside} was taken for the node's address"
        );
    }
}

// Found by the same reviewer. A PCP answer is the request sent back with the
// router's word in it, at its full length, the random number included. A
// refusal of four bytes carries no random number, so anybody could have sent
// it. It used to be believed.
#[test]
fn a_pcp_answer_too_short_to_carry_the_nonce_is_passed_over() {
    let (_quiet, search_address) = nobody_answers_the_search();
    let router = MappingRouter::start(|request| (request[0] == 2).then(|| vec![2, 0x81, 0, 2]));
    let refused = map_ports(&settings(search_address, router.address), LOCAL, &PORTS)
        .expect_err("nobody answered as a router answers");
    assert_eq!(refused.fallback, FallbackError::NotSpoken);
}

#[test]
fn a_pcp_answer_that_does_not_repeat_the_requests_nonce_is_passed_over() {
    let (_quiet, search_address) = nobody_answers_the_search();
    let router = MappingRouter::start(|request| {
        (request[0] == 2).then(|| {
            let mut answer = pcp_grants(request).expect("an answer");
            answer[30] ^= 0xFF;
            answer
        })
    });
    let refused = map_ports(&settings(search_address, router.address), LOCAL, &PORTS)
        .expect_err("an answer to some other request");
    assert_eq!(refused.fallback, FallbackError::NotSpoken);
}

#[test]
fn a_router_that_speaks_none_of_the_three_leaves_the_node_as_the_go_program_would_be() {
    let (_quiet, search_address) = nobody_answers_the_search();
    let router = MappingRouter::silent();
    let refused = map_ports(&settings(search_address, router.address), LOCAL, &PORTS)
        .expect_err("nothing answers");
    assert_eq!(refused.upnp, UpnpError::NoRouterAnswered);
    assert_eq!(refused.fallback, FallbackError::NotSpoken);

    // Nothing listening at all where PCP is spoken: the node does not wait
    // out every try.
    let closed = {
        let socket = UdpSocket::bind((LOCAL, 0)).expect("a socket");
        socket.local_addr().expect("an address")
    };
    let refused =
        map_ports(&settings(search_address, closed), LOCAL, &PORTS).expect_err("nothing answers");
    assert_eq!(refused.fallback, FallbackError::NotSpoken);
}

// ---------------------------------------------------------------------------
// Keeping the ports forwarded, and what the owner is told
// ---------------------------------------------------------------------------

fn a_public_node() -> Setup {
    Setup {
        ports: PORTS,
        listens_on_one_address: false,
        asks_its_router: true,
        disabled: false,
        local_ip: Some(LOCAL),
    }
}

/// Runs the keeping of ports for as many rounds as `rounds` says, and
/// returns what was said, which outside addresses were noted, and how long
/// each wait was.
fn keep_for(
    settings: &Settings,
    setup: &Setup,
    rounds: usize,
) -> (Vec<Said>, Vec<String>, Vec<Duration>) {
    let (mut said, mut hosts, mut waits) = (Vec::new(), Vec::new(), Vec::new());
    keep_ports_mapped(
        settings,
        setup,
        |line| said.push(line),
        |host| hosts.push(host.to_string()),
        |wait| {
            waits.push(wait);
            waits.len() < rounds
        },
    );
    (said, hosts, waits)
}

#[test]
fn a_private_node_asks_its_router_for_nothing() {
    let router = UpnpRouter::start(Mood::Grants);
    let fallback = MappingRouter::start(pcp_grants);
    let settings = settings(router.search_address, fallback.address);
    for setup in [
        Setup {
            asks_its_router: false,
            ..a_public_node()
        },
        Setup {
            listens_on_one_address: true,
            ..a_public_node()
        },
    ] {
        let (said, hosts, waits) = keep_for(&settings, &setup, 3);
        assert!(said.is_empty() && hosts.is_empty() && waits.is_empty());
    }
    assert!(
        router.searches.lock().expect("the list").is_empty(),
        "a search was sent"
    );
    assert!(fallback.heard().is_empty(), "the router was asked");
}

#[test]
fn asking_can_be_switched_off_and_the_owner_is_told_so() {
    let router = UpnpRouter::start(Mood::Grants);
    let fallback = MappingRouter::start(pcp_grants);
    let setup = Setup {
        disabled: true,
        ..a_public_node()
    };
    let (said, _, waits) = keep_for(
        &settings(router.search_address, fallback.address),
        &setup,
        3,
    );
    assert_eq!(said, [Said::Disabled]);
    assert!(waits.is_empty());
    assert!(router.searches.lock().expect("the list").is_empty() && fallback.heard().is_empty());
}

#[test]
fn a_machine_with_a_public_address_has_no_router_to_ask() {
    let router = UpnpRouter::start(Mood::Grants);
    let fallback = MappingRouter::silent();
    let mut as_a_node_has_it = settings(router.search_address, fallback.address);
    as_a_node_has_it.behind_nat = is_behind_nat_address;
    let setup = Setup {
        local_ip: Some(Ipv4Addr::new(203, 0, 113, 50)),
        ..a_public_node()
    };
    let (said, _, waits) = keep_for(&as_a_node_has_it, &setup, 3);
    assert_eq!(said, [Said::PublicAddress(Ipv4Addr::new(203, 0, 113, 50))]);
    assert!(waits.is_empty());
    assert!(router.searches.lock().expect("the list").is_empty());
}

#[test]
fn the_owner_is_told_once_that_the_ports_are_forwarded_and_the_mapping_is_renewed() {
    let router = UpnpRouter::start(Mood::Grants);
    let fallback = MappingRouter::silent();
    let (said, hosts, waits) = keep_for(
        &settings(router.search_address, fallback.address),
        &a_public_node(),
        3,
    );
    assert_eq!(
        said,
        [Said::Mapped {
            ports: "18080-18081".to_string(),
            external_ip: OUTSIDE.to_string()
        }]
    );
    // The router's outside address is noted at every renewal: it is this
    // node's own address as others see it.
    assert_eq!(hosts, vec![OUTSIDE.to_string(); 3]);
    assert_eq!(waits, [RENEW_INTERVAL; 3]);
    // Three rounds, two ports each.
    let asked_for = router
        .asked()
        .iter()
        .filter(|request| request.soap_action.ends_with("#AddPortMapping\""))
        .count();
    assert_eq!(asked_for, 6);
}

#[test]
fn the_owner_is_told_once_that_nothing_is_forwarded_and_the_router_is_asked_again_later() {
    let (_quiet, search_address) = nobody_answers_the_search();
    let fallback = MappingRouter::silent();
    let (said, hosts, waits) = keep_for(
        &settings(search_address, fallback.address),
        &a_public_node(),
        2,
    );
    assert_eq!(
        said,
        [Said::Unavailable {
            ports: "18080-18081".to_string(),
            reason: "no UPnP router answered; UPnP is probably switched off on the router; the router answers neither PCP nor NAT-PMP".to_string()
        }]
    );
    assert!(hosts.is_empty());
    assert_eq!(waits, [RETRY_INTERVAL; 2]);
}

#[test]
fn the_owner_is_told_again_when_things_change() {
    // The router first speaks nothing, then PCP, then nothing again.
    let (_quiet, search_address) = nobody_answers_the_search();
    let round = Arc::new(Mutex::new(0usize));
    let seen = round.clone();
    let router = MappingRouter::start(move |request| {
        let granting = *seen.lock().expect("the round") == 1;
        (granting && request[0] == 2)
            .then(|| pcp_grants(request))
            .flatten()
    });
    let settings = settings(search_address, router.address);
    let (mut said, mut waits) = (Vec::new(), Vec::new());
    keep_ports_mapped(
        &settings,
        &a_public_node(),
        |line| said.push(line),
        |_| {},
        |wait| {
            waits.push(wait);
            *round.lock().expect("the round") += 1;
            waits.len() < 3
        },
    );
    let kinds: Vec<&str> = said
        .iter()
        .map(|line| match line {
            Said::Unavailable { .. } => "unavailable",
            Said::Mapped { .. } => "mapped",
            _ => "something else",
        })
        .collect();
    assert_eq!(kinds, ["unavailable", "mapped", "unavailable"]);
    assert_eq!(waits, [RETRY_INTERVAL, RENEW_INTERVAL, RETRY_INTERVAL]);
}

#[test]
fn a_router_that_is_itself_behind_another_translation_is_told_of() {
    let router = UpnpRouter::start(Mood::BehindCarrierGradeNat);
    let fallback = MappingRouter::silent();
    let settings = settings(router.search_address, fallback.address);
    let (said, hosts, _) = keep_for(&settings, &a_public_node(), 1);
    assert_eq!(
        said,
        [Said::CarrierGradeNat {
            ports: "18080-18081".to_string(),
            external_ip: "100.72.3.4".to_string()
        }]
    );
    assert_eq!(hosts, ["100.72.3.4"]);
}

// ---------------------------------------------------------------------------
// Giving the ports back when the node ends
// ---------------------------------------------------------------------------
//
// The Go program never does: it asks for an hour and trusts the router to
// let the hour run out. A router did not (`PORTING.md`, follow-up 19), so a
// node that is told to end asks its router to forward the ports no longer,
// the way it asked it to forward them.

/// Keeps the ports for so many rounds and then, as a node that is ending
/// does, gives them back. What was said.
fn keep_and_give_back(settings: &Settings, rounds: usize) -> Vec<Said> {
    let mut said = Vec::new();
    let mut waits = 0;
    keep_ports_mapped_and_give_them_back(
        settings,
        &a_public_node(),
        || {},
        |line| said.push(line),
        |_| {},
        |_| {
            waits += 1;
            waits < rounds
        },
        || false,
    );
    said
}

fn mapped_and_given_back() -> [Said; 2] {
    [
        Said::Mapped {
            ports: "18080-18081".to_string(),
            external_ip: OUTSIDE.to_string(),
        },
        Said::GivenBack {
            ports: "18080-18081".to_string(),
        },
    ]
}

#[test]
fn a_node_that_ends_has_a_upnp_router_forward_its_ports_no_longer() {
    let router = UpnpRouter::start(Mood::Grants);
    let fallback = MappingRouter::silent();
    let settings = settings(router.search_address, fallback.address);
    assert_eq!(keep_and_give_back(&settings, 2), mapped_and_given_back());
    let asked = router.asked();
    let deletions: Vec<&Asked> = asked
        .iter()
        .filter(|request| request.soap_action.ends_with("#DeletePortMapping\""))
        .collect();
    assert_eq!(deletions.len(), 2, "{asked:?}");
    // They come last, after everything that was asked while the node ran.
    assert!(
        asked[asked.len() - 2..]
            .iter()
            .all(|request| request.soap_action.ends_with("#DeletePortMapping\""))
    );
    // The two are asked at the same time, so either may come first.
    let deletions = in_the_ports_order(deletions, |deletion| {
        PORTS
            .into_iter()
            .find(|port| {
                deletion
                    .body
                    .contains(&format!("<NewExternalPort>{port}</NewExternalPort>"))
            })
            .unwrap_or_default()
    });
    for (deletion, port) in deletions.iter().zip(PORTS) {
        // Asked where the mapping was asked for, as the standard draws it
        // (WANIPConnection:1, 2.4.17): any caller, the outside port, TCP.
        assert_eq!(deletion.first_line, "POST /ctl/IPConn HTTP/1.1");
        assert_eq!(
            deletion.soap_action,
            "\"urn:schemas-upnp-org:service:WANIPConnection:1#DeletePortMapping\""
        );
        assert_eq!(deletion.content_type, "text/xml; charset=\"utf-8\"");
        assert!(
            deletion.body.contains(&format!(
                "<u:DeletePortMapping xmlns:u=\"urn:schemas-upnp-org:service:WANIPConnection:1\"><NewRemoteHost></NewRemoteHost><NewExternalPort>{port}</NewExternalPort><NewProtocol>TCP</NewProtocol></u:DeletePortMapping>"
            )),
            "{}",
            deletion.body
        );
    }
    // The router is not searched for again to be asked this: once for
    // each of the two rounds, and no more.
    let searches = router.searches.lock().expect("the list").len();
    let router_again = UpnpRouter::start(Mood::Grants);
    let settings_again = settings_for(&router_again, &fallback);
    keep_for(&settings_again, &a_public_node(), 2);
    assert_eq!(
        searches,
        router_again.searches.lock().expect("the list").len(),
        "the router was searched for again to give the ports back"
    );
    // Keeping alone, as before, gives nothing back.
    assert!(
        router_again
            .asked()
            .iter()
            .all(|request| !request.soap_action.ends_with("#DeletePortMapping\""))
    );
}

fn settings_for(router: &UpnpRouter, fallback: &MappingRouter) -> Settings {
    settings(router.search_address, fallback.address)
}

/// What the router was asked for each port, in the order of `PORTS`. The
/// ports are given back at the same time, so either may come first.
/// `port_of` says which port a request is for.
fn in_the_ports_order<T>(mut asked: Vec<T>, port_of: impl Fn(&T) -> u16) -> Vec<T> {
    asked.sort_by_key(|request| PORTS.iter().position(|port| *port == port_of(request)));
    asked
}

/// The inside port a NAT-PMP request to forward one is for.
fn inside_port_of_natpmp(request: &[u8]) -> u16 {
    u16::from_be_bytes([request[4], request[5]])
}

#[test]
fn a_node_that_ends_gives_its_ports_back_by_pcp_under_the_numbers_it_asked_with() {
    let (_quiet, search_address) = nobody_answers_the_search();
    let router = MappingRouter::start(pcp_grants);
    let settings = settings(search_address, router.address);
    assert_eq!(keep_and_give_back(&settings, 1), mapped_and_given_back());
    let heard = router.heard();
    assert_eq!(heard.len(), 4, "{heard:?}");
    let given_back = in_the_ports_order(heard[2..].to_vec(), |request| inside_port_of_pcp(request));
    for (port, (asked, given_back)) in PORTS.iter().zip(heard[..2].iter().zip(&given_back)) {
        assert_eq!(asked[4..8], 3600u32.to_be_bytes());
        // RFC 6887, section 15: a lifetime of nought, no outside port, and
        // the nonce of the mapping, without which a router refuses.
        assert_eq!(given_back.len(), 60);
        assert_eq!(given_back[..8], [2, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(given_back[8..24], LOCAL.to_ipv6_mapped().octets());
        assert_eq!(
            given_back[24..36],
            asked[24..36],
            "the nonce of port {port}"
        );
        assert_eq!(given_back[36..40], [6, 0, 0, 0], "TCP");
        assert_eq!(given_back[40..42], port.to_be_bytes(), "the inside port");
        assert_eq!(given_back[42..44], [0, 0], "no outside port");
    }
}

#[test]
fn the_numbers_named_by_pcp_are_those_of_the_newest_mapping() {
    let (_quiet, search_address) = nobody_answers_the_search();
    let router = MappingRouter::start(pcp_grants);
    let settings = settings(search_address, router.address);
    // Three rounds: the ports are asked for three times, each time with
    // new numbers, and given back under the last.
    assert_eq!(keep_and_give_back(&settings, 3), mapped_and_given_back());
    let heard = router.heard();
    assert_eq!(heard.len(), 8, "{heard:?}");
    let given_back = in_the_ports_order(heard[6..].to_vec(), |request| inside_port_of_pcp(request));
    assert_eq!(given_back[0][24..36], heard[4][24..36]);
    assert_eq!(given_back[1][24..36], heard[5][24..36]);
    assert_ne!(given_back[0][24..36], heard[0][24..36]);
}

#[test]
fn a_node_that_ends_gives_its_ports_back_by_nat_pmp() {
    let (_quiet, search_address) = nobody_answers_the_search();
    let router = MappingRouter::start(|request| natpmp_answer(request, |port| port, 3600));
    let settings = settings(search_address, router.address);
    assert_eq!(keep_and_give_back(&settings, 1), mapped_and_given_back());
    let heard = router.heard();
    let given_back: Vec<&Vec<u8>> = heard
        .iter()
        .filter(|request| request.len() == 12 && request[0] == 0 && request[8..12] == [0; 4])
        .collect();
    assert_eq!(given_back.len(), 2, "{heard:?}");
    let given_back = in_the_ports_order(given_back, |request| inside_port_of_natpmp(request));
    for (request, port) in given_back.iter().zip(PORTS) {
        // RFC 6886, section 3.4: the inside port, no outside port, a
        // lifetime of nought.
        assert_eq!(request[..4], [0, 2, 0, 0]);
        assert_eq!(request[4..6], port.to_be_bytes());
        assert_eq!(request[6..8], [0, 0]);
    }
    // Nothing is asked after them.
    assert!(
        heard[heard.len() - 2..]
            .iter()
            .all(|request| request[8..12] == [0; 4])
    );
}

#[test]
fn a_router_that_does_not_answer_is_asked_twice_for_each_port_and_nothing_is_said() {
    let (_quiet, search_address) = nobody_answers_the_search();
    // Grants a mapping, and is silent when asked to take one back.
    let router = MappingRouter::start(|request| {
        (request[4..8] != [0; 4])
            .then(|| pcp_grants(request))
            .flatten()
    });
    let settings = settings(search_address, router.address);
    let said = keep_and_give_back(&settings, 1);
    assert_eq!(said, mapped_and_given_back()[..1]);
    let heard = router.heard();
    let given_back = heard
        .iter()
        .filter(|request| request[4..8] == [0; 4])
        .count();
    // Both ports are tried, twice each: a program that is ending does not
    // wait long, and a mapping not given back lapses within its hour.
    assert_eq!(given_back, 4, "{heard:?}");
}

// The third round of outside review, part R13, N-07 (d). A program that is
// ending waits 4.5 seconds at the most for its ports to be given back, and
// each request to give one back by UPnP may take two. Asked one after the
// other, the two ports of a router that does not answer took over four, and
// the second could be cut off. They are asked at the same time.
#[test]
fn the_two_ports_are_given_back_at_the_same_time() {
    let router = UpnpRouter::start(Mood::SilentWhenAskedToGiveBack);
    let fallback = MappingRouter::silent();
    let settings = settings(router.search_address, fallback.address);
    let mut said = Vec::new();
    let mut told_to_end = None;
    keep_ports_mapped_and_give_them_back(
        &settings,
        &a_public_node(),
        || {},
        |line| said.push(line),
        |_| {},
        |_| {
            told_to_end = Some(std::time::Instant::now());
            false
        },
        || false,
    );
    let took = told_to_end.expect("the end was told").elapsed();
    // Nothing is said: the router did not agree.
    assert!(matches!(said[..], [Said::Mapped { .. }]), "{said:?}");
    let asked_to_give_back = router
        .asked()
        .iter()
        .filter(|request| request.soap_action.ends_with("#DeletePortMapping\""))
        .count();
    assert_eq!(asked_to_give_back, 2);
    // One wait of two seconds, and not two.
    assert!(took < Duration::from_secs(3), "it took {took:?}");
}

/// The word to end, as a node is told it: at any moment, from another
/// thread.
#[derive(Clone, Default)]
struct TheEnd(Arc<AtomicBool>);

impl TheEnd {
    /// Has the word come `after` so long, and gives the moment it comes.
    fn comes_after(&self, after: Duration) -> Instant {
        let told = self.0.clone();
        std::thread::spawn(move || {
            std::thread::sleep(after);
            told.store(true, Ordering::SeqCst);
        });
        Instant::now() + after
    }

    fn has_come(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

// The third round of outside review, part R13, N-07 (c). The end was looked
// at only between one asking of the router and the next. A node told to end
// while it was asking, at the start or at a renewal, went on waiting for
// answers that do not come, some ten seconds by the three ways, while the
// program gave it four and a half to give its ports back. It is looked at
// between the steps of asking, and in the middle of each wait.
#[test]
fn an_end_while_the_router_is_being_asked_is_heard_between_the_steps_of_asking() {
    let (_quiet, search_address) = nobody_answers_the_search();
    let router = MappingRouter::silent();
    // The search waited on, and the requests sent, as a node waits and
    // sends them.
    let settings = Settings {
        ssdp_wait: Duration::from_secs(3),
        first_wait: Duration::from_millis(250),
        tries: 4,
        ..settings(search_address, router.address)
    };
    let the_end = TheEnd::default();
    let mut said = Vec::new();
    let ends_at = the_end.comes_after(Duration::from_millis(300));
    keep_ports_mapped_and_give_them_back(
        &settings,
        &a_public_node(),
        || {},
        |line| said.push(line),
        |_| {},
        |_| !the_end.has_come(),
        || the_end.has_come(),
    );
    let took = ends_at.elapsed();
    assert!(
        took < Duration::from_secs(1),
        "it took {took:?} after the end"
    );
    // The router granted nothing, so nothing is given back, and the owner
    // is not told that it forwards nothing as the program ends.
    assert_eq!(said, []);
    // Nor is it asked another way once the end has come.
    assert!(router.heard().is_empty(), "{:?}", router.heard());
}

// The same, for a renewal sent to a router that does not answer it. It was
// waited for as long as any request, five seconds, and then the other two
// ways were tried, before the ports were given back. The answer to a request
// already sent is waited for a moment once the end has come, and no longer.
#[test]
fn a_renewal_the_router_does_not_answer_leaves_the_time_to_give_the_ports_back() {
    let router = UpnpRouter::start(Mood::SilentWhenAskedAgain);
    let fallback = MappingRouter::silent();
    let settings = settings(router.search_address, fallback.address);
    let the_end = TheEnd::default();
    let mut ends_at = None;
    let mut said = Vec::new();
    keep_ports_mapped_and_give_them_back(
        &settings,
        &a_public_node(),
        || {},
        |line| said.push(line),
        |_| {},
        |_| {
            // The renewal is sent at once, and the end comes while the
            // router is silent over it.
            if ends_at.is_none() {
                ends_at = Some(the_end.comes_after(Duration::from_millis(600)));
            }
            !the_end.has_come()
        },
        || the_end.has_come(),
    );
    let took = ends_at.expect("the end came").elapsed();
    assert!(
        took < Duration::from_secs(2),
        "it took {took:?} after the end"
    );
    assert_eq!(said, mapped_and_given_back());
    let given_back = router
        .asked()
        .iter()
        .filter(|request| request.soap_action.ends_with("#DeletePortMapping\""))
        .count();
    assert_eq!(given_back, 2);
}

// The third round of outside review, part R13, N-07 (b). The way to be
// told of the end was put in place when the owner was told the ports were
// forwarded, after the router had granted them. A node ended in between, as
// one is when its owner presses Ctrl-C as the first lines show, left them
// passed to the machine. It is put in place before the router is first
// asked, and only by a node that asks its router at all: any other ends as
// the Go program does.
#[test]
fn the_end_is_listened_for_before_the_router_is_first_asked() {
    let router = UpnpRouter::start(Mood::Grants);
    let fallback = MappingRouter::silent();
    let settings = settings(router.search_address, fallback.address);
    let mut heard_by_then = Vec::new();
    let mut said = Vec::new();
    keep_ports_mapped_and_give_them_back(
        &settings,
        &a_public_node(),
        || heard_by_then.push(router.searches.lock().expect("the list").len()),
        |line| said.push(line),
        |_| {},
        |_| false,
        || false,
    );
    assert_eq!(heard_by_then, [0], "listened for once, before any asking");
    assert_eq!(said, mapped_and_given_back());

    // Nothing is listened for where the router is not asked.
    let mut as_a_node_has_it = settings.clone();
    as_a_node_has_it.behind_nat = is_behind_nat_address;
    for (settings, setup) in [
        (
            &settings,
            Setup {
                asks_its_router: false,
                ..a_public_node()
            },
        ),
        (
            &settings,
            Setup {
                listens_on_one_address: true,
                ..a_public_node()
            },
        ),
        (
            &settings,
            Setup {
                disabled: true,
                ..a_public_node()
            },
        ),
        (
            &as_a_node_has_it,
            Setup {
                local_ip: Some(Ipv4Addr::new(203, 0, 113, 50)),
                ..a_public_node()
            },
        ),
    ] {
        let mut listened = false;
        keep_ports_mapped_and_give_them_back(
            settings,
            &setup,
            || listened = true,
            |_| {},
            |_| {},
            |_| false,
            || false,
        );
        assert!(!listened, "{setup:?}");
    }
}

#[test]
fn a_node_whose_router_forwarded_nothing_asks_nothing_of_it_when_it_ends() {
    let (_quiet, search_address) = nobody_answers_the_search();
    let router = MappingRouter::silent();
    let settings = settings(search_address, router.address);
    let said = keep_and_give_back(&settings, 1);
    assert!(matches!(said[..], [Said::Unavailable { .. }]), "{said:?}");
    let heard_while_asking = router.heard().len();
    let again = MappingRouter::silent();
    keep_for(&settings_with(search_address, &again), &a_public_node(), 1);
    assert_eq!(heard_while_asking, again.heard().len());
    // A private node, and one with a public address, have nothing to give
    // back either.
    let mut said = Vec::new();
    let private = Setup {
        asks_its_router: false,
        ..a_public_node()
    };
    keep_ports_mapped_and_give_them_back(
        &settings,
        &private,
        || {},
        |line| said.push(line),
        |_| {},
        |_| false,
        || false,
    );
    assert_eq!(said, []);
}

fn settings_with(search_address: SocketAddr, router: &MappingRouter) -> Settings {
    settings(search_address, router.address)
}

#[test]
fn the_owner_is_told_in_one_sentence_that_the_ports_were_closed_again() {
    assert_eq!(
        Said::GivenBack {
            ports: "28080-28081".to_string()
        }
        .to_string(),
        "📡 [NAT] The router was asked to close ports 28080-28081 again, and did."
    );
}

#[test]
fn the_sentences_the_owner_reads_are_the_go_programs() {
    let ports = "18080-18081".to_string();
    // Each is the sentence in nat_traversal.go, with its figures filled in.
    assert_eq!(
        Said::Disabled.to_string(),
        "📡 [NAT] Automatic port mapping disabled (CVN_DISABLE_UPNP). Blocks still arrive through the outbound relay."
    );
    assert_eq!(
        Said::PublicAddress(Ipv4Addr::new(203, 0, 113, 50)).to_string(),
        "📡 [NAT] This machine has a public address (203.0.113.50); no router mapping needed."
    );
    assert_eq!(
        Said::Mapped {
            ports: ports.clone(),
            external_ip: "203.0.113.7".to_string()
        }
        .to_string(),
        "✅ [NAT] Router mapped ports 18080-18081 to this machine automatically (public IP 203.0.113.7). No manual port forwarding needed."
    );
    assert_eq!(
        Said::CarrierGradeNat {
            ports: ports.clone(),
            external_ip: "100.72.3.4".to_string()
        }
        .to_string(),
        "⚠️ [NAT] Router mapped ports 18080-18081, but its own address (100.72.3.4) is private: your ISP uses carrier-grade NAT, so peers still cannot connect in. Running in outbound relay mode."
    );
    assert_eq!(
        Said::Unavailable {
            ports,
            reason: "no UPnP router answered; UPnP is probably switched off on the router"
                .to_string()
        }
        .to_string(),
        "📡 [NAT] Automatic port mapping unavailable (no UPnP router answered; UPnP is probably switched off on the router). Running in outbound relay mode: you still receive blocks and can mine. Forward ports 18080-18081 by hand if you want other nodes to sync from you."
    );
}

// ---------------------------------------------------------------------------
// This machine
// ---------------------------------------------------------------------------

/// Reads this machine's own network settings, and sends nothing to any
/// router. It runs only when asked for, since a machine with no network has
/// neither an address nor a router:
///
///     cargo test -p cvn-net --test router -- --ignored
#[test]
#[ignore = "reads this machine's network settings"]
fn this_machine_finds_its_own_address_and_its_router() {
    let local = cvn_net::router::detect_local_ipv4().expect("this machine has an address");
    assert!(!local.is_loopback() && !local.is_unspecified());
    let gateway = cvn_net::router::default_gateway().expect("this machine has a router");
    assert!(!gateway.is_loopback() && !gateway.is_unspecified());
    // Neither address is printed: they are the owner's own.
    println!(
        "this machine's address is behind a router: {}; its router's address is a home network's: {}",
        is_behind_nat_address(IpAddr::V4(local)),
        is_behind_nat_address(IpAddr::V4(gateway))
    );
}
