mod platform;
mod state;
mod ui;

use dioxus::prelude::*;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::mpsc;

use crate::platform::{
    init_platform_queue_channel, load_persisted_alias, resolve_private_config_dir,
    set_transfer_service_active,
};
use crate::state::{AppState, PendingPrompt, TransferItemProgress};
use crate::ui::AppShell;
use glidesend_core::discovery::local_ipv4_addresses;
use glidesend_core::model::PROTOCOL_VERSION;
use glidesend_core::{
    load_or_create_tls_identity, DeviceType, DiscoveryEvent, DiscoveryService, ProtocolType,
    RegisterDto, ServerConfig, ServerEvent, GlideSendClient, GlideSendServer,
    DEFAULT_MULTICAST_ADDR, DEFAULT_PORT,
};

const MAIN_CSS: Asset = asset!("/assets/main.css");

fn main() {
    let _ = tracing_subscriber::fmt().with_env_filter("info").try_init();
    dioxus::launch(App);
}

#[component]
fn App() -> Element {
    let mut app_state = use_signal(bootstrap_initial_state);

    use_future(move || async move {
        let mut android_rx = init_platform_queue_channel();
        let (cfg_dir, self_info, dest_dir, pin, tuning) = {
            let st = app_state.peek();
            (
                st.config_dir.clone(),
                st.self_info.clone(),
                st.destination_dir.clone(),
                st.receive_pin.clone(),
                st.tuning.clone(),
            )
        };

        let Ok(identity) = load_or_create_tls_identity(&cfg_dir) else {
            return;
        };
        let mut updated_info = self_info;
        updated_info.fingerprint = identity.fingerprint.clone();
        {
            let mut st = app_state.write();
            st.self_info = updated_info.clone();
            st.tls_identity = Some(identity.clone());
        }

        let (srv_tx, mut srv_rx) = mpsc::unbounded_channel();
        let bind_addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), updated_info.port);
        let server = GlideSendServer::new(
            ServerConfig {
                bind_addr,
                destination_dir: dest_dir,
                self_info: updated_info.clone(),
                pin,
                auto_accept: false,
                tuning: tuning.clone(),
                tls_identity: Some(identity.clone()),
                session_idle_timeout: Duration::from_secs(60),
            },
            srv_tx,
        );
        app_state.write().server_handle = Some(server.clone());

        let srv_runner = server.clone();
        tokio::spawn(async move {
            let _ = srv_runner.serve().await;
        });

        let disc_bind =
            DiscoveryService::bind(DEFAULT_MULTICAST_ADDR, updated_info.port, updated_info);
        if let (Ok(disc), Ok(client)) = (disc_bind, GlideSendClient::new(tuning, Some(identity))) {
            let (disc_tx, mut disc_rx) = mpsc::unbounded_channel();
            tokio::spawn(async move {
                disc.run_loop(disc_tx, client).await;
            });
            spawn(async move {
                while let Some(DiscoveryEvent::PeerDiscovered(peer)) = disc_rx.recv().await {
                    app_state.write().peers.insert(peer.fingerprint.clone(), peer);
                }
            });
        }

        spawn(async move {
            while let Some(qf) = android_rx.recv().await {
                let mut st = app_state.write();
                st.queue.push(qf);
                st.tab = crate::state::ActiveTab::Send;
            }
        });

        while let Some(ev) = srv_rx.recv().await {
            let mut st = app_state.write();
            match ev {
                ServerEvent::PeerRegistered(peer) => {
                    st.peers.insert(peer.fingerprint.clone(), peer);
                }
                ServerEvent::IncomingTransferRequest {
                    session_id,
                    peer,
                    files,
                    decision_tx,
                } => {
                    st.pending_prompt = Some(PendingPrompt {
                        session_id,
                        peer_alias: peer.alias,
                        files,
                        decision_tx: Some(decision_tx),
                    });
                }
                ServerEvent::FileProgress {
                    file_id,
                    file_name,
                    received_bytes,
                    total_bytes,
                    ..
                } => {
                    st.progress.insert(
                        file_id,
                        TransferItemProgress {
                            file_name,
                            transferred_bytes: received_bytes,
                            total_bytes,
                            finished: false,
                        },
                    );
                }
                ServerEvent::FileCompleted { file_id, saved_path, .. } => {
                    if let Some(item) = st.progress.get_mut(&file_id) {
                        item.transferred_bytes = item.total_bytes;
                        item.finished = true;
                    }
                    let all_done = st.progress.values().all(|p| p.finished);
                    if all_done {
                        set_transfer_service_active(false);
                    }
                    st.status_banner = Some(format!("Saved: {}", saved_path.display()));
                }
                ServerEvent::SessionCancelled { .. } => {
                    st.pending_prompt = None;
                    set_transfer_service_active(false);
                }
            }
        }
    });

    rsx! {
        document::Stylesheet { href: MAIN_CSS }
        AppShell { app_state }
    }
}

fn bootstrap_initial_state() -> AppState {
    let is_mobile = cfg!(target_os = "android") || cfg!(target_os = "ios");
    let cfg_dir = resolve_private_config_dir();
    let alias = load_persisted_alias(&cfg_dir)
        .unwrap_or_else(|| format!("GlideSend-{}", std::env::consts::OS));
    let ips: Vec<String> =
        local_ipv4_addresses().into_iter().map(|ip| ip.to_string()).collect();
    let dest_dir = dirs::download_dir().unwrap_or_else(|| {
        if cfg!(target_os = "android") {
            let public_dl = PathBuf::from("/storage/emulated/0/Download/GlideSend");
            if std::fs::create_dir_all(&public_dl).is_ok() {
                public_dl
            } else {
                cfg_dir.join("downloads")
            }
        } else {
            PathBuf::from("./downloads")
        }
    });

    let self_info = RegisterDto {
        alias,
        version: PROTOCOL_VERSION.to_string(),
        device_model: Some(std::env::consts::OS.to_string()),
        device_type: Some(if is_mobile { DeviceType::Mobile } else { DeviceType::Desktop }),
        fingerprint: "initializing".to_string(),
        port: DEFAULT_PORT,
        protocol: ProtocolType::Https,
        download: false,
    };

    AppState::new(cfg_dir, self_info, ips, dest_dir)
}
