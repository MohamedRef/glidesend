use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::IpAddr;
#[cfg(unix)]
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::pin::Pin;
#[cfg(unix)]
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncRead;

use crate::error::GlideSendError;
use crate::io::{read_ahead_stream, FileState, ReadSource};

pub const PROTOCOL_VERSION: &str = "2.1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProtocolType {
    Http,
    Https,
}

impl ProtocolType {
    pub fn as_scheme(self) -> &'static str {
        match self {
            Self::Http => "http",
            Self::Https => "https",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceType {
    Mobile,
    Desktop,
    Web,
    Headless,
    Server,
}

/// Read without regard to case, and a type this version does not know counts as `desktop`, as
/// LocalSend does (protocol section 7.1): a device of a newer kind is still listed and reached.
impl<'de> Deserialize<'de> for DeviceType {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Ok(match name.to_ascii_lowercase().as_str() {
            "mobile" => Self::Mobile,
            "web" => Self::Web,
            "headless" => Self::Headless,
            "server" => Self::Server,
            _ => Self::Desktop,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterDto {
    pub alias: String,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_type: Option<DeviceType>,
    pub fingerprint: String,
    pub port: u16,
    pub protocol: ProtocolType,
    #[serde(default)]
    pub download: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MulticastAnnouncementDto {
    pub alias: String,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_type: Option<DeviceType>,
    pub fingerprint: String,
    pub port: u16,
    pub protocol: ProtocolType,
    #[serde(default)]
    pub download: bool,
    #[serde(default)]
    pub announce: bool,
    /// The older name of `announce`. LocalSend up to 1.17 sends both, so both are read: one
    /// field with the other as an alias would refuse such a packet as a duplicate.
    #[serde(default, skip_serializing)]
    pub announcement: bool,
}

impl MulticastAnnouncementDto {
    pub fn from_register(reg: &RegisterDto, announce: bool) -> Self {
        Self {
            alias: reg.alias.clone(),
            version: reg.version.clone(),
            device_model: reg.device_model.clone(),
            device_type: reg.device_type,
            fingerprint: reg.fingerprint.clone(),
            port: reg.port,
            protocol: reg.protocol,
            download: reg.download,
            announce,
            announcement: false,
        }
    }

    /// Whether the sender asks to be answered with `/register`.
    pub fn wants_answer(&self) -> bool {
        self.announce || self.announcement
    }

    pub fn into_peer(self, ip: IpAddr) -> PeerDevice {
        PeerDevice {
            alias: shown_alias(&self.alias),
            version: self.version,
            device_model: self.device_model.as_deref().map(shown_alias),
            device_type: self.device_type,
            fingerprint: self.fingerprint,
            ip,
            port: self.port,
            protocol: self.protocol,
            download: self.download,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InfoResponseDto {
    pub alias: String,
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_type: Option<DeviceType>,
    pub fingerprint: String,
    #[serde(default)]
    pub download: bool,
}

impl From<&RegisterDto> for InfoResponseDto {
    fn from(reg: &RegisterDto) -> Self {
        Self {
            alias: reg.alias.clone(),
            version: reg.version.clone(),
            device_model: reg.device_model.clone(),
            device_type: reg.device_type,
            fingerprint: reg.fingerprint.clone(),
            download: reg.download,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PeerDevice {
    pub alias: String,
    pub version: String,
    pub device_model: Option<String>,
    pub device_type: Option<DeviceType>,
    pub fingerprint: String,
    pub ip: IpAddr,
    pub port: u16,
    pub protocol: ProtocolType,
    pub download: bool,
}

impl PeerDevice {
    pub fn from_register(reg: RegisterDto, ip: IpAddr) -> Self {
        Self {
            alias: shown_alias(&reg.alias),
            version: reg.version,
            device_model: reg.device_model.as_deref().map(shown_alias),
            device_type: reg.device_type,
            fingerprint: reg.fingerprint,
            ip,
            port: reg.port,
            protocol: reg.protocol,
            download: reg.download,
        }
    }

    pub fn base_url(&self) -> String {
        match self.ip {
            IpAddr::V4(v4) => format!("{}://{}:{}", self.protocol.as_scheme(), v4, self.port),
            IpAddr::V6(v6) => format!("{}://[{}]:{}", self.protocol.as_scheme(), v6, self.port),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDto {
    pub id: String,
    pub file_name: String,
    pub size: u64,
    pub file_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<String>,
    /// When the file last changed (ms since 1970), sent by GlideSend senders. A receiver goes
    /// on with a broken transfer of a file only when this matches too, so a different file
    /// with the same name and size starts over instead of taking the old one's bytes.
    /// LocalSend ignores it.
    #[serde(rename = "glidesendModified", default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<u64>,
    /// The same date as LocalSend writes and reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<FileMetadata>,
}

impl FileDto {
    /// When the sender's file last changed, for the received one; `None` when it did not say or
    /// said something that cannot be true.
    pub fn last_changed(&self) -> Option<std::time::SystemTime> {
        let said = self.modified.or_else(|| {
            self.metadata.as_ref().and_then(|m| m.modified.as_deref()).and_then(crate::dates::from_iso)
        })?;
        crate::dates::plausible(said, std::time::SystemTime::now())
    }
}

/// LocalSend's extra facts about a file. Only the date is used.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileMetadata {
    /// ISO 8601, in UTC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrepareUploadRequestDto {
    pub info: RegisterDto,
    pub files: HashMap<String, FileDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrepareUploadResponseDto {
    pub session_id: String,
    pub files: HashMap<String, String>,
    /// GlideSend extension: the receiver accepts one file uploaded as several byte ranges over
    /// parallel connections (`offset` and `length` on `/upload`). Official LocalSend neither
    /// sends nor reads it, so with LocalSend every file goes as one request, as before.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub glidesend_ranges: bool,
    /// GlideSend extension, only for a sender that asked to continue (`glidesendResume=true`
    /// on prepare-upload): per file id, the byte ranges `[start, end)` this receiver already
    /// has from a transfer of the same file that broke. The sender sends only the rest.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub glidesend_resume: HashMap<String, Vec<(u64, u64)>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrepareDownloadResponseDto {
    pub info: InfoResponseDto,
    pub session_id: String,
    /// An object by file id, as LocalSend has it, written in this order: browsers keep it.
    #[serde(serialize_with = "by_id_in_order")]
    pub files: Vec<FileDto>,
}

fn by_id_in_order<S: serde::Serializer>(files: &[FileDto], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_map(files.iter().map(|f| (&f.id, f)))
}

/// Controls whether sender-side SHA-256 pre-hashing runs before `/prepare-upload`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChecksumMode {
    /// Opt-in disabled by default (matches upstream LocalSend v1.19.0).
    Disabled,
    /// Computes SHA-256 before `/prepare-upload` for end-to-end integrity verification.
    VerifyIntegrity,
}

/// Transport & I/O configuration (HTTP/1.1 + TCP_NODELAY).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferTuningConfig {
    pub io_chunk_bytes: usize,
    pub tcp_nodelay: bool,
    pub parallel_files: usize,
    pub checksum_mode: ChecksumMode,
    /// How long a send waits for the receiver to accept before it gives up. A GlideSend
    /// receiver gives up first ([`crate::server::ANSWER_WAIT`]) and says so; this also ends
    /// a wait whose answer can never come (the receiver vanished from the network).
    #[serde(skip, default = "default_answer_wait")]
    pub answer_wait: Duration,
    /// How long a running send may go without a single byte leaving before it stops as
    /// "connection lost". Without it, a receiver that vanished mid-transfer kept the send,
    /// and with it Android's transfer service, running until TCP gave up (~15 min).
    #[serde(skip, default = "default_stall_limit")]
    pub stall_limit: Duration,
}

fn default_answer_wait() -> Duration {
    crate::server::ANSWER_WAIT + Duration::from_secs(10)
}

fn default_stall_limit() -> Duration {
    Duration::from_secs(120)
}

impl Default for TransferTuningConfig {
    fn default() -> Self {
        Self {
            io_chunk_bytes: 1024 * 1024,
            tcp_nodelay: true,
            parallel_files: crate::client::MAX_PARALLEL_UPLOADS,
            checksum_mode: ChecksumMode::Disabled,
            answer_wait: default_answer_wait(),
            stall_limit: default_stall_limit(),
        }
    }
}

/// Zero-copy file handle unifying desktop paths, Android detached `OwnedFd`s, and text payloads.
#[derive(Debug, Clone)]
pub enum FileSource {
    Path {
        path: PathBuf,
        display_name: String,
        size: u64,
        mime_type: String,
    },
    #[cfg(unix)]
    AndroidFd {
        fd: Arc<OwnedFd>,
        display_name: String,
        size: u64,
        mime_type: String,
    },
    Bytes {
        data: Bytes,
        display_name: String,
        mime_type: String,
    },
}

impl PartialEq for FileSource {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                Self::Path { path: p1, display_name: n1, size: s1, mime_type: m1 },
                Self::Path { path: p2, display_name: n2, size: s2, mime_type: m2 },
            ) => p1 == p2 && n1 == n2 && s1 == s2 && m1 == m2,
            #[cfg(unix)]
            (
                Self::AndroidFd { fd: f1, display_name: n1, size: s1, mime_type: m1 },
                Self::AndroidFd { fd: f2, display_name: n2, size: s2, mime_type: m2 },
            ) => Arc::ptr_eq(f1, f2) && n1 == n2 && s1 == s2 && m1 == m2,
            (
                Self::Bytes { data: d1, display_name: n1, mime_type: m1 },
                Self::Bytes { data: d2, display_name: n2, mime_type: m2 },
            ) => d1 == d2 && n1 == n2 && m1 == m2,
            _ => false,
        }
    }
}

impl Eq for FileSource {}

pub type BoxedAsyncRead = Pin<Box<dyn AsyncRead + Send + 'static>>;
pub type BoxedByteStream = Pin<Box<dyn futures_util::Stream<Item = std::io::Result<Bytes>> + Send + 'static>>;

impl FileSource {
    pub async fn from_path(path: PathBuf) -> Result<Self, GlideSendError> {
        let display_name =
            path.file_name().map_or_else(|| "unnamed.bin".to_string(), |n| n.to_string_lossy().into_owned());
        Self::from_path_with_name(path, display_name).await
    }

    pub async fn from_path_with_name(path: PathBuf, display_name: String) -> Result<Self, GlideSendError> {
        let meta = tokio::fs::metadata(&path).await?;
        let mime_type = mime_guess::from_path(&path).first_or_octet_stream().to_string();
        Ok(Self::Path { path, display_name, size: meta.len(), mime_type })
    }

    pub fn from_text_message(text: impl Into<String>) -> Self {
        let s = text.into();
        let bytes = Bytes::from(s.into_bytes());
        Self::Bytes {
            data: bytes,
            display_name: "message.txt".to_string(),
            mime_type: "text/plain".to_string(),
        }
    }

    pub fn display_name(&self) -> &str {
        match self {
            Self::Path { display_name, .. } => display_name,
            #[cfg(unix)]
            Self::AndroidFd { display_name, .. } => display_name,
            Self::Bytes { display_name, .. } => display_name,
        }
    }

    /// When the file last changed, in ms since 1970; `None` for bytes in memory or when the
    /// system cannot tell.
    pub fn modified(&self) -> Option<u64> {
        let meta = match self {
            Self::Path { path, .. } => std::fs::metadata(path).ok()?,
            #[cfg(unix)]
            Self::AndroidFd { fd, .. } => std::fs::File::from(fd.try_clone().ok()?).metadata().ok()?,
            Self::Bytes { .. } => return None,
        };
        let since = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
        u64::try_from(since.as_millis()).ok()
    }

    pub fn size(&self) -> u64 {
        match self {
            Self::Path { size, .. } => *size,
            #[cfg(unix)]
            Self::AndroidFd { size, .. } => *size,
            Self::Bytes { data, .. } => data.len() as u64,
        }
    }

    /// Looks at the file again just before it goes: an app may have saved it since it was
    /// picked. Takes its size of now, and gives how it looks, to notice a change on the way
    /// (`None` where that cannot be told: bytes in memory, pipes). Fails when it is gone or
    /// cannot be read. Blocks.
    pub(crate) fn refresh(&mut self) -> std::io::Result<Option<FileState>> {
        match self {
            Self::Path { path, size, .. } => {
                let meta = std::fs::metadata(&*path)?;
                if meta.is_dir() {
                    return Err(std::io::Error::other("it is a folder"));
                }
                // Opening a pipe would wait for its writer.
                if !meta.is_file() {
                    return Ok(None);
                }
                let meta = std::fs::File::open(&*path)?.metadata()?;
                *size = meta.len();
                Ok(FileState::of(&meta))
            }
            #[cfg(unix)]
            Self::AndroidFd { fd, size, .. } => {
                let meta = std::fs::File::from(fd.try_clone()?).metadata()?;
                let state = FileState::of(&meta);
                // Some providers say the size only when asked for it, not on the descriptor.
                if state.is_some() && meta.len() > 0 {
                    *size = meta.len();
                }
                Ok(state)
            }
            Self::Bytes { .. } => Ok(None),
        }
    }

    pub fn mime_type(&self) -> &str {
        match self {
            Self::Path { mime_type, .. } => mime_type,
            #[cfg(unix)]
            Self::AndroidFd { mime_type, .. } => mime_type,
            Self::Bytes { mime_type, .. } => mime_type,
        }
    }

    /// Streams the whole source as `Bytes` chunks of up to `chunk` bytes, reading up to `depth`
    /// chunks ahead on a blocking thread. Every call is independent: `AndroidFd` sources use
    /// positional reads (`pread`), so concurrent streams never share a file offset.
    pub async fn open_stream(&self, chunk: usize, depth: usize) -> Result<BoxedByteStream, GlideSendError> {
        self.open_stream_range(0, self.size(), chunk, depth).await
    }

    /// Streams `len` bytes starting at byte `start` (see [`FileSource::open_stream`]). Used to
    /// upload one large file as several parts over parallel connections.
    pub async fn open_stream_range(
        &self,
        start: u64,
        len: u64,
        chunk: usize,
        depth: usize,
    ) -> Result<BoxedByteStream, GlideSendError> {
        self.open_unchanged(start, len, chunk, depth, None).await
    }

    /// The same for a source that must still look as `expected` (see [`read_ahead_stream`]).
    pub(crate) async fn open_unchanged(
        &self,
        start: u64,
        len: u64,
        chunk: usize,
        depth: usize,
        expected: Option<FileState>,
    ) -> Result<BoxedByteStream, GlideSendError> {
        let in_bounds = start.checked_add(len).is_some_and(|end| end <= self.size());
        if !in_bounds {
            return Err(GlideSendError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "requested range is outside the file",
            )));
        }
        match self {
            Self::Path { path, .. } => {
                let p = path.clone();
                let file = tokio::task::spawn_blocking(move || std::fs::File::open(p))
                    .await
                    .map_err(|e| GlideSendError::Io(std::io::Error::other(e.to_string())))??;
                Ok(Box::pin(read_ahead_stream(ReadSource::File(file), start, len, chunk, depth, expected)))
            }
            #[cfg(unix)]
            Self::AndroidFd { fd, .. } => {
                use std::os::unix::fs::FileExt;
                let file = Arc::new(std::fs::File::from(fd.try_clone()?));
                // Reject non-seekable pipes up front (`ESPIPE`) instead of failing mid-transfer.
                if let Err(err) = file.read_at(&mut [], 0) {
                    if err.raw_os_error() == Some(29) {
                        return Err(GlideSendError::Io(std::io::Error::new(
                            std::io::ErrorKind::InvalidInput,
                            "source is not seekable (ESPIPE)",
                        )));
                    }
                    return Err(GlideSendError::Io(err));
                }
                Ok(Box::pin(read_ahead_stream(
                    ReadSource::Positional(file),
                    start,
                    len,
                    chunk,
                    depth,
                    expected,
                )))
            }
            Self::Bytes { data, .. } => {
                // In bounds (checked above), so the casts cannot truncate.
                let part = data.slice(start as usize..(start + len) as usize);
                Ok(Box::pin(futures_util::stream::iter((!part.is_empty()).then_some(Ok(part)))))
            }
        }
    }

    /// Opens an independent `AsyncRead` starting at byte 0 (see [`FileSource::open_stream`]).
    pub async fn open_reader(&self) -> Result<BoxedAsyncRead, GlideSendError> {
        let stream = self.open_stream(256 * 1024, 2).await?;
        Ok(Box::pin(tokio_util::io::StreamReader::new(stream)))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedFile {
    pub id: String,
    pub source: FileSource,
    pub sha256: Option<String>,
    /// Where it can be opened again to send it once more, after the source above is gone (an
    /// app that started again): a file's path, or on Android a `content://` item kept open to
    /// the app. `None` where it cannot.
    pub origin: Option<String>,
}

impl QueuedFile {
    /// A file to send from `source`; one on a path can be opened there again.
    pub fn new(source: FileSource) -> Self {
        let origin = match &source {
            FileSource::Path { path, .. } => Some(path.to_string_lossy().into_owned()),
            _ => None,
        };
        Self { id: uuid::Uuid::new_v4().to_string(), source, sha256: None, origin }
    }

    /// The same, opened again from `origin` (an Android item kept open to the app).
    pub fn with_origin(mut self, origin: String) -> Self {
        self.origin = Some(origin);
        self
    }

    /// The same file to send once more: a new id, the same source and origin.
    pub fn again(&self) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            source: self.source.clone(),
            sha256: None,
            origin: self.origin.clone(),
        }
    }

    pub fn to_dto(&self) -> FileDto {
        let preview = match &self.source {
            FileSource::Bytes { data, mime_type, .. } if mime_type == "text/plain" && data.len() <= 4096 => {
                std::str::from_utf8(data).ok().map(str::to_string)
            }
            _ => None,
        };
        let modified = self.source.modified();
        FileDto {
            id: self.id.clone(),
            file_name: self.source.display_name().to_string(),
            size: self.source.size(),
            file_type: self.source.mime_type().to_string(),
            sha256: self.sha256.clone(),
            preview,
            modified,
            metadata: modified.map(|ms| FileMetadata { modified: Some(crate::dates::to_iso(ms)) }),
        }
    }
}

/// A device's alias or model as another device sent it, cleaned for showing (see
/// [`crate::sanitize::shown_name`]).
pub fn shown_alias(alias: &str) -> String {
    crate::sanitize::shown_name(alias, crate::sanitize::ALIAS_CHARS)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file on a path can be opened there again to send it once more; a picked Android item
    /// only where the app kept it open. A file sent again keeps where it came from.
    #[test]
    fn a_queued_file_knows_where_to_open_it_again() {
        let path = QueuedFile::new(FileSource::Path {
            path: "/Users/me/Movies/a.mp4".into(),
            display_name: "a.mp4".into(),
            size: 3,
            mime_type: "video/mp4".into(),
        });
        assert_eq!(path.origin.as_deref(), Some("/Users/me/Movies/a.mp4"));
        let text = QueuedFile::new(FileSource::from_text_message("hi"));
        assert_eq!(text.origin, None);
        let kept = text.with_origin("content://media/1".into());
        let again = kept.again();
        assert_eq!(again.origin.as_deref(), Some("content://media/1"));
        assert_ne!(again.id, kept.id);
    }

    #[test]
    fn an_announcement_with_both_names_is_read() {
        // LocalSend 1.17 and older send both keys.
        let both = r#"{"alias":"a","version":"2.1","fingerprint":"f","port":53317,"protocol":"https","announcement":true,"announce":true}"#;
        let pkt: MulticastAnnouncementDto = serde_json::from_str(both).unwrap();
        assert!(pkt.wants_answer());
        let old = r#"{"alias":"a","version":"2.0","fingerprint":"f","port":53317,"protocol":"https","announcement":true}"#;
        assert!(serde_json::from_str::<MulticastAnnouncementDto>(old).unwrap().wants_answer());
        let quiet = r#"{"alias":"a","version":"2.1","fingerprint":"f","port":53317,"protocol":"https","announce":false}"#;
        assert!(!serde_json::from_str::<MulticastAnnouncementDto>(quiet).unwrap().wants_answer());
        // Only the current name is sent.
        let sent =
            serde_json::to_string(&serde_json::from_str::<MulticastAnnouncementDto>(both).unwrap()).unwrap();
        assert!(sent.contains("\"announce\":true") && !sent.contains("announcement"));
    }

    #[test]
    fn an_unknown_device_type_counts_as_a_desktop() {
        let read = |t: &str| serde_json::from_str::<DeviceType>(&format!("\"{t}\"")).unwrap();
        assert_eq!(read("mobile"), DeviceType::Mobile);
        assert_eq!(read("MOBILE"), DeviceType::Mobile);
        assert_eq!(read("Server"), DeviceType::Server);
        assert_eq!(read("watch"), DeviceType::Desktop);
        assert_eq!(serde_json::to_string(&DeviceType::Headless).unwrap(), "\"headless\"");
        let reg =
            r#"{"alias":"a","version":"2.1","deviceType":"tv","fingerprint":"f","port":1,"protocol":"http"}"#;
        assert_eq!(serde_json::from_str::<RegisterDto>(reg).unwrap().device_type, Some(DeviceType::Desktop));
    }
}
