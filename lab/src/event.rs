//! What every protocol tells the app, in one shape.

use std::path::PathBuf;
use tokio::sync::{mpsc, oneshot};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Proto {
    QuickShare,
    LocalSend,
    AirDrop,
    AirPlay,
}

impl Proto {
    pub const ALL: [Proto; 4] = [Self::QuickShare, Self::LocalSend, Self::AirDrop, Self::AirPlay];

    pub fn name(self) -> &'static str {
        match self {
            Self::QuickShare => "Quick Share",
            Self::LocalSend => "LocalSend",
            Self::AirDrop => "AirDrop",
            Self::AirPlay => "AirPlay",
        }
    }
}

/// Something another device wants to send here.
#[derive(Debug, Clone, PartialEq)]
pub struct Offer {
    pub id: String,
    pub proto: Proto,
    pub from: String,
    /// The code both screens show, where the protocol has one.
    pub pin: Option<String>,
    pub files: Vec<(String, u64)>,
    /// Text or a link instead of files: its title.
    pub text: Option<String>,
}

impl Offer {
    pub fn total(&self) -> u64 {
        self.files.iter().fold(0, |sum, f| sum.saturating_add(f.1))
    }
}

/// How a transfer ended well.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    pub files: Vec<PathBuf>,
    pub text: Option<String>,
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The person at the other end said no.
    Rejected,
    /// The person here said no.
    RejectedHere,
    NoSpace,
    NotAnswered,
    Cancelled,
    /// Nobody scanned the code in time.
    NotScanned,
    CannotConnect(String),
    /// Anything else, in the words of the code that failed.
    Other(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rejected => f.write_str("declined by the other device"),
            Self::RejectedHere => f.write_str("declined here"),
            Self::NoSpace => f.write_str("not enough space"),
            Self::NotAnswered => f.write_str("no answer in time"),
            Self::Cancelled => f.write_str("cancelled"),
            Self::NotScanned => f.write_str("nobody scanned the code"),
            Self::CannotConnect(why) => write!(f, "cannot connect: {why}"),
            Self::Other(why) => f.write_str(why),
        }
    }
}

impl From<std::io::Error> for Failure {
    fn from(err: std::io::Error) -> Self {
        match err.kind() {
            std::io::ErrorKind::StorageFull => Self::NoSpace,
            _ => Self::Other(err.to_string()),
        }
    }
}

#[derive(Debug)]
pub enum Event {
    /// Asks the person here; the answer goes back through the channel.
    Offered(Offer, oneshot::Sender<bool>),
    Started {
        id: String,
        proto: Proto,
        incoming: bool,
        peer: String,
        total: u64,
    },
    /// The code to compare on both screens.
    Pin {
        id: String,
        pin: String,
    },
    Progress {
        id: String,
        done: u64,
    },
    Finished {
        id: String,
        result: Result<Outcome, Failure>,
    },
}

pub type Events = mpsc::UnboundedSender<Event>;
