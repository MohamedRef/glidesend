use axum::body::Body;
use axum::extract::{Extension, Query, Request, State};
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::StreamExt;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as AutoConnBuilder;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot, Notify, RwLock};
use tokio::time::Instant;
use tokio_rustls::TlsAcceptor;
use tower::ServiceExt;

use crate::crypto::{
    build_rustls_server_config, constant_time_hex_eq, constant_time_str_eq, TlsIdentity,
};
use crate::error::GlideSendError;
use crate::model::{
    FileDto, InfoResponseDto, PeerDevice, PrepareDownloadResponseDto, PrepareUploadRequestDto,
    PrepareUploadResponseDto, ProtocolType, QueuedFile, RegisterDto, TransferTuningConfig,
};
use crate::io::FileWriter;
use crate::sanitize::resolve_non_colliding_path;

const WEB_SHARE_SESSION_TTL: Duration = Duration::from_secs(3600);
/// Network chunks (usually 16 KiB TLS records) that may wait for the disk per upload.
const WRITE_QUEUE_CHUNKS: usize = 512;
/// Wrong PINs allowed per IP before it is locked out (upstream LocalSend allows 3).
const MAX_PIN_FAILURES: u32 = 5;
const PIN_LOCKOUT: Duration = Duration::from_secs(300);
/// Connection limits (upstream LocalSend: 64 total, 8 per IP).
const MAX_CONNECTIONS: usize = 128;
const MAX_CONNECTIONS_PER_IP: usize = 16;
/// A TLS client must finish its handshake within this time.
const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Free space kept in reserve when checking whether incoming files fit.
const FREE_SPACE_MARGIN: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
struct PeerIp(IpAddr);

#[derive(Debug, Clone)]
pub enum IncomingSessionDecision {
    AcceptAll,
    AcceptSelected(HashSet<String>),
    Reject,
}

#[derive(Debug)]
pub enum ServerEvent {
    PeerRegistered(PeerDevice),
    IncomingTransferRequest {
        session_id: String,
        peer: PeerDevice,
        files: Vec<FileDto>,
        decision_tx: oneshot::Sender<IncomingSessionDecision>,
    },
    FileProgress {
        session_id: String,
        file_id: String,
        file_name: String,
        received_bytes: u64,
        total_bytes: u64,
    },
    FileCompleted {
        session_id: String,
        file_id: String,
        saved_path: PathBuf,
    },
    SessionCancelled {
        session_id: String,
    },
}

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub bind_addr: SocketAddr,
    pub destination_dir: PathBuf,
    pub self_info: RegisterDto,
    pub pin: Option<String>,
    pub auto_accept: bool,
    pub tuning: TransferTuningConfig,
    pub tls_identity: Option<TlsIdentity>,
    pub session_idle_timeout: Duration,
}

struct ActiveUploadSession {
    session_id: String,
    peer_ip: IpAddr,
    files: HashMap<String, FileDto>,
    tokens: HashMap<String, String>,
    in_flight_temp_paths: HashMap<String, PathBuf>,
    last_activity: Instant,
    cancelled: Arc<AtomicBool>,
    cancel_notify: Arc<Notify>,
}

struct SharedServerState {
    cfg: RwLock<ServerConfig>,
    active_upload: RwLock<Option<ActiveUploadSession>>,
    web_share_files: RwLock<Vec<QueuedFile>>,
    web_share_sessions: RwLock<HashMap<String, Instant>>,
    rename_lock: std::sync::Mutex<()>,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
    pin_failures: std::sync::Mutex<HashMap<IpAddr, (u32, Instant)>>,
    connections: Arc<ConnLimiter>,
}

/// Counts open connections in total and per IP.
#[derive(Default)]
struct ConnLimiter {
    counts: std::sync::Mutex<(usize, HashMap<IpAddr, usize>)>,
}

struct ConnPermit {
    limiter: Arc<ConnLimiter>,
    ip: IpAddr,
}

impl ConnLimiter {
    fn try_acquire(self: &Arc<Self>, ip: IpAddr) -> Option<ConnPermit> {
        let mut guard = self.counts.lock().unwrap_or_else(|p| p.into_inner());
        let (total, per_ip) = &mut *guard;
        let mine = per_ip.entry(ip).or_insert(0);
        if *total >= MAX_CONNECTIONS || *mine >= MAX_CONNECTIONS_PER_IP {
            if *mine == 0 {
                per_ip.remove(&ip);
            }
            return None;
        }
        *mine += 1;
        *total += 1;
        Some(ConnPermit { limiter: self.clone(), ip })
    }
}

impl Drop for ConnPermit {
    fn drop(&mut self) {
        let mut guard = self.limiter.counts.lock().unwrap_or_else(|p| p.into_inner());
        let (total, per_ip) = &mut *guard;
        *total = total.saturating_sub(1);
        if let Some(n) = per_ip.get_mut(&self.ip) {
            *n -= 1;
            if *n == 0 {
                per_ip.remove(&self.ip);
            }
        }
    }
}

/// Checks a PIN with a per-IP lockout after repeated failures.
fn check_pin(
    shared: &SharedServerState,
    ip: IpAddr,
    expected: Option<&str>,
    supplied: Option<&str>,
) -> Result<(), StatusCode> {
    let Some(expected) = expected else {
        return Ok(());
    };
    let now = Instant::now();
    let mut failures = shared.pin_failures.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(&(count, last)) = failures.get(&ip) {
        if now.saturating_duration_since(last) >= PIN_LOCKOUT {
            failures.remove(&ip);
        } else if count >= MAX_PIN_FAILURES {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
    }
    let Some(supplied) = supplied else {
        return Err(StatusCode::UNAUTHORIZED);
    };
    if constant_time_str_eq(expected, supplied) {
        failures.remove(&ip);
        return Ok(());
    }
    if failures.len() > 4096 {
        failures.retain(|_, (_, last)| now.saturating_duration_since(*last) < PIN_LOCKOUT);
    }
    let entry = failures.entry(ip).or_insert((0, now));
    entry.0 += 1;
    entry.1 = now;
    Err(StatusCode::UNAUTHORIZED)
}

/// Free bytes on the filesystem holding `dir` (or its nearest existing parent).
#[cfg(unix)]
fn available_space(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let mut probe = dir;
    while !probe.exists() {
        probe = probe.parent()?;
    }
    let c_path = std::ffi::CString::new(probe.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c_path` is a valid NUL-terminated string and `st` is a writable statvfs.
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut st) } != 0 {
        return None;
    }
    #[allow(clippy::unnecessary_cast)]
    Some((st.f_bavail as u64).saturating_mul(st.f_frsize as u64))
}

#[cfg(not(unix))]
fn available_space(_dir: &Path) -> Option<u64> {
    None
}

#[derive(Clone)]
pub struct GlideSendServer {
    shared: Arc<SharedServerState>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PinQuery {
    pin: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UploadQuery {
    session_id: Option<String>,
    file_id: Option<String>,
    token: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CancelQuery {
    // Optional to handle LocalSend clients omitting `sessionId` (localsend/protocol#28).
    session_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DownloadQuery {
    session_id: Option<String>,
    file_id: Option<String>,
}

impl GlideSendServer {
    pub fn new(cfg: ServerConfig, event_tx: mpsc::UnboundedSender<ServerEvent>) -> Self {
        Self {
            shared: Arc::new(SharedServerState {
                cfg: RwLock::new(cfg),
                active_upload: RwLock::new(None),
                web_share_files: RwLock::new(Vec::new()),
                web_share_sessions: RwLock::new(HashMap::new()),
                rename_lock: std::sync::Mutex::new(()),
                event_tx,
                pin_failures: std::sync::Mutex::new(HashMap::new()),
                connections: Arc::new(ConnLimiter::default()),
            }),
        }
    }

    pub async fn set_web_share_files(&self, files: Vec<QueuedFile>) {
        let has_files = !files.is_empty();
        *self.shared.web_share_files.write().await = files;
        self.shared.web_share_sessions.write().await.clear();
        self.shared.cfg.write().await.self_info.download = has_files;
    }

    pub async fn update_auto_accept(&self, auto_accept: bool) {
        self.shared.cfg.write().await.auto_accept = auto_accept;
    }

    pub async fn update_pin(&self, pin: Option<String>) {
        let clean = pin.map(|p| p.trim().to_string()).filter(|p| !p.is_empty());
        self.shared.cfg.write().await.pin = clean;
        self.shared.web_share_sessions.write().await.clear();
    }

    pub async fn update_alias(&self, alias: String) {
        let trimmed = alias.trim();
        if !trimmed.is_empty() {
            self.shared.cfg.write().await.self_info.alias = trimmed.to_string();
        }
    }

    /// Cancels any active incoming upload session, aborts running stream handlers, removes all
    /// temporary `.part` files, and emits `ServerEvent::SessionCancelled`.
    pub async fn cancel_active_session(&self) {
        terminate_active_upload_session(&self.shared).await;
    }

    pub async fn serve(&self) -> Result<(), GlideSendError> {
        let (bind_addr, protocol, tls_identity, tuning) = {
            let guard = self.shared.cfg.read().await;
            (
                guard.bind_addr,
                guard.self_info.protocol,
                guard.tls_identity.clone(),
                guard.tuning.clone(),
            )
        };

        let tls_acceptor = if protocol == ProtocolType::Https {
            let id = tls_identity.ok_or_else(|| {
                GlideSendError::Protocol("HTTPS enabled without TlsIdentity".to_string())
            })?;
            let server_cfg = build_rustls_server_config(&id)?;
            Some(TlsAcceptor::from(server_cfg))
        } else {
            None
        };

        let listener = TcpListener::bind(bind_addr).await?;
        let app_router = build_router(self.shared.clone());

        // Spawn idle-session & expired Web Share token reaper.
        let reaper_state = Arc::downgrade(&self.shared);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_millis(500));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                interval.tick().await;
                let Some(shared) = reaper_state.upgrade() else {
                    break;
                };
                let idle_limit = shared.cfg.read().await.session_idle_timeout;
                let now = Instant::now();

                let should_expire = {
                    let guard = shared.active_upload.read().await;
                    guard
                        .as_ref()
                        .is_some_and(|s| now.saturating_duration_since(s.last_activity) > idle_limit)
                };
                if should_expire {
                    terminate_active_upload_session(&shared).await;
                }

                shared.web_share_sessions.write().await.retain(|_, exp| *exp > now);
            }
        });

        loop {
            let (tcp_stream, peer_addr) = match listener.accept().await {
                Ok(conn) => conn,
                Err(err) => {
                    // EMFILE / ECONNABORTED and friends are temporary: keep serving.
                    tracing::warn!("accept failed: {err}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            let Some(permit) = self.shared.connections.try_acquire(peer_addr.ip()) else {
                drop(tcp_stream);
                continue;
            };
            if tuning.tcp_nodelay {
                let _ = tcp_stream.set_nodelay(true);
            }

            let router = app_router.clone();
            let acceptor = tls_acceptor.clone();

            tokio::spawn(async move {
                let _permit = permit;
                // Upstream LocalSend serves HTTP/1.1 only (`serve_connection`, NOT `_with_upgrades`).
                let conn_builder = AutoConnBuilder::new(TokioExecutor::new()).http1_only();
                let peer_ip = peer_addr.ip();
                let service = hyper::service::service_fn(
                    move |mut req: hyper::Request<hyper::body::Incoming>| {
                        let router = router.clone();
                        async move {
                            req.extensions_mut().insert(PeerIp(peer_ip));
                            let axum_req = req.map(Body::new);
                            router.oneshot(axum_req).await
                        }
                    },
                );

                if let Some(tls) = acceptor {
                    let handshake =
                        tokio::time::timeout(TLS_HANDSHAKE_TIMEOUT, tls.accept(tcp_stream)).await;
                    if let Ok(Ok(tls_stream)) = handshake {
                        let io = TokioIo::new(tls_stream);
                        let _ = conn_builder.serve_connection(io, service).await;
                    }
                } else {
                    let io = TokioIo::new(tcp_stream);
                    let _ = conn_builder.serve_connection(io, service).await;
                }
            });
        }
    }
}

async fn terminate_active_upload_session(shared: &Arc<SharedServerState>) {
    let taken = shared.active_upload.write().await.take();
    if let Some(session) = taken {
        session.cancelled.store(true, Ordering::Release);
        session.cancel_notify.notify_waiters();
        for part_path in session.in_flight_temp_paths.into_values() {
            let _ = tokio::fs::remove_file(part_path).await;
        }
        let _ = shared
            .event_tx
            .send(ServerEvent::SessionCancelled { session_id: session.session_id });
    }
}

fn build_router(shared: Arc<SharedServerState>) -> Router {
    Router::new()
        .route("/", get(handle_web_portal))
        .route("/api/localsend/v2/info", get(handle_info))
        .route("/api/localsend/v1/info", get(handle_info))
        .route("/api/localsend/v2/register", post(handle_register))
        .route("/api/localsend/v1/register", post(handle_register))
        .route("/api/localsend/v2/prepare-upload", post(handle_prepare_upload))
        .route("/api/localsend/v2/upload", post(handle_upload))
        .route("/api/localsend/v2/cancel", post(handle_cancel))
        .route("/api/localsend/v2/prepare-download", post(handle_prepare_download))
        .route("/api/localsend/v2/download", get(handle_download))
        .with_state(shared)
}

async fn handle_info(State(shared): State<Arc<SharedServerState>>) -> Json<InfoResponseDto> {
    let cfg = shared.cfg.read().await;
    Json(InfoResponseDto::from(&cfg.self_info))
}

async fn handle_register(
    State(shared): State<Arc<SharedServerState>>,
    Extension(PeerIp(peer_ip)): Extension<PeerIp>,
    Json(reg): Json<RegisterDto>,
) -> Json<InfoResponseDto> {
    let cfg = shared.cfg.read().await;
    if !constant_time_hex_eq(&reg.fingerprint, &cfg.self_info.fingerprint) {
        let peer = PeerDevice::from_register(reg, peer_ip);
        let _ = shared.event_tx.send(ServerEvent::PeerRegistered(peer));
    }
    Json(InfoResponseDto::from(&cfg.self_info))
}

async fn handle_prepare_upload(
    State(shared): State<Arc<SharedServerState>>,
    Extension(PeerIp(peer_ip)): Extension<PeerIp>,
    Query(pin_query): Query<PinQuery>,
    Json(req): Json<PrepareUploadRequestDto>,
) -> Response {
    if req.files.is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }

    let (required_pin, auto_accept) = {
        let cfg = shared.cfg.read().await;
        (cfg.pin.clone(), cfg.auto_accept)
    };

    if let Err(status) =
        check_pin(&shared, peer_ip, required_pin.as_deref(), pin_query.pin.as_deref())
    {
        return status.into_response();
    }

    if shared.active_upload.read().await.is_some() {
        return StatusCode::CONFLICT.into_response();
    }

    let session_id = uuid::Uuid::new_v4().to_string();
    let peer = PeerDevice::from_register(req.info, peer_ip);

    let decision = if auto_accept {
        IncomingSessionDecision::AcceptAll
    } else {
        let (tx, rx) = oneshot::channel();
        let mut sorted_files: Vec<FileDto> = req.files.values().cloned().collect();
        sorted_files.sort_by(|a, b| a.file_name.cmp(&b.file_name));
        if shared
            .event_tx
            .send(ServerEvent::IncomingTransferRequest {
                session_id: session_id.clone(),
                peer,
                files: sorted_files,
                decision_tx: tx,
            })
            .is_err()
        {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        match tokio::time::timeout(Duration::from_secs(120), rx).await {
            Ok(Ok(d)) => d,
            _ => IncomingSessionDecision::Reject,
        }
    };

    let accepted_ids: HashSet<String> = match decision {
        IncomingSessionDecision::AcceptAll => req.files.keys().cloned().collect(),
        IncomingSessionDecision::AcceptSelected(ids) => ids,
        IncomingSessionDecision::Reject => return StatusCode::FORBIDDEN.into_response(),
    };

    if accepted_ids.is_empty() {
        return StatusCode::NO_CONTENT.into_response();
    }

    let mut tokens = HashMap::with_capacity(accepted_ids.len());
    let mut accepted_files = HashMap::with_capacity(accepted_ids.len());
    for file_id in accepted_ids {
        if let Some(dto) = req.files.get(&file_id) {
            tokens.insert(file_id.clone(), uuid::Uuid::new_v4().to_string());
            accepted_files.insert(file_id, dto.clone());
        }
    }

    let incoming_bytes: u64 = accepted_files.values().map(|f| f.size).sum();
    let dest_dir = shared.cfg.read().await.destination_dir.clone();
    let free = tokio::task::spawn_blocking(move || available_space(&dest_dir)).await.ok().flatten();
    if free.is_some_and(|free| free < incoming_bytes.saturating_add(FREE_SPACE_MARGIN)) {
        return StatusCode::INSUFFICIENT_STORAGE.into_response();
    }

    let mut session_guard = shared.active_upload.write().await;
    if session_guard.is_some() {
        return StatusCode::CONFLICT.into_response();
    }
    *session_guard = Some(ActiveUploadSession {
        session_id: session_id.clone(),
        peer_ip,
        files: accepted_files,
        tokens: tokens.clone(),
        in_flight_temp_paths: HashMap::new(),
        last_activity: Instant::now(),
        cancelled: Arc::new(AtomicBool::new(false)),
        cancel_notify: Arc::new(Notify::new()),
    });
    drop(session_guard);

    Json(PrepareUploadResponseDto { session_id, files: tokens }).into_response()
}

async fn cleanup_failed_upload_part(
    shared: &Arc<SharedServerState>,
    file_id: &str,
    temp_path: &Path,
) {
    let _ = tokio::fs::remove_file(temp_path).await;
    let mut guard = shared.active_upload.write().await;
    if let Some(session) = guard.as_mut() {
        session.in_flight_temp_paths.remove(file_id);
    }
}

async fn handle_upload(
    State(shared): State<Arc<SharedServerState>>,
    Extension(PeerIp(peer_ip)): Extension<PeerIp>,
    Query(query): Query<UploadQuery>,
    req: Request,
) -> Response {
    let (Some(session_id), Some(file_id), Some(token)) =
        (query.session_id, query.file_id, query.token)
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };

    let (file_dto, cancel_flag, cancel_notify) = {
        let mut guard = shared.active_upload.write().await;
        let Some(session) = guard.as_mut() else {
            return StatusCode::FORBIDDEN.into_response();
        };
        if session.session_id != session_id
            || session.peer_ip != peer_ip
            || session.cancelled.load(Ordering::Acquire)
        {
            return StatusCode::FORBIDDEN.into_response();
        }
        let Some(expected_tok) = session.tokens.get(&file_id) else {
            return StatusCode::FORBIDDEN.into_response();
        };
        if !constant_time_hex_eq(expected_tok, &token) {
            return StatusCode::FORBIDDEN.into_response();
        }
        let Some(dto) = session.files.get(&file_id).cloned() else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        session.last_activity = Instant::now();
        (dto, session.cancelled.clone(), session.cancel_notify.clone())
    };

    // P0-5: Validate Content-Length upfront before creating or writing any file on disk.
    if let Some(cl_header) = req.headers().get(header::CONTENT_LENGTH) {
        let Ok(cl_str) = cl_header.to_str() else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        let Ok(declared_cl) = cl_str.trim().parse::<u64>() else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        if declared_cl > file_dto.size {
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        }
        if declared_cl != file_dto.size {
            return StatusCode::BAD_REQUEST.into_response();
        }
    }

    let dest_dir = shared.cfg.read().await.destination_dir.clone();

    let safe_leaf = crate::sanitize::sanitize_file_name(&file_dto.file_name);
    let temp_name = format!(".{safe_leaf}.{}.glidesend.part", uuid::Uuid::new_v4());
    let temp_path = dest_dir.join(temp_name);

    {
        let mut guard = shared.active_upload.write().await;
        let Some(session) = guard.as_mut() else {
            return StatusCode::FORBIDDEN.into_response();
        };
        if session.cancelled.load(Ordering::Acquire) {
            return StatusCode::FORBIDDEN.into_response();
        }
        session.in_flight_temp_paths.insert(file_id.clone(), temp_path.clone());
    }

    // Disk writes happen on a blocking thread fed through a bounded queue (no extra copies),
    // so writing overlaps TLS decryption of the next chunks.
    let mut writer = FileWriter::create(temp_path.clone(), WRITE_QUEUE_CHUNKS);
    let mut hasher = file_dto.sha256.as_ref().map(|_| Sha256::new());

    let mut body_stream = req.into_body().into_data_stream();
    let mut received_bytes: u64 = 0;
    let mut last_reported_bytes: u64 = 0;
    let mut last_activity_bytes: u64 = 0;

    let failure: Option<StatusCode> = loop {
        if cancel_flag.load(Ordering::Acquire) {
            break Some(StatusCode::FORBIDDEN);
        }

        let next_chunk = tokio::select! {
            _ = cancel_notify.notified() => break Some(StatusCode::FORBIDDEN),
            item = body_stream.next() => item,
        };

        let Some(chunk_res) = next_chunk else {
            break None;
        };
        let Ok(chunk) = chunk_res else {
            break Some(StatusCode::BAD_REQUEST);
        };

        let next_total = received_bytes.saturating_add(chunk.len() as u64);
        if next_total > file_dto.size {
            break Some(StatusCode::PAYLOAD_TOO_LARGE);
        }
        if let Some(h) = hasher.as_mut() {
            h.update(&chunk);
        }
        if writer.write(chunk).await.is_err() {
            break Some(StatusCode::INTERNAL_SERVER_ERROR);
        }
        received_bytes = next_total;

        if received_bytes - last_activity_bytes >= 2 * 1024 * 1024 {
            last_activity_bytes = received_bytes;
            if let Some(session) = shared.active_upload.write().await.as_mut() {
                if session.session_id == session_id {
                    session.last_activity = Instant::now();
                }
            }
        }

        if received_bytes - last_reported_bytes >= 256 * 1024 || received_bytes == file_dto.size {
            last_reported_bytes = received_bytes;
            let _ = shared.event_tx.send(ServerEvent::FileProgress {
                session_id: session_id.clone(),
                file_id: file_id.clone(),
                file_name: file_dto.file_name.clone(),
                received_bytes,
                total_bytes: file_dto.size,
            });
        }
    };

    let failure = failure.or((received_bytes != file_dto.size).then_some(StatusCode::BAD_REQUEST));
    if let Some(status) = failure {
        writer.abort().await;
        cleanup_failed_upload_part(&shared, &file_id, &temp_path).await;
        return status.into_response();
    }

    if writer.finish().await.is_err() {
        cleanup_failed_upload_part(&shared, &file_id, &temp_path).await;
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    }

    if cancel_flag.load(Ordering::Acquire) {
        cleanup_failed_upload_part(&shared, &file_id, &temp_path).await;
        return StatusCode::FORBIDDEN.into_response();
    }

    if let (Some(expected_hex), Some(h)) = (file_dto.sha256.as_deref(), hasher) {
        let digest = h.finalize();
        let mut actual_hex = String::with_capacity(64);
        for b in digest {
            use std::fmt::Write;
            let _ = write!(&mut actual_hex, "{b:02x}");
        }
        if !constant_time_hex_eq(expected_hex, &actual_hex) {
            cleanup_failed_upload_part(&shared, &file_id, &temp_path).await;
            return StatusCode::UNPROCESSABLE_ENTITY.into_response();
        }
    }

    // Pick the final name and rename in one blocking step. The lock keeps two uploads from
    // choosing the same "name (1).ext".
    let rename_shared = shared.clone();
    let (rename_dest, rename_temp, rename_name) =
        (dest_dir.clone(), temp_path.clone(), file_dto.file_name.clone());
    let renamed = tokio::task::spawn_blocking(move || -> std::io::Result<PathBuf> {
        let _guard = rename_shared.rename_lock.lock().unwrap_or_else(|p| p.into_inner());
        let resolved = resolve_non_colliding_path(&rename_dest, &rename_name)?;
        std::fs::rename(&rename_temp, &resolved)?;
        Ok(resolved)
    })
    .await;
    let final_path = match renamed {
        Ok(Ok(p)) => p,
        _ => {
            cleanup_failed_upload_part(&shared, &file_id, &temp_path).await;
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
    };

    let _ = shared.event_tx.send(ServerEvent::FileCompleted {
        session_id: session_id.clone(),
        file_id: file_id.clone(),
        saved_path: final_path,
    });

    {
        let mut guard = shared.active_upload.write().await;
        if let Some(session) = guard.as_mut() {
            if session.session_id == session_id {
                session.last_activity = Instant::now();
                session.in_flight_temp_paths.remove(&file_id);
                session.tokens.remove(&file_id);
                if session.tokens.is_empty() {
                    *guard = None;
                }
            }
        }
    }

    StatusCode::OK.into_response()
}

async fn handle_cancel(
    State(shared): State<Arc<SharedServerState>>,
    Extension(PeerIp(peer_ip)): Extension<PeerIp>,
    Query(query): Query<CancelQuery>,
) -> Response {
    {
        let guard = shared.active_upload.read().await;
        let Some(session) = guard.as_ref() else {
            return StatusCode::OK.into_response();
        };
        if session.peer_ip != peer_ip {
            return StatusCode::FORBIDDEN.into_response();
        }
        if let Some(req_sid) = query.session_id.as_deref() {
            if !req_sid.is_empty() && req_sid != session.session_id {
                return StatusCode::FORBIDDEN.into_response();
            }
        }
    }

    terminate_active_upload_session(&shared).await;
    StatusCode::OK.into_response()
}

async fn handle_prepare_download(
    State(shared): State<Arc<SharedServerState>>,
    Extension(PeerIp(peer_ip)): Extension<PeerIp>,
    Query(pin_query): Query<PinQuery>,
) -> Response {
    let files = shared.web_share_files.read().await;
    if files.is_empty() {
        return StatusCode::FORBIDDEN.into_response();
    }

    let cfg = shared.cfg.read().await;
    if let Err(status) = check_pin(&shared, peer_ip, cfg.pin.as_deref(), pin_query.pin.as_deref()) {
        return status.into_response();
    }

    let session_id = uuid::Uuid::new_v4().to_string();
    let expiry = Instant::now() + WEB_SHARE_SESSION_TTL;
    shared.web_share_sessions.write().await.insert(session_id.clone(), expiry);

    let dto_map: HashMap<String, FileDto> =
        files.iter().map(|qf| (qf.id.clone(), qf.to_dto())).collect();
    Json(PrepareDownloadResponseDto {
        info: InfoResponseDto::from(&cfg.self_info),
        session_id,
        files: dto_map,
    })
    .into_response()
}

async fn handle_download(
    State(shared): State<Arc<SharedServerState>>,
    Query(query): Query<DownloadQuery>,
) -> Response {
    let (Some(session_id), Some(file_id)) = (query.session_id, query.file_id) else {
        return StatusCode::BAD_REQUEST.into_response();
    };

    let valid_session = {
        let now = Instant::now();
        let mut sessions = shared.web_share_sessions.write().await;
        sessions.retain(|_, exp| *exp > now);
        sessions.keys().any(|k| constant_time_hex_eq(k, &session_id))
    };
    if !valid_session {
        return StatusCode::FORBIDDEN.into_response();
    }

    let target = {
        let files = shared.web_share_files.read().await;
        files.iter().find(|f| f.id == file_id).cloned()
    };
    let Some(qf) = target else {
        return StatusCode::NOT_FOUND.into_response();
    };

    let io_chunk = shared.cfg.read().await.tuning.io_chunk_bytes;
    let Ok(stream) = qf.source.open_stream(io_chunk.max(64 * 1024), 4).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };

    let encoded_name =
        utf8_percent_encode(qf.source.display_name(), NON_ALPHANUMERIC).to_string();
    let content_disp = format!("attachment; filename*=UTF-8''{encoded_name}");

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, qf.source.mime_type())
        .header(header::CONTENT_LENGTH, qf.source.size().to_string())
        .header(header::CONTENT_DISPOSITION, content_disp)
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// Serves a zero-secret HTML shell; browser JS calls `POST /api/localsend/v2/prepare-download`
/// (supplying `?pin=...` when required) to obtain a freshly minted ephemeral session token.
async fn handle_web_portal(State(shared): State<Arc<SharedServerState>>) -> Response {
    let has_files = !shared.web_share_files.read().await.is_empty();
    if !has_files {
        let empty_html = concat!(
            "<!doctype html><html><head><meta charset='utf-8'><title>GlideSend</title></head>",
            "<body style='font-family:system-ui;background:#0f172a;color:#e2e8f0;",
            "padding:2rem;text-align:center'>",
            "<h2>GlideSend Ready</h2><p>Web Share currently has no active files.</p>",
            "</body></html>",
        );
        return Html(empty_html.to_string()).into_response();
    }

    let pin_required = shared.cfg.read().await.pin.is_some();
    let display_style = if pin_required { "flex" } else { "none" };

    let page = format!(
        concat!(
            "<!doctype html><html dir='auto'><head><meta charset='utf-8'>",
            "<meta name='viewport' content='width=device-width,initial-scale=1'>",
            "<title>GlideSend — Web Share</title></head>",
            "<body style='font-family:system-ui;background:#0f172a;color:#f8fafc;",
            "max-width:680px;margin:2rem auto;padding:0 1rem;'>",
            "<h1>GlideSend Web Share</h1>",
            "<div id='pin-box' style='display:{display_style};gap:8px;margin:1rem 0;'>",
            "<input id='pin' type='password' placeholder='PIN' ",
            "style='padding:8px 12px;border-radius:8px;border:1px solid #334155;",
            "background:#1e293b;color:#fff;'>",
            "<button onclick='loadFiles()' style='background:#3b82f6;color:#fff;",
            "border:none;padding:8px 16px;border-radius:8px;cursor:pointer;'>Unlock</button>",
            "</div>",
            "<p id='msg' style='color:#fca5a5'></p>",
            "<ul id='files' style='list-style:none;padding:0'></ul>",
            "<script>",
            "async function loadFiles(){{",
            "const p=document.getElementById('pin').value;",
            "const q=p?('?pin='+encodeURIComponent(p)):'';",
            "const r=await fetch('/api/localsend/v2/prepare-download'+q,{{method:'POST'}});",
            "if(r.status===429){{",
            "document.getElementById('msg').textContent='Too many wrong PINs. Try again later.';return;}}",
            "if(r.status===401){{",
            "document.getElementById('pin-box').style.display='flex';",
            "document.getElementById('msg').textContent='PIN required or invalid.';return;}}",
            "if(!r.ok){{document.getElementById('msg').textContent='Error '+r.status;return;}}",
            "document.getElementById('msg').textContent='';",
            "const d=await r.json();const ul=document.getElementById('files');ul.innerHTML='';",
            "for(const f of Object.values(d.files)){{",
            "const li=document.createElement('li');",
            "li.style='display:flex;justify-content:space-between;padding:12px 16px;",
            "background:#1e293b;border-radius:12px;margin-bottom:10px;';",
            "const a=document.createElement('a');",
            "a.href='/api/localsend/v2/download?sessionId='+encodeURIComponent(d.sessionId)",
            "+'&fileId='+encodeURIComponent(f.id);",
            "a.textContent='Download';a.style='color:#60a5fa';",
            "const sp=document.createElement('span');sp.textContent=f.fileName;",
            "li.appendChild(sp);li.appendChild(a);ul.appendChild(li);}}}}",
            "if({auto_load})loadFiles();",
            "</script></body></html>",
        ),
        display_style = display_style,
        auto_load = if pin_required { "false" } else { "true" }
    );
    Html(page).into_response()
}
