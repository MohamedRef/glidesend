//! Fast Mode: a direct Wi-Fi link, as in SHAREit. The Android phone opens its own Wi-Fi network
//! (a Wi-Fi Direct group, on 5 GHz when the phone can) and the other device joins it; the
//! LocalSend protocol runs over that network unchanged (HTTP/1.1, TLS, certificate pinning). See
//! `FAST_MODE.md`.
//!
//! Every decision is made here, in plain Rust the tests drive: the network name and password,
//! 5 GHz first and any band after, how long to wait for the group, when to look for the device
//! that joined, and when to give the phone's Wi-Fi back. `FastModeHost.kt` only calls Android's
//! `WifiP2pManager` and reports its answers as [`HostEvent`]s.
//!
//! The other way round, as SHAREit's "Send": a phone scans that network's code inside GlideSend
//! ([`read_scanned_code`]) and joins it as a Wi-Fi Direct member, beside its own Wi-Fi
//! ([`FastModeGuest`]), then opens the phone that showed the code.

use std::net::Ipv4Addr;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use qrcodegen::{QrCode, QrCodeEcc};
use tokio::sync::mpsc;

/// Fast Mode turns itself off after this long without a transfer, so the phone's Wi-Fi goes back
/// to normal when nobody uses it.
pub const IDLE_LIMIT: Duration = Duration::from_secs(10 * 60);
/// Android answers "created" before the group exists; its details are asked for again this
/// often, at most [`GROUP_TRIES`] times (10 s in all).
const GROUP_RETRY: Duration = Duration::from_millis(500);
const GROUP_TRIES: u32 = 20;
/// Android reports a device as joined before it has its address (DHCP takes a few seconds, 5 on
/// the Galaxy Tab S11 with a Mac), so the network is scanned twice after a join.
pub const JOIN_SCANS: [Duration; 2] = [Duration::from_secs(4), Duration::from_secs(12)];

/// The channel or band asked of Android for the phone's network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Band {
    /// This frequency (MHz): the channel of the Wi-Fi network the phone is on.
    Mhz(u32),
    /// Any 5 GHz channel Android picks.
    Ghz5,
    /// Whatever the phone can do now (2.4 GHz when 5 GHz is not allowed or busy).
    Any,
}

/// What to ask for, in order. On 5 GHz Wi-Fi the phone's network goes on the same channel first:
/// the devices on that Wi-Fi certainly can use it, and the radio does not switch between two
/// channels (on a separate channel an SM-X730 tablet's own Wi-Fi fell from 33 to 5 MB/s, and a
/// Mac could not find a network Android had put on channel 161). Then any 5 GHz channel, then
/// any band.
pub fn band_plan(wifi_mhz: Option<u32>) -> Vec<Band> {
    let mut plan = Vec::with_capacity(3);
    if let Some(mhz) = wifi_mhz.filter(|m| (5150..=5895).contains(m)) {
        plan.push(Band::Mhz(mhz));
    }
    plan.extend([Band::Ghz5, Band::Any]);
    plan
}

impl Band {
    /// The argument `FastModeHost.create` takes.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))] // Reached from Android only.
    pub fn as_arg(self) -> String {
        match self {
            Band::Mhz(mhz) => mhz.to_string(),
            Band::Ghz5 => "5".into(),
            Band::Any => "auto".into(),
        }
    }
}

/// What Fast Mode does next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Open the phone's network with this name and password.
    Create { ssid: String, passphrase: String, band: Band },
    /// Ask the phone for its network's details, after waiting this long.
    QueryGroup { after: Duration },
    /// Close the phone's network.
    Remove,
    /// Look for devices on the network after this long (a device joined).
    ScanNetwork { after: Duration },
    /// Join another phone's network as a member (its code was scanned here).
    Join { ssid: String, passphrase: String },
    /// Ask the phone whether it is in a network now, and the address of the phone that opened it.
    QueryLink,
    /// Leave the network joined with [`Action::Join`].
    Leave,
    /// Check after this long whether joining finished ([`FastModeGuest::check`]).
    CheckJoin { after: Duration },
    /// Look for GlideSend or LocalSend on the phone that opened the joined network.
    FindHost { address: Ipv4Addr },
}

/// The phone's network, as Android reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastNetwork {
    pub ssid: String,
    pub passphrase: String,
    /// The channel's frequency (Android 10 and later report it).
    pub mhz: Option<u32>,
    /// Devices joined now.
    pub clients: u32,
}

impl FastNetwork {
    /// "5 GHz", "2.4 GHz" or "6 GHz", from the frequency.
    pub fn band_label(&self) -> Option<&'static str> {
        match self.mhz? {
            2400..=2500 => Some("2.4 GHz"),
            4900..=5900 => Some("5 GHz"),
            5925..=7125 => Some("6 GHz"),
            _ => None,
        }
    }

    /// The code a phone camera scans to join: the standard `WIFI:` format.
    pub fn join_code(&self) -> String {
        wifi_qr_text(&self.ssid, &self.passphrase)
    }
}

/// Why Fast Mode is not running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    /// The user did not allow "Nearby devices" (Location before Android 13).
    Permission,
    WifiOff,
    /// The phone has no Wi-Fi Direct.
    Unsupported,
    /// Wi-Fi Direct is in use (another app, or a connection being set up).
    Busy,
    /// Android said it made the network but never showed it.
    NoGroup,
    /// Any other refusal, with Android's reason code.
    Error(i32),
    /// The network closed on its own (Wi-Fi Direct turned off, or another app took it).
    Lost,
    /// Turned off after [`IDLE_LIMIT`] without a transfer.
    Idle,
}

/// What the screen shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum FastMode {
    #[default]
    Off,
    Starting,
    On(FastNetwork),
    Stopped(StopReason),
}

impl FastMode {
    pub fn is_running(&self) -> bool {
        matches!(self, FastMode::Starting | FastMode::On(_))
    }
}

/// An answer from the phone (`FastModeHost.kt`).
#[cfg_attr(not(target_os = "android"), allow(dead_code))] // Reached from Android only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostEvent {
    Created,
    /// `createGroup` refused, with `WifiP2pManager`'s reason (0 error, 1 unsupported, 2 busy), or
    /// -1 when Android threw.
    Failed(i32),
    Denied,
    WifiOff,
    Unsupported,
    /// The group's details; `None` while Android has none (or this phone is not its owner).
    Group(Option<FastNetwork>),
    /// A device joined or left.
    Changed,
    Removed,
    /// Wi-Fi Direct was turned off.
    P2pOff,
    /// Joining refused: the permission was not allowed.
    JoinDenied,
    JoinWifiOff,
    /// Joining needs Android 10 or later, and Wi-Fi Direct.
    JoinUnsupported,
    /// `connect` refused, with `WifiP2pManager`'s reason, or -1 when Android threw.
    JoinFailed(i32),
    /// The phone's network link now; `None` while it is in no network.
    Link(Option<Link>),
    /// The joined network was left.
    Left,
}

/// A Wi-Fi Direct network this phone is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Whether this phone opened it.
    pub owner: bool,
    /// Its name; empty when Android did not say.
    pub ssid: String,
    /// The address of the phone that opened it.
    pub host: Option<Ipv4Addr>,
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))] // Reached from Android only.
/// Reads an event as `FastModeHost.kt` writes it (`{"event":"group","ssid":…}`).
pub fn parse_event(json: &str) -> Option<HostEvent> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let text = |key: &str| v.get(key).and_then(|x| x.as_str()).unwrap_or_default().to_string();
    let number = |key: &str| v.get(key).and_then(|x| x.as_i64());
    Some(match v.get("event")?.as_str()? {
        "created" => HostEvent::Created,
        "failed" => HostEvent::Failed(number("reason").and_then(|r| i32::try_from(r).ok()).unwrap_or(-1)),
        "denied" => HostEvent::Denied,
        "wifi_off" => HostEvent::WifiOff,
        "unsupported" => HostEvent::Unsupported,
        "group" => {
            let ssid = text("ssid");
            let passphrase = text("pass");
            HostEvent::Group((!ssid.is_empty() && !passphrase.is_empty()).then(|| FastNetwork {
                ssid,
                passphrase,
                mhz: number("mhz").and_then(|m| u32::try_from(m).ok()).filter(|m| *m > 0),
                clients: number("clients").and_then(|c| u32::try_from(c).ok()).unwrap_or(0),
            }))
        }
        "changed" => HostEvent::Changed,
        "removed" => HostEvent::Removed,
        "p2p_off" => HostEvent::P2pOff,
        "join_denied" => HostEvent::JoinDenied,
        "join_wifi_off" => HostEvent::JoinWifiOff,
        "join_unsupported" => HostEvent::JoinUnsupported,
        "join_failed" => {
            HostEvent::JoinFailed(number("reason").and_then(|r| i32::try_from(r).ok()).unwrap_or(-1))
        }
        "link" => HostEvent::Link(v.get("formed").and_then(|f| f.as_bool()).unwrap_or(false).then(|| Link {
            owner: v.get("owner").and_then(|o| o.as_bool()).unwrap_or(false),
            ssid: text("ssid"),
            host: text("host").parse().ok(),
        })),
        "left" => HostEvent::Left,
        _ => return None,
    })
}

/// The phone's network name and password.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credentials {
    pub ssid: String,
    pub passphrase: String,
}

/// 32 letters and digits without the ones easy to confuse when typed (l, o, 0, 1), so each
/// random byte gives one character without bias (its low 5 bits).
const ALPHABET: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";

/// A network name Android accepts ("DIRECT-" and two letters or digits first) and a password of
/// 12 random characters (60 bits) in groups of four, easy to type on a computer.
/// The start of every network name GlideSend picks.
const SSID_PREFIX: &str = "DIRECT-GS-GlideSend-";

/// How long after launch to look for a network left open by an earlier run.
const LAUNCH_CHECK: Duration = Duration::from_secs(2);

/// How long joining a scanned network may take before it counts as not found. Android first
/// looks for the network (a few seconds), then joins and gets an address.
pub const JOIN_TIMEOUT: Duration = Duration::from_secs(30);

pub fn credentials_from(random: [u8; 16]) -> Credentials {
    let pick = |b: &u8| char::from(ALPHABET[usize::from(b & 31)]);
    let tag: String = random[..4].iter().map(|b| pick(b).to_ascii_uppercase()).collect();
    let groups: Vec<String> = random[4..].chunks(4).map(|c| c.iter().map(pick).collect()).collect();
    Credentials { ssid: format!("{SSID_PREFIX}{tag}"), passphrase: groups.join("-") }
}

/// New credentials from the system's random source (through UUID v4, which uses it).
pub fn new_credentials() -> Credentials {
    // A v4 UUID's bytes 6 and 8 carry fixed version bits; the other 14 are random.
    let mut random = [0u8; 16];
    let bytes: Vec<u8> = (0..2)
        .flat_map(|_| {
            let id = uuid::Uuid::new_v4().into_bytes();
            id.into_iter().enumerate().filter(|(i, _)| *i != 6 && *i != 8).map(|(_, b)| b)
        })
        .collect();
    random.copy_from_slice(&bytes[..16]);
    credentials_from(random)
}

/// Fast Mode's state machine on the phone. It holds no clock or Android handle: the caller gives
/// it the time and the phone's answers, and carries out the [`Action`]s it returns.
#[derive(Debug, Default)]
pub struct FastModeHost {
    state: FastMode,
    wanted: Option<Credentials>,
    /// The bands still to try after the one asked for now.
    next_bands: Vec<Band>,
    created: bool,
    group_tries: u32,
    last_transfer: Option<Instant>,
}

impl FastModeHost {
    pub fn state(&self) -> &FastMode {
        &self.state
    }

    /// Opens the phone's network, trying the bands of [`band_plan`] in turn. `wifi_mhz` is the
    /// frequency of the Wi-Fi network the phone is on, if any.
    pub fn start(&mut self, credentials: Credentials, wifi_mhz: Option<u32>, now: Instant) -> Vec<Action> {
        if self.state.is_running() {
            return Vec::new();
        }
        let mut bands = band_plan(wifi_mhz).into_iter();
        let first = bands.next().unwrap_or(Band::Any);
        let action = Action::Create {
            ssid: credentials.ssid.clone(),
            passphrase: credentials.passphrase.clone(),
            band: first,
        };
        *self = FastModeHost {
            state: FastMode::Starting,
            wanted: Some(credentials),
            next_bands: bands.collect(),
            created: false,
            group_tries: 0,
            last_transfer: Some(now),
        };
        vec![action]
    }

    /// Closes the phone's network.
    pub fn stop(&mut self) -> Vec<Action> {
        let was_running = self.state.is_running();
        self.state = FastMode::Off;
        self.next_bands.clear();
        if was_running {
            vec![Action::Remove]
        } else {
            Vec::new()
        }
    }

    /// At launch: asks for the phone's network, because one may be left from an earlier run
    /// that ended without Stop (an app update or a force stop closes the app but not the
    /// network, which keeps slowing the phone's Wi-Fi). [`Self::on_event`] removes it.
    pub fn on_launch(&self) -> Vec<Action> {
        if self.state.is_running() {
            return Vec::new();
        }
        vec![Action::QueryGroup { after: LAUNCH_CHECK }]
    }

    pub fn on_event(&mut self, event: HostEvent) -> Vec<Action> {
        let starting = self.state == FastMode::Starting;
        match event {
            // GlideSend's network while Fast Mode is off: left from an earlier run, or reported
            // just before a Stop took effect. Another app's network is left alone.
            HostEvent::Group(Some(network)) if !self.state.is_running() => {
                if network.ssid.starts_with(SSID_PREFIX) {
                    vec![Action::Remove]
                } else {
                    Vec::new()
                }
            }
            // A network made after Stop must not stay open.
            HostEvent::Created if !self.state.is_running() => vec![Action::Remove],
            HostEvent::Created => {
                self.created = true;
                self.group_tries = 0;
                vec![Action::QueryGroup { after: Duration::ZERO }]
            }
            HostEvent::Failed(reason) if starting => match self.next_band() {
                Some(create) => vec![create],
                None => {
                    self.state = FastMode::Stopped(match reason {
                        1 => StopReason::Unsupported,
                        2 => StopReason::Busy,
                        other => StopReason::Error(other),
                    });
                    Vec::new()
                }
            },
            HostEvent::Denied if starting => self.stopped(StopReason::Permission),
            HostEvent::WifiOff if starting => self.stopped(StopReason::WifiOff),
            HostEvent::Unsupported if starting => self.stopped(StopReason::Unsupported),
            HostEvent::Group(Some(network)) if self.state.is_running() => {
                let before = match &self.state {
                    FastMode::On(old) => old.clients,
                    _ => 0,
                };
                let joined = network.clients > before;
                self.state = FastMode::On(network);
                if joined {
                    JOIN_SCANS.iter().map(|after| Action::ScanNetwork { after: *after }).collect()
                } else {
                    Vec::new()
                }
            }
            HostEvent::Group(None) if starting && self.created => {
                self.group_tries += 1;
                if self.group_tries < GROUP_TRIES {
                    vec![Action::QueryGroup { after: GROUP_RETRY }]
                } else if let Some(create) = self.next_band() {
                    // Android said yes to this band and made nothing (a channel this country or
                    // its radio does not allow): as good as a no. Creating removes what is left.
                    vec![create]
                } else {
                    self.state = FastMode::Stopped(StopReason::NoGroup);
                    vec![Action::Remove]
                }
            }
            HostEvent::Group(None) if matches!(self.state, FastMode::On(_)) => self.stopped(StopReason::Lost),
            HostEvent::Changed if matches!(self.state, FastMode::On(_)) => {
                vec![Action::QueryGroup { after: Duration::ZERO }]
            }
            HostEvent::P2pOff if self.state.is_running() => self.stopped(StopReason::WifiOff),
            _ => Vec::new(),
        }
    }

    /// Called now and then with whether a transfer is running; turns Fast Mode off after
    /// [`IDLE_LIMIT`] without one.
    pub fn tick(&mut self, now: Instant, transferring: bool) -> Vec<Action> {
        if !matches!(self.state, FastMode::On(_)) {
            return Vec::new();
        }
        if transferring {
            self.last_transfer = Some(now);
            return Vec::new();
        }
        let since = *self.last_transfer.get_or_insert(now);
        if now.saturating_duration_since(since) >= IDLE_LIMIT {
            self.state = FastMode::Stopped(StopReason::Idle);
            return vec![Action::Remove];
        }
        Vec::new()
    }

    /// Asks for the next band of the plan; `None` when every one was tried.
    fn next_band(&mut self) -> Option<Action> {
        let wanted = self.wanted.as_ref()?;
        let band = *self.next_bands.first()?;
        self.next_bands.remove(0);
        self.created = false;
        Some(Action::Create { ssid: wanted.ssid.clone(), passphrase: wanted.passphrase.clone(), band })
    }

    fn stopped(&mut self, reason: StopReason) -> Vec<Action> {
        self.state = FastMode::Stopped(reason);
        self.next_bands.clear();
        Vec::new()
    }
}

/// Joining another phone's Fast Mode network, as the screen shows it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum FastJoin {
    #[default]
    Off,
    Joining {
        ssid: String,
    },
    /// In the network; `host` is the phone that opened it (Android gives it 192.168.49.1).
    Joined {
        ssid: String,
        host: Ipv4Addr,
    },
    Failed(JoinError),
}

impl FastJoin {
    pub fn is_active(&self) -> bool {
        matches!(self, FastJoin::Joining { .. } | FastJoin::Joined { .. })
    }
}

/// Why joining a scanned network stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinError {
    /// The user did not allow "Nearby devices" (Location before Android 13).
    Permission,
    WifiOff,
    /// Android 9 or older, or no Wi-Fi Direct.
    Unsupported,
    /// Wi-Fi Direct is in use (a connection being set up).
    Busy,
    /// The network was not found or not joined within [`JOIN_TIMEOUT`].
    NotFound,
    /// Any other refusal, with Android's reason code.
    Error(i32),
    /// The other phone closed its network, or Wi-Fi Direct was turned off.
    Lost,
}

/// Joining a scanned network, decided here as [`FastModeHost`] decides hosting: the caller gives
/// it the time and the phone's answers, and carries out the [`Action`]s it returns.
#[derive(Debug, Default)]
pub struct FastModeGuest {
    state: FastJoin,
    started: Option<Instant>,
}

impl FastModeGuest {
    /// How long ago the join began, while one is under way or done.
    pub fn since_start(&self) -> Option<Duration> {
        self.started.map(|t| t.elapsed())
    }

    pub fn state(&self) -> &FastJoin {
        &self.state
    }

    /// Joins the network of a scanned code; a network joined before is left for it.
    pub fn join(&mut self, network: Credentials, now: Instant) -> Vec<Action> {
        self.state = FastJoin::Joining { ssid: network.ssid.clone() };
        self.started = Some(now);
        vec![
            Action::Join { ssid: network.ssid, passphrase: network.passphrase },
            Action::CheckJoin { after: JOIN_TIMEOUT },
        ]
    }

    pub fn leave(&mut self) -> Vec<Action> {
        let active = self.state.is_active();
        self.state = FastJoin::Off;
        if active {
            vec![Action::Leave]
        } else {
            Vec::new()
        }
    }

    pub fn on_event(&mut self, event: &HostEvent) -> Vec<Action> {
        let joining = match &self.state {
            FastJoin::Joining { ssid } => Some(ssid.clone()),
            FastJoin::Joined { .. } => None,
            _ => return Vec::new(),
        };
        match (joining, event) {
            (Some(_), HostEvent::JoinDenied) => self.failed(JoinError::Permission),
            (Some(_), HostEvent::JoinWifiOff) => self.failed(JoinError::WifiOff),
            (Some(_), HostEvent::JoinUnsupported) => self.failed(JoinError::Unsupported),
            (Some(_), HostEvent::JoinFailed(reason)) => self.failed(match reason {
                1 => JoinError::Unsupported,
                2 => JoinError::Busy,
                other => JoinError::Error(*other),
            }),
            (_, HostEvent::Changed) => vec![Action::QueryLink],
            // A member of the network asked for. Android may leave the name out: then any network
            // this phone did not open is the one it was asked to join.
            (Some(ssid), HostEvent::Link(Some(link)))
                if !link.owner && (link.ssid.is_empty() || link.ssid == ssid) =>
            {
                match link.host {
                    Some(host) => {
                        self.state = FastJoin::Joined { ssid, host };
                        vec![Action::FindHost { address: host }]
                    }
                    None => Vec::new(),
                }
            }
            // Joined, and now in no network, or in another one: the other phone closed it.
            (None, HostEvent::Link(None)) => self.failed(JoinError::Lost),
            (None, HostEvent::Link(Some(link))) if link.owner => self.failed(JoinError::Lost),
            (_, HostEvent::P2pOff) => self.failed(JoinError::Lost),
            _ => Vec::new(),
        }
    }

    /// Called [`JOIN_TIMEOUT`] after [`Self::join`] (and at any time after): gives up on a join
    /// that has not finished, and leaves so Android stops trying.
    pub fn check(&mut self, now: Instant) -> Vec<Action> {
        let late = self.started.is_some_and(|t| now.saturating_duration_since(t) >= JOIN_TIMEOUT);
        if matches!(self.state, FastJoin::Joining { .. }) && late {
            self.state = FastJoin::Failed(JoinError::NotFound);
            return vec![Action::Leave];
        }
        Vec::new()
    }

    fn failed(&mut self, error: JoinError) -> Vec<Action> {
        self.state = FastJoin::Failed(error);
        Vec::new()
    }
}

/// The standard Wi-Fi QR text (`WIFI:T:WPA;S:<name>;P:<password>;;`), with `\ ; , : "` escaped as
/// the format requires.
pub fn wifi_qr_text(ssid: &str, passphrase: &str) -> String {
    fn escape(s: &str) -> String {
        let mut out = String::with_capacity(s.len());
        for c in s.chars() {
            if matches!(c, '\\' | ';' | ',' | ':' | '"') {
                out.push('\\');
            }
            out.push(c);
        }
        out
    }
    format!("WIFI:T:WPA;S:{};P:{};;", escape(ssid), escape(passphrase))
}

/// A Wi-Fi network read from a `WIFI:` code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiCode {
    pub ssid: String,
    pub passphrase: String,
}

/// Reads a `WIFI:` code: `WIFI:T:WPA;S:<name>;P:<password>;;`, its fields in any order, with
/// `\` before a reserved character (the inverse of [`wifi_qr_text`]). `None` when it is not one
/// or names no network.
pub fn parse_wifi_code(text: &str) -> Option<WifiCode> {
    let rest = text.trim().strip_prefix("WIFI:").or_else(|| text.trim().strip_prefix("wifi:"))?;
    let (mut ssid, mut passphrase) = (None, None);
    let mut chars = rest.chars();
    loop {
        let mut key = String::new();
        let mut value = String::new();
        let mut in_value = false;
        let mut ended = true;
        while let Some(c) = chars.next() {
            ended = false;
            match c {
                '\\' if in_value => value.push(chars.next()?),
                ';' => break,
                ':' if !in_value => in_value = true,
                c if in_value => value.push(c),
                c => key.push(c),
            }
        }
        if ended || (key.is_empty() && !in_value) {
            break;
        }
        match key.as_str() {
            "S" => ssid = Some(value),
            "P" => passphrase = Some(value),
            _ => {}
        }
    }
    let ssid = ssid.filter(|s| !s.is_empty())?;
    Some(WifiCode { ssid, passphrase: passphrase.unwrap_or_default() })
}

/// What a code scanned in GlideSend is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScannedCode {
    /// A Fast Mode network (any Wi-Fi Direct network): this phone joins it.
    FastMode(Credentials),
    /// Another Wi-Fi network, joined in Android's settings instead.
    OtherWifi { ssid: String },
    /// Anything else.
    Other,
}

/// Sorts a scanned code. A Wi-Fi Direct network's name starts with "DIRECT-" and two letters or
/// digits, and its WPA password has 8 to 63 characters (Android refuses anything else).
pub fn read_scanned_code(text: &str) -> ScannedCode {
    let Some(code) = parse_wifi_code(text) else {
        return ScannedCode::Other;
    };
    let direct = code
        .ssid
        .strip_prefix("DIRECT-")
        .is_some_and(|tag| tag.chars().take(2).filter(char::is_ascii_alphanumeric).count() == 2);
    let usable_password = (8..=63).contains(&code.passphrase.len()) && code.passphrase.is_ascii();
    if direct && usable_password && code.ssid.len() <= 32 {
        ScannedCode::FastMode(Credentials { ssid: code.ssid, passphrase: code.passphrase })
    } else {
        ScannedCode::OtherWifi { ssid: code.ssid }
    }
}

/// A QR code as SVG: black on white with the standard 4-module margin, whatever the theme, so
/// cameras read it.
pub fn qr_svg(text: &str) -> Option<String> {
    use std::fmt::Write;
    let qr = QrCode::encode_text(text, QrCodeEcc::Medium).ok()?;
    let margin = 4;
    let side = qr.size() + 2 * margin;
    let mut path = String::new();
    for y in 0..qr.size() {
        for x in 0..qr.size() {
            if qr.get_module(x, y) {
                let _ = write!(path, "M{},{}h1v1h-1z", x + margin, y + margin);
            }
        }
    }
    Some(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {side} {side}" shape-rendering="crispEdges" role="img"><rect width="{side}" height="{side}" fill="#fff"/><path d="{path}" fill="#000"/></svg>"##
    ))
}

/// Android's Wi-Fi Direct network gives out 192.168.49.x addresses, and the phone that opened it
/// takes 192.168.49.1.
pub fn on_fast_mode_network(local_ips: &[String]) -> bool {
    local_ips.iter().filter_map(|ip| ip.parse::<Ipv4Addr>().ok()).any(|ip| {
        let [a, b, c, d] = ip.octets();
        (a, b, c) == (192, 168, 49) && d != 1
    })
}

/// Whether `now` has an address `before` did not: this device joined another network.
pub fn gained_address(before: &[String], now: &[String]) -> bool {
    now.iter().any(|ip| !before.contains(ip))
}

/// What reaches the Fast Mode task: the buttons, and the phone's answers.
#[derive(Debug)]
pub enum FastInput {
    Start,
    Stop,
    /// Join the network of a scanned code.
    Join(Credentials),
    Leave,
    /// Time to check whether joining finished.
    JoinCheck,
    #[cfg_attr(not(target_os = "android"), allow(dead_code))] // Reached from Android only.
    Host(HostEvent),
}

type Inputs = (mpsc::UnboundedSender<FastInput>, Mutex<Option<mpsc::UnboundedReceiver<FastInput>>>);

fn inputs() -> &'static Inputs {
    static INPUTS: OnceLock<Inputs> = OnceLock::new();
    INPUTS.get_or_init(|| {
        let (tx, rx) = mpsc::unbounded_channel();
        (tx, Mutex::new(Some(rx)))
    })
}

/// Sends a button press or a phone answer to the Fast Mode task.
pub fn send(input: FastInput) {
    let _ = inputs().0.send(input);
}

/// The Fast Mode task's end of the channel (given once).
pub fn take_inputs() -> Option<mpsc::UnboundedReceiver<FastInput>> {
    inputs().1.lock().ok()?.take()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn creds() -> Credentials {
        credentials_from([7; 16])
    }

    fn network(clients: u32) -> FastNetwork {
        FastNetwork {
            ssid: "DIRECT-GS-GlideSend-HHHH".into(),
            passphrase: "hhhh-hhhh-hhhh".into(),
            mhz: Some(5180),
            clients,
        }
    }

    fn running(host: &mut FastModeHost, now: Instant) {
        host.start(creds(), None, now);
        host.on_event(HostEvent::Created);
        host.on_event(HostEvent::Group(Some(network(0))));
        assert!(matches!(host.state(), FastMode::On(_)));
    }

    #[test]
    fn credentials_suit_android_and_typing() {
        let c = credentials_from([0, 1, 30, 31, 32, 33, 255, 254, 4, 5, 6, 7, 8, 9, 10, 11]);
        assert_eq!(c.ssid, "DIRECT-GS-GlideSend-AB89");
        assert_eq!(c.passphrase, "ab98-efgh-ijkm");
        // Android: "DIRECT-" and two letters or digits first, at most 32 bytes in all; WPA:
        // 8 to 63 characters.
        assert!(c.ssid.starts_with("DIRECT-") && c.ssid[7..9].chars().all(|x| x.is_ascii_alphanumeric()));
        assert!(c.ssid.len() <= 32);
        assert!((8..=63).contains(&c.passphrase.len()));

        let a = new_credentials();
        let b = new_credentials();
        assert_ne!(a.passphrase, b.passphrase);
        assert!(a.passphrase.chars().all(|x| x == '-' || ALPHABET.contains(&(x as u8))));
        assert_eq!(a.passphrase.len(), 14);
    }

    #[test]
    fn a_network_left_open_by_an_earlier_run_is_closed_at_launch() {
        let mut host = FastModeHost::default();
        assert_eq!(host.on_launch(), vec![Action::QueryGroup { after: LAUNCH_CHECK }]);
        let ours = FastNetwork {
            ssid: "DIRECT-GS-GlideSend-3HFF".into(),
            passphrase: "6egn-nqc3-673y".into(),
            mhz: Some(5805),
            clients: 0,
        };
        assert_eq!(host.on_event(HostEvent::Group(Some(ours.clone()))), vec![Action::Remove]);
        assert_eq!(host.state(), &FastMode::Off, "nothing shows as on");
        assert!(host.on_event(HostEvent::Removed).is_empty());

        let other = FastNetwork { ssid: "DIRECT-QS-88272a".into(), ..ours.clone() };
        assert!(host.on_event(HostEvent::Group(Some(other))).is_empty(), "another app's network stays");
        assert!(host.on_event(HostEvent::Group(None)).is_empty());

        let mut host = FastModeHost::default();
        running(&mut host, Instant::now());
        assert!(host.on_launch().is_empty(), "running: nothing to clean");
        assert_eq!(host.on_event(HostEvent::Group(Some(ours))), Vec::new(), "the running network is kept");
        assert!(host.state().is_running());
    }

    #[test]
    fn the_wifi_channel_first_then_5_ghz_then_any_band() {
        assert_eq!(band_plan(Some(5180)), vec![Band::Mhz(5180), Band::Ghz5, Band::Any]);
        assert_eq!(band_plan(Some(5805)), vec![Band::Mhz(5805), Band::Ghz5, Band::Any]);
        assert_eq!(band_plan(Some(2437)), vec![Band::Ghz5, Band::Any], "2.4 GHz Wi-Fi: 5 GHz is faster");
        assert_eq!(band_plan(Some(5955)), vec![Band::Ghz5, Band::Any], "6 GHz Wi-Fi");
        assert_eq!(band_plan(None), vec![Band::Ghz5, Band::Any]);
        assert_eq!(Band::Mhz(5180).as_arg(), "5180");
        assert_eq!(Band::Ghz5.as_arg(), "5");
        assert_eq!(Band::Any.as_arg(), "auto");

        let now = Instant::now();
        let mut host = FastModeHost::default();
        let c = creds();
        let create =
            |band| vec![Action::Create { ssid: c.ssid.clone(), passphrase: c.passphrase.clone(), band }];
        assert_eq!(host.start(c.clone(), Some(5180), now), create(Band::Mhz(5180)));
        assert_eq!(host.state(), &FastMode::Starting);
        assert!(host.start(c.clone(), Some(5180), now).is_empty(), "a second tap does nothing");
        assert_eq!(host.on_event(HostEvent::Failed(0)), create(Band::Ghz5));
        assert_eq!(host.on_event(HostEvent::Failed(0)), create(Band::Any));
        assert!(host.on_event(HostEvent::Failed(2)).is_empty());
        assert_eq!(host.state(), &FastMode::Stopped(StopReason::Busy));

        let mut host = FastModeHost::default();
        assert_eq!(host.start(c.clone(), None, now), create(Band::Ghz5));
        host.on_event(HostEvent::Failed(0));
        host.on_event(HostEvent::Failed(1));
        assert_eq!(host.state(), &FastMode::Stopped(StopReason::Unsupported));

        // A new start begins the plan again.
        assert_eq!(host.start(c.clone(), Some(5240), now), create(Band::Mhz(5240)));
    }

    #[test]
    fn the_network_shows_once_android_reports_it() {
        let now = Instant::now();
        let mut host = FastModeHost::default();
        host.start(creds(), None, now);
        assert_eq!(host.on_event(HostEvent::Created), vec![Action::QueryGroup { after: Duration::ZERO }]);
        for _ in 0..3 {
            assert_eq!(
                host.on_event(HostEvent::Group(None)),
                vec![Action::QueryGroup { after: GROUP_RETRY }]
            );
        }
        assert!(host.on_event(HostEvent::Group(Some(network(0)))).is_empty());
        assert_eq!(host.state(), &FastMode::On(network(0)));
        assert_eq!(network(0).band_label(), Some("5 GHz"));
    }

    /// Android says yes and shows no network: the next band is tried, as after a no, and only when
    /// none is left does Fast Mode give up.
    #[test]
    fn a_network_that_never_shows_gives_way_to_the_next_band() {
        let mut host = FastModeHost::default();
        host.start(creds(), Some(5180), Instant::now());
        let never_shows = |host: &mut FastModeHost| {
            host.on_event(HostEvent::Created);
            let mut last = Vec::new();
            for _ in 0..GROUP_TRIES {
                last = host.on_event(HostEvent::Group(None));
            }
            last
        };
        for band in [Band::Ghz5, Band::Any] {
            let Credentials { ssid, passphrase } = creds();
            assert_eq!(never_shows(&mut host), vec![Action::Create { ssid, passphrase, band }]);
            assert_eq!(host.state(), &FastMode::Starting);
            assert!(host.on_event(HostEvent::Group(None)).is_empty(), "a late answer about the band before");
        }
        assert_eq!(never_shows(&mut host), vec![Action::Remove]);
        assert_eq!(host.state(), &FastMode::Stopped(StopReason::NoGroup));
    }

    #[test]
    fn refusals_say_why() {
        let now = Instant::now();
        for (event, reason) in [
            (HostEvent::Denied, StopReason::Permission),
            (HostEvent::WifiOff, StopReason::WifiOff),
            (HostEvent::Unsupported, StopReason::Unsupported),
        ] {
            let mut host = FastModeHost::default();
            host.start(creds(), None, now);
            assert!(host.on_event(event).is_empty());
            assert_eq!(host.state(), &FastMode::Stopped(reason));
        }
    }

    #[test]
    fn a_device_joining_starts_a_scan() {
        let now = Instant::now();
        let mut host = FastModeHost::default();
        running(&mut host, now);
        assert_eq!(host.on_event(HostEvent::Changed), vec![Action::QueryGroup { after: Duration::ZERO }]);
        assert_eq!(
            host.on_event(HostEvent::Group(Some(network(1)))),
            vec![Action::ScanNetwork { after: JOIN_SCANS[0] }, Action::ScanNetwork { after: JOIN_SCANS[1] }]
        );
        assert!(JOIN_SCANS[0] >= Duration::from_secs(3), "the device needs its address first");
        assert!(host.on_event(HostEvent::Group(Some(network(1)))).is_empty());
        assert!(host.on_event(HostEvent::Group(Some(network(0)))).is_empty(), "leaving needs no scan");
        assert_eq!(host.state(), &FastMode::On(network(0)));
    }

    #[test]
    fn stop_closes_the_network_even_one_made_later() {
        let now = Instant::now();
        let mut host = FastModeHost::default();
        host.start(creds(), None, now);
        assert_eq!(host.stop(), vec![Action::Remove]);
        assert_eq!(host.state(), &FastMode::Off);
        assert_eq!(host.on_event(HostEvent::Created), vec![Action::Remove]);
        // A late answer about the network (asked before the stop) closes it again.
        assert_eq!(host.on_event(HostEvent::Group(Some(network(0)))), vec![Action::Remove]);
        assert_eq!(host.state(), &FastMode::Off);
        assert!(host.stop().is_empty());
    }

    #[test]
    fn the_network_ends_with_wifi_or_on_its_own() {
        let now = Instant::now();
        let mut host = FastModeHost::default();
        running(&mut host, now);
        host.on_event(HostEvent::P2pOff);
        assert_eq!(host.state(), &FastMode::Stopped(StopReason::WifiOff));

        let mut host = FastModeHost::default();
        running(&mut host, now);
        host.on_event(HostEvent::Group(None));
        assert_eq!(host.state(), &FastMode::Stopped(StopReason::Lost));
    }

    #[test]
    fn idle_fast_mode_turns_itself_off() {
        let t0 = Instant::now();
        let mut host = FastModeHost::default();
        running(&mut host, t0);
        assert!(host.tick(t0 + IDLE_LIMIT - Duration::from_secs(1), false).is_empty());
        // A transfer restarts the clock.
        assert!(host.tick(t0 + IDLE_LIMIT - Duration::from_secs(1), true).is_empty());
        assert!(host.tick(t0 + IDLE_LIMIT + Duration::from_secs(60), false).is_empty());
        assert_eq!(host.tick(t0 + 2 * IDLE_LIMIT, false), vec![Action::Remove]);
        assert_eq!(host.state(), &FastMode::Stopped(StopReason::Idle));
    }

    #[test]
    fn events_are_read_as_kotlin_writes_them() {
        assert_eq!(parse_event(r#"{"event":"created"}"#), Some(HostEvent::Created));
        assert_eq!(parse_event(r#"{"event":"failed","reason":2}"#), Some(HostEvent::Failed(2)));
        assert_eq!(parse_event(r#"{"event":"failed"}"#), Some(HostEvent::Failed(-1)));
        assert_eq!(
            parse_event(
                r#"{"event":"group","ssid":"DIRECT-GS-GlideSend-HHHH","pass":"hhhh-hhhh-hhhh","mhz":5180,"clients":0}"#
            ),
            Some(HostEvent::Group(Some(network(0))))
        );
        assert_eq!(parse_event(r#"{"event":"group"}"#), Some(HostEvent::Group(None)));
        assert_eq!(parse_event(r#"{"event":"group","ssid":"x","pass":""}"#), Some(HostEvent::Group(None)));
        assert_eq!(parse_event(r#"{"event":"p2p_off"}"#), Some(HostEvent::P2pOff));
        assert_eq!(parse_event(r#"{"event":"what"}"#), None);
        assert_eq!(parse_event("not json"), None);
    }

    #[test]
    fn the_join_code_escapes_what_the_format_reserves() {
        assert_eq!(wifi_qr_text("DIRECT-ab", "abcd-efgh"), "WIFI:T:WPA;S:DIRECT-ab;P:abcd-efgh;;");
        assert_eq!(wifi_qr_text(r#"a;b,c:d"e\f"#, "p;w"), r#"WIFI:T:WPA;S:a\;b\,c\:d\"e\\f;P:p\;w;;"#);
    }

    #[test]
    fn the_qr_code_draws_every_dark_module() {
        let text = network(0).join_code();
        let svg = qr_svg(&text).unwrap();
        let qr = QrCode::encode_text(&text, QrCodeEcc::Medium).unwrap();
        let dark = (0..qr.size())
            .flat_map(|y| (0..qr.size()).map(move |x| (x, y)))
            .filter(|(x, y)| qr.get_module(*x, *y))
            .count();
        assert_eq!(svg.matches("h1v1h-1z").count(), dark);
        let side = qr.size() + 8;
        assert!(svg.contains(&format!(r#"viewBox="0 0 {side} {side}""#)));
        assert!(svg.contains(r##"fill="#fff""##) && svg.contains(r##"fill="#000""##));
    }

    #[test]
    fn a_scanned_code_reads_back_what_the_code_screen_wrote() {
        for (ssid, pass) in
            [("DIRECT-GS-GlideSend-HHHH", "hhhh-hhhh-hhhh"), (r#"DIRECT-ab;c,d:e"f\g"#, r#"p;a,s:s"w\rd"#)]
        {
            let code = parse_wifi_code(&wifi_qr_text(ssid, pass)).unwrap();
            assert_eq!((code.ssid.as_str(), code.passphrase.as_str()), (ssid, pass));
        }
        // Fields in another order, a hidden-network flag, no closing ";;", a ':' left unescaped.
        assert_eq!(
            parse_wifi_code("WIFI:P:pass:word;H:true;T:WPA;S:Home"),
            Some(WifiCode { ssid: "Home".into(), passphrase: "pass:word".into() })
        );
        assert_eq!(
            parse_wifi_code("WIFI:T:nopass;S:Cafe;;"),
            Some(WifiCode { ssid: "Cafe".into(), passphrase: "".into() })
        );
        assert_eq!(parse_wifi_code("WIFI:T:WPA;P:x;;"), None, "no network name");
        assert_eq!(parse_wifi_code("WIFI:S:;;"), None);
        assert_eq!(parse_wifi_code("WIFI:S:ab\\"), None, "cut off after an escape");
        assert_eq!(parse_wifi_code("https://example.com"), None);
    }

    #[test]
    fn only_a_wifi_direct_code_joins() {
        let ours = credentials_from([3; 16]);
        assert_eq!(read_scanned_code(&ours_code(&ours)), ScannedCode::FastMode(ours.clone()));
        // Any app's Wi-Fi Direct network qualifies.
        assert!(matches!(
            read_scanned_code("WIFI:T:WPA;S:DIRECT-x7-Other;P:12345678;;"),
            ScannedCode::FastMode(_)
        ));
        for other in [
            "WIFI:T:WPA;S:Home Wi-Fi;P:12345678;;",
            "WIFI:T:WPA;S:DIRECT-;P:12345678;;",
            "WIFI:T:WPA;S:DIRECT-a;P:12345678;;",
            "WIFI:T:WPA;S:DIRECT-a-b;P:12345678;;",
            "WIFI:T:WPA;S:DIRECT-ab;P:1234567;;",
            "WIFI:T:nopass;S:DIRECT-ab;;",
        ] {
            assert!(matches!(read_scanned_code(other), ScannedCode::OtherWifi { .. }), "{other}");
        }
        assert_eq!(read_scanned_code("hello"), ScannedCode::Other);
    }

    fn ours_code(c: &Credentials) -> String {
        wifi_qr_text(&c.ssid, &c.passphrase)
    }

    fn link(owner: bool, ssid: &str) -> HostEvent {
        HostEvent::Link(Some(Link { owner, ssid: ssid.into(), host: Some(Ipv4Addr::new(192, 168, 49, 1)) }))
    }

    #[test]
    fn joining_a_scanned_network_opens_the_phone_that_showed_it() {
        let t0 = Instant::now();
        let net = creds();
        let mut guest = FastModeGuest::default();
        assert_eq!(
            guest.join(net.clone(), t0),
            vec![
                Action::Join { ssid: net.ssid.clone(), passphrase: net.passphrase.clone() },
                Action::CheckJoin { after: JOIN_TIMEOUT }
            ]
        );
        assert_eq!(guest.state(), &FastJoin::Joining { ssid: net.ssid.clone() });
        // Android's first answer is the link as it was: no network yet.
        assert_eq!(guest.on_event(&HostEvent::Changed), vec![Action::QueryLink]);
        assert!(guest.on_event(&HostEvent::Link(None)).is_empty());
        assert!(guest.on_event(&link(true, &net.ssid)).is_empty(), "a network this phone opened");
        assert!(guest.on_event(&link(false, "DIRECT-zz-else")).is_empty(), "another network");
        assert_eq!(guest.state(), &FastJoin::Joining { ssid: net.ssid.clone() });

        let host = Ipv4Addr::new(192, 168, 49, 1);
        assert_eq!(guest.on_event(&link(false, &net.ssid)), vec![Action::FindHost { address: host }]);
        assert_eq!(guest.state(), &FastJoin::Joined { ssid: net.ssid.clone(), host });
        assert!(guest.check(t0 + JOIN_TIMEOUT).is_empty(), "joined in time");

        // The other phone closes its network.
        assert_eq!(guest.on_event(&HostEvent::Changed), vec![Action::QueryLink]);
        assert!(guest.on_event(&HostEvent::Link(None)).is_empty());
        assert_eq!(guest.state(), &FastJoin::Failed(JoinError::Lost));
        assert!(guest.on_event(&HostEvent::Changed).is_empty(), "nothing to ask once stopped");

        // Android may leave the network's name out.
        let mut guest = FastModeGuest::default();
        guest.join(net.clone(), t0);
        assert_eq!(guest.on_event(&link(false, "")), vec![Action::FindHost { address: host }]);
    }

    #[test]
    fn a_join_that_does_not_finish_gives_up_and_leaves() {
        let t0 = Instant::now();
        let mut guest = FastModeGuest::default();
        guest.join(creds(), t0);
        assert!(guest.check(t0 + JOIN_TIMEOUT - Duration::from_secs(1)).is_empty());
        assert_eq!(guest.check(t0 + JOIN_TIMEOUT), vec![Action::Leave]);
        assert_eq!(guest.state(), &FastJoin::Failed(JoinError::NotFound));

        // A check left from an earlier attempt does not end a newer one.
        let t1 = t0 + Duration::from_secs(20);
        guest.join(creds(), t1);
        assert!(guest.check(t0 + JOIN_TIMEOUT).is_empty());
        assert!(matches!(guest.state(), FastJoin::Joining { .. }));
    }

    #[test]
    fn refusals_to_join_say_why() {
        let t0 = Instant::now();
        for (event, error) in [
            (HostEvent::JoinDenied, JoinError::Permission),
            (HostEvent::JoinWifiOff, JoinError::WifiOff),
            (HostEvent::JoinUnsupported, JoinError::Unsupported),
            (HostEvent::JoinFailed(1), JoinError::Unsupported),
            (HostEvent::JoinFailed(2), JoinError::Busy),
            (HostEvent::JoinFailed(0), JoinError::Error(0)),
            (HostEvent::P2pOff, JoinError::Lost),
        ] {
            let mut guest = FastModeGuest::default();
            guest.join(creds(), t0);
            assert!(guest.on_event(&event).is_empty());
            assert_eq!(guest.state(), &FastJoin::Failed(error), "{event:?}");
        }
        // Answers meant for hosting do not touch a join, and a join's answers mean nothing later.
        let mut guest = FastModeGuest::default();
        guest.join(creds(), t0);
        for event in [HostEvent::Denied, HostEvent::Created, HostEvent::Failed(2), HostEvent::Group(None)] {
            assert!(guest.on_event(&event).is_empty());
        }
        assert!(matches!(guest.state(), FastJoin::Joining { .. }));
        assert_eq!(guest.leave(), vec![Action::Leave]);
        assert!(guest.on_event(&HostEvent::JoinDenied).is_empty());
        assert_eq!(guest.state(), &FastJoin::Off);
        assert!(guest.leave().is_empty(), "nothing to leave");
    }

    #[test]
    fn join_answers_are_read_as_kotlin_writes_them() {
        assert_eq!(parse_event(r#"{"event":"join_denied"}"#), Some(HostEvent::JoinDenied));
        assert_eq!(parse_event(r#"{"event":"join_failed","reason":2}"#), Some(HostEvent::JoinFailed(2)));
        assert_eq!(
            parse_event(
                r#"{"event":"link","formed":true,"owner":false,"ssid":"DIRECT-ab","host":"192.168.49.1"}"#
            ),
            Some(HostEvent::Link(Some(Link {
                owner: false,
                ssid: "DIRECT-ab".into(),
                host: Some(Ipv4Addr::new(192, 168, 49, 1))
            })))
        );
        assert_eq!(parse_event(r#"{"event":"link","formed":false}"#), Some(HostEvent::Link(None)));
        assert_eq!(
            parse_event(r#"{"event":"link","formed":true,"owner":true,"ssid":"","host":"fe80::1"}"#),
            Some(HostEvent::Link(Some(Link { owner: true, ssid: String::new(), host: None })))
        );
        assert_eq!(parse_event(r#"{"event":"left"}"#), Some(HostEvent::Left));
    }

    #[test]
    fn joining_a_phone_network_is_noticed() {
        let home = vec!["192.168.1.20".to_string()];
        let direct = vec!["192.168.49.73".to_string()];
        assert!(!on_fast_mode_network(&home));
        assert!(on_fast_mode_network(&direct));
        assert!(!on_fast_mode_network(&["192.168.49.1".to_string()]), "the phone hosting it");
        assert!(gained_address(&home, &direct));
        assert!(!gained_address(&home, &home));
        assert!(
            !gained_address(&[home[0].clone(), direct[0].clone()], &home),
            "leaving one is no new network"
        );
    }
}
