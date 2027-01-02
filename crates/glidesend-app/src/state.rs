use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

use crate::fastmode::{is_fast_mode_address, on_fast_mode_network, FastJoin, FastMode};

use glidesend_core::{
    ChecksumMode, DeviceType, FileDto, FileSource, GlideSendServer, IncomingSessionDecision, PeerDevice,
    ProtocolType, QueuedFile, RegisterDto, TlsIdentity, TransferTuningConfig, UploadProgressEvent,
};
use glidesend_core::{Folder, KnownCopy};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    /// Nearby devices, each with its chat of everything sent and received.
    Devices,
    Settings,
}

/// A page of Settings. Settings opens on the list of them; each opens on its own, and Back goes
/// to the list again. Wide windows show the list and the page side by side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPage {
    Appearance,
    Notifications,
    Receive,
    Send,
    Device,
    Updates,
    Advanced,
    About,
}

impl SettingsPage {
    pub const ALL: [SettingsPage; 8] = [
        SettingsPage::Appearance,
        SettingsPage::Notifications,
        SettingsPage::Receive,
        SettingsPage::Send,
        SettingsPage::Device,
        SettingsPage::Updates,
        SettingsPage::Advanced,
        SettingsPage::About,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            SettingsPage::Appearance => "appearance",
            SettingsPage::Notifications => "notifications",
            SettingsPage::Receive => "receive",
            SettingsPage::Send => "send",
            SettingsPage::Device => "device",
            SettingsPage::Updates => "updates",
            SettingsPage::Advanced => "advanced",
            SettingsPage::About => "about",
        }
    }
}

/// The language picked in Settings. `System` follows the device locale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LangChoice {
    System,
    Locale(UiLang),
}

impl LangChoice {
    pub fn as_str(self) -> &'static str {
        match self {
            LangChoice::System => "system",
            LangChoice::Locale(lang) => lang.tag(),
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "system" => Some(LangChoice::System),
            tag => UiLang::from_tag(tag).map(Self::Locale),
        }
    }

    /// The language to show, given the device's language tag ("ar-EG", "en_US", ...), or
    /// `None` while it is not known yet.
    pub fn resolve(self, system: Option<&str>) -> UiLang {
        match self {
            LangChoice::Locale(lang) => lang,
            LangChoice::System => system.and_then(UiLang::from_system_tag).unwrap_or(UiLang::En),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiTheme {
    System,
    Light,
    Dark,
}

impl UiTheme {
    pub fn as_str(self) -> &'static str {
        match self {
            UiTheme::System => "system",
            UiTheme::Light => "light",
            UiTheme::Dark => "dark",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "system" => Some(UiTheme::System),
            "light" => Some(UiTheme::Light),
            "dark" => Some(UiTheme::Dark),
            _ => None,
        }
    }
}

/// The app's color (Settings › General › Color): its Material 3 scheme in main.css and the
/// color of the app icon. Indigo is the logo's own and the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiAccent {
    Indigo,
    Teal,
    Coral,
}

impl UiAccent {
    pub const ALL: [UiAccent; 3] = [UiAccent::Indigo, UiAccent::Teal, UiAccent::Coral];

    pub fn as_str(self) -> &'static str {
        match self {
            UiAccent::Indigo => "indigo",
            UiAccent::Teal => "teal",
            UiAccent::Coral => "coral",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        UiAccent::ALL.into_iter().find(|accent| accent.as_str() == s)
    }

    /// The page background (`--surface` in main.css) in light and in dark.
    pub fn grounds(self) -> ((u8, u8, u8), (u8, u8, u8)) {
        match self {
            UiAccent::Indigo => ((0xf9, 0xf9, 0xff), (0x13, 0x13, 0x19)),
            UiAccent::Teal => ((0xf4, 0xfb, 0xf8), (0x0e, 0x15, 0x13)),
            UiAccent::Coral => ((0xff, 0xf8, 0xf6), (0x19, 0x12, 0x10)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferDirection {
    Sending,
    Receiving,
}

pub use crate::locale::UiLang;
/// Where a transfer stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferStatus {
    /// A send waiting for the previous send to the same device to end.
    Queued,
    /// Waiting for an answer: the other device's, for a send; the user's, for a request here.
    Asking,
    /// Accepted; bytes are moving or about to.
    Running,
    Done,
    Declined,
    Cancelled,
    Failed,
}

impl TransferStatus {
    /// Not over yet.
    pub fn is_active(self) -> bool {
        matches!(self, TransferStatus::Queued | TransferStatus::Asking | TransferStatus::Running)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferFile {
    pub id: String,
    pub name: String,
    pub size: u64,
    /// Bytes of it that moved; kept in the history so a transfer that stopped still shows how
    /// far it got (added in 0.5.6).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub transferred: u64,
    pub finished: bool,
    /// Where a received file was saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_path: Option<PathBuf>,
    /// The words of a text message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Where a sent file was picked, to open it there and send it again after the app started
    /// again (added in 0.5.46): its path, or an Android item kept open to the app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

impl TransferFile {
    pub fn from_queued(q: &QueuedFile) -> Self {
        Self {
            id: q.id.clone(),
            name: q.source.display_name().to_string(),
            size: q.source.size(),
            transferred: 0,
            finished: false,
            saved_path: None,
            text: Self::typed_text(&q.source).or_else(|| q.to_dto().preview),
            origin: q.origin.clone(),
        }
    }

    /// The words of a typed text, also one too long to ride in its request ([`LONG_TEXT_NAME`]):
    /// its message here keeps them, to read, copy, find and send again.
    fn typed_text(source: &FileSource) -> Option<String> {
        match source {
            FileSource::Bytes { data, display_name, mime_type }
                if mime_type == "text/plain"
                    && display_name == LONG_TEXT_NAME
                    && data.len() <= KEPT_TEXT_MAX =>
            {
                std::str::from_utf8(data).ok().map(str::to_string)
            }
            _ => None,
        }
    }

    pub fn from_dto(f: &FileDto) -> Self {
        Self {
            id: f.id.clone(),
            // Shown before the user accepts: no hidden characters that fake the extension.
            name: glidesend_core::sanitize::shown_name(&f.file_name, 255),
            size: f.size,
            transferred: 0,
            finished: false,
            saved_path: None,
            text: f.preview.clone().filter(|_| f.file_type.starts_with("text/")),
            origin: None,
        }
    }

    /// Where it is on this device: where it was saved (received) or picked (sent), a path or an
    /// Android item kept open to the app. `None` for one that another app shared in.
    pub fn place(&self) -> Option<String> {
        self.saved_path.as_ref().map(|p| p.to_string_lossy().into_owned()).or_else(|| self.origin.clone())
    }
}

/// The most results a search shows ([`AppState::search`]).
pub const SEARCH_HITS: usize = 200;

/// What a search result is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitKind {
    /// A device whose name matches: its chat.
    Device,
    /// A text message whose words match.
    Text,
    /// A file or folder whose name matches.
    File,
}

/// One thing a search found ([`AppState::search`]).
#[derive(Debug, Clone, PartialEq)]
pub struct SearchHit {
    /// The device whose chat it is in.
    pub peer: String,
    /// The message (transfer) it is in; `None` for a device.
    pub transfer: Option<u64>,
    pub kind: HitKind,
    /// The device's name, the file's name, or the part of the text around the match.
    pub label: String,
    /// When the message was sent or received, in seconds since 1970 (0 for a device).
    pub created: u64,
}

/// Text as a search compares it: lower case, Arabic hamza and taa marbuta forms made one,
/// vowel marks and the tatweel left out, Persian and Urdu yeh and kaf as the Arabic ones, digits
/// of any of these scripts as 0 to 9, any run of spaces and line breaks as one space, and letters
/// without their accents (a Mac writes "é" in file names as "e" and an accent).
pub fn fold_for_search(text: &str) -> String {
    folded_chars(text).map(|(c, _)| c).collect()
}

/// Whether `words` hold `wanted` (already folded); nothing is held by none.
pub fn found_in(words: &str, wanted: &str) -> bool {
    !wanted.is_empty() && fold_for_search(words).contains(wanted)
}

/// Each searched character with the index (in chars) of the one it came from.
fn folded_chars(text: &str) -> impl Iterator<Item = (char, usize)> + '_ {
    let mut after_space = false;
    text.chars()
        .enumerate()
        .filter_map(move |(i, c)| {
            if c.is_whitespace() {
                return (!std::mem::replace(&mut after_space, true)).then_some((' ', i));
            }
            // Combining hamza and madda must match their precomposed forms too.
            let c = match c {
                '\u{064B}'..='\u{065F}' | '\u{0670}' | '\u{0640}' => return None,
                // Marks of the writing direction, there but not seen.
                '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => return None,
                'أ' | 'إ' | 'آ' | 'ٱ' => 'ا',
                'ؤ' => 'و',
                'ئ' | 'ى' | 'ی' => 'ي',
                'ک' => 'ك',
                'ة' => 'ه',
                '٠'..='٩' => char::from(b'0' + (c as u32 - '٠' as u32) as u8),
                '۰'..='۹' => char::from(b'0' + (c as u32 - '۰' as u32) as u8),
                _ => c,
            };
            after_space = false;
            Some((c, i))
        })
        .flat_map(|(c, i)| {
            c.to_lowercase().flat_map(unaccented).filter(|l| !is_accent(*l)).map(move |l| (l, i))
        })
}

/// `c` as its letter and the accents on it, each a character of its own.
fn unaccented(c: char) -> impl Iterator<Item = char> {
    let mut parts = [Some(c), None, None, None];
    // Plain Latin letters and the Arabic ones have none: most of what is searched.
    if !c.is_ascii() && !matches!(c, '\u{0600}'..='\u{06FF}') {
        let apart = icu_normalizer::DecomposingNormalizerBorrowed::new_nfd();
        for (part, letter) in parts.iter_mut().zip(apart.normalize_iter(std::iter::once(c))) {
            *part = Some(letter);
        }
    }
    parts.into_iter().flatten()
}

/// An accent written after its letter, as a character of its own.
fn is_accent(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{036F}')
}

/// The part of `words` around the first match of `wanted` (already folded), on one line;
/// `None` when it does not match.
pub fn search_snippet(words: &str, wanted: &str) -> Option<String> {
    const AROUND: usize = 40;
    if wanted.is_empty() {
        return None;
    }
    // Search the normalized string once. Only hits need mapping back to the original spelling.
    let folded = fold_for_search(words);
    let at = folded.find(wanted)?;
    let mut positions = folded_chars(words).skip(folded[..at].chars().count()).take(wanted.chars().count());
    let start_char = positions.next()?.1;
    let end_char = positions.last().map_or(start_char, |(_, i)| i) + 1;
    let from = start_char.saturating_sub(AROUND);
    let mut chars = words.chars().skip(from);
    let window: String = chars.by_ref().take(end_char + AROUND - from).collect();
    let mut snippet = window.split_whitespace().collect::<Vec<_>>().join(" ");
    if from > 0 {
        snippet.insert(0, '…');
    }
    if chars.next().is_some() {
        snippet.push('…');
    }
    Some(snippet)
}

/// `words` cut where `wanted` (already folded) matches, each part with whether it is a match,
/// in the words' own spelling: how the search inside a chat lights what it found.
pub fn mark_matches(words: &str, wanted: &str) -> Vec<(String, bool)> {
    let folded: Vec<(char, usize)> = folded_chars(words).collect();
    let wanted: Vec<char> = wanted.chars().collect();
    let chars: Vec<char> = words.chars().collect();
    let mut parts = Vec::new();
    let mut done = 0; // chars of `words` already in `parts`
    let mut i = 0;
    while !wanted.is_empty() && i + wanted.len() <= folded.len() {
        if folded[i..i + wanted.len()].iter().map(|(c, _)| *c).eq(wanted.iter().copied()) {
            let start = folded[i].1.max(done);
            let end = folded[i + wanted.len() - 1].1 + 1;
            if start > done {
                parts.push((chars[done..start].iter().collect(), false));
            }
            // Vowel marks and accents right after the last letter belong to it.
            let end = (end..chars.len())
                .find(|&k| !matches!(chars[k], '\u{064B}'..='\u{065F}' | '\u{0670}') && !is_accent(chars[k]))
                .unwrap_or(chars.len());
            parts.push((chars[start..end].iter().collect(), true));
            done = end;
            i += wanted.len();
            while i < folded.len() && folded[i].1 < done {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    if done < chars.len() || parts.is_empty() {
        parts.push((chars[done..].iter().collect(), false));
    }
    parts
}

/// How many devices Android's share sheet is offered ([`AppState::share_targets`]): it shows
/// about four of an app's in its top row.
pub const SHARE_TARGETS: usize = 4;

/// The longest name a device can be given here, as for this device's own.
const DEVICE_NAME_MAX: usize = 64;

/// One send or receive: a message in the chat with the other device.
pub struct Transfer {
    pub id: u64,
    pub direction: TransferDirection,
    /// The other device's fingerprint: the chat this transfer belongs to.
    pub peer: String,
    pub files: Vec<TransferFile>,
    /// Files the receiver chose not to take (sends), or that were not taken (receives).
    pub skipped: usize,
    pub status: TransferStatus,
    /// Why it failed, in the user's language.
    pub error: Option<String>,
    /// The receiver asked for a PIN.
    pub pin_required: bool,
    /// The PIN to send with the next try. Kept in memory only, until the send is done or the
    /// receiver refuses it, so that a broken send can go on by itself.
    pub pin: Option<String>,
    /// The receiver refused the last PIN: the window that asks again says so.
    pub pin_wrong: bool,
    /// The receiver asked for a PIN and its window is open or comes next: the other sends to
    /// that device wait for it ([`AppState::waits_for_pin`]).
    pub pin_holds: bool,
    /// When it was created, in seconds since 1970 (shown as a clock time).
    pub created: u64,
    /// When its first bytes moved, and when its last file finished.
    pub started: Option<Instant>,
    pub finished: Option<Instant>,
    /// Average speed of a transfer loaded from the history, in bytes per second.
    pub stored_speed: Option<u64>,
    /// Bytes of a send that were already on the receiver when this try began: files that
    /// arrived on an earlier try, and what it kept of a file whose transfer broke.
    pub carried: u64,
    /// Files that came and are being moved to the gallery or the folder for their type: the
    /// transfer is done once they are there.
    pub putting_away: usize,
    /// A received transfer's server session.
    pub session_id: Option<String>,
    /// What a send sends, kept for another try.
    pub sources: Vec<QueuedFile>,
    pub cancel: Option<Arc<AtomicBool>>,
    /// How to answer a request waiting here.
    pub answer: Option<oneshot::Sender<IncomingSessionDecision>>,
    /// Received from a device that claimed a favorite's fingerprint without the certificate
    /// that proves it: shown as not verified, not as the favorite.
    pub unverified: bool,
    /// Sent by a device whose certificate proved its fingerprint. Only such a device's texts
    /// are taken and copied without asking: anyone can claim a fingerprint. Not kept in the
    /// history.
    pub proven: bool,
    /// The free space the receiving end reported: this device's when a request here did not
    /// fit, the other device's when a send there did not. Not kept in the history.
    pub room: Option<u64>,
    /// Files of a send left out here because the receiver had no room for them.
    pub dropped: usize,
    /// A request here taken into a folder picked for it alone (not the one in Settings), with
    /// the room the request first reported for the usual folder.
    pub save_to: Option<(crate::savefolder::Picked, Option<u64>)>,
    /// Files of it that were on this device before it, by id, and where. While a request waits
    /// they start left out; in a transfer taken without asking they were not kept again.
    pub here: HashMap<String, PathBuf>,
    /// How many of its files were not taken because they were here (not kept in the history).
    pub already: usize,
    /// When its progress was last put on screen (see [`Transfer::progress_due`]).
    pub shown_at: Option<Instant>,
    /// A received text on its way to the clipboard (see [`AppState::copies_texts`]).
    pub clip: Clip,
    /// A send whose receiver keeps what arrived when a transfer breaks (GlideSend).
    pub resumable: bool,
    /// When a send to such a receiver broke on the network: it goes on by itself once the device
    /// can be reached again ([`crate::actions::resume_broken_sends`]).
    pub broke_at: Option<Instant>,
    /// How many times it went on by itself since it last broke while the user was watching.
    pub auto_tries: u32,
    /// Files of this try that could not be read here: they stay in the message, for Retry.
    pub unread: HashSet<String>,
    /// Finds its files by id (see [`Transfer::file_mut`]).
    pub index: FileIndex,
    /// Its photos go as smaller copies ([`crate::smaller`]), made when it starts; cleared then.
    pub smaller_photos: bool,
}

/// Where each file of a transfer is, so that an event about one does not look through them all:
/// for 40,000 files that kept the screen's thread busy for half a minute.
#[derive(Debug, Default)]
pub struct FileIndex {
    at: HashMap<String, usize>,
    /// How many files the transfer had when `at` was made.
    indexed: usize,
    /// The files before this one have all finished, among `counted` files.
    done: usize,
    counted: usize,
}

/// Where a received text is on its way to the clipboard, for a device whose texts are copied
/// as they arrive. Not kept in the history: the clipboard has moved on by then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Clip {
    #[default]
    None,
    Waiting,
    Copying,
    Copied,
    Failed,
}

/// One thing of a message that forwarding sends on to another device (see
/// [`AppState::forwardable`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ForwardItem {
    /// A text, sent as a text again.
    Text(String),
    /// A file this device sent, from where it was sent (while the app still holds it open).
    Sent(QueuedFile),
    /// A file this device sent, opened again where it was picked (after the app started again),
    /// by its name in the message (with its folders).
    Kept { origin: String, name: String },
    /// A file saved here, by where it was saved and its name in the message (with its folders).
    Saved { path: PathBuf, name: String },
}

/// One file or text of the messages picked in a chat, as the Forward and Delete sheets list it.
#[derive(Debug, Clone, PartialEq)]
pub struct PickedPart {
    /// The message it is in.
    pub message: u64,
    /// Its name with the folders it came in, or the text itself.
    pub name: String,
    pub size: u64,
    /// Its message went through: only then can it be forwarded.
    pub done: bool,
    pub kind: PartKind,
}

/// Where a picked part is, for what can be done with it.
#[derive(Debug, Clone, PartialEq)]
pub enum PartKind {
    /// A text: it goes again as it is.
    Text,
    /// A file this device sent; `held` while the app still has it open to send again.
    Sent { held: bool },
    /// A file this device sent, to be opened again where it was picked (`origin`, see
    /// [`TransferFile::origin`]), `depth` folders down in what was picked.
    Kept { origin: String, depth: usize },
    /// A file saved here, with how many folders above it its transfer made; `whole` once all
    /// of it arrived (a part kept to go on with is deleted with its message, never sent on).
    Saved { path: PathBuf, depth: usize, whole: bool },
    /// A file that did not arrive here.
    NotHere,
}

/// What is picked in a chat to forward or delete together.
#[derive(Debug, Clone, PartialEq)]
pub enum Picks {
    /// Whole messages, picked in the chat.
    Messages(Vec<u64>),
    /// Single files, picked on its Media and files page: the message each came in, and its id there.
    Files(Vec<(u64, String)>),
}

/// How much of one message is picked.
#[derive(Debug, Clone, PartialEq)]
pub enum Taken<'a> {
    Whole,
    Files(HashSet<&'a str>),
}

impl Picks {
    pub fn len(&self) -> usize {
        match self {
            Self::Messages(ids) => ids.len(),
            Self::Files(files) => files.len(),
        }
    }

    /// What is picked of the message `id`; `None` for nothing.
    pub fn of(&self, id: u64) -> Option<Taken<'_>> {
        match self {
            Self::Messages(ids) => ids.contains(&id).then_some(Taken::Whole),
            Self::Files(files) => {
                let files: HashSet<&str> =
                    files.iter().filter(|(message, _)| *message == id).map(|(_, f)| f.as_str()).collect();
                (!files.is_empty()).then_some(Taken::Files(files))
            }
        }
    }
}

impl Taken<'_> {
    pub fn has(&self, file: &str) -> bool {
        match self {
            Self::Whole => true,
            Self::Files(files) => files.contains(file),
        }
    }
}

impl PickedPart {
    /// Whether forwarding sends it, as far as the message knows (a saved file may be gone since).
    pub fn can_go(&self) -> bool {
        self.done
            && matches!(
                self.kind,
                PartKind::Text
                    | PartKind::Sent { held: true }
                    | PartKind::Kept { .. }
                    | PartKind::Saved { whole: true, .. }
            )
    }
}

/// A text on its way to the clipboard: one that came with its request, or one sent as a file
/// (longer than a request carries), read from where it was saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipJob {
    Text(String),
    File(PathBuf),
}

/// How often a device's claims to a new address are checked at most (see [`AppState::claim`]).
pub const PROOF_EVERY: Duration = Duration::from_secs(15);
/// Claims waiting to be checked at most: a flood of them asks no more.
pub const MAX_PROOFS_WAITING: usize = 16;
/// Devices listed at once on their own word at most. Anyone on the network can announce any
/// number of made-up ones, and each is asked again and again whether it is still there.
pub const MAX_CLAIMED_PEERS: usize = 256;
/// Seconds after a network scan before coming back to the app starts another.
pub const RETURN_SCAN_AFTER: u64 = 60;

/// What a long text sent as a file is called (as GlideSend sends a message too long to ride in
/// its request).
pub const LONG_TEXT_NAME: &str = "message.txt";

/// The longest sent text, in bytes, whose words stay in its message; a longer one stays there as
/// a file. The history holds them all, and is written again with each message.
const KEPT_TEXT_MAX: usize = 256 * 1024;

/// The longest text sent as a file that is taken without asking to be copied; a longer one asks.
pub const AUTO_COPY_MAX: u64 = 32 * 1024 * 1024;

/// How often a running transfer's progress is redrawn. The core reports it for every chunk,
/// hundreds of times a second; redrawing each one kept the WebView drawing and its
/// accessibility tree changing without a pause, so TalkBack, Voice Access and UI Automator never
/// saw the chat settle (a dump waits for a quiet second and gave up), and the Cancel button of
/// a running transfer could not be found. The bar's width eases over the same time (main.css).
pub const SHOW_PROGRESS_EVERY: Duration = Duration::from_millis(250);

impl Transfer {
    /// Whether progress reported at `now` should be drawn: at most once per
    /// [`SHOW_PROGRESS_EVERY`]. Marks it drawn when it is.
    pub fn progress_due(&mut self, now: Instant) -> bool {
        if self.shown_at.is_some_and(|at| now.saturating_duration_since(at) < SHOW_PROGRESS_EVERY) {
            return false;
        }
        self.shown_at = Some(now);
        true
    }

    /// Whether an event about one of its files (started, going on, arrived) should be drawn at
    /// `now`: at once when it changed what the transfer is (`before` was its state), like
    /// progress otherwise. A folder of small files starts and finishes hundreds of them a
    /// second, and drawing the message again for each one took five times the processor time.
    pub fn file_event_due(&mut self, before: TransferStatus, now: Instant) -> bool {
        if self.status != before || self.all_finished() {
            self.shown_at = Some(now);
            return true;
        }
        self.progress_due(now)
    }

    /// The file `id`. The index is made again when files came or left.
    pub fn file_mut(&mut self, id: &str) -> Option<&mut TransferFile> {
        let known = self.index.at.get(id).copied();
        let right = known.filter(|&at| self.files.get(at).is_some_and(|f| f.id == id));
        let at = match right {
            Some(at) => at,
            None if known.is_none() && self.index.indexed == self.files.len() => return None,
            None => {
                self.index.at = self.files.iter().enumerate().map(|(at, f)| (f.id.clone(), at)).collect();
                self.index.indexed = self.files.len();
                *self.index.at.get(id)?
            }
        };
        self.files.get_mut(at)
    }

    /// Whether every file has finished. A file that did stays so, so each call goes on from
    /// where the last one stopped.
    pub fn all_finished(&mut self) -> bool {
        if self.index.counted != self.files.len() {
            self.index.counted = self.files.len();
            self.index.done = 0;
        }
        while self.files.get(self.index.done).is_some_and(|f| f.finished) {
            self.index.done += 1;
        }
        self.index.done == self.files.len()
    }

    /// Bytes a request here asks about: its files that have not arrived (a continued transfer
    /// also lists those that came on an earlier try).
    pub fn asked_bytes(&self) -> u64 {
        self.files.iter().filter(|f| !f.finished).map(|f| f.size).sum()
    }

    /// Starts another try of a send and gives the files it sends: only those that have not
    /// arrived. Files that did are not sent twice, and a GlideSend receiver continues a file
    /// whose transfer broke from where it stopped (`UploadProgressEvent::FileResumed`).
    pub fn begin_try(&mut self) -> Vec<QueuedFile> {
        self.unread.clear();
        for f in &mut self.files {
            if !f.finished {
                f.transferred = 0;
            }
        }
        self.carried = self.files.iter().filter(|f| f.finished).map(|f| f.size).sum();
        // Files the receiver declined left the message, and are not sent again either.
        let left: HashSet<&str> = self.files.iter().filter(|f| !f.finished).map(|f| f.id.as_str()).collect();
        self.sources.iter().filter(|q| left.contains(q.id.as_str())).cloned().collect()
    }

    /// Sets the files a received transfer gets in its session: `files`, and those that had
    /// arrived on an earlier try of it, which count as there already (`carried`). The files
    /// keep their places in the message; one that is not in `files` stays only if it had
    /// arrived, and a file new to it goes last.
    pub fn take_files(&mut self, files: Vec<TransferFile>) {
        let mut sent: Vec<Option<TransferFile>> = files.into_iter().map(Some).collect();
        let mut merged = Vec::new();
        for old in std::mem::take(&mut self.files) {
            match sent.iter_mut().find(|f| f.as_ref().is_some_and(|f| f.id == old.id)) {
                Some(new) => merged.extend(new.take()),
                None if old.finished => merged.push(old),
                None => {}
            }
        }
        merged.extend(sent.into_iter().flatten());
        self.files = merged;
        self.index = FileIndex::default();
        self.carried = self.files.iter().filter(|f| f.finished).map(|f| f.size).sum();
    }

    /// Follows a running send. Events that arrive after it ended change nothing.
    pub fn apply_upload_event(&mut self, event: UploadProgressEvent, now: Instant) {
        // Waiting for its next try: this is still about the one that was cancelled.
        if !self.status.is_active() || self.status == TransferStatus::Queued {
            return;
        }
        match event {
            UploadProgressEvent::SizesChanged(sizes) => {
                for (id, size) in sizes {
                    if let Some(f) = self.file_mut(&id) {
                        f.size = size;
                    }
                }
            }
            UploadProgressEvent::FilesUnread(ids) => self.unread.extend(ids),
            UploadProgressEvent::FileStarted { file_id, total_bytes, .. } => {
                self.status = TransferStatus::Running;
                self.started.get_or_insert(now);
                if let Some(f) = self.file_mut(&file_id) {
                    f.size = total_bytes;
                }
            }
            UploadProgressEvent::FileResumed { file_id, from_bytes } => {
                if let Some(f) = self.file_mut(&file_id) {
                    f.transferred = from_bytes;
                    self.carried += from_bytes;
                }
            }
            UploadProgressEvent::FileProgress { file_id, sent_bytes, total_bytes } => {
                if let Some(f) = self.file_mut(&file_id) {
                    // Parts of one file report from several connections: keep the largest.
                    f.transferred = f.transferred.max(sent_bytes);
                    f.size = total_bytes;
                }
            }
            UploadProgressEvent::ReceiverAccepted { file_ids, resumable } => {
                self.resumable = resumable;
                // The receiver took only some files: the others leave this send. Files that
                // arrived on an earlier try were not asked about again and stay, and so do
                // those that could not be read here.
                let before = self.files.len();
                let taken: HashSet<String> = file_ids.into_iter().collect();
                self.files.retain(|f| f.finished || taken.contains(&f.id) || self.unread.contains(&f.id));
                self.skipped += before - self.files.len();
                let kept: HashSet<&str> = self.files.iter().map(|f| f.id.as_str()).collect();
                self.sources.retain(|q| kept.contains(q.id.as_str()));
            }
            UploadProgressEvent::FileFinished { file_id } => {
                if let Some(f) = self.file_mut(&file_id) {
                    f.transferred = f.size;
                    f.finished = true;
                }
                if self.all_finished() {
                    self.finished = Some(now);
                }
            }
            _ => {}
        }
    }

    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(|f| f.size).sum()
    }

    pub fn moved_bytes(&self) -> u64 {
        self.files.iter().map(|f| if f.finished { f.size } else { f.transferred.min(f.size) }).sum()
    }

    pub fn finished_files(&self) -> usize {
        self.files.iter().filter(|f| f.finished).count()
    }

    /// How long its bytes have been moving: up to `now` while it runs, up to its last file once
    /// it is over.
    pub fn elapsed(&self, now: Instant) -> Option<Duration> {
        let started = self.started?;
        Some(self.finished.unwrap_or(now).saturating_duration_since(started))
    }

    /// Average speed in bytes per second. While the transfer runs, only after its first 0.2 s
    /// (before then the figure jumps about); once it has ended, however short it was, so that
    /// a fast transfer shows its speed too.
    pub fn speed(&self, now: Instant) -> Option<f64> {
        if let Some(stored) = self.stored_speed {
            return Some(stored as f64);
        }
        let secs = self.elapsed(now)?.as_secs_f64();
        // Only what moved on this try.
        let moved = self.moved_bytes().saturating_sub(self.carried);
        let long_enough = if self.finished.is_some() { secs > 0.0 } else { secs > 0.2 };
        (long_enough && moved > 0).then(|| moved as f64 / secs)
    }

    /// Only text messages, no files.
    pub fn is_text(&self) -> bool {
        !self.files.is_empty() && self.files.iter().all(|f| f.text.is_some())
    }

    /// A LocalSend message: one text whose content came with the request, so accepting it
    /// uploads nothing.
    pub fn is_message(&self) -> bool {
        self.files.len() == 1 && self.is_text()
    }

    /// What forwarding what is `taken` of it sends on. A whole message goes once it went through;
    /// a file picked on its own, once that file did.
    pub fn forwardable(&self, taken: &Taken<'_>) -> Vec<ForwardItem> {
        if *taken == Taken::Whole && self.status != TransferStatus::Done {
            return Vec::new();
        }
        let goes = |f: &&TransferFile| taken.has(&f.id) && (*taken == Taken::Whole || f.finished);
        if self.is_text() {
            return self
                .files
                .iter()
                .filter(goes)
                .filter_map(|f| f.text.clone())
                .map(ForwardItem::Text)
                .collect();
        }
        match self.direction {
            // Each forward is a file of its own to the server, with a new id.
            TransferDirection::Sending if !self.sources.is_empty() => {
                let left: HashSet<&str> =
                    self.files.iter().filter(|f| !goes(f)).map(|f| f.id.as_str()).collect();
                self.sources
                    .iter()
                    .filter(|q| taken.has(&q.id) && !left.contains(q.id.as_str()))
                    .map(|q| ForwardItem::Sent(q.again()))
                    .collect()
            }
            // After the app started again: opened where each was picked, those that can be.
            TransferDirection::Sending => self
                .files
                .iter()
                .filter(goes)
                .filter_map(|f| Some(ForwardItem::Kept { origin: f.origin.clone()?, name: f.name.clone() }))
                .collect(),
            TransferDirection::Receiving => self
                .files
                .iter()
                .filter(goes)
                .filter(|f| f.finished)
                .filter_map(|f| {
                    let path = f.saved_path.clone()?;
                    Some(ForwardItem::Saved { path, name: f.name.clone() })
                })
                .collect(),
        }
    }

    /// Whether it can be sent again: from what it was sent from, or, after the app started
    /// again, from the texts it holds and the places its files were picked in
    /// ([`crate::actions::send_again`]). While a cancelled try still winds down, the new one waits
    /// for that to end ([`AppState::next_send`]).
    pub fn can_go_again(&self) -> bool {
        self.direction == TransferDirection::Sending
            && matches!(
                self.status,
                TransferStatus::Failed | TransferStatus::Cancelled | TransferStatus::Declined
            )
            && (!self.sources.is_empty()
                || self.files.iter().any(|f| !f.finished && (f.text.is_some() || f.origin.is_some())))
    }

    /// Whether it can be forwarded (see [`Self::forwardable`]).
    pub fn can_forward(&self) -> bool {
        self.status == TransferStatus::Done
            && if self.is_text() {
                true
            } else if self.direction == TransferDirection::Sending {
                !self.sources.is_empty() || self.files.iter().any(|f| f.origin.is_some())
            } else {
                self.files.iter().any(|f| f.finished && f.saved_path.is_some())
            }
    }

    /// A text too long to ride in its request, sent as one file of its own.
    pub fn is_long_text(&self) -> bool {
        self.files.len() == 1 && self.files[0].text.is_none() && self.files[0].name == LONG_TEXT_NAME
    }

    /// The text of a message (see [`Self::is_message`]).
    pub fn message_text(&self) -> Option<&str> {
        if self.is_message() {
            self.files[0].text.as_deref()
        } else {
            None
        }
    }

    /// Ends a request whose files were all here: each shows the one that is here.
    pub fn show_what_is_here(&mut self, now: Instant) {
        for f in self.files.iter_mut().filter(|f| !f.finished) {
            f.saved_path = self.here.get(&f.id).cloned();
            self.already += 1;
        }
        self.arrived(now);
    }

    /// Marks every file here and the transfer as arrived.
    pub fn arrived(&mut self, now: Instant) {
        for f in &mut self.files {
            f.transferred = f.size;
            f.finished = true;
        }
        self.started.get_or_insert(now);
        self.finished = Some(now);
        self.status = TransferStatus::Done;
    }
}

/// What [`AppState::saved_copies`] found, by name and size.
#[derive(Default)]
pub struct SavedCopies(HashMap<(String, u64), PathBuf>);

impl SavedCopies {
    pub fn find(&self, name: &str, size: u64) -> Option<String> {
        self.0.get(&(last_part(name).to_owned(), size)).map(|path| path.to_string_lossy().into_owned())
    }
}

/// The name of a file without the folders it came in.
fn last_part(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().unwrap_or(name)
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

pub fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// A line in a chat about the direct (Fast Mode) link with that device: it connected, or the
/// link ended. Kept with the chat's history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkEvent {
    /// The other device's fingerprint: the chat this line belongs to.
    pub peer: String,
    pub connected: bool,
    /// This device showed the code (it opened the network); otherwise it scanned the other's.
    pub hosted: bool,
    /// When, in seconds since 1970.
    pub created: u64,
}

/// A line in a chat about the device itself: it came on the network (or was first found since
/// GlideSend started), or it stopped answering. Kept with the chat's history. Lines about this
/// device ("You joined", "You left") have no `peer`: they show in every chat.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresenceEvent {
    /// The device's fingerprint: the chat this line belongs to. Empty for this device.
    pub peer: String,
    /// It joined; otherwise it left.
    pub online: bool,
    /// When, in seconds since 1970.
    pub created: u64,
}

impl PresenceEvent {
    /// A line about this device.
    pub fn is_mine(&self) -> bool {
        self.peer.is_empty()
    }
}

/// How many "You joined"/"You left" lines are kept.
const MY_PRESENCE_KEPT: usize = 200;

/// How many presence lines are kept while GlideSend runs: a device that keeps dropping off the
/// Wi-Fi does not grow the list without end (the history keeps [`HISTORY_LIMIT`]).
const PRESENCE_KEPT: usize = 4 * HISTORY_LIMIT;

pub struct AppState {
    pub tab: ActiveTab,
    /// The language shown, worked out from `lang_choice` and `system_lang`.
    pub lang: UiLang,
    pub lang_choice: LangChoice,
    /// The device's language tag, where the platform reports it.
    pub system_lang: Option<String>,
    pub theme: UiTheme,
    pub accent: UiAccent,
    /// The system dark mode where the platform reports it (Android); `None` leaves the
    /// "System" theme to the WebView's `prefers-color-scheme`.
    pub system_dark: Option<bool>,
    /// The first moment after the app opens, while what is on screen shows without entrance
    /// animations.
    pub opening: bool,
    pub config_dir: PathBuf,
    pub self_info: RegisterDto,
    /// The device's own name ([`crate::platform::own_name`]): the alias when none is typed.
    pub own_name: String,
    pub tls_identity: Option<TlsIdentity>,
    pub local_ips: Vec<String>,
    /// Where received files go now: the folder picked in Settings → Save to, else the default.
    pub destination_dir: PathBuf,
    /// The folder picked in Settings → Save to; `None` for the default.
    pub save_folder: Option<crate::savefolder::Picked>,
    /// The picked folder while it cannot be used (its drive is unplugged): files go to the default
    /// meanwhile, and back to it once it is there again.
    pub save_folder_away: Option<crate::savefolder::Picked>,
    /// Android: folders picked before that still hold files of the chats, opened through them.
    pub earlier_folders: Vec<crate::savefolder::Picked>,
    /// Where received files go when no folder is picked (the Downloads folder).
    pub default_destination: PathBuf,
    pub receive_pin: Option<String>,
    pub quick_save: QuickSave,
    /// What tapping a device does with the files chosen first.
    pub send_mode: SendMode,
    /// Android: received photos and videos go to the gallery.
    pub save_to_gallery: bool,
    /// Computers: received photos, videos, music and documents go to the system folder for
    /// their type (`platform::sort_by_type`).
    pub sort_by_type: bool,
    /// Settings → Send → Smaller photos: photos go as smaller JPEGs ([`crate::smaller`]).
    pub smaller_photos: bool,
    /// Computers: the device the send shortcut sends what was copied to ([`crate::shortcut`]);
    /// `None` while it is off.
    pub shortcut_peer: Option<String>,
    /// The page of Settings open, if any (None: the list of pages).
    pub settings_page: Option<SettingsPage>,
    /// How often Settings went back to its list from the menu: a new count draws it afresh.
    pub settings_restarts: u32,
    /// Whether finished transfers are kept between runs (LocalSend's "Save to history").
    pub keep_history: bool,
    /// "Receive via link": browsers on the network can send files from a page.
    pub receive_link: bool,
    /// Whether what arrives while the app is not in front comes as a notification.
    pub notifications: bool,
    /// How much a notification tells.
    pub note_style: crate::notice::NoteStyle,
    /// Notifications pop up on screen with a sound; off, they go quietly to the list.
    pub note_popup: bool,
    /// Notifications waiting to go out (see [`AppState::alert_request`]); never kept.
    pub alerts: Vec<crate::notice::Alert>,
    /// Texts typed under a notification's Reply and not delivered yet, by transfer; never kept.
    pub replies: HashSet<u64>,
    /// The "What's new" window, while it is open.
    pub whats_new: Option<crate::whatsnew::WhatsNew>,
    /// The battery log's window is open.
    pub battery_open: bool,
    /// The diagnostic log's window is open (see `diag.rs`).
    pub diag_open: bool,
    /// The walkthrough of the main screen, at this stop (counted among those on screen); shown
    /// once on the first start (pref `tour_seen`), and again from Settings › Other.
    pub tour: Option<usize>,
    /// These survive switching tabs. Dropping Settings must not stop the transfer.
    pub update_schedule: crate::update::Schedule,
    /// When GitHub last answered a check for an update ([`crate::update::last_check`]).
    pub update_checked: Option<u64>,
    pub update_control: Option<tokio::sync::oneshot::Sender<crate::update::transfer::Control>>,
    pub update: Option<crate::update::View>,
    /// The last check the user asked for did not reach GitHub, and `update` kept what it had.
    pub update_unanswered: bool,
    /// Settings › Advanced shows the developer options (the extra logs); off unless the user
    /// turned it on (pref `developer`).
    pub developer: bool,
    /// The last run ended in a crash: the line that tells of it, until the user has seen the offer
    /// to look at the log.
    pub crash_note: Option<String>,
    /// Devices marked with the heart, with their last known address, by fingerprint.
    pub favorites: HashMap<String, PeerDevice>,
    /// Chats pinned to the top of the list, the latest pinned first (saved as pref `pinned`).
    pub pinned: Vec<String>,
    /// Devices whose transfers are received without asking, whatever Quick Save says (set in
    /// their chat's menu), by fingerprint. Only a sender whose certificate proves it counts.
    pub trusted: HashSet<String>,
    /// The user's own names for other devices, by fingerprint. Only this device shows them, always
    /// with the device's own name near: a name must not hide who is there.
    pub device_names: HashMap<String, String>,
    /// Folders picked for what single devices send, by fingerprint.
    pub device_folders: HashMap<String, crate::savefolder::Picked>,
    /// Those of them that cannot be used now: the files go to the usual folder meanwhile.
    pub device_folders_away: HashSet<String>,
    /// The devices whose texts go to the clipboard as they arrive (each chat's menu).
    pub auto_copy: HashSet<String>,
    /// The devices that text copied here goes to, as a message, while they are on the network
    /// (each chat's menu, Sync clipboard). Off for every device until turned on.
    pub clip_sync: HashSet<String>,
    /// The devices of `clip_sync` whose texts are copied only because syncing turned that on:
    /// turning syncing off turns it off again.
    pub copied_by_sync: HashSet<String>,
    pub tuning: TransferTuningConfig,
    /// Devices found on the network now, by fingerprint.
    pub peers: HashMap<String, PeerDevice>,
    /// When each device in `peers` last announced itself or answered, by fingerprint. A device
    /// that stays quiet is asked whether it is still there, and leaves `peers` when it is not.
    pub heard: HashMap<String, Instant>,
    /// Every device sent to or received from, with its last known address, by fingerprint.
    pub contacts: HashMap<String, PeerDevice>,
    /// Devices that have proven their fingerprint with their certificate at least once: a
    /// later request that claims one of them without proof is shown as not verified. Devices
    /// that never prove it (apps that send without a certificate) are not marked.
    pub proven_once: HashSet<String>,
    /// Claims (an announcement, a registration, a plain-HTTP answer) that would move or change
    /// a device known by its certificate: each is asked, over a connection pinned to that
    /// certificate, before it is believed (see [`AppState::claim`]).
    pub to_prove: Vec<PeerDevice>,
    /// When a proof was last asked for each device, so a flood of claims asks rarely.
    pub proof_asked: HashMap<String, Instant>,
    /// Files chosen before a device (shared from another app, or for a link share).
    pub queue: Vec<QueuedFile>,
    /// What each chat's message field holds besides its words: pictures and files pasted or
    /// picked there, sent together, with the words as their caption, when Send is pressed.
    /// Kept per chat while the app runs, by the other device's key.
    pub drafts: HashMap<String, Vec<QueuedFile>>,
    pub web_share_active: bool,
    /// All transfers, oldest first.
    pub transfers: Vec<Transfer>,
    pub next_transfer_id: u64,
    /// The device whose chat is open (it is on screen only on the Devices tab, see
    /// [`AppState::chat_on_screen`]).
    pub open_chat: Option<String>,
    /// The message a search result opened its chat on: the chat scrolls to it once.
    pub focus_message: Option<u64>,
    /// The words that result was found by, lit in that message; empty for none.
    pub focus_words: String,
    /// The chat that opened the Android picker: what it picks goes there.
    pub pick_target: Option<String>,
    /// The send that waits for the user to type the receiver's PIN.
    pub pin_for: Option<u64>,
    /// The sends to other devices that ask for a PIN while that window is open: their turn
    /// comes after it.
    pub pin_next: Vec<u64>,
    /// Why receiving is off (for example the port could not be opened).
    pub server_error: Option<String>,
    /// Why multicast discovery is off; the network scan still finds devices.
    pub discovery_error: Option<String>,
    pub status_banner: Option<String>,
    /// The chat a message in `status_banner` is about, with that message: a tap anywhere on it
    /// opens the chat. Kept with its text, so a later message that sets only `status_banner`
    /// is not taken for it.
    pub status_chat: Option<(String, String)>,
    /// True while a network scan is running.
    pub scanning: bool,
    /// Another scan was asked for while one ran (the network changed meanwhile): it runs next.
    pub rescan_wanted: bool,
    /// When the last network scan started (Unix time, which goes on while a phone sleeps), 0
    /// before the first.
    pub scanned_at: u64,
    /// Fast Mode, the phone's own Wi-Fi network (Android).
    pub fast_mode: FastMode,
    /// Joining another phone's Fast Mode network (its code was scanned here).
    pub fast_join: FastJoin,
    /// The Receive switch: off, other devices neither see nor reach this one (saves battery).
    pub receiving: bool,
    /// A device that just joined the Fast Mode network this phone opened (it scanned the code):
    /// the Devices page closes the code and opens its chat, as SHAREit does.
    pub guest_arrived: Option<String>,
    /// The devices that have joined the Fast Mode network open now (its name, then theirs). Each
    /// opens its chat once: a device on the home Wi-Fi too announces itself from both networks.
    pub fast_guests: (String, HashSet<String>),
    /// The devices linked to this one by Fast Mode now, and whether this one showed the code.
    pub fast_links: Vec<(String, bool)>,
    /// Where else a device kept at its Fast Mode address was found (the home Wi-Fi both are on
    /// too), by its key: it is reached there once that address no longer answers.
    pub fast_spares: HashMap<String, PeerDevice>,
    /// Connected and Disconnected lines of the chats, oldest first.
    pub link_events: Vec<LinkEvent>,
    /// Joined and Left lines of the chats, oldest first.
    pub presence_events: Vec<PresenceEvent>,
    /// When this device became visible to others (its Receive switch on and its server
    /// running) and when it stopped being: "You joined" and "You left" in every chat.
    pub my_presence: Vec<PresenceEvent>,
    /// Whether this device is visible to others now, once it has been told this run.
    me_online: Option<bool>,
    /// Leaving a chat ends its Fast Mode link; during a transfer the chat asks first.
    pub leave_asked: bool,
    pub server_handle: Option<GlideSendServer>,
}

/// How many sent files finished sends keep open to forward (see [`AppState::hold_sent`]).
const HELD_SENT_FILES: usize = 300;

impl AppState {
    /// What "Share via link" shares: the files chosen, while it is on.
    pub fn link_files(&self) -> Vec<QueuedFile> {
        if self.web_share_active {
            self.queue.clone()
        } else {
            Vec::new()
        }
    }

    /// Whether files move now, to or from devices or to a browser: Fast Mode's network stays.
    pub fn files_moving(&self) -> bool {
        self.transfers.iter().any(|t| t.status.is_active())
            || self.server_handle.as_ref().is_some_and(|server| server.active_downloads() > 0)
    }

    /// Shows the language that `lang_choice` and `system_lang` call for.
    pub fn refresh_lang(&mut self) {
        self.lang = self.lang_choice.resolve(self.system_lang.as_deref());
    }

    pub fn new(
        config_dir: PathBuf,
        self_info: RegisterDto,
        local_ips: Vec<String>,
        destination_dir: PathBuf,
    ) -> Self {
        Self {
            tab: ActiveTab::Devices,
            lang: UiLang::En,
            lang_choice: LangChoice::System,
            system_lang: None,
            theme: UiTheme::System,
            accent: UiAccent::Indigo,
            system_dark: None,
            opening: true,
            update_schedule: crate::update::Schedule::load(&config_dir),
            update_checked: crate::update::last_check(&config_dir),
            update_unanswered: false,
            update_control: None,
            config_dir,
            own_name: self_info.alias.clone(),
            self_info,
            tls_identity: None,
            local_ips,
            default_destination: destination_dir.clone(),
            destination_dir,
            save_folder: None,
            save_folder_away: None,
            earlier_folders: Vec::new(),
            receive_pin: None,
            quick_save: QuickSave::Off,
            send_mode: SendMode::Single,
            save_to_gallery: true,
            sort_by_type: false,
            smaller_photos: false,
            shortcut_peer: None,
            settings_page: None,
            settings_restarts: 0,
            keep_history: true,
            receive_link: false,
            notifications: true,
            note_style: crate::notice::NoteStyle::Detailed,
            note_popup: true,
            alerts: Vec::new(),
            replies: HashSet::new(),
            whats_new: None,
            battery_open: false,
            diag_open: false,
            tour: None,
            update: None,
            developer: false,
            crash_note: None,
            favorites: HashMap::new(),
            pinned: Vec::new(),
            trusted: HashSet::new(),
            device_names: HashMap::new(),
            device_folders: HashMap::new(),
            device_folders_away: HashSet::new(),
            auto_copy: HashSet::new(),
            clip_sync: HashSet::new(),
            copied_by_sync: HashSet::new(),
            tuning: TransferTuningConfig::default(),
            peers: HashMap::new(),
            heard: HashMap::new(),
            to_prove: Vec::new(),
            proof_asked: HashMap::new(),
            contacts: HashMap::new(),
            proven_once: HashSet::new(),
            queue: Vec::new(),
            drafts: HashMap::new(),
            web_share_active: false,
            transfers: Vec::new(),
            next_transfer_id: 1,
            open_chat: None,
            focus_message: None,
            focus_words: String::new(),
            pick_target: None,
            pin_for: None,
            pin_next: Vec::new(),
            server_error: None,
            discovery_error: None,
            status_banner: None,
            status_chat: None,
            scanning: false,
            rescan_wanted: false,
            scanned_at: 0,
            fast_mode: FastMode::Off,
            fast_join: FastJoin::Off,
            receiving: false,
            guest_arrived: None,
            fast_guests: (String::new(), HashSet::new()),
            fast_links: Vec::new(),
            fast_spares: HashMap::new(),
            link_events: Vec::new(),
            presence_events: Vec::new(),
            my_presence: Vec::new(),
            me_online: None,
            leave_asked: false,
            server_handle: None,
        }
    }

    pub fn is_checksum_enabled(&self) -> bool {
        self.tuning.checksum_mode == ChecksumMode::VerifyIntegrity
    }

    pub fn is_https(&self) -> bool {
        self.self_info.protocol == ProtocolType::Https
    }

    /// Adds a transfer with the other device `peer` and returns its id.
    pub fn add_transfer(
        &mut self,
        direction: TransferDirection,
        peer: String,
        files: Vec<TransferFile>,
        status: TransferStatus,
    ) -> u64 {
        let id = self.next_transfer_id;
        self.next_transfer_id += 1;
        self.transfers.push(Transfer {
            id,
            direction,
            peer,
            files,
            status,
            error: None,
            pin_required: false,
            pin: None,
            pin_wrong: false,
            pin_holds: false,
            created: unix_now(),
            started: None,
            finished: None,
            stored_speed: None,
            carried: 0,
            putting_away: 0,
            session_id: None,
            sources: Vec::new(),
            cancel: None,
            answer: None,
            skipped: 0,
            unverified: false,
            proven: false,
            room: None,
            dropped: 0,
            save_to: None,
            here: HashMap::new(),
            already: 0,
            shown_at: None,
            clip: Clip::None,
            resumable: false,
            broke_at: None,
            auto_tries: 0,
            unread: HashSet::new(),
            index: FileIndex::default(),
            smaller_photos: false,
        });
        id
    }

    pub fn transfer(&self, id: u64) -> Option<&Transfer> {
        self.transfers.iter().find(|t| t.id == id)
    }

    /// `peer` did not answer a send: the sends queued behind it for that device end the same
    /// way, instead of each asking again for two more minutes. Each keeps its Retry. Returns
    /// how many ended.
    pub fn end_queued_sends(&mut self, peer: &str, error: &str) -> usize {
        let mut ended = 0;
        for t in self.transfers.iter_mut().filter(|t| {
            t.peer == peer && t.direction == TransferDirection::Sending && t.status == TransferStatus::Queued
        }) {
            t.status = TransferStatus::Failed;
            t.error = Some(error.to_string());
            ended += 1;
        }
        ended
    }

    /// The receiver of the send `id` wants its PIN: asks for it now, or once the window open for
    /// another device is over. The other sends to that device wait meanwhile.
    pub fn ask_pin(&mut self, id: u64) {
        if let Some(t) = self.transfer_mut(id) {
            t.pin_holds = true;
        }
        match self.pin_for {
            Some(open) if open != id => {
                if !self.pin_next.contains(&id) {
                    self.pin_next.push(id);
                }
            }
            _ => self.pin_for = Some(id),
        }
    }

    /// Whether the sends to `peer` wait for a PIN the user is asked for.
    pub fn waits_for_pin(&self, peer: &str) -> bool {
        self.transfers.iter().any(|t| t.pin_holds && t.peer == peer)
    }

    /// The PIN window is over: the next send that asks for one gets it.
    pub fn next_pin(&mut self) {
        self.pin_for = None;
        while self.pin_for.is_none() && !self.pin_next.is_empty() {
            let id = self.pin_next.remove(0);
            self.pin_for = self.transfer(id).filter(|t| t.pin_required).map(|t| t.id);
        }
    }

    /// The PIN window was closed without one. The sends that waited with it want the same PIN:
    /// they stop too, each with a button to enter it, instead of asking one after the other.
    pub fn close_pin(&mut self) {
        let open = self.pin_for;
        self.next_pin();
        let Some(t) = open.and_then(|id| self.transfer_mut(id)) else {
            return;
        };
        if !std::mem::take(&mut t.pin_holds) {
            return;
        }
        let peer = t.peer.clone();
        // Behind a send that runs, they wait for its PIN, not for this window.
        if self.sending_to(&peer) {
            return;
        }
        for t in self.queued_sends(&peer) {
            t.status = TransferStatus::Failed;
            t.pin_required = true;
        }
    }

    /// The receiver `peer` took `pin`: the sends queued for it go with the same one.
    pub fn share_pin(&mut self, peer: &str, pin: &str) {
        for t in self.queued_sends(peer) {
            t.pin.get_or_insert_with(|| pin.to_string());
        }
    }

    fn queued_sends<'a>(&'a mut self, peer: &'a str) -> impl Iterator<Item = &'a mut Transfer> {
        self.transfers.iter_mut().filter(move |t| {
            t.peer == peer && t.direction == TransferDirection::Sending && t.status == TransferStatus::Queued
        })
    }

    /// Puts the send `id` back in the queue for another try, with `pin` if one was typed, and at
    /// the end of the chat, as a new message would be. False when it cannot go again. While a
    /// try that was cancelled still winds down, it waits for that to end ([`Self::next_send`]).
    pub fn queue_again(&mut self, id: u64, pin: Option<String>) -> bool {
        let typed = pin.is_some();
        let Some(pos) = self.transfers.iter().position(|t| t.id == id) else {
            return false;
        };
        let t = &mut self.transfers[pos];
        t.pin_holds = false;
        if !t.can_go_again() {
            return false;
        }
        t.status = TransferStatus::Queued;
        t.error = None;
        t.broke_at = None;
        t.pin_required = false;
        if typed {
            t.pin = pin;
        }
        t.created = unix_now();
        let peer = t.peer.clone();
        let moved = self.transfers.remove(pos);
        self.transfers.push(moved);
        // The sends that waited for this PIN stay behind it, in the order they were sent.
        if typed {
            let (waiting, rest): (Vec<_>, Vec<_>) =
                std::mem::take(&mut self.transfers).into_iter().partition(|t| {
                    t.id != id
                        && t.peer == peer
                        && t.direction == TransferDirection::Sending
                        && t.status == TransferStatus::Queued
                });
            self.transfers = rest;
            self.transfers.extend(waiting);
        }
        true
    }

    /// The oldest queued send to `peer`, unless another send to it still runs or winds down (a
    /// receiver takes one transfer at a time from each device), or its PIN is being asked for.
    pub fn next_send(&self, peer: &str) -> Option<u64> {
        if self.sending_to(peer) || self.waits_for_pin(peer) {
            return None;
        }
        self.sends_to(peer).find(|t| t.status == TransferStatus::Queued).map(|t| t.id)
    }

    fn sends_to<'a>(&'a self, peer: &'a str) -> impl Iterator<Item = &'a Transfer> {
        self.transfers.iter().filter(move |t| t.peer == peer && t.direction == TransferDirection::Sending)
    }

    /// Whether a send to `peer` runs, or was cancelled and still winds down.
    fn sending_to(&self, peer: &str) -> bool {
        self.sends_to(peer).any(|t| {
            t.cancel.is_some() || matches!(t.status, TransferStatus::Asking | TransferStatus::Running)
        })
    }

    pub fn transfer_mut(&mut self, id: u64) -> Option<&mut Transfer> {
        self.transfers.iter_mut().find(|t| t.id == id)
    }

    /// The received transfer of a server session.
    pub fn received_mut(&mut self, session_id: &str) -> Option<&mut Transfer> {
        self.transfers.iter_mut().rev().find(|t| {
            t.direction == TransferDirection::Receiving && t.session_id.as_deref() == Some(session_id)
        })
    }

    /// Takes a received transfer that stopped back up when its sender goes on with it in the
    /// session `new_session`: the same message in the chat continues, now with `files` (what
    /// the sender sends this time) and the files that had already arrived. Like a retried send,
    /// it moves to the end of the chat. Returns its id, or `None` if that transfer is not here.
    pub fn continue_received(
        &mut self,
        old_session: &str,
        peer: &str,
        new_session: String,
        files: Vec<TransferFile>,
        status: TransferStatus,
    ) -> Option<u64> {
        let pos = self.transfers.iter().rposition(|t| {
            t.direction == TransferDirection::Receiving
                && !t.status.is_active()
                && t.peer == peer
                && t.session_id.as_deref() == Some(old_session)
        })?;
        let mut t = self.transfers.remove(pos);
        t.take_files(files);
        t.session_id = Some(new_session);
        t.status = status;
        t.error = None;
        t.started = None;
        t.finished = None;
        t.stored_speed = None;
        t.created = unix_now();
        let id = t.id;
        self.transfers.push(t);
        Some(id)
    }

    /// Where to reach a device: as found on the network now, else as last seen.
    pub fn device(&self, key: &str) -> Option<&PeerDevice> {
        self.peers.get(key).or_else(|| self.contacts.get(key))
    }

    /// What a search finds in the chats, at most [`SEARCH_HITS`]: devices by name first, then
    /// texts and files by their words or names, the newest first. Case, Arabic letter shapes
    /// (أ إ آ ا, ة ه, ى ي) and vowel marks do not count. Under two letters finds nothing.
    pub fn search(&self, query: &str) -> Vec<SearchHit> {
        let wanted = fold_for_search(query.trim());
        if wanted.chars().count() < 2 {
            return Vec::new();
        }
        let mut hits = Vec::new();
        let mut devices: Vec<(&String, &PeerDevice)> =
            self.contacts.iter().chain(self.favorites.iter()).chain(self.peers.iter()).collect();
        devices.sort_by(|a, b| {
            self.name_of(a.1).to_lowercase().cmp(&self.name_of(b.1).to_lowercase()).then_with(|| a.0.cmp(b.0))
        });
        devices.dedup_by(|a, b| a.0 == b.0);
        let mut seen = HashSet::new();
        for (key, device) in devices {
            let name = self.name_of(device);
            if seen.insert(key.as_str())
                && [&name, &device.alias].iter().any(|name| fold_for_search(name).contains(&wanted))
            {
                hits.push(SearchHit {
                    peer: key.clone(),
                    transfer: None,
                    kind: HitKind::Device,
                    label: name,
                    created: 0,
                });
                if hits.len() == SEARCH_HITS {
                    return hits;
                }
            }
        }
        for t in self.transfers.iter().rev() {
            // One row for its files and one for its texts: a folder of photos named alike would
            // otherwise take every row there is.
            let mut has = [false; 2];
            for f in &t.files {
                if hits.len() >= SEARCH_HITS {
                    return hits;
                }
                if has[usize::from(f.text.is_some())] {
                    continue;
                }
                let (kind, words) = match &f.text {
                    Some(text) => (HitKind::Text, text.as_str()),
                    None => (HitKind::File, f.name.as_str()),
                };
                if let Some(label) = search_snippet(words, &wanted) {
                    has[usize::from(f.text.is_some())] = true;
                    hits.push(SearchHit {
                        peer: t.peer.clone(),
                        transfer: Some(t.id),
                        kind,
                        label,
                        created: t.created,
                    });
                }
            }
        }
        hits.truncate(SEARCH_HITS);
        hits
    }

    /// Adds `files` to the chat with `peer`, above its message field ([`AppState::drafts`]).
    /// The same file twice (by where it was opened) is kept once.
    pub fn stage(&mut self, peer: String, files: Vec<QueuedFile>) {
        if files.is_empty() {
            return;
        }
        let draft = self.drafts.entry(peer).or_default();
        for file in files {
            let twin = file.origin.is_some() && draft.iter().any(|d| d.origin == file.origin);
            if !twin {
                draft.push(file);
            }
        }
    }

    /// Takes the file `id` back out of the chat's draft.
    pub fn unstage(&mut self, peer: &str, id: &str) {
        if let Some(draft) = self.drafts.get_mut(peer) {
            draft.retain(|f| f.id != id);
            if draft.is_empty() {
                self.drafts.remove(peer);
            }
        }
    }

    /// GlideSend's own copies (voice messages, pasted pictures, photos made smaller) that a message,
    /// a draft or the queue still shows: these are never cleared away.
    pub fn own_copies(&self) -> HashSet<PathBuf> {
        let folders = [
            crate::voice::folder(&self.config_dir),
            crate::paste::folder(&self.config_dir),
            crate::smaller::folder(&self.config_dir),
        ];
        let shown = self.transfers.iter().flat_map(|t| {
            let files = t.files.iter().filter_map(|f| f.origin.as_deref());
            files.chain(t.sources.iter().filter_map(|f| f.origin.as_deref()))
        });
        let waiting = self.drafts.values().flatten().chain(&self.queue).filter_map(|f| f.origin.as_deref());
        shown
            .chain(waiting)
            .map(PathBuf::from)
            .filter(|path| path.parent().is_some_and(|dir| folders.iter().any(|f| f == dir)))
            .collect()
    }

    /// The files of the chat with `peer` that arrived or went out whole, the newest first, each
    /// with the message it came in and when: what the chat's Files page shows. Texts are left out.
    pub fn chat_files(&self, peer: &str) -> Vec<(u64, u64, &TransferFile)> {
        self.transfers
            .iter()
            .rev()
            .filter(|t| t.peer == peer && !t.status.is_active())
            .flat_map(|t| {
                t.files.iter().filter(|f| f.text.is_none() && f.finished).map(move |f| (t.id, t.created, f))
            })
            .collect()
    }

    /// The messages in the chat with `peer` whose texts or file names hold `query`, oldest
    /// first, as the chat's own search steps through them. Empty for under two letters.
    pub fn chat_search(&self, peer: &str, query: &str) -> Vec<u64> {
        let wanted = fold_for_search(query.trim());
        if wanted.chars().count() < 2 {
            return Vec::new();
        }
        self.transfers
            .iter()
            .filter(|t| t.peer == peer)
            .filter(|t| {
                t.files
                    .iter()
                    .any(|f| fold_for_search(f.text.as_deref().unwrap_or(&f.name)).contains(&wanted))
            })
            .map(|t| t.id)
            .collect()
    }

    /// The devices offered in Android's share sheet and on the held app icon, key and name, at
    /// most [`SHARE_TARGETS`]: the pinned chats as pinned, then the chats with the newest
    /// messages, then the other favorites by name. Only devices this one knows how to reach.
    pub fn share_targets(&self) -> Vec<(String, String)> {
        let mut latest: HashMap<&str, u64> = HashMap::new();
        for t in &self.transfers {
            let at = latest.entry(t.peer.as_str()).or_insert(0);
            *at = (*at).max(t.created);
        }
        let mut chats: Vec<(&str, u64)> = latest.into_iter().collect();
        chats.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        let mut favorites: Vec<(&str, String)> =
            self.favorites.iter().map(|(k, d)| (k.as_str(), self.name_of(d))).collect();
        favorites.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()).then_with(|| a.0.cmp(b.0)));

        let order = self
            .pinned
            .iter()
            .map(String::as_str)
            .chain(chats.into_iter().map(|(k, _)| k))
            .chain(favorites.into_iter().map(|(k, _)| k));
        let mut targets: Vec<(String, String)> = Vec::new();
        for key in order {
            if targets.len() == SHARE_TARGETS {
                break;
            }
            if key.is_empty() || targets.iter().any(|(k, _)| k == key) {
                continue;
            }
            if let Some(device) = self.device(key).or_else(|| self.favorites.get(key)) {
                targets.push((key.to_string(), self.name_of(device)));
            }
        }
        targets
    }

    /// Says `msg` at the bottom of the window, about the chat with `peer`: a tap opens that chat.
    pub fn say_about(&mut self, peer: &str, msg: String) {
        self.status_chat = Some((msg.clone(), peer.to_string()));
        self.status_banner = Some(msg);
    }

    /// The chat the message shown now is about, if it is about one.
    pub fn status_chat_now(&self) -> Option<&str> {
        let (msg, peer) = self.status_chat.as_ref()?;
        (self.status_banner.as_deref() == Some(msg.as_str())).then_some(peer.as_str())
    }

    /// The name a device goes by here: the one the user gave it, else its own.
    pub fn alias_of(&self, key: &str) -> String {
        self.device_names
            .get(key)
            .cloned()
            .or_else(|| self.device(key).map(|d| d.alias.clone()))
            .unwrap_or_else(|| "?".to_string())
    }

    /// As [`Self::alias_of`], for a device at hand.
    pub fn name_of(&self, device: &PeerDevice) -> String {
        self.device_names.get(&device.fingerprint).unwrap_or(&device.alias).clone()
    }

    /// The device's own name, when it goes by another one here.
    pub fn own_name_of(&self, key: &str) -> Option<String> {
        let given = self.device_names.get(key)?;
        self.device(key).map(|d| d.alias.clone()).filter(|own| own != given)
    }

    /// Gives a device a name of the user's own. Empty, or the device's own name, goes back to that.
    pub fn name_device(&mut self, key: &str, typed: &str) {
        let name: String = typed.trim().chars().take(DEVICE_NAME_MAX).collect();
        if name.is_empty() || self.device(key).is_some_and(|d| d.alias == name) {
            self.device_names.remove(key);
        } else {
            self.device_names.insert(key.to_string(), name);
        }
    }

    /// The folder picked for what `t`'s device sends, when `t` goes there: only a device whose
    /// certificate proves it does, and only while the folder can be used.
    pub fn own_folder_of(&self, t: &Transfer) -> Option<&crate::savefolder::Picked> {
        self.device_folders.get(&t.peer).filter(|_| t.proven && !self.device_folders_away.contains(&t.peer))
    }

    /// Notes the device a request came from; returns whether the request is to be shown as not
    /// verified. Anyone can claim a fingerprint, and a known device's stored address is where
    /// later sends go, so only a sender whose certificate proves the fingerprint updates a
    /// device already known by it. A claim to a favorite that is not proven is marked.
    pub fn note_sender(&mut self, peer: PeerDevice, proven: bool) -> bool {
        // A name the user gave stands for the device as its heart does.
        let favorite =
            self.is_favorite(&peer.fingerprint) || self.device_names.contains_key(&peer.fingerprint);
        let known = favorite || self.contacts.contains_key(&peer.fingerprint);
        if proven {
            self.proven_once.insert(peer.fingerprint.clone());
        }
        if proven || !known {
            self.remember(peer);
            return false;
        }
        favorite || self.proven_once.contains(&peer.fingerprint)
    }

    /// Remembers a device that sent or was sent to, with its newest address.
    pub fn remember(&mut self, peer: PeerDevice) {
        if let Some(favorite) = self.favorites.get_mut(&peer.fingerprint) {
            *favorite = peer.clone();
        }
        self.contacts.insert(peer.fingerprint.clone(), peer);
    }

    /// A multicast announcement or /register cannot move a known device until a
    /// pinned probe confirms the new address. Ignore HTTP-only peers, including old contacts.
    pub fn claim(&mut self, peer: PeerDevice) -> bool {
        if peer.protocol != ProtocolType::Https || peer.fingerprint.trim().is_empty() {
            return false;
        }
        let key = &peer.fingerprint;
        let stored =
            self.peers.get(key).or_else(|| self.contacts.get(key)).or_else(|| self.favorites.get(key));
        if stored.is_none() && self.peers.len() >= MAX_CLAIMED_PEERS {
            return false;
        }
        if stored.is_none_or(|stored| *stored == peer || stored.protocol != ProtocolType::Https) {
            self.found(peer);
            return true;
        }
        // Its other network, proven before.
        if self.fast_spares.get(key) == Some(&peer) && self.kept_on_fast_mode(&peer) {
            return false;
        }
        let now = Instant::now();
        let asked = self.proof_asked.get(key).is_some_and(|at| now.duration_since(*at) < PROOF_EVERY);
        if !asked && self.to_prove.len() < MAX_PROOFS_WAITING {
            self.proof_asked.insert(key.clone(), now);
            self.to_prove.push(peer);
            crate::platform::PROVE_WAKE.notify_one();
        }
        false
    }

    /// Whether coming back to the app at `now` scans the network: not before the app's first scan
    /// (it runs as discovery starts), nor right after one. A clock set back counts as long ago.
    pub fn return_scan_due(&self, now: u64) -> bool {
        self.scanned_at != 0 && now.checked_sub(self.scanned_at).is_none_or(|ago| ago >= RETURN_SCAN_AFTER)
    }

    /// Only an HTTPS probe pinned to the advertised fingerprint establishes presence.
    pub fn probed(&mut self, peer: PeerDevice) {
        if peer.protocol == ProtocolType::Https && !peer.fingerprint.trim().is_empty() {
            self.found(peer);
        }
    }

    /// Notes a device found on the network, and its newest address if it is a contact. Only
    /// for what is proven or chosen by the user; what a device only says goes to [`Self::claim`].
    pub fn found(&mut self, peer: PeerDevice) {
        if self.joined_fast_mode(&peer) {
            self.guest_arrived = Some(peer.fingerprint.clone());
            self.link_up(&peer.fingerprint, true);
        }
        if self.kept_on_fast_mode(&peer) {
            self.fast_spares.insert(peer.fingerprint.clone(), peer);
            return;
        }
        if let Some(before) = self.peers.get(&peer.fingerprint) {
            if is_fast_mode_address(peer.ip) && !is_fast_mode_address(before.ip) {
                self.fast_spares.insert(peer.fingerprint.clone(), before.clone());
            }
        }
        self.move_to(peer);
    }

    /// Whether `peer`, found on another network, stays at its Fast Mode address. A device on the
    /// home Wi-Fi too is found on both networks in turn, and what is sent to it would go through
    /// the router instead of straight there. Its being heard on the other one does not count as
    /// an answer from this one ([`Self::heard`]): so it is still asked there when quiet, and
    /// moves once it does not answer ([`Self::went_away`]) or the link ends.
    fn kept_on_fast_mode(&self, peer: &PeerDevice) -> bool {
        // A computer joins from its Wi-Fi menu: only its own address tells.
        (self.link_with(&peer.fingerprint).is_some() || on_fast_mode_network(&self.local_ips))
            && !is_fast_mode_address(peer.ip)
            && self.peers.get(&peer.fingerprint).is_some_and(|now| is_fast_mode_address(now.ip))
    }

    /// Moves a device whose Fast Mode address is of no more use to where else it was found, if
    /// anywhere. It is asked there at the next presence round.
    fn off_fast_mode(&mut self, key: &str) -> bool {
        let spare = self.fast_spares.remove(key);
        if !self.peers.get(key).is_some_and(|now| is_fast_mode_address(now.ip)) {
            return false;
        }
        let moved = spare.is_some();
        if let Some(spare) = spare {
            tracing::info!("{:?} is no longer on Fast Mode: reached at {}", spare.alias, spare.ip);
            self.move_to(spare);
        }
        self.heard.remove(key);
        moved
    }

    /// Lists `peer` as it is now, and notes it in the contacts and favorites it is in.
    fn move_to(&mut self, peer: PeerDevice) {
        if let Some(known) = self.contacts.get_mut(&peer.fingerprint) {
            *known = peer.clone();
        }
        if let Some(favorite) = self.favorites.get_mut(&peer.fingerprint) {
            *favorite = peer.clone();
        }
        self.heard.insert(peer.fingerprint.clone(), Instant::now());
        if !self.peers.contains_key(&peer.fingerprint) {
            tracing::info!("{:?} is on the network at {}:{}", peer.alias, peer.ip, peer.port);
            self.presence(&peer.fingerprint, true);
        }
        self.peers.insert(peer.fingerprint.clone(), peer);
    }

    /// `key` stopped answering: it leaves the devices on the network, and its chat says it left.
    /// A device with a chat to keep (transfers, link lines, a heart, or its chat open now) stays
    /// in the list as last seen. Returns whether it was there.
    /// One that stopped answering on Fast Mode but is on another network too stays, there.
    pub fn went_away(&mut self, key: &str) -> bool {
        if self.off_fast_mode(key) {
            return false;
        }
        self.heard.remove(key);
        let Some(peer) = self.peers.remove(key) else {
            return false;
        };
        let keep = self.transfers.iter().any(|t| t.peer == key)
            || self.link_events.iter().any(|e| e.peer == key)
            || self.is_favorite(key)
            || self.open_chat.as_deref() == Some(key);
        tracing::info!("{:?} left the network: it stopped answering", peer.alias);
        if keep {
            self.contacts.entry(key.to_string()).or_insert(peer);
        }
        self.presence(key, false);
        true
    }

    /// Whether `key` announced itself or answered after `since`.
    pub fn heard_since(&self, key: &str, since: Instant) -> bool {
        self.heard.get(key).is_some_and(|at| *at > since)
    }

    /// The devices on the network that have been quiet for `quiet` or longer (`open_quiet` for
    /// the one whose chat is open: the person is watching it) and are not in a transfer with
    /// this one (a device that is sending or receiving is plainly there).
    pub fn quiet_peers(&self, now: Instant, quiet: Duration, open_quiet: Duration) -> Vec<PeerDevice> {
        let mut quiet: Vec<PeerDevice> = self
            .peers
            .values()
            .filter(|p| {
                let busy = self.transfers.iter().any(|t| t.peer == p.fingerprint && t.status.is_active());
                let limit = if self.open_chat.as_deref() == Some(p.fingerprint.as_str()) {
                    open_quiet
                } else {
                    quiet
                };
                let recent = self.heard.get(&p.fingerprint).is_some_and(|at| now.duration_since(*at) < limit);
                !busy && !recent
            })
            .cloned()
            .collect();
        quiet.sort_by(|a, b| a.fingerprint.cmp(&b.fingerprint));
        quiet
    }

    /// The favorites that are not on the network now, where each was last reached. Not those last
    /// reached on a Fast Mode network, which is gone with its link.
    pub fn absent_favorites(&self) -> Vec<PeerDevice> {
        let mut absent: Vec<PeerDevice> = self
            .favorites
            .values()
            .filter(|f| !self.peers.contains_key(&f.fingerprint) && !is_fast_mode_address(f.ip))
            .cloned()
            .collect();
        absent.sort_by(|a, b| a.fingerprint.cmp(&b.fingerprint));
        absent
    }

    /// This device became visible to others, or stopped being: every chat says "You joined" or
    /// "You left". The same state twice in a row this run is noted once (a server that failed
    /// to start, then was turned off). Returns whether a line was added.
    pub fn me_present(&mut self, online: bool) -> bool {
        // Leaving needs a join this run: a server that never came up never joined.
        if self.me_online == Some(online) || (!online && self.me_online.is_none()) {
            return false;
        }
        self.me_online = Some(online);
        tracing::info!("this device {} the network", if online { "joined" } else { "left" });
        if self.my_presence.len() >= MY_PRESENCE_KEPT {
            self.my_presence.drain(..MY_PRESENCE_KEPT / 2);
        }
        self.my_presence.push(PresenceEvent { peer: String::new(), online, created: unix_now() });
        true
    }

    /// Whether others can see this device now.
    pub fn me_visible(&self) -> bool {
        self.me_online == Some(true)
    }

    /// The last run ended (the app quit or was closed) while others could see this device, which
    /// noted no "You left": it is added at `alive_at`, when that run was last known to be up.
    pub fn ended_unseen(&mut self, alive_at: Option<u64>) {
        let Some(last) = self.my_presence.last() else { return };
        match alive_at {
            Some(at) if last.online && at >= last.created => {
                self.my_presence.push(PresenceEvent { peer: String::new(), online: false, created: at });
            }
            _ => {}
        }
    }

    /// The Joined and Left lines a chat shows: its device's, and this device's own from the
    /// chat's first line on (a new chat does not show all of this device's past), in time order.
    pub fn chat_presence(&self, key: &str) -> Vec<PresenceEvent> {
        let mut lines: Vec<PresenceEvent> =
            self.presence_events.iter().filter(|e| e.peer == key).cloned().collect();
        let first = self
            .transfers
            .iter()
            .filter(|t| t.peer == key)
            .map(|t| t.created)
            .chain(self.link_events.iter().filter(|e| e.peer == key).map(|e| e.created))
            .chain(lines.iter().map(|e| e.created))
            .min();
        if let Some(first) = first {
            lines.extend(self.my_presence.iter().filter(|e| e.created >= first).cloned());
        }
        lines.sort_by_key(|e| e.created);
        lines
    }

    fn presence(&mut self, peer: &str, online: bool) {
        if self.presence_events.len() >= PRESENCE_KEPT {
            self.presence_events.drain(..PRESENCE_KEPT / 2);
        }
        self.presence_events.push(PresenceEvent { peer: peer.to_string(), online, created: unix_now() });
    }

    /// Whether `peer` has just joined the Fast Mode network this phone has open: it shows up on
    /// the network's addresses (192.168.49.x; the phone itself is .1) for the first time since
    /// the network opened. Found by its announcement or by its `/register`, whichever comes
    /// first.
    fn joined_fast_mode(&mut self, peer: &PeerDevice) -> bool {
        let FastMode::On(network) = &self.fast_mode else {
            return false;
        };
        let (ssid, guests) = &mut self.fast_guests;
        if *ssid != network.ssid {
            ssid.clone_from(&network.ssid);
            guests.clear();
        }
        let on_network = match peer.ip {
            IpAddr::V4(ip) => {
                let [a, b, c, d] = ip.octets();
                (a, b, c) == (192, 168, 49) && d != 1
            }
            IpAddr::V6(_) => false,
        };
        on_network && guests.insert(peer.fingerprint.clone())
    }

    /// `peer` is linked to this device by Fast Mode: its chat says Connected.
    pub fn link_up(&mut self, peer: &str, hosted: bool) {
        if self.fast_links.iter().any(|(linked, _)| linked == peer) {
            return;
        }
        self.fast_links.push((peer.to_string(), hosted));
        self.link_events.push(LinkEvent {
            peer: peer.to_string(),
            connected: true,
            hosted,
            created: unix_now(),
        });
    }

    /// The links this device made by showing its code (`hosted`) or by scanning ended: their
    /// chats say Disconnected.
    fn links_down(&mut self, hosted: bool) {
        let created = unix_now();
        let (ended, kept): (Vec<_>, Vec<_>) = self.fast_links.drain(..).partition(|(_, h)| *h == hosted);
        self.fast_links = kept;
        for (peer, hosted) in ended {
            self.off_fast_mode(&peer);
            self.link_events.push(LinkEvent { peer, connected: false, hosted, created });
        }
    }

    /// Fast Mode's newest state. A link ends when the network this phone opened closes or
    /// everyone leaves it (a device that joins again then counts as new), and when this phone
    /// leaves the network it joined.
    pub fn fast_mode_changed(&mut self, host: FastMode, join: FastJoin) {
        let clients = |mode: &FastMode| match mode {
            FastMode::On(network) => Some(network.clients),
            _ => None,
        };
        let (before, after) = (clients(&self.fast_mode), clients(&host));
        let hosting_ended = before.is_some() && (after.is_none() || (before > Some(0) && after == Some(0)));
        let joining_ended =
            matches!(self.fast_join, FastJoin::Joined { .. }) && !matches!(join, FastJoin::Joined { .. });
        self.fast_mode = host;
        self.fast_join = join;
        if hosting_ended {
            self.fast_guests.1.clear();
            self.links_down(true);
        }
        if joining_ended {
            self.links_down(false);
        }
    }

    /// How this device is linked to `peer` by Fast Mode now: `Some(true)` when it showed the
    /// code, `Some(false)` when it scanned it.
    pub fn link_with(&self, peer: &str) -> Option<bool> {
        self.fast_links.iter().find(|(linked, _)| linked == peer).map(|(_, hosted)| *hosted)
    }

    /// The last line about `peer`'s link, when it says the link ended and nothing links them
    /// now: the chat offers to connect again (show the code again, or scan again).
    pub fn reconnect_offer(&self, peer: &str) -> Option<&LinkEvent> {
        if self.link_with(peer).is_some() {
            return None;
        }
        self.link_events.iter().rev().find(|e| e.peer == peer).filter(|e| !e.connected)
    }

    pub fn is_favorite(&self, key: &str) -> bool {
        self.favorites.contains_key(key)
    }

    /// Adds a device to the favorites or takes it off; returns whether it is a favorite now.
    pub fn toggle_favorite(&mut self, key: &str) -> bool {
        if self.favorites.remove(key).is_some() {
            return false;
        }
        match self.device(key).cloned() {
            Some(device) => {
                self.favorites.insert(key.to_string(), device);
                true
            }
            None => false,
        }
    }

    /// The favorites as saved between runs.
    pub fn favorites_json(&self) -> String {
        let mut list: Vec<&PeerDevice> = self.favorites.values().collect();
        list.sort_by(|a, b| a.fingerprint.cmp(&b.fingerprint));
        serde_json::to_string(&list).unwrap_or_default()
    }

    /// Restores what `favorites_json` saved; a favorite is also a contact, so its chat opens
    /// while it is off the network. Unreadable files are ignored.
    pub fn load_favorites(&mut self, json: &str) {
        let Ok(list) = serde_json::from_str::<Vec<PeerDevice>>(json) else {
            return;
        };
        for device in list {
            if device.fingerprint.trim().is_empty() {
                continue;
            }
            self.contacts.entry(device.fingerprint.clone()).or_insert_with(|| device.clone());
            self.favorites.insert(device.fingerprint.clone(), device);
        }
    }

    /// Whether everyone is accepted without asking.
    pub fn accepts_everyone(&self) -> bool {
        self.quick_save == QuickSave::On
    }

    /// The devices accepted without asking besides that: the favorites, in Favorites mode,
    /// and the devices received from without asking.
    pub fn quick_save_fingerprints(&self) -> Vec<String> {
        let mut list: Vec<String> = self.trusted.iter().cloned().collect();
        if self.quick_save == QuickSave::Favorites {
            list.extend(self.favorites.keys().filter(|k| !self.trusted.contains(*k)).cloned());
        }
        list.sort();
        list
    }

    pub fn is_trusted(&self, key: &str) -> bool {
        self.trusted.contains(key)
    }

    /// Receives from a device without asking, or asks again; returns whether it is trusted now.
    pub fn toggle_trusted(&mut self, key: &str) -> bool {
        if self.trusted.remove(key) {
            return false;
        }
        self.trusted.insert(key.to_string());
        true
    }

    /// Whether texts from this device go to the clipboard as they arrive.
    pub fn copies_texts(&self, key: &str) -> bool {
        self.auto_copy.contains(key)
    }

    /// Copies a device's texts as they arrive, or stops; returns whether it copies them now.
    /// From then on this is the user's choice, whatever syncing does.
    pub fn toggle_auto_copy(&mut self, key: &str) -> bool {
        self.copied_by_sync.remove(key);
        if self.auto_copy.remove(key) {
            return false;
        }
        self.auto_copy.insert(key.to_string());
        true
    }

    /// Whether text copied here goes to this device.
    pub fn syncs_clipboard(&self, key: &str) -> bool {
        self.clip_sync.contains(key)
    }

    /// Syncs the clipboard with a device, or stops; returns whether it syncs now. Turned on, the
    /// device's texts are copied here as they arrive too. Turned off, they are again only if
    /// they were before: otherwise the device could still replace the clipboard unasked.
    pub fn toggle_clip_sync(&mut self, key: &str) -> bool {
        if self.clip_sync.remove(key) {
            if self.copied_by_sync.remove(key) {
                self.auto_copy.remove(key);
            }
            return false;
        }
        self.clip_sync.insert(key.to_string());
        if self.auto_copy.insert(key.to_string()) {
            self.copied_by_sync.insert(key.to_string());
        }
        true
    }

    /// The devices on the network now that text copied here goes to.
    pub fn clip_sync_targets(&self) -> Vec<String> {
        let mut keys: Vec<String> =
            self.clip_sync.iter().filter(|k| self.peers.contains_key(*k)).cloned().collect();
        keys.sort();
        keys
    }

    /// The devices text copied here goes to, as saved between runs.
    pub fn clip_sync_json(&self) -> String {
        let mut list: Vec<&String> = self.clip_sync.iter().collect();
        list.sort();
        serde_json::to_string(&list).unwrap_or_default()
    }

    /// Restores what `clip_sync_json` saved. Unreadable files are ignored.
    pub fn load_clip_sync(&mut self, json: &str) {
        let Ok(list) = serde_json::from_str::<Vec<String>>(json) else {
            return;
        };
        self.clip_sync.extend(list.into_iter().filter(|k| !k.trim().is_empty()));
    }

    /// The devices whose texts are copied only because of syncing, as saved between runs.
    pub fn copied_by_sync_json(&self) -> String {
        let mut list: Vec<&String> = self.copied_by_sync.iter().collect();
        list.sort();
        serde_json::to_string(&list).unwrap_or_default()
    }

    /// Restores what `copied_by_sync_json` saved, after the two lists it is about. Versions
    /// before 1.9.3 did not save it: for a device syncing since then, copying counts as turned
    /// on by syncing, so that turning it off asks about texts again.
    pub fn load_copied_by_sync(&mut self, json: Option<&str>) {
        let saved = json.and_then(|json| serde_json::from_str::<HashSet<String>>(json).ok());
        let both = self.clip_sync.intersection(&self.auto_copy);
        self.copied_by_sync =
            both.filter(|k| saved.as_ref().is_none_or(|saved| saved.contains(*k))).cloned().collect();
    }

    /// The devices whose texts are copied, as saved between runs.
    pub fn auto_copy_json(&self) -> String {
        let mut list: Vec<&String> = self.auto_copy.iter().collect();
        list.sort();
        serde_json::to_string(&list).unwrap_or_default()
    }

    /// Restores what `auto_copy_json` saved. Unreadable files are ignored.
    pub fn load_auto_copy(&mut self, json: &str) {
        let Ok(list) = serde_json::from_str::<Vec<String>>(json) else {
            return;
        };
        self.auto_copy.extend(list.into_iter().filter(|k| !k.trim().is_empty()));
    }

    /// Requests waiting here that are only a text from a device whose texts are copied: taken
    /// without asking, as the switch says. A text sent as a file is taken up to [`AUTO_COPY_MAX`].
    pub fn texts_to_take(&self) -> Vec<u64> {
        self.transfers
            .iter()
            .filter(|t| {
                t.direction == TransferDirection::Receiving
                    && t.status == TransferStatus::Asking
                    && t.answer.is_some()
                    && t.proven
                    && self.copies_texts(&t.peer)
                    && (t.is_message() || (t.is_long_text() && t.files[0].size <= AUTO_COPY_MAX))
            })
            .map(|t| t.id)
            .collect()
    }

    /// A received transfer is all here: a text from a device whose texts are copied waits for
    /// the clipboard.
    pub fn note_text_arrived(&mut self, id: u64) {
        let Some(peer) = self.transfer(id).map(|t| t.peer.clone()) else {
            return;
        };
        let copies = self.copies_texts(&peer);
        if let Some(t) = self.transfer_mut(id) {
            if copies
                && t.proven
                && t.direction == TransferDirection::Receiving
                && t.status == TransferStatus::Done
                && t.clip == Clip::None
                && (t.is_message() || t.is_long_text())
            {
                t.clip = Clip::Waiting;
            }
        }
    }

    /// Whether a text waits for the clipboard.
    pub fn has_clip_waiting(&self) -> bool {
        self.transfers.iter().any(|t| t.clip == Clip::Waiting)
    }

    /// What forwarding the message `id` sends on: its texts, the files it sent (while the app
    /// still holds them open: not after a restart) or the files it saved here. Empty for a
    /// message that has not finished, or whose files cannot go again.
    #[cfg(test)]
    pub fn forwardable(&self, id: u64) -> Vec<ForwardItem> {
        self.transfer(id).map(|t| t.forwardable(&Taken::Whole)).unwrap_or_default()
    }

    /// What is picked, part by part, in chat order; messages still under way are not among it.
    pub fn picked_parts(&self, picks: &Picks) -> Vec<PickedPart> {
        let mut parts = Vec::new();
        for t in self.transfers.iter().filter(|t| !t.status.is_active()) {
            let Some(taken) = picks.of(t.id) else {
                continue;
            };
            for f in t.files.iter().filter(|f| taken.has(&f.id)) {
                // A file picked on its own goes once it is whole, even if its message broke off.
                let done = match taken {
                    Taken::Whole => t.status == TransferStatus::Done,
                    Taken::Files(_) => f.finished,
                };
                let kind = if let Some(text) = &f.text {
                    parts.push(PickedPart {
                        message: t.id,
                        name: text.clone(),
                        size: 0,
                        done,
                        kind: PartKind::Text,
                    });
                    continue;
                } else if t.direction == TransferDirection::Sending {
                    match &f.origin {
                        Some(origin) if t.sources.is_empty() => PartKind::Kept {
                            origin: origin.clone(),
                            depth: f
                                .name
                                .split(['/', '\\'])
                                .filter(|part| !part.is_empty())
                                .count()
                                .saturating_sub(1),
                        },
                        _ => PartKind::Sent { held: !t.sources.is_empty() },
                    }
                } else if let Some(path) = &f.saved_path {
                    let depth =
                        f.name.split(['/', '\\']).filter(|part| !part.is_empty()).count().saturating_sub(1);
                    PartKind::Saved { path: path.clone(), depth, whole: f.finished }
                } else {
                    PartKind::NotHere
                };
                parts.push(PickedPart { message: t.id, name: f.name.clone(), size: f.size, done, kind });
            }
        }
        parts
    }

    /// The texts of the messages `ids`, in chat order, a line each.
    pub fn picked_texts(&self, ids: &[u64]) -> String {
        let texts: Vec<&str> = self
            .transfers
            .iter()
            .filter(|t| ids.contains(&t.id))
            .flat_map(|t| t.files.iter().filter_map(|f| f.text.as_deref()))
            .collect();
        texts.join("\n")
    }

    /// Devices a message can be forwarded to: every one on the network now, `from` (the chat it
    /// is in) first, as it may want back what it sent, then the others by name.
    pub fn forward_targets(&self, from: &str) -> Vec<(String, String, Option<DeviceType>)> {
        let mut list: Vec<(String, String, Option<DeviceType>)> =
            self.peers.iter().map(|(key, p)| (key.clone(), self.name_of(p), p.device_type)).collect();
        list.sort_by(|a, b| {
            (a.0 != from)
                .cmp(&(b.0 != from))
                .then(a.1.to_lowercase().cmp(&b.1.to_lowercase()))
                .then(a.0.cmp(&b.0))
        });
        list
    }

    /// The texts waiting for the clipboard, each with its transfer, now on their way.
    pub fn take_clip_jobs(&mut self) -> Vec<(u64, ClipJob)> {
        let mut jobs = Vec::new();
        for t in self.transfers.iter_mut().filter(|t| t.clip == Clip::Waiting) {
            let job = match t.message_text() {
                Some(text) => Some(ClipJob::Text(text.to_string())),
                None => t.files.first().and_then(|f| f.saved_path.clone()).map(ClipJob::File),
            };
            match job {
                Some(job) => {
                    t.clip = Clip::Copying;
                    jobs.push((t.id, job));
                }
                None => t.clip = Clip::Failed,
            }
        }
        jobs
    }

    /// A text went to the clipboard, or could not.
    pub fn clip_done(&mut self, id: u64, copied: bool) {
        if let Some(t) = self.transfer_mut(id) {
            t.clip = if copied { Clip::Copied } else { Clip::Failed };
        }
        if let Some(t) = self.transfer(id) {
            let alert = crate::notice::copied_alert(&self.alias_of(&t.peer), t, copied, self.lang);
            self.queue_alert(alert);
        }
    }

    /// Opens a tab from the menu. Settings, pressed from inside it, goes back to its list of
    /// pages; from another tab it opens where it was left.
    pub fn open_tab(&mut self, tab: ActiveTab) {
        if tab == ActiveTab::Settings && self.tab == tab {
            self.settings_page = None;
            self.settings_restarts = self.settings_restarts.wrapping_add(1);
        }
        self.tab = tab;
    }

    /// The device whose chat is on screen now: an open one stays open behind the other tabs.
    pub fn chat_on_screen(&self) -> Option<&str> {
        self.open_chat.as_deref().filter(|_| self.tab == ActiveTab::Devices)
    }

    /// The most notifications kept waiting; the oldest go first past it.
    const ALERTS_KEPT: usize = 20;

    fn queue_alert(&mut self, alert: crate::notice::Alert) {
        if !self.notifications {
            return;
        }
        if self.alerts.len() >= Self::ALERTS_KEPT {
            self.alerts.remove(0);
        }
        self.alerts.push(alert);
    }

    /// A request came in: it is announced, unless it is a text that is taken without asking
    /// (its arrival is announced instead).
    pub fn alert_request(&mut self, id: u64) {
        if self.texts_to_take().contains(&id) {
            return;
        }
        if let Some(t) = self.transfer(id) {
            let alert = crate::notice::request_alert(&self.alias_of(&t.peer), t, self.lang);
            self.queue_alert(alert);
        }
    }

    /// A received transfer is all here: it is announced, unless its text is on the way to the
    /// clipboard (which is announced once it is there).
    pub fn alert_arrival(&mut self, id: u64) {
        let Some(t) = self.transfer(id) else {
            return;
        };
        if t.direction != TransferDirection::Receiving || t.clip == Clip::Waiting {
            return;
        }
        let alert = crate::notice::arrival_alert(&self.alias_of(&t.peer), t, self.lang);
        self.queue_alert(alert);
    }

    /// Accept was tapped in the notification of a request that is over by now.
    pub fn alert_too_late(&mut self, id: u64) {
        if let Some(t) = self.transfer(id) {
            let alert = crate::notice::too_late_alert(&self.alias_of(&t.peer), t, self.lang);
            self.queue_alert(alert);
        }
    }

    /// Announces the texts typed under a notification's Reply that could not be delivered, each
    /// once, and forgets those that are over.
    pub fn alert_failed_replies(&mut self) {
        let over: Vec<u64> = self
            .replies
            .iter()
            .copied()
            .filter(|&id| self.transfer(id).is_none_or(|t| !t.status.is_active()))
            .collect();
        for id in over {
            self.replies.remove(&id);
            let Some(t) = self.transfer(id) else { continue };
            if matches!(t.status, TransferStatus::Failed | TransferStatus::Declined) {
                let alert = crate::notice::failed_reply_alert(&self.alias_of(&t.peer), t, self.lang);
                self.queue_alert(alert);
            }
        }
    }

    /// Whether received files go into GlideSend's private folder, where file managers and the
    /// gallery do not see them: Android 10 and older without the Storage permission.
    pub fn saves_inside_app(&self) -> bool {
        self.save_folder.is_none() && self.destination_dir == self.config_dir.join("downloads")
    }

    /// The notifications waiting to go out, taken off the queue.
    pub fn take_alerts(&mut self) -> Vec<crate::notice::Alert> {
        std::mem::take(&mut self.alerts)
    }

    /// The devices received from without asking, as saved between runs.
    pub fn trusted_json(&self) -> String {
        let mut list: Vec<&String> = self.trusted.iter().collect();
        list.sort();
        serde_json::to_string(&list).unwrap_or_default()
    }

    /// Restores what `trusted_json` saved. Unreadable files are ignored.
    pub fn load_trusted(&mut self, json: &str) {
        let Ok(list) = serde_json::from_str::<Vec<String>>(json) else {
            return;
        };
        self.trusted.extend(list.into_iter().filter(|k| !k.trim().is_empty()));
    }

    /// The names and the folders the user gave other devices, as saved between runs.
    pub fn device_names_json(&self) -> String {
        let sorted: BTreeMap<_, _> = self.device_names.iter().collect();
        serde_json::to_string(&sorted).unwrap_or_default()
    }

    pub fn device_folders_json(&self) -> String {
        let sorted: BTreeMap<_, _> = self
            .device_folders
            .iter()
            .map(|(k, p)| (k, (p.dir.to_string_lossy(), p.tree.as_deref())))
            .collect();
        serde_json::to_string(&sorted).unwrap_or_default()
    }

    /// Restores what `device_names_json` saved. Unreadable files are ignored, here and below.
    pub fn load_device_names(&mut self, json: &str) {
        let list: BTreeMap<String, String> = serde_json::from_str(json).unwrap_or_default();
        self.device_names
            .extend(list.into_iter().filter(|(k, n)| !k.trim().is_empty() && !n.trim().is_empty()));
    }

    pub fn load_device_folders(&mut self, json: &str) {
        let list: BTreeMap<String, (PathBuf, Option<String>)> =
            serde_json::from_str(json).unwrap_or_default();
        let list =
            list.into_iter().filter(|(k, (dir, _))| !k.trim().is_empty() && !dir.as_os_str().is_empty());
        self.device_folders.extend(list.map(|(k, (dir, tree))| (k, crate::savefolder::Picked { dir, tree })));
    }

    /// The transfers and the devices they were with, as saved between runs. One still on its way
    /// is kept as not delivered: that is what it is if the app ends now, and it is saved again
    /// once it is over. A request nobody answered yet is left out.
    pub fn history_json(&self) -> String {
        let now = Instant::now();
        // The newest of each chat: a busy one (clipboard sync) does not push out the others.
        let mut in_chat: HashMap<&str, usize> = HashMap::new();
        let mut keep: Vec<&Transfer> = self
            .transfers
            .iter()
            .rev()
            .filter(|t| t.direction == TransferDirection::Sending || t.status != TransferStatus::Asking)
            .filter(|t| {
                let count = in_chat.entry(t.peer.as_str()).or_default();
                *count += 1;
                *count <= HISTORY_LIMIT
            })
            .take(HISTORY_MOST)
            .collect();
        keep.reverse();
        let transfers: Vec<StoredTransfer> = keep
            .iter()
            .map(|t| StoredTransfer {
                direction: t.direction,
                peer: t.peer.clone(),
                files: Cow::Borrowed(&t.files),
                status: if t.status.is_active() { TransferStatus::Failed } else { t.status },
                error: t.error.clone(),
                created: t.created,
                speed: t.speed(now).map(|s| s as u64),
                unverified: t.unverified,
            })
            .collect();
        let links: Vec<LinkEvent> =
            self.link_events[self.link_events.len().saturating_sub(HISTORY_LIMIT)..].to_vec();
        // Every device with a transfer or link line kept, as last known: one only sent to was
        // never noted as a contact, so it is taken from the devices on the network.
        let mut keys: Vec<&str> =
            transfers.iter().map(|t| t.peer.as_str()).chain(links.iter().map(|e| e.peer.as_str())).collect();
        keys.sort_unstable();
        keys.dedup();
        let contacts: Vec<PeerDevice> =
            keys.into_iter().filter_map(|key| self.device(key)).cloned().collect();
        // Joined and Left lines of the devices kept: a device only ever seen on the network is
        // not kept for them.
        let kept: Vec<&PresenceEvent> = self
            .presence_events
            .iter()
            .filter(|e| {
                contacts.iter().any(|c| c.fingerprint == e.peer) || self.favorites.contains_key(&e.peer)
            })
            .collect();
        let presence: Vec<PresenceEvent> =
            kept[kept.len().saturating_sub(HISTORY_LIMIT)..].iter().map(|e| (*e).clone()).collect();
        let me = self.my_presence.clone();
        let mut proven: Vec<String> = contacts
            .iter()
            .map(|c| &c.fingerprint)
            .chain(self.favorites.keys())
            .filter(|key| self.proven_once.contains(*key))
            .cloned()
            .collect();
        proven.sort_unstable();
        proven.dedup();
        serde_json::to_string(&StoredHistory { version: 1, contacts, transfers, links, presence, me, proven })
            .unwrap_or_default()
    }

    /// Restores what `history_json` saved. Entries this version cannot read are left out.
    pub fn load_history(&mut self, json: &str) {
        let Some(history) = StoredHistory::read(json) else {
            return;
        };
        for c in history.contacts {
            self.contacts.entry(c.fingerprint.clone()).or_insert(c);
        }
        self.proven_once.extend(history.proven);
        self.link_events.extend(history.links);
        self.presence_events.extend(history.presence);
        self.my_presence.extend(history.me);
        for s in history.transfers {
            let id = self.add_transfer(s.direction, s.peer, s.files.into_owned(), s.status);
            if let Some(t) = self.transfer_mut(id) {
                t.created = s.created;
                t.error = s.error.map(|e| reworded(&e));
                t.stored_speed = s.speed;
                t.unverified = s.unverified;
            }
        }
        // Two messages saved with one place: only the newer one's file can be there.
        let mut taken = HashSet::new();
        for t in self.transfers.iter_mut().rev() {
            let mut here = Vec::new();
            for f in &mut t.files {
                if f.saved_path.as_ref().is_some_and(|path| taken.contains(path)) {
                    f.saved_path = None;
                }
                here.extend(f.saved_path.clone());
            }
            taken.extend(here);
        }
        // Sent before their place was kept, or shared in by another app: those this device
        // received itself go on from its own copy.
        let copies = self.saved_copies();
        let found: Vec<(u64, usize, String)> = self
            .transfers
            .iter()
            .filter(|t| t.direction == TransferDirection::Sending)
            .flat_map(|t| t.files.iter().enumerate().map(move |(i, f)| (t.id, i, f)))
            .filter(|(_, _, f)| f.origin.is_none() && f.text.is_none())
            .filter_map(|(id, i, f)| Some((id, i, copies.find(&f.name, f.size)?)))
            .collect();
        for (id, i, origin) in found {
            if let Some(f) = self.transfer_mut(id).and_then(|t| t.files.get_mut(i)) {
                f.origin = Some(origin);
            }
        }
    }

    /// Finished sends keep their files open, so that they can be forwarded while the app runs
    /// (one shared in by another app is open to GlideSend only till then), the newest first, up
    /// to [`HELD_SENT_FILES`] files; older ones let go of theirs.
    pub fn hold_sent(&mut self) {
        self.hold_sent_up_to(HELD_SENT_FILES);
    }

    fn hold_sent_up_to(&mut self, most: usize) {
        let mut held = 0usize;
        for t in self.transfers.iter_mut().rev() {
            if t.direction != TransferDirection::Sending || t.status != TransferStatus::Done {
                continue;
            }
            if held + t.sources.len() <= most {
                held += t.sources.len();
            } else {
                t.sources.clear();
            }
        }
    }

    /// What the sent file `id` is read from, while the app still holds it ([`Self::hold_sent`]).
    pub fn held_source(&self, id: &str) -> Option<glidesend_core::model::FileSource> {
        self.transfers.iter().rev().flat_map(|t| &t.sources).find(|q| q.id == id).map(|q| q.source.clone())
    }

    /// This device's own copies of files it received: where the newest one of each name (its last
    /// part) and size was saved. A sent file Android did not keep open to the app goes on from
    /// there. Made once for all the files of a send, which may be thousands.
    pub fn saved_copies(&self) -> SavedCopies {
        let mut copies = SavedCopies::default();
        // The newest last, so that it is the one kept.
        for t in self.transfers.iter().filter(|t| t.direction == TransferDirection::Receiving) {
            // Within one transfer the first of a name and size counts.
            for f in t.files.iter().rev().filter(|f| f.finished && f.text.is_none()) {
                if let Some(path) = &f.saved_path {
                    copies.0.insert((last_part(&f.name).to_owned(), f.size), path.clone());
                }
            }
        }
        copies
    }

    /// The received files still known, for the server to compare with what comes unasked.
    pub fn known_copies(&self) -> Vec<KnownCopy> {
        let trees: Vec<(PathBuf, Folder)> = self
            .save_folders()
            .into_iter()
            .filter(|p| p.tree.is_some())
            .map(|p| (p.dir.clone(), crate::savefolder::folder(&p.dir, p.tree.as_deref())))
            .collect();
        let place = |path: &Path| {
            let tree = trees.iter().find(|(dir, _)| path.starts_with(dir)).map(|(_, folder)| folder.clone());
            tree.unwrap_or_else(|| Folder::on_disk(path.parent().unwrap_or(path)))
        };
        let copies = self.saved_copies().0.into_iter();
        copies.map(|((name, size), path)| KnownCopy { name, size, folder: place(&path), path }).collect()
    }

    /// The files of the received transfer `id` are saved. A name freed by deleting or moving a file
    /// is used again, so an older message may point to where one of these is now: it lets go of
    /// that place, or it would open, or delete, a file that is not its own.
    pub fn take_places(&mut self, id: u64) {
        let new: HashSet<PathBuf> = match self.transfer(id) {
            // One that was here before stays the older message's too.
            Some(t) => {
                let new = t.files.iter().filter(|f| !t.here.contains_key(&f.id));
                new.filter_map(|f| f.saved_path.clone()).collect()
            }
            None => return,
        };
        if new.is_empty() {
            return;
        }
        for t in self.transfers.iter_mut().filter(|t| t.id != id) {
            for f in &mut t.files {
                if f.saved_path.as_ref().is_some_and(|path| new.contains(path)) {
                    f.saved_path = None;
                }
            }
        }
    }

    /// Forgets the finished transfers with one device (the files stay where they are). A device
    /// left with no transfer and no heart is forgotten too, as it already was at the next start
    /// (only devices with history are saved); it is listed again once it is found or used.
    /// Returns whether it was.
    pub fn clear_chat(&mut self, key: &str) -> bool {
        self.transfers.retain(|t| t.peer != key || t.status.is_active());
        self.link_events.retain(|e| e.peer != key);
        self.presence_events.retain(|e| e.peer != key);
        let keep =
            self.is_favorite(key) || self.is_trusted(key) || self.transfers.iter().any(|t| t.peer == key);
        !keep && self.contacts.remove(key).is_some()
    }

    /// Deletes the message `id` from its chat, unless it is still moving or waiting for an
    /// answer. Returns it.
    pub fn delete_transfer(&mut self, id: u64) -> Option<Transfer> {
        let at = self.transfers.iter().position(|t| t.id == id && !t.status.is_active())?;
        Some(self.transfers.remove(at))
    }

    /// Takes what is picked out of its chat, except from messages still under way. A message whose
    /// last file goes, goes too. Returns how many messages or files went.
    pub fn delete_picks(&mut self, picks: &Picks) -> usize {
        let mut gone = 0;
        self.transfers.retain_mut(|t| {
            let taken = if t.status.is_active() { None } else { picks.of(t.id) };
            match taken {
                None => true,
                Some(Taken::Whole) => {
                    gone += 1;
                    false
                }
                Some(Taken::Files(files)) => {
                    let before = t.files.len();
                    t.files.retain(|f| !files.contains(f.id.as_str()));
                    t.sources.retain(|q| !files.contains(q.id.as_str()));
                    gone += before - t.files.len();
                    !t.files.is_empty()
                }
            }
        });
        gone
    }

    /// The files these messages received and saved on this device, each with how many folders
    /// above it its transfer made ("Trip/Day 1/a.jpg" made 2), and their bytes. What was sent is
    /// the user's own originals, and never among them.
    pub fn received_files<'a>(
        transfers: impl IntoIterator<Item = &'a Transfer>,
    ) -> (Vec<(PathBuf, usize)>, u64) {
        let mut files: Vec<(PathBuf, usize)> = Vec::new();
        let mut seen = HashSet::new();
        let mut bytes = 0;
        for t in transfers.into_iter().filter(|t| t.direction == TransferDirection::Receiving) {
            for f in &t.files {
                // A file two messages share (it was here when the second came) counts once.
                if let Some(path) = f.saved_path.as_ref().filter(|path| seen.insert(path.as_path())) {
                    let depth =
                        f.name.split(['/', '\\']).filter(|part| !part.is_empty()).count().saturating_sub(1);
                    files.push((path.clone(), depth));
                    bytes += f.size;
                }
            }
        }
        (files, bytes)
    }

    /// The save folders received files may be in (see [`crate::trash::discard`]): the usual one,
    /// those picked for single requests, and those picked before.
    pub fn save_folders(&self) -> Vec<crate::savefolder::Picked> {
        let mut folders: Vec<crate::savefolder::Picked> = self.save_folder.iter().cloned().collect();
        for t in &self.transfers {
            if let Some((picked, _)) = &t.save_to {
                if !folders.contains(picked) {
                    folders.push(picked.clone());
                }
            }
        }
        for picked in self.device_folders.values().chain(&self.earlier_folders) {
            if !folders.contains(picked) {
                folders.push(picked.clone());
            }
        }
        folders
    }

    /// Deletes the chats with `keys` from the list: their finished messages (the files stay
    /// where they are), their pin and their automatic copying. A device stays listed while it is
    /// on the network, a favorite, or received from without asking. Returns how many left.
    pub fn delete_chats(&mut self, keys: &[String]) -> usize {
        let mut gone = 0;
        for key in keys {
            self.clear_chat(key);
            self.pinned.retain(|k| k != key);
            self.auto_copy.remove(key);
            self.clip_sync.remove(key);
            self.copied_by_sync.remove(key);
            self.drafts.remove(key);
            if !self.peers.contains_key(key) && !self.contacts.contains_key(key) {
                gone += 1;
                if self.open_chat.as_deref() == Some(key.as_str()) {
                    self.open_chat = None;
                }
            }
        }
        gone
    }

    /// Pins the chats with `keys` to the top of the list, in the order given, or unpins them
    /// when all already are. Returns whether they are pinned now.
    pub fn toggle_pins(&mut self, keys: &[String]) -> bool {
        let pin = keys.iter().any(|k| !self.pinned.contains(k));
        if pin {
            for key in keys.iter().rev() {
                if !self.pinned.contains(key) {
                    self.pinned.insert(0, key.clone());
                }
            }
        } else {
            self.pinned.retain(|k| !keys.contains(k));
        }
        pin
    }

    /// Adds the devices with `keys` to the favorites, or takes them off when all already are.
    /// Returns whether they are favorites now.
    pub fn toggle_favorites(&mut self, keys: &[String]) -> bool {
        let add = keys.iter().any(|k| !self.is_favorite(k));
        for key in keys {
            if self.is_favorite(key) != add {
                self.toggle_favorite(key);
            }
        }
        add
    }
}

/// Who is accepted without asking, as in LocalSend: nobody, the favorites, or everyone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickSave {
    Off,
    Favorites,
    On,
}

impl QuickSave {
    pub fn as_str(self) -> &'static str {
        match self {
            QuickSave::Off => "off",
            QuickSave::Favorites => "favorites",
            QuickSave::On => "on",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "off" => Some(QuickSave::Off),
            "favorites" => Some(QuickSave::Favorites),
            "on" => Some(QuickSave::On),
            _ => None,
        }
    }
}

/// What tapping a device does with the files chosen first, as in LocalSend: send them to that
/// device and clear the choice, or keep them chosen for the next device too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SendMode {
    Single,
    Multiple,
}

impl SendMode {
    pub fn as_str(self) -> &'static str {
        match self {
            SendMode::Single => "single",
            SendMode::Multiple => "multiple",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "single" => Some(SendMode::Single),
            "multiple" => Some(SendMode::Multiple),
            _ => None,
        }
    }
}

/// A failure saved by an older version, in today's words: GlideSend names no other app.
fn reworded(error: &str) -> String {
    const OLD: [(&str, &str); 2] = [
        (
            "Couldn't reach the device. Make sure GlideSend or LocalSend is open on it and it is on the same Wi-Fi.",
            "Couldn't reach the device. Make sure GlideSend is open on it and it is on the same Wi-Fi.",
        ),
        (
            "تعذّر الوصول إلى الجهاز. تأكد أن GlideSend أو LocalSend مفتوح عليه وأنه على نفس شبكة الواي فاي.",
            "تعذّر الوصول إلى الجهاز. تأكد أن GlideSend مفتوح عليه وأنه على نفس شبكة الواي فاي.",
        ),
    ];
    OLD.iter().find(|(old, _)| *old == error).map_or_else(|| error.to_string(), |(_, new)| (*new).to_string())
}

/// How many finished transfers the history keeps of each chat.
pub const HISTORY_LIMIT: usize = 500;

/// How many it keeps of all chats together.
const HISTORY_MOST: usize = 2000;

#[derive(Serialize, Deserialize)]
struct StoredHistory<'a> {
    version: u32,
    contacts: Vec<PeerDevice>,
    transfers: Vec<StoredTransfer<'a>>,
    /// Connected and Disconnected lines (added in 0.5.3; older histories have none).
    #[serde(default)]
    links: Vec<LinkEvent>,
    /// Joined and Left lines (added in 0.5.17; older histories have none).
    #[serde(default)]
    presence: Vec<PresenceEvent>,
    /// "You joined" and "You left" (added in 0.5.20).
    #[serde(default)]
    me: Vec<PresenceEvent>,
    /// The devices kept that have proven their certificate (added in 0.5.34).
    #[serde(default)]
    proven: Vec<String>,
}

impl StoredHistory<'static> {
    /// Reads a saved history. When something in it is new to this version (written by a newer
    /// one, say), only the entries it is in are left out, not every chat.
    fn read(json: &str) -> Option<Self> {
        fn each<T: serde::de::DeserializeOwned>(history: &serde_json::Value, list: &str) -> Vec<T> {
            let Some(entries) = history.get(list).and_then(|l| l.as_array()) else {
                return Vec::new();
            };
            let read: Vec<T> = entries.iter().filter_map(|e| T::deserialize(e).ok()).collect();
            if read.len() < entries.len() {
                tracing::warn!(
                    "history: {} of {} {list} not read",
                    entries.len() - read.len(),
                    entries.len()
                );
            }
            read
        }
        if let Ok(history) = serde_json::from_str(json) {
            return Some(history);
        }
        let history: serde_json::Value = serde_json::from_str(json).ok()?;
        Some(Self {
            version: 1,
            contacts: each(&history, "contacts"),
            transfers: each(&history, "transfers"),
            links: each(&history, "links"),
            presence: each(&history, "presence"),
            me: each(&history, "me"),
            proven: each(&history, "proven"),
        })
    }
}

#[derive(Serialize, Deserialize)]
struct StoredTransfer<'a> {
    direction: TransferDirection,
    peer: String,
    files: Cow<'a, [TransferFile]>,
    status: TransferStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
    created: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    speed: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    unverified: bool,
}

#[cfg(test)]
mod tests {
    use super::{AppState, LangChoice, Picks, QuickSave, SendMode, Taken, UiLang};

    /// A voice message's own copy goes once no message, draft or queue shows it any more.
    #[test]
    fn own_copies_are_those_something_still_shows() {
        use super::{TransferDirection, TransferFile, TransferStatus};
        use glidesend_core::model::{FileSource, QueuedFile};
        let mut st = fresh_state();
        let voice = crate::voice::folder(&st.config_dir).join("v.m4a");
        let own = QueuedFile::new(FileSource::Path {
            path: voice.clone(),
            display_name: "v.m4a".into(),
            size: 4,
            mime_type: "audio/mp4".into(),
        });
        let picked = QueuedFile::new(FileSource::Path {
            path: "/home/me/song.mp3".into(),
            display_name: "song.mp3".into(),
            size: 4,
            mime_type: "audio/mpeg".into(),
        });
        let files = || vec![TransferFile::from_queued(&own), TransferFile::from_queued(&picked)];
        let first = st.add_transfer(TransferDirection::Sending, "a".into(), files(), TransferStatus::Done);
        let forwarded =
            st.add_transfer(TransferDirection::Sending, "b".into(), files(), TransferStatus::Done);
        let only = std::collections::HashSet::from([voice]);
        assert_eq!(st.own_copies(), only, "never a file the user picked");
        st.delete_transfer(first);
        assert_eq!(st.own_copies(), only, "the forwarded message still plays it");
        st.stage("c".into(), vec![own.again()]);
        st.delete_transfer(forwarded);
        assert_eq!(st.own_copies(), only, "a draft still holds it");
        st.drafts.clear();
        assert!(st.own_copies().is_empty());
    }

    /// A transfer that stopped still shows how far it got after the app starts again.
    #[test]
    fn a_stopped_transfer_keeps_how_far_it_got_in_the_history() {
        use super::{TransferDirection, TransferFile, TransferStatus};
        let mut st = fresh_state();
        let file = |id: &str, size: u64, transferred: u64| TransferFile {
            origin: None,
            id: id.into(),
            name: format!("{id}.bin"),
            size,
            transferred,
            finished: transferred == size,
            saved_path: None,
            text: None,
        };
        let files = vec![file("a", 100, 100), file("b", 1000, 400), file("c", 50, 0)];
        st.add_transfer(TransferDirection::Receiving, "abc".into(), files, TransferStatus::Failed);
        let json = st.history_json();
        assert!(!json.contains("\"transferred\":0"), "a zero was stored: {json}");

        let mut again = fresh_state();
        again.load_history(&json);
        let t = again.transfers.first().expect("the stopped transfer");
        assert_eq!((t.status, t.moved_bytes(), t.total_bytes()), (TransferStatus::Failed, 500, 1150));

        // A history from before 0.5.6, with no such field, still loads.
        let old = json.replace(",\"transferred\":400", "").replace(",\"transferred\":100", "");
        assert!(!old.contains("transferred"), "{old}");
        let mut older = fresh_state();
        older.load_history(&old);
        assert_eq!(older.transfers.first().map(|t| t.moved_bytes()), Some(100));
    }
    use glidesend_core::{PeerDevice, ProtocolType, RegisterDto};
    use std::net::{IpAddr, Ipv4Addr};
    use std::path::PathBuf;

    /// A send of three files breaks after the first arrived and 30 of the second's 100 bytes
    /// went out. Retry sends the second and third only; the receiver kept 25 bytes of the
    /// second, so it goes on from there, and the speed counts only what this try moved.
    #[test]
    fn a_retry_sends_only_what_did_not_arrive_and_goes_on_from_what_was_kept() {
        use super::{TransferDirection, TransferFile, TransferStatus};
        use glidesend_core::{FileSource, QueuedFile, UploadProgressEvent};
        use std::time::{Duration, Instant};

        let file = |name: &str, size: usize| {
            QueuedFile::new(FileSource::Bytes {
                data: vec![7u8; size].into(),
                display_name: name.into(),
                mime_type: "application/octet-stream".into(),
            })
        };
        let sources = vec![file("a.bin", 50), file("b.bin", 100), file("c.bin", 10)];
        let ids: Vec<String> = sources.iter().map(|q: &QueuedFile| q.id.clone()).collect();
        let mut st = fresh_state();
        let list = sources.iter().map(TransferFile::from_queued).collect();
        let id = st.add_transfer(TransferDirection::Sending, "peer".into(), list, TransferStatus::Queued);
        let t = st.transfer_mut(id).unwrap();
        t.sources = sources;

        let t0 = Instant::now();
        assert_eq!(t.begin_try().len(), 3);
        t.status = TransferStatus::Asking;
        t.apply_upload_event(
            UploadProgressEvent::ReceiverAccepted { file_ids: ids.clone(), resumable: false },
            t0,
        );
        t.apply_upload_event(
            UploadProgressEvent::FileStarted {
                file_id: ids[0].clone(),
                file_name: "a.bin".into(),
                total_bytes: 50,
            },
            t0,
        );
        t.apply_upload_event(UploadProgressEvent::FileFinished { file_id: ids[0].clone() }, t0);
        t.apply_upload_event(
            UploadProgressEvent::FileProgress { file_id: ids[1].clone(), sent_bytes: 30, total_bytes: 100 },
            t0,
        );
        t.status = TransferStatus::Failed;

        // The retry: the first file stays sent and is not sent again.
        t.status = TransferStatus::Queued;
        let left: Vec<String> = t.begin_try().into_iter().map(|q| q.id).collect();
        assert_eq!(left, vec![ids[1].clone(), ids[2].clone()]);
        assert_eq!(t.carried, 50);
        assert_eq!(t.moved_bytes(), 50, "the second file's lost bytes still counted");

        // The receiver was asked about the two files left; the first stays in the bubble.
        t.status = TransferStatus::Asking;
        t.apply_upload_event(
            UploadProgressEvent::ReceiverAccepted { file_ids: left.clone(), resumable: false },
            t0,
        );
        assert_eq!(t.files.len(), 3);
        assert_eq!(t.skipped, 0);
        t.apply_upload_event(
            UploadProgressEvent::FileResumed { file_id: ids[1].clone(), from_bytes: 25 },
            t0,
        );
        assert_eq!(t.moved_bytes(), 75);
        assert_eq!(t.carried, 75);
        t.apply_upload_event(
            UploadProgressEvent::FileStarted {
                file_id: ids[1].clone(),
                file_name: "b.bin".into(),
                total_bytes: 100,
            },
            t0,
        );
        t.apply_upload_event(
            UploadProgressEvent::FileProgress { file_id: ids[1].clone(), sent_bytes: 60, total_bytes: 100 },
            t0,
        );
        // 75 bytes were there before this try: the speed counts the 35 that moved in 1 s.
        assert_eq!(t.speed(t0 + Duration::from_secs(1)).map(|s| s.round() as u64), Some(35));

        // The receiver takes only the second file this time; the third, declined, is not sent
        // on the next retry.
        t.apply_upload_event(
            UploadProgressEvent::ReceiverAccepted { file_ids: vec![ids[1].clone()], resumable: false },
            t0,
        );
        t.status = TransferStatus::Failed;
        t.status = TransferStatus::Queued;
        let next: Vec<String> = t.begin_try().into_iter().map(|q| q.id).collect();
        assert_eq!(next, vec![ids[1].clone()]);
    }

    #[test]
    fn system_language_uses_the_supported_locale_and_respects_preferences() {
        let system = LangChoice::System;
        assert_eq!(system.resolve(Some("ar")), UiLang::Ar);
        assert_eq!(system.resolve(Some("ar-EG")), UiLang::Ar);
        assert_eq!(system.resolve(Some("AR_SA")), UiLang::Ar);
        assert_eq!(system.resolve(Some("en-US")), UiLang::En);
        assert_eq!(system.resolve(Some("fr-FR")), UiLang::from_tag("fr").unwrap());
        // "arn" is another language, not Arabic.
        assert_eq!(system.resolve(Some("arn-CL")), UiLang::En);
        assert_eq!(system.resolve(None), UiLang::En);
        // A language picked in Settings wins over the device's.
        assert_eq!(LangChoice::Locale(UiLang::Ar).resolve(Some("en-US")), UiLang::Ar);
        assert_eq!(LangChoice::Locale(UiLang::En).resolve(Some("ar-EG")), UiLang::En);
        for choice in [LangChoice::System, LangChoice::Locale(UiLang::Ar), LangChoice::Locale(UiLang::En)] {
            assert_eq!(LangChoice::parse(choice.as_str()), Some(choice));
        }
    }

    fn device(alias: &str, fingerprint: &str, last_octet: u8) -> PeerDevice {
        PeerDevice {
            alias: alias.into(),
            version: "2.1".into(),
            device_model: None,
            device_type: None,
            fingerprint: fingerprint.into(),
            ip: IpAddr::V4(Ipv4Addr::new(192, 168, 1, last_octet)),
            port: 53317,
            protocol: ProtocolType::Https,
            download: false,
        }
    }

    /// The phone that showed its code opens the chat with the device that joined from it, once:
    /// the device's later announcements and registrations there change nothing.
    #[test]
    fn a_device_joining_from_the_code_opens_its_chat_on_the_phone_that_showed_it() {
        use crate::fastmode::{FastMode, FastNetwork};
        let mut st = fresh_state();
        let mut guest = device("Phone", "guest", 23);
        guest.ip = IpAddr::V4(Ipv4Addr::new(192, 168, 49, 23));

        // Fast Mode off: nothing happens.
        st.found(guest.clone());
        assert_eq!(st.guest_arrived, None);

        st.peers.clear();
        st.fast_mode = FastMode::On(FastNetwork {
            ssid: "DIRECT-ab-GlideSend-ABCD".into(),
            passphrase: "abcd-efgh-ijkm".into(),
            mhz: Some(5180),
            clients: 1,
        });
        // A device on the home Wi-Fi is no guest.
        st.found(device("Laptop", "laptop", 40));
        assert_eq!(st.guest_arrived, None);
        st.found(guest.clone());
        assert_eq!(st.guest_arrived.as_deref(), Some("guest"));
        st.guest_arrived = None;
        // The same device again at the same address (its announcements, its /register).
        st.found(guest.clone());
        assert_eq!(st.guest_arrived, None);
        // It is on the home Wi-Fi too, and announces itself from both networks: its address
        // goes back and forth, and its chat, closed, stays closed.
        let mut at_home = guest.clone();
        at_home.ip = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 23));
        for _ in 0..3 {
            st.found(at_home.clone());
            st.found(guest.clone());
            assert_eq!(st.guest_arrived, None);
        }
        // A new network: it joins that one, and its chat opens again.
        if let FastMode::On(network) = &mut st.fast_mode {
            network.ssid = "DIRECT-cd-GlideSend-EFGH".into();
        }
        st.found(at_home.clone());
        assert_eq!(st.guest_arrived, None);
        st.found(guest.clone());
        assert_eq!(st.guest_arrived.as_deref(), Some("guest"));
    }

    /// A device linked by Fast Mode and on the home Wi-Fi too was moved to its address there and
    /// back every 30 s, so half of what was sent went through the router. It stays at its Fast
    /// Mode address, and leaves it as soon as that one is of no use.
    #[test]
    fn a_device_linked_by_fast_mode_stays_at_that_address_while_it_answers() {
        use crate::fastmode::{FastJoin, FastMode};
        let home = device("Phone", "host", 5);
        let mut fast = home.clone();
        fast.ip = IpAddr::V4(Ipv4Addr::new(192, 168, 49, 1));
        let at = |st: &AppState| (st.device("host").unwrap().ip, st.contacts["host"].ip);
        let linked = || {
            let mut st = fresh_state();
            st.remember(home.clone());
            let host = Ipv4Addr::new(192, 168, 49, 1);
            st.fast_mode_changed(FastMode::Off, FastJoin::Joined { ssid: "DIRECT-ab".into(), host });
            // As find_fast_mode_host does.
            st.probed(fast.clone());
            st.link_up("host", false);
            st.heard.clear();
            st.found(home.clone());
            st
        };

        let mut st = linked();
        assert_eq!(at(&st), (fast.ip, fast.ip), "sends still go straight there");
        assert!(st.heard.is_empty(), "that address is still asked whether it answers");
        assert!(!st.claim(home.clone()));
        assert!(st.to_prove.is_empty(), "no new proof of what is known, at every announcement");

        // Its Fast Mode address stops answering (a failed send, a presence round) with the link
        // still said to be up: it is reached on the Wi-Fi, and has not left.
        let mut st = linked();
        let lines = st.presence_events.len();
        assert!(!st.went_away("host"));
        assert_eq!(at(&st), (home.ip, home.ip));
        assert_eq!(st.presence_events.len(), lines);
        assert!(!st.heard.contains_key("host"), "asked there at the next round");
        assert!(st.went_away("host"), "not there either: it left");
        // Back on Fast Mode, it is reached there again.
        st.found(home.clone());
        st.found(fast.clone());
        assert_eq!(at(&st).0, fast.ip);
        assert!(!st.went_away("host"), "the address it had before is tried without hearing it again");
        assert_eq!(at(&st).0, home.ip);

        // The link ends.
        let mut st = linked();
        st.fast_mode_changed(FastMode::Off, FastJoin::Off);
        assert_eq!(at(&st), (home.ip, home.ip));
        st.found(home.clone());
        assert_eq!(at(&st).0, home.ip);

        // Found nowhere else: asked at once whether it is still there, and any address is taken.
        let mut st = linked();
        st.fast_spares.clear();
        st.fast_mode_changed(FastMode::Off, FastJoin::Off);
        assert!(!st.heard.contains_key("host"));
        st.found(home.clone());
        assert_eq!(at(&st).0, home.ip);

        // A computer that joined from its Wi-Fi menu knows of no link, only its own address.
        let mut st = fresh_state();
        st.found(fast.clone());
        st.found(home.clone());
        assert_eq!(st.device("host").unwrap().ip, home.ip, "not on that network");
        st.local_ips = vec!["192.168.1.20".into(), "192.168.49.23".into()];
        st.found(fast.clone());
        st.found(home.clone());
        assert_eq!(st.device("host").unwrap().ip, fast.ip);
    }

    /// A Fast Mode link shows in its chat: Connected when the device joins (or this phone joins
    /// it), Disconnected when the link ends, and then the chat offers to connect again, the way
    /// the link was made. The lines are kept with the history.
    #[test]
    fn the_chat_says_when_a_fast_mode_link_starts_and_ends() {
        use crate::fastmode::{FastJoin, FastMode, FastNetwork};
        let network = |clients| {
            FastMode::On(FastNetwork {
                ssid: "DIRECT-ab-GlideSend-ABCD".into(),
                passphrase: "abcd-efgh-ijkm".into(),
                mhz: Some(5180),
                clients,
            })
        };
        let lines = |st: &AppState, peer: &str| -> Vec<bool> {
            st.link_events.iter().filter(|e| e.peer == peer).map(|e| e.connected).collect()
        };
        let mut st = fresh_state();
        st.fast_mode_changed(network(0), FastJoin::Off);
        let mut guest = device("Tablet", "guest", 23);
        guest.ip = IpAddr::V4(Ipv4Addr::new(192, 168, 49, 23));
        st.found(guest.clone());
        st.fast_mode_changed(network(1), FastJoin::Off);
        assert_eq!(st.link_with("guest"), Some(true));
        assert_eq!(lines(&st, "guest"), [true]);
        assert_eq!(st.reconnect_offer("guest"), None);

        // It leaves: nobody is on the network.
        st.fast_mode_changed(network(0), FastJoin::Off);
        assert_eq!(st.link_with("guest"), None);
        assert_eq!(lines(&st, "guest"), [true, false]);
        assert!(st.reconnect_offer("guest").is_some_and(|e| e.hosted));

        // It scans the same code again: connected again, and its chat opens again.
        st.guest_arrived = None;
        st.found(guest.clone());
        st.fast_mode_changed(network(1), FastJoin::Off);
        assert_eq!(st.guest_arrived.as_deref(), Some("guest"));
        assert_eq!(lines(&st, "guest"), [true, false, true]);
        // The network closes.
        st.fast_mode_changed(FastMode::Off, FastJoin::Off);
        assert_eq!(lines(&st, "guest"), [true, false, true, false]);

        // This phone scans another phone's code, then leaves its network.
        let joined = FastJoin::Joined {
            ssid: "DIRECT-cd-GlideSend-EFGH".into(),
            host: Ipv4Addr::new(192, 168, 49, 1),
        };
        st.fast_mode_changed(FastMode::Off, joined);
        st.link_up("host", false);
        st.link_up("host", false);
        assert_eq!(lines(&st, "host"), [true]);
        st.fast_mode_changed(FastMode::Off, FastJoin::Off);
        assert_eq!(lines(&st, "host"), [true, false]);
        assert!(st.reconnect_offer("host").is_some_and(|e| !e.hosted));

        // Kept between runs, and cleared with the chat.
        let mut restarted = fresh_state();
        restarted.load_history(&st.history_json());
        assert_eq!(restarted.link_events, st.link_events);
        restarted.clear_chat("guest");
        assert_eq!(lines(&restarted, "guest"), Vec::<bool>::new());
        assert_eq!(lines(&restarted, "host"), [true, false]);
    }

    /// Progress came for every chunk and was drawn every time: the chat never settled, so
    /// TalkBack and UI Automator could not read it (a running transfer's Cancel was not found).
    #[test]
    fn progress_is_drawn_at_most_four_times_a_second() {
        use super::{TransferDirection, TransferStatus, SHOW_PROGRESS_EVERY};
        use std::time::{Duration, Instant};
        let mut st = fresh_state();
        let id =
            st.add_transfer(TransferDirection::Sending, "peer".into(), Vec::new(), TransferStatus::Running);
        let t = st.transfer_mut(id).unwrap();
        let start = Instant::now();
        assert!(t.progress_due(start), "the first report is drawn");
        assert!(!t.progress_due(start + Duration::from_millis(10)));
        assert!(!t.progress_due(start + SHOW_PROGRESS_EVERY - Duration::from_millis(1)));
        assert!(t.progress_due(start + SHOW_PROGRESS_EVERY));
        assert!(!t.progress_due(start + SHOW_PROGRESS_EVERY + Duration::from_millis(100)));
    }

    /// Each file that started or arrived was drawn at once: 3,000 small files drew the message
    /// up to 6,000 times, which kept the processor busy for as long as they were sent.
    #[test]
    fn many_small_files_are_drawn_like_progress() {
        use super::{TransferDirection, TransferFile, TransferStatus, UploadProgressEvent};
        use std::time::{Duration, Instant};
        let file = |n: usize| TransferFile {
            origin: None,
            id: format!("f{n}"),
            name: format!("{n}.txt"),
            size: 10,
            transferred: 0,
            finished: false,
            saved_path: None,
            text: None,
        };
        let mut st = fresh_state();
        let files = (0..1000).map(file).collect();
        let id = st.add_transfer(TransferDirection::Sending, "peer".into(), files, TransferStatus::Asking);
        let t = st.transfer_mut(id).unwrap();
        let start = Instant::now();
        let mut drawn = Vec::new();
        // 1,000 files in one second.
        for n in 0..1000 {
            let now = start + Duration::from_millis(n as u64);
            let file_id = format!("f{n}");
            for event in [
                UploadProgressEvent::FileStarted {
                    file_id: file_id.clone(),
                    file_name: format!("{n}.txt"),
                    total_bytes: 10,
                },
                UploadProgressEvent::FileFinished { file_id },
            ] {
                let before = t.status;
                t.apply_upload_event(event, now);
                if t.file_event_due(before, now) {
                    drawn.push(n);
                }
            }
        }
        // The first (it is let in), one every quarter of a second, and the last.
        assert_eq!(drawn, [0, 250, 500, 750, 999]);
        assert!(t.finished.is_some());
    }

    #[test]
    fn a_claim_moves_a_device_known_by_its_certificate_only_once_proven() {
        use super::{ProtocolType, MAX_PROOFS_WAITING};
        let mut st = fresh_state();
        let laptop = device("Laptop", "aa", 10);
        st.found(laptop.clone());
        st.remember(laptop.clone());

        // Its own announcement again, from where it is: taken.
        assert!(st.claim(laptop.clone()));
        assert!(st.to_prove.is_empty());

        // Someone else claims it at their address: not moved, asked about once.
        let mut moved = laptop.clone();
        moved.ip = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 66));
        assert!(!st.claim(moved.clone()));
        assert!(!st.claim(moved.clone()));
        assert_eq!(st.to_prove, [moved.clone()]);
        assert_eq!(st.device("aa"), Some(&laptop));
        assert_eq!(st.contacts.get("aa"), Some(&laptop));

        // Nor renamed by a claim from its own address.
        let mut renamed = laptop.clone();
        renamed.alias = "Bank".into();
        assert!(!st.claim(renamed));
        assert_eq!(st.alias_of("aa"), "Laptop");

        // A plain-HTTP claim to a device with a certificate is never asked about.
        let mut plain = moved.clone();
        plain.protocol = ProtocolType::Http;
        st.to_prove.clear();
        st.proof_asked.clear();
        assert!(!st.claim(plain));
        assert!(st.to_prove.is_empty());

        // Proven there (the pinned probe answered): it moves.
        st.found(moved.clone());
        assert_eq!(st.device("aa"), Some(&moved));

        // HTTP-only devices are not shown as available, even if previously saved.
        let mut old = device("Old PC", "bb", 20);
        old.protocol = ProtocolType::Http;
        assert!(!st.claim(old.clone()));
        st.remember(old.clone());
        st.probed(old.clone());
        assert!(!st.peers.contains_key("bb"));
        old.protocol = ProtocolType::Https;
        assert!(st.claim(old.clone()));
        assert_eq!(st.device("bb"), Some(&old));
        assert!(!st.claim(device("Missing fingerprint", "", 21)));

        // A flood of claims about many devices asks about a few at most.
        for n in 0..40u8 {
            let mut d = device("D", &format!("f{n}"), n);
            st.found(d.clone());
            d.port += 1;
            st.claim(d);
        }
        assert!(st.to_prove.len() <= MAX_PROOFS_WAITING);
    }

    #[test]
    fn a_flood_of_made_up_devices_is_cut_off_and_known_ones_still_come() {
        use super::MAX_CLAIMED_PEERS;
        let mut st = fresh_state();
        let friend = device("Friend", "friend", 9);
        st.remember(friend.clone());
        for n in 0..MAX_CLAIMED_PEERS + 50 {
            st.claim(device("Fake", &format!("fake{n}"), 66));
        }
        assert_eq!(st.peers.len(), MAX_CLAIMED_PEERS);
        assert!(st.claim(friend), "a device known from before is listed");
        st.probed(device("Scanned", "scanned", 12));
        assert!(st.peers.contains_key("scanned"), "so is one that proved itself");
    }

    #[test]
    fn coming_back_scans_only_a_while_after_the_last_scan() {
        use super::RETURN_SCAN_AFTER;
        let mut st = fresh_state();
        assert!(!st.return_scan_due(5_000), "discovery's first scan has not run yet");
        st.scanned_at = 5_000;
        assert!(!st.return_scan_due(5_000 + RETURN_SCAN_AFTER - 1));
        assert!(st.return_scan_due(5_000 + RETURN_SCAN_AFTER));
        assert!(st.return_scan_due(4_000), "the clock was set back");
    }

    fn fresh_state() -> AppState {
        let me = RegisterDto {
            alias: "me".into(),
            version: "2.1".into(),
            device_model: None,
            device_type: None,
            fingerprint: "mine".into(),
            port: 53317,
            protocol: ProtocolType::Https,
            download: false,
        };
        AppState::new(PathBuf::from("cfg"), me, Vec::new(), PathBuf::from("dl"))
    }

    #[test]
    fn settings_pressed_again_goes_back_to_its_list() {
        use super::{ActiveTab, SettingsPage};
        let mut st = fresh_state();
        st.open_tab(ActiveTab::Settings);
        st.settings_page = Some(SettingsPage::Updates);

        // From another tab it opens where it was left.
        st.open_tab(ActiveTab::Devices);
        st.open_tab(ActiveTab::Settings);
        assert_eq!((st.settings_page, st.settings_restarts), (Some(SettingsPage::Updates), 0));

        // From inside it: the list, drawn afresh.
        st.open_tab(ActiveTab::Settings);
        assert_eq!((st.tab, st.settings_page, st.settings_restarts), (ActiveTab::Settings, None, 1));

        // An open chat stays open behind it.
        st.open_chat = Some("a".into());
        st.open_tab(ActiveTab::Settings);
        assert_eq!(st.open_chat.as_deref(), Some("a"));
    }

    /// A search finds devices by name, then texts and files, the newest first; Arabic letter
    /// shapes, vowel marks and case do not count.
    #[test]
    fn search_finds_devices_texts_and_files() {
        use super::{HitKind, TransferDirection, TransferFile, TransferStatus};
        let mut st = fresh_state();
        st.found(device("Mona's Phone", "aa", 10));
        st.found(device("Laptop", "bb", 11));
        let file = |name: &str, text: Option<&str>| TransferFile {
            origin: None,
            id: name.into(),
            name: name.into(),
            size: 1,
            transferred: 1,
            finished: true,
            saved_path: None,
            text: text.map(Into::into),
        };
        let old = st.add_transfer(
            TransferDirection::Receiving,
            "aa".into(),
            vec![file("Phone bill.pdf", None)],
            TransferStatus::Done,
        );
        st.transfer_mut(old).unwrap().created = 100;
        let new = st.add_transfer(
            TransferDirection::Sending,
            "bb".into(),
            vec![file("message.txt", Some("Call me about the phone tomorrow"))],
            TransferStatus::Done,
        );
        st.transfer_mut(new).unwrap().created = 200;
        let arabic = st.add_transfer(
            TransferDirection::Receiving,
            "bb".into(),
            vec![file("note.txt", Some("المُحاضرة الأولى غداً"))],
            TransferStatus::Done,
        );

        let hits = st.search("PHONE");
        let found: Vec<(HitKind, Option<u64>)> = hits.iter().map(|h| (h.kind, h.transfer)).collect();
        assert_eq!(found, [(HitKind::Device, None), (HitKind::Text, Some(new)), (HitKind::File, Some(old))]);
        assert_eq!(hits[0].label, "Mona's Phone");
        assert_eq!(hits[0].peer, "aa");
        assert_eq!(hits[1].label, "Call me about the phone tomorrow");

        let hits = st.search("محاضره الاولي");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].transfer, Some(arabic));
        assert_eq!(hits[0].label, "المُحاضرة الأولى غداً");

        assert!(st.search("p").is_empty());
        assert!(st.search("nothing like it").is_empty());
    }

    /// The Files page lists the whole files of one chat, the newest first, without its texts,
    /// its unfinished files or other chats' files.
    #[test]
    fn chat_files_lists_one_chats_finished_files_newest_first() {
        use super::{TransferDirection, TransferFile, TransferStatus};
        let mut st = fresh_state();
        let file = |name: &str, text: Option<&str>, finished: bool| TransferFile {
            origin: None,
            id: name.into(),
            name: name.into(),
            size: 1,
            transferred: 1,
            finished,
            saved_path: None,
            text: text.map(Into::into),
        };
        let mut add = |peer: &str, files: Vec<TransferFile>, status: TransferStatus| {
            st.add_transfer(TransferDirection::Receiving, peer.into(), files, status)
        };
        let old = add("aa", vec![file("a.jpg", None, true), file("b.pdf", None, true)], TransferStatus::Done);
        add("aa", vec![file("message.txt", Some("hi"), true)], TransferStatus::Done);
        add("bb", vec![file("other.jpg", None, true)], TransferStatus::Done);
        let cut =
            add("aa", vec![file("c.mp4", None, true), file("d.zip", None, false)], TransferStatus::Cancelled);
        add("aa", vec![file("e.png", None, false)], TransferStatus::Running);

        let found: Vec<(u64, String)> =
            st.chat_files("aa").into_iter().map(|(id, _, f)| (id, f.name.clone())).collect();
        assert_eq!(found, [(cut, "c.mp4".into()), (old, "a.jpg".into()), (old, "b.pdf".into())]);
    }

    /// Hundreds of synced texts with one device leave the other chats as they were.
    #[test]
    fn a_busy_chat_does_not_push_the_others_out_of_the_history() {
        use super::{TransferDirection, TransferFile, TransferStatus, HISTORY_LIMIT};
        let mut st = fresh_state();
        let text = |words: String| TransferFile {
            origin: None,
            id: words.clone(),
            name: "message.txt".into(),
            size: 1,
            transferred: 1,
            finished: true,
            saved_path: None,
            text: Some(words),
        };
        let mut add = |peer: &str, words: String| {
            let files = vec![text(words)];
            st.add_transfer(TransferDirection::Sending, peer.into(), files, TransferStatus::Done);
        };
        add("quiet", "keep me".into());
        for n in 0..HISTORY_LIMIT + 20 {
            add("busy", n.to_string());
        }
        let json = st.history_json();
        let mut again = fresh_state();
        again.load_history(&json);
        let of = |peer: &str| again.transfers.iter().filter(|t| t.peer == peer).count();
        assert_eq!((of("quiet"), of("busy")), (1, HISTORY_LIMIT));
        assert_eq!(again.transfers[0].message_text(), Some("keep me"));
        assert_eq!(again.transfers[1].message_text(), Some("20"), "the oldest go");
        assert_eq!(again.transfers.last().unwrap().message_text(), Some("519"));

        // A message of a kind this version does not know leaves only itself out.
        let newer = json.replacen("\"status\":\"done\"", "\"status\":\"paused\"", 1);
        assert_ne!(newer, json);
        let mut older = fresh_state();
        older.load_history(&newer);
        assert_eq!(older.transfers.len(), HISTORY_LIMIT);
    }

    /// Pasted and picked files wait per chat, in order, each once, until taken out or sent.
    #[test]
    fn drafts_keep_each_chats_files_once_in_order() {
        use glidesend_core::model::{FileSource, QueuedFile};
        let mut st = fresh_state();
        let file = |path: &str| {
            QueuedFile::new(FileSource::Path {
                path: path.into(),
                display_name: path.rsplit('/').next().unwrap().into(),
                size: 1,
                mime_type: String::new(),
            })
        };
        let (a, b) = (file("/tmp/a.png"), file("/tmp/b.pdf"));
        st.stage("aa".into(), vec![a.clone(), b.clone()]);
        st.stage("aa".into(), vec![file("/tmp/a.png")]);
        st.stage("bb".into(), vec![file("/tmp/c.jpg")]);
        let names = |st: &super::AppState, peer: &str| -> Vec<String> {
            st.drafts
                .get(peer)
                .map(|d| d.iter().map(|f| f.source.display_name().to_string()).collect())
                .unwrap_or_default()
        };
        assert_eq!(names(&st, "aa"), ["a.png", "b.pdf"]);
        assert_eq!(names(&st, "bb"), ["c.jpg"]);
        st.unstage("aa", &a.id);
        assert_eq!(names(&st, "aa"), ["b.pdf"]);
        st.unstage("aa", &b.id);
        assert!(!st.drafts.contains_key("aa"));
    }

    /// The search inside one chat finds that chat's messages alone, oldest first, by their
    /// words or file names, and leaves the other chats out.
    #[test]
    fn chat_search_steps_through_one_chat() {
        use super::{TransferDirection, TransferFile, TransferStatus};
        let mut st = fresh_state();
        let file = |name: &str, text: Option<&str>| TransferFile {
            origin: None,
            id: name.into(),
            name: name.into(),
            size: 1,
            transferred: 1,
            finished: true,
            saved_path: None,
            text: text.map(Into::into),
        };
        let mut send = |peer: &str, f: TransferFile| {
            st.add_transfer(TransferDirection::Sending, peer.into(), vec![f], TransferStatus::Done)
        };
        let first = send("aa", file("Invoice March.pdf", None));
        let _other = send("bb", file("message.txt", Some("the invoice is late")));
        let _no = send("aa", file("message.txt", Some("see you tomorrow")));
        let second = send("aa", file("message.txt", Some("Did the INVOICE arrive?")));
        let arabic = send("aa", file("message.txt", Some("الفاتورة وصلت")));

        assert_eq!(st.chat_search("aa", " invoice "), [first, second]);
        assert_eq!(st.chat_search("aa", "فاتوره"), [arabic]);
        assert_eq!(st.chat_search("bb", "invoice").len(), 1);
        assert!(st.chat_search("aa", "i").is_empty());
        assert!(st.chat_search("aa", "nothing like it").is_empty());
    }

    #[test]
    fn chat_search_marks_what_it_found_in_the_words_own_spelling() {
        let wanted = super::fold_for_search("invoice");
        let parts = super::mark_matches("Invoice, then the INVOICE.", &wanted);
        let want: Vec<(String, bool)> =
            [("Invoice", true), (", then the ", false), ("INVOICE", true), (".", false)]
                .into_iter()
                .map(|(t, m)| (t.to_string(), m))
                .collect();
        assert_eq!(parts, want);
        let parts = super::mark_matches("وصلت الفاتورةُ امبارح", &super::fold_for_search("فاتوره"));
        assert_eq!(parts[1], ("فاتورةُ".to_string(), true));
        assert_eq!(super::mark_matches("no match", &wanted), [("no match".to_string(), false)]);
        assert_eq!(super::mark_matches("", ""), [(String::new(), false)]);
    }

    #[test]
    fn arabic_search_handles_combining_hamza_and_preserves_the_original_spelling() {
        let words = "ا\u{0655}رْسَال مَسْؤُولِيَّة رَئِيس";
        let wanted = super::fold_for_search("ارسال مسووليه رييس");
        assert_eq!(super::search_snippet(words, &wanted).as_deref(), Some(words));
        assert_eq!(super::fold_for_search("آثار"), super::fold_for_search("ا\u{0653}ثار"));
        assert_eq!(super::search_snippet("anything", ""), None);
    }

    #[test]
    fn a_search_finds_digits_accents_and_spaces_however_they_are_written() {
        use super::{fold_for_search as fold, found_in};
        assert_eq!(fold("٢٠٢٦ ۲۰۲۶"), "2026 2026");
        assert_eq!(fold("کتاب علی"), fold("كتاب علي"));
        assert_eq!(fold("Re\u{0301}sume\u{0301}.pdf"), fold("résumé.pdf"));
        assert_eq!(fold("Tiếng Việt"), "tieng viet");
        assert_eq!(fold("one\n  two\u{00A0}three"), "one two three");
        assert!(found_in("Invoice ٣.pdf", &fold("invoice 3")));
        assert!(!found_in("anything", ""));
        let parts = super::mark_matches("cafe\u{0301} at 6", &fold("café"));
        assert_eq!(parts, [("cafe\u{0301}".to_string(), true), (" at 6".to_string(), false)]);
    }

    /// A message shows once for its files, so a folder of photos leaves room for the others.
    #[test]
    fn a_folder_is_one_row_of_the_search() {
        use super::{HitKind, TransferDirection, TransferFile, TransferStatus};
        let mut st = fresh_state();
        let file = |name: String| TransferFile {
            origin: None,
            id: name.clone(),
            name,
            size: 1,
            transferred: 1,
            finished: true,
            saved_path: None,
            text: None,
        };
        let to = TransferDirection::Sending;
        let old = st.add_transfer(to, "aa".into(), vec![file("img plan.png".into())], TransferStatus::Done);
        let many = (0..300).map(|n| file(format!("IMG_{n}.jpg"))).collect();
        let folder = st.add_transfer(to, "aa".into(), many, TransferStatus::Done);
        let hits = st.search("img");
        assert_eq!(hits.iter().map(|h| h.transfer).collect::<Vec<_>>(), [Some(folder), Some(old)]);
        assert!(hits.iter().all(|h| h.kind == HitKind::File));
    }

    /// A long text stays readable in its message, and a send can go again after a restart from
    /// its words and the places its files were picked in.
    #[test]
    fn a_send_that_did_not_go_can_go_again_after_a_restart() {
        use super::{TransferDirection, TransferFile, TransferStatus};
        use glidesend_core::{FileSource, QueuedFile};
        let words = "كلمة ".repeat(3000);
        let long = QueuedFile::new(FileSource::from_text_message(words.clone()));
        assert_eq!(long.to_dto().preview, None, "too long for its request");
        let mut st = fresh_state();
        let to = TransferDirection::Sending;
        let add = |st: &mut AppState, q: &QueuedFile, status| {
            st.add_transfer(to, "aa".into(), vec![TransferFile::from_queued(q)], status)
        };
        add(&mut st, &long, TransferStatus::Queued);
        let photo = FileSource::Bytes {
            data: vec![1u8; 9].into(),
            display_name: "a.jpg".into(),
            mime_type: "image/jpeg".into(),
        };
        add(&mut st, &QueuedFile::new(photo.clone()).with_origin("/p/a.jpg".into()), TransferStatus::Failed);
        add(&mut st, &QueuedFile::new(photo.clone()), TransferStatus::Failed);
        add(&mut st, &long, TransferStatus::Done);

        let mut again = fresh_state();
        again.load_history(&st.history_json());
        assert_eq!(again.transfers[0].message_text(), Some(words.as_str()));
        let can: Vec<bool> = again.transfers.iter().map(|t| t.can_go_again()).collect();
        // Shared in by another app, the third has no place to be opened from any more.
        assert_eq!(can, [true, true, false, false]);
    }

    #[test]
    fn device_hits_alone_cannot_exceed_the_search_limit() {
        let mut st = fresh_state();
        for n in 0..=super::SEARCH_HITS {
            st.found(device(&format!("Phone {n:03}"), &format!("p{n}"), 10));
        }
        st.add_transfer(
            super::TransferDirection::Receiving,
            "p0".into(),
            vec![super::TransferFile {
                origin: None,
                id: "f".into(),
                name: "phone.pdf".into(),
                size: 0,
                transferred: 0,
                finished: true,
                saved_path: None,
                text: None,
            }],
            super::TransferStatus::Done,
        );
        assert_eq!(st.search("phone").len(), super::SEARCH_HITS);
    }

    #[test]
    fn a_long_text_shows_the_part_around_its_match() {
        let words = format!("{} the key word {}", "a ".repeat(60), "b ".repeat(60));
        let snippet = super::search_snippet(&words, "key").unwrap();
        assert!(snippet.starts_with('…') && snippet.ends_with('…'), "{snippet}");
        assert!(snippet.contains("the key word"));
        assert!(snippet.chars().count() < 100);
        assert_eq!(super::search_snippet("line one\nline two", "two").as_deref(), Some("line one line two"));
    }

    /// The share sheet offers the pinned chats first, then the newest chats, then the other
    /// favorites, each once, at most four, and only devices that can be reached.
    #[test]
    fn share_sheet_devices_are_pinned_then_newest_then_favorites() {
        use super::{TransferDirection, TransferStatus, SHARE_TARGETS};
        let mut st = fresh_state();
        assert!(st.share_targets().is_empty());
        for (name, key, ip) in [
            ("Phone", "aa", 10),
            ("Laptop", "bb", 11),
            ("Tablet", "cc", 12),
            ("Desk", "dd", 13),
            ("TV", "ee", 14),
        ] {
            st.found(device(name, key, ip));
        }
        let chat = |st: &mut AppState, key: &str, at: u64| {
            let id =
                st.add_transfer(TransferDirection::Sending, key.into(), Vec::new(), TransferStatus::Done);
            st.transfer_mut(id).unwrap().created = at;
        };
        chat(&mut st, "aa", 100);
        chat(&mut st, "bb", 300);
        chat(&mut st, "aa", 200);
        // A chat with a device this one cannot reach is left out.
        chat(&mut st, "gone", 400);
        assert!(st.toggle_favorite("ee"));
        assert!(st.toggle_favorite("dd"));
        st.pinned = vec!["cc".into(), "missing".into()];

        let keys: Vec<String> = st.share_targets().into_iter().map(|(k, _)| k).collect();
        assert_eq!(keys, ["cc", "bb", "aa", "dd"]);
        assert_eq!(keys.len(), SHARE_TARGETS);
        assert_eq!(st.share_targets()[0].1, "Tablet");

        // Pinning a chat that is also among the newest does not offer it twice.
        st.pinned = vec!["aa".into()];
        let keys: Vec<String> = st.share_targets().into_iter().map(|(k, _)| k).collect();
        assert_eq!(keys, ["aa", "bb", "dd", "ee"]);
    }

    #[test]
    fn favorites_keep_their_newest_address_and_survive_a_restart() {
        let mut st = fresh_state();
        st.found(device("Phone", "aa", 10));
        st.found(device("Laptop", "bb", 11));
        assert!(st.toggle_favorite("aa"));
        // A device nobody has seen cannot be a favorite.
        assert!(!st.toggle_favorite("unknown"));
        assert!(!st.is_favorite("unknown"));

        // The favorite moves to a new address; the favorite follows it.
        st.found(device("Phone", "aa", 20));
        assert_eq!(st.favorites["aa"].ip, IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20)));

        let saved = st.favorites_json();
        let mut restarted = fresh_state();
        restarted.load_favorites(&saved);
        assert!(restarted.is_favorite("aa"));
        assert!(!restarted.is_favorite("bb"));
        // Its chat can be opened before it shows up on the network again.
        assert_eq!(restarted.device("aa").map(|d| d.alias.as_str()), Some("Phone"));
        restarted.load_favorites("not json");
        assert_eq!(restarted.favorites.len(), 1);

        // The heart again takes it off.
        assert!(!restarted.toggle_favorite("aa"));
        assert!(restarted.favorites.is_empty());
    }

    /// After a restart the favorites are asked where they were last reached, until they are found.
    #[test]
    fn favorites_away_from_the_network_are_asked_at_their_last_address() {
        let mut st = fresh_state();
        for (alias, key, n) in [("Phone", "aa", 10), ("Laptop", "bb", 11), ("Tablet", "cc", 12)] {
            st.found(device(alias, key, n));
            assert!(key == "cc" || st.toggle_favorite(key));
        }
        assert!(st.absent_favorites().is_empty());

        let mut restarted = fresh_state();
        restarted.load_favorites(&st.favorites_json());
        let asked = |st: &AppState| st.absent_favorites().into_iter().map(|p| p.alias).collect::<Vec<_>>();
        assert_eq!(asked(&restarted), ["Phone", "Laptop"]);
        assert_eq!(restarted.absent_favorites()[0].ip, IpAddr::V4(Ipv4Addr::new(192, 168, 1, 10)));
        restarted.found(device("Phone", "aa", 10));
        assert_eq!(asked(&restarted), ["Laptop"]);
        // A Fast Mode network ends with its link: its addresses lead nowhere.
        restarted.favorites.get_mut("bb").unwrap().ip = IpAddr::V4(Ipv4Addr::new(192, 168, 49, 5));
        assert!(restarted.absent_favorites().is_empty());
    }

    #[test]
    fn a_sender_claiming_a_favorite_without_proof_is_marked_and_changes_nothing() {
        use super::{TransferDirection, TransferStatus};
        let mut st = fresh_state();
        st.found(device("Laptop", "aa", 10));
        assert!(st.toggle_favorite("aa"));
        st.remember(device("Phone", "cc", 12));

        // Someone else claims both, from another address, with no certificate for them.
        assert!(st.note_sender(device("Impostor", "aa", 66), false));
        assert!(!st.note_sender(device("Impostor", "cc", 66), false));
        let where_sends_go = |st: &AppState, key: &str| st.device(key).map(|d| (d.alias.clone(), d.ip));
        let at = |n| IpAddr::V4(Ipv4Addr::new(192, 168, 1, n));
        assert_eq!(st.favorites["aa"].ip, at(10));
        assert!(!st.contacts.contains_key("aa"), "the claimant was saved as a contact");
        assert_eq!(where_sends_go(&st, "cc"), Some(("Phone".into(), at(12))));

        // The favorite itself, proving it, moves as before; so does a contact.
        assert!(!st.note_sender(device("Laptop", "aa", 30), true));
        assert_eq!(st.favorites["aa"].ip, at(30));
        assert!(!st.note_sender(device("Phone", "cc", 31), true));
        assert_eq!(where_sends_go(&st, "cc"), Some(("Phone".into(), at(31))));
        // A device seen for the first time is remembered, proven or not.
        assert!(!st.note_sender(device("New", "dd", 40), false));
        assert_eq!(where_sends_go(&st, "dd"), Some(("New".into(), at(40))));

        // The mark stays with the transfer after a restart.
        let id =
            st.add_transfer(TransferDirection::Receiving, "aa".into(), Vec::new(), TransferStatus::Declined);
        st.transfer_mut(id).unwrap().unverified = true;
        let mut restarted = fresh_state();
        restarted.load_history(&st.history_json());
        assert!(restarted.transfers.iter().any(|t| t.peer == "aa" && t.unverified));
    }

    /// A contact that once proved its certificate is marked, like a favorite, when a request
    /// claims it without proof, after a restart too. One that never proved it is not.
    #[test]
    fn a_contact_that_proved_itself_once_is_not_claimed_quietly() {
        use super::{TransferDirection, TransferStatus};
        let mut st = fresh_state();
        st.remember(device("Phone", "cc", 12));
        assert!(!st.note_sender(device("Impostor", "cc", 66), false), "never proven: not marked");
        assert!(!st.note_sender(device("Phone", "cc", 12), true));
        assert!(st.note_sender(device("Impostor", "cc", 66), false));
        st.add_transfer(TransferDirection::Receiving, "cc".into(), Vec::new(), TransferStatus::Done);
        let mut restarted = fresh_state();
        restarted.load_history(&st.history_json());
        assert!(restarted.note_sender(device("Impostor", "cc", 66), false));
        assert_eq!(restarted.device("cc").map(|d| d.alias.as_str()), Some("Phone"));
    }

    #[test]
    fn picked_chats_are_deleted_pinned_and_made_favorites_together() {
        use super::{TransferDirection, TransferStatus};
        let mut st = fresh_state();
        for (alias, key) in [("Old phone", "aa"), ("Laptop", "bb"), ("Tablet", "cc"), ("TV", "dd")] {
            st.remember(device(alias, key, 10));
            st.add_transfer(TransferDirection::Receiving, key.into(), Vec::new(), TransferStatus::Done);
        }
        let keys = |list: &[&str]| list.iter().map(|k| k.to_string()).collect::<Vec<_>>();

        // Favorites: all on when any was off, all off once all were on.
        assert!(st.toggle_favorite("aa"));
        assert!(st.toggle_favorites(&keys(&["aa", "bb"])));
        assert!(st.is_favorite("aa") && st.is_favorite("bb"));
        assert!(!st.toggle_favorites(&keys(&["aa", "bb"])));
        assert!(!st.is_favorite("aa") && !st.is_favorite("bb"));

        // Pins: the latest pinned on top, in the order picked; unpinned together.
        assert!(st.toggle_pins(&keys(&["cc"])));
        assert!(st.toggle_pins(&keys(&["aa", "bb"])));
        assert_eq!(st.pinned, keys(&["aa", "bb", "cc"]));
        assert!(st.toggle_pins(&keys(&["bb", "dd"])), "one of them was not pinned");
        assert_eq!(st.pinned, keys(&["dd", "aa", "bb", "cc"]));
        assert!(!st.toggle_pins(&keys(&["aa", "dd"])));
        assert_eq!(st.pinned, keys(&["bb", "cc"]));

        // Deleting: the messages go, and so do the pin and automatic copying; a device known
        // only from its chat leaves the list (and its open chat closes), a favorite and a
        // device on the network stay.
        assert!(st.toggle_auto_copy("bb"));
        assert!(st.toggle_favorite("cc"));
        st.found(device("TV", "dd", 11));
        st.open_chat = Some("bb".into());
        let words = glidesend_core::FileSource::from_text_message("not sent yet");
        st.stage("bb".into(), vec![glidesend_core::QueuedFile::new(words)]);
        let gone = st.delete_chats(&keys(&["bb", "cc", "dd"]));
        assert!(st.drafts.is_empty(), "what waited to be sent there went with its chat");
        assert_eq!(gone, 1);
        assert!(st.device("bb").is_none() && st.open_chat.is_none());
        assert!(st.device("cc").is_some() && st.device("dd").is_some());
        assert!(!st.transfers.iter().any(|t| ["bb", "cc", "dd"].contains(&t.peer.as_str())));
        assert!(st.transfers.iter().any(|t| t.peer == "aa"), "a chat not picked is left alone");
        assert!(st.pinned.is_empty() && !st.auto_copy.contains("bb"));
    }

    #[test]
    fn clearing_a_chat_forgets_a_device_known_only_from_it() {
        use super::{TransferDirection, TransferStatus};
        let mut st = fresh_state();
        for (alias, key) in [("Old phone", "aa"), ("Laptop", "bb"), ("Tablet", "cc")] {
            st.remember(device(alias, key, 10));
            st.add_transfer(TransferDirection::Receiving, key.into(), Vec::new(), TransferStatus::Done);
        }
        assert!(st.toggle_favorite("bb"));
        st.found(device("Tablet", "cc", 10));

        // Known only from its chat: gone from the list at once, as after a restart before.
        assert!(st.clear_chat("aa"));
        assert!(st.device("aa").is_none());
        // A favorite stays, and so does a device on the network now.
        assert!(!st.clear_chat("bb"));
        assert!(st.device("bb").is_some());
        st.clear_chat("cc");
        assert!(st.device("cc").is_some());

        // A restart shows the same list.
        let mut restarted = fresh_state();
        restarted.load_history(&st.history_json());
        restarted.load_favorites(&st.favorites_json());
        assert!(restarted.device("aa").is_none());
        assert!(restarted.device("bb").is_some());
    }

    /// A device that did not answer one send is not asked again, two minutes each, about the
    /// sends queued behind it: they end the same way, each with its Retry. Sends to another
    /// device and sends already under way are left alone.
    fn queued_send(st: &mut AppState, peer: &str, files: usize) -> u64 {
        use super::{TransferDirection, TransferFile, TransferStatus};
        use glidesend_core::{FileSource, QueuedFile};
        let source = |i| {
            QueuedFile::new(FileSource::Bytes {
                data: vec![1u8; 10].into(),
                display_name: format!("{i}.bin"),
                mime_type: "application/octet-stream".into(),
            })
        };
        let sources: Vec<QueuedFile> = (0..files).map(source).collect();
        let list = sources.iter().map(TransferFile::from_queued).collect();
        let id = st.add_transfer(TransferDirection::Sending, peer.into(), list, TransferStatus::Queued);
        st.transfer_mut(id).unwrap().sources = sources;
        id
    }

    /// The receiver answers the send `id` that it wants a PIN.
    fn wants_pin(st: &mut AppState, id: u64) {
        let t = st.transfer_mut(id).unwrap();
        t.status = super::TransferStatus::Failed;
        t.pin_required = true;
        st.ask_pin(id);
    }

    /// Photos and their caption to a device with a PIN: one window, and its PIN goes with all.
    #[test]
    fn one_pin_serves_every_send_that_waits_for_it() {
        use super::TransferStatus;
        let mut st = fresh_state();
        let [photos, caption, last] = [(); 3].map(|()| queued_send(&mut st, "mac", 1));
        assert_eq!(st.next_send("mac"), Some(photos));
        wants_pin(&mut st, photos);
        assert_eq!(st.next_send("mac"), None, "the others wait for the PIN");

        // Another device asks meanwhile: its window comes after this one.
        let other = queued_send(&mut st, "tablet", 1);
        wants_pin(&mut st, other);
        assert_eq!(st.pin_for, Some(photos), "the open window stays");
        assert_eq!(st.next_send("tablet"), None);

        // The PIN is typed: the send it was asked for goes first, still before the others.
        st.next_pin();
        assert_eq!(st.pin_for, Some(other));
        assert!(st.queue_again(photos, Some("2468".into())));
        assert_eq!(st.next_send("mac"), Some(photos));
        st.transfer_mut(photos).unwrap().status = TransferStatus::Done;
        st.share_pin("mac", "2468");
        for id in [caption, last] {
            assert_eq!(st.next_send("mac"), Some(id));
            let t = st.transfer_mut(id).unwrap();
            assert_eq!(t.pin.as_deref(), Some("2468"));
            t.status = TransferStatus::Done;
        }
        assert_eq!(st.transfer(other).unwrap().pin, None, "another device's PIN is its own");
    }

    /// Closing the PIN window ends the sends that waited with it, each with its own button.
    #[test]
    fn a_closed_pin_window_leaves_no_send_waiting() {
        use super::TransferStatus;
        let mut st = fresh_state();
        let first = queued_send(&mut st, "mac", 1);
        let second = queued_send(&mut st, "mac", 1);
        let other = queued_send(&mut st, "tablet", 1);
        wants_pin(&mut st, first);
        wants_pin(&mut st, other);
        st.close_pin();
        assert_eq!(st.pin_for, Some(other), "the next device's window opens");
        let t = st.transfer(second).unwrap();
        assert_eq!((t.status, t.pin_required), (TransferStatus::Failed, true));
        let later = queued_send(&mut st, "mac", 1);
        assert_eq!(st.next_send("mac"), Some(later), "a new send is not held");
        // A message deleted with its question open holds nothing either.
        st.delete_transfer(other);
        let later = queued_send(&mut st, "tablet", 1);
        assert_eq!(st.next_send("tablet"), Some(later));
    }

    /// A send that goes on by itself after its connection broke still has its PIN.
    #[test]
    fn a_send_that_goes_on_keeps_its_pin() {
        let mut st = fresh_state();
        let id = queued_send(&mut st, "mac", 1);
        let t = st.transfer_mut(id).unwrap();
        t.pin = Some("2468".into());
        t.status = super::TransferStatus::Failed;
        assert!(st.queue_again(id, None));
        assert_eq!(st.transfer(id).unwrap().pin.as_deref(), Some("2468"));
        assert!(!st.history_json().contains("2468"), "never on disk");
    }

    /// Retry tapped while the cancelled try winds down starts once that has ended.
    #[test]
    fn a_retry_waits_for_the_cancelled_try_to_end() {
        use super::TransferStatus;
        use glidesend_core::UploadProgressEvent;
        let mut st = fresh_state();
        let id = queued_send(&mut st, "mac", 1);
        let t = st.transfer_mut(id).unwrap();
        t.cancel = Some(Default::default());
        t.status = TransferStatus::Cancelled;
        assert!(st.queue_again(id, None));
        assert_eq!(st.next_send("mac"), None, "the cancelled try still runs");
        let t = st.transfer_mut(id).unwrap();
        let file_id = t.files[0].id.clone();
        t.apply_upload_event(
            UploadProgressEvent::FileStarted { file_id, file_name: "f".into(), total_bytes: 10 },
            std::time::Instant::now(),
        );
        assert_eq!(t.status, TransferStatus::Queued, "what the cancelled try says changes nothing");
        t.cancel = None;
        assert_eq!(st.next_send("mac"), Some(id));
    }

    /// A file that is gone here keeps its place in the message, and sizes are those of now.
    #[test]
    fn a_file_that_cannot_be_read_stays_for_retry() {
        use super::TransferStatus;
        use glidesend_core::UploadProgressEvent;
        let mut st = fresh_state();
        let id = queued_send(&mut st, "mac", 3);
        let t = st.transfer_mut(id).unwrap();
        t.begin_try();
        t.status = TransferStatus::Asking;
        let ids: Vec<String> = t.files.iter().map(|f| f.id.clone()).collect();
        let now = std::time::Instant::now();
        t.apply_upload_event(UploadProgressEvent::SizesChanged(vec![(ids[0].clone(), 70)]), now);
        t.apply_upload_event(UploadProgressEvent::FilesUnread(vec![ids[1].clone()]), now);
        let taken = UploadProgressEvent::ReceiverAccepted { file_ids: vec![ids[0].clone()], resumable: true };
        t.apply_upload_event(taken, now);
        let left: Vec<&str> = t.files.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(left, [&ids[0], &ids[1]], "only the declined one leaves");
        assert_eq!((t.total_bytes(), t.skipped, t.sources.len()), (80, 1, 2));
    }

    /// The index and the count of finished files always say what a look through them all would.
    #[test]
    fn the_file_index_agrees_with_a_full_count() {
        let mut st = fresh_state();
        let id = queued_send(&mut st, "mac", 300);
        let t = st.transfer_mut(id).unwrap();
        let ids: Vec<String> = t.files.iter().map(|f| f.id.clone()).collect();
        let mut seed = 7usize;
        for step in 0..4000 {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345) % (1 << 31);
            let wanted = &ids[(seed >> 8) % ids.len()];
            let at = t.files.iter().position(|f| &f.id == wanted);
            let found = t.file_mut(wanted);
            assert_eq!(found.as_ref().map(|f| &f.id), at.map(|_| wanted), "step {step}");
            if let Some(f) = found {
                f.finished = true;
            }
            // Files leave: declined by the receiver, or deleted.
            if step % 97 == 0 && t.files.len() > 5 {
                t.files.remove((seed >> 4) % t.files.len());
            }
            assert_eq!(t.all_finished(), t.files.iter().all(|f| f.finished), "step {step}");
        }
        assert!(t.all_finished());
    }

    /// Events about 40,000 files take a moment, not half a minute of the screen's thread.
    #[test]
    fn many_files_are_followed_without_looking_through_them_all() {
        use glidesend_core::UploadProgressEvent;
        let mut st = fresh_state();
        let id = queued_send(&mut st, "mac", 40_000);
        let t = st.transfer_mut(id).unwrap();
        t.status = super::TransferStatus::Running;
        let ids: Vec<String> = t.files.iter().map(|f| f.id.clone()).collect();
        let now = std::time::Instant::now();
        for file_id in ids {
            t.apply_upload_event(UploadProgressEvent::FileFinished { file_id }, now);
            t.file_event_due(t.status, now);
        }
        assert!(t.all_finished() && t.finished.is_some());
        assert!(now.elapsed() < std::time::Duration::from_secs(5), "took {:?}", now.elapsed());
    }

    #[test]
    fn sends_queued_for_a_device_that_did_not_answer_end_with_it() {
        use super::{TransferDirection, TransferFile, TransferStatus};
        use glidesend_core::{FileSource, QueuedFile};
        let queued = |st: &mut AppState, peer: &str, status: TransferStatus| {
            let source = QueuedFile::new(FileSource::Bytes {
                data: vec![1u8; 10].into(),
                display_name: "f.bin".into(),
                mime_type: "application/octet-stream".into(),
            });
            let id = st.add_transfer(
                TransferDirection::Sending,
                peer.into(),
                vec![TransferFile::from_queued(&source)],
                status,
            );
            st.transfer_mut(id).unwrap().sources = vec![source];
            id
        };
        let mut st = fresh_state();
        let first = queued(&mut st, "mac", TransferStatus::Failed);
        let second = queued(&mut st, "mac", TransferStatus::Queued);
        let third = queued(&mut st, "mac", TransferStatus::Queued);
        let other = queued(&mut st, "tablet", TransferStatus::Queued);
        let received =
            st.add_transfer(TransferDirection::Receiving, "mac".into(), vec![], TransferStatus::Asking);

        assert_eq!(st.end_queued_sends("mac", "Mac didn't answer within 2 minutes"), 2);
        for id in [second, third] {
            let t = st.transfer(id).unwrap();
            assert_eq!(t.status, TransferStatus::Failed);
            assert_eq!(t.error.as_deref(), Some("Mac didn't answer within 2 minutes"));
            // What Retry needs is still there.
            assert_eq!(t.sources.len(), 1);
            assert!(!t.status.is_active());
        }
        assert_eq!(st.transfer(other).unwrap().status, TransferStatus::Queued);
        assert_eq!(st.transfer(received).unwrap().status, TransferStatus::Asking);
        assert_eq!(st.transfer(first).unwrap().error, None);
        // Nothing left to end.
        assert_eq!(st.end_queued_sends("mac", "again"), 0);
    }

    /// A name the user gives a device is the one shown, found and sorted by, and its own stays
    /// known; a sender that only claims to be that device is told apart.
    #[test]
    fn a_device_goes_by_the_name_given_here() {
        let mut st = fresh_state();
        st.found(device("SM-X910", "aa", 10));
        st.found(device("Mac", "bb", 11));
        st.name_device("aa", "  My tablet ");
        assert_eq!(st.alias_of("aa"), "My tablet");
        assert_eq!(st.own_name_of("aa").as_deref(), Some("SM-X910"));
        assert_eq!((st.alias_of("bb").as_str(), st.own_name_of("bb")), ("Mac", None));
        for words in ["tablet", "x910"] {
            let hits = st.search(words);
            assert_eq!(hits.iter().map(|h| h.label.as_str()).collect::<Vec<_>>(), ["My tablet"], "{words}");
        }
        assert_eq!(st.forward_targets("")[1].1, "My tablet");
        assert!(st.note_sender(device("Mine", "aa", 66), false), "a claim to it is marked");
        assert!(!st.note_sender(device("SM-X910", "aa", 10), true));

        let mut again = fresh_state();
        again.load_device_names(&st.device_names_json());
        assert_eq!(again.device_names, st.device_names);
        again.load_device_names("not json");
        // Typed empty, or as its own name: back to that.
        st.name_device("aa", " ");
        again.found(device("SM-X910", "aa", 10));
        again.name_device("aa", "SM-X910");
        assert!(st.device_names.is_empty() && again.device_names.is_empty());
        assert_eq!(st.alias_of("aa"), "SM-X910");
    }

    /// The folder picked for a device is where a request of its goes, when its certificate proves
    /// it is that device and the folder is there.
    #[test]
    fn a_device_keeps_the_folder_picked_for_it() {
        use super::{TransferDirection, TransferStatus};
        let mut st = fresh_state();
        let picked = crate::savefolder::Picked { dir: "/films".into(), tree: Some("content://films".into()) };
        st.device_folders.insert("aa".into(), picked.clone());
        let mut again = fresh_state();
        again.load_device_folders("not json");
        again.load_device_folders(&st.device_folders_json());
        assert_eq!(again.device_folders, st.device_folders);
        assert!(st.save_folders().contains(&picked), "its files open through it");

        let id =
            st.add_transfer(TransferDirection::Receiving, "aa".into(), Vec::new(), TransferStatus::Asking);
        assert_eq!(st.own_folder_of(st.transfer(id).unwrap()), None);
        st.transfer_mut(id).unwrap().proven = true;
        assert_eq!(st.own_folder_of(st.transfer(id).unwrap()), Some(&picked));
        st.device_folders_away.insert("aa".into());
        assert_eq!(st.own_folder_of(st.transfer(id).unwrap()), None);
    }

    /// A file that was here before a transfer belongs to both messages: the older one keeps it,
    /// and it counts once when both are deleted.
    #[test]
    fn a_file_that_was_here_belongs_to_both_messages() {
        use super::{TransferDirection, TransferFile, TransferStatus};
        let mut st = fresh_state();
        let file = |id: &str| TransferFile {
            id: id.into(),
            name: "a.jpg".into(),
            size: 9,
            transferred: 0,
            finished: false,
            saved_path: None,
            text: None,
            origin: None,
        };
        let at = std::path::PathBuf::from("/in/a.jpg");
        let add = |st: &mut AppState, id: &str| {
            st.add_transfer(TransferDirection::Receiving, "aa".into(), vec![file(id)], TransferStatus::Asking)
        };
        let first = add(&mut st, "1");
        st.transfer_mut(first).unwrap().arrived(std::time::Instant::now());
        st.transfer_mut(first).unwrap().files[0].saved_path = Some(at.clone());
        let second = add(&mut st, "2");
        let t = st.transfer_mut(second).unwrap();
        t.here.insert("2".into(), at.clone());
        t.show_what_is_here(std::time::Instant::now());
        assert_eq!(
            (t.status, t.already, t.files[0].saved_path.as_ref()),
            (TransferStatus::Done, 1, Some(&at))
        );
        st.take_places(second);
        assert_eq!(st.transfer(first).unwrap().files[0].saved_path.as_ref(), Some(&at));
        assert_eq!(AppState::received_files(&st.transfers), (vec![(at, 0)], 9));
        let known = st.known_copies();
        assert_eq!((known.len(), known[0].name.as_str(), known[0].size), (1, "a.jpg", 9));
    }

    /// A device chosen in its chat's menu is received from without asking in every Quick Save
    /// mode, alongside the favorites in Favorites mode, and stays chosen after a restart.
    #[test]
    fn a_device_chosen_in_its_chat_is_received_from_without_asking() {
        let mut st = fresh_state();
        st.found(device("Phone", "aa", 10));
        st.found(device("Tablet", "bb", 11));
        st.toggle_favorite("aa");
        assert!(st.toggle_trusted("bb"));
        st.quick_save = QuickSave::Off;
        assert_eq!(st.quick_save_fingerprints(), vec!["bb".to_string()]);
        st.quick_save = QuickSave::Favorites;
        assert_eq!(st.quick_save_fingerprints(), vec!["aa".to_string(), "bb".to_string()]);
        // A favorite that is also chosen is listed once.
        assert!(st.toggle_trusted("aa"));
        assert_eq!(st.quick_save_fingerprints(), vec!["aa".to_string(), "bb".to_string()]);

        let mut again = fresh_state();
        again.load_trusted(&st.trusted_json());
        assert!(again.is_trusted("aa") && again.is_trusted("bb"));
        assert_eq!(again.quick_save_fingerprints(), vec!["aa".to_string(), "bb".to_string()]);

        // Asked again: back to the favorites only, and then nobody.
        assert!(!st.toggle_trusted("bb"));
        assert_eq!(st.quick_save_fingerprints(), vec!["aa".to_string()]);
        assert!(!st.toggle_trusted("aa"));
        st.quick_save = QuickSave::Off;
        assert!(st.quick_save_fingerprints().is_empty());
        again.load_trusted("not json");
        assert_eq!(again.trusted.len(), 2);
    }

    #[test]
    fn quick_save_lets_in_favorites_only_in_favorites_mode() {
        let mut st = fresh_state();
        st.found(device("Phone", "aa", 10));
        st.toggle_favorite("aa");
        st.quick_save = QuickSave::Off;
        assert!(!st.accepts_everyone());
        assert!(st.quick_save_fingerprints().is_empty());
        st.quick_save = QuickSave::Favorites;
        assert!(!st.accepts_everyone());
        assert_eq!(st.quick_save_fingerprints(), vec!["aa".to_string()]);
        st.quick_save = QuickSave::On;
        assert!(st.accepts_everyone());
        assert!(st.quick_save_fingerprints().is_empty());
        for mode in [QuickSave::Off, QuickSave::Favorites, QuickSave::On] {
            assert_eq!(QuickSave::parse(mode.as_str()), Some(mode));
        }
        for mode in [SendMode::Single, SendMode::Multiple] {
            assert_eq!(SendMode::parse(mode.as_str()), Some(mode));
        }
    }

    #[test]
    fn a_message_is_one_text_and_arrives_when_accepted() {
        use super::{TransferDirection, TransferFile, TransferStatus};
        use glidesend_core::FileDto;
        let text = |id: &str, preview: Option<&str>, kind: &str| {
            TransferFile::from_dto(&FileDto {
                id: id.into(),
                file_name: format!("{id}.txt"),
                size: 5,
                file_type: kind.into(),
                sha256: None,
                preview: preview.map(str::to_string),
                modified: None,
                metadata: None,
            })
        };
        let mut st = fresh_state();
        let message = st.add_transfer(
            TransferDirection::Receiving,
            "aa".into(),
            vec![text("m", Some("hello"), "text/plain")],
            TransferStatus::Asking,
        );
        let two = st.add_transfer(
            TransferDirection::Receiving,
            "aa".into(),
            vec![text("a", Some("one"), "text/plain"), text("b", Some("two"), "text/plain")],
            TransferStatus::Asking,
        );
        let file = st.add_transfer(
            TransferDirection::Receiving,
            "aa".into(),
            vec![text("f", Some("not shown"), "application/octet-stream")],
            TransferStatus::Asking,
        );
        assert_eq!(st.transfer_mut(message).unwrap().message_text(), Some("hello"));
        assert_eq!(st.transfer_mut(two).unwrap().message_text(), None);
        assert_eq!(st.transfer_mut(file).unwrap().message_text(), None);

        let t = st.transfer_mut(message).unwrap();
        t.arrived(std::time::Instant::now());
        assert_eq!(t.status, TransferStatus::Done);
        assert!(t.files.iter().all(|f| f.finished && f.transferred == f.size));
        assert!(t.finished.is_some());
    }

    /// A device that comes on the network says so in its chat once, however often it announces
    /// itself; one that stops answering leaves the list and its chat says it left. Both lines are
    /// kept for a device with history and dropped for one only ever seen on the network.
    #[test]
    fn a_device_joining_and_leaving_is_kept_in_its_chat() {
        use super::{TransferDirection, TransferStatus};
        let mut st = fresh_state();
        let phone = device("S24", "phone", 20);
        let stranger = device("Laptop", "stranger", 30);
        st.found(phone.clone());
        st.found(phone.clone());
        st.found(stranger.clone());
        let lines = |st: &AppState, key: &str| -> Vec<bool> {
            st.presence_events.iter().filter(|e| e.peer == key).map(|e| e.online).collect()
        };
        assert_eq!(lines(&st, "phone"), [true]);

        assert!(st.went_away("phone"));
        assert!(!st.peers.contains_key("phone"));
        assert!(!st.went_away("phone"), "it was gone already");
        assert_eq!(lines(&st, "phone"), [true, false]);
        st.found(phone.clone());
        assert_eq!(lines(&st, "phone"), [true, false, true]);
        assert!(st.presence_events.windows(2).all(|w| w[0].created <= w[1].created));

        // Only the phone has history (a transfer, sent while it was only on the network); the
        // stranger's lines are not saved. Going away, the phone stays in the list; the stranger
        // does not.
        st.add_transfer(TransferDirection::Sending, "phone".into(), Vec::new(), TransferStatus::Done);
        assert!(st.history_json().contains("\"alias\":\"S24\""), "the phone is saved while online");
        assert!(st.went_away("phone") && st.went_away("stranger"));
        assert_eq!(st.device("phone").map(|d| d.alias.as_str()), Some("S24"));
        assert!(st.device("stranger").is_none());
        st.found(phone.clone());
        let mut restarted = fresh_state();
        restarted.load_history(&st.history_json());
        assert_eq!(lines(&restarted, "phone"), [true, false, true, false, true]);
        assert_eq!(restarted.device("phone").map(|d| d.alias.as_str()), Some("S24"));
        assert!(lines(&restarted, "stranger").is_empty());

        // A history from before 0.5.17, with no such lines, still loads.
        let old = st.history_json().replace(",\"presence\":[", ",\"x\":[");
        let mut older = fresh_state();
        older.load_history(&old);
        assert!(older.presence_events.is_empty());
        assert_eq!(older.transfers.len(), 1);

        // Clearing the chat clears its lines.
        st.clear_chat("phone");
        assert!(lines(&st, "phone").is_empty());
    }

    /// Only a device quiet for long enough is asked whether it is still there, and never one in
    /// a transfer with this one; a device heard during the ask is not counted as gone.
    #[test]
    fn only_quiet_devices_are_asked_whether_they_are_there() {
        use super::{TransferDirection, TransferStatus};
        use std::time::{Duration, Instant};
        let mut st = fresh_state();
        for (name, octet) in [("a", 1), ("b", 2), ("c", 3)] {
            st.found(device(name, name, octet));
        }
        let now = Instant::now();
        let (quiet, open_quiet) = (Duration::from_secs(20), Duration::from_secs(5));
        assert!(st.quiet_peers(now, quiet, open_quiet).is_empty(), "all were just heard");

        let keys = |st: &AppState, at| -> Vec<String> {
            st.quiet_peers(at, quiet, open_quiet).into_iter().map(|p| p.fingerprint).collect()
        };
        // The device whose chat is open is asked sooner.
        st.open_chat = Some("a".into());
        assert_eq!(keys(&st, now + Duration::from_secs(8)), ["a"]);
        st.open_chat = None;
        let later = now + Duration::from_secs(30);
        assert_eq!(keys(&st, later), ["a", "b", "c"]);
        st.add_transfer(TransferDirection::Receiving, "b".into(), Vec::new(), TransferStatus::Running);
        assert_eq!(keys(&st, later), ["a", "c"]);

        let asked = Instant::now();
        assert!(!st.heard_since("c", asked));
        st.found(device("c", "c", 3));
        assert!(st.heard_since("c", asked));
        assert_eq!(keys(&st, asked + Duration::from_secs(5)), Vec::<String>::new());
    }

    /// A failure saved before 0.5.18 named another app; it comes back in today's words.
    #[test]
    fn an_old_failure_comes_back_in_todays_words() {
        use super::{TransferDirection, TransferStatus};
        let mut st = fresh_state();
        let id = st.add_transfer(TransferDirection::Sending, "p".into(), Vec::new(), TransferStatus::Failed);
        st.transfer_mut(id).unwrap().error = Some(
            "Couldn't reach the device. Make sure GlideSend or LocalSend is open on it and it is on the same Wi-Fi."
                .into(),
        );
        let mut restarted = fresh_state();
        restarted.load_history(&st.history_json());
        let error = restarted.transfers[0].error.clone().unwrap_or_default();
        assert!(!error.contains("LocalSend") && error.starts_with("Couldn't reach the device."), "{error}");
    }

    /// "You joined" and "You left" come once per change, show in a chat from its first line on,
    /// and are kept with the history.
    #[test]
    fn this_device_joining_and_leaving_shows_in_its_chats() {
        use super::{TransferDirection, TransferStatus};
        let mut st = fresh_state();
        assert!(!st.me_present(false), "a device that never joined cannot leave");
        assert!(st.me_present(true));
        assert!(!st.me_present(true), "already on");
        // A chat that starts later does not show the earlier line.
        let now = super::unix_now();
        st.my_presence[0].created = now - 100;
        let id =
            st.add_transfer(TransferDirection::Sending, "phone".into(), Vec::new(), TransferStatus::Done);
        st.transfer_mut(id).unwrap().created = now - 50;
        assert!(st.chat_presence("phone").is_empty());
        st.my_presence[0].created = now - 50;
        assert!(st.me_present(false));
        let mine = |st: &AppState| -> Vec<bool> {
            st.chat_presence("phone").iter().filter(|e| e.is_mine()).map(|e| e.online).collect()
        };
        assert_eq!(mine(&st), [true, false]);
        // A chat with nothing in it shows none of them.
        assert!(st.chat_presence("nobody").is_empty());

        st.remember(device("S24", "phone", 20));
        let mut restarted = fresh_state();
        restarted.load_history(&st.history_json());
        assert_eq!(mine(&restarted), [true, false]);
        // The last run ended on a "You left": nothing to add.
        restarted.ended_unseen(Some(now + 5));
        assert_eq!(mine(&restarted), [true, false]);
        // After a restart the first change is noted again.
        assert!(restarted.me_present(true));

        // A run that quit while seen gets its "You left" from when it was last up.
        let mut after_quit = fresh_state();
        after_quit.load_history(&restarted.history_json());
        let joined = after_quit.my_presence.last().unwrap().created;
        after_quit.ended_unseen(Some(joined + 20));
        assert_eq!(mine(&after_quit), [true, false, true, false]);
        assert_eq!(after_quit.my_presence.last().unwrap().created, joined + 20);
        // A stamp from before that join says nothing about when it ended.
        let mut no_stamp = fresh_state();
        no_stamp.load_history(&restarted.history_json());
        no_stamp.ended_unseen(Some(joined - 1));
        no_stamp.ended_unseen(None);
        assert_eq!(mine(&no_stamp), [true, false, true]);
    }

    /// With "Copy texts automatically" on for a device, its texts are taken without asking
    /// (a long one sent as a file up to the limit) and go to the clipboard once here; files and
    /// other devices' texts are left alone.
    #[test]
    fn a_device_whose_texts_are_copied_gets_them_to_the_clipboard() {
        use super::{
            Clip, ClipJob, TransferDirection, TransferFile, TransferStatus, AUTO_COPY_MAX, LONG_TEXT_NAME,
        };
        use std::path::PathBuf;
        use std::time::Instant;
        let file = |name: &str, size: u64, text: Option<&str>| TransferFile {
            origin: None,
            id: name.into(),
            name: name.into(),
            size,
            transferred: 0,
            finished: false,
            saved_path: None,
            text: text.map(str::to_string),
        };
        let mut st = fresh_state();
        assert!(st.toggle_auto_copy("phone"));
        let asking = |st: &mut AppState, peer: &str, files: Vec<TransferFile>| {
            let id =
                st.add_transfer(TransferDirection::Receiving, peer.into(), files, TransferStatus::Asking);
            let t = st.transfer_mut(id).unwrap();
            t.answer = Some(tokio::sync::oneshot::channel().0);
            t.proven = true;
            id
        };
        // Anyone can claim the phone's fingerprint: a text whose sender did not prove it with
        // its certificate is asked about, and never copied.
        let claimed = asking(&mut st, "phone", vec![file("message.txt", 3, Some("pay"))]);
        st.transfer_mut(claimed).unwrap().proven = false;
        let short = asking(&mut st, "phone", vec![file("message.txt", 5, Some("hello"))]);
        let long = asking(&mut st, "phone", vec![file(LONG_TEXT_NAME, 2_000_000, None)]);
        let huge = asking(&mut st, "phone", vec![file(LONG_TEXT_NAME, AUTO_COPY_MAX + 1, None)]);
        let photo = asking(&mut st, "phone", vec![file("a.jpg", 10, None)]);
        let other = asking(&mut st, "laptop", vec![file("message.txt", 2, Some("hi"))]);
        assert_eq!(st.texts_to_take(), [short, long]);
        let _ = (huge, photo, other);
        st.transfer_mut(claimed).unwrap().arrived(Instant::now());
        st.note_text_arrived(claimed);
        assert_eq!(st.transfer(claimed).unwrap().clip, Clip::None);

        // The short text arrives with its request; the long one once its file is saved.
        st.transfer_mut(short).unwrap().arrived(Instant::now());
        st.note_text_arrived(short);
        {
            let t = st.transfer_mut(long).unwrap();
            t.files[0].saved_path = Some(PathBuf::from("/d/message.txt"));
            t.arrived(Instant::now());
        }
        st.note_text_arrived(long);
        st.transfer_mut(other).unwrap().arrived(Instant::now());
        st.note_text_arrived(other);
        assert!(st.has_clip_waiting());
        let jobs = st.take_clip_jobs();
        assert_eq!(
            jobs,
            vec![
                (short, ClipJob::Text("hello".into())),
                (long, ClipJob::File(PathBuf::from("/d/message.txt")))
            ]
        );
        assert!(!st.has_clip_waiting() && st.take_clip_jobs().is_empty(), "each text is copied once");
        st.clip_done(short, true);
        st.clip_done(long, false);
        assert_eq!(st.transfer(short).unwrap().clip, Clip::Copied);
        assert_eq!(st.transfer(long).unwrap().clip, Clip::Failed);
        assert_eq!(st.transfer(other).unwrap().clip, Clip::None, "the laptop's texts are not copied");

        // The switch is kept between runs, and off copies nothing more.
        let mut again = fresh_state();
        again.load_auto_copy(&st.auto_copy_json());
        assert!(again.copies_texts("phone") && !again.copies_texts("laptop"));
        again.load_auto_copy("not json");
        assert!(!st.toggle_auto_copy("phone"));
        let late = asking(&mut st, "phone", vec![file("message.txt", 3, Some("hey"))]);
        assert!(st.texts_to_take().is_empty());
        st.transfer_mut(late).unwrap().arrived(Instant::now());
        st.note_text_arrived(late);
        assert!(!st.has_clip_waiting());
    }

    #[test]
    fn turning_clipboard_sync_off_puts_automatic_copying_back() {
        // Off before: syncing turned it on, so it goes off again with it, and texts are asked
        // about as before.
        let mut st = fresh_state();
        assert!(st.toggle_clip_sync("phone") && st.copies_texts("phone"));
        assert!(!st.toggle_clip_sync("phone"));
        assert!(!st.copies_texts("phone"), "nobody turned automatic copying on by itself");

        // On before: it was the user's choice, and stays.
        assert!(st.toggle_auto_copy("laptop"));
        assert!(st.toggle_clip_sync("laptop") && !st.toggle_clip_sync("laptop"));
        assert!(st.copies_texts("laptop"));

        // Turned off and on again by hand while syncing: the user's choice too.
        assert!(st.toggle_clip_sync("tv"));
        assert!(!st.toggle_auto_copy("tv") && st.toggle_auto_copy("tv"));
        assert!(!st.toggle_clip_sync("tv"));
        assert!(st.copies_texts("tv"));

        // Closed and opened again while syncing: which of the two it was is kept.
        let reopened = |st: &AppState, by_sync: Option<&str>| {
            let mut again = fresh_state();
            again.load_auto_copy(&st.auto_copy_json());
            again.load_clip_sync(&st.clip_sync_json());
            again.load_copied_by_sync(by_sync);
            assert!(!again.toggle_clip_sync("phone") && !again.toggle_clip_sync("laptop"));
            (again.copies_texts("phone"), again.copies_texts("laptop"))
        };
        assert!(st.toggle_clip_sync("phone") && st.toggle_clip_sync("laptop"));
        let saved = st.copied_by_sync_json();
        assert_eq!(reopened(&st, Some(&saved)), (false, true));
        // Saved by a version that did not keep it: asked about again.
        assert_eq!(reopened(&st, None), (false, false));
        assert_eq!(reopened(&st, Some("not json")), (false, false));
    }

    #[test]
    fn a_finished_message_forwards_its_text_its_sent_files_or_its_saved_files() {
        use super::{ForwardItem, PartKind, TransferDirection, TransferFile, TransferStatus};
        use glidesend_core::{FileSource, QueuedFile};
        let file = |name: &str, text: Option<&str>, saved: Option<&str>| TransferFile {
            origin: None,
            id: name.into(),
            name: name.into(),
            size: 3,
            transferred: 3,
            finished: true,
            saved_path: saved.map(PathBuf::from),
            text: text.map(str::to_string),
        };
        let mut st = fresh_state();

        // A text, sent or received, goes on as a text.
        let text = st.add_transfer(
            TransferDirection::Receiving,
            "phone".into(),
            vec![file("message.txt", Some("hello"), None)],
            TransferStatus::Done,
        );
        assert_eq!(st.forwardable(text), [ForwardItem::Text("hello".into())]);

        // Received files go on from where they were saved, with their folders in their names;
        // one that never arrived is left out.
        let mut missing = file("Trip/b.jpg", None, None);
        missing.finished = false;
        let received = st.add_transfer(
            TransferDirection::Receiving,
            "phone".into(),
            vec![file("Trip/a.jpg", None, Some("/d/Trip/a.jpg")), missing],
            TransferStatus::Done,
        );
        assert_eq!(
            st.forwardable(received),
            [ForwardItem::Saved { path: PathBuf::from("/d/Trip/a.jpg"), name: "Trip/a.jpg".into() }]
        );
        assert!(st.transfer(received).unwrap().can_forward());

        // Sent files go on from their sources, as new files; after a restart there are none.
        let sent = st.add_transfer(
            TransferDirection::Sending,
            "laptop".into(),
            vec![file("x", None, None)],
            TransferStatus::Done,
        );
        assert!(!st.transfer(sent).unwrap().can_forward());
        assert!(st.forwardable(sent).is_empty());
        let source = QueuedFile::new(FileSource::from_text_message("abc"));
        st.transfer_mut(sent).unwrap().sources = vec![source.clone()];
        let items = st.forwardable(sent);
        assert!(
            matches!(&items[..], [ForwardItem::Sent(q)] if q.source == source.source && q.id != source.id)
        );
        assert!(st.transfer(sent).unwrap().can_forward());

        // After a restart a sent file goes on from where it was picked, kept in the history: a
        // path, or an Android item kept open to the app. One without is left out, and the sheet
        // says so.
        let mut picked = file("Clips/a.mp4", None, None);
        picked.origin = Some("content://media/picker/0/a.mp4".into());
        let restarted = st.add_transfer(
            TransferDirection::Sending,
            "laptop".into(),
            vec![picked, file("shared.pdf", None, None)],
            TransferStatus::Done,
        );
        assert_eq!(
            st.forwardable(restarted),
            [ForwardItem::Kept {
                origin: "content://media/picker/0/a.mp4".into(),
                name: "Clips/a.mp4".into()
            }]
        );
        assert!(st.transfer(restarted).unwrap().can_forward());
        let kinds: Vec<(bool, PartKind)> = st
            .picked_parts(&Picks::Messages(vec![restarted]))
            .into_iter()
            .map(|p| (p.can_go(), p.kind))
            .collect();
        assert_eq!(
            kinds,
            [
                (true, PartKind::Kept { origin: "content://media/picker/0/a.mp4".into(), depth: 1 }),
                (false, PartKind::Sent { held: false }),
            ]
        );
        // The origin is kept in the history.
        let stored = serde_json::to_string(&st.transfer(restarted).unwrap().files[0]).unwrap();
        assert!(stored.contains(r#""origin":"content://media/picker/0/a.mp4""#), "{stored}");

        // Nothing goes on before it is done.
        st.transfer_mut(received).unwrap().status = TransferStatus::Running;
        assert!(st.forwardable(received).is_empty());
        assert!(!st.transfer(received).unwrap().can_forward());
    }

    /// Finished sends keep their files open to forward, the newest first up to a number of
    /// files; older ones let go of theirs, and those not yet done keep theirs for a retry.
    #[test]
    fn finished_sends_keep_their_newest_files_open_to_forward() {
        use super::{TransferDirection, TransferFile, TransferStatus};
        use glidesend_core::{FileSource, QueuedFile};
        let mut st = fresh_state();
        let mut send = |count: usize, status: TransferStatus| {
            let sources: Vec<QueuedFile> =
                (0..count).map(|i| QueuedFile::new(FileSource::from_text_message(format!("{i}")))).collect();
            let list = sources.iter().map(TransferFile::from_queued).collect();
            let id = st.add_transfer(TransferDirection::Sending, "mac".into(), list, status);
            st.transfer_mut(id).unwrap().sources = sources;
            id
        };
        let old = send(2, TransferStatus::Done);
        let failed = send(2, TransferStatus::Failed);
        let middle = send(2, TransferStatus::Done);
        let big = send(5, TransferStatus::Done);
        let new = send(1, TransferStatus::Done);
        st.hold_sent_up_to(3);
        let held = |st: &AppState, id: u64| st.transfer(id).unwrap().sources.len();
        assert_eq!(
            [held(&st, new), held(&st, big), held(&st, middle), held(&st, failed), held(&st, old)],
            [1, 0, 2, 2, 0]
        );
    }

    /// A sent file whose place was not kept (shared in by another app, or sent before places
    /// were kept) goes on from the copy this device received of it, found by name and size.
    #[test]
    fn a_sent_file_goes_on_from_the_copy_this_device_received() {
        use super::{ForwardItem, TransferDirection, TransferFile, TransferStatus};
        let file = |name: &str, size: u64, saved: Option<&str>| TransferFile {
            id: name.into(),
            name: name.into(),
            size,
            transferred: size,
            finished: true,
            saved_path: saved.map(PathBuf::from),
            text: None,
            origin: None,
        };
        let mut st = fresh_state();
        st.add_transfer(
            TransferDirection::Receiving,
            "mac".into(),
            vec![file("Builds/app.apk", 7, Some("/d/Builds/app.apk"))],
            TransferStatus::Done,
        );
        let sent = |st: &mut AppState, name: &str, size: u64| {
            st.add_transfer(
                TransferDirection::Sending,
                "mac".into(),
                vec![file(name, size, None)],
                TransferStatus::Done,
            )
        };
        sent(&mut st, "app.apk", 7);
        sent(&mut st, "app.apk", 8);
        sent(&mut st, "notes.txt", 7);

        let mut restarted = fresh_state();
        restarted.load_history(&st.history_json());
        let items: Vec<Vec<ForwardItem>> =
            restarted.transfers.iter().skip(1).map(|t| t.forwardable(&Taken::Whole)).collect();
        assert_eq!(
            items,
            [
                vec![ForwardItem::Kept { origin: "/d/Builds/app.apk".into(), name: "app.apk".into() }],
                vec![],
                vec![]
            ]
        );
        assert_eq!(restarted.saved_copies().find("x/app.apk", 7).as_deref(), Some("/d/Builds/app.apk"));
    }

    /// Messages picked together list every file and text with where it is: what forwarding sends
    /// and what deleting may take from this device (received files only, partial ones too).
    #[test]
    fn picked_messages_list_each_part_with_where_it_is() {
        use super::{PartKind, TransferDirection, TransferFile, TransferStatus};
        let file = |name: &str, text: Option<&str>, saved: Option<&str>, finished: bool| TransferFile {
            origin: None,
            id: name.into(),
            name: name.into(),
            size: 3,
            transferred: if finished { 3 } else { 1 },
            finished,
            saved_path: saved.map(PathBuf::from),
            text: text.map(str::to_string),
        };
        let mut st = fresh_state();
        let text = st.add_transfer(
            TransferDirection::Sending,
            "phone".into(),
            vec![file("message.txt", Some("see you"), None, true)],
            TransferStatus::Done,
        );
        let received = st.add_transfer(
            TransferDirection::Receiving,
            "phone".into(),
            vec![
                file("Trip/a.jpg", None, Some("/d/Trip/a.jpg"), true),
                file("Trip/b.mp4", None, Some("/d/Trip/b.mp4"), false),
                file("c.pdf", None, None, false),
            ],
            TransferStatus::Failed,
        );
        let sent = st.add_transfer(
            TransferDirection::Sending,
            "phone".into(),
            vec![file("x.zip", None, None, true)],
            TransferStatus::Done,
        );
        let running = st.add_transfer(
            TransferDirection::Receiving,
            "phone".into(),
            vec![file("y.jpg", None, None, false)],
            TransferStatus::Running,
        );

        // In chat order, whatever order they were picked in; one under way is not among them.
        let parts = st.picked_parts(&Picks::Messages(vec![running, sent, received, text]));
        let kinds: Vec<(&str, &PartKind, bool)> =
            parts.iter().map(|p| (p.name.as_str(), &p.kind, p.can_go())).collect();
        assert_eq!(
            kinds,
            [
                ("see you", &PartKind::Text, true),
                (
                    "Trip/a.jpg",
                    &PartKind::Saved { path: "/d/Trip/a.jpg".into(), depth: 1, whole: true },
                    false
                ),
                (
                    "Trip/b.mp4",
                    &PartKind::Saved { path: "/d/Trip/b.mp4".into(), depth: 1, whole: false },
                    false
                ),
                ("c.pdf", &PartKind::NotHere, false),
                // Sent, but no longer held open after a restart: it cannot go again from here.
                ("x.zip", &PartKind::Sent { held: false }, false),
            ]
        );

        // A received file goes on once its message went through.
        st.transfer_mut(received).unwrap().status = TransferStatus::Done;
        let parts = st.picked_parts(&Picks::Messages(vec![received]));
        assert!(parts[0].can_go() && !parts[1].can_go() && !parts[2].can_go());
    }

    /// Files picked on the Media and files page: each goes, or leaves the chat, on its own.
    #[test]
    fn single_files_are_forwarded_and_deleted_out_of_their_messages() {
        use super::{ForwardItem, TransferDirection, TransferFile, TransferStatus};
        let file = |id: &str, finished: bool| TransferFile {
            origin: None,
            id: id.into(),
            name: format!("{id}.jpg"),
            size: 3,
            transferred: 3,
            finished,
            saved_path: Some(format!("/d/{id}.jpg").into()),
            text: None,
        };
        let mut st = fresh_state();
        let receive = |st: &mut AppState, files, status| {
            st.add_transfer(TransferDirection::Receiving, "phone".into(), files, status)
        };
        let trip = receive(&mut st, vec![file("a", true), file("b", true)], TransferStatus::Done);
        // Broken off, but its first file is whole: that one can still go on.
        let broken = receive(&mut st, vec![file("a", true), file("z", false)], TransferStatus::Failed);
        let moving = receive(&mut st, vec![file("a", true)], TransferStatus::Running);
        let one = |id: u64, f: &str| (id, f.to_string());

        let picks = Picks::Files(vec![one(trip, "b"), one(broken, "a"), one(broken, "z"), one(moving, "a")]);
        let parts: Vec<(u64, String, bool)> =
            st.picked_parts(&picks).into_iter().map(|p| (p.message, p.name.clone(), p.can_go())).collect();
        assert_eq!(
            parts,
            [(trip, "b.jpg".into(), true), (broken, "a.jpg".into(), true), (broken, "z.jpg".into(), false)]
        );
        let goes = |st: &AppState, id: u64| -> Vec<ForwardItem> {
            st.transfer(id).unwrap().forwardable(&picks.of(id).unwrap())
        };
        assert_eq!(goes(&st, trip), [ForwardItem::Saved { path: "/d/b.jpg".into(), name: "b.jpg".into() }]);
        assert_eq!(goes(&st, broken), [ForwardItem::Saved { path: "/d/a.jpg".into(), name: "a.jpg".into() }]);
        assert!(st.transfer(broken).unwrap().forwardable(&Taken::Whole).is_empty());

        // The other file of its message stays; one under way is not touched.
        assert_eq!(st.delete_picks(&picks), 3);
        let left: Vec<&str> = st.transfer(trip).unwrap().files.iter().map(|f| f.id.as_str()).collect();
        assert_eq!(left, ["a"]);
        assert!(st.transfer(broken).is_none(), "its last file went, so it goes too");
        assert!(st.transfer(moving).is_some());
        assert_eq!(st.delete_picks(&Picks::Messages(vec![trip, moving])), 1);
        assert!(st.transfer(trip).is_none() && st.transfer(moving).is_some());
    }

    /// Copying several messages takes their texts in chat order and passes over the files.
    #[test]
    fn picked_texts_are_copied_in_chat_order() {
        use super::{TransferDirection, TransferFile, TransferStatus};
        let part = |name: &str, text: Option<&str>| TransferFile {
            origin: None,
            id: name.into(),
            name: name.into(),
            size: 1,
            transferred: 1,
            finished: true,
            saved_path: None,
            text: text.map(str::to_string),
        };
        let mut st = fresh_state();
        let mut add =
            |f| st.add_transfer(TransferDirection::Sending, "phone".into(), vec![f], TransferStatus::Done);
        let first = add(part("t1", Some("one")));
        let photo = add(part("p.jpg", None));
        let second = add(part("t2", Some("two")));
        assert_eq!(st.picked_texts(&[second, photo, first]), "one\ntwo");
        assert_eq!(st.picked_texts(&[photo]), "");
    }

    #[test]
    fn a_message_forwards_to_the_devices_nearby_its_own_first() {
        let mut st = fresh_state();
        assert!(st.forward_targets("a").is_empty());
        st.found(device("zed", "z", 3));
        st.found(device("Alpha", "a", 1));
        st.found(device("beta", "b", 2));
        // Its own device on the network is offered too (found missing on the phone): first.
        let names: Vec<String> = st.forward_targets("z").into_iter().map(|(_, alias, _)| alias).collect();
        assert_eq!(names, ["zed", "Alpha", "beta"]);
        let keys: Vec<String> = st.forward_targets("nobody").into_iter().map(|(key, ..)| key).collect();
        assert_eq!(keys, ["a", "b", "z"]);
    }

    /// A finished message can be deleted, one still moving or waiting cannot. Only what was
    /// received and saved here is offered for deleting from this device, with the folders a
    /// received folder made above each file; what was sent never is.
    #[test]
    fn a_deleted_message_offers_only_the_files_it_received() {
        use super::{TransferDirection, TransferFile, TransferStatus};
        let file = |name: &str, size: u64, saved: Option<&str>| TransferFile {
            origin: None,
            id: name.into(),
            name: name.into(),
            size,
            transferred: size,
            finished: true,
            saved_path: saved.map(PathBuf::from),
            text: None,
        };
        let mut st = fresh_state();
        let got = st.add_transfer(
            TransferDirection::Receiving,
            "phone".into(),
            vec![
                file("Trip/Day 1/a.jpg", 4, Some("/dl/Trip/Day 1/a.jpg")),
                file("b.pdf", 6, Some("/dl/b.pdf")),
                file("skipped.bin", 9, None),
            ],
            TransferStatus::Done,
        );
        let sent = st.add_transfer(
            TransferDirection::Sending,
            "phone".into(),
            vec![file("mine.mov", 50, Some("/Users/me/mine.mov"))],
            TransferStatus::Done,
        );
        let moving = st.add_transfer(
            TransferDirection::Receiving,
            "phone".into(),
            vec![file("c", 1, None)],
            TransferStatus::Running,
        );

        let (files, bytes) = AppState::received_files(st.transfers.iter());
        assert_eq!(
            files,
            vec![(PathBuf::from("/dl/Trip/Day 1/a.jpg"), 2), (PathBuf::from("/dl/b.pdf"), 0)],
            "the sent original is never offered"
        );
        assert_eq!(bytes, 10);

        assert!(st.delete_transfer(moving).is_none(), "still moving");
        assert!(st.transfer(moving).is_some());
        assert_eq!(st.delete_transfer(got).map(|t| t.files.len()), Some(3));
        assert!(st.transfer(got).is_none());
        assert!(st.delete_transfer(sent).is_some());
        assert!(st.delete_transfer(sent).is_none(), "gone already");
    }

    #[test]
    fn each_color_is_saved_and_read_back() {
        use super::UiAccent;
        for accent in UiAccent::ALL {
            assert_eq!(UiAccent::parse(accent.as_str()), Some(accent));
        }
        assert_eq!(UiAccent::parse("purple"), None);
        assert_eq!(UiAccent::ALL[0], UiAccent::Indigo, "the default comes first (Android's icon too)");
    }

    /// Dialogs and the navigation bar covered part of the screen on a phone whose web view was
    /// never updated (Android 11's own is Chrome 83): `inset` is known from Chrome 87 on.
    #[test]
    fn whole_area_rules_work_in_old_web_views() {
        let css = include_str!("../assets/main.css");
        let short = |line: &&str| {
            ["inset:", "inset-inline:", "inset-block:"].iter().any(|p| line.trim_start().starts_with(p))
        };
        assert_eq!(css.lines().find(short), None, "write top, right, bottom and left");
        // The sides that follow the language have their fallback at the end of the file.
        let (rules, fallback) = css.split_once("@supports not (inset: 0) {").expect("the fallback");
        for (at, _) in rules.match_indices("  inset-inline-") {
            let selector =
                rules[..at].rsplit('}').next().and_then(|rule| rule.split('{').next()).expect("a rule");
            let selector = selector.rsplit("*/").next().unwrap_or(selector).trim();
            assert!(fallback.contains(&format!("  {selector} {{")), "no fallback for {selector}");
        }
    }

    /// main.css has each color in light, dark and the system's dark, and the page background the
    /// window opens with is that color's `--surface`.
    #[test]
    fn each_color_has_its_schemes_in_main_css() {
        use super::UiAccent;
        let css = include_str!("../assets/main.css").replace("\r\n", "\n");
        let surface = |selector: &str| {
            let at = css.find(&format!("{selector} {{\n")).unwrap_or_else(|| panic!("no {selector}"));
            let value = css[at..].split("--surface: #").nth(1).expect("--surface");
            u32::from_str_radix(&value[..6], 16).expect("hex")
        };
        let hex = |(r, g, b): (u8, u8, u8)| u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b);
        for accent in UiAccent::ALL {
            let (light, dark) = accent.grounds();
            let (l, d, s) = if accent == UiAccent::Indigo {
                (
                    ".app".to_string(),
                    ".app[data-theme=\"dark\"]".to_string(),
                    "  .app[data-theme=\"system\"]".to_string(),
                )
            } else {
                let a = format!(".app[data-accent=\"{}\"]", accent.as_str());
                (a.clone(), format!("{a}[data-theme=\"dark\"]"), format!("  {a}[data-theme=\"system\"]"))
            };
            assert_eq!(surface(&l), hex(light), "{l}");
            assert_eq!(surface(&d), hex(dark), "{d}");
            assert_eq!(surface(&s), hex(dark), "{s}");
        }
    }
}
