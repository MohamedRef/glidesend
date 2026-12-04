use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use tokio::sync::oneshot;

use glidesend_core::{
    ChecksumMode, FileDto, IncomingSessionDecision, PeerDevice, ProtocolType, QueuedFile,
    RegisterDto, GlideSendServer, TlsIdentity, TransferTuningConfig,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Receive,
    Send,
    WebShare,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiLang {
    Ar,
    En,
}

pub struct PendingPrompt {
    pub session_id: String,
    pub peer_alias: String,
    pub files: Vec<FileDto>,
    pub decision_tx: Option<oneshot::Sender<IncomingSessionDecision>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferItemProgress {
    pub file_name: String,
    pub transferred_bytes: u64,
    pub total_bytes: u64,
    pub finished: bool,
}

pub struct AppState {
    pub tab: ActiveTab,
    pub lang: UiLang,
    pub config_dir: PathBuf,
    pub self_info: RegisterDto,
    pub tls_identity: Option<TlsIdentity>,
    pub local_ips: Vec<String>,
    pub destination_dir: PathBuf,
    pub receive_pin: Option<String>,
    pub auto_accept: bool,
    pub tuning: TransferTuningConfig,
    pub peers: HashMap<String, PeerDevice>,
    pub queue: Vec<QueuedFile>,
    pub web_share_active: bool,
    pub pending_prompt: Option<PendingPrompt>,
    pub pin_retry_peer: Option<PeerDevice>,
    pub progress: HashMap<String, TransferItemProgress>,
    pub status_banner: Option<String>,
    /// True while a manual network scan is running.
    pub scanning: bool,
    pub active_cancel: Option<Arc<AtomicBool>>,
    pub server_handle: Option<GlideSendServer>,
}

impl AppState {
    pub fn new(
        config_dir: PathBuf,
        self_info: RegisterDto,
        local_ips: Vec<String>,
        destination_dir: PathBuf,
    ) -> Self {
        Self {
            tab: ActiveTab::Send,
            lang: UiLang::Ar,
            config_dir,
            self_info,
            tls_identity: None,
            local_ips,
            destination_dir,
            receive_pin: None,
            auto_accept: false,
            tuning: TransferTuningConfig::default(),
            peers: HashMap::new(),
            queue: Vec::new(),
            web_share_active: false,
            pending_prompt: None,
            pin_retry_peer: None,
            progress: HashMap::new(),
            status_banner: None,
            scanning: false,
            active_cancel: None,
            server_handle: None,
        }
    }

    pub fn is_checksum_enabled(&self) -> bool {
        self.tuning.checksum_mode == ChecksumMode::VerifyIntegrity
    }

    pub fn is_https(&self) -> bool {
        self.self_info.protocol == ProtocolType::Https
    }
}
