use futures_util::StreamExt;
use socket2::{Domain, Protocol, Socket, Type};
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::UdpSocket;
use tokio::sync::{mpsc, watch};

use crate::client::GlideSendClient;
use crate::error::GlideSendError;
use crate::model::{MulticastAnnouncementDto, PeerDevice, RegisterDto};

pub const DEFAULT_MULTICAST_ADDR: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 167);
pub const DEFAULT_PORT: u16 = 53317;

#[derive(Debug, Clone)]
pub enum DiscoveryEvent {
    PeerDiscovered(PeerDevice),
}

pub struct DiscoveryService {
    socket: Arc<UdpSocket>,
    /// Sends announcements: `socket` itself, or a socket of its own when `socket` is bound to the
    /// group address (see [`DiscoveryService::bind`]).
    sender: Arc<UdpSocket>,
    multicast_target: SocketAddr,
    self_info: RegisterDto,
    /// The device's alias as it changes, when followed (see [`DiscoveryService::follow_alias`]).
    alias: Option<watch::Receiver<String>>,
    /// Whether this device announces itself and answers others' announcements (see
    /// [`DiscoveryService::announcing`]).
    announcing: bool,
}

impl DiscoveryService {
    /// Listens and announces on `multicast_port`. Every device listens on LocalSend's standard
    /// port ([`DEFAULT_PORT`]), whatever port its server uses, so pass that: the announcement
    /// carries the server's own port (`self_info.port`). A server port here goes unheard.
    ///
    /// Another app on this computer may hold the port without letting others share it: LocalSend
    /// on macOS binds it without `SO_REUSEPORT`, and BSD then refuses a second bind to the
    /// wildcard address. Binding the group address itself is still allowed there and receives
    /// the same announcements, so that is the fallback. A socket bound to a multicast address
    /// cannot be the source of a datagram, so announcements then go out from a socket of their
    /// own.
    pub fn bind(
        multicast_addr: Ipv4Addr,
        multicast_port: u16,
        self_info: RegisterDto,
    ) -> Result<Self, GlideSendError> {
        let mut socket = shared_udp_socket()?;
        let mut on_group_address = false;
        if let Err(err) = socket.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, multicast_port).into()) {
            if err.kind() != std::io::ErrorKind::AddrInUse {
                return Err(err.into());
            }
            socket = shared_udp_socket()?;
            socket.bind(&SocketAddrV4::new(multicast_addr, multicast_port).into())?;
            on_group_address = true;
        }

        let mut joined_any = false;
        if let Ok(ifaces) = if_addrs::get_if_addrs() {
            for iface in ifaces {
                if !iface.is_loopback() {
                    if let IpAddr::V4(v4) = iface.ip() {
                        if socket.join_multicast_v4(&multicast_addr, &v4).is_ok() {
                            joined_any = true;
                        }
                    }
                }
            }
        }
        if !joined_any {
            socket.join_multicast_v4(&multicast_addr, &Ipv4Addr::UNSPECIFIED)?;
        }

        let std_sock: std::net::UdpSocket = socket.into();
        let udp = Arc::new(UdpSocket::from_std(std_sock)?);
        let sender = if on_group_address {
            let own = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
            own.set_nonblocking(true)?;
            own.set_multicast_loop_v4(false)?;
            own.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0).into())?;
            Arc::new(UdpSocket::from_std(own.into())?)
        } else {
            udp.clone()
        };

        Ok(Self {
            socket: udp,
            sender,
            multicast_target: SocketAddr::V4(SocketAddrV4::new(multicast_addr, multicast_port)),
            self_info,
            alias: None,
            announcing: true,
        })
    }

    /// Whether to announce this device and answer others (the default). A device that is not
    /// receiving only listens: it still finds the devices it can send to, while they neither list
    /// it nor try to reach it.
    pub fn announcing(mut self, announcing: bool) -> Self {
        self.announcing = announcing;
        self
    }

    /// Announces this device by the alias `alias` holds at the time, and announces it at once
    /// when it changes, so other devices show a new name without waiting for the next round.
    pub fn follow_alias(mut self, alias: watch::Receiver<String>) -> Self {
        self.alias = Some(alias);
        self
    }

    /// What this device says about itself now.
    fn info(&self) -> RegisterDto {
        let mut info = self.self_info.clone();
        if let Some(alias) = &self.alias {
            let alias = alias.borrow().trim().to_string();
            if !alias.is_empty() {
                info.alias = alias;
            }
        }
        info
    }

    pub async fn send_announcement(&self, announce: bool) -> Result<(), GlideSendError> {
        let dto = MulticastAnnouncementDto::from_register(&self.info(), announce);
        let payload = serde_json::to_vec(&dto)?;
        let sent = self.sender.send_to(&payload, self.multicast_target).await;
        tracing::debug!(announce, ok = sent.is_ok(), "announcement sent to {}", self.multicast_target);
        sent?;
        Ok(())
    }

    pub async fn run_loop(self, event_tx: mpsc::UnboundedSender<DiscoveryEvent>, client: GlideSendClient) {
        // Send `announce: true` once at startup so existing LAN peers register back.
        if self.announcing {
            let _ = self.send_announcement(true).await;
        }

        // Also scan the local /24 once, for networks that drop multicast (hotspots, guest Wi-Fi).
        {
            let scan_client = client.clone();
            let scan_tx = event_tx.clone();
            let port = self.self_info.port;
            let own_fp = self.self_info.fingerprint.clone();
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(1)).await;
                let mut found = std::pin::pin!(scan_local_subnets(scan_client, port, own_fp));
                while let Some(peer) = found.next().await {
                    tracing::debug!("network scan found {:?} at {}", peer.alias, peer.ip);
                    if scan_tx.send(DiscoveryEvent::PeerDiscovered(peer)).is_err() {
                        break;
                    }
                }
            });
        }

        let mut buf = [0u8; 8192];
        // Periodic passive presence (`announce: false`) avoids triggering `/register` storms.
        let mut announce_tick = tokio::time::interval(Duration::from_secs(30));
        announce_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        // Consume the immediate t=0 tick since we just sent `announce: true` above.
        announce_tick.tick().await;
        let mut renames = self.alias.clone();
        // Who was answered and when, and how many answers are on their way (see `answer_due`).
        let mut answered: std::collections::HashMap<std::net::IpAddr, std::time::Instant> =
            std::collections::HashMap::new();
        let answering = Arc::new(std::sync::atomic::AtomicUsize::new(0));

        loop {
            tokio::select! {
                _ = announce_tick.tick(), if self.announcing => {
                    let _ = self.send_announcement(false).await;
                }
                renamed = async {
                    match renames.as_mut() {
                        Some(alias) => alias.changed().await.is_ok(),
                        None => std::future::pending().await,
                    }
                } => {
                    if renamed && self.announcing {
                        let _ = self.send_announcement(false).await;
                    } else if !renamed {
                        renames = None;
                    }
                }
                recv_res = self.socket.recv_from(&mut buf) => {
                    let Ok((len, src_addr)) = recv_res else {
                        continue;
                    };
                    let Ok(pkt) = serde_json::from_slice::<MulticastAnnouncementDto>(&buf[..len]) else {
                        continue;
                    };
                    if pkt.fingerprint.eq_ignore_ascii_case(&self.self_info.fingerprint) {
                        continue;
                    }
                    if !client.allows(pkt.protocol) {
                        continue;
                    }
                    let should_reply = pkt.wants_answer()
                        && self.announcing
                        && answer_due(&mut answered, &answering, src_addr.ip(), std::time::Instant::now());
                    let peer = pkt.into_peer(src_addr.ip());
                    tracing::debug!(answer = should_reply, "announcement from {:?} at {}", peer.alias, src_addr.ip());
                    let _ = event_tx.send(DiscoveryEvent::PeerDiscovered(peer.clone()));

                    if should_reply {
                        let self_reg = self.info();
                        let ss_client = client.clone();
                        let udp_sock = self.sender.clone();
                        let target = self.multicast_target;

                        // Spawn `/register` reply off the receive loop so slow/unreachable peers
                        // never stall UDP multicast packet processing.
                        let in_flight = answering.clone();
                        in_flight.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                        tokio::spawn(async move {
                            let sent_http =
                                ss_client.register_with(&peer, &self_reg, Duration::from_secs(2)).await;
                            in_flight.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
                            if !sent_http {
                                let fallback =
                                    MulticastAnnouncementDto::from_register(&self_reg, false);
                                if let Ok(fallback_bytes) = serde_json::to_vec(&fallback) {
                                    let _ = udp_sock.send_to(&fallback_bytes, target).await;
                                }
                            }
                        });
                    }
                }
            }
        }
    }
}

/// The shortest time between two answers to announcements from one address.
const ANSWER_EVERY: Duration = Duration::from_secs(30);
/// Answers to announcements on their way at once, at most.
const MAX_ANSWERING: usize = 8;

/// Whether an announcement from `ip` that asks for an answer gets one now. Each answer is a
/// TLS connection to the address and port the packet names, and a packet's source can be forged:
/// without a limit, a flood of forged announcements would make every GlideSend device on the
/// network connect to a host of the sender's choosing, again and again. A device still learns
/// of this one from its announcements every 30 s.
fn answer_due(
    answered: &mut std::collections::HashMap<std::net::IpAddr, std::time::Instant>,
    answering: &std::sync::atomic::AtomicUsize,
    ip: std::net::IpAddr,
    now: std::time::Instant,
) -> bool {
    if answering.load(std::sync::atomic::Ordering::Acquire) >= MAX_ANSWERING {
        return false;
    }
    if answered.get(&ip).is_some_and(|at| now.saturating_duration_since(*at) < ANSWER_EVERY) {
        return false;
    }
    if answered.len() >= 1024 {
        answered.retain(|_, at| now.saturating_duration_since(*at) < ANSWER_EVERY);
    }
    answered.insert(ip, now);
    true
}

/// A phone's mobile-data interface: Qualcomm's `rmnet*`, MediaTek's `ccmni*`, Unisoc's
/// `seth_lte*`, older `pdp*`, the IPv4-over-IPv6 ones (`v4-rmnet_data0`, `clat4`) and modems'
/// `wwan*`. No device on the local network is reached through one, so its address is neither
/// offered in links nor scanned (on a phone with Wi-Fi and mobile data both on, the mobile one
/// came first and was the address in the link's code).
pub fn is_mobile_data_interface(name: &str) -> bool {
    const PREFIXES: [&str; 7] = ["rmnet", "ccmni", "seth_lte", "pdp", "v4-", "clat", "wwan"];
    PREFIXES.iter().any(|prefix| name.starts_with(prefix))
}

/// This device's addresses on mobile data (see [`is_mobile_data_interface`]).
pub fn mobile_data_addresses() -> Vec<IpAddr> {
    if_addrs::get_if_addrs()
        .map(|ifaces| {
            ifaces.into_iter().filter(|i| is_mobile_data_interface(&i.name)).map(|i| i.ip()).collect()
        })
        .unwrap_or_default()
}

/// Returns all local non-loopback IPv4 addresses for LAN reachability and Web Share URLs
/// (not mobile data's).
pub fn local_ipv4_addresses() -> Vec<Ipv4Addr> {
    let mut out = Vec::new();
    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        for iface in ifaces {
            if !iface.is_loopback() && !is_mobile_data_interface(&iface.name) {
                if let IpAddr::V4(ip) = iface.ip() {
                    if !out.contains(&ip) {
                        out.push(ip);
                    }
                }
            }
        }
    }
    out
}

/// This device's IPv4 networks, as address and mask, on the interfaces
/// [`local_ipv4_addresses`] lists. None means no local network at all (Wi-Fi off or lost): no
/// device can be reached then.
pub fn local_ipv4_networks() -> Vec<(Ipv4Addr, Ipv4Addr)> {
    let mut out = Vec::new();
    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        for iface in ifaces {
            if iface.is_loopback() || is_mobile_data_interface(&iface.name) {
                continue;
            }
            if let if_addrs::IfAddr::V4(v4) = &iface.addr {
                if !out.contains(&(v4.ip, v4.netmask)) {
                    out.push((v4.ip, v4.netmask));
                }
            }
        }
    }
    out
}

/// Hosts probed at the same time during a subnet scan.
const SCAN_PARALLELISM: usize = 64;
/// Per-host timeout during a subnet scan.
const SCAN_TIMEOUT: Duration = Duration::from_millis(800);
/// Never scan more than this many addresses (four /24 networks).
const SCAN_MAX_HOSTS: usize = 1016;

/// Finds LocalSend devices by asking every address of this machine's local IPv4 /24 networks
/// for `/api/localsend/v2/info` on the standard port 53317 (and on `port` too, if different).
/// This is the fallback for networks that block multicast (many phone hotspots and guest
/// Wi-Fi networks). Devices are yielded as soon as they answer; the whole scan takes a few
/// seconds.
/// A UDP socket other sockets may bind the same port next to (LocalSend and GlideSend apps on
/// one computer all listen on the standard port).
fn shared_udp_socket() -> Result<Socket, GlideSendError> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    socket.set_reuse_address(true)?;
    #[cfg(unix)]
    let _ = socket.set_reuse_port(true);
    socket.set_nonblocking(true)?;
    socket.set_multicast_loop_v4(false)?;
    Ok(socket)
}

pub fn scan_local_subnets(
    client: GlideSendClient,
    port: u16,
    self_fingerprint: String,
) -> impl futures_util::Stream<Item = PeerDevice> + Send + 'static {
    let mut own: HashSet<Ipv4Addr> = HashSet::new();
    let mut per_net: Vec<Vec<Ipv4Addr>> = Vec::new();
    let mut seen: HashSet<Ipv4Addr> = HashSet::new();
    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        for iface in ifaces {
            if iface.is_loopback() || is_mobile_data_interface(&iface.name) {
                continue;
            }
            let IpAddr::V4(ip) = iface.ip() else { continue };
            if ip.is_link_local() {
                continue;
            }
            own.insert(ip);
            let base = u32::from(ip) & 0xFFFF_FF00;
            let hosts: Vec<Ipv4Addr> =
                (1..255u32).map(|h| Ipv4Addr::from(base | h)).filter(|c| seen.insert(*c)).collect();
            per_net.push(hosts);
        }
    }
    // Interleave the networks so a busy or dead one does not delay the others.
    let mut targets: Vec<Ipv4Addr> = Vec::new();
    let longest = per_net.iter().map(Vec::len).max().unwrap_or(0);
    for i in 0..longest {
        for net in &per_net {
            if let Some(ip) = net.get(i) {
                if !own.contains(ip) {
                    targets.push(*ip);
                }
            }
        }
    }
    targets.truncate(SCAN_MAX_HOSTS);

    let mut ports = vec![DEFAULT_PORT];
    if port != DEFAULT_PORT {
        ports.push(port);
    }
    let probes: Vec<(Ipv4Addr, u16)> =
        targets.iter().flat_map(|ip| ports.iter().map(move |p| (*ip, *p))).collect();

    futures_util::stream::iter(probes)
        .map(move |(ip, p)| {
            let client = client.clone();
            async move { client.probe(IpAddr::V4(ip), p, SCAN_TIMEOUT).await }
        })
        .buffer_unordered(SCAN_PARALLELISM)
        .filter_map(move |found| {
            let own_fp = self_fingerprint.clone();
            async move { found.filter(|peer| !peer.fingerprint.eq_ignore_ascii_case(&own_fp)) }
        })
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use crate::model::ProtocolType;

    fn self_info() -> RegisterDto {
        RegisterDto {
            alias: "Discovery test".into(),
            version: crate::model::PROTOCOL_VERSION.into(),
            device_model: None,
            device_type: None,
            fingerprint: "discovery-test".into(),
            port: 53352,
            protocol: ProtocolType::Https,
            download: false,
        }
    }

    /// LocalSend on macOS holds the standard port without `SO_REUSEPORT` (found on the user's Mac,
    /// where it left the CLI and the Mac app without discovery). Discovery must still start next
    /// to such a socket. (That it hears the group there was checked on the LAN with a tablet.)
    #[tokio::test]
    async fn starts_next_to_an_app_that_does_not_share_the_port() {
        let holder = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)).unwrap();
        holder.set_reuse_address(true).unwrap();
        holder.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0).into()).unwrap();
        let port = holder.local_addr().unwrap().as_socket().unwrap().port();

        let wildcard = shared_udp_socket().unwrap();
        assert!(
            wildcard.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port).into()).is_err(),
            "the test needs a port a second wildcard bind is refused on"
        );

        let service = DiscoveryService::bind(DEFAULT_MULTICAST_ADDR, port, self_info());
        let service = service.expect("discovery starts next to the holder");
        assert_eq!(service.socket.local_addr().unwrap(), SocketAddr::from((DEFAULT_MULTICAST_ADDR, port)));
        assert_ne!(service.sender.local_addr().unwrap().port(), port, "announcements use their own socket");
    }

    /// A device renamed while receiving was still announced by its old name, so the others kept
    /// showing it: announcements follow the alias.
    #[tokio::test]
    async fn announcements_carry_a_new_alias() {
        let (rename, alias) = watch::channel("Tab S11".to_string());
        let service =
            DiscoveryService::bind(DEFAULT_MULTICAST_ADDR, 0, self_info()).unwrap().follow_alias(alias);
        assert_eq!(service.info().alias, "Tab S11");
        rename.send_replace("Living room".into());
        assert_eq!(service.info().alias, "Living room");
        assert_eq!(service.info().fingerprint, "discovery-test", "only the name changes");
        rename.send_replace("  ".into());
        assert_eq!(service.info().alias, "Discovery test", "a blank name is not announced");
    }
}

#[cfg(test)]
mod interface_tests {
    use super::{is_mobile_data_interface, local_ipv4_addresses, local_ipv4_networks};

    /// The networks checked when the Wi-Fi changes are those of the addresses offered to others.
    #[test]
    fn the_networks_are_the_addresses_with_their_masks() {
        let mut addresses = local_ipv4_addresses();
        let mut networks: Vec<_> = local_ipv4_networks().into_iter().map(|(ip, _)| ip).collect();
        addresses.sort();
        networks.sort();
        networks.dedup();
        assert_eq!(addresses, networks);
    }

    /// Names seen on phones: the S24 Ultra's mobile data was `rmnet_data1`, its Wi-Fi `wlan0`.
    #[test]
    fn mobile_data_is_told_apart_from_the_local_network() {
        for name in
            ["rmnet_data1", "rmnet0", "ccmni0", "seth_lte0", "pdp0", "v4-rmnet_data0", "clat4", "wwan0"]
        {
            assert!(is_mobile_data_interface(name), "{name}");
        }
        for name in ["wlan0", "wlan1", "p2p-wlan0-0", "swlan0", "ap0", "eth0", "en0", "bridge100", "rndis0"] {
            assert!(!is_mobile_data_interface(name), "{name}");
        }
    }
}

#[cfg(test)]
mod answer_tests {
    use super::*;

    #[test]
    fn announcements_are_answered_once_in_a_while_per_address() {
        let mut answered = std::collections::HashMap::new();
        let answering = std::sync::atomic::AtomicUsize::new(0);
        let now = std::time::Instant::now();
        let a: std::net::IpAddr = "192.168.1.5".parse().unwrap();
        let b: std::net::IpAddr = "192.168.1.6".parse().unwrap();
        assert!(answer_due(&mut answered, &answering, a, now));
        assert!(!answer_due(&mut answered, &answering, a, now + Duration::from_secs(5)));
        assert!(answer_due(&mut answered, &answering, b, now));
        assert!(answer_due(&mut answered, &answering, a, now + ANSWER_EVERY));
        answering.store(MAX_ANSWERING, std::sync::atomic::Ordering::Release);
        let c: std::net::IpAddr = "192.168.1.7".parse().unwrap();
        assert!(!answer_due(&mut answered, &answering, c, now), "too many answers on their way");
    }
}
