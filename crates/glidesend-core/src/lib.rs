//! `glidesend-core`: Pure Rust, zero-copy LocalSend Protocol v2.1 engine.
//!
//! Aligned with upstream LocalSend v1.19.0:
//! - **HTTP/1.1 Transport + `TCP_NODELAY`**: Matches upstream ALPN `http/1.1` without HTTP/2
//!   flow-control stalls.
//! - **Mutual TLS (mTLS) Client Identity & Server Fingerprint Pinning**: Presents our persistent
//!   client certificate to upstream HTTPS peers and verifies server certificates against
//!   expected uppercase SHA-256 DER fingerprints via `PinnedServerCertVerifier`.
//! - **Positional Zero-Copy `AndroidFd` (`pread`)**: Concurrent readers maintain independent
//!   byte offsets via `FileExt::read_at` without corrupting shared kernel file descriptors.
//! - **Strict Size, PIN, Path & Session Lifecycle Enforcement**: Enforces declared byte lengths,
//!   reaps idle/aborted upload sessions, protects Web Share behind constant-time PINs, and
//!   preserves nested relative folder structures safely inside the destination directory.

pub mod client;
pub mod crypto;
mod dates;
pub mod discovery;
pub mod error;
pub mod folder;
pub mod io;
pub mod leftovers;
pub mod model;
pub mod sanitize;
pub mod server;

pub use client::{
    missing_ranges, split_into_parts, GlideSendClient, UploadProgressEvent, MAX_GLIDESEND_CONNECTIONS,
    MAX_PARALLEL_UPLOADS,
};
pub use crypto::{generate_tls_identity, load_or_create_tls_identity, TlsIdentity};
pub use discovery::{
    scan_local_subnets, DiscoveryEvent, DiscoveryService, NetworkChange, NetworkWatch,
    DEFAULT_MULTICAST_ADDR, DEFAULT_PORT, WAKE_SETTLE,
};
pub use error::GlideSendError;
pub use folder::{DocumentFolder, Folder};
pub use model::{
    ChecksumMode, DeviceType, FileDto, FileMetadata, FileSource, InfoResponseDto, PeerDevice,
    PrepareUploadRequestDto, PrepareUploadResponseDto, ProtocolType, QueuedFile, RegisterDto,
    TransferTuningConfig,
};
pub use sanitize::latin_digits;
pub use server::{
    GlideSendServer, IncomingSessionDecision, KnownCopy, NotSavedReason, ServerConfig, ServerEvent,
};
