use thiserror::Error;

#[derive(Debug, Error)]
pub enum GlideSendError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("HTTP transport error: {0}")]
    Http(#[from] reqwest::Error),

    #[error("JSON serialization error: {0}")]
    Json(#[from] serde_json::Error),

    #[error("TLS configuration error: {0}")]
    Tls(#[from] rustls::Error),

    #[error("Certificate generation error: {0}")]
    Cert(#[from] rcgen::Error),

    #[error("Receiver requires a valid PIN (HTTP 401)")]
    PinRequired,

    #[error("Transfer rejected by receiver (HTTP 403)")]
    Rejected,

    #[error("The receiver did not answer in time")]
    NoAnswer,

    #[error("No data could be sent for {0:?}; the connection was lost")]
    Stalled(std::time::Duration),

    /// The receiver ended the transfer because nothing came for too long, or this device is
    /// back at another address. Nobody there cancelled, so the send may go on.
    #[error("The transfer broke off")]
    BrokeOff,

    #[error("Receiver is busy with another transfer session (HTTP 409)")]
    SessionBusy,

    #[error("Too many wrong PINs; the receiver is blocking this device for a while (HTTP 429)")]
    TooManyPinAttempts,

    /// With the bytes the receiver can take, when it says (GlideSend does).
    #[error("Receiver does not have enough free storage for these files (HTTP 507)")]
    InsufficientStorage(Option<u64>),

    #[error("The list of files is longer than the receiver takes (HTTP 413)")]
    TooManyFiles,

    #[error("SHA-256 checksum mismatch reported by receiver (HTTP 422)")]
    ChecksumMismatch,

    /// The receiver got the file named here whole but could not save it (HTTP 410).
    #[error("the other device could not save {0}")]
    NotSaved(String),

    /// The other files arrived; these did not. By name: those that could not be read on this
    /// device (gone, unreadable or changed on the way), and those the receiver could not save.
    #[error("{}", failed_files(unread, not_saved))]
    FilesFailed { unread: Vec<String>, not_saved: Vec<String> },

    #[error("Transfer cancelled")]
    Cancelled,

    #[error("Protocol error: {0}")]
    Protocol(String),
}

fn failed_files(unread: &[String], not_saved: &[String]) -> String {
    let named = |names: &[String], what: &str| {
        let more = names.len().saturating_sub(1);
        let first = names.first()?;
        Some(if more > 0 { format!("{first} and {more} more {what}") } else { format!("{first} {what}") })
    };
    let parts =
        [named(unread, "could not be read here"), named(not_saved, "could not be saved on the other device")];
    parts.into_iter().flatten().collect::<Vec<_>>().join("; ")
}
