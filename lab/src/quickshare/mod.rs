//! Quick Share (Google's and Samsung's are one protocol) over the local network.
//!
//! What works without Google's own software: both devices on the same network. A phone finds
//! this computer by itself. This computer finds a phone only while the phone shows itself:
//! Samsung phones do that after scanning a code ([`endpoint::QrCode`]).

mod crypto;
pub mod endpoint;
mod link;
mod receive;
mod send;
mod wire;

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;

use mdns_sd::{ResolvedService, ServiceDaemon, ServiceEvent, ServiceInfo};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

use crate::event::Events;
use endpoint::EndpointInfo;
pub use send::{send, Job, What};
use wire::*;

fn accepted() -> OfflineV1 {
    let os = match std::env::consts::OS {
        "windows" => 3,
        "macos" => 4,
        _ => 100,
    };
    let response =
        ConnectionResponse { status: Some(0), response: Some(1), os_info: Some(OsInfo { kind: Some(os) }) };
    OfflineV1 { connection_response: Some(response), ..link::offline(CONNECTION_RESPONSE) }
}

/// Without a Google account behind it, this part is random; phones take that.
fn paired_key_encryption(qr: Option<Vec<u8>>) -> FrameV1 {
    let paired = PairedKeyEncryption {
        signed_data: Some(crypto::random::<72>().to_vec()),
        secret_id_hash: Some(crypto::random::<6>().to_vec()),
        qr_code_handshake_data: qr,
    };
    FrameV1 { kind: Some(PAIRED_KEY_ENCRYPTION), paired_key_encryption: Some(paired), ..Default::default() }
}

fn paired_key_result() -> FrameV1 {
    let result = PairedKeyResult { status: Some(3) };
    FrameV1 { kind: Some(PAIRED_KEY_RESULT), paired_key_result: Some(result), ..Default::default() }
}

/// Waits for phones on `listener`, each connection on its own.
pub async fn serve(listener: TcpListener, dir: PathBuf, events: Events, stop: CancellationToken) {
    loop {
        let stream = tokio::select! {
            accepted = listener.accept() => accepted,
            () = stop.cancelled() => return,
        };
        match stream {
            Ok((stream, from)) => {
                tracing::info!("Quick Share: connection from {from}");
                tokio::spawn(receive::receive(stream, dir.clone(), events.clone(), stop.clone()));
            }
            Err(e) => {
                tracing::warn!("Quick Share: {e}");
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            }
        }
    }
}

/// Shows this computer in the share menu of phones on the network. The name disappears with
/// `unregister` on the service's full name, which this returns.
pub fn announce(mdns: &ServiceDaemon, id: &str, info: &EndpointInfo, port: u16) -> Result<String, String> {
    let host = format!("glidelab-{}.local.", id.to_lowercase());
    let service = ServiceInfo::new(
        endpoint::SERVICE,
        &endpoint::instance(id),
        &host,
        (),
        port,
        &[("n", info.to_text())][..],
    )
    .map_err(|e| e.to_string())?
    .enable_addr_auto();
    let name = service.get_fullname().to_string();
    mdns.register(service).map_err(|e| e.to_string())?;
    Ok(name)
}

/// A device that shows itself for Quick Share.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub id: String,
    pub info: EndpointInfo,
    pub addresses: Vec<SocketAddr>,
}

#[derive(Debug)]
pub enum Seen {
    Here(Found),
    Gone(String),
}

fn found(service: &ResolvedService) -> Option<Found> {
    let instance = service.fullname.strip_suffix(endpoint::SERVICE)?.trim_end_matches('.');
    let id = endpoint::id_of(instance)?;
    let info = EndpointInfo::from_text(service.txt_properties.get_property_val_str("n")?)?;
    // IPv4 first: a link-local IPv6 address needs its interface named.
    let mut ips: Vec<IpAddr> = service.addresses.iter().map(|a| a.to_ip_addr()).collect();
    ips.retain(|ip| !matches!(ip, IpAddr::V6(v6) if v6.is_unicast_link_local()));
    ips.sort_by_key(|ip| (ip.is_ipv6(), *ip == IpAddr::V4(Ipv4Addr::LOCALHOST)));
    let addresses = ips.into_iter().map(|ip| SocketAddr::new(ip, service.port)).collect::<Vec<_>>();
    (!addresses.is_empty()).then_some(Found { id, info, addresses })
}

/// Tells `seen` about every device that shows itself, until `stop`.
pub async fn browse(mdns: ServiceDaemon, stop: CancellationToken, mut seen: impl FnMut(Seen)) {
    let events = match mdns.browse(endpoint::SERVICE) {
        Ok(events) => events,
        Err(e) => return tracing::warn!("Quick Share: cannot look for devices: {e}"),
    };
    loop {
        let event = tokio::select! {
            event = events.recv_async() => event,
            () = stop.cancelled() => return,
        };
        match event {
            Ok(ServiceEvent::ServiceResolved(service)) => {
                if let Some(found) = found(&service) {
                    seen(Seen::Here(found));
                }
            }
            Ok(ServiceEvent::ServiceRemoved(_, name)) => {
                let instance = name.strip_suffix(endpoint::SERVICE).unwrap_or(&name).trim_end_matches('.');
                if let Some(id) = endpoint::id_of(instance) {
                    seen(Seen::Gone(id));
                }
            }
            Ok(_) => {}
            Err(_) => return,
        }
    }
}
