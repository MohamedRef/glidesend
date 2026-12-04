use bytes::Bytes;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::net::IpAddr;
#[cfg(unix)]
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use tokio::io::AsyncRead;

use crate::error::GlideSendError;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceType {
    Mobile,
    Desktop,
    Web,
    Headless,
    Server,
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
    #[serde(default, alias = "announcement")]
    pub announce: bool,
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
        }
    }

    pub fn into_peer(self, ip: IpAddr) -> PeerDevice {
        PeerDevice {
            alias: self.alias,
            version: self.version,
            device_model: self.device_model,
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
            alias: reg.alias,
            version: reg.version,
            device_model: reg.device_model,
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
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrepareDownloadResponseDto {
    pub info: InfoResponseDto,
    pub session_id: String,
    pub files: HashMap<String, FileDto>,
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
}

impl Default for TransferTuningConfig {
    fn default() -> Self {
        Self {
            io_chunk_bytes: 256 * 1024,
            tcp_nodelay: true,
            parallel_files: 2,
            checksum_mode: ChecksumMode::Disabled,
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

impl FileSource {
    pub async fn from_path(path: PathBuf) -> Result<Self, GlideSendError> {
        let display_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unnamed.bin")
            .to_string();
        Self::from_path_with_name(path, display_name).await
    }

    pub async fn from_path_with_name(
        path: PathBuf,
        display_name: String,
    ) -> Result<Self, GlideSendError> {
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

    pub fn size(&self) -> u64 {
        match self {
            Self::Path { size, .. } => *size,
            #[cfg(unix)]
            Self::AndroidFd { size, .. } => *size,
            Self::Bytes { data, .. } => data.len() as u64,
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

    /// Opens an independent `AsyncRead` starting at byte 0.
    /// For `AndroidFd`, uses positional `FileExt::read_at` (`pread`) so concurrent readers
    /// never corrupt a shared kernel file offset.
    pub async fn open_reader(&self) -> Result<BoxedAsyncRead, GlideSendError> {
        match self {
            Self::Path { path, .. } => {
                let file = tokio::fs::File::open(path).await?;
                Ok(Box::pin(file))
            }
            #[cfg(unix)]
            Self::AndroidFd { fd, size, .. } => open_positional_fd_reader(fd, *size),
            Self::Bytes { data, .. } => Ok(Box::pin(std::io::Cursor::new(data.clone()))),
        }
    }
}

#[cfg(unix)]
fn open_positional_fd_reader(
    fd: &Arc<OwnedFd>,
    declared_size: u64,
) -> Result<BoxedAsyncRead, GlideSendError> {
    use std::os::unix::fs::FileExt;

    let dup_fd = fd.try_clone()?;
    let std_file = Arc::new(std::fs::File::from(dup_fd));

    // Probe a 0-byte positional read upfront to reject non-seekable pipes (`ESPIPE == 29`).
    if let Err(err) = std_file.read_at(&mut [], 0) {
        if err.raw_os_error() == Some(29) {
            return Err(GlideSendError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "source is not seekable (ESPIPE)",
            )));
        }
        return Err(GlideSendError::Io(err));
    }

    let stream = futures_util::stream::unfold(
        (std_file, 0u64, false),
        move |(file, pos, terminated)| async move {
            if terminated || (declared_size > 0 && pos >= declared_size) {
                return None;
            }
            let chunk_cap = if declared_size > 0 {
                (declared_size - pos).min(64 * 1024) as usize
            } else {
                64 * 1024
            };
            let file_ref = file.clone();
            let read_res = tokio::task::spawn_blocking(move || {
                let mut buf = vec![0u8; chunk_cap];
                match file_ref.read_at(&mut buf, pos) {
                    Ok(n) => {
                        buf.truncate(n);
                        Ok(Bytes::from(buf))
                    }
                    Err(e) if e.raw_os_error() == Some(29) => Err(std::io::Error::new(
                        std::io::ErrorKind::InvalidInput,
                        "source is not seekable (ESPIPE)",
                    )),
                    Err(e) => Err(e),
                }
            })
            .await;

            match read_res {
                Ok(Ok(bytes)) if bytes.is_empty() => None,
                Ok(Ok(bytes)) => {
                    let next_pos = pos + bytes.len() as u64;
                    Some((Ok::<Bytes, std::io::Error>(bytes), (file, next_pos, false)))
                }
                Ok(Err(io_err)) => Some((Err(io_err), (file, pos, true))),
                Err(join_err) => {
                    Some((Err(std::io::Error::other(join_err.to_string())), (file, pos, true)))
                }
            }
        },
    );

    Ok(Box::pin(tokio_util::io::StreamReader::new(Box::pin(stream))))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedFile {
    pub id: String,
    pub source: FileSource,
    pub sha256: Option<String>,
}

impl QueuedFile {
    pub fn new(source: FileSource) -> Self {
        Self { id: uuid::Uuid::new_v4().to_string(), source, sha256: None }
    }

    pub fn to_dto(&self) -> FileDto {
        let preview = match &self.source {
            FileSource::Bytes { data, mime_type, .. }
                if mime_type == "text/plain" && data.len() <= 4096 =>
            {
                std::str::from_utf8(data).ok().map(str::to_string)
            }
            _ => None,
        };
        FileDto {
            id: self.id.clone(),
            file_name: self.source.display_name().to_string(),
            size: self.source.size(),
            file_type: self.source.mime_type().to_string(),
            sha256: self.sha256.clone(),
            preview,
        }
    }
}
