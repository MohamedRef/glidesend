use axum::body::{Body, BodyDataStream, Bytes, HttpBody};
use axum::extract::{DefaultBodyLimit, Extension, Query, Request, State};
use axum::http::{header, HeaderMap, Method, StatusCode};
use axum::middleware::{from_fn, Next};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{ready, Stream, StreamExt};
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder as AutoConnBuilder;
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::net::TcpListener;

use crate::folder::{DocumentFolder, Folder};
use tokio::sync::{mpsc, oneshot, Notify, RwLock};
use tokio::time::Instant;
use tokio_rustls::TlsAcceptor;
use tokio_util::sync::{CancellationToken, DropGuard};
use tower::ServiceExt;

use crate::crypto::{
    build_rustls_server_config, build_rustls_server_config_asking_client_cert, cert_fingerprint_sha256,
    constant_time_hex_eq, constant_time_str_eq, TlsIdentity,
};
use crate::error::GlideSendError;
use crate::io::{check_size_limit, flush_many, flush_to_drive, FileWriter};
use crate::leftovers::is_temp_name;
use crate::model::{
    DeviceType, FileDto, InfoResponseDto, PeerDevice, PrepareDownloadResponseDto, PrepareUploadRequestDto,
    PrepareUploadResponseDto, ProtocolType, QueuedFile, RegisterDto, TransferTuningConfig,
};

const WEB_SHARE_SESSION_TTL: Duration = Duration::from_secs(3600);
/// Network chunks (usually 16 KiB TLS records) that may wait for the disk per upload.
const WRITE_QUEUE_CHUNKS: usize = 512;
/// Wrong PINs allowed per IP before it is locked out (upstream LocalSend allows 3).
const MAX_PIN_FAILURES: u32 = 5;
/// Wrong PINs from all addresses together within [`PIN_LOCKOUT`] before every PIN attempt
/// waits: one machine can take many addresses on a LAN, each with its own few tries.
const MAX_PIN_FAILURES_ALL: u32 = 30;
/// The longest text a request may carry in `preview` (a message). A longer one would sit in
/// the history of the receiving app, loaded at every start; GlideSend sends texts past 4 KiB
/// as a file.
pub const MAX_PREVIEW_BYTES: usize = 256 * 1024;
/// Messages taken without asking (Quick Save on) from one address in a minute.
const MESSAGES_PER_MINUTE: u32 = 30;
const PIN_LOCKOUT: Duration = Duration::from_secs(300);
/// Connection limits (upstream LocalSend: 64 total, 8 per IP).
const MAX_CONNECTIONS: usize = 128;
const MAX_CONNECTIONS_PER_IP: usize = 16;
/// A TLS client must finish its handshake within this time.
const TLS_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a request waits here for the user to accept or decline it.
pub const ANSWER_WAIT: Duration = Duration::from_secs(120);

/// Web Share visits kept at once.
const MAX_WEB_SHARE_SESSIONS: usize = 256;

/// How long a request's head may take to arrive on a connection.
const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(120);
/// Header on the 403 for a request nobody answered in time, so a GlideSend sender says "did
/// not answer" instead of "declined". LocalSend ignores it.
pub const NO_ANSWER_HEADER: &str = "x-glidesend-no-answer";
/// Header on the 204 for a request whose files are all here already, so a GlideSend sender
/// counts them as delivered instead of declined. For LocalSend a 204 is a finished transfer.
pub const ALREADY_HERE_HEADER: &str = "x-glidesend-already-here";
/// Header on a 403 to an upload whose transfer broke off here (nothing came for too long, or
/// the sender is back at another address), which a sender may go on with. A 403 without it
/// means that someone here cancelled.
pub const BROKE_OFF_HEADER: &str = "x-glidesend-broke-off";
/// Header on the 429 for messages that come too fast: the seconds until more are taken. A 429
/// without it is about wrong PINs. LocalSend ignores it.
pub const WAIT_HEADER: &str = "x-glidesend-wait";
/// Header on the 410 for a file that could not be saved: this receiver takes the other files of
/// the transfer all the same. An older one closed a transfer whose other files had all come
/// without a word, and its message there never ended.
pub const REST_GOES_ON_HEADER: &str = "x-glidesend-rest-goes-on";
/// Header on a 507 (not enough space): the bytes this receiver can take, so a GlideSend sender
/// can say how much fits. LocalSend ignores it.
pub const ROOM_HEADER: &str = "x-glidesend-room";
/// Free space kept in reserve when checking whether incoming files fit.
const FREE_SPACE_MARGIN: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
struct PeerIp(IpAddr);

/// The SHA-256 fingerprint of the certificate the sender proved it holds (HTTPS with a client
/// certificate), or `None`.
#[derive(Clone)]
struct PeerCert(Option<String>);

#[derive(Debug, Clone)]
pub enum IncomingSessionDecision {
    AcceptAll,
    AcceptSelected(HashSet<String>),
    /// Every file is here already, so none is taken: the sender is told that, not "declined".
    AlreadyHere,
    Reject,
}

#[derive(Debug)]
pub enum ServerEvent {
    PeerRegistered(PeerDevice),
    IncomingTransferRequest {
        session_id: String,
        peer: PeerDevice,
        /// The sender's TLS certificate matches the fingerprint it reports. Without that, the
        /// fingerprint, alias and everything else in `peer` are only what the sender claims.
        proven: bool,
        files: Vec<FileDto>,
        decision_tx: oneshot::Sender<IncomingSessionDecision>,
        /// The earlier session this one goes on from: it broke before all of its files
        /// had come (see `SessionStopped`). The app shows both as one transfer.
        continues: Option<String>,
        /// Bytes this device can take for the request now: free space less what other
        /// transfers still need and a safety margin. `None` where it cannot be told. When the
        /// files do not fit, even a sender let in without asking is asked about, so the user
        /// can choose what to take.
        room: Option<u64>,
    },
    /// An accepted request could not start: the files taken no longer fit (the space went
    /// between the question and the answer). The sender is told the same.
    NoRoom {
        session_id: String,
        needed: u64,
        room: u64,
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
        /// Nothing new was kept: `saved_path` is a file that was here before with the same bytes
        /// (see [`GlideSendServer::update_known_copies`]).
        already_here: bool,
    },
    SessionCancelled {
        session_id: String,
    },
    /// A file that was coming in could not be written or named here, and its sender was told.
    /// Files of the transfer may go on coming; how it ended follows as `SessionStopped` or
    /// `SessionCancelled`.
    FileNotSaved {
        session_id: String,
        file_id: String,
        file_name: String,
        reason: NotSavedReason,
    },
    /// A transfer the sender broke off (it ended it, sent a new one or went quiet). What came of
    /// its files is kept for an hour, so that its sender can go on from where it stopped; a
    /// session that does says so in `continues`.
    SessionStopped {
        session_id: String,
    },
    /// A transfer was accepted (by the user or by Quick Save) and its files may now arrive.
    /// `files` lists only the accepted files.
    SessionStarted {
        session_id: String,
        peer: PeerDevice,
        /// As in `IncomingTransferRequest`.
        proven: bool,
        files: Vec<FileDto>,
        /// As in `IncomingTransferRequest`.
        continues: Option<String>,
    },
    /// A file of a started session goes on from what a broken transfer of it left here:
    /// `from_bytes` of it were on disk before this session. Comes after `SessionStarted` and
    /// before the file's first `FileProgress`, whose counts include those bytes.
    FileResumed {
        session_id: String,
        file_id: String,
        from_bytes: u64,
    },
    /// A text message came in and was taken without asking (Quick Save). A message is a
    /// request with one text file whose text is in `preview`, as LocalSend sends one; nothing
    /// is uploaded. A message that is asked about arrives as `IncomingTransferRequest`, and
    /// accepting it likewise uploads nothing.
    MessageReceived {
        peer: PeerDevice,
        /// As in `IncomingTransferRequest`.
        proven: bool,
        file: FileDto,
    },
}

/// Why a file could not be saved here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotSavedReason {
    /// The drive is full: the transfer's unfinished files need `needed` bytes and have `room`.
    NoRoom {
        needed: u64,
        room: u64,
    },
    /// The folder or its drive is read-only, or this app may not write there.
    NotAllowed,
    /// The folder is gone, or its drive was unplugged or stopped working.
    DriveGone,
    /// The drive takes no file this large (FAT32 ends at 4 GiB).
    TooBig,
    Other,
}

impl NotSavedReason {
    /// What a write that failed with `err` means; `None` for what may pass by itself (the
    /// system out of memory or open files), after which the sender may try again. A full drive
    /// is told apart before (`is_out_of_space`).
    fn of(err: &std::io::Error) -> Option<Self> {
        use std::io::ErrorKind as Kind;
        #[cfg(unix)]
        match err.raw_os_error() {
            Some(libc::EMFILE | libc::ENFILE) => return None,
            Some(libc::EIO | libc::ENXIO | libc::ENODEV) => return Some(Self::DriveGone),
            _ => {}
        }
        // Too many open files; then: path or file gone, not ready, write fault, the network
        // path or device gone, I/O error, not connected, no such device.
        #[cfg(windows)]
        match err.raw_os_error() {
            Some(4) => return None,
            Some(2 | 3 | 21 | 29 | 53 | 55 | 64 | 1117 | 1167 | 433) => return Some(Self::DriveGone),
            _ => {}
        }
        match err.kind() {
            Kind::OutOfMemory | Kind::Interrupted | Kind::WouldBlock | Kind::TimedOut => None,
            Kind::ReadOnlyFilesystem | Kind::PermissionDenied => Some(Self::NotAllowed),
            Kind::NotFound | Kind::NotADirectory | Kind::NotConnected | Kind::StaleNetworkFileHandle => {
                Some(Self::DriveGone)
            }
            Kind::FileTooLarge => Some(Self::TooBig),
            _ => Some(Self::Other),
        }
    }
}

/// LocalSend's "message request": exactly one text file, carrying its text in `preview`.
/// The receiver answers it with 204 (no upload), as LocalSend does.
fn message_of(files: &HashMap<String, FileDto>) -> Option<&FileDto> {
    let mut all = files.values();
    match (all.next(), all.next()) {
        (Some(file), None) if file.file_type.starts_with("text/") && file.preview.is_some() => Some(file),
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub struct ServerConfig {
    pub bind_addr: SocketAddr,
    pub destination_dir: PathBuf,
    /// Set when `destination_dir` is written through a document provider (a folder chosen with
    /// Android's folder picker), see [`crate::folder`].
    pub documents: Option<Arc<dyn DocumentFolder>>,
    pub self_info: RegisterDto,
    pub pin: Option<String>,
    pub auto_accept: bool,
    pub tuning: TransferTuningConfig,
    pub tls_identity: Option<TlsIdentity>,
    pub session_idle_timeout: Duration,
}

impl ServerConfig {
    /// The folder received files go to now.
    pub fn folder(&self) -> Folder {
        Folder { dir: self.destination_dir.clone(), documents: self.documents.clone() }
    }
}

struct ActiveUploadSession {
    session_id: String,
    /// Where this transfer's files go: the folder of the moment it was accepted.
    folder: Folder,
    peer_ip: IpAddr,
    /// The sender's fingerprint (lowercase hex) when its TLS certificate proves it, else None.
    owner: Option<String>,
    /// Taken without asking anyone.
    unasked: bool,
    files: HashMap<String, FileDto>,
    tokens: HashMap<String, String>,
    in_flight_temp_paths: HashMap<String, PathBuf>,
    /// Files arriving as several byte ranges over parallel connections (GlideSend senders).
    parted: HashMap<String, PartedFile>,
    /// Files arriving whole, as one request each.
    whole: HashMap<String, Arrival>,
    /// Files the disk had no room for. The answer that says so can be lost with its connection
    /// while the bytes still come; the sender's question about it is then answered the same.
    no_room: HashSet<String>,
    /// Files that could not be written or named (see [`not_saved`]). Every later request for one
    /// is answered 410 Gone, which the sender does not retry: a retried part must not start the
    /// file over and come back 200, as if it had been saved.
    failed: HashSet<String>,
    /// Files under their name already whose request is not answered yet. The last file of the
    /// session waits for `flushes` (see [`finalize_received_file`]).
    named: usize,
    flushes: Arc<Flushes>,
    /// Held while the file for the parts of one is made (see [`make_parted_file`]).
    making: Arc<tokio::sync::Mutex<()>>,
    last_activity: Instant,
    cancelled: Arc<AtomicBool>,
    cancel_notify: Arc<Notify>,
}

impl ActiveUploadSession {
    /// Whether a request is still sending bytes for this session.
    fn has_running_upload(&self) -> bool {
        // A parted file keeps its temp path registered between its requests; any other
        // registered temp path is a whole-file upload in progress.
        self.in_flight_temp_paths.keys().any(|id| !self.parted.contains_key(id))
            || self.parted.values().any(|p| !p.in_flight.is_empty())
    }

    /// Bytes of its unfinished files that reached the disk.
    fn received(&self) -> u64 {
        let parted = self.parted.values().map(|p| &p.progress);
        let whole = self.whole.values().map(|a| &a.received);
        parted.chain(whole).map(|n| n.load(Ordering::Relaxed)).fold(0, u64::saturating_add)
    }

    /// Bytes of its files that are still to come.
    fn outstanding(&self) -> u64 {
        let unfinished = self.tokens.keys().filter_map(|id| self.files.get(id)).map(|f| f.size);
        unfinished.fold(0, u64::saturating_add).saturating_sub(self.received())
    }
}

/// Files smaller than this reach the drive beside the uploads (see [`Flushes`]).
const FLUSH_BESIDE_BELOW: u64 = 1024 * 1024;
/// Small files flushed together, and how many such lots may be on their way at once.
const FLUSH_TOGETHER: usize = 16;
const LOTS_AT_ONCE: u32 = 2;

/// The small files of a session on their way from the system's memory to the drive. Waiting for
/// each before its answer would slow a folder of many down. They are flushed in lots beside the
/// uploads instead, and the answer to the session's last file waits for all of them: power lost
/// before that costs at most the last few lots of a transfer that had not ended. A flush that
/// fails ends the transfer at its next file.
struct Flushes {
    waiting: std::sync::Mutex<Vec<Arc<std::fs::File>>>,
    lots: Arc<tokio::sync::Semaphore>,
    failed: Arc<std::sync::Mutex<Option<std::io::Error>>>,
}

impl Flushes {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            waiting: std::sync::Mutex::default(),
            lots: Arc::new(tokio::sync::Semaphore::new(LOTS_AT_ONCE as usize)),
            failed: Arc::default(),
        })
    }

    /// Has `file` flushed in the background. Fails when an earlier file could not be.
    async fn add(&self, file: Arc<std::fs::File>) -> std::io::Result<()> {
        let lot = {
            let mut waiting = self.waiting.lock().unwrap_or_else(|p| p.into_inner());
            waiting.push(file);
            if waiting.len() < FLUSH_TOGETHER {
                Vec::new()
            } else {
                std::mem::take(&mut *waiting)
            }
        };
        self.flush(lot).await;
        self.failure()
    }

    async fn flush(&self, lot: Vec<Arc<std::fs::File>>) {
        if lot.is_empty() {
            return;
        }
        let Ok(place) = self.lots.clone().acquire_owned().await else {
            return;
        };
        let failed = self.failed.clone();
        tokio::task::spawn_blocking(move || {
            if let Err(err) = flush_many(&lot) {
                failed.lock().unwrap_or_else(|p| p.into_inner()).get_or_insert(err);
            }
            drop((lot, place));
        });
    }

    fn failure(&self) -> std::io::Result<()> {
        // The error itself cannot be copied; what is told apart by it can.
        match &*self.failed.lock().unwrap_or_else(|p| p.into_inner()) {
            Some(err) => {
                Err(err.raw_os_error().map_or_else(|| err.kind().into(), std::io::Error::from_raw_os_error))
            }
            None => Ok(()),
        }
    }

    /// Waits for every file added, and for the names in `dir` too when it is a folder on disk.
    async fn finish(&self, dir: Option<PathBuf>) -> std::io::Result<()> {
        let rest = std::mem::take(&mut *self.waiting.lock().unwrap_or_else(|p| p.into_inner()));
        self.flush(rest).await;
        let _all = self.lots.acquire_many(LOTS_AT_ONCE).await;
        self.failure()?;
        // Windows opens no folder this way, and its names are safe with the file's bytes.
        if let Some(dir) = dir.filter(|_| cfg!(unix)) {
            let _ = tokio::task::spawn_blocking(move || flush_to_drive(&std::fs::File::open(dir)?)).await;
        }
        Ok(())
    }
}

/// An upload request whose bytes are still coming in. A sender sends the same bytes again only
/// after its earlier request broke, which this side may not notice for a minute (Wi-Fi that
/// went without closing the connection). The new request then takes the place of the old one.
#[derive(Clone)]
struct Arrival {
    /// Asks the request to end.
    stop: CancellationToken,
    /// The request ended and let go of its bytes.
    ended: CancellationToken,
    /// Bytes of it that came.
    received: Arc<AtomicU64>,
}

impl Arrival {
    /// The request holds the guard until it is over.
    fn new() -> (Self, DropGuard) {
        let ended = CancellationToken::new();
        let guard = ended.clone().drop_guard();
        (Self { stop: CancellationToken::new(), ended, received: Arc::default() }, guard)
    }
}

/// How long a request waits for those it replaces to end (they finish writing what they have).
const REPLACE_WAIT: Duration = Duration::from_secs(5);

/// Ends `old` requests for bytes that are being sent again. One that does not end in time keeps
/// its bytes, and the new request is answered 409.
async fn replace_arrivals(old: Vec<Arrival>) {
    for arrival in &old {
        arrival.stop.cancel();
    }
    let all = async {
        for arrival in &old {
            arrival.ended.cancelled().await;
        }
    };
    let _ = tokio::time::timeout(REPLACE_WAIT, all).await;
}

/// How long a session must be quiet before its own sender may replace it with a new one.
const STALE_SESSION_AFTER: Duration = Duration::from_secs(2);

/// Whether a request that received `bytes` since it last marked its session active should mark
/// it again: every 2 MiB, and every half second while at least [`ACTIVE_AFTER_BYTES`] came, so
/// a slow transfer never looks quiet ([`STALE_SESSION_AFTER`]). A sender that only trickles a
/// byte now and then does not keep its session (one of the few places to send here) for good:
/// the idle reaper ends it.
fn active_again(bytes: u64, last: &mut Instant) -> bool {
    let due = bytes >= 2 * 1024 * 1024
        || (bytes >= ACTIVE_AFTER_BYTES && last.elapsed() >= Duration::from_millis(500));
    if due {
        *last = Instant::now();
    }
    due
}

/// Bytes that must come before a session counts as active again (see [`active_again`]).
const ACTIVE_AFTER_BYTES: u64 = 64 * 1024;

/// The longest an upload may send nothing at all before it is ended: a connection kept open
/// without bytes holds one of the few places to send here.
const BODY_STALL: Duration = Duration::from_secs(60);

async fn bind_receiver(addr: SocketAddr) -> std::io::Result<TcpListener> {
    // Windows defaults to IPv6-only. A wildcard IPv6 listener must also accept IPv4
    // senders. Keep explicit interface addresses and IPv4-only listeners unchanged.
    #[cfg(windows)]
    if matches!(addr.ip(), IpAddr::V6(ip) if ip.is_unspecified()) {
        let socket = tokio::net::TcpSocket::new_v6()?;
        socket2::SockRef::from(&socket).set_only_v6(false)?;
        socket.bind(addr)?;
        return socket.listen(1024);
    }
    TcpListener::bind(addr).await
}

/// The shortest time between two progress events of one upload: the app draws progress a few
/// times a second, and at Wi-Fi speeds an event per 256 KiB was hundreds a second, each taking
/// the app's state lock.
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

/// How many devices may send to this receiver at the same time. Each device has at most one
/// session; its next transfer waits until that one ends (or goes quiet, see above).
pub const MAX_INCOMING_SESSIONS: usize = 4;

/// One file being received as byte ranges. The ranges in `done` and `in_flight` never overlap,
/// so the file is complete when `done_bytes` reaches its size.
#[cfg_attr(not(any(unix, windows)), allow(dead_code))]
struct PartedFile {
    temp_path: PathBuf,
    file: Arc<std::fs::File>,
    done: Vec<(u64, u64)>,
    in_flight: Vec<InFlightPart>,
    /// The start of ranges whose requests broke off, as far as they reached the disk. Not
    /// `done`: the sender sends those ranges again whole. Kept if the transfer itself breaks.
    cut: Vec<(u64, u64)>,
    done_bytes: u64,
    /// Bytes received over all parts so far, for progress events.
    progress: Arc<AtomicU64>,
}

/// A range whose request is still arriving, with the bytes of it already on disk (counted by
/// its writer thread), so a broken transfer keeps what reached the disk.
struct InFlightPart {
    start: u64,
    end: u64,
    written: Arc<AtomicU64>,
    arrival: Arrival,
}

#[cfg_attr(not(any(unix, windows)), allow(dead_code))]
impl PartedFile {
    /// Whether some of `start..end` has arrived already.
    fn overlaps_done(&self, start: u64, end: u64) -> bool {
        self.done.iter().any(|&(s, e)| start < e && s < end)
    }

    /// The requests that are sending some of `start..end` now.
    fn arriving_in(&self, start: u64, end: u64) -> Vec<Arrival> {
        self.in_flight.iter().filter(|p| start < p.end && p.start < end).map(|p| p.arrival.clone()).collect()
    }

    /// Whether every byte of `start..end` has arrived already (done ranges never overlap).
    fn has(&self, start: u64, end: u64) -> bool {
        let covered: u64 = self.done.iter().map(|&(s, e)| e.min(end).saturating_sub(s.max(start))).sum();
        covered == end - start
    }

    fn drop_in_flight(&mut self, start: u64, end: u64) {
        self.in_flight.retain(|p| (p.start, p.end) != (start, end));
    }
}

/// How long a file that a broken transfer left unfinished is kept, so that its sender can
/// continue it from where it stopped instead of sending it all again.
const KEEP_UNFINISHED_FOR: Duration = Duration::from_secs(60 * 60);
/// At most this many unfinished files are kept; past that the oldest is deleted.
const MAX_UNFINISHED_KEPT: usize = 16;

/// A file a GlideSend sender was sending in parts when its transfer broke: the sender ended the
/// session, sent a new one, or went quiet. Only that sender (proven by its TLS certificate)
/// can continue it, with the same file name and size, and only when it asks to continue.
struct UnfinishedFile {
    owner: String,
    /// The session it was arriving in.
    session_id: String,
    file_name: String,
    size: u64,
    /// When the sender's file last changed, as it said ([`FileDto::modified`]).
    modified: Option<u64>,
    folder: Folder,
    temp_path: PathBuf,
    file: Arc<std::fs::File>,
    done: Vec<(u64, u64)>,
    /// Ranges whose requests were cut, with the bytes of each that reached the disk. Read when
    /// the file is taken up again, by which time their writers have stopped.
    cut: Vec<InFlightPart>,
    kept_at: Instant,
}

impl UnfinishedFile {
    /// Whether this is what `owner` left of the file `dto`: same name, size and change time.
    fn is_for(&self, owner: &str, dto: &FileDto) -> bool {
        self.owner == owner
            && self.file_name == dto.file_name
            && self.size == dto.size
            && self.modified == dto.modified
    }

    /// The ranges on disk, sorted and merged.
    fn ranges_on_disk(&self) -> Vec<(u64, u64)> {
        let cut = self.cut.iter().filter_map(|p| {
            let written = p.written.load(Ordering::Acquire).min(p.end - p.start);
            (written > 0).then_some((p.start, p.start + written))
        });
        merge_ranges(self.done.iter().copied().chain(cut).collect())
    }
}

/// How often the destination folder is checked for temp files nothing will finish.
const SWEEP_EVERY: Duration = Duration::from_secs(10 * 60);

/// A new temp file name for receiving `file_name` (see `leftovers::temp_name`), with the
/// name cut to at most [`TEMP_NAME_KEEPS`] bytes so the whole stays within the 255 bytes a file
/// name may have.
fn temp_part_name(file_name: &str) -> String {
    let mut leaf = crate::sanitize::sanitize_file_name(file_name);
    if leaf.len() > TEMP_NAME_KEEPS {
        let mut cut = TEMP_NAME_KEEPS;
        while !leaf.is_char_boundary(cut) {
            cut -= 1;
        }
        leaf.truncate(cut);
    }
    crate::leftovers::temp_name(&leaf)
}

/// The longest part of a received file's name its temp file name keeps, in bytes.
const TEMP_NAME_KEEPS: usize = 150;

/// Deletes temp files in the destination folder that nothing will finish and that
/// [`crate::leftovers`] does not know: of an earlier version, or another computer. Only files untouched for `KEEP_UNFINISHED_FOR` go, and none that a
/// session or a kept unfinished file still uses, so a transfer that runs keeps its own (every
/// write touches it), and so does another app saving to the same folder.
async fn sweep_leftover_parts(shared: &Arc<SharedServerState>) {
    let folder = shared.cfg.read().await.folder();
    let mut in_use: HashSet<PathBuf> = shared
        .sessions
        .read()
        .await
        .values()
        .flat_map(|s| s.in_flight_temp_paths.values().cloned())
        .collect();
    in_use.extend(
        shared.unfinished.lock().unwrap_or_else(|p| p.into_inner()).iter().map(|f| f.temp_path.clone()),
    );
    let swept = tokio::task::spawn_blocking(move || {
        delete_stale_parts(&folder, &in_use, std::time::SystemTime::now(), KEEP_UNFINISHED_FOR)
    })
    .await
    .unwrap_or(0);
    if swept > 0 {
        tracing::info!("deleted {swept} temp file(s) left by an earlier run");
    }
}

/// Deletes this receiver's temp files in `folder` last changed more than `max_age` before
/// `now`, except those in `in_use`. Returns how many it deleted.
fn delete_stale_parts(
    folder: &Folder,
    in_use: &HashSet<PathBuf>,
    now: std::time::SystemTime,
    max_age: Duration,
) -> usize {
    let Ok(files) = folder.files() else {
        return 0;
    };
    let mut deleted = 0;
    for (path, changed) in files {
        let ours = path.file_name().and_then(|n| n.to_str()).is_some_and(is_temp_name);
        let stale = now.duration_since(changed).is_ok_and(|age| age >= max_age);
        if ours && stale && !in_use.contains(&path) {
            folder.remove(&path);
            deleted += 1;
        }
    }
    deleted
}

/// Sorts ranges and merges those that touch or overlap.
fn merge_ranges(mut ranges: Vec<(u64, u64)>) -> Vec<(u64, u64)> {
    ranges.retain(|&(s, e)| s < e);
    ranges.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::with_capacity(ranges.len());
    for (s, e) in ranges {
        match merged.last_mut() {
            Some(last) if s <= last.1 => last.1 = last.1.max(e),
            _ => merged.push((s, e)),
        }
    }
    merged
}

/// Accept byte ranges only where the writer supports explicit file offsets.
const ACCEPTS_RANGED_UPLOADS: bool = cfg!(any(unix, windows));

struct SharedServerState {
    cfg: RwLock<ServerConfig>,
    /// Incoming transfers by session id, at most one per sending device.
    sessions: RwLock<HashMap<String, ActiveUploadSession>>,
    web_share_files: RwLock<Vec<QueuedFile>>,
    web_share_sessions: RwLock<HashMap<String, Instant>>,
    /// One lock for each folder: a slow drive holds up only what goes to it.
    rename_locks: std::sync::Mutex<HashMap<PathBuf, Arc<std::sync::Mutex<()>>>>,
    event_tx: mpsc::UnboundedSender<ServerEvent>,
    pin_failures: std::sync::Mutex<HashMap<IpAddr, (u32, Instant)>>,
    /// Wrong PINs from every address together, and when the count started.
    pin_failures_all: std::sync::Mutex<(u32, Instant)>,
    /// The requests that wait for the user's answer now: one for each address, so one device
    /// cannot pile up prompts and notifications.
    prompting: std::sync::Mutex<Vec<Prompt>>,
    /// Messages taken without asking from each address: when its minute started, and how many.
    messages_from: std::sync::Mutex<HashMap<IpAddr, (Instant, u32)>>,
    /// Files received whole lately (see `FinishedFile`), oldest first.
    finished_files: std::sync::Mutex<std::collections::VecDeque<FinishedFile>>,
    /// This device's mobile-data addresses, and when they were read (see `on_mobile_data`).
    mobile_data: std::sync::Mutex<(Option<Instant>, Vec<IpAddr>)>,
    /// Wakes the reaper when a session starts (it sleeps long while there is none).
    reaper_wake: tokio::sync::Notify,
    connections: Arc<ConnLimiter>,
    /// Fingerprints whose transfers are accepted without asking ("Quick Save for favorites"),
    /// lowercase hex. A sender counts as one of them only when its TLS client certificate has
    /// that fingerprint; a fingerprint it merely reports is not enough.
    quick_save_from: RwLock<HashSet<String>>,
    /// "Receive via link": `/receive` serves a page from which a browser sends files here.
    receive_link: AtomicBool,
    /// Web Share has files: browsers download from this device.
    web_share_on: AtomicBool,
    /// Files browsers are downloading now (see `ActiveDownload`).
    downloads: Arc<AtomicUsize>,
    /// Files whose transfer broke, kept for their sender to continue (see `UnfinishedFile`).
    unfinished: std::sync::Mutex<Vec<UnfinishedFile>>,
    /// What the transfers that left such files had been accepted for (see `StoppedTransfer`).
    stopped: std::sync::Mutex<Vec<StoppedTransfer>>,
    /// Requests the user is taking into another folder than the usual one, by session id:
    /// set just before the answer, taken when the request is answered.
    folder_for: std::sync::Mutex<HashMap<String, (Folder, Instant)>>,
    /// Where the files of some devices go instead of the usual folder, by fingerprint
    /// (lowercase hex). Only a device whose certificate proves it gets its folder.
    device_folders: std::sync::Mutex<HashMap<String, Folder>>,
    /// Files received before, by [`copy_key`]. `None`: every file is kept, also one that is
    /// here already.
    known_copies: std::sync::Mutex<Option<HashMap<(String, u64), KnownCopy>>>,
}

/// Whether `local` (the address a connection came in to) is one of this device's mobile-data
/// addresses. They are read again at most every 5 s.
fn on_mobile_data(shared: &SharedServerState, local: IpAddr) -> bool {
    let local = match local {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map_or(local, IpAddr::V4),
        v4 => v4,
    };
    if local.is_loopback() {
        return false;
    }
    let mut cache = shared.mobile_data.lock().unwrap_or_else(|p| p.into_inner());
    if cache.0.is_none_or(|read| read.elapsed() >= Duration::from_secs(5)) {
        *cache = (Some(Instant::now()), crate::discovery::mobile_data_addresses());
    }
    cache.1.contains(&local)
}

/// A file received whole. When the answer to its last bytes is lost on the way, its sender
/// sends it again; that upload is answered OK (its bytes are read and dropped) instead of being
/// refused as if the transfer had been declined.
struct FinishedFile {
    session_id: String,
    file_id: String,
    token: String,
    peer_ip: IpAddr,
    at: Instant,
}

/// How long a file received whole is remembered (see `FinishedFile`).
const FINISHED_KEPT: Duration = Duration::from_secs(600);
/// Files received whole remembered at most.
const MAX_FINISHED_KEPT: usize = 4096;

fn note_finished(
    shared: &SharedServerState,
    session_id: &str,
    file_id: &str,
    token: String,
    peer_ip: IpAddr,
) {
    let now = Instant::now();
    let mut kept = shared.finished_files.lock().unwrap_or_else(|p| p.into_inner());
    while kept.front().is_some_and(|f| now.saturating_duration_since(f.at) >= FINISHED_KEPT)
        || kept.len() >= MAX_FINISHED_KEPT
    {
        kept.pop_front();
    }
    kept.push_back(FinishedFile {
        session_id: session_id.to_string(),
        file_id: file_id.to_string(),
        token,
        peer_ip,
        at: now,
    });
}

/// Whether this upload sends again a file already received whole (see `FinishedFile`).
fn finished_before(
    shared: &SharedServerState,
    session_id: &str,
    file_id: &str,
    token: &str,
    peer_ip: IpAddr,
) -> bool {
    let now = Instant::now();
    let kept = shared.finished_files.lock().unwrap_or_else(|p| p.into_inner());
    kept.iter().any(|f| {
        f.session_id == session_id
            && f.file_id == file_id
            && f.peer_ip == peer_ip
            && now.saturating_duration_since(f.at) < FINISHED_KEPT
            && constant_time_hex_eq(&f.token, token)
    })
}

/// Answers an upload of a file already received whole: its bytes are read and dropped, then OK.
async fn already_received(req: Request) -> Response {
    let mut body = req.into_body().into_data_stream();
    loop {
        match tokio::time::timeout(BODY_STALL, body.next()).await {
            Ok(Some(Ok(_))) => continue,
            Ok(None) => return StatusCode::OK.into_response(),
            Ok(Some(Err(_))) | Err(_) => return StatusCode::BAD_REQUEST.into_response(),
        }
    }
}

/// A transfer that was accepted here and broke off before all of its files had come. Its sender
/// going on with it is not asked about again, once, as long as it sends nothing this transfer
/// did not have.
struct StoppedTransfer {
    /// The sender's fingerprint (lowercase hex). Without a proven one, nobody goes on with it.
    owner: Option<String>,
    session_id: String,
    /// Where its files went.
    folder: Folder,
    /// Name and size of every file that was accepted.
    files: Vec<(String, u64)>,
    /// Those of `files` that had not come whole.
    unfinished: Vec<(String, u64)>,
    stopped_at: Instant,
}

impl StoppedTransfer {
    /// Whether `owner` sending `files` goes on with this transfer: nothing it did not have, and
    /// something it still lacks. Files that had come are allowed, as the answer to one may have
    /// been lost with the connection.
    fn goes_on_with(&self, owner: &str, files: &HashMap<String, FileDto>, now: Instant) -> bool {
        let among =
            |list: &[(String, u64)], f: &FileDto| list.iter().any(|(n, s)| *n == f.file_name && *s == f.size);
        self.owner.as_deref() == Some(owner)
            && now.saturating_duration_since(self.stopped_at) < KEEP_UNFINISHED_FOR
            && files.values().all(|f| among(&self.files, f))
            && files.values().any(|f| among(&self.unfinished, f))
    }
}

impl SharedServerState {
    /// While browsers are served (Web Share, Receive via link) the server does not ask for a
    /// client certificate, as upstream LocalSend does, so no browser prompts for one.
    fn browsers_served(&self) -> bool {
        self.receive_link.load(Ordering::Acquire) || self.web_share_on.load(Ordering::Acquire)
    }
}

/// The open connections, by address.
#[derive(Default)]
struct ConnLimiter {
    open: std::sync::Mutex<HashMap<IpAddr, Vec<Arc<OpenConnection>>>>,
}

struct OpenConnection {
    /// Set to close it.
    close: CancellationToken,
    /// Since when it has had nothing to do; `None` during a request and before its first one.
    idle_since: std::sync::Mutex<Option<Instant>>,
}

impl OpenConnection {
    fn set_idle(&self, idle: bool) {
        *self.idle_since.lock().unwrap_or_else(|p| p.into_inner()) = idle.then(Instant::now);
    }

    fn idle_since(&self) -> Option<Instant> {
        *self.idle_since.lock().unwrap_or_else(|p| p.into_inner())
    }
}

struct ConnPermit {
    limiter: Arc<ConnLimiter>,
    ip: IpAddr,
    connection: Arc<OpenConnection>,
}

impl ConnLimiter {
    /// A place for a new connection from `ip`. When the address has all of its places taken,
    /// its longest idle connection is closed for it: a device whose Wi-Fi dropped leaves
    /// connections here that look open for a minute or two, and must be able to come back.
    fn try_acquire(self: &Arc<Self>, ip: IpAddr) -> Option<ConnPermit> {
        let mut open = self.open.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(mine) = open.get_mut(&ip).filter(|mine| mine.len() >= MAX_CONNECTIONS_PER_IP) {
            let idle = mine.iter().enumerate().filter_map(|(i, c)| Some((c.idle_since()?, i)));
            let (_, longest) = idle.min()?;
            mine.swap_remove(longest).close.cancel();
        }
        if open.values().map(Vec::len).sum::<usize>() >= MAX_CONNECTIONS {
            return None;
        }
        let connection = Arc::new(OpenConnection {
            close: CancellationToken::new(),
            idle_since: std::sync::Mutex::new(None),
        });
        open.entry(ip).or_default().push(connection.clone());
        Some(ConnPermit { limiter: self.clone(), ip, connection })
    }

    /// Connections open now, in all and from each address.
    fn open(&self) -> (usize, Vec<(IpAddr, usize)>) {
        let open = self.open.lock().unwrap_or_else(|p| p.into_inner());
        (open.values().map(Vec::len).sum(), open.iter().map(|(ip, c)| (*ip, c.len())).collect())
    }
}

impl Drop for ConnPermit {
    fn drop(&mut self) {
        let mut open = self.limiter.open.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(mine) = open.get_mut(&self.ip) {
            mine.retain(|c| !Arc::ptr_eq(c, &self.connection));
            if mine.is_empty() {
                open.remove(&self.ip);
            }
        }
    }
}

/// Checks a PIN with a per-IP lockout after repeated failures.
/// Whether a message from `ip` may be taken without asking now: at most
/// [`MESSAGES_PER_MINUTE`] a minute from one address.
fn message_allowed(shared: &SharedServerState, ip: IpAddr, now: Instant) -> bool {
    let mut from = shared.messages_from.lock().unwrap_or_else(|p| p.into_inner());
    if from.len() > 4096 {
        from.retain(|_, (start, _)| now.saturating_duration_since(*start) < Duration::from_secs(60));
    }
    let entry = from.entry(ip).or_insert((now, 0));
    if now.saturating_duration_since(entry.0) >= Duration::from_secs(60) {
        *entry = (now, 0);
    }
    entry.1 += 1;
    entry.1 <= MESSAGES_PER_MINUTE
}

/// The answer to a message from `ip` that is one too many ([`message_allowed`]): 429 with the
/// seconds until it can come again.
fn messages_too_fast(shared: &SharedServerState, ip: IpAddr, now: Instant) -> Response {
    let from = shared.messages_from.lock().unwrap_or_else(|p| p.into_inner());
    let since = from.get(&ip).map_or(Duration::ZERO, |(start, _)| now.saturating_duration_since(*start));
    let left = Duration::from_secs(60).saturating_sub(since).as_secs() + 1;
    (StatusCode::TOO_MANY_REQUESTS, [(WAIT_HEADER, left.to_string())]).into_response()
}

/// A request that waits for the user's answer (see `SharedServerState::prompting`).
struct Prompt {
    session_id: String,
    ip: IpAddr,
    /// The sender's fingerprint when its certificate proves it.
    owner: Option<String>,
    /// The same device asked again: this request goes.
    withdrawn: CancellationToken,
}

/// Holds an address's place in `SharedServerState::prompting`; the address is free again when
/// this is dropped: answered, timed out, or the sender gone.
struct PromptSlot {
    shared: Arc<SharedServerState>,
    session_id: String,
    withdrawn: CancellationToken,
}

impl PromptSlot {
    /// `None` while another request from `ip` waits. One of the same proven device, from any
    /// address, gives way instead: its connection may have died unnoticed (the app was killed,
    /// the Wi-Fi went), and the device would hear "busy" for two minutes.
    fn take(
        shared: &Arc<SharedServerState>,
        ip: IpAddr,
        owner: Option<&str>,
        session_id: &str,
    ) -> Option<Self> {
        let mut prompting = shared.prompting.lock().unwrap_or_else(|p| p.into_inner());
        let own = |p: &Prompt| owner.is_some() && p.owner.as_deref() == owner;
        if prompting.iter().any(|p| p.ip == ip && !own(p)) {
            return None;
        }
        for old in prompting.extract_if(.., |p| own(p)) {
            tracing::info!("request {}: its sender asked again", short_id(&old.session_id));
            old.withdrawn.cancel();
        }
        let withdrawn = CancellationToken::new();
        prompting.push(Prompt {
            session_id: session_id.to_string(),
            ip,
            owner: owner.map(str::to_string),
            withdrawn: withdrawn.clone(),
        });
        Some(Self { shared: shared.clone(), session_id: session_id.to_string(), withdrawn })
    }
}

impl Drop for PromptSlot {
    fn drop(&mut self) {
        let mut prompting = self.shared.prompting.lock().unwrap_or_else(|p| p.into_inner());
        prompting.retain(|p| p.session_id != self.session_id);
    }
}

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
    {
        let mut all = shared.pin_failures_all.lock().unwrap_or_else(|p| p.into_inner());
        if now.saturating_duration_since(all.1) >= PIN_LOCKOUT {
            *all = (0, now);
        } else if all.0 >= MAX_PIN_FAILURES_ALL {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
    }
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
    // A PIN set as ١٢٣٤ is the one typed as 1234.
    if constant_time_str_eq(&crate::latin_digits(expected), &crate::latin_digits(supplied)) {
        failures.remove(&ip);
        return Ok(());
    }
    if failures.len() > 4096 {
        failures.retain(|_, (_, last)| now.saturating_duration_since(*last) < PIN_LOCKOUT);
    }
    let entry = failures.entry(ip).or_insert((0, now));
    entry.0 += 1;
    entry.1 = now;
    shared.pin_failures_all.lock().unwrap_or_else(|p| p.into_inner()).0 += 1;
    Err(StatusCode::UNAUTHORIZED)
}

/// Bytes a new transfer into `folder` can take: its free space, less what the transfers under
/// way still have to write and [`FREE_SPACE_MARGIN`]. `None` where free space is unknown.
async fn room_for_new_session(shared: &SharedServerState, folder: &Folder) -> Option<u64> {
    let expected_elsewhere: u64 = {
        let sessions = shared.sessions.read().await;
        sessions.values().map(ActiveUploadSession::outstanding).fold(0, u64::saturating_add)
    };
    let free = free_space(folder).await?;
    Some(free.saturating_sub(expected_elsewhere).saturating_sub(FREE_SPACE_MARGIN))
}

/// The kept files of broken transfers that could give way to a request from `owner` for `files`
/// into `folder`, the oldest first, with the bytes each takes: those on the same drive that
/// the request does not go on with.
async fn could_give_way(
    shared: &SharedServerState,
    owner: Option<&str>,
    files: &HashMap<String, FileDto>,
    folder: &Folder,
) -> Vec<(PathBuf, u64)> {
    let mut found: Vec<(Instant, Folder, PathBuf, Arc<std::fs::File>)> = {
        let kept = shared.unfinished.lock().unwrap_or_else(|p| p.into_inner());
        let goes_on = |k: &UnfinishedFile| {
            owner.is_some_and(|owner| files.values().any(|f| f.sha256.is_none() && k.is_for(owner, f)))
        };
        kept.iter()
            .filter(|k| !goes_on(k))
            .map(|k| (k.kept_at, k.folder.clone(), k.temp_path.clone(), k.file.clone()))
            .collect()
    };
    if found.is_empty() {
        return Vec::new();
    }
    found.sort_by_key(|(kept_at, ..)| *kept_at);
    let folder = folder.clone();
    let measured = tokio::task::spawn_blocking(move || {
        found.retain(|(_, of, ..)| same_drive(of, &folder));
        let taken = |file: &std::fs::File| {
            #[cfg(unix)]
            let taken = file.metadata().map(|m| std::os::unix::fs::MetadataExt::blocks(&m) * 512);
            #[cfg(not(unix))]
            let taken = file.metadata().map(|m| m.len());
            taken.unwrap_or(0)
        };
        found.into_iter().map(|(_, _, path, file)| (path, taken(&file))).collect()
    });
    measured.await.unwrap_or_default()
}

/// The room for an accepted request that needs `needed` bytes. While it is too little, kept
/// files of broken transfers give way, the oldest first; none do when that would not help.
async fn make_room(
    shared: &Arc<SharedServerState>,
    owner: Option<&str>,
    files: &HashMap<String, FileDto>,
    folder: &Folder,
    needed: u64,
) -> Option<u64> {
    let mut room = room_for_new_session(shared, folder).await?;
    if room >= needed {
        return Some(room);
    }
    let kept = could_give_way(shared, owner, files, folder).await;
    if kept.iter().fold(room, |sum, (_, bytes)| sum.saturating_add(*bytes)) < needed {
        return Some(room);
    }
    for (path, _) in kept {
        tracing::info!("{} gives way to a new transfer", path.display());
        // Gone from the drive once deleted and closed, which this does.
        forget_unfinished(shared, |k| k.temp_path == path).await;
        room = room_for_new_session(shared, folder).await?;
        if room >= needed {
            break;
        }
    }
    Some(room)
}

/// Whether two folders are on one drive, as far as can be told without asking a document
/// provider.
fn same_drive(a: &Folder, b: &Folder) -> bool {
    if a.same_as(b) {
        return true;
    }
    if a.documents.is_some() || b.documents.is_some() {
        return false;
    }
    #[cfg(unix)]
    {
        let drive = |folder: &Folder| std::fs::metadata(&folder.dir).ok().map(|m| m.dev());
        use std::os::unix::fs::MetadataExt;
        drive(a).is_some_and(|dev| drive(b) == Some(dev))
    }
    #[cfg(not(unix))]
    {
        a.dir.components().next() == b.dir.components().next()
    }
}

/// Free bytes where `folder` is, asked on a blocking thread.
async fn free_space(folder: &Folder) -> Option<u64> {
    let folder = folder.clone();
    tokio::task::spawn_blocking(move || folder.free_space()).await.ok().flatten()
}

/// Whether a write failed because the drive (or the user's quota on it) is full.
fn is_out_of_space(err: &std::io::Error) -> bool {
    matches!(err.kind(), std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded)
}

/// The answer to an upload that could not be written. A full drive is final, and the answer
/// says how much of the unfinished files it can take, what is here of them included. So is
/// anything else that would only fail again (see [`not_saved`]). The app hears why.
async fn not_written(
    shared: &SharedServerState,
    session_id: &str,
    file_id: &str,
    folder: &Folder,
    err: &std::io::Error,
) -> Response {
    tracing::warn!("session {}: writing failed: {err}", short_id(session_id));
    if !is_out_of_space(err) {
        return match NotSavedReason::of(err) {
            // Without its drive, a folder like /media/me/USB cannot be made again either.
            Some(NotSavedReason::NotAllowed)
                if folder.documents.is_none()
                    && tokio::fs::try_exists(&folder.dir).await.is_ok_and(|there| !there) =>
            {
                not_saved(shared, session_id, file_id, folder, NotSavedReason::DriveGone).await
            }
            Some(reason) => not_saved(shared, session_id, file_id, folder, reason).await,
            None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        };
    }
    let (room, answer) = no_room_left(shared, session_id, folder).await;
    if let Some(session) = shared.sessions.write().await.get_mut(session_id) {
        if session.no_room.insert(file_id.to_string()) {
            let needed = session.tokens.keys().filter_map(|id| session.files.get(id)).map(|f| f.size);
            let needed = needed.fold(0, u64::saturating_add);
            // A failing drive can say it is full while it is not.
            let full = room < needed;
            let reason = if full { NotSavedReason::NoRoom { needed, room } } else { NotSavedReason::Other };
            tell_not_saved(shared, session, file_id, reason);
        }
    }
    answer
}

fn tell_not_saved(
    shared: &SharedServerState,
    session: &ActiveUploadSession,
    file_id: &str,
    reason: NotSavedReason,
) {
    let file_name = session.files.get(file_id).map(|f| f.file_name.clone()).unwrap_or_default();
    let _ = shared.event_tx.send(ServerEvent::FileNotSaved {
        session_id: session.session_id.clone(),
        file_id: file_id.to_string(),
        file_name,
        reason,
    });
}

/// The answer to every request for a file that could not be saved.
fn gone() -> Response {
    (StatusCode::GONE, [(REST_GOES_ON_HEADER, "1")]).into_response()
}

/// Gives up on a file that cannot be kept here, for good: what is here of it is deleted, and
/// this and every later request for it is answered 410 Gone. Unless the transfer has just
/// ended, which deletes what is not saved yet.
async fn not_saved(
    shared: &SharedServerState,
    session_id: &str,
    file_id: &str,
    folder: &Folder,
    reason: NotSavedReason,
) -> Response {
    let temp_path = {
        let mut guard = shared.sessions.write().await;
        let Some(session) = guard.get_mut(session_id) else {
            return session_over(shared, session_id);
        };
        if session.failed.insert(file_id.to_string()) {
            tell_not_saved(shared, session, file_id, reason);
        }
        session.tokens.remove(file_id);
        session.whole.remove(file_id);
        // Its other parts are answered the same.
        for part in session.parted.remove(file_id).iter().flat_map(|parted| &parted.in_flight) {
            part.arrival.stop.cancel();
        }
        // Nothing more will come. The session stays a while to answer the sender's other parts.
        if session.tokens.is_empty() {
            let session_id = session_id.to_string();
            let _ = shared.event_tx.send(ServerEvent::SessionCancelled { session_id });
        }
        session.in_flight_temp_paths.remove(file_id)
    };
    if let Some(path) = temp_path {
        remove_in(folder, path).await;
    }
    gone()
}

/// 507 for a transfer that is under way, and the room its unfinished files have, which it names.
async fn no_room_left(shared: &SharedServerState, session_id: &str, folder: &Folder) -> (u64, Response) {
    let free = free_space(folder).await.unwrap_or(0);
    let (here, elsewhere) = {
        let sessions = shared.sessions.read().await;
        let others = sessions.values().filter(|s| s.session_id != session_id);
        (
            sessions.get(session_id).map_or(0, ActiveUploadSession::received),
            others.map(ActiveUploadSession::outstanding).fold(0, u64::saturating_add),
        )
    };
    let room = free.saturating_sub(elsewhere).saturating_sub(FREE_SPACE_MARGIN).saturating_add(here);
    (room, (StatusCode::INSUFFICIENT_STORAGE, [(ROOM_HEADER, room.to_string())]).into_response())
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
struct PrepareUploadQuery {
    pin: Option<String>,
    /// GlideSend extension: the sender continues files that a broken transfer left here, from
    /// the ranges the answer lists (`glidesendResume`). LocalSend never asks.
    #[serde(default)]
    glidesend_resume: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UploadQuery {
    session_id: Option<String>,
    file_id: Option<String>,
    token: Option<String>,
    /// GlideSend extension: this request carries bytes `offset..offset + length` of the file.
    offset: Option<u64>,
    length: Option<u64>,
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
                sessions: RwLock::new(HashMap::new()),
                web_share_files: RwLock::new(Vec::new()),
                web_share_sessions: RwLock::new(HashMap::new()),
                rename_locks: std::sync::Mutex::default(),
                event_tx,
                pin_failures: std::sync::Mutex::new(HashMap::new()),
                pin_failures_all: std::sync::Mutex::new((0, Instant::now())),
                prompting: std::sync::Mutex::default(),
                messages_from: std::sync::Mutex::new(HashMap::new()),
                finished_files: std::sync::Mutex::new(std::collections::VecDeque::new()),
                mobile_data: std::sync::Mutex::new((None, Vec::new())),
                reaper_wake: tokio::sync::Notify::new(),
                connections: Arc::new(ConnLimiter::default()),
                quick_save_from: RwLock::new(HashSet::new()),
                receive_link: AtomicBool::new(false),
                web_share_on: AtomicBool::new(false),
                downloads: Arc::default(),
                unfinished: std::sync::Mutex::new(Vec::new()),
                stopped: std::sync::Mutex::new(Vec::new()),
                folder_for: std::sync::Mutex::new(HashMap::new()),
                device_folders: std::sync::Mutex::new(HashMap::new()),
                known_copies: std::sync::Mutex::new(None),
            }),
        }
    }

    /// Shares `files` by link in this order; none ends the sharing. Pages already open keep
    /// working while files come and go: a download looks its file up in the list as it is then.
    pub async fn set_web_share_files(&self, files: Vec<QueuedFile>) {
        let has_files = !files.is_empty();
        self.shared.web_share_on.store(has_files, Ordering::Release);
        *self.shared.web_share_files.write().await = files;
        if !has_files {
            self.shared.web_share_sessions.write().await.clear();
        }
        self.shared.cfg.write().await.self_info.download = has_files;
    }

    /// How many files browsers are downloading from here now ("Share via link").
    pub fn active_downloads(&self) -> usize {
        self.shared.downloads.load(Ordering::Acquire)
    }

    pub async fn update_auto_accept(&self, auto_accept: bool) {
        self.shared.cfg.write().await.auto_accept = auto_accept;
    }

    /// Changes how this device describes itself (LocalSend's "Device type" and "Device model").
    pub async fn update_device(&self, device_type: Option<DeviceType>, model: Option<String>) {
        let mut cfg = self.shared.cfg.write().await;
        cfg.self_info.device_type = device_type;
        cfg.self_info.device_model = model.map(|m| m.trim().to_string()).filter(|m| !m.is_empty());
    }

    /// Turns the browser upload page (`/receive`) on or off. Uploads from it are ordinary
    /// transfer requests: they are asked about (or Quick Saved) and need the PIN like any other.
    pub fn set_receive_link(&self, on: bool) {
        self.shared.receive_link.store(on, Ordering::Release);
    }

    /// Replaces the devices whose transfers are accepted without asking, by fingerprint.
    /// `auto_accept` still accepts everyone; this only widens "ask" for these devices.
    pub async fn update_quick_save_from(&self, fingerprints: impl IntoIterator<Item = String>) {
        let set = fingerprints
            .into_iter()
            .map(|f| f.trim().to_ascii_lowercase())
            .filter(|f| !f.is_empty())
            .collect();
        *self.shared.quick_save_from.write().await = set;
    }

    /// Takes the request `session_id`, when the user accepts it, into `folder` instead of the
    /// usual one (LocalSend's per-request "Destination"). Call it before answering the request.
    pub fn use_folder_for(&self, session_id: &str, folder: Folder) {
        let mut chosen = self.shared.folder_for.lock().unwrap_or_else(|p| p.into_inner());
        // A choice whose request was gone before it could be used stays only as long as a
        // request can wait for its answer.
        chosen.retain(|_, (_, at)| at.elapsed() < ANSWER_WAIT * 2);
        chosen.insert(session_id.to_string(), (folder, Instant::now()));
    }

    /// Replaces the folders of single devices, by fingerprint: what such a device sends goes to
    /// its folder instead of the usual one, from its next request on. One that cannot prove its
    /// fingerprint with its certificate gets the usual folder.
    pub fn update_device_folders(&self, folders: impl IntoIterator<Item = (String, Folder)>) {
        *self.shared.device_folders.lock().unwrap_or_else(|p| p.into_inner()) =
            folders.into_iter().map(|(key, folder)| (key.trim().to_ascii_lowercase(), folder)).collect();
    }

    /// Replaces the files known to be here. A file taken without asking that turns out to hold
    /// the same bytes as one of them, or as the file whose name it would take, is not kept a
    /// second time. Files the user said yes to are always kept: the request showed what is here.
    pub fn update_known_copies(&self, copies: impl IntoIterator<Item = KnownCopy>) {
        let copies = copies.into_iter().map(|c| (copy_key(&c.name, c.size), c)).collect();
        *self.shared.known_copies.lock().unwrap_or_else(|p| p.into_inner()) = Some(copies);
    }

    /// Where received files go from the next accepted transfer on; transfers under way finish
    /// where they started.
    pub async fn update_folder(&self, folder: Folder) {
        let mut cfg = self.shared.cfg.write().await;
        cfg.destination_dir = folder.dir;
        cfg.documents = folder.documents;
    }

    /// Receives on `port` from the next [`GlideSendServer::serve`] on (another app may have taken
    /// the earlier one while nothing was served).
    pub async fn update_port(&self, port: u16) {
        let mut cfg = self.shared.cfg.write().await;
        cfg.bind_addr.set_port(port);
        cfg.self_info.port = port;
    }

    pub async fn update_pin(&self, pin: Option<String>) {
        let clean = pin.map(|p| p.trim().to_string()).filter(|p| !p.is_empty());
        let before = std::mem::replace(&mut self.shared.cfg.write().await.pin, clean.clone());
        if before != clean {
            self.shared.web_share_sessions.write().await.clear();
        }
    }

    pub async fn update_alias(&self, alias: String) {
        let trimmed = alias.trim();
        if !trimmed.is_empty() {
            self.shared.cfg.write().await.self_info.alias = trimmed.to_string();
        }
    }

    /// Cancels every incoming upload session, aborts running stream handlers, removes all
    /// temporary `.part` files, and emits `ServerEvent::SessionCancelled` for each. Cancelled
    /// here, on the receiving side, nothing is kept for the senders to continue.
    pub async fn cancel_active_session(&self) {
        let ids: Vec<String> = self.shared.sessions.read().await.keys().cloned().collect();
        close_sessions(&self.shared, &ids, Unfinished::Delete).await;
    }

    /// Cancels one incoming session, as `cancel_active_session` does for all of them.
    pub async fn cancel_session(&self, session_id: &str) {
        close_sessions(&self.shared, &[session_id.to_string()], Unfinished::Delete).await;
    }

    pub async fn serve(&self) -> Result<(), GlideSendError> {
        let (bind_addr, protocol, tls_identity, tuning) = {
            let guard = self.shared.cfg.read().await;
            (guard.bind_addr, guard.self_info.protocol, guard.tls_identity.clone(), guard.tuning.clone())
        };

        // Two TLS setups: one that asks senders for their certificate (as upstream LocalSend
        // does) and one for while browsers are served.
        let tls_acceptors = if protocol == ProtocolType::Https {
            let id = tls_identity
                .ok_or_else(|| GlideSendError::Protocol("HTTPS enabled without TlsIdentity".to_string()))?;
            Some((
                TlsAcceptor::from(build_rustls_server_config_asking_client_cert(&id)?),
                TlsAcceptor::from(build_rustls_server_config(&id)?),
            ))
        } else {
            None
        };

        let listener = bind_receiver(bind_addr).await?;
        tracing::info!("receiving on port {} over {protocol:?}", bind_addr.port());
        let app_router = build_router(self.shared.clone());

        // Spawn idle-session & expired Web Share token reaper. It ends with this `serve`: the
        // app stops serving (its Receive switch aborts this future) and starts it again, and
        // each start would otherwise leave one more reaper behind.
        let reaper_state = Arc::downgrade(&self.shared);
        let (_reaper_guard, mut serve_ended) = tokio::sync::oneshot::channel::<()>();
        tokio::spawn(async move {
            // Right away, then every few minutes.
            let mut next_sweep = Instant::now();
            // While transfers are open: what is open, in the diagnostic log every half minute.
            let mut next_status = Instant::now();
            // Every second while there is something to end; with nothing (Receive on and no
            // one sending, the usual case) every half minute, so an idle phone is not woken
            // twice a second.
            let mut wait = Duration::ZERO;
            loop {
                let Some(shared) = reaper_state.upgrade() else {
                    break;
                };
                tokio::select! {
                    () = tokio::time::sleep(wait) => {}
                    () = shared.reaper_wake.notified() => {}
                    _ = &mut serve_ended => break,
                }
                let busy = !shared.sessions.read().await.is_empty()
                    || !shared.web_share_sessions.read().await.is_empty();
                wait = if busy { Duration::from_secs(1) } else { Duration::from_secs(30) };
                let idle_limit = shared.cfg.read().await.session_idle_timeout;
                let now = Instant::now();
                if busy && now >= next_status {
                    next_status = now + Duration::from_secs(30);
                    let sessions: Vec<String> = {
                        let guard = shared.sessions.read().await;
                        guard
                            .values()
                            .map(|s| {
                                format!(
                                    "{} from {} ({} file(s), {} writing, idle {} s)",
                                    short_id(&s.session_id),
                                    s.peer_ip,
                                    s.files.len(),
                                    s.in_flight_temp_paths.len(),
                                    now.saturating_duration_since(s.last_activity).as_secs()
                                )
                            })
                            .collect()
                    };
                    let (open, by_ip) = shared.connections.open();
                    let by_ip: Vec<String> = by_ip.iter().map(|(ip, n)| format!("{ip}: {n}")).collect();
                    tracing::info!(
                        "status: {} transfer(s) open [{}], {open} connection(s) [{}]",
                        sessions.len(),
                        sessions.join("; "),
                        by_ip.join(", ")
                    );
                }

                let expired: Vec<String> = {
                    let guard = shared.sessions.read().await;
                    guard
                        .values()
                        .filter(|s| now.saturating_duration_since(s.last_activity) > idle_limit)
                        .map(|s| s.session_id.clone())
                        .collect()
                };
                if !expired.is_empty() {
                    close_sessions(&shared, &expired, Unfinished::Keep).await;
                }
                forget_unfinished(&shared, |f| {
                    now.saturating_duration_since(f.kept_at) >= KEEP_UNFINISHED_FOR
                })
                .await;
                if now >= next_sweep {
                    next_sweep = now + SWEEP_EVERY;
                    // Beside this loop: a slow drive must not keep dead transfers open.
                    let shared = shared.clone();
                    tokio::spawn(async move { sweep_leftover_parts(&shared).await });
                }

                shared.web_share_sessions.write().await.retain(|_, exp| *exp > now);
            }
        });

        // Every connection is served in this set, so it ends with this `serve`: switching
        // Receive off closes the connections senders keep open, instead of leaving them able
        // to ask and send.
        let mut connections = tokio::task::JoinSet::new();
        loop {
            while connections.try_join_next().is_some() {}
            let (tcp_stream, peer_addr) = match listener.accept().await {
                Ok(conn) => conn,
                Err(err) => {
                    // EMFILE / ECONNABORTED and friends are temporary: keep serving.
                    tracing::warn!("accept failed: {err}");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            // A phone on mobile data can have an address the internet reaches (IPv4 at some
            // carriers, and through 464XLAT): nothing that comes in that way is from the local
            // network.
            if tcp_stream.local_addr().is_ok_and(|local| on_mobile_data(&self.shared, local.ip())) {
                tracing::info!("connection from {} dropped: it came in over mobile data", peer_addr.ip());
                drop(tcp_stream);
                continue;
            }
            let Some(permit) = self.shared.connections.try_acquire(peer_addr.ip()) else {
                tracing::warn!("connection from {} refused: too many connections open", peer_addr.ip());
                drop(tcp_stream);
                continue;
            };
            if tuning.tcp_nodelay {
                let _ = tcp_stream.set_nodelay(true);
            }
            // A device that left the network without closing its connections would otherwise
            // hold their slots for good.
            let keepalive = socket2::TcpKeepalive::new()
                .with_time(Duration::from_secs(60))
                .with_interval(Duration::from_secs(10));
            #[cfg(not(windows))]
            let keepalive = keepalive.with_retries(3);
            let _ = socket2::SockRef::from(&tcp_stream).set_tcp_keepalive(&keepalive);

            let router = app_router.clone();
            let acceptor = tls_acceptors.as_ref().map(|(asking, browsers)| {
                if self.shared.browsers_served() {
                    browsers.clone()
                } else {
                    asking.clone()
                }
            });

            connections.spawn(async move {
                // Held until the connection is over.
                let permit = permit;
                let connection = permit.connection.clone();
                // Upstream LocalSend serves HTTP/1.1 only (`serve_connection`, NOT `_with_upgrades`).
                let mut conn_builder = AutoConnBuilder::new(TokioExecutor::new()).http1_only();
                // A request whose head does not arrive in time is dropped. Longer than senders
                // keep a connection idle, so they close it first.
                conn_builder
                    .http1()
                    .timer(hyper_util::rt::TokioTimer::new())
                    .header_read_timeout(HEADER_READ_TIMEOUT);
                let peer_ip = peer_addr.ip();
                let served = connection.clone();
                let service = move |cert: PeerCert| {
                    hyper::service::service_fn(move |mut req: hyper::Request<hyper::body::Incoming>| {
                        let router = router.clone();
                        let cert = cert.clone();
                        let connection = served.clone();
                        async move {
                            connection.set_idle(false);
                            let log = RequestLog::start(&req, peer_ip);
                            req.extensions_mut().insert(PeerIp(peer_ip));
                            req.extensions_mut().insert(cert);
                            let axum_req = req.map(Body::new);
                            let response = router.oneshot(axum_req).await;
                            if let Ok(answer) = &response {
                                log.answered(answer.status());
                                // A download goes on after its answer has begun.
                                connection.set_idle(answer.body().size_hint().exact().is_some());
                            }
                            response
                        }
                    })
                };

                if let Some(tls) = acceptor {
                    let handshake = tokio::time::timeout(TLS_HANDSHAKE_TIMEOUT, tls.accept(tcp_stream)).await;
                    match &handshake {
                        Ok(Ok(_)) => {}
                        Ok(Err(err)) => tracing::info!("secure connection with {peer_ip} failed: {err}"),
                        Err(_) => tracing::info!("secure connection with {peer_ip} timed out"),
                    }
                    if let Ok(Ok(tls_stream)) = handshake {
                        let cert = tls_stream
                            .get_ref()
                            .1
                            .peer_certificates()
                            .and_then(|chain| chain.first())
                            .map(|c| cert_fingerprint_sha256(c.as_ref()));
                        let io = TokioIo::new(tls_stream);
                        tokio::select! {
                            _ = conn_builder.serve_connection(io, service(PeerCert(cert))) => {}
                            () = connection.close.cancelled() => {}
                        }
                    }
                } else {
                    let io = TokioIo::new(tcp_stream);
                    tokio::select! {
                        _ = conn_builder.serve_connection(io, service(PeerCert(None))) => {}
                        () = connection.close.cancelled() => {}
                    }
                }
            });
        }
    }
}

async fn close_sessions(shared: &Arc<SharedServerState>, ids: &[String], unfinished: Unfinished) {
    let taken: Vec<ActiveUploadSession> = {
        let mut guard = shared.sessions.write().await;
        ids.iter().filter_map(|id| take_session(shared, &mut guard, id, unfinished)).collect()
    };
    for session in taken {
        close_session(shared, session, unfinished).await;
    }
}

/// Takes a session out to close it. One that broke off is noted while the sessions are still
/// locked, so an upload that finds it gone always learns why (see `session_over`).
fn take_session(
    shared: &SharedServerState,
    sessions: &mut HashMap<String, ActiveUploadSession>,
    id: &str,
    unfinished: Unfinished,
) -> Option<ActiveUploadSession> {
    let session = sessions.remove(id)?;
    if unfinished == Unfinished::Keep && !session.tokens.is_empty() {
        let named = |f: &FileDto| (f.file_name.clone(), f.size);
        note_stopped(
            shared,
            StoppedTransfer {
                owner: session.owner.clone(),
                session_id: session.session_id.clone(),
                folder: session.folder.clone(),
                files: session.files.values().map(named).collect(),
                // A file's token goes once it has come.
                unfinished: session.tokens.keys().filter_map(|id| session.files.get(id)).map(named).collect(),
                stopped_at: Instant::now(),
            },
        );
    }
    Some(session)
}

/// The answer to an upload whose session is not open: 403, saying whether it broke off (the
/// sender may go on) or was cancelled here.
fn session_over(shared: &SharedServerState, session_id: &str) -> Response {
    let stopped = shared.stopped.lock().unwrap_or_else(|p| p.into_inner());
    if stopped.iter().any(|t| t.session_id == session_id) {
        broke_off()
    } else {
        StatusCode::FORBIDDEN.into_response()
    }
}

fn broke_off() -> Response {
    (StatusCode::FORBIDDEN, [(BROKE_OFF_HEADER, "1")]).into_response()
}

/// Whether a device may open a new session, given the sessions already open.
#[derive(Debug, PartialEq, Eq)]
enum Admission {
    /// Yes, after these quiet sessions of the same device are closed.
    Open { replace: Vec<String> },
    /// No: the device's own transfer is still running, or too many devices are sending.
    Busy,
}

fn admit_session(
    sessions: &HashMap<String, ActiveUploadSession>,
    peer_ip: IpAddr,
    owner: Option<&str>,
    now: Instant,
) -> Admission {
    let mut replace = Vec::new();
    for s in sessions.values() {
        let quiet_for = now.saturating_duration_since(s.last_activity);
        // The same device, proven by its certificate, from any address (it may have come back
        // on another network): a new request means it gave up the old transfer, whose
        // connections may hang on a network that is gone. Only a transfer still moving stays.
        if owner.is_some() && s.owner.as_deref() == owner {
            if quiet_for < STALE_SESSION_AFTER {
                return Admission::Busy;
            }
            replace.push(s.session_id.clone());
            continue;
        }
        if s.peer_ip != peer_ip {
            continue;
        }
        let quiet = !s.has_running_upload() && quiet_for >= STALE_SESSION_AFTER;
        if !quiet {
            return Admission::Busy;
        }
        replace.push(s.session_id.clone());
    }
    if sessions.len() - replace.len() >= MAX_INCOMING_SESSIONS {
        return Admission::Busy;
    }
    Admission::Open { replace }
}

/// Makes room for a new session from `peer_ip`. Several devices may send at the same time (up
/// to `MAX_INCOMING_SESSIONS`), each with one session. A sender whose transfer broke (Wi-Fi
/// drop, app frozen in the background) starts over with a new prepare-upload, and its `/cancel`
/// may have been lost on the way. Its old session, with nothing running, would answer 409 until
/// the idle timeout. So the same IP may replace it, as it could with `/cancel`. Returns false
/// while that device's transfer is still running, or when too many devices are sending.
async fn make_room_for_session(
    shared: &Arc<SharedServerState>,
    peer_ip: IpAddr,
    owner: Option<&str>,
) -> bool {
    let taken: Vec<ActiveUploadSession> = {
        let mut guard = shared.sessions.write().await;
        match admit_session(&guard, peer_ip, owner, Instant::now()) {
            Admission::Busy => return false,
            Admission::Open { replace } => replace
                .iter()
                .filter_map(|id| take_session(shared, &mut guard, id, Unfinished::Keep))
                .collect(),
        }
    };
    for session in taken {
        close_session(shared, session, Unfinished::Keep).await;
    }
    true
}

/// What happens to the files a closed session leaves unfinished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unfinished {
    /// Kept for their sender to continue: it ended the session, replaced it or went quiet.
    Keep,
    /// Deleted: the receiving side cancelled.
    Delete,
}

async fn close_session(
    shared: &Arc<SharedServerState>,
    session: ActiveUploadSession,
    unfinished: Unfinished,
) {
    session.cancelled.store(true, Ordering::Release);
    session.cancel_notify.notify_waiters();
    let mut kept = HashSet::new();
    if let (Unfinished::Keep, Some(owner)) = (unfinished, &session.owner) {
        let mut keep = Vec::new();
        for (file_id, parted) in session.parted {
            let Some(dto) = session.files.get(&file_id) else {
                continue;
            };
            kept.insert(parted.temp_path.clone());
            keep.push(UnfinishedFile {
                owner: owner.clone(),
                session_id: session.session_id.clone(),
                file_name: dto.file_name.clone(),
                size: dto.size,
                modified: dto.modified,
                folder: session.folder.clone(),
                temp_path: parted.temp_path,
                file: parted.file,
                done: parted.done.into_iter().chain(parted.cut).collect(),
                cut: parted.in_flight,
                kept_at: Instant::now(),
            });
        }
        keep_unfinished(shared, keep).await;
    }
    for part_path in session.in_flight_temp_paths.into_values() {
        if !kept.contains(&part_path) {
            remove_in(&session.folder, part_path).await;
        }
    }
    // A proven sender may go on with what broke off, also when no file was half way.
    let goes_on = unfinished == Unfinished::Keep && session.owner.is_some() && !session.tokens.is_empty();
    let session_id = session.session_id;
    let _ = shared.event_tx.send(if goes_on {
        ServerEvent::SessionStopped { session_id }
    } else {
        ServerEvent::SessionCancelled { session_id }
    });
}

/// Remembers what a transfer that broke off had been accepted for, for as long as its files
/// may be kept, and for at most as many transfers as files are kept.
fn note_stopped(shared: &SharedServerState, transfer: StoppedTransfer) {
    let mut stopped = shared.stopped.lock().unwrap_or_else(|p| p.into_inner());
    stopped.retain(|t| t.stopped_at.elapsed() < KEEP_UNFINISHED_FOR);
    stopped.push(transfer);
    let extra = stopped.len().saturating_sub(MAX_UNFINISHED_KEPT);
    stopped.drain(..extra);
}

/// Whether the transfer `session_id` that broke off was `owner`'s and had been accepted for
/// every file in `files`: then a request that goes on with it needs no new answer.
fn accepted_before(
    stopped: &[StoppedTransfer],
    owner: &str,
    session_id: &str,
    files: &HashMap<String, FileDto>,
    now: Instant,
) -> bool {
    stopped.iter().any(|t| t.session_id == session_id && t.goes_on_with(owner, files, now))
}

/// The session a request from `owner` for `files` would go on from, the latest if several: one
/// whose kept unfinished files it takes up, else one that broke off between files.
fn continued_session(
    shared: &SharedServerState,
    owner: &str,
    files: &HashMap<String, FileDto>,
) -> Option<String> {
    let from_kept = {
        let kept = shared.unfinished.lock().unwrap_or_else(|p| p.into_inner());
        kept.iter()
            .rev()
            .find(|k| files.values().any(|f| f.sha256.is_none() && k.is_for(owner, f)))
            .map(|k| k.session_id.clone())
    };
    from_kept.or_else(|| {
        let now = Instant::now();
        let stopped = shared.stopped.lock().unwrap_or_else(|p| p.into_inner());
        stopped.iter().rev().find(|t| t.goes_on_with(owner, files, now)).map(|t| t.session_id.clone())
    })
}

/// Keeps `files` for their senders to continue. A file kept earlier with the same sender, name
/// and size is replaced, and past `MAX_UNFINISHED_KEPT` the oldest go.
async fn keep_unfinished(shared: &Arc<SharedServerState>, files: Vec<UnfinishedFile>) {
    if files.is_empty() {
        return;
    }
    let dropped: Vec<UnfinishedFile> = {
        let mut kept = shared.unfinished.lock().unwrap_or_else(|p| p.into_inner());
        let mut dropped = Vec::new();
        for file in files {
            if let Some(pos) = kept.iter().position(|k| {
                k.owner == file.owner
                    && k.file_name == file.file_name
                    && k.size == file.size
                    && k.modified == file.modified
            }) {
                dropped.push(kept.remove(pos));
            }
            kept.push(file);
        }
        while kept.len() > MAX_UNFINISHED_KEPT {
            dropped.push(kept.remove(0));
        }
        dropped
    };
    for file in dropped {
        remove_in(&file.folder, file.temp_path).await;
    }
}

/// Deletes the kept unfinished files that `expired` picks.
async fn forget_unfinished(shared: &Arc<SharedServerState>, expired: impl Fn(&UnfinishedFile) -> bool) {
    let dropped: Vec<UnfinishedFile> = {
        let mut kept = shared.unfinished.lock().unwrap_or_else(|p| p.into_inner());
        if !kept.iter().any(&expired) {
            return;
        }
        let (gone, stay): (Vec<_>, Vec<_>) = kept.drain(..).partition(|f| expired(f));
        *kept = stay;
        gone
    };
    for file in dropped {
        remove_in(&file.folder, file.temp_path).await;
    }
}

/// Takes the kept unfinished file that `owner` was sending as `dto` into `folder`, with the
/// ranges of it on disk. None when there is none, or nothing of it is on disk.
/// Bytes of `files` that a broken transfer from `owner` left on disk here, which going on takes
/// up: they need no new room.
fn kept_bytes<'a>(
    shared: &SharedServerState,
    owner: Option<&str>,
    files: impl Iterator<Item = &'a FileDto>,
) -> u64 {
    let Some(owner) = owner else {
        return 0;
    };
    let kept = shared.unfinished.lock().unwrap_or_else(|p| p.into_inner());
    files
        .filter(|dto| dto.sha256.is_none())
        .filter_map(|dto| kept.iter().find(|k| k.is_for(owner, dto)))
        .map(|k| k.ranges_on_disk().iter().map(|(start, end)| end - start).sum::<u64>())
        .fold(0, u64::saturating_add)
}

async fn take_unfinished(
    shared: &Arc<SharedServerState>,
    owner: &str,
    dto: &FileDto,
    folder: &Folder,
) -> Option<(UnfinishedFile, Vec<(u64, u64)>)> {
    let file = {
        let mut kept = shared.unfinished.lock().unwrap_or_else(|p| p.into_inner());
        let pos = kept.iter().position(|k| k.is_for(owner, dto))?;
        kept.remove(pos)
    };
    let have = file.ranges_on_disk();
    let have_bytes: u64 = have.iter().map(|(s, e)| e - s).sum();
    // Still there, in the folder files go to now, with something on it and something missing.
    let usable = file.folder.same_as(folder)
        && file.temp_path.parent() == Some(folder.dir.as_path())
        && file.file.metadata().is_ok_and(|m| have.last().is_some_and(|&(_, end)| m.len() >= end))
        && have_bytes > 0
        && have_bytes < dto.size;
    if !usable {
        remove_in(&file.folder, file.temp_path).await;
        return None;
    }
    Some((file, have))
}

/// A transfer request on screen that will never be answered: once dropped while still armed,
/// it sends `SessionCancelled` so the app stops showing it.
struct PromptWithdrawal {
    event_tx: mpsc::UnboundedSender<ServerEvent>,
    session_id: Option<String>,
}

impl Drop for PromptWithdrawal {
    fn drop(&mut self) {
        if let Some(session_id) = self.session_id.take() {
            let _ = self.event_tx.send(ServerEvent::SessionCancelled { session_id });
        }
    }
}

/// One request in the diagnostic log: when it came, how it ended and after how long. A request
/// that never ends (a transfer stuck at 0 B) shows as a start with no end. The presence checks
/// (`info`, `register`) come every few seconds from every device and are logged at debug only.
/// Tokens and PINs in the query are never written; sessions and files go by their first 8
/// characters.
struct RequestLog {
    ip: IpAddr,
    what: String,
    started: Instant,
    quiet: bool,
    answered: bool,
}

impl RequestLog {
    fn start<B>(req: &hyper::Request<B>, ip: IpAddr) -> Self {
        let name = req.uri().path().rsplit('/').find(|part| !part.is_empty()).unwrap_or("page");
        let quiet = matches!(name, "info" | "register");
        let query = req.uri().query();
        let mut what = format!("{} {name}", req.method());
        for (key, label) in [("sessionId", "session"), ("fileId", "file")] {
            if let Some(value) = query_value(query, key) {
                what.push_str(&format!(" {label} {}", short_id(value)));
            }
        }
        if let (Some(offset), Some(length)) = (query_value(query, "offset"), query_value(query, "length")) {
            what.push_str(&format!(" part {offset}+{length}"));
        }
        if quiet {
            tracing::debug!("{ip} asks: {what}");
        } else {
            tracing::info!("{ip} asks: {what}");
        }
        Self { ip, what, started: Instant::now(), quiet, answered: false }
    }

    fn answered(mut self, status: StatusCode) {
        self.answered = true;
        let ms = self.started.elapsed().as_millis();
        if self.quiet && status.is_success() {
            tracing::debug!("{} answered {} for {} after {ms} ms", self.ip, status.as_u16(), self.what);
        } else {
            tracing::info!("{} answered {} for {} after {ms} ms", self.ip, status.as_u16(), self.what);
        }
    }
}

impl Drop for RequestLog {
    fn drop(&mut self) {
        if !self.answered {
            let ms = self.started.elapsed().as_millis();
            tracing::info!(
                "{}: {} ended without an answer after {ms} ms (connection closed)",
                self.ip,
                self.what
            );
        }
    }
}

/// The value of `key` in a URL query, as it is (only ids and numbers are looked up).
fn query_value<'a>(query: Option<&'a str>, key: &str) -> Option<&'a str> {
    query?.split('&').find_map(|pair| pair.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v))
}

/// The first 8 characters of an id: enough to follow one transfer through the log.
pub(crate) fn short_id(id: &str) -> &str {
    id.char_indices().nth(8).map_or(id, |(at, _)| &id[..at])
}

/// The longest list of files a sender may announce, in bytes: about 40,000 files. The usual
/// limit of 2 MB turned folders of about 10,000 files away. It is read before anything is asked,
/// so it stays small enough for a phone.
const MAX_FILE_LIST: usize = 10 * 1024 * 1024;
/// How much of a list past [`MAX_FILE_LIST`] is still read, and dropped, before it is refused.
const MAX_DROPPED_LIST: usize = 100 * 1024 * 1024;
/// How long reading the rest of such a list may take.
const DROP_LIST_FOR: Duration = Duration::from_secs(30);

/// Reads the list of files a sender announces, and refuses one past [`MAX_FILE_LIST`] with a 413.
/// The rest of a refused list is read and dropped first: closing the connection on a sender that
/// is still writing makes it see a lost connection (always on Windows) instead of the answer.
async fn limit_file_list(req: Request, next: Next) -> Response {
    let (parts, body) = req.into_parts();
    let mut body = body.into_data_stream();
    let mut list = Vec::new();
    while let Some(chunk) = body.next().await {
        let Ok(chunk) = chunk else {
            return StatusCode::BAD_REQUEST.into_response();
        };
        if list.len() + chunk.len() > MAX_FILE_LIST {
            drop(list);
            let rest = async {
                let mut dropped = 0;
                while let Some(Ok(chunk)) = body.next().await {
                    dropped += chunk.len();
                    if dropped > MAX_DROPPED_LIST {
                        break;
                    }
                }
            };
            let _ = tokio::time::timeout(DROP_LIST_FOR, rest).await;
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        }
        list.extend_from_slice(&chunk);
    }
    next.run(Request::from_parts(parts, Body::from(list))).await
}

fn build_router(shared: Arc<SharedServerState>) -> Router {
    Router::new()
        .route("/", get(handle_web_portal))
        .route("/receive", get(handle_receive_page))
        .route("/api/localsend/v2/info", get(handle_info))
        .route("/api/localsend/v1/info", get(handle_info))
        .route("/api/localsend/v2/register", post(handle_register))
        .route("/api/localsend/v1/register", post(handle_register))
        .route(
            "/api/localsend/v2/prepare-upload",
            post(handle_prepare_upload)
                .layer(DefaultBodyLimit::max(MAX_FILE_LIST))
                .layer(from_fn(limit_file_list)),
        )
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
    Extension(PeerCert(cert_fp)): Extension<PeerCert>,
    Query(pin_query): Query<PrepareUploadQuery>,
    Json(req): Json<PrepareUploadRequestDto>,
) -> Response {
    // Sizes that add up past what a u64 holds would wrap around and seem to fit.
    let Some(total) = req.files.values().try_fold(0u64, |sum, f| sum.checked_add(f.size)) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if req.files.is_empty() {
        return StatusCode::BAD_REQUEST.into_response();
    }

    let (required_pin, auto_accept) = {
        let cfg = shared.cfg.read().await;
        (cfg.pin.clone(), cfg.auto_accept)
    };

    if let Err(status) = check_pin(&shared, peer_ip, required_pin.as_deref(), pin_query.pin.as_deref()) {
        return status.into_response();
    }
    if req.files.values().any(|f| f.preview.as_ref().is_some_and(|p| p.len() > MAX_PREVIEW_BYTES)) {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }

    // The certificate proves who sends; the reported fingerprint must match it.
    let proven_fp = cert_fp.filter(|fp| fp.eq_ignore_ascii_case(req.info.fingerprint.trim()));
    let proven = proven_fp.is_some();
    let owner = proven_fp.as_deref().map(str::to_ascii_lowercase);

    if !make_room_for_session(&shared, peer_ip, owner.as_deref()).await {
        return StatusCode::CONFLICT.into_response();
    }

    let session_id = uuid::Uuid::new_v4().to_string();
    // A GlideSend sender that asks to continue, with files a broken transfer of its left here.
    let resumable = ACCEPTS_RANGED_UPLOADS && pin_query.glidesend_resume;
    let continues = match (resumable, owner.as_deref()) {
        (true, Some(owner)) => continued_session(&shared, owner, &req.files),
        _ => None,
    };
    // The same device going on with a transfer that was accepted here and broke off is not
    // asked about again, when it sends only files that transfer had.
    let goes_on = match (continues.as_deref(), owner.as_deref()) {
        (Some(old), Some(owner)) => {
            let stopped = shared.stopped.lock().unwrap_or_else(|p| p.into_inner());
            accepted_before(&stopped, owner, old, &req.files, Instant::now())
        }
        _ => false,
    };
    let message = message_of(&req.files).cloned();
    // A message's text comes with the request and needs no room; files that do not fit are
    // asked about even when their sender would be let in without asking.
    let own_folder = owner.as_deref().and_then(|owner| {
        shared.device_folders.lock().unwrap_or_else(|p| p.into_inner()).get(owner).cloned()
    });
    let usual_folder = match &own_folder {
        Some(folder) => folder.clone(),
        None => shared.cfg.read().await.folder(),
    };
    // Kept files of other broken transfers give way to it, once it is accepted.
    let give_way = could_give_way(&shared, owner.as_deref(), &req.files, &usual_folder).await;
    let give_way = give_way.iter().fold(0, |sum: u64, (_, bytes)| sum.saturating_add(*bytes));
    let room = room_for_new_session(&shared, &usual_folder).await;
    let room = room.map(|room| room.saturating_add(give_way));
    // What a broken transfer left here is taken up, not written again.
    let kept = if resumable { kept_bytes(&shared, owner.as_deref(), req.files.values()) } else { 0 };
    let fits = message.is_some() || room.is_none_or(|room| total.saturating_sub(kept) <= room);
    let auto_accept = fits
        && (auto_accept || goes_on || {
            match proven_fp {
                Some(fp) => shared.quick_save_from.read().await.contains(&fp.to_ascii_lowercase()),
                None => false,
            }
        });
    tracing::info!(
        "request {} from {:?} ({peer_ip}, {}): {} file(s), {total} bytes{}, {}",
        short_id(&session_id),
        req.info.alias,
        if proven { "certificate checked" } else { "no certificate" },
        req.files.len(),
        if continues.is_some() { ", going on from a broken transfer" } else { "" },
        if message.is_some() && auto_accept {
            "a message"
        } else if auto_accept {
            "taken without asking"
        } else if fits {
            "asking"
        } else {
            "asking: it does not fit"
        }
    );
    let peer = PeerDevice::from_register(req.info, peer_ip);

    if auto_accept {
        if let Some(file) = message {
            if !message_allowed(&shared, peer_ip, Instant::now()) {
                return messages_too_fast(&shared, peer_ip, Instant::now());
            }
            let _ = shared.event_tx.send(ServerEvent::MessageReceived { peer, proven, file });
            return StatusCode::NO_CONTENT.into_response();
        }
    }

    // Held while the user is asked: a second request from the address meanwhile is turned away.
    let mut _asking = None;
    let decision = if auto_accept {
        IncomingSessionDecision::AcceptAll
    } else {
        let Some(slot) = PromptSlot::take(&shared, peer_ip, owner.as_deref(), &session_id) else {
            return StatusCode::CONFLICT.into_response();
        };
        let withdrawn = slot.withdrawn.clone();
        _asking = Some(slot);
        let (tx, rx) = oneshot::channel();
        let mut sorted_files: Vec<FileDto> = req.files.values().cloned().collect();
        sorted_files.sort_by(|a, b| a.file_name.cmp(&b.file_name));
        if shared
            .event_tx
            .send(ServerEvent::IncomingTransferRequest {
                session_id: session_id.clone(),
                peer: peer.clone(),
                proven,
                files: sorted_files,
                decision_tx: tx,
                continues: continues.clone(),
                room,
            })
            .is_err()
        {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        // Dropped unanswered, the guard takes the request down in the app. That happens when
        // nobody answers in time, and when the sender disconnects while it waits (hyper drops
        // this handler with its connection).
        let mut withdrawal =
            PromptWithdrawal { event_tx: shared.event_tx.clone(), session_id: Some(session_id.clone()) };
        let answer = tokio::select! {
            answer = tokio::time::timeout(ANSWER_WAIT, rx) => answer,
            () = withdrawn.cancelled() => {
                shared.folder_for.lock().unwrap_or_else(|p| p.into_inner()).remove(&session_id);
                return (StatusCode::FORBIDDEN, [(NO_ANSWER_HEADER, "1")]).into_response();
            }
        };
        match answer {
            Ok(Ok(d)) => {
                withdrawal.session_id = None;
                d
            }
            // Nobody can be asked (the CLI takes everything without asking): files that do
            // not fit are refused for want of space, not declined.
            Ok(Err(_)) if !fits => {
                let room = room.unwrap_or(0);
                return (StatusCode::INSUFFICIENT_STORAGE, [(ROOM_HEADER, room.to_string())]).into_response();
            }
            Ok(Err(_)) => IncomingSessionDecision::Reject,
            Err(_) => {
                tracing::info!("request {}: no answer in time", short_id(&session_id));
                shared.folder_for.lock().unwrap_or_else(|p| p.into_inner()).remove(&session_id);
                return (StatusCode::FORBIDDEN, [(NO_ANSWER_HEADER, "1")]).into_response();
            }
        }
    };
    // The folder the user picked for this request, else its device's own, else the usual one as
    // it is now.
    // A transfer going on from one that broke off goes on in that one's folder.
    let chosen =
        shared.folder_for.lock().unwrap_or_else(|p| p.into_inner()).remove(&session_id).map(|(f, _)| f);
    let earlier = continues.as_deref().and_then(|old| {
        let stopped = shared.stopped.lock().unwrap_or_else(|p| p.into_inner());
        stopped.iter().find(|t| t.session_id == old).map(|t| t.folder.clone())
    });
    let folder = match chosen.or(earlier).or(own_folder) {
        Some(folder) => folder,
        None => shared.cfg.read().await.folder(),
    };

    let accepted_ids: HashSet<String> = match decision {
        IncomingSessionDecision::AcceptAll => req.files.keys().cloned().collect(),
        IncomingSessionDecision::AcceptSelected(ids) => ids,
        IncomingSessionDecision::Reject => {
            tracing::info!("request {}: declined", short_id(&session_id));
            return StatusCode::FORBIDDEN.into_response();
        }
        IncomingSessionDecision::AlreadyHere => {
            tracing::info!("request {}: every file is here already", short_id(&session_id));
            return (StatusCode::NO_CONTENT, [(ALREADY_HERE_HEADER, "1")]).into_response();
        }
    };
    tracing::info!(
        "request {}: {} of {} file(s) taken",
        short_id(&session_id),
        accepted_ids.len(),
        req.files.len()
    );

    // Nothing taken, or a message: its text came with the request.
    if accepted_ids.is_empty() || message.is_some() {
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

    // Checked again: the space may have gone while the user was choosing.
    let kept = if resumable { kept_bytes(&shared, owner.as_deref(), accepted_files.values()) } else { 0 };
    let needed = accepted_files.values().map(|f| f.size).sum::<u64>().saturating_sub(kept);
    let room = make_room(&shared, owner.as_deref(), &accepted_files, &folder, needed).await;
    if let Some(room) = room.filter(|&room| room < needed) {
        let _ = shared.event_tx.send(ServerEvent::NoRoom { session_id: session_id.clone(), needed, room });
        return (StatusCode::INSUFFICIENT_STORAGE, [(ROOM_HEADER, room.to_string())]).into_response();
    }
    // An accepted request that cannot start is taken down in the app, as an unanswered one is.
    let not_started = |status: StatusCode| {
        let _ = shared.event_tx.send(ServerEvent::SessionCancelled { session_id: session_id.clone() });
        status.into_response()
    };

    let into = folder.clone();
    let _ = tokio::task::spawn_blocking(move || crate::leftovers::receiving_into(&into)).await;

    // A GlideSend sender that asks to continue gets back what a broken transfer of the same
    // file left here: the file goes on from those ranges instead of from the start.
    let mut parted = HashMap::new();
    let mut in_flight_temp_paths = HashMap::new();
    let mut resume = HashMap::new();
    // For each file taken up, the session it comes from.
    let mut taken_from = HashMap::new();
    if let (true, Some(owner)) = (resumable, owner.as_deref()) {
        for (file_id, dto) in accepted_files.iter().filter(|(_, dto)| dto.sha256.is_none()) {
            let Some((file, have)) = take_unfinished(&shared, owner, dto, &folder).await else {
                continue;
            };
            let have_bytes: u64 = have.iter().map(|(s, e)| e - s).sum();
            taken_from.insert(file_id.clone(), file.session_id.clone());
            in_flight_temp_paths.insert(file_id.clone(), file.temp_path.clone());
            parted.insert(
                file_id.clone(),
                PartedFile {
                    temp_path: file.temp_path,
                    file: file.file,
                    done: have.clone(),
                    in_flight: Vec::new(),
                    cut: Vec::new(),
                    done_bytes: have_bytes,
                    progress: Arc::new(AtomicU64::new(have_bytes)),
                },
            );
            resume.insert(file_id.clone(), have);
        }
    }

    let mut session_guard = shared.sessions.write().await;
    // The user may have answered slowly: the device or the receiver may have got busy since.
    let admission = admit_session(&session_guard, peer_ip, owner.as_deref(), Instant::now());
    let replaced: Vec<ActiveUploadSession> = match admission {
        Admission::Busy => {
            drop(session_guard);
            give_back_unfinished(&shared, owner.as_deref(), &accepted_files, &folder, parted, &taken_from)
                .await;
            return not_started(StatusCode::CONFLICT);
        }
        Admission::Open { replace } => replace
            .iter()
            .filter_map(|id| take_session(&shared, &mut session_guard, id, Unfinished::Keep))
            .collect(),
    };
    // Gone on with now: the next request with the same files is asked about as usual.
    if let Some(old) = continues.as_deref() {
        shared.stopped.lock().unwrap_or_else(|p| p.into_inner()).retain(|t| t.session_id != old);
    }
    let mut started_files: Vec<FileDto> = accepted_files.values().cloned().collect();
    started_files.sort_by(|a, b| a.file_name.cmp(&b.file_name));
    shared.reaper_wake.notify_one();
    session_guard.insert(
        session_id.clone(),
        ActiveUploadSession {
            session_id: session_id.clone(),
            folder,
            peer_ip,
            owner,
            unasked: auto_accept && !goes_on,
            files: accepted_files,
            tokens: tokens.clone(),
            in_flight_temp_paths,
            parted,
            whole: HashMap::new(),
            no_room: HashSet::new(),
            failed: HashSet::new(),
            named: 0,
            flushes: Flushes::new(),
            making: Arc::default(),
            last_activity: Instant::now(),
            cancelled: Arc::new(AtomicBool::new(false)),
            cancel_notify: Arc::new(Notify::new()),
        },
    );
    drop(session_guard);
    for session in replaced {
        close_session(&shared, session, Unfinished::Keep).await;
    }
    let _ = shared.event_tx.send(ServerEvent::SessionStarted {
        session_id: session_id.clone(),
        peer,
        proven,
        files: started_files,
        continues: taken_from.values().next().cloned().or(continues),
    });
    for (file_id, have) in &resume {
        let _ = shared.event_tx.send(ServerEvent::FileResumed {
            session_id: session_id.clone(),
            file_id: file_id.clone(),
            from_bytes: have.iter().map(|(s, e)| e - s).sum(),
        });
    }

    Json(PrepareUploadResponseDto {
        session_id,
        files: tokens,
        glidesend_ranges: ACCEPTS_RANGED_UPLOADS,
        glidesend_resume: resume,
    })
    .into_response()
}

/// Puts unfinished files taken up for a session that could not start back where they were kept.
async fn give_back_unfinished(
    shared: &Arc<SharedServerState>,
    owner: Option<&str>,
    files: &HashMap<String, FileDto>,
    folder: &Folder,
    parted: HashMap<String, PartedFile>,
    taken_from: &HashMap<String, String>,
) {
    let Some(owner) = owner else {
        return;
    };
    let back = parted
        .into_iter()
        .filter_map(|(file_id, p)| {
            let dto = files.get(&file_id)?;
            Some(UnfinishedFile {
                owner: owner.to_string(),
                session_id: taken_from.get(&file_id)?.clone(),
                file_name: dto.file_name.clone(),
                size: dto.size,
                modified: dto.modified,
                folder: folder.clone(),
                temp_path: p.temp_path,
                file: p.file,
                done: p.done,
                cut: Vec::new(),
                kept_at: Instant::now(),
            })
        })
        .collect();
    keep_unfinished(shared, back).await;
}

/// Deletes `path` in `folder` on a blocking thread (a document provider may be slow).
async fn remove_in(folder: &Folder, path: PathBuf) {
    let folder = folder.clone();
    let _ = tokio::task::spawn_blocking(move || folder.remove(&path)).await;
}

async fn cleanup_failed_upload_part(
    shared: &Arc<SharedServerState>,
    session_id: &str,
    file_id: &str,
    folder: &Folder,
    temp_path: &Path,
) {
    remove_in(folder, temp_path.to_path_buf()).await;
    let mut guard = shared.sessions.write().await;
    if let Some(session) = guard.get_mut(session_id) {
        session.in_flight_temp_paths.remove(file_id);
        session.whole.remove(file_id);
    }
}

async fn handle_upload(
    State(shared): State<Arc<SharedServerState>>,
    Extension(PeerIp(peer_ip)): Extension<PeerIp>,
    Extension(PeerCert(cert_fp)): Extension<PeerCert>,
    Query(query): Query<UploadQuery>,
    req: Request,
) -> Response {
    // In its own task: a connection that closes takes its handler with it at once, wherever
    // that is. An upload then never got to give its range back, and every later try for the
    // same bytes was answered 409. The task sees the body end instead, and tidies up.
    let (head, body) = req.into_parts();
    let (unread_tx, unread) = oneshot::channel();
    let body = UploadBody { body: Some(body.into_data_stream()), unread: Some(unread_tx) };
    let req = Request::from_parts(head, Body::from_stream(body));
    let upload = tokio::spawn(receive_upload(shared, peer_ip, cert_fp, query, req));
    let answer = upload.await.unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response());
    match unread.await {
        Ok(rest) => answer_before_the_end(answer, rest),
        Err(_) => answer,
    }
}

/// The body of an upload. Dropped before its end, it hands what is left of it to `unread`.
struct UploadBody {
    body: Option<BodyDataStream>,
    unread: Option<oneshot::Sender<BodyDataStream>>,
}

impl Stream for UploadBody {
    type Item = Result<Bytes, axum::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let Some(body) = self.body.as_mut() else {
            return Poll::Ready(None);
        };
        let next = ready!(body.poll_next_unpin(cx));
        if !matches!(next, Some(Ok(_))) {
            self.body = None;
        }
        Poll::Ready(next)
    }
}

impl Drop for UploadBody {
    fn drop(&mut self) {
        if let (Some(body), Some(unread)) = (self.body.take(), self.unread.take()) {
            let _ = unread.send(body);
        }
    }
}

/// How long the rest of an upload that was answered before its end is still read.
const READ_REST_FOR: Duration = Duration::from_secs(2);

/// Sends the head of `answer` at once, then reads and drops the `rest` of the upload for a
/// while. Closing a connection on bytes nobody read resets it, and the sender may lose the
/// answer with it: it then saw a broken connection each time it sent a range that was here
/// already.
fn answer_before_the_end(answer: Response, mut rest: BodyDataStream) -> Response {
    let read_rest = async move {
        let _ =
            tokio::time::timeout(READ_REST_FOR, async { while let Some(Ok(_)) = rest.next().await {} }).await;
    };
    let nothing =
        futures_util::stream::once(read_rest).filter_map(|()| async { None::<Result<Bytes, axum::Error>> });
    answer.map(|_| Body::from_stream(nothing))
}

async fn receive_upload(
    shared: Arc<SharedServerState>,
    peer_ip: IpAddr,
    cert_fp: Option<String>,
    query: UploadQuery,
    req: Request,
) -> Response {
    let (Some(session_id), Some(file_id), Some(token)) = (query.session_id, query.file_id, query.token)
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };

    if finished_before(&shared, &session_id, &file_id, &token, peer_ip) {
        return already_received(req).await;
    }
    let (file_dto, cancel_flag, cancel_notify, hanging) = {
        let mut guard = shared.sessions.write().await;
        let Some(session) = guard.get_mut(&session_id) else {
            return session_over(&shared, &session_id);
        };
        if session.peer_ip != peer_ip {
            // The same device at a new address (another Wi-Fi, a new lease): it may go on, in a
            // new session. Anyone else is just refused.
            let same_device = match (&cert_fp, &session.owner) {
                (Some(fp), Some(owner)) => fp.eq_ignore_ascii_case(owner),
                _ => false,
            };
            return if same_device { broke_off() } else { StatusCode::FORBIDDEN.into_response() };
        }
        if session.cancelled.load(Ordering::Acquire) {
            return StatusCode::FORBIDDEN.into_response();
        }
        if session.failed.contains(&file_id) {
            return gone();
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
        // Earlier requests for these bytes that still seem to run. A request that carries no
        // such bytes only asks what became of the file, and ends nothing.
        let start = query.offset.unwrap_or(0);
        let length = query.length.unwrap_or(dto.size);
        let declared = req.headers().get(header::CONTENT_LENGTH).and_then(|v| v.to_str().ok());
        let mut hanging = Vec::new();
        if declared.is_none_or(|v| v.trim().parse() == Ok(length)) {
            hanging.extend(session.whole.get(&file_id).cloned());
            // A file never arrives both ways at once: one sent whole does not end its parts.
            if let (Some(parted), Some(_)) = (session.parted.get(&file_id), query.offset) {
                hanging.extend(parted.arriving_in(start, start.saturating_add(length)));
            }
        }
        (dto, session.cancelled.clone(), session.cancel_notify.clone(), hanging)
    };
    if !hanging.is_empty() {
        tracing::info!("session {}: a file is sent again, ending its hanging upload", short_id(&session_id));
        replace_arrivals(hanging).await;
        // It may have had everything already.
        if finished_before(&shared, &session_id, &file_id, &token, peer_ip) {
            return already_received(req).await;
        }
    }

    match (query.offset, query.length) {
        (None, None) => {}
        #[cfg(any(unix, windows))]
        (Some(offset), Some(length)) => {
            let part =
                PartRequest { session_id, file_id, file_dto, offset, length, cancel_flag, cancel_notify };
            return receive_part(&shared, part, req).await;
        }
        _ => return StatusCode::BAD_REQUEST.into_response(),
    }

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
            // A sender asking what became of a file whose connection broke.
            let full = {
                let sessions = shared.sessions.read().await;
                let asked = sessions.get(&session_id).filter(|_| declared_cl == 0);
                asked.filter(|s| s.no_room.contains(&file_id)).map(|s| s.folder.clone())
            };
            return match full {
                Some(folder) => no_room_left(&shared, &session_id, &folder).await.1,
                None => StatusCode::BAD_REQUEST.into_response(),
            };
        }
    }

    let temp_name = temp_part_name(&file_dto.file_name);

    let (arrival, _ended) = Arrival::new();
    let (folder, temp_path, flushes) = {
        let mut guard = shared.sessions.write().await;
        let Some(session) = guard.get_mut(&session_id) else {
            return session_over(&shared, &session_id);
        };
        if session.cancelled.load(Ordering::Acquire) {
            return StatusCode::FORBIDDEN.into_response();
        }
        if session.parted.contains_key(&file_id) || session.in_flight_temp_paths.contains_key(&file_id) {
            return StatusCode::CONFLICT.into_response();
        }
        let temp_path = session.folder.dir.join(temp_name);
        session.in_flight_temp_paths.insert(file_id.clone(), temp_path.clone());
        session.whole.insert(file_id.clone(), arrival.clone());
        (session.folder.clone(), temp_path, session.flushes.clone())
    };

    // Disk writes happen on a blocking thread fed through a bounded queue (no extra copies),
    // so writing overlaps TLS decryption of the next chunks.
    let mut writer = FileWriter::create(folder.clone(), temp_path.clone(), WRITE_QUEUE_CHUNKS);
    let mut hasher = file_dto.sha256.as_ref().map(|_| Sha256::new());

    let mut body_stream = req.into_body().into_data_stream();
    let mut received_bytes: u64 = 0;
    let mut last_reported_bytes: u64 = 0;
    let mut last_activity_bytes: u64 = 0;
    let mut last_activity_at = Instant::now();

    // Listening before the flag is read: a cancel between the two is not missed
    // (`notify_waiters` wakes only listeners already there).
    let cancelled = cancel_notify.notified();
    tokio::pin!(cancelled);
    cancelled.as_mut().enable();
    // Ends the upload when nothing comes for BODY_STALL; moved on at most once a second.
    let stall = tokio::time::sleep(BODY_STALL);
    tokio::pin!(stall);
    let mut stall_moved = Instant::now();
    let mut last_reported_at = Instant::now();
    let mut write_error = None;
    let failure: Option<StatusCode> = loop {
        if cancel_flag.load(Ordering::Acquire) {
            break Some(StatusCode::FORBIDDEN);
        }

        let next_chunk = tokio::select! {
            _ = cancelled.as_mut() => break Some(StatusCode::FORBIDDEN),
            () = arrival.stop.cancelled() => break Some(StatusCode::CONFLICT),
            () = &mut stall => break Some(StatusCode::REQUEST_TIMEOUT),
            item = body_stream.next() => item,
        };

        let Some(chunk_res) = next_chunk else {
            break None;
        };
        let Ok(chunk) = chunk_res else {
            break Some(StatusCode::BAD_REQUEST);
        };
        if stall_moved.elapsed() >= Duration::from_secs(1) {
            stall_moved = Instant::now();
            stall.as_mut().reset(tokio::time::Instant::now() + BODY_STALL);
        }

        let next_total = received_bytes.saturating_add(chunk.len() as u64);
        if next_total > file_dto.size {
            break Some(StatusCode::PAYLOAD_TOO_LARGE);
        }
        if let Some(h) = hasher.as_mut() {
            h.update(&chunk);
        }
        if let Err(err) = writer.write(chunk).await {
            write_error = Some(err);
            break Some(StatusCode::INTERNAL_SERVER_ERROR);
        }
        received_bytes = next_total;
        arrival.received.store(received_bytes, Ordering::Relaxed);

        if active_again(received_bytes - last_activity_bytes, &mut last_activity_at) {
            last_activity_bytes = received_bytes;
            if let Some(session) = shared.sessions.write().await.get_mut(&session_id) {
                session.last_activity = Instant::now();
            }
        }

        if (received_bytes - last_reported_bytes >= 256 * 1024
            && last_reported_at.elapsed() >= PROGRESS_EVERY)
            || received_bytes == file_dto.size
        {
            last_reported_bytes = received_bytes;
            last_reported_at = Instant::now();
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
    tracing::debug!(
        "session {}: file {:?} came in with {received_bytes} of {} bytes{}",
        short_id(&session_id),
        file_dto.file_name,
        file_dto.size,
        failure.map(|s| format!(", refused with {}", s.as_u16())).unwrap_or_default()
    );
    if let Some(status) = failure {
        writer.abort().await;
        cleanup_failed_upload_part(&shared, &session_id, &file_id, &folder, &temp_path).await;
        return if let Some(err) = write_error {
            not_written(&shared, &session_id, &file_id, &folder, &err).await
        } else if status == StatusCode::FORBIDDEN {
            session_over(&shared, &session_id)
        } else {
            status.into_response()
        };
    }

    let written = if file_dto.size < FLUSH_BESIDE_BELOW {
        match writer.finish_unflushed().await {
            Ok(file) => flushes.add(file).await,
            Err(err) => Err(err),
        }
    } else {
        writer.finish().await
    };
    if let Err(err) = written {
        cleanup_failed_upload_part(&shared, &session_id, &file_id, &folder, &temp_path).await;
        return not_written(&shared, &session_id, &file_id, &folder, &err).await;
    }

    if cancel_flag.load(Ordering::Acquire) {
        cleanup_failed_upload_part(&shared, &session_id, &file_id, &folder, &temp_path).await;
        return session_over(&shared, &session_id);
    }

    if let (Some(expected_hex), Some(h)) = (file_dto.sha256.as_deref(), hasher) {
        let actual_hex = crate::crypto::lower_hex(&h.finalize());
        if !constant_time_hex_eq(expected_hex, &actual_hex) {
            cleanup_failed_upload_part(&shared, &session_id, &file_id, &folder, &temp_path).await;
            return StatusCode::UNPROCESSABLE_ENTITY.into_response();
        }
    }

    finalize_received_file(&shared, &session_id, &file_id, &folder, &temp_path, &file_dto).await
}

/// A file received before, for [`GlideSendServer::update_known_copies`].
#[derive(Clone, Debug)]
pub struct KnownCopy {
    /// Its name as its sender gave it, with or without folders.
    pub name: String,
    pub size: u64,
    /// Where it is, and the folder it is read through.
    pub path: PathBuf,
    pub folder: Folder,
}

/// What files that may be the same have in common: the name without its folders, and the size.
fn copy_key(name: &str, size: u64) -> (String, u64) {
    (crate::sanitize::sanitize_file_name(name), size)
}

/// The file here that holds the same bytes as the one just received at `temp`, for a transfer
/// nobody was asked about: the file whose name it would take, or one received before under the
/// same name. Every byte is compared, since nobody looks at what is left out.
async fn same_file_here(
    shared: &Arc<SharedServerState>,
    session_id: &str,
    folder: &Folder,
    temp: &Path,
    file: &FileDto,
) -> Option<PathBuf> {
    // An empty file is the same as any other, and costs nothing to keep.
    if file.size == 0 || !shared.sessions.read().await.get(session_id)?.unasked {
        return None;
    }
    let known = {
        let copies = shared.known_copies.lock().unwrap_or_else(|p| p.into_inner());
        copies.as_ref()?.get(&copy_key(&file.file_name, file.size)).cloned()
    };
    let (folder, temp, size) = (folder.clone(), temp.to_path_buf(), file.size);
    let taken = folder.dir.join(crate::sanitize::sanitize_relative_path(&file.file_name));
    tokio::task::spawn_blocking(move || {
        let places = std::iter::once((folder.clone(), taken)).chain(known.map(|k| (k.folder, k.path)));
        places
            .filter(|(at, path)| at.holds(path, size) && *path != temp)
            .find(|(at, path)| {
                let same = || crate::io::same_bytes(&folder.open(&temp)?, &at.open(path)?);
                same().unwrap_or(false)
            })
            .map(|(_, path)| path)
    })
    .await
    .ok()
    .flatten()
}

/// Gives a fully received temp file its final name, reports it and ends the session after its
/// last file.
async fn finalize_received_file(
    shared: &Arc<SharedServerState>,
    session_id: &str,
    file_id: &str,
    folder: &Folder,
    temp_path: &Path,
    file: &FileDto,
) -> Response {
    // Pick the final name and rename in one blocking step. The lock keeps two uploads from
    // choosing the same "name (1).ext".
    let rename_lock = {
        let mut locks = shared.rename_locks.lock().unwrap_or_else(|p| p.into_inner());
        locks.entry(folder.dir.clone()).or_default().clone()
    };
    let (rename_folder, rename_temp, rename_name, changed) =
        (folder.clone(), temp_path.to_path_buf(), file.file_name.clone(), file.last_changed());
    let same = same_file_here(shared, session_id, folder, temp_path, file).await;
    let already_here = same.is_some();
    let renamed = tokio::task::spawn_blocking(move || -> std::io::Result<PathBuf> {
        if let Some(same) = same {
            rename_folder.remove(&rename_temp);
            return Ok(same);
        }
        let _guard = rename_lock.lock().unwrap_or_else(|p| p.into_inner());
        rename_folder.finish(&rename_temp, &rename_name, changed)
    })
    .await;
    let final_path = match renamed {
        Ok(Ok(p)) => p,
        // The bytes are all here but cannot be kept: final for this file, whatever the reason.
        failed => {
            let reason = match failed {
                Ok(Err(err)) => {
                    tracing::warn!("session {}: naming failed: {err}", short_id(session_id));
                    NotSavedReason::of(&err)
                }
                _ => None,
            };
            let reason = reason.unwrap_or(NotSavedReason::Other);
            return not_saved(shared, session_id, file_id, folder, reason).await;
        }
    };

    // The last file of a session is saved once every other one is safe on the drive too.
    let flushes = {
        let mut guard = shared.sessions.write().await;
        guard.get_mut(session_id).and_then(|session| {
            session.named += 1;
            (session.named == session.tokens.len()).then(|| session.flushes.clone())
        })
    };
    if let Some(flushes) = flushes {
        let dir = folder.documents.is_none().then(|| final_path.parent().map(Path::to_path_buf)).flatten();
        if let Err(err) = flushes.finish(dir).await {
            cleanup_failed_upload_part(shared, session_id, file_id, folder, temp_path).await;
            if let Some(session) = shared.sessions.write().await.get_mut(session_id) {
                session.named = session.named.saturating_sub(1);
            }
            return not_written(shared, session_id, file_id, folder, &err).await;
        }
    }

    let _ = shared.event_tx.send(ServerEvent::FileCompleted {
        session_id: session_id.to_string(),
        file_id: file_id.to_string(),
        saved_path: final_path,
        already_here,
    });

    {
        let mut guard = shared.sessions.write().await;
        let finished = guard.get_mut(session_id).is_some_and(|session| {
            session.last_activity = Instant::now();
            session.in_flight_temp_paths.remove(file_id);
            session.whole.remove(file_id);
            session.named = session.named.saturating_sub(1);
            if let Some(token) = session.tokens.remove(file_id) {
                note_finished(shared, session_id, file_id, token, session.peer_ip);
            }
            session.tokens.is_empty()
        });
        // With a file that was not saved it is over as well, but did not come whole. It stays a
        // while to answer that file's other parts, as in [`not_saved`].
        let whole = guard.get(session_id).is_none_or(|session| session.failed.is_empty());
        if finished && whole {
            guard.remove(session_id);
        } else if finished {
            let session_id = session_id.to_string();
            let _ = shared.event_tx.send(ServerEvent::SessionCancelled { session_id });
        }
    }

    StatusCode::OK.into_response()
}

/// One byte range of a file, as sent by a GlideSend sender over one of several connections.
#[cfg(any(unix, windows))]
struct PartRequest {
    session_id: String,
    file_id: String,
    file_dto: FileDto,
    offset: u64,
    length: u64,
    cancel_flag: Arc<AtomicBool>,
    cancel_notify: Arc<Notify>,
}

/// Makes the temp file the parts of a file are written to, unless an earlier part has. A slow
/// drive or document provider can take long over it, so the sessions are not locked meanwhile:
/// only the other parts that need the file wait.
#[cfg(any(unix, windows))]
async fn make_parted_file(
    shared: &Arc<SharedServerState>,
    session_id: &str,
    file_id: &str,
    file: &FileDto,
) -> Result<(), Response> {
    let making = match shared.sessions.read().await.get(session_id) {
        None => return Err(session_over(shared, session_id)),
        Some(session) if session.parted.contains_key(file_id) => return Ok(()),
        Some(session) => session.making.clone(),
    };
    let making = making.lock_owned().await;
    let (folder, temp_path) = {
        let mut guard = shared.sessions.write().await;
        let Some(session) = guard.get_mut(session_id) else {
            return Err(session_over(shared, session_id));
        };
        if session.parted.contains_key(file_id) {
            return Ok(());
        }
        if session.failed.contains(file_id) {
            return Err(gone());
        }
        if session.in_flight_temp_paths.contains_key(file_id) || !session.tokens.contains_key(file_id) {
            return Err(StatusCode::CONFLICT.into_response()); // arriving as one request, or come
        }
        let temp_path = session.folder.dir.join(temp_part_name(&file.file_name));
        session.in_flight_temp_paths.insert(file_id.to_string(), temp_path.clone());
        (session.folder.clone(), temp_path)
    };
    // A task of its own: this part's connection may break before the file is there, and then
    // nobody would know of it.
    let (shared, session_id, file_id, size) =
        (shared.clone(), session_id.to_string(), file_id.to_string(), file.size);
    let made = tokio::spawn(async move {
        let _making = making;
        let (create_folder, create_path) = (folder.clone(), temp_path.clone());
        let created = tokio::task::spawn_blocking(move || -> std::io::Result<std::fs::File> {
            let file = create_folder.create(&create_path)?;
            if let Err(err) = check_size_limit(&file, size) {
                create_folder.remove(&create_path);
                return Err(err);
            }
            Ok(file)
        })
        .await
        .unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())));
        let mut guard = shared.sessions.write().await;
        let session = guard.get_mut(&session_id);
        match (created, session) {
            (Ok(file), Some(session)) => {
                session.parted.insert(
                    file_id,
                    PartedFile {
                        temp_path,
                        file: Arc::new(file),
                        done: Vec::new(),
                        in_flight: Vec::new(),
                        cut: Vec::new(),
                        done_bytes: 0,
                        progress: Arc::new(AtomicU64::new(0)),
                    },
                );
                Ok(())
            }
            // The transfer ended meanwhile.
            (Ok(_), None) => {
                drop(guard);
                remove_in(&folder, temp_path).await;
                Err(session_over(&shared, &session_id))
            }
            (Err(err), session) => {
                if let Some(session) = session {
                    session.in_flight_temp_paths.remove(&file_id);
                }
                drop(guard);
                Err(not_written(&shared, &session_id, &file_id, &folder, &err).await)
            }
        }
    });
    made.await.unwrap_or_else(|_| Err(StatusCode::INTERNAL_SERVER_ERROR.into_response()))
}

/// Receives bytes `offset..offset + length` of a file and writes them in place. The first part
/// creates the temp file; the part that completes the file renames it.
#[cfg(any(unix, windows))]
async fn receive_part(shared: &Arc<SharedServerState>, part: PartRequest, req: Request) -> Response {
    let PartRequest { session_id, file_id, file_dto, offset, length, cancel_flag, cancel_notify } = part;
    let size = file_dto.size;
    let Some(end) = offset.checked_add(length) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    // Checksummed files always come whole, so the hash can be computed while receiving.
    if length == 0 || end > size || file_dto.sha256.is_some() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    if let Some(cl_header) = req.headers().get(header::CONTENT_LENGTH) {
        let declared = cl_header.to_str().ok().and_then(|v| v.trim().parse::<u64>().ok());
        if declared != Some(length) {
            return StatusCode::BAD_REQUEST.into_response();
        }
    }

    if let Err(refused) = make_parted_file(shared, &session_id, &file_id, &file_dto).await {
        return refused;
    }
    let (arrival, _ended) = Arrival::new();
    let (file, progress, folder, temp_path, written) = {
        let mut guard = shared.sessions.write().await;
        let Some(session) = guard.get_mut(&session_id) else {
            return session_over(shared, &session_id);
        };
        if session.cancelled.load(Ordering::Acquire) {
            return StatusCode::FORBIDDEN.into_response();
        }
        if session.failed.contains(&file_id) {
            return gone();
        }
        let Some(parted) = session.parted.get_mut(&file_id) else {
            return StatusCode::CONFLICT.into_response();
        };
        // Sent again because the answer to it was lost: it is here, so say so.
        if parted.has(offset, end) {
            return StatusCode::OK.into_response();
        }
        if parted.overlaps_done(offset, end) || !parted.arriving_in(offset, end).is_empty() {
            return StatusCode::CONFLICT.into_response();
        }
        let written = Arc::new(AtomicU64::new(0));
        parted.in_flight.push(InFlightPart {
            start: offset,
            end,
            written: written.clone(),
            arrival: arrival.clone(),
        });
        session.last_activity = Instant::now();
        (
            parted.file.clone(),
            parted.progress.clone(),
            session.folder.clone(),
            parted.temp_path.clone(),
            written,
        )
    };

    let mut writer = FileWriter::create_at(file, offset, WRITE_QUEUE_CHUNKS, written.clone());
    let mut body_stream = req.into_body().into_data_stream();
    let mut received: u64 = 0;
    let mut since_report: u64 = 0;
    let mut since_activity: u64 = 0;
    let mut last_activity_at = Instant::now();

    let cancelled = cancel_notify.notified();
    tokio::pin!(cancelled);
    cancelled.as_mut().enable();
    // Ends the upload when nothing comes for BODY_STALL; moved on at most once a second.
    let stall = tokio::time::sleep(BODY_STALL);
    tokio::pin!(stall);
    let mut stall_moved = Instant::now();
    let mut last_reported_at = Instant::now();
    let mut write_error = None;
    let failure: Option<StatusCode> = loop {
        if cancel_flag.load(Ordering::Acquire) {
            break Some(StatusCode::FORBIDDEN);
        }
        let next_chunk = tokio::select! {
            _ = cancelled.as_mut() => break Some(StatusCode::FORBIDDEN),
            () = arrival.stop.cancelled() => break Some(StatusCode::CONFLICT),
            () = &mut stall => break Some(StatusCode::REQUEST_TIMEOUT),
            item = body_stream.next() => item,
        };
        let Some(chunk_res) = next_chunk else {
            break None;
        };
        let Ok(chunk) = chunk_res else {
            break Some(StatusCode::BAD_REQUEST);
        };
        if stall_moved.elapsed() >= Duration::from_secs(1) {
            stall_moved = Instant::now();
            stall.as_mut().reset(tokio::time::Instant::now() + BODY_STALL);
        }
        let n = chunk.len() as u64;
        if received.saturating_add(n) > length {
            break Some(StatusCode::PAYLOAD_TOO_LARGE);
        }
        if let Err(err) = writer.write(chunk).await {
            write_error = Some(err);
            break Some(StatusCode::INTERNAL_SERVER_ERROR);
        }
        received += n;
        since_report += n;
        since_activity += n;
        let total = progress.fetch_add(n, Ordering::AcqRel) + n;

        if active_again(since_activity, &mut last_activity_at) {
            since_activity = 0;
            if let Some(session) = shared.sessions.write().await.get_mut(&session_id) {
                session.last_activity = Instant::now();
            }
        }
        if (since_report >= 256 * 1024 && last_reported_at.elapsed() >= PROGRESS_EVERY) || total == size {
            since_report = 0;
            last_reported_at = Instant::now();
            let _ = shared.event_tx.send(ServerEvent::FileProgress {
                session_id: session_id.clone(),
                file_id: file_id.clone(),
                file_name: file_dto.file_name.clone(),
                received_bytes: total.min(size),
                total_bytes: size,
            });
        }
    };

    let failure = failure.or((received != length).then_some(StatusCode::BAD_REQUEST));
    let failure = match failure {
        Some(status) => {
            writer.abort().await;
            Some(status)
        }
        None => writer.finish().await.err().map(|err| {
            write_error = Some(err);
            StatusCode::INTERNAL_SERVER_ERROR
        }),
    };

    // Record the outcome. A failed part only frees its range so the sender can send it again;
    // the temp file stays for the other parts and goes with the session if it is cancelled.
    let completed = {
        let mut guard = shared.sessions.write().await;
        let Some(session) = guard.get_mut(&session_id) else {
            return session_over(shared, &session_id);
        };
        if session.failed.contains(&file_id) {
            return gone(); // another part could not be written
        }
        let Some(parted) = session.parted.get_mut(&file_id) else {
            return StatusCode::FORBIDDEN.into_response();
        };
        parted.drop_in_flight(offset, end);
        if let Some(status) = failure {
            parted.progress.fetch_sub(received, Ordering::AcqRel);
            // The writer has stopped: what it counted is on disk.
            let on_disk = written.load(Ordering::Acquire).min(length);
            if on_disk > 0 {
                parted.cut.push((offset, offset + on_disk));
            }
            if let Some(err) = write_error {
                drop(guard);
                return not_written(shared, &session_id, &file_id, &folder, &err).await;
            }
            return status.into_response();
        }
        parted.done.push((offset, end));
        parted.done_bytes += length;
        session.last_activity = Instant::now();
        if parted.done_bytes == size {
            session.parted.remove(&file_id)
        } else {
            None
        }
    };

    if cancel_flag.load(Ordering::Acquire) {
        return session_over(shared, &session_id);
    }
    match completed {
        // Every writer has finished, so this handle is the last one open on the file.
        Some(parted) => {
            drop(parted.file);
            finalize_received_file(shared, &session_id, &file_id, &folder, &temp_path, &file_dto).await
        }
        None => StatusCode::OK.into_response(),
    }
}

async fn handle_cancel(
    State(shared): State<Arc<SharedServerState>>,
    Extension(PeerIp(peer_ip)): Extension<PeerIp>,
    Query(query): Query<CancelQuery>,
) -> Response {
    // A device may cancel only its own session. Without a session id it cancels all of its own.
    let ids: Vec<String> = {
        let guard = shared.sessions.read().await;
        match query.session_id.as_deref().filter(|sid| !sid.is_empty()) {
            Some(sid) => match guard.get(sid) {
                None => return StatusCode::OK.into_response(),
                Some(session) if session.peer_ip != peer_ip => return StatusCode::FORBIDDEN.into_response(),
                Some(session) => vec![session.session_id.clone()],
            },
            None => guard.values().filter(|s| s.peer_ip == peer_ip).map(|s| s.session_id.clone()).collect(),
        }
    };

    // The sender ended its transfer: what it left unfinished stays for it to continue.
    close_sessions(&shared, &ids, Unfinished::Keep).await;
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
    {
        // Each visit adds one; without a PIN anyone can add many, so the oldest give way.
        let mut sessions = shared.web_share_sessions.write().await;
        if sessions.len() >= MAX_WEB_SHARE_SESSIONS {
            let now = Instant::now();
            sessions.retain(|_, exp| *exp > now);
            while sessions.len() >= MAX_WEB_SHARE_SESSIONS {
                let Some(oldest) = sessions.iter().min_by_key(|(_, exp)| **exp).map(|(id, _)| id.clone())
                else {
                    break;
                };
                sessions.remove(&oldest);
            }
        }
        sessions.insert(session_id.clone(), expiry);
        shared.reaper_wake.notify_one();
    }

    Json(PrepareDownloadResponseDto {
        info: InfoResponseDto::from(&cfg.self_info),
        session_id,
        files: files.iter().map(QueuedFile::to_dto).collect(),
    })
    .into_response()
}

/// Counts one download for as long as its body is being sent.
struct ActiveDownload(Arc<AtomicUsize>);

impl ActiveDownload {
    fn start(count: &Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::AcqRel);
        Self(count.clone())
    }
}

impl Drop for ActiveDownload {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// What a `Range` header asks of a file.
#[derive(Debug, PartialEq, Eq)]
enum AskedRange {
    /// All of it: also for several ranges and for a header that makes no sense, as HTTP allows.
    Whole,
    /// `len` bytes (at least one) from `start`.
    Part { start: u64, len: u64 },
    /// Nothing the file has.
    Outside,
}

fn asked_range(header: Option<&str>, size: u64) -> AskedRange {
    let digits = |text: &str| -> Option<u64> {
        // Digits past what a u64 holds are past the end of any file.
        (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
            .then(|| text.parse().unwrap_or(u64::MAX))
    };
    let Some((unit, range)) = header.and_then(|h| h.split_once('=')) else {
        return AskedRange::Whole;
    };
    let Some((first, last)) = range.trim().split_once('-') else {
        return AskedRange::Whole;
    };
    if !unit.trim().eq_ignore_ascii_case("bytes") {
        return AskedRange::Whole;
    }
    let (start, end) = match (digits(first), digits(last)) {
        (Some(first), Some(last)) if first <= last => (first, last.saturating_add(1).min(size)),
        (Some(first), None) if last.is_empty() => (first, size),
        // The last so many bytes.
        (None, Some(count)) if first.is_empty() => (size - count.min(size), size),
        _ => return AskedRange::Whole,
    };
    if start < end {
        AskedRange::Part { start, len: end - start }
    } else {
        AskedRange::Outside
    }
}

/// Names a shared file's content, so a browser goes on with a broken download only while the
/// file is the same.
fn download_etag(file: &QueuedFile) -> String {
    let modified = file.source.modified().unwrap_or(0);
    format!("\"{}-{:x}-{modified:x}\"", file.id, file.source.size())
}

async fn handle_download(
    State(shared): State<Arc<SharedServerState>>,
    method: Method,
    headers: HeaderMap,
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

    let size = qf.source.size();
    let etag = download_etag(&qf);
    let sent = |name: header::HeaderName| headers.get(name).and_then(|v| v.to_str().ok());
    // Chrome asks for parts this way when it downloads over several connections.
    if sent(header::IF_MATCH)
        .is_some_and(|tags| !tags.split(',').any(|t| ["*", etag.as_str()].contains(&t.trim())))
    {
        return StatusCode::PRECONDITION_FAILED.into_response();
    }
    // A file that changed since the first part starts over.
    let same_file = sent(header::IF_RANGE).is_none_or(|tag| tag.trim() == etag);
    let asked = sent(header::RANGE).filter(|_| same_file && method == Method::GET);
    let (status, start, len) = match asked_range(asked, size) {
        AskedRange::Whole => (StatusCode::OK, 0, size),
        AskedRange::Part { start, len } => (StatusCode::PARTIAL_CONTENT, start, len),
        AskedRange::Outside => {
            let whole = format!("bytes */{size}");
            return (StatusCode::RANGE_NOT_SATISFIABLE, [(header::CONTENT_RANGE, whole)]).into_response();
        }
    };

    let io_chunk = shared.cfg.read().await.tuning.io_chunk_bytes;
    let Ok(stream) = qf.source.open_stream_range(start, len, io_chunk.max(64 * 1024), 4).await else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    let active = ActiveDownload::start(&shared.downloads);
    let stream = stream.inspect(move |_| {
        let _ = &active;
    });

    let encoded_name = utf8_percent_encode(qf.source.display_name(), NON_ALPHANUMERIC).to_string();
    let content_disp = format!("attachment; filename*=UTF-8''{encoded_name}");

    let mut response = Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, qf.source.mime_type())
        .header(header::CONTENT_LENGTH, len.to_string())
        .header(header::CONTENT_DISPOSITION, content_disp)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::ETAG, etag);
    if status == StatusCode::PARTIAL_CONTENT {
        let part = format!("bytes {start}-{}/{size}", start + len - 1);
        response = response.header(header::CONTENT_RANGE, part);
    }
    response
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn with_browser_translations(page: &str) -> String {
    static SCRIPT: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        // Avoid putting closing script tags into HTML, even through translation strings.
        let catalog = include_str!("browser_i18n.json").replace('<', r"\u003c");
        include_str!("browser_i18n.js").replace("/* CATALOG */ {}", &catalog)
    });
    page.replace("/* GLIDESEND_LOCALES */", SCRIPT.as_str())
}

/// The page a browser uses to send files here ("Receive via link"). It holds no secret: it
/// calls the same prepare-upload and upload endpoints as any LocalSend sender.
async fn handle_receive_page(State(shared): State<Arc<SharedServerState>>) -> Response {
    if !shared.receive_link.load(Ordering::Acquire) {
        return StatusCode::NOT_FOUND.into_response();
    }
    Html(with_browser_translations(include_str!("receive_page.html"))).into_response()
}

/// Serves a zero-secret HTML shell; browser JS calls `POST /api/localsend/v2/prepare-download`
/// (supplying `?pin=...` when required) to obtain a freshly minted ephemeral session token.
async fn handle_web_portal(State(shared): State<Arc<SharedServerState>>) -> Response {
    let page = if shared.web_share_files.read().await.is_empty() {
        "empty"
    } else if shared.cfg.read().await.pin.is_some() {
        "pin"
    } else {
        "files"
    };
    let html = include_str!("share_page.html").replace("/* GLIDESEND_PAGE */", page);
    Html(with_browser_translations(&html)).into_response()
}

#[cfg(test)]
mod admission_tests {
    use super::*;

    /// Every text the browser pages ask for is in English and Arabic, and the other languages
    /// name only keys English has, with the same fields.
    #[test]
    fn browser_texts_are_named_keys_in_every_language() {
        type Texts = std::collections::BTreeMap<String, String>;
        let catalog: std::collections::BTreeMap<String, Texts> =
            serde_json::from_str(include_str!("browser_i18n.json")).unwrap();
        let (english, arabic) = (&catalog["en"], &catalog["ar"]);
        let fields = |text: &str| {
            let mut names: Vec<String> = text
                .split('{')
                .skip(1)
                .filter_map(|part| part.split_once('}'))
                .map(|(name, _)| name.to_string())
                .collect();
            names.sort();
            names
        };
        for (tag, texts) in &catalog {
            for (key, text) in texts {
                let base = english.get(key).unwrap_or_else(|| panic!("{tag}: {key} is not in English"));
                assert!(!text.trim().is_empty(), "{tag}: {key} is empty");
                assert_eq!(fields(text), fields(base), "{tag}: {key} names other fields than English");
            }
        }
        assert_eq!(english.keys().collect::<Vec<_>>(), arabic.keys().collect::<Vec<_>>());
        for page in [include_str!("receive_page.html"), include_str!("share_page.html")] {
            for call in ["t(\"", "glideSendText('"] {
                for (at, _) in page.match_indices(call) {
                    let rest = &page[at + call.len()..];
                    let key = &rest[..rest.find(['"', '\'']).unwrap_or(0)];
                    if key.starts_with("browser.") {
                        assert!(english.contains_key(key), "{key} is asked for but not in browser_i18n.json");
                    }
                }
            }
        }
    }

    fn test_server(pin: Option<&str>) -> GlideSendServer {
        let (tx, _rx) = mpsc::unbounded_channel();
        GlideSendServer::new(
            ServerConfig {
                bind_addr: "127.0.0.1:0".parse().unwrap(),
                destination_dir: std::env::temp_dir(),
                documents: None,
                self_info: RegisterDto {
                    alias: "srv".into(),
                    version: crate::model::PROTOCOL_VERSION.into(),
                    device_model: None,
                    device_type: None,
                    fingerprint: "srvfp".into(),
                    port: 0,
                    protocol: crate::model::ProtocolType::Http,
                    download: false,
                },
                pin: pin.map(str::to_string),
                auto_accept: false,
                tuning: crate::model::TransferTuningConfig::default(),
                tls_identity: None,
                session_idle_timeout: Duration::from_secs(60),
            },
            tx,
        )
    }

    #[test]
    fn one_byte_range_is_served_and_anything_else_is_the_whole_file() {
        let part = |start, len| AskedRange::Part { start, len };
        for (header, asked) in [
            ("bytes=0-", part(0, 100)),
            ("bytes=10-19", part(10, 10)),
            ("Bytes=99-99999999999999999999999", part(99, 1)),
            ("bytes=-30", part(70, 30)),
            ("bytes=-500", part(0, 100)),
            ("bytes=100-", AskedRange::Outside),
            ("bytes=-0", AskedRange::Outside),
            ("bytes=0-1,5-6", AskedRange::Whole),
            ("bytes=20-10", AskedRange::Whole),
            ("bytes=-", AskedRange::Whole),
            ("bytes=a-b", AskedRange::Whole),
            ("bytes=+1-2", AskedRange::Whole),
            ("items=0-5", AskedRange::Whole),
            ("bytes", AskedRange::Whole),
        ] {
            assert_eq!(asked_range(Some(header), 100), asked, "{header}");
        }
        assert_eq!(asked_range(None, 100), AskedRange::Whole);
        assert_eq!(asked_range(Some("bytes=0-"), 0), AskedRange::Outside);
    }

    fn lan(n: u8) -> IpAddr {
        IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 1, n))
    }

    /// An Arabic keyboard types ١٢٣٤: the same PIN as 1234, whichever side typed it.
    #[test]
    fn a_pin_in_arabic_digits_is_the_same_pin() {
        let server = test_server(None);
        let ip = IpAddr::from([192, 168, 1, 5]);
        for (set, typed, takes) in
            [("1234", "١٢٣٤", true), ("١٢٣٤", "1234", true), ("۱۲۳۴", "١٢٣٤", true), ("1234", "١٢٣٥", false)]
        {
            assert_eq!(check_pin(&server.shared, ip, Some(set), Some(typed)).is_ok(), takes, "{set} {typed}");
        }
    }

    /// Wrong PINs from many addresses together lock every PIN attempt for a while (one machine
    /// can take many addresses on a LAN); each address alone is locked sooner.
    #[test]
    fn wrong_pins_from_many_addresses_lock_all_attempts() {
        let server = test_server(Some("2468"));
        let shared = &server.shared;
        for n in 0..MAX_PIN_FAILURES_ALL as u8 {
            let wrong = check_pin(shared, lan(10 + n / 4), Some("2468"), Some("0000"));
            assert_eq!(wrong, Err(StatusCode::UNAUTHORIZED));
        }
        let right = check_pin(shared, lan(200), Some("2468"), Some("2468"));
        assert_eq!(right, Err(StatusCode::TOO_MANY_REQUESTS));
    }

    /// Quick Save on takes messages without asking, but not a flood from one address.
    #[test]
    fn an_address_sends_a_few_messages_a_minute_without_asking() {
        let server = test_server(None);
        let now = Instant::now();
        for _ in 0..MESSAGES_PER_MINUTE {
            assert!(message_allowed(&server.shared, lan(5), now));
        }
        assert!(!message_allowed(&server.shared, lan(5), now));
        let said = messages_too_fast(&server.shared, lan(5), now + Duration::from_secs(20));
        assert_eq!(said.status(), StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(said.headers()[WAIT_HEADER], "41", "the sender hears when to try again");
        assert!(message_allowed(&server.shared, lan(6), now), "another address is its own");
        assert!(message_allowed(&server.shared, lan(5), now + Duration::from_secs(61)));
    }

    /// A request that goes on with a transfer that broke off is accepted without asking only
    /// when it comes from that transfer's device, within the hour, and with nothing new.
    #[test]
    fn only_the_same_files_of_the_same_device_go_on_without_asking() {
        let now = Instant::now();
        let stopped = vec![StoppedTransfer {
            owner: Some("aa".into()),
            session_id: "s1".into(),
            folder: Folder::on_disk("/x"),
            files: vec![("movie.mp4".into(), 1000), ("notes.pdf".into(), 100)],
            unfinished: vec![("movie.mp4".into(), 1000)],
            stopped_at: now,
        }];
        let request = |files: &[(&str, u64)]| -> HashMap<String, FileDto> {
            files
                .iter()
                .enumerate()
                .map(|(i, (name, size))| {
                    let dto = FileDto {
                        id: i.to_string(),
                        file_name: name.to_string(),
                        size: *size,
                        file_type: "application/octet-stream".into(),
                        sha256: None,
                        preview: None,
                        modified: None,
                        metadata: None,
                    };
                    (dto.id.clone(), dto)
                })
                .collect()
        };
        let rest = request(&[("movie.mp4", 1000)]);
        assert!(accepted_before(&stopped, "aa", "s1", &rest, now));
        assert!(accepted_before(
            &stopped,
            "aa",
            "s1",
            &request(&[("movie.mp4", 1000), ("notes.pdf", 100)]),
            now
        ));
        // A file the transfer did not have, or the same name with another size.
        assert!(!accepted_before(
            &stopped,
            "aa",
            "s1",
            &request(&[("movie.mp4", 1000), ("new.zip", 5)]),
            now
        ));
        assert!(!accepted_before(&stopped, "aa", "s1", &request(&[("movie.mp4", 999)]), now));
        // Only a file that had come: sent anew, not gone on with.
        assert!(!accepted_before(&stopped, "aa", "s1", &request(&[("notes.pdf", 100)]), now));
        // Another device, another transfer, or later than the files are kept.
        assert!(!accepted_before(&stopped, "bb", "s1", &rest, now));
        assert!(!accepted_before(&stopped, "aa", "s2", &rest, now));
        assert!(!accepted_before(&stopped, "aa", "s1", &rest, now + KEEP_UNFINISHED_FOR));
    }

    fn session(id: &str, ip: [u8; 4], last_activity: Instant) -> ActiveUploadSession {
        ActiveUploadSession {
            session_id: id.to_string(),
            folder: Folder::on_disk("/x"),
            peer_ip: IpAddr::from(ip),
            owner: None,
            unasked: false,
            files: HashMap::new(),
            tokens: HashMap::new(),
            in_flight_temp_paths: HashMap::new(),
            parted: HashMap::new(),
            whole: HashMap::new(),
            no_room: HashSet::new(),
            failed: HashSet::new(),
            named: 0,
            flushes: Flushes::new(),
            making: Arc::default(),
            last_activity,
            cancelled: Arc::new(AtomicBool::new(false)),
            cancel_notify: Arc::new(Notify::new()),
        }
    }

    #[test]
    fn a_full_address_closes_its_idle_connection_for_a_new_one() {
        let limiter = Arc::new(ConnLimiter::default());
        let me = IpAddr::from(ME);
        let mut open: Vec<ConnPermit> =
            (0..MAX_CONNECTIONS_PER_IP).map(|_| limiter.try_acquire(me).unwrap()).collect();
        assert!(limiter.try_acquire(me).is_none(), "every connection is at work");
        assert!(limiter.try_acquire(IpAddr::from([10, 0, 0, 2])).is_some(), "another device has its own");

        open[3].connection.set_idle(true);
        std::thread::sleep(Duration::from_millis(5));
        open[7].connection.set_idle(true);
        open.push(limiter.try_acquire(me).unwrap());
        assert!(open[3].connection.close.is_cancelled());
        assert_eq!(limiter.open().0, MAX_CONNECTIONS_PER_IP);

        // The closed one gives back nothing it no longer holds.
        drop(open.remove(3));
        assert_eq!(limiter.open().0, MAX_CONNECTIONS_PER_IP);
        drop(open);
        assert_eq!(limiter.open(), (0, vec![]));
    }

    #[test]
    fn what_arrived_of_a_file_is_not_expected_any_more() {
        let mut s = session("a", ME, Instant::now());
        for (id, size) in [("film", 1000), ("photo", 50)] {
            let dto = FileDto {
                id: id.into(),
                file_name: id.into(),
                size,
                file_type: "application/octet-stream".into(),
                sha256: None,
                preview: None,
                modified: None,
                metadata: None,
            };
            s.files.insert(id.into(), dto);
            s.tokens.insert(id.into(), "t".into());
        }
        assert_eq!(s.outstanding(), 1050);
        let (arrival, _running) = Arrival::new();
        arrival.received.store(900, Ordering::Relaxed);
        s.whole.insert("film".into(), arrival);
        assert_eq!((s.received(), s.outstanding()), (900, 150));
    }

    fn map(sessions: Vec<ActiveUploadSession>) -> HashMap<String, ActiveUploadSession> {
        sessions.into_iter().map(|s| (s.session_id.clone(), s)).collect()
    }

    const ME: [u8; 4] = [10, 0, 0, 1];

    #[test]
    fn one_session_per_device_and_several_devices_at_once() {
        let t0 = Instant::now();
        let fresh = t0;
        let later = t0 + STALE_SESSION_AFTER;
        let me = IpAddr::from(ME);

        assert_eq!(admit_session(&HashMap::new(), me, None, t0), Admission::Open { replace: vec![] });

        // Another device's transfer does not block this one.
        let other = map(vec![session("a", [10, 0, 0, 2], fresh)]);
        assert_eq!(admit_session(&other, me, None, t0), Admission::Open { replace: vec![] });

        // The device's own session that just started does; once quiet, it is replaced.
        let own = map(vec![session("mine", ME, fresh), session("a", [10, 0, 0, 2], fresh)]);
        assert_eq!(admit_session(&own, me, None, t0), Admission::Busy);
        assert_eq!(
            admit_session(&own, me, None, later),
            Admission::Open { replace: vec!["mine".to_string()] }
        );

        // A quiet session with an upload still running is not replaced.
        let mut running = session("mine", ME, fresh);
        running.in_flight_temp_paths.insert("f".into(), PathBuf::from("/x.part"));
        assert_eq!(admit_session(&map(vec![running]), me, None, later), Admission::Busy);

        // At most MAX_INCOMING_SESSIONS devices at once.
        let full = map((0..MAX_INCOMING_SESSIONS as u8)
            .map(|i| session(&format!("s{i}"), [10, 0, 1, i], fresh))
            .collect());
        assert_eq!(admit_session(&full, me, None, later), Admission::Busy);

        // Replacing the device's own quiet session frees its place.
        let mut nearly: Vec<_> = (1..MAX_INCOMING_SESSIONS as u8)
            .map(|i| session(&format!("s{i}"), [10, 0, 1, i], fresh))
            .collect();
        nearly.push(session("mine", ME, fresh));
        assert_eq!(
            admit_session(&map(nearly), me, None, later),
            Admission::Open { replace: vec!["mine".to_string()] }
        );
    }

    #[test]
    fn the_same_device_back_from_another_network_replaces_its_stuck_transfer() {
        let t0 = Instant::now();
        let later = t0 + STALE_SESSION_AFTER;
        let back = IpAddr::from([192, 168, 49, 23]);
        // Its old session from the home network, with an upload hanging on a dead connection.
        let mut stuck = session("old", ME, t0);
        stuck.owner = Some("abc".into());
        stuck.in_flight_temp_paths.insert("f".into(), PathBuf::from("/x.part"));
        let sessions = map(vec![stuck]);

        // Proven to be the same device: replaced once quiet, even with that upload "running".
        assert_eq!(admit_session(&sessions, back, Some("abc"), t0), Admission::Busy);
        assert_eq!(
            admit_session(&sessions, back, Some("abc"), later),
            Admission::Open { replace: vec!["old".to_string()] }
        );
        // Another device, or one that only claims to be it, does not touch it.
        assert_eq!(admit_session(&sessions, back, Some("xyz"), later), Admission::Open { replace: vec![] });
        assert_eq!(admit_session(&sessions, back, None, later), Admission::Open { replace: vec![] });
    }

    /// A drive of `size` bytes that holds only what is in the folder.
    #[derive(Debug)]
    struct SmallDrive {
        dir: PathBuf,
        size: u64,
    }

    impl crate::folder::DocumentFolder for SmallDrive {
        fn create(&self, path: &Path) -> std::io::Result<std::fs::File> {
            Folder::on_disk(&self.dir).create(path)
        }
        fn rename(&self, _from: &Path, to: &Path) -> std::io::Result<PathBuf> {
            Ok(to.to_path_buf())
        }
        fn remove(&self, path: &Path) -> std::io::Result<()> {
            std::fs::remove_file(path)
        }
        fn files(&self) -> std::io::Result<Vec<(PathBuf, std::time::SystemTime)>> {
            Folder::on_disk(&self.dir).files()
        }
        fn free_space(&self) -> Option<u64> {
            let used: u64 = self.files().ok()?.iter().map(|(p, _)| p.metadata().unwrap().len()).sum();
            Some(self.size - used)
        }
    }

    /// What broken transfers left gives way to a request that would not fit otherwise: the
    /// oldest first, only as much as needed, never what the request goes on with, and nothing
    /// when it would not fit even so.
    #[tokio::test]
    async fn kept_files_give_way_to_a_request_that_does_not_fit() {
        const KB: u64 = 1024;
        let dir = std::env::temp_dir().join(format!("ss_room_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        // Three files of 100 KB kept, 100 KB free beside the margin.
        let drive = SmallDrive { dir: dir.clone(), size: FREE_SPACE_MARGIN + 400 * KB };
        let folder = Folder { dir: dir.clone(), documents: Some(Arc::new(drive)) };
        let server = test_server(None);
        let shared = &server.shared;
        let dto = |name: &str, size: u64| FileDto {
            id: name.into(),
            file_name: name.into(),
            size,
            file_type: "video/mp4".into(),
            sha256: None,
            preview: None,
            modified: None,
            metadata: None,
        };
        let now = Instant::now();
        for (age, name) in [(3, "oldest"), (2, "own"), (1, "newest")] {
            let temp_path = dir.join(temp_part_name(name));
            let file = folder.create(&temp_path).unwrap();
            std::io::Write::write_all(&mut &file, &vec![7; 100 * KB as usize]).unwrap();
            shared.unfinished.lock().unwrap().push(UnfinishedFile {
                owner: "a".into(),
                session_id: name.into(),
                file_name: name.into(),
                size: 200 * KB,
                modified: None,
                folder: folder.clone(),
                temp_path,
                file: Arc::new(file),
                done: vec![(0, 100 * KB)],
                cut: Vec::new(),
                kept_at: now - Duration::from_secs(age),
            });
        }
        let kept = || -> Vec<String> {
            shared.unfinished.lock().unwrap().iter().map(|k| k.file_name.clone()).collect()
        };
        let files = HashMap::from([("own".to_string(), dto("own", 200 * KB))]);

        let room = make_room(shared, Some("a"), &files, &folder, 500 * KB).await;
        assert_eq!((room, kept().len()), (Some(100 * KB), 3), "deleted for nothing");
        let room = make_room(shared, Some("a"), &files, &folder, 90 * KB).await;
        assert_eq!((room, kept().len()), (Some(100 * KB), 3), "it fits already");
        let room = make_room(shared, Some("a"), &files, &folder, 150 * KB).await;
        assert_eq!((room, kept()), (Some(200 * KB), vec!["own".to_string(), "newest".to_string()]));
        let room = make_room(shared, Some("a"), &files, &folder, 250 * KB).await;
        assert_eq!((room, kept()), (Some(300 * KB), vec!["own".to_string()]));
        // Another device's file of the same name goes on with nothing.
        let room = make_room(shared, Some("b"), &files, &folder, 350 * KB).await;
        assert_eq!((room, kept().len()), (Some(400 * KB), 0));
        assert_eq!(folder.files().unwrap(), []);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_errors_say_why_a_file_was_not_saved() {
        use std::io::ErrorKind as Kind;
        for (kind, reason) in [
            (Kind::ReadOnlyFilesystem, Some(NotSavedReason::NotAllowed)),
            (Kind::PermissionDenied, Some(NotSavedReason::NotAllowed)),
            (Kind::NotFound, Some(NotSavedReason::DriveGone)),
            (Kind::FileTooLarge, Some(NotSavedReason::TooBig)),
            (Kind::Other, Some(NotSavedReason::Other)),
            (Kind::OutOfMemory, None),
        ] {
            assert_eq!(NotSavedReason::of(&kind.into()), reason, "{kind:?}");
        }
        #[cfg(unix)]
        for (code, reason) in [
            (libc::EROFS, Some(NotSavedReason::NotAllowed)),
            (libc::EIO, Some(NotSavedReason::DriveGone)),
            (libc::EFBIG, Some(NotSavedReason::TooBig)),
            (libc::EMFILE, None),
        ] {
            assert_eq!(NotSavedReason::of(&std::io::Error::from_raw_os_error(code)), reason, "{code}");
        }
    }

    /// Small files are flushed beside the uploads: one that fails ends the transfer at its next
    /// file, and its last file is not reported saved.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_failed_flush_is_not_forgotten() {
        let path = std::env::temp_dir().join(format!("ss_flush_{}", uuid::Uuid::new_v4()));
        let file = Arc::new(std::fs::File::create(&path).unwrap());
        let flushes = Flushes::new();
        for _ in 0..FLUSH_TOGETHER * 3 + 1 {
            flushes.add(file.clone()).await.unwrap();
        }
        flushes.finish(path.parent().map(Path::to_path_buf)).await.unwrap();
        assert_eq!(Arc::strong_count(&file), 1, "every flush is over");

        *flushes.failed.lock().unwrap() = Some(std::io::Error::from_raw_os_error(libc::EIO));
        for failed in [flushes.add(file).await, flushes.finish(None).await] {
            assert_eq!(failed.unwrap_err().raw_os_error(), Some(libc::EIO));
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn temp_names_stay_short_and_are_recognised() {
        let long = format!("{}.mkv", "ف".repeat(200));
        for name in ["movie.mp4", long.as_str(), "a?b:c.txt", "../../etc/passwd", ""] {
            let temp = temp_part_name(name);
            assert!(temp.len() <= 255, "{} bytes: {temp}", temp.len());
            assert!(is_temp_name(&temp), "{temp}");
            assert!(!temp.contains(['/', '\\', '?', ':']), "{temp}");
        }
    }

    #[test]
    fn only_stale_temp_files_nothing_uses_are_swept() {
        let dir = std::env::temp_dir().join(format!("ss_sweep_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let now = std::time::SystemTime::now();
        let two_hours_ago = now - Duration::from_secs(2 * 60 * 60);
        let make = |name: &str, changed: std::time::SystemTime| {
            let path = dir.join(name);
            let file = std::fs::File::create(&path).unwrap();
            file.set_modified(changed).unwrap();
            path
        };
        let orphan = make(".movie.mp4.1b4e28ba-2fa1-11d2-883f-0016d3cca427.glidesend.part", two_hours_ago);
        let running = make(".song.mp3.6fa459ea-ee8a-3ca4-894e-db77e160355e.glidesend.part", now);
        let kept = make(".doc.pdf.886313e1-3b8a-5372-9b90-0c9aee199e5d.glidesend.part", two_hours_ago);
        let photo = make("photo.jpg", two_hours_ago);
        let hidden = make(".nomedia", two_hours_ago);

        let in_use: HashSet<PathBuf> = [kept.clone()].into_iter().collect();
        assert_eq!(delete_stale_parts(&Folder::on_disk(&dir), &in_use, now, KEEP_UNFINISHED_FOR), 1);
        assert!(!orphan.exists(), "the old orphan stayed");
        for path in [&running, &kept, &photo, &hidden] {
            assert!(path.exists(), "{} was deleted", path.display());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn kept_ranges_merge_with_what_cut_parts_wrote() {
        assert_eq!(merge_ranges(vec![(10, 20), (0, 5), (5, 8), (19, 30), (40, 40)]), vec![(0, 8), (10, 30)]);
    }
}
