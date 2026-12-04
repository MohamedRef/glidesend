use bytes::Bytes;
use futures_util::stream::{self, StreamExt, TryStreamExt};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use reqwest::redirect::Policy;
use reqwest::{Body, Client, StatusCode};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc;

use crate::crypto::{
    build_rustls_client_config, compute_source_sha256, constant_time_hex_eq,
    ensure_rustls_crypto_provider, PinnedServerCertVerifier, TlsIdentity,
};
use crate::error::GlideSendError;
use crate::model::{
    ChecksumMode, FileDto, InfoResponseDto, PeerDevice, PrepareUploadRequestDto,
    PrepareUploadResponseDto, ProtocolType, QueuedFile, RegisterDto, TransferTuningConfig,
};

const MAX_UPLOAD_ATTEMPTS: usize = 3;
/// Hard cap on parallel uploads. Upstream LocalSend accepts at most 8 connections per IP,
/// so 6 leaves room for the control requests (prepare-upload, cancel).
pub const MAX_PARALLEL_UPLOADS: usize = 6;
/// Files at least this big count as "large": at most two of them upload at the same time,
/// while small files (latency-bound on Wi-Fi) fill all parallel slots.
pub const LARGE_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// Chunks read ahead from disk per upload.
const READ_AHEAD_CHUNKS: usize = 4;

#[derive(Debug, Clone)]
pub enum UploadProgressEvent {
    PreparingHashes { completed_files: usize, total_files: usize },
    WaitingForReceiverApproval,
    FileStarted { file_id: String, file_name: String, total_bytes: u64 },
    FileProgress { file_id: String, sent_bytes: u64, total_bytes: u64 },
    FileFinished { file_id: String },
    SessionFinished,
}

#[derive(Clone)]
pub struct GlideSendClient {
    plain_http: Client,
    identity: Option<TlsIdentity>,
    pinned_cache: Arc<Mutex<HashMap<String, Client>>>,
    /// Unpinned mTLS client shared by discovery probes (built on first use).
    probe_https: Arc<Mutex<Option<Client>>>,
    tuning: TransferTuningConfig,
}

impl GlideSendClient {
    pub fn new(
        tuning: TransferTuningConfig,
        identity: Option<TlsIdentity>,
    ) -> Result<Self, GlideSendError> {
        ensure_rustls_crypto_provider();
        let plain_http = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .tcp_nodelay(tuning.tcp_nodelay)
            .connect_timeout(Duration::from_secs(10))
            .build()?;

        Ok(Self {
            plain_http,
            identity,
            pinned_cache: Arc::new(Mutex::new(HashMap::new())),
            probe_https: Arc::new(Mutex::new(None)),
            tuning,
        })
    }

    /// Returns an HTTP/1.1 `reqwest::Client` configured for `peer`:
    /// - In HTTP mode: plain client with `no_proxy`, `Policy::none()`, and `TCP_NODELAY`.
    /// - In HTTPS mode: mTLS client presenting our `TlsIdentity` and pinning `peer.fingerprint`.
    pub fn http_for(&self, peer: &PeerDevice) -> Result<Client, GlideSendError> {
        if peer.protocol == ProtocolType::Http {
            return Ok(self.plain_http.clone());
        }

        let id = self.identity.as_ref().ok_or_else(|| {
            GlideSendError::Protocol("HTTPS peer requires a client TlsIdentity".to_string())
        })?;

        let fp_trimmed = peer.fingerprint.trim();
        if fp_trimmed.is_empty() {
            let (verifier, _) = PinnedServerCertVerifier::unpinned_recording();
            return self.build_https_client(id, Arc::new(verifier));
        }

        let key = fp_trimmed.to_ascii_uppercase();
        if let Ok(guard) = self.pinned_cache.lock() {
            if let Some(existing) = guard.get(&key) {
                return Ok(existing.clone());
            }
        }

        let verifier = Arc::new(PinnedServerCertVerifier::pinned(key.clone()));
        let client = self.build_https_client(id, verifier)?;
        if let Ok(mut guard) = self.pinned_cache.lock() {
            guard.insert(key, client.clone());
        }
        Ok(client)
    }

    fn build_https_client(
        &self,
        identity: &TlsIdentity,
        verifier: Arc<PinnedServerCertVerifier>,
    ) -> Result<Client, GlideSendError> {
        let tls_cfg = build_rustls_client_config(identity, verifier)?;
        let client = Client::builder()
            .no_proxy()
            .redirect(Policy::none())
            .tcp_nodelay(self.tuning.tcp_nodelay)
            .connect_timeout(Duration::from_secs(10))
            .use_preconfigured_tls(tls_cfg)
            .build()?;
        Ok(client)
    }

    /// Asks `ip:port` for its LocalSend `/info` (HTTPS first, then plain HTTP) and returns the
    /// device if one answers within `timeout`. Used by the subnet scan when multicast is blocked.
    ///
    /// The fingerprint is taken from the answer without pinning; `send_files` later pins the
    /// connection to it, so a device that lies about its fingerprint cannot receive files.
    pub async fn probe(&self, ip: IpAddr, port: u16, timeout: Duration) -> Option<PeerDevice> {
        let host = match ip {
            IpAddr::V4(v4) => v4.to_string(),
            IpAddr::V6(v6) => format!("[{v6}]"),
        };
        let path = "/api/localsend/v2/info";

        if let Some(https) = self.probe_https_client() {
            match https.get(format!("https://{host}:{port}{path}")).timeout(timeout).send().await {
                Ok(resp) => return Self::peer_from_info(resp, ip, port, ProtocolType::Https).await,
                // No host there at all: don't wait a second time for plain HTTP.
                Err(e) if e.is_timeout() => return None,
                // Refused, or listening without TLS (reqwest reports both as connect errors):
                // a refused port fails again instantly, so just try plain HTTP.
                Err(_) => {}
            }
        }
        let resp = self
            .plain_http
            .get(format!("http://{host}:{port}{path}"))
            .timeout(timeout)
            .send()
            .await
            .ok()?;
        Self::peer_from_info(resp, ip, port, ProtocolType::Http).await
    }

    fn probe_https_client(&self) -> Option<Client> {
        let id = self.identity.as_ref()?;
        let mut guard = self.probe_https.lock().ok()?;
        if guard.is_none() {
            let (verifier, _) = PinnedServerCertVerifier::unpinned_recording();
            *guard = self.build_https_client(id, Arc::new(verifier)).ok();
        }
        guard.clone()
    }

    async fn peer_from_info(
        resp: reqwest::Response,
        ip: IpAddr,
        port: u16,
        protocol: ProtocolType,
    ) -> Option<PeerDevice> {
        if !resp.status().is_success() {
            return None;
        }
        let info: InfoResponseDto = resp.json().await.ok()?;
        Some(PeerDevice {
            alias: info.alias,
            version: info.version,
            device_model: info.device_model,
            device_type: info.device_type,
            fingerprint: info.fingerprint,
            ip,
            port,
            protocol,
            download: info.download,
        })
    }

    /// Resolves and verifies a peer's TLS fingerprint via `GET /api/localsend/v2/info` when
    /// sending directly by IP (`peer.fingerprint` initially empty).
    async fn resolve_peer_for_transfer(
        &self,
        peer: &PeerDevice,
    ) -> Result<PeerDevice, GlideSendError> {
        if peer.protocol == ProtocolType::Http || !peer.fingerprint.trim().is_empty() {
            return Ok(peer.clone());
        }

        let id = self.identity.as_ref().ok_or_else(|| {
            GlideSendError::Protocol("HTTPS send requires a client TlsIdentity".to_string())
        })?;

        let (verifier, observed_slot) = PinnedServerCertVerifier::unpinned_recording();
        let probe_client = self.build_https_client(id, Arc::new(verifier))?;
        let info_url = format!("{}/api/localsend/v2/info", peer.base_url());
        let resp = probe_client.get(&info_url).timeout(Duration::from_secs(10)).send().await?;
        if !resp.status().is_success() {
            return Err(GlideSendError::Protocol(format!(
                "GET /info failed with HTTP {}",
                resp.status()
            )));
        }
        let info: InfoResponseDto = resp.json().await?;
        let presented_fp = observed_slot
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| GlideSendError::Protocol("No TLS peer certificate observed".into()))?;

        if !info.fingerprint.trim().is_empty()
            && !constant_time_hex_eq(&info.fingerprint, &presented_fp)
        {
            return Err(GlideSendError::Protocol(
                "Peer /info fingerprint does not match presented TLS certificate".to_string(),
            ));
        }

        let mut resolved = peer.clone();
        resolved.fingerprint = presented_fp;
        Ok(resolved)
    }

    /// Sends `files` to `peer` using zero-copy streaming (`Path` or `AndroidFd`) with mTLS and
    /// server certificate fingerprint pinning.
    pub async fn send_files(
        &self,
        self_info: &RegisterDto,
        peer: &PeerDevice,
        mut files: Vec<QueuedFile>,
        pin: Option<&str>,
        cancel_flag: Arc<AtomicBool>,
        progress_tx: Option<mpsc::UnboundedSender<UploadProgressEvent>>,
    ) -> Result<(), GlideSendError> {
        if files.is_empty() {
            return Ok(());
        }

        let resolved_peer = self.resolve_peer_for_transfer(peer).await?;
        let peer_http = self.http_for(&resolved_peer)?;

        if self.tuning.checksum_mode == ChecksumMode::VerifyIntegrity {
            // Hash files in parallel (one per CPU core) instead of one after another.
            let total = files.len();
            let workers = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(2);
            let chunk = self.tuning.io_chunk_bytes;
            let mut done = 0usize;
            let mut hashes = stream::iter(files.iter().enumerate().filter(|(_, qf)| qf.sha256.is_none()))
                .map(|(idx, qf)| {
                    let source = qf.source.clone();
                    async move { compute_source_sha256(&source, chunk).await.map(|h| (idx, h)) }
                })
                .buffer_unordered(workers);
            let mut results = Vec::new();
            while let Some(res) = hashes.next().await {
                if cancel_flag.load(Ordering::Relaxed) {
                    return Err(GlideSendError::Cancelled);
                }
                results.push(res?);
                done += 1;
                if let Some(tx) = &progress_tx {
                    let _ = tx.send(UploadProgressEvent::PreparingHashes {
                        completed_files: done,
                        total_files: total,
                    });
                }
            }
            drop(hashes);
            for (idx, hash) in results {
                files[idx].sha256 = Some(hash);
            }
        }

        let dto_map: HashMap<String, FileDto> =
            files.iter().map(|qf| (qf.id.clone(), qf.to_dto())).collect();

        if let Some(tx) = &progress_tx {
            let _ = tx.send(UploadProgressEvent::WaitingForReceiverApproval);
        }

        let mut prep_url = format!("{}/api/localsend/v2/prepare-upload", resolved_peer.base_url());
        if let Some(pin_code) = pin {
            let enc_pin = utf8_percent_encode(pin_code, NON_ALPHANUMERIC);
            prep_url.push_str(&format!("?pin={enc_pin}"));
        }

        let prep_resp = peer_http
            .post(&prep_url)
            .json(&PrepareUploadRequestDto { info: self_info.clone(), files: dto_map })
            .send()
            .await?;

        match prep_resp.status() {
            StatusCode::NO_CONTENT => {
                if let Some(tx) = &progress_tx {
                    let _ = tx.send(UploadProgressEvent::SessionFinished);
                }
                return Ok(());
            }
            StatusCode::UNAUTHORIZED => return Err(GlideSendError::PinRequired),
            StatusCode::FORBIDDEN => return Err(GlideSendError::Rejected),
            StatusCode::CONFLICT => return Err(GlideSendError::SessionBusy),
            StatusCode::TOO_MANY_REQUESTS => return Err(GlideSendError::TooManyPinAttempts),
            StatusCode::INSUFFICIENT_STORAGE => return Err(GlideSendError::InsufficientStorage),
            s if !s.is_success() => {
                return Err(GlideSendError::Protocol(format!(
                    "prepare-upload failed with HTTP {s}"
                )));
            }
            _ => {}
        }

        let prep_data: PrepareUploadResponseDto = prep_resp.json().await?;
        let session_id = prep_data.session_id;
        let tokens = prep_data.files;

        let accepted_files: Vec<(QueuedFile, String)> = files
            .into_iter()
            .filter_map(|qf| tokens.get(&qf.id).cloned().map(|tok| (qf, tok)))
            .collect();

        let max_parallel = self.tuning.parallel_files.clamp(1, MAX_PARALLEL_UPLOADS);
        // Weighted slots: a small file takes 1, a large file takes half of them, so up to
        // `max_parallel` small files but at most two large files are in flight at once.
        let large_weight = (max_parallel / 2).max(1) as u32;
        let slots = Arc::new(tokio::sync::Semaphore::new(max_parallel));
        let base_url = resolved_peer.base_url();
        let io_chunk = self.tuning.io_chunk_bytes.max(64 * 1024);

        // Fail-fast parallel upload: stops and drops sibling tasks immediately on first error.
        let mut upload_stream = Box::pin(
            stream::iter(accepted_files.into_iter().map(|(qf, token)| {
                let client = peer_http.clone();
                let sid = session_id.clone();
                let base = base_url.clone();
                let cancel = cancel_flag.clone();
                let prog = progress_tx.clone();
                let slots = slots.clone();
                let weight = if qf.source.size() >= LARGE_FILE_BYTES { large_weight } else { 1 };

                Ok::<_, GlideSendError>(async move {
                    let _slot = slots
                        .acquire_many_owned(weight)
                        .await
                        .map_err(|_| GlideSendError::Cancelled)?;
                    if cancel.load(Ordering::Relaxed) {
                        return Err(GlideSendError::Cancelled);
                    }
                    upload_single_file_with_retry(
                        &client, &base, &sid, &qf, &token, io_chunk, cancel, prog,
                    )
                    .await
                })
            }))
            .try_buffer_unordered(max_parallel),
        );

        while let Some(step_res) = upload_stream.next().await {
            if let Err(err) = step_res {
                cancel_flag.store(true, Ordering::Release);
                drop(upload_stream);
                let _ = self.cancel_session(&resolved_peer, &session_id).await;
                return Err(err);
            }
        }

        if let Some(tx) = &progress_tx {
            let _ = tx.send(UploadProgressEvent::SessionFinished);
        }
        Ok(())
    }

    pub async fn cancel_session(
        &self,
        peer: &PeerDevice,
        session_id: &str,
    ) -> Result<(), GlideSendError> {
        let Ok(http) = self.http_for(peer) else {
            return Ok(());
        };
        let enc_sid = utf8_percent_encode(session_id, NON_ALPHANUMERIC);
        let url = format!("{}/api/localsend/v2/cancel?sessionId={enc_sid}", peer.base_url());
        let _ = http.post(&url).timeout(Duration::from_secs(3)).send().await;
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
async fn upload_single_file_with_retry(
    client: &Client,
    base_url: &str,
    session_id: &str,
    qf: &QueuedFile,
    token: &str,
    io_chunk: usize,
    cancel_flag: Arc<AtomicBool>,
    progress_tx: Option<mpsc::UnboundedSender<UploadProgressEvent>>,
) -> Result<(), GlideSendError> {
    let enc_sid = utf8_percent_encode(session_id, NON_ALPHANUMERIC);
    let enc_fid = utf8_percent_encode(&qf.id, NON_ALPHANUMERIC);
    let enc_tok = utf8_percent_encode(token, NON_ALPHANUMERIC);
    let url = format!(
        "{base_url}/api/localsend/v2/upload?sessionId={enc_sid}&fileId={enc_fid}&token={enc_tok}"
    );

    let total_bytes = qf.source.size();
    if let Some(tx) = &progress_tx {
        let _ = tx.send(UploadProgressEvent::FileStarted {
            file_id: qf.id.clone(),
            file_name: qf.source.display_name().to_string(),
            total_bytes,
        });
    }

    for attempt in 1..=MAX_UPLOAD_ATTEMPTS {
        if cancel_flag.load(Ordering::Relaxed) {
            return Err(GlideSendError::Cancelled);
        }

        let raw_stream = qf.source.open_stream(io_chunk, READ_AHEAD_CHUNKS).await?;
        let fid_for_stream = qf.id.clone();
        let prog_for_stream = progress_tx.clone();
        let cancel_for_stream = cancel_flag.clone();
        let mut sent_bytes: u64 = 0;

        let tracked_stream = raw_stream.map(move |chunk_res: Result<Bytes, std::io::Error>| {
            if cancel_for_stream.load(Ordering::Relaxed) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::Interrupted,
                    "transfer cancelled",
                ));
            }
            let chunk = chunk_res?;
            sent_bytes += chunk.len() as u64;
            if let Some(tx) = &prog_for_stream {
                let _ = tx.send(UploadProgressEvent::FileProgress {
                    file_id: fid_for_stream.clone(),
                    sent_bytes,
                    total_bytes,
                });
            }
            Ok(chunk)
        });

        let resp = client
            .post(&url)
            .header(reqwest::header::CONTENT_LENGTH, total_bytes)
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .body(Body::wrap_stream(tracked_stream))
            .send()
            .await?;

        match resp.status() {
            s if s.is_success() => {
                if let Some(tx) = &progress_tx {
                    let _ =
                        tx.send(UploadProgressEvent::FileFinished { file_id: qf.id.clone() });
                }
                return Ok(());
            }
            StatusCode::UNPROCESSABLE_ENTITY if attempt < MAX_UPLOAD_ATTEMPTS => {
                continue;
            }
            StatusCode::UNPROCESSABLE_ENTITY => return Err(GlideSendError::ChecksumMismatch),
            StatusCode::FORBIDDEN => return Err(GlideSendError::Rejected),
            s => {
                return Err(GlideSendError::Protocol(format!(
                    "upload failed for {} with HTTP {s}",
                    qf.source.display_name()
                )));
            }
        }
    }

    Err(GlideSendError::ChecksumMismatch)
}
