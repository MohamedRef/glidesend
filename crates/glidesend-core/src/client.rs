use bytes::Bytes;
use futures_util::stream::{self, StreamExt, TryStreamExt};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use reqwest::redirect::Policy;
use reqwest::{Body, Client, StatusCode};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

use crate::crypto::{
    build_rustls_client_config, compute_source_sha256, constant_time_hex_eq, ensure_rustls_crypto_provider,
    PinnedServerCertVerifier, TlsIdentity,
};
use crate::error::GlideSendError;
use crate::model::{
    ChecksumMode, FileDto, InfoResponseDto, PeerDevice, PrepareUploadRequestDto, PrepareUploadResponseDto,
    ProtocolType, QueuedFile, RegisterDto, TransferTuningConfig,
};

const MAX_UPLOAD_ATTEMPTS: usize = 3;
/// The default number of parallel uploads, and the cap towards official LocalSend, which
/// accepts at most 8 connections per IP: 6 leaves room for the control requests
/// (prepare-upload, cancel).
pub const MAX_PARALLEL_UPLOADS: usize = 6;
/// The cap when the receiver is GlideSend (it announces `glidesendRanges`). Its server accepts
/// 16 connections per IP, so 12 leaves the same room. Only an explicit setting goes past
/// [`MAX_PARALLEL_UPLOADS`].
pub const MAX_GLIDESEND_CONNECTIONS: usize = 12;
/// Files at least this big count as "large": at most two of them upload at the same time,
/// while small files (latency-bound on Wi-Fi) fill all parallel slots.
pub const LARGE_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// Chunks read ahead from disk per upload.
const READ_AHEAD_CHUNKS: usize = 4;
/// Files at least this big are sent as several byte ranges over parallel connections when the
/// receiver supports it (GlideSend's `glidesendRanges`). On Wi-Fi one TCP connection rarely
/// fills the link: measured phone ↔ laptop, 4 connections moved 1.2–1.9× what one did.
pub const SPLIT_MIN_BYTES: u64 = 16 * 1024 * 1024;
const PART_MIN_BYTES: u64 = 8 * 1024 * 1024;
const PART_MAX_BYTES: u64 = 32 * 1024 * 1024;
/// Attempts per part. A connection dropped mid-part (Wi-Fi hiccup, the receiving phone
/// pausing the app) costs one part, not the whole transfer. Waits between attempts double
/// from the first: 0.5 + 1 + 2 + 4 s in all.
const PART_ATTEMPTS: u32 = 5;
const PART_RETRY_FIRST_DELAY: Duration = Duration::from_millis(500);
/// After a break, what is left of a part goes in pieces, each twice the one before, starting
/// with this many bytes. On a link that keeps breaking, a part sent whole each time would start
/// over for ever; a piece that arrived stays, and the attempts count anew from there.
const PIECE_MIN_BYTES: u64 = 1024 * 1024;
/// Files smaller than this count as "small": their time goes to waiting for answers, not to
/// their bytes, so twice as many go at once as larger ones to a GlideSend receiver.
const SMALL_FILE_BYTES: u64 = 1024 * 1024;

/// When bytes of a send last left: every chunk handed to the connection beats.
struct Pulse {
    start: Instant,
    last_ms: AtomicU64,
    /// Uploads (files, parts or pieces) the receiver said it has.
    arrived: AtomicU64,
}

impl Pulse {
    fn new() -> Self {
        Self { start: Instant::now(), last_ms: AtomicU64::new(0), arrived: AtomicU64::new(0) }
    }

    fn beat(&self) {
        let now = self.start.elapsed().as_millis() as u64;
        self.last_ms.fetch_max(now, Ordering::Relaxed);
    }

    /// The receiver has one more upload.
    fn arrived(&self) {
        self.arrived.fetch_add(1, Ordering::Relaxed);
        self.beat();
    }

    fn quiet_for(&self) -> Duration {
        let last = Duration::from_millis(self.last_ms.load(Ordering::Relaxed));
        self.start.elapsed().saturating_sub(last)
    }

    /// Returns once no byte has left for `limit`.
    async fn went_quiet(&self, limit: Duration) {
        loop {
            let quiet = self.quiet_for();
            if quiet >= limit {
                return;
            }
            tokio::time::sleep(limit - quiet).await;
        }
    }
}

/// Returns once `flag` is set (the user cancelled).
async fn cancelled(flag: &AtomicBool) {
    while !flag.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Devices whose pinned HTTPS client is kept for reuse.
const MAX_PINNED_CLIENTS: usize = 64;

/// A device description is normally a few hundred bytes. Bound each concurrent probe
/// independently of the much larger per-file response to prepare-upload.
const MAX_INFO_BYTES: usize = 64 * 1024;
/// Longest answer to prepare-upload read; a real one is a few KiB per hundred files.
const MAX_ANSWER_BYTES: usize = 4 * 1024 * 1024;
/// How long the body of an answer may take once its head has come.
const ANSWER_BODY_WAIT: Duration = Duration::from_secs(30);

/// Check the actual chunks before growing the buffer, even without a Content-Length.
async fn read_json<T: serde::de::DeserializeOwned>(
    mut resp: reqwest::Response,
    limit: usize,
) -> Result<T, GlideSendError> {
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        if chunk.len() > limit - body.len() {
            return Err(GlideSendError::Protocol("the receiver's answer is too long".into()));
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body)
        .map_err(|err| GlideSendError::Protocol(format!("the receiver's answer cannot be read: {err}")))
}

/// Limit the prepare-upload response and stop immediately if cancelled.
async fn read_answer<T: serde::de::DeserializeOwned>(
    resp: reqwest::Response,
    cancel_flag: &AtomicBool,
) -> Result<T, GlideSendError> {
    tokio::select! {
        answer = read_json(resp, MAX_ANSWER_BYTES) => answer,
        () = cancelled(cancel_flag) => Err(GlideSendError::Cancelled),
        () = tokio::time::sleep(ANSWER_BODY_WAIT) => Err(GlideSendError::Stalled(ANSWER_BODY_WAIT)),
    }
}

/// The ranges `(offset, length)` of a file of `size` bytes that are missing from `have`, the
/// ranges `[start, end)` a receiver says it kept. None when `have` makes no sense for that size
/// (out of order, overlapping, empty or past the end), so the file is sent from the start.
pub fn missing_ranges(size: u64, have: &[(u64, u64)]) -> Option<Vec<(u64, u64)>> {
    let mut missing = Vec::new();
    let mut next = 0;
    for &(start, end) in have {
        if start < next || end <= start || end > size {
            return None;
        }
        if start > next {
            missing.push((next, start - next));
        }
        next = end;
    }
    if next < size {
        missing.push((next, size - next));
    }
    Some(missing)
}

/// Splits `size` bytes into ranges `(offset, length)`. About four parts per connection, like a
/// download manager's segments: a connection that finishes early takes the next part, so one
/// slow connection never holds up the end of the file.
pub fn split_into_parts(size: u64, connections: usize) -> Vec<(u64, u64)> {
    let target = (size / (connections.max(1) as u64 * 4)).clamp(PART_MIN_BYTES, PART_MAX_BYTES);
    let count = size.div_ceil(target).max(1);
    (0..count)
        .map(|i| {
            let start = (u128::from(size) * u128::from(i) / u128::from(count)) as u64;
            let end = (u128::from(size) * u128::from(i + 1) / u128::from(count)) as u64;
            (start, end - start)
        })
        .collect()
}

/// Shared state of one file whose parts upload over several connections.
struct PartedUpload {
    qf: QueuedFile,
    token: String,
    sent: AtomicU64,
    parts_left: AtomicUsize,
    started: AtomicBool,
}

#[derive(Debug, Clone)]
pub enum UploadProgressEvent {
    PreparingHashes {
        completed_files: usize,
        total_files: usize,
    },
    WaitingForReceiverApproval,
    /// The receiver answered: these files will be sent; any others it chose not to take.
    /// `resumable`: it is a GlideSend receiver, which keeps what arrived of a file when the
    /// transfer breaks, so a later try goes on from there without asking again.
    ReceiverAccepted {
        file_ids: Vec<String>,
        resumable: bool,
    },
    FileStarted {
        file_id: String,
        file_name: String,
        total_bytes: u64,
    },
    /// The receiver kept `from_bytes` of this file from a transfer of it that broke: only the
    /// rest is sent. Comes before the file's first `FileProgress`.
    FileResumed {
        file_id: String,
        from_bytes: u64,
    },
    FileProgress {
        file_id: String,
        sent_bytes: u64,
        total_bytes: u64,
    },
    FileFinished {
        file_id: String,
    },
    SessionFinished,
}

#[derive(Clone)]
pub struct GlideSendClient {
    plain_http: Option<Client>,
    identity: Option<TlsIdentity>,
    pinned_cache: Arc<Mutex<HashMap<String, Client>>>,
    /// Unpinned mTLS client shared by discovery probes (built on first use).
    probe_https: Arc<Mutex<Option<Client>>>,
    tuning: TransferTuningConfig,
}

impl GlideSendClient {
    /// The app requires TLS even if its identity could not be loaded.
    pub fn new(tuning: TransferTuningConfig, identity: Option<TlsIdentity>) -> Result<Self, GlideSendError> {
        let identity =
            identity.ok_or_else(|| GlideSendError::Protocol("HTTPS requires a client TlsIdentity".into()))?;
        Ok(Self::init(tuning, Some(identity)))
    }

    /// Explicit opt-in for the CLI's --no-https mode and HTTP protocol tests.
    pub fn with_http(
        tuning: TransferTuningConfig,
        identity: Option<TlsIdentity>,
    ) -> Result<Self, GlideSendError> {
        let mut client = Self::init(tuning, identity);
        client.plain_http = Some(
            Client::builder()
                .no_proxy()
                .redirect(Policy::none())
                .tcp_nodelay(client.tuning.tcp_nodelay)
                .connect_timeout(Duration::from_secs(10))
                .build()?,
        );
        Ok(client)
    }

    fn init(tuning: TransferTuningConfig, identity: Option<TlsIdentity>) -> Self {
        ensure_rustls_crypto_provider();
        Self {
            plain_http: None,
            identity,
            pinned_cache: Arc::new(Mutex::new(HashMap::new())),
            probe_https: Arc::new(Mutex::new(None)),
            tuning,
        }
    }

    pub(crate) fn allows(&self, protocol: ProtocolType) -> bool {
        match protocol {
            ProtocolType::Https => self.identity.is_some(),
            ProtocolType::Http => self.plain_http.is_some(),
        }
    }

    /// Returns an HTTP/1.1 `reqwest::Client` configured for `peer`:
    /// - In HTTP mode: plain client with `no_proxy`, `Policy::none()`, and `TCP_NODELAY`.
    /// - In HTTPS mode: mTLS client presenting our `TlsIdentity` and pinning `peer.fingerprint`.
    pub fn http_for(&self, peer: &PeerDevice) -> Result<Client, GlideSendError> {
        if peer.protocol == ProtocolType::Http {
            return self
                .plain_http
                .clone()
                .ok_or_else(|| GlideSendError::Protocol("This device requires HTTPS".into()));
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
            // Any host on the network can announce new fingerprints; a long list of devices
            // is started over rather than kept growing (each client holds its own pool).
            if guard.len() >= MAX_PINNED_CLIENTS {
                guard.clear();
            }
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
            .https_only(true)
            .use_preconfigured_tls(tls_cfg)
            .build()?;
        Ok(client)
    }

    /// Asks `ip:port` for its LocalSend `/info` (HTTP only when opted in) and returns the
    /// device if one answers within `timeout`. Used by the subnet scan when multicast is blocked.
    ///
    /// A device found over HTTPS is asked once more over a connection pinned to the
    /// fingerprint it reports: a host that claims another device's fingerprint (to take its
    /// place in the list) is not taken.
    pub async fn probe(&self, ip: IpAddr, port: u16, timeout: Duration) -> Option<PeerDevice> {
        let host = match ip {
            IpAddr::V4(v4) => v4.to_string(),
            IpAddr::V6(v6) => format!("[{v6}]"),
        };
        let path = "/api/localsend/v2/info";

        if let Some(https) = self.probe_https_client() {
            match https.get(format!("https://{host}:{port}{path}")).timeout(timeout).send().await {
                Ok(resp) => {
                    let peer = Self::peer_from_info(resp, ip, port, ProtocolType::Https).await?;
                    // Without a fingerprint the second request would also be unpinned.
                    if peer.fingerprint.trim().is_empty() {
                        return None;
                    }
                    let pinned = self.http_for(&peer).ok()?;
                    let proof =
                        pinned.get(format!("https://{host}:{port}{path}")).timeout(timeout).send().await;
                    return proof.ok()?.status().is_success().then_some(peer);
                }
                // No host there at all: don't wait a second time for plain HTTP.
                Err(e) if e.is_timeout() => return None,
                // Only an explicitly HTTP-enabled client may retry without TLS.
                Err(_) => {}
            }
        }
        let resp = self
            .plain_http
            .as_ref()?
            .get(format!("http://{host}:{port}{path}"))
            .timeout(timeout)
            .send()
            .await
            .ok()?;
        Self::peer_from_info(resp, ip, port, ProtocolType::Http).await
    }

    /// Tells `peer` about this device with `POST /register`, LocalSend's HTTP discovery, so a
    /// device found by a subnet scan or a multicast announcement lists this one too (on phone
    /// hotspots and Fast Mode networks multicast often does not get through). The connection
    /// pins the peer's certificate like any other request. Returns whether the peer answered.
    pub async fn register_with(&self, peer: &PeerDevice, me: &RegisterDto, timeout: Duration) -> bool {
        let url = format!("{}/api/localsend/v2/register", peer.base_url());
        let Ok(http) = self.http_for(peer) else {
            return false;
        };
        let answered = match http.post(&url).timeout(timeout).json(me).send().await {
            Ok(resp) => resp.status().is_success(),
            Err(_) => false,
        };
        tracing::debug!(target: "glidesend_core::discovery", answered, "registered with {:?} at {}", peer.alias, peer.ip);
        answered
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
        let info: InfoResponseDto = read_json(resp, MAX_INFO_BYTES).await.ok()?;
        Some(PeerDevice {
            alias: crate::model::shown_alias(&info.alias),
            version: info.version,
            device_model: info.device_model.as_deref().map(crate::model::shown_alias),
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
    async fn resolve_peer_for_transfer(&self, peer: &PeerDevice) -> Result<PeerDevice, GlideSendError> {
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
            return Err(GlideSendError::Protocol(format!("GET /info failed with HTTP {}", resp.status())));
        }
        let info: InfoResponseDto = read_json(resp, MAX_INFO_BYTES).await?;
        let presented_fp = observed_slot
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .ok_or_else(|| GlideSendError::Protocol("No TLS peer certificate observed".into()))?;

        if !info.fingerprint.trim().is_empty() && !constant_time_hex_eq(&info.fingerprint, &presented_fp) {
            return Err(GlideSendError::Protocol(
                "Peer /info fingerprint does not match presented TLS certificate".to_string(),
            ));
        }

        let mut resolved = peer.clone();
        resolved.fingerprint = presented_fp;
        Ok(resolved)
    }

    /// Sends `files` to `peer` using zero-copy streaming (`Path` or `AndroidFd`) with mTLS and
    /// server certificate fingerprint pinning. The start and the end, with how it ended, go to
    /// the diagnostic log.
    pub async fn send_files(
        &self,
        self_info: &RegisterDto,
        peer: &PeerDevice,
        files: Vec<QueuedFile>,
        pin: Option<&str>,
        cancel_flag: Arc<AtomicBool>,
        progress_tx: Option<mpsc::UnboundedSender<UploadProgressEvent>>,
    ) -> Result<(), GlideSendError> {
        let started = Instant::now();
        tracing::info!(
            "sending {} file(s) to {:?} at {}:{}{}",
            files.len(),
            peer.alias,
            peer.ip,
            peer.port,
            if pin.is_some() { " with a PIN" } else { "" }
        );
        let result = self.send_files_now(self_info, peer, files, pin, cancel_flag, progress_tx).await;
        let secs = started.elapsed().as_secs_f64();
        match &result {
            Ok(()) => tracing::info!("send to {:?} done after {secs:.1} s", peer.alias),
            Err(err) => tracing::info!("send to {:?} ended after {secs:.1} s: {err}", peer.alias),
        }
        result
    }

    async fn send_files_now(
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
            loop {
                // Cancelling stops at once, not after the file being hashed.
                let res = tokio::select! {
                    res = hashes.next() => res,
                    () = cancelled(&cancel_flag) => return Err(GlideSendError::Cancelled),
                };
                let Some(res) = res else {
                    break;
                };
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

        let dto_map: HashMap<String, FileDto> = files.iter().map(|qf| (qf.id.clone(), qf.to_dto())).collect();

        if let Some(tx) = &progress_tx {
            let _ = tx.send(UploadProgressEvent::WaitingForReceiverApproval);
        }

        // `glidesendResume`: a GlideSend receiver answers with what it kept of these files from
        // a transfer that broke, so they go on from there. LocalSend ignores the parameter.
        let mut prep_url =
            format!("{}/api/localsend/v2/prepare-upload?glidesendResume=true", resolved_peer.base_url());
        if let Some(pin_code) = pin {
            let enc_pin = utf8_percent_encode(pin_code, NON_ALPHANUMERIC);
            prep_url.push_str(&format!("&pin={enc_pin}"));
        }

        // The receiver's user may take a while, but not forever: a GlideSend receiver gives up
        // after ANSWER_WAIT and says so, and this ends a wait no answer can end (the receiver
        // left the network). Cancelling drops the request, which takes the question down on
        // the receiver at once.
        let asked = peer_http
            .post(&prep_url)
            .json(&PrepareUploadRequestDto { info: self_info.clone(), files: dto_map })
            .send();
        let prep_resp = tokio::select! {
            resp = asked => resp?,
            () = cancelled(&cancel_flag) => return Err(GlideSendError::Cancelled),
            () = tokio::time::sleep(self.tuning.answer_wait) => return Err(GlideSendError::NoAnswer),
        };

        match prep_resp.status() {
            StatusCode::NO_CONTENT => {
                if let Some(tx) = &progress_tx {
                    let _ = tx.send(UploadProgressEvent::SessionFinished);
                }
                return Ok(());
            }
            StatusCode::UNAUTHORIZED => return Err(GlideSendError::PinRequired),
            StatusCode::FORBIDDEN if prep_resp.headers().contains_key(crate::server::NO_ANSWER_HEADER) => {
                return Err(GlideSendError::NoAnswer);
            }
            StatusCode::FORBIDDEN => return Err(GlideSendError::Rejected),
            StatusCode::CONFLICT => return Err(GlideSendError::SessionBusy),
            StatusCode::TOO_MANY_REQUESTS => return Err(GlideSendError::TooManyPinAttempts),
            StatusCode::PAYLOAD_TOO_LARGE => return Err(GlideSendError::TooManyFiles),
            StatusCode::INSUFFICIENT_STORAGE => return Err(no_room(&prep_resp)),
            s if !s.is_success() => {
                return Err(GlideSendError::Protocol(format!("prepare-upload failed with HTTP {s}")));
            }
            _ => {}
        }

        let prep_data: PrepareUploadResponseDto = read_answer(prep_resp, &cancel_flag).await?;
        let session_id = prep_data.session_id;
        let tokens = prep_data.files;
        let kept = prep_data.glidesend_resume;

        let offered = files.len();
        let accepted_files: Vec<(QueuedFile, String)> =
            files.into_iter().filter_map(|qf| tokens.get(&qf.id).cloned().map(|tok| (qf, tok))).collect();
        tracing::info!(
            "{:?} took {} of {offered} file(s) (session {}, parts: {}, kept from before: {})",
            resolved_peer.alias,
            accepted_files.len(),
            session_id.chars().take(8).collect::<String>(),
            if prep_data.glidesend_ranges { "yes" } else { "no" },
            kept.len()
        );
        if let Some(tx) = &progress_tx {
            let file_ids = accepted_files.iter().map(|(qf, _)| qf.id.clone()).collect();
            let _ = tx.send(UploadProgressEvent::ReceiverAccepted {
                file_ids,
                resumable: prep_data.glidesend_ranges,
            });
        }

        let cap = if prep_data.glidesend_ranges { MAX_GLIDESEND_CONNECTIONS } else { MAX_PARALLEL_UPLOADS };
        let max_parallel = self.tuning.parallel_files.clamp(1, cap);
        // Large files go as parts over parallel connections when the receiver supports it (and
        // so can be continued after a break); otherwise (official LocalSend) each file is one
        // request, as the protocol defines.
        let ranged = prep_data.glidesend_ranges;
        // Weighted slots for whole-file uploads: a small file takes 1, a large file takes half
        // of them, so up to `max_parallel` small files but at most two large files at once.
        // Every part takes one slot.
        //
        // A GlideSend receiver has room for twice the default, which only small files use:
        // everything else then takes two slots for each one above. A lower number of
        // connections, chosen in Settings, is kept.
        let doubled = ranged && max_parallel == MAX_PARALLEL_UPLOADS;
        let (max_requests, slot) = if doubled { (MAX_GLIDESEND_CONNECTIONS, 2) } else { (max_parallel, 1) };
        let large_weight = (max_parallel / 2).max(1) as u32 * slot;
        let slots = Arc::new(tokio::sync::Semaphore::new(max_requests));
        let base_url = resolved_peer.base_url();
        let io_chunk = self.tuning.io_chunk_bytes.max(64 * 1024);

        let mut jobs: Vec<UploadJob> = Vec::new();
        for (qf, token) in accepted_files {
            let size = qf.source.size();
            // What the receiver kept of this file from a transfer that broke, and what is left.
            let resumed = kept
                .get(&qf.id)
                .filter(|_| ranged && qf.sha256.is_none())
                .and_then(|have| missing_ranges(size, have))
                .filter(|missing| !missing.is_empty());
            if let Some(missing) = resumed {
                let left: u64 = missing.iter().map(|&(_, len)| len).sum();
                let from_bytes = size - left;
                let parts: Vec<(u64, u64)> = missing
                    .iter()
                    .flat_map(|&(start, len)| {
                        split_into_parts(len, max_parallel).into_iter().map(move |(o, l)| (start + o, l))
                    })
                    .collect();
                if let Some(tx) = &progress_tx {
                    let _ = tx.send(UploadProgressEvent::FileResumed { file_id: qf.id.clone(), from_bytes });
                }
                let shared = Arc::new(PartedUpload {
                    qf,
                    token,
                    sent: AtomicU64::new(from_bytes),
                    parts_left: AtomicUsize::new(parts.len()),
                    started: AtomicBool::new(false),
                });
                jobs.extend(parts.into_iter().map(|(offset, length)| UploadJob::Part {
                    file: shared.clone(),
                    offset,
                    length,
                }));
            } else if ranged && qf.sha256.is_none() && size >= SPLIT_MIN_BYTES {
                let parts = split_into_parts(size, max_parallel);
                let shared = Arc::new(PartedUpload {
                    qf,
                    token,
                    sent: AtomicU64::new(0),
                    parts_left: AtomicUsize::new(parts.len()),
                    started: AtomicBool::new(false),
                });
                jobs.extend(parts.into_iter().map(|(offset, length)| UploadJob::Part {
                    file: shared.clone(),
                    offset,
                    length,
                }));
            } else {
                let weight = match size {
                    LARGE_FILE_BYTES.. => large_weight,
                    SMALL_FILE_BYTES.. => slot,
                    _ => 1,
                };
                jobs.push(UploadJob::Whole { qf, token, weight });
            }
        }

        let pulse = Arc::new(Pulse::new());
        // Fail-fast parallel upload: stops and drops sibling tasks immediately on first error.
        let mut upload_stream = Box::pin(
            stream::iter(jobs.into_iter().map(|job| {
                let client = peer_http.clone();
                let sid = session_id.clone();
                let base = base_url.clone();
                let cancel = cancel_flag.clone();
                let prog = progress_tx.clone();
                let slots = slots.clone();
                let pulse = pulse.clone();

                Ok::<_, GlideSendError>(async move {
                    let weight = match &job {
                        UploadJob::Whole { weight, .. } => *weight,
                        UploadJob::Part { .. } => slot,
                    };
                    let _slot =
                        slots.acquire_many_owned(weight).await.map_err(|_| GlideSendError::Cancelled)?;
                    if cancel.load(Ordering::Relaxed) {
                        return Err(GlideSendError::Cancelled);
                    }
                    match job {
                        UploadJob::Whole { qf, token, .. } => {
                            upload_single_file_with_retry(
                                &client, &base, &sid, &qf, &token, io_chunk, cancel, prog, &pulse, ranged,
                            )
                            .await
                        }
                        UploadJob::Part { file, offset, length } => {
                            upload_file_part(
                                &client, &base, &sid, file, offset, length, false, io_chunk, cancel, prog,
                                &pulse,
                            )
                            .await
                        }
                    }
                })
            }))
            .try_buffer_unordered(max_requests),
        );

        let stall_limit = self.tuning.stall_limit;
        loop {
            // A receiver that vanished takes nothing more and answers nothing: stop rather
            // than wait for TCP to give up.
            // Cancelling ends the send at once, also while the receiver takes nothing.
            let step = tokio::select! {
                step = upload_stream.next() => step,
                () = pulse.went_quiet(stall_limit) => Some(Err(GlideSendError::Stalled(stall_limit))),
                () = cancelled(&cancel_flag) => Some(Err(GlideSendError::Cancelled)),
            };
            let Some(step_res) = step else {
                break;
            };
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

    pub async fn cancel_session(&self, peer: &PeerDevice, session_id: &str) -> Result<(), GlideSendError> {
        let Ok(http) = self.http_for(peer) else {
            return Ok(());
        };
        let enc_sid = utf8_percent_encode(session_id, NON_ALPHANUMERIC);
        let url = format!("{}/api/localsend/v2/cancel?sessionId={enc_sid}", peer.base_url());
        let _ = http.post(&url).timeout(Duration::from_secs(3)).send().await;
        Ok(())
    }
}

enum UploadJob {
    Whole { qf: QueuedFile, token: String, weight: u32 },
    Part { file: Arc<PartedUpload>, offset: u64, length: u64 },
}

/// What a refused upload (403) means: the transfer broke off, or someone cancelled it there.
fn refused(resp: &reqwest::Response) -> GlideSendError {
    if resp.headers().contains_key(crate::server::BROKE_OFF_HEADER) {
        GlideSendError::BrokeOff
    } else {
        GlideSendError::Rejected
    }
}

/// The receiver's drive is full (507), with what it can take when it says.
fn no_room(resp: &reqwest::Response) -> GlideSendError {
    let room = resp.headers().get(crate::server::ROOM_HEADER);
    GlideSendError::InsufficientStorage(room.and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()))
}

/// How long a GlideSend receiver has to say what became of an upload whose connection broke.
const FATE_WAIT: Duration = Duration::from_secs(5);

/// An upload to a GlideSend receiver ended without an answer. A receiver that cancels answers
/// and hangs up at once, and the answer can be lost while the file is still going out, which
/// looks like a lost connection. An upload request without a body asks again: the receiver
/// looks at the session first. `Ok` when the file had come whole, else why it did not.
async fn upload_fate(
    client: &Client,
    url: &str,
    name: &str,
    broke: GlideSendError,
) -> Result<(), GlideSendError> {
    match client.post(url).timeout(FATE_WAIT).header(reqwest::header::CONTENT_LENGTH, 0).send().await {
        Ok(resp) if resp.status().is_success() => Ok(()),
        Ok(resp) if resp.status() == StatusCode::FORBIDDEN => Err(refused(&resp)),
        Ok(resp) if resp.status() == StatusCode::INSUFFICIENT_STORAGE => Err(no_room(&resp)),
        Ok(resp) if resp.status() == StatusCode::GONE => Err(not_saved(name)),
        _ => Err(broke),
    }
}

/// The receiver could not save a file (410 Gone).
fn not_saved(name: &str) -> GlideSendError {
    GlideSendError::NotSaved(name.to_string())
}

/// Uploads bytes `offset..offset + length` of a file: as one request, or, once that `broke`,
/// in pieces ([`PIECE_MIN_BYTES`]). Progress is reported for the whole file, summed over its
/// parts; the part that finishes last reports the file done.
#[allow(clippy::too_many_arguments)]
async fn upload_file_part(
    client: &Client,
    base_url: &str,
    session_id: &str,
    file: Arc<PartedUpload>,
    offset: u64,
    length: u64,
    broke: bool,
    io_chunk: usize,
    cancel_flag: Arc<AtomicBool>,
    progress_tx: Option<mpsc::UnboundedSender<UploadProgressEvent>>,
    pulse: &Arc<Pulse>,
) -> Result<(), GlideSendError> {
    let qf = &file.qf;
    let enc_sid = utf8_percent_encode(session_id, NON_ALPHANUMERIC);
    let enc_fid = utf8_percent_encode(&qf.id, NON_ALPHANUMERIC);
    let enc_tok = utf8_percent_encode(&file.token, NON_ALPHANUMERIC);
    let file_url =
        format!("{base_url}/api/localsend/v2/upload?sessionId={enc_sid}&fileId={enc_fid}&token={enc_tok}");
    let total_bytes = qf.source.size();

    if !file.started.swap(true, Ordering::AcqRel) {
        if let Some(tx) = &progress_tx {
            let _ = tx.send(UploadProgressEvent::FileStarted {
                file_id: qf.id.clone(),
                file_name: qf.source.display_name().to_string(),
                total_bytes,
            });
        }
    }

    let end = offset + length;
    let mut offset = offset;
    // Where the requests that broke ended, the nearest last. One of them may have arrived whole
    // with only its answer lost, and the receiver takes no range that is partly there: no piece
    // goes past such an end.
    let mut ends = vec![end];
    let mut piece = if broke { PIECE_MIN_BYTES } else { length };
    let mut delay = PART_RETRY_FIRST_DELAY;
    let mut attempt = 0;
    let mut arrived = pulse.arrived.load(Ordering::Relaxed);
    loop {
        attempt += 1;
        let length = piece.min(ends.last().unwrap_or(&end) - offset);
        let url = format!("{file_url}&offset={offset}&length={length}");
        if cancel_flag.load(Ordering::Relaxed) {
            return Err(GlideSendError::Cancelled);
        }
        // Bytes this attempt counted towards the file's progress, taken back if it fails.
        let attempt_sent = Arc::new(AtomicU64::new(0));
        let raw_stream = qf.source.open_stream_range(offset, length, io_chunk, READ_AHEAD_CHUNKS).await?;
        let file_id = qf.id.clone();
        let prog = progress_tx.clone();
        let cancel = cancel_flag.clone();
        let shared = file.clone();
        let counted = attempt_sent.clone();
        let beats = pulse.clone();
        let tracked_stream = raw_stream.map(move |chunk_res: Result<Bytes, std::io::Error>| {
            if cancel.load(Ordering::Relaxed) {
                return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "transfer cancelled"));
            }
            let chunk = chunk_res?;
            beats.beat();
            let n = chunk.len() as u64;
            counted.fetch_add(n, Ordering::Relaxed);
            let sent = shared.sent.fetch_add(n, Ordering::Relaxed) + n;
            // Bytes queued for the network can still be lost before the receiver acknowledges
            // this part. Report full progress only once all parts have been acknowledged.
            if let Some(tx) = prog.as_ref().filter(|_| sent < total_bytes) {
                let _ = tx.send(UploadProgressEvent::FileProgress {
                    file_id: file_id.clone(),
                    sent_bytes: sent,
                    total_bytes,
                });
            }
            Ok(chunk)
        });

        let outcome = client
            .post(&url)
            .header(reqwest::header::CONTENT_LENGTH, length)
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .body(Body::wrap_stream(tracked_stream))
            .send()
            .await;

        // A dropped connection, a busy range (the receiver has not yet noticed that the
        // previous attempt's connection died) or a server error is worth another try: the
        // receiver frees a failed part's range. Anything else is final.
        let failure = match outcome {
            Ok(resp) if resp.status().is_success() => {
                pulse.arrived();
                offset += length;
                while ends.last() == Some(&offset) {
                    ends.pop();
                }
                if offset < end {
                    piece = (piece * 2).min(PART_MAX_BYTES);
                    delay = PART_RETRY_FIRST_DELAY;
                    attempt = 0;
                    continue;
                }
                if file.parts_left.fetch_sub(1, Ordering::AcqRel) == 1 {
                    if let Some(tx) = &progress_tx {
                        let _ = tx.send(UploadProgressEvent::FileProgress {
                            file_id: qf.id.clone(),
                            sent_bytes: total_bytes,
                            total_bytes,
                        });
                        let _ = tx.send(UploadProgressEvent::FileFinished { file_id: qf.id.clone() });
                    }
                }
                return Ok(());
            }
            Ok(resp) if resp.status() == StatusCode::FORBIDDEN => return Err(refused(&resp)),
            Ok(resp) if resp.status() == StatusCode::GONE => return Err(not_saved(qf.source.display_name())),
            Ok(resp) if resp.status() == StatusCode::INSUFFICIENT_STORAGE => return Err(no_room(&resp)),
            // 409: the receiver still waits for the request that broke. 408: nothing came for a
            // while, so it stopped waiting.
            Ok(resp) if matches!(resp.status(), StatusCode::CONFLICT | StatusCode::REQUEST_TIMEOUT) => {
                GlideSendError::BrokeOff
            }
            Ok(resp) => {
                let status = resp.status();
                let failure = GlideSendError::Protocol(format!(
                    "upload of part {offset}+{length} of {} failed with HTTP {status}",
                    qf.source.display_name()
                ));
                if !status.is_server_error() {
                    return Err(failure);
                }
                failure
            }
            Err(err) => GlideSendError::from(err),
        };
        file.sent.fetch_sub(attempt_sent.load(Ordering::Relaxed), Ordering::Relaxed);
        if cancel_flag.load(Ordering::Relaxed) {
            return Err(GlideSendError::Cancelled);
        }
        // While other uploads of this send get through, the link works between its breaks and
        // this one was only unlucky: its attempts count anew. (A server error is no break.)
        let arrived_now = pulse.arrived.load(Ordering::Relaxed);
        if arrived_now != arrived && !matches!(failure, GlideSendError::Protocol(_)) {
            arrived = arrived_now;
            attempt = 1;
            delay = PART_RETRY_FIRST_DELAY;
        }
        if attempt >= PART_ATTEMPTS {
            return Err(failure);
        }
        tracing::warn!(
            "part {offset}+{length} of {} failed (attempt {attempt} of {PART_ATTEMPTS}), retrying in {delay:?}: {failure}",
            qf.source.display_name()
        );
        tokio::time::sleep(delay).await;
        delay *= 2;
        piece = PIECE_MIN_BYTES;
        ends.push(offset + length);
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
    pulse: &Arc<Pulse>,
    to_glidesend: bool,
) -> Result<(), GlideSendError> {
    let enc_sid = utf8_percent_encode(session_id, NON_ALPHANUMERIC);
    let enc_fid = utf8_percent_encode(&qf.id, NON_ALPHANUMERIC);
    let enc_tok = utf8_percent_encode(token, NON_ALPHANUMERIC);
    let url =
        format!("{base_url}/api/localsend/v2/upload?sessionId={enc_sid}&fileId={enc_fid}&token={enc_tok}");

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
        tracing::debug!(
            "session {}: file {:?} ({total_bytes} bytes), try {attempt}",
            crate::server::short_id(session_id),
            qf.source.display_name()
        );

        let raw_stream = qf.source.open_stream(io_chunk, READ_AHEAD_CHUNKS).await?;
        let fid_for_stream = qf.id.clone();
        let prog_for_stream = progress_tx.clone();
        let cancel_for_stream = cancel_flag.clone();
        let mut sent_bytes: u64 = 0;

        let beats = pulse.clone();
        let tracked_stream = raw_stream.map(move |chunk_res: Result<Bytes, std::io::Error>| {
            if cancel_for_stream.load(Ordering::Relaxed) {
                return Err(std::io::Error::new(std::io::ErrorKind::Interrupted, "transfer cancelled"));
            }
            let chunk = chunk_res?;
            beats.beat();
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

        let sent = client
            .post(&url)
            .header(reqwest::header::CONTENT_LENGTH, total_bytes)
            .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
            .body(Body::wrap_stream(tracked_stream))
            .send()
            .await;
        // The body stream stops when the user cancels, which ends the request with an error.
        let resp = match sent {
            Ok(resp) => resp,
            Err(_) if cancel_flag.load(Ordering::Relaxed) => return Err(GlideSendError::Cancelled),
            Err(err) => {
                tracing::debug!(
                    "session {}: file {:?} broke off: {err}",
                    crate::server::short_id(session_id),
                    qf.source.display_name()
                );
                if !to_glidesend {
                    return Err(err.into());
                }
                match upload_fate(client, &url, qf.source.display_name(), err.into()).await {
                    Ok(()) => {}
                    // Lost with its connection: the rest of the send need not end with it. The
                    // file goes on in pieces, as a large one does (one with a checksum only
                    // comes whole).
                    Err(GlideSendError::Http(err)) if qf.sha256.is_none() && total_bytes > 0 => {
                        tracing::info!("{:?} broke off, sending it again: {err}", qf.source.display_name());
                        tokio::time::sleep(PART_RETRY_FIRST_DELAY).await;
                        let file = Arc::new(PartedUpload {
                            qf: qf.clone(),
                            token: token.to_string(),
                            sent: AtomicU64::new(0),
                            parts_left: AtomicUsize::new(1),
                            started: AtomicBool::new(true),
                        });
                        return upload_file_part(
                            client,
                            base_url,
                            session_id,
                            file,
                            0,
                            total_bytes,
                            true,
                            io_chunk,
                            cancel_flag,
                            progress_tx,
                            pulse,
                        )
                        .await;
                    }
                    Err(err) => return Err(err),
                }
                if let Some(tx) = &progress_tx {
                    let _ = tx.send(UploadProgressEvent::FileFinished { file_id: qf.id.clone() });
                }
                return Ok(());
            }
        };
        tracing::debug!(
            "session {}: file {:?} answered {}",
            crate::server::short_id(session_id),
            qf.source.display_name(),
            resp.status().as_u16()
        );

        match resp.status() {
            s if s.is_success() => {
                pulse.arrived();
                if let Some(tx) = &progress_tx {
                    let _ = tx.send(UploadProgressEvent::FileFinished { file_id: qf.id.clone() });
                }
                return Ok(());
            }
            StatusCode::UNPROCESSABLE_ENTITY if attempt < MAX_UPLOAD_ATTEMPTS => {
                continue;
            }
            StatusCode::UNPROCESSABLE_ENTITY => return Err(GlideSendError::ChecksumMismatch),
            StatusCode::FORBIDDEN => return Err(refused(&resp)),
            // Nothing came for a while, so the receiver stopped waiting.
            StatusCode::REQUEST_TIMEOUT => return Err(GlideSendError::BrokeOff),
            StatusCode::INSUFFICIENT_STORAGE => return Err(no_room(&resp)),
            StatusCode::GONE => return Err(not_saved(qf.source.display_name())),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn info_limit_accepts_the_boundary_and_counts_chunks_without_a_length() {
        for extra in [0, 1] {
            let chunks = [
                Ok::<_, std::io::Error>(vec![b' '; MAX_INFO_BYTES - 2]),
                Ok(vec![b' '; extra]),
                Ok(b"42".to_vec()),
            ];
            let body = reqwest::Body::wrap_stream(futures_util::stream::iter(chunks));
            let resp = axum::http::Response::new(body).into();
            let result = read_json::<u32>(resp, MAX_INFO_BYTES).await;
            if extra == 0 {
                assert_eq!(result.unwrap(), 42);
            } else {
                assert!(matches!(result, Err(GlideSendError::Protocol(_))));
            }
        }
    }
}
