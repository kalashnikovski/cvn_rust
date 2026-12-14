//! Asking the home router to let other nodes in.
//!
//! When it starts, a public node asks its home router to forward the two
//! ports other nodes call it on, and renews the request while it runs. That
//! is the same thing a person does by hand in the router's port-forwarding
//! page. A private node, which a miner is unless told otherwise, asks its
//! router for nothing; whether to ask is the caller's to say.
//!
//! The router is asked three ways, in this order:
//!
//! 1. **UPnP**, as the Go program does (`upnp.rs`, a port of
//!    `nat_traversal.go`).
//! 2. **PCP**, RFC 6887 (`pcp.rs`).
//! 3. **NAT-PMP**, RFC 6886 (`natpmp.rs`).
//!
//! The second and third are not in the Go program. They are for routers that
//! have UPnP switched off or never had it, many of which speak one of the
//! other two. They are tried only after UPnP has failed, so on a router where
//! UPnP works nothing is different from the Go program, but for whom the
//! node believes to be its router and what it takes for its outside address
//! (`upnp.rs`; numbers 42 and 43 in `PARITY.md`).
//!
//! Plenty of routers speak none of the three, and no router setting helps
//! behind an internet provider's own address translation (carrier-grade
//! NAT). In both cases the node still receives blocks through the
//! connections it opens itself; it just cannot serve other nodes.
//!
//! A node's address carries no port: every node is called on the same two
//! ports. So a router that offers some other outside port, because another
//! machine behind it already holds the one asked for, is of no use here, and
//! what it offered is given back.

pub mod natpmp;
pub mod pcp;
pub mod upnp;

use std::cell::RefCell;
use std::fmt;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::time::{Duration, Instant};

/// How long a router is asked to keep a mapping, in seconds.
pub const LEASE_SECONDS: u32 = 3600;
/// How often a mapping that was made is asked for again.
pub const RENEW_INTERVAL: Duration = Duration::from_secs(20 * 60);
/// How long a node waits before it asks a router that gave nothing again.
pub const RETRY_INTERVAL: Duration = Duration::from_secs(30 * 60);
/// The port a router listens on for PCP and NAT-PMP.
pub const PORT_MAPPING_PORT: u16 = 5351;

/// How the router is asked. A node uses `Settings::default()`; tests point
/// the same code at pretend routers on this machine.
#[derive(Debug, Clone)]
pub struct Settings {
    /// Where the search for a UPnP router is sent.
    pub ssdp_address: SocketAddr,
    /// How long answers to that search are waited for.
    pub ssdp_wait: Duration,
    /// How long one exchange with the router over HTTP may take.
    pub http_timeout: Duration,
    /// The router's own address on the home network: where PCP and NAT-PMP
    /// requests are sent, and the one address an answer to the UPnP search
    /// is believed from. With nothing here the system is asked for its
    /// default gateway.
    pub gateway: Option<Ipv4Addr>,
    /// The port PCP and NAT-PMP are spoken on.
    pub port_mapping_port: u16,
    /// How long the first answer to a PCP or NAT-PMP request is waited for.
    /// Each further try waits twice as long as the one before.
    pub first_wait: Duration,
    /// How many times a PCP or NAT-PMP request is sent before the router is
    /// taken not to speak it. The standards say nine, which takes over two
    /// minutes of silence; a node that is starting sends four, which takes
    /// under four seconds.
    pub tries: u32,
    /// Whether an address is one the internet cannot reach directly. Only a
    /// machine with such an address has a router to ask, and only a device
    /// with such an address is believed to be that router.
    pub behind_nat: fn(IpAddr) -> bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            ssdp_address: SocketAddr::V4(SocketAddrV4::new(
                Ipv4Addr::new(239, 255, 255, 250),
                1900,
            )),
            ssdp_wait: Duration::from_secs(3),
            http_timeout: Duration::from_secs(5),
            gateway: None,
            port_mapping_port: PORT_MAPPING_PORT,
            first_wait: Duration::from_millis(250),
            tries: 4,
            behind_nat: is_behind_nat_address,
        }
    }
}

/// Whether an address is one the internet cannot reach directly: a private
/// one, a link-local one, or one of those internet providers use for their
/// own address translation (100.64.0.0/10).
pub fn is_behind_nat_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let carrier_grade = ip.octets()[0] == 100 && ip.octets()[1] & 0xc0 == 64;
            ip.is_private() || ip.is_link_local() || carrier_grade
        }
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(ip) => is_behind_nat_address(IpAddr::V4(ip)),
            // fc00::/7 is private, fe80::/10 is link-local.
            None => ip.segments()[0] & 0xfe00 == 0xfc00 || ip.segments()[0] & 0xffc0 == 0xfe80,
        },
    }
}

/// The address this machine uses to reach the internet, if it has one.
pub fn detect_local_ipv4() -> Option<Ipv4Addr> {
    // Connecting a UDP socket sends nothing; it only asks the system which
    // local address it would route from. 192.0.2.1 is an address set aside
    // for documentation.
    let probed = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
        .and_then(|probe| {
            probe.connect((Ipv4Addr::new(192, 0, 2, 1), 9))?;
            probe.local_addr()
        })
        .ok()
        .and_then(|local| match local.ip() {
            IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip),
            _ => None,
        });
    probed.or_else(|| {
        netdev::get_interfaces()
            .into_iter()
            .filter(|interface| !interface.is_loopback())
            .flat_map(|interface| interface.ipv4)
            .map(|net| net.addr())
            .find(|ip| !ip.is_loopback())
    })
}

/// The router's own address on the home network, as the system gives it.
pub fn default_gateway() -> Option<Ipv4Addr> {
    netdev::get_default_gateway()
        .ok()
        .and_then(|gateway| gateway.ipv4.into_iter().next())
}

/// Which of the three ways a mapping was made by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Upnp,
    Pcp,
    NatPmp,
}

impl fmt::Display for Way {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Way::Upnp => "UPnP",
            Way::Pcp => "PCP",
            Way::NatPmp => "NAT-PMP",
        })
    }
}

/// The router forwards the ports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mapped {
    pub way: Way,
    /// The router's outside address as the router reports it: this node's
    /// own address as others see it. Empty if the router did not say.
    pub external_ip: String,
    /// When to ask again so that the mapping does not lapse.
    pub renew_after: Duration,
    /// What is needed to have the router stop forwarding them.
    pub held: Held,
}

/// What a node keeps of a mapping so that it can give it back: whom it
/// asked, and what that router knows the mapping by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Held {
    /// By UPnP: where the router's service is asked, and its name.
    Upnp {
        control_url: String,
        service_type: String,
    },
    /// By PCP: the router, and the number each port's mapping was asked
    /// with.
    Pcp {
        gateway: Ipv4Addr,
        nonces: Vec<[u8; 12]>,
    },
    /// By NAT-PMP: the router.
    NatPmp { gateway: Ipv4Addr },
}

/// Why PCP and NAT-PMP gave nothing.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FallbackError {
    #[error("this machine's router could not be found")]
    NoGateway,
    #[error("cannot open a LAN socket")]
    NoLanSocket,
    #[error("the router answers neither PCP nor NAT-PMP")]
    NotSpoken,
    #[error("the router refused by {way}: {reason}")]
    Refused { way: Way, reason: String },
    #[error(
        "the router offered outside port {given} in place of {wanted}: another machine on this network probably holds it"
    )]
    PortTaken { wanted: u16, given: u16 },
}

/// The router forwards nothing, and why each way failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{upnp}; {fallback}")]
pub struct NotMapped {
    pub upnp: upnp::UpnpError,
    pub fallback: FallbackError,
}

/// What one round of asking the router was granted, port by port. A round
/// that does not end with every port granted gives back what it was
/// granted: a node is of no use to others with one of its two ports passed
/// to it (the third round of outside review, part R13, N-07 (a)).
#[derive(Default)]
pub(crate) struct Round {
    granted: RefCell<Vec<(u16, Held)>>,
}

impl Round {
    /// The router agreed to forward `port`, and gives it back by `held`.
    pub(crate) fn granted(&self, port: u16, held: Held) {
        self.granted.borrow_mut().push((port, held));
    }

    /// What was granted so far, which is not this round's to give back any
    /// more.
    fn take_granted(&self) -> Vec<(u16, Held)> {
        std::mem::take(&mut *self.granted.borrow_mut())
    }
}

/// Each of `ports` with what it is given back by. A mapping made by PCP is
/// given back under the number its own port was asked with.
fn each_port(held: &Held, ports: &[u16]) -> Vec<(u16, Held)> {
    match held {
        Held::Pcp { gateway, nonces } => ports
            .iter()
            .zip(nonces)
            .map(|(port, nonce)| {
                let held = Held::Pcp {
                    gateway: *gateway,
                    nonces: vec![*nonce],
                };
                (*port, held)
            })
            .collect(),
        held => ports.iter().map(|port| (*port, held.clone())).collect(),
    }
}

/// Gives back each port by what it was granted by, and says whether the
/// router agreed for all of them.
///
/// The ports are asked for at the same time, each on a thread of its own. A
/// program that is ending waits a few seconds at the most, and by UPnP one
/// request may take two of them: asked one after the other, the second port
/// of a router that does not answer could be cut off (the third round of
/// outside review, part R13, N-07 (d)). Where no thread can be had, the
/// port is asked for on this one.
fn give_each_back(settings: &Settings, local_ip: Ipv4Addr, granted: &[(u16, Held)]) -> bool {
    std::thread::scope(|scope| {
        let asking: Vec<_> = granted
            .iter()
            .map(|(port, held)| {
                let give_back = move || give_ports_back(settings, local_ip, &[*port], held);
                std::thread::Builder::new()
                    .name("router".to_string())
                    .spawn_scoped(scope, give_back)
                    .map_err(|_| give_back())
            })
            .collect();
        asking.into_iter().fold(true, |all, asked| {
            let agreed = match asked {
                Ok(thread) => thread.join().unwrap_or(false),
                Err(agreed) => agreed,
            };
            all && agreed
        })
    })
}

/// How long to wait before a mapping the router granted for `lifetime`
/// seconds is asked for again: half its life, and no longer than the usual
/// interval. A router may grant less than it was asked for.
fn renew_after(lifetime: u32) -> Duration {
    Duration::from_secs(u64::from(lifetime / 2)).clamp(Duration::from_secs(30), RENEW_INTERVAL)
}

/// Whether an address the router gave as its outside address can be an
/// address a router has at all: not one of the network that means "this
/// one" (0.x.x.x, the address that means none among them), not this machine
/// speaking to itself, not one a machine gives itself when nobody gives it
/// one (169.254.x.x), not one that many machines share, and not one of the
/// range nobody is given (240.x.x.x and above). An address of a home
/// network or of an internet provider's own translation can be one: a
/// router behind another router has such an address.
pub(crate) fn can_be_an_outside_address(ip: Ipv4Addr) -> bool {
    let first = ip.octets()[0];
    !(first == 0 || first >= 240 || ip.is_loopback() || ip.is_link_local() || ip.is_multicast())
}

/// What the owner is told when a router grants a mapping for no time.
pub(crate) const GRANTED_FOR_NO_TIME: &str = "the router granted the mapping for no time";

/// Sends a request to the router over UDP and waits for its answer, sending
/// again with twice the wait each time, as RFC 6886 and RFC 6887 say.
/// Datagrams from any other address are passed over, and so are those
/// `answers` does not take for an answer to this request. Nothing comes back
/// if the router stays silent, or says it does not listen on that port.
fn ask_gateway(
    settings: &Settings,
    gateway: Ipv4Addr,
    local_ip: Ipv4Addr,
    request: &[u8],
    answers: impl Fn(&[u8]) -> bool,
) -> Result<Option<Vec<u8>>, FallbackError> {
    // Sent from the address the router knows this machine by: PCP holds the
    // address inside the request against the one the packet came from.
    let socket = UdpSocket::bind((local_ip, 0)).map_err(|_| FallbackError::NoLanSocket)?;
    let router = SocketAddr::from((gateway, settings.port_mapping_port));
    let mut wait = settings.first_wait;
    // Room for the largest datagram there can be. On Windows a datagram
    // larger than the space it is read into is an error, and one from
    // anybody would then have ended the asking before the check of who sent
    // it.
    let mut buffer = vec![0u8; 65_535];
    for _ in 0..settings.tries {
        if socket.send_to(request, router).is_err() {
            return Ok(None);
        }
        let until = Instant::now() + wait;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() || socket.set_read_timeout(Some(left)).is_err() {
                break;
            }
            match socket.recv_from(&mut buffer) {
                Ok((length, sender)) => {
                    // The router answers from the address and the port it
                    // was asked on. Another port of the same address is
                    // another program.
                    if sender == router && answers(&buffer[..length]) {
                        return Ok(Some(buffer[..length].to_vec()));
                    }
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
                    ) =>
                {
                    break;
                }
                // The router said nothing listens there. The standards let
                // a client stop asking at once.
                Err(_) => return Ok(None),
            }
        }
        wait *= 2;
    }
    Ok(None)
}

/// Asks the router by PCP, and by NAT-PMP if the router does not speak PCP.
fn map_ports_by_fallback(
    settings: &Settings,
    local_ip: Ipv4Addr,
    ports: &[u16],
    round: &Round,
) -> Result<Mapped, FallbackError> {
    let gateway = settings
        .gateway
        .or_else(default_gateway)
        .ok_or(FallbackError::NoGateway)?;
    match pcp::map_ports(settings, gateway, local_ip, ports, round) {
        Ok(granted) => Ok(Mapped {
            way: Way::Pcp,
            external_ip: granted.external_ip.to_string(),
            renew_after: renew_after(granted.lifetime),
            held: Held::Pcp {
                gateway,
                nonces: granted.nonces,
            },
        }),
        // A router that speaks only the older protocol says so at once. One
        // that says nothing may still speak it: some pass over what they do
        // not know.
        Err(pcp::PcpError::NotSpoken | pcp::PcpError::OlderProtocol) => {
            let granted = natpmp::map_ports(settings, gateway, local_ip, ports, round)?;
            Ok(Mapped {
                way: Way::NatPmp,
                external_ip: granted
                    .external_ip
                    .map(|ip| ip.to_string())
                    .unwrap_or_default(),
                renew_after: renew_after(granted.lifetime),
                held: Held::NatPmp { gateway },
            })
        }
        Err(pcp::PcpError::Failed(error)) => Err(error),
    }
}

/// Asks the router to forward every one of `ports` to this machine: by UPnP
/// first, as the Go program does, and if that gives nothing by PCP and then
/// by NAT-PMP.
///
/// Where the router grants some of the ports and not all, what it granted
/// is given back before the next way is tried, and before the refusal is
/// told: nobody calls a node on one of its two ports. A port the router
/// refused is not asked to be given back, since by UPnP a router may hold
/// it for another machine and take that machine's away. The Go program,
/// which asks by UPnP alone, leaves the first port passed to the machine
/// (the third round of outside review, part R13, N-07 (a)).
pub fn map_ports(
    settings: &Settings,
    local_ip: Ipv4Addr,
    ports: &[u16],
) -> Result<Mapped, NotMapped> {
    let round = Round::default();
    let upnp = match upnp::map_ports(settings, local_ip, ports, &round) {
        Ok(granted) => {
            return Ok(Mapped {
                way: Way::Upnp,
                external_ip: granted.external_ip,
                renew_after: RENEW_INTERVAL,
                held: Held::Upnp {
                    control_url: granted.control_url,
                    service_type: granted.service_type,
                },
            });
        }
        Err(error) => error,
    };
    give_each_back(settings, local_ip, &round.take_granted());
    map_ports_by_fallback(settings, local_ip, ports, &round).map_err(|fallback| {
        give_each_back(settings, local_ip, &round.take_granted());
        NotMapped { upnp, fallback }
    })
}

/// How many times a request to give a mapping back is sent by PCP or
/// NAT-PMP, at the most, and how long an exchange over HTTP may take for
/// it. A program that is ending does not wait long for a router.
const TRIES_TO_GIVE_BACK: u32 = 2;
const HTTP_TIMEOUT_TO_GIVE_BACK: Duration = Duration::from_secs(2);

/// Asks the router to stop forwarding `ports`, the way it was asked to
/// forward them, and says whether it agreed for all of them. A router that
/// does not answer leaves the mapping to lapse by itself, within the hour
/// it was asked for.
///
/// The Go program never asks this: it trusts the router to let the hour
/// run out (`PORTING.md`, follow-up 19).
pub fn give_ports_back(
    settings: &Settings,
    local_ip: Ipv4Addr,
    ports: &[u16],
    held: &Held,
) -> bool {
    let settings = Settings {
        tries: settings.tries.min(TRIES_TO_GIVE_BACK),
        http_timeout: settings.http_timeout.min(HTTP_TIMEOUT_TO_GIVE_BACK),
        ..settings.clone()
    };
    match held {
        Held::Upnp {
            control_url,
            service_type,
        } => upnp::give_ports_back(&settings, control_url, service_type, ports),
        Held::Pcp { gateway, nonces } => {
            pcp::give_ports_back(&settings, *gateway, local_ip, ports, nonces)
        }
        Held::NatPmp { gateway } => natpmp::give_ports_back(&settings, *gateway, local_ip, ports),
    }
}

/// What the person at the screen is told. The sentences are the Go
/// program's, but for the last, which the Go program has no occasion for. Each is said once, when things change, and not at every
/// renewal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    /// The owner switched asking off (`CVN_DISABLE_UPNP`).
    Disabled,
    /// This machine has a public address: there is no router to ask.
    PublicAddress(Ipv4Addr),
    /// The router forwards the ports.
    Mapped { ports: String, external_ip: String },
    /// The router forwards the ports and is itself behind another
    /// translation, so other nodes still cannot call in.
    CarrierGradeNat { ports: String, external_ip: String },
    /// The router forwards nothing.
    Unavailable { ports: String, reason: String },
    /// The node is ending, and the router agreed to forward the ports no
    /// longer.
    GivenBack { ports: String },
}

impl fmt::Display for Said {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Said::Disabled => write!(
                f,
                "📡 [NAT] Automatic port mapping disabled (CVN_DISABLE_UPNP). Blocks still arrive through the outbound relay."
            ),
            Said::PublicAddress(ip) => write!(
                f,
                "📡 [NAT] This machine has a public address ({ip}); no router mapping needed."
            ),
            Said::Mapped { ports, external_ip } => write!(
                f,
                "✅ [NAT] Router mapped ports {ports} to this machine automatically (public IP {external_ip}). No manual port forwarding needed."
            ),
            Said::CarrierGradeNat { ports, external_ip } => write!(
                f,
                "⚠️ [NAT] Router mapped ports {ports}, but its own address ({external_ip}) is private: your ISP uses carrier-grade NAT, so peers still cannot connect in. Running in outbound relay mode."
            ),
            Said::Unavailable { ports, reason } => write!(
                f,
                "📡 [NAT] Automatic port mapping unavailable ({reason}). Running in outbound relay mode: you still receive blocks and can mine. Forward ports {ports} by hand if you want other nodes to sync from you."
            ),
            Said::GivenBack { ports } => write!(
                f,
                "📡 [NAT] The router was asked to close ports {ports} again, and did."
            ),
        }
    }
}

/// What a node knows of itself before it asks its router.
#[derive(Debug, Clone)]
pub struct Setup {
    /// The gossip port and the block-sync port, in that order.
    pub ports: [u16; 2],
    /// The node listens on one named address only: there is no router to
    /// ask.
    pub listens_on_one_address: bool,
    /// The node is to be reached from outside. A private node asks its
    /// router for nothing.
    pub asks_its_router: bool,
    /// The owner switched asking off.
    pub disabled: bool,
    /// The address this machine uses to reach the internet. With nothing
    /// here the system is asked.
    pub local_ip: Option<Ipv4Addr>,
}

impl Setup {
    /// The setup of a node with these two ports that is to be reached from
    /// outside, with asking switched off if `CVN_DISABLE_UPNP` is set to
    /// anything.
    pub fn of_a_public_node(gossip_port: u16, sync_port: u16) -> Self {
        Setup {
            ports: [gossip_port, sync_port],
            listens_on_one_address: false,
            asks_its_router: true,
            disabled: std::env::var_os("CVN_DISABLE_UPNP").is_some_and(|value| !value.is_empty()),
            local_ip: None,
        }
    }

    /// The two ports as the owner is shown them.
    pub fn ports_text(&self) -> String {
        format!("{}-{}", self.ports[0], self.ports[1])
    }
}

/// Keeps the node's ports forwarded for as long as it runs: asks the router,
/// asks again every twenty minutes while it grants them, and every thirty
/// while it does not.
///
/// `tell` is given what the owner is to be told, once each time things
/// change. `own_host` is given the router's outside address each time the
/// router grants the ports: it is this node's own address as others see it,
/// and a list of nodes may hand it back. `sleep` waits, and says whether to
/// go on; a node passes one that never says no.
pub fn keep_ports_mapped(
    settings: &Settings,
    setup: &Setup,
    tell: impl FnMut(Said),
    own_host: impl FnMut(&str),
    sleep: impl FnMut(Duration) -> bool,
) {
    let _ = keep(settings, setup, tell, own_host, sleep);
}

/// The same, and when `sleep` says not to go on, the router is asked to
/// forward the ports no longer, if it ever agreed to forward them. The
/// owner is told when the router agreed to that too. A node passes a
/// `sleep` that says no when the program is told to end.
///
/// A router is trusted by the Go program to let a mapping run out by
/// itself. One did not (`PORTING.md`, follow-up 19): the ports stayed
/// passed to the machine for hours after its node had stopped.
pub fn keep_ports_mapped_and_give_them_back(
    settings: &Settings,
    setup: &Setup,
    mut tell: impl FnMut(Said),
    own_host: impl FnMut(&str),
    sleep: impl FnMut(Duration) -> bool,
) {
    let Some((local_ip, held)) = keep(settings, setup, &mut tell, own_host, sleep) else {
        return;
    };
    if give_each_back(settings, local_ip, &each_port(&held, &setup.ports)) {
        tell(Said::GivenBack {
            ports: setup.ports_text(),
        });
    }
}

/// Keeps the ports forwarded until `sleep` says not to go on, and gives
/// what the last mapping the router agreed to is held by, with this
/// machine's address: nothing if the router never agreed to one.
fn keep(
    settings: &Settings,
    setup: &Setup,
    mut tell: impl FnMut(Said),
    mut own_host: impl FnMut(&str),
    mut sleep: impl FnMut(Duration) -> bool,
) -> Option<(Ipv4Addr, Held)> {
    if setup.listens_on_one_address || !setup.asks_its_router {
        return None;
    }
    if setup.disabled {
        tell(Said::Disabled);
        return None;
    }
    let local_ip = setup.local_ip.or_else(detect_local_ipv4)?;
    if !(settings.behind_nat)(IpAddr::V4(local_ip)) {
        tell(Said::PublicAddress(local_ip));
        return None;
    }
    let (mut said_success, mut said_failure) = (false, false);
    // What the newest mapping is held by. It is kept when a later asking
    // fails: the router may hold that mapping still.
    let mut held = None;
    loop {
        let wait = match map_ports(settings, local_ip, &setup.ports) {
            Ok(mapped) => {
                held = Some(mapped.held.clone());
                own_host(&mapped.external_ip);
                if !said_success {
                    (said_success, said_failure) = (true, false);
                    let ports = setup.ports_text();
                    let external_ip = mapped.external_ip.clone();
                    let router_is_behind_nat = external_ip
                        .parse::<IpAddr>()
                        .is_ok_and(|ip| (settings.behind_nat)(ip));
                    tell(if router_is_behind_nat {
                        Said::CarrierGradeNat { ports, external_ip }
                    } else {
                        Said::Mapped { ports, external_ip }
                    });
                }
                mapped.renew_after
            }
            Err(error) => {
                if !said_failure {
                    (said_failure, said_success) = (true, false);
                    tell(Said::Unavailable {
                        ports: setup.ports_text(),
                        reason: error.to_string(),
                    });
                }
                RETRY_INTERVAL
            }
        };
        if !sleep(wait) {
            return held.map(|held| (local_ip, held));
        }
    }
}
