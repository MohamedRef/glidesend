//! The diagnostic log (Settings › Diagnostics › Log): what GlideSend did, line by line, kept on
//! this device so that a problem can be traced afterwards, also one that a restart cleared (a
//! transfer that stayed at 0 B until the app was opened again, 2026-12-09).
//!
//! Every `tracing` event of GlideSend's own code (info and up), and the warnings of the libraries
//! below it, go to `diagnostic-log.txt` in the private config folder, one line each with the
//! local time. Past [`FILE_MAX`] that file becomes `diagnostic-log.old.txt` and a new one starts,
//! so about two files' worth is kept. Each line is written whole as it comes, so nothing is lost
//! when the process ends at once (Exit, a crash). On Android each line also goes to the system
//! log, tag `GlideSend` (`adb logcat -s GlideSend`).
//!
//! The log stays on this device: it holds device names, addresses and file names, never file
//! contents, PINs or tokens. It leaves only when the user shares, saves or copies it.
//!
//! It opens from Settings › Advanced › Log, and from a long press on Settings › About. A crash is
//! written down too ([`keep_panics`]; on Android also Java's crashes and the reasons Android
//! kept for the app's earlier ends), and the next start offers the log ([`take_crash`]).
//!
//! The extra logs of Settings › Advanced › Developer options are off until the user turns them
//! on ([`Extra`]): each adds the detail of one part of the app, or the battery log (`battery.rs`).

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use tracing::field::{Field, Visit};
use tracing::{Event, Level, Metadata, Subscriber};
use tracing_subscriber::layer::Context;
use tracing_subscriber::Layer;

const LOG_FILE: &str = "diagnostic-log.txt";
const OLD_FILE: &str = "diagnostic-log.old.txt";

/// Past this size the file starts again, the full one kept as the old one.
const FILE_MAX: u64 = 1024 * 1024;

/// Lines held until the config folder is known, in the first moments of a start.
const EARLY_MAX: usize = 500;

/// Where copies for the share sheet go, inside the config folder (Android's FileProvider serves
/// this folder only: `files/glidesend/diag/`).
const SHARE_DIR: &str = "diag";

/// Left in the config folder by a crash, taken away by the next start once it has offered the log.
const CRASH_MARK: &str = "crashed.txt";

/// An extra log of Settings › Advanced › Developer options. None is on unless the user turned it
/// on there; the choice is kept as the `extra_logs` preference.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Extra {
    /// The battery log (`battery.rs`): time on and off screen, CPU time, background jobs.
    Battery,
    /// Every step of sending and receiving: requests, answers, each file, the transfer service.
    Transfers,
    /// Every step of finding devices: announcements, scans, presence checks, Fast Mode.
    Devices,
}

impl Extra {
    pub const ALL: [Extra; 3] = [Extra::Battery, Extra::Transfers, Extra::Devices];

    pub fn as_str(self) -> &'static str {
        match self {
            Extra::Battery => "battery",
            Extra::Transfers => "transfers",
            Extra::Devices => "devices",
        }
    }

    fn bit(self) -> u8 {
        1 << self as u8
    }

    /// Whether a detail (debug) event of `target` belongs to this log. The last part of a
    /// target is the module that sent it (`glidesend_core::client` → `client`); events of other
    /// modules can name one of these as their target.
    fn covers(self, target: &str) -> bool {
        let module = target.rsplit("::").next().unwrap_or(target);
        match self {
            Extra::Battery => false,
            Extra::Transfers => {
                matches!(
                    module,
                    "client" | "server" | "io" | "folder" | "actions" | "notice" | "savefolder" | "transfers"
                )
            }
            Extra::Devices => matches!(module, "discovery" | "scanner" | "fastmode" | "presence"),
        }
    }
}

/// The extra logs that are on, one bit each.
static EXTRAS: AtomicU8 = AtomicU8::new(0);

/// Whether the user turned `extra` on.
pub fn extra_on(extra: Extra) -> bool {
    EXTRAS.load(Ordering::Relaxed) & extra.bit() != 0
}

/// Turns the extra logs in `on` on and every other one off.
pub fn set_extras(on: &[Extra]) {
    let bits = on.iter().fold(0, |bits, extra| bits | extra.bit());
    if EXTRAS.swap(bits, Ordering::Relaxed) != bits {
        // Which events reach the log is decided once per place in the code, and kept: decided again.
        tracing::callsite::rebuild_interest_cache();
    }
}

/// The extra logs that are on, as the preference keeps them: "battery transfers".
pub fn extras_text() -> String {
    Extra::ALL.into_iter().filter(|e| extra_on(*e)).map(Extra::as_str).collect::<Vec<_>>().join(" ")
}

/// The extra logs named in `text` (as [`extras_text`] writes it).
pub fn parse_extras(text: &str) -> Vec<Extra> {
    text.split_whitespace().filter_map(|word| Extra::ALL.into_iter().find(|e| e.as_str() == word)).collect()
}

/// What goes into the log: warnings and errors from everywhere, GlideSend's own events from info
/// up, and the detail of the parts whose extra log is on.
fn kept(meta: &Metadata<'_>) -> bool {
    let level = *meta.level();
    if level <= Level::WARN {
        return true;
    }
    let target = meta.target();
    let ours = target.starts_with("glidesend_app") || target.starts_with("glidesend_core");
    if !ours {
        return false;
    }
    level <= Level::INFO
        || (level == Level::DEBUG
            && Extra::ALL.into_iter().any(|extra| extra_on(extra) && extra.covers(target)))
}

struct Sink {
    dir: Option<PathBuf>,
    file: Option<std::fs::File>,
    size: u64,
    early: Vec<String>,
}

static SINK: Mutex<Sink> = Mutex::new(Sink { dir: None, file: None, size: 0, early: Vec::new() });

/// Lines written so far in this run: the Settings view reads the log again when it changes.
static WRITTEN: AtomicU64 = AtomicU64::new(0);

impl Sink {
    fn append(&mut self, line: &str) {
        let Some(dir) = self.dir.clone() else {
            if self.early.len() < EARLY_MAX {
                self.early.push(line.to_string());
            }
            return;
        };
        if self.file.is_none() {
            self.open(&dir);
        }
        if self.size >= FILE_MAX {
            self.file = None;
            let _ = std::fs::rename(dir.join(LOG_FILE), dir.join(OLD_FILE));
            self.open(&dir);
        }
        let Some(file) = &mut self.file else {
            return;
        };
        let mut bytes = Vec::with_capacity(line.len() + 1);
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
        match file.write_all(&bytes) {
            Ok(()) => self.size += bytes.len() as u64,
            // Opened again with the next line: the folder may have been away for a moment.
            Err(_) => self.file = None,
        }
    }

    fn open(&mut self, dir: &Path) {
        let _ = std::fs::create_dir_all(dir);
        self.file = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(LOG_FILE)).ok();
        self.size = self.file.as_ref().and_then(|f| f.metadata().ok()).map_or(0, |m| m.len());
    }
}

fn lock() -> std::sync::MutexGuard<'static, Sink> {
    SINK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Sets up logging: the console (as before) and this log. Called first thing in `main`.
pub fn init() {
    use tracing_subscriber::prelude::*;
    use tracing_subscriber::EnvFilter;
    let console = tracing_subscriber::fmt::layer().with_filter(EnvFilter::new("info"));
    let kept = DiagLayer.with_filter(tracing_subscriber::filter::filter_fn(kept));
    let _ = tracing_subscriber::registry().with(console).with(kept).try_init();
    keep_panics();
}

/// From now on the log goes to `dir` (the private config folder), with what came before.
pub fn set_dir(dir: &Path) {
    let mut sink = lock();
    sink.dir = Some(dir.to_path_buf());
    sink.file = None;
    for line in std::mem::take(&mut sink.early) {
        sink.append(&line);
    }
}

/// Lines written in this run so far.
pub fn written() -> u64 {
    WRITTEN.load(Ordering::Relaxed)
}

/// A panic ends only its own task in the async runtime, silently: the app may go on, stuck
/// where that task left it. Each one is written down with where it happened.
fn keep_panics() {
    let earlier = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let place = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let what = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        let text = format!("app: panic in thread {thread} at {place}: {}", one_line(&what));
        to_system_log(Level::ERROR, &text);
        // A panic while the log was being written leaves it locked: nothing more is tried.
        if let Ok(mut sink) = SINK.try_lock() {
            let line = format!("{} E {text}", stamp());
            sink.append(&line);
            // A panic ends the app (release builds abort): the next start offers the log.
            if let Some(dir) = &sink.dir {
                let _ = std::fs::write(dir.join(CRASH_MARK), &line);
            }
        }
        earlier(info);
    }));
}

/// Writes each event of the filtered targets as one line.
struct DiagLayer;

impl<S: Subscriber> Layer<S> for DiagLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let meta = event.metadata();
        let mut fields = Fields::default();
        event.record(&mut fields);
        let text = format!("{}: {}{}", short_target(meta.target()), one_line(&fields.message), fields.rest);
        to_system_log(*meta.level(), &text);
        let line = format!("{} {} {text}", stamp(), level_letter(*meta.level()));
        WRITTEN.fetch_add(1, Ordering::Relaxed);
        lock().append(&line);
    }
}

#[derive(Default)]
struct Fields {
    message: String,
    rest: String,
}

impl Visit for Fields {
    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "message" => self.message.push_str(value),
            name if name.starts_with("log.") => {}
            name => {
                let _ = write!(self.rest, " {name}={}", one_line(value));
            }
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        match field.name() {
            "message" => {
                let _ = write!(self.message, "{value:?}");
            }
            name if name.starts_with("log.") => {}
            name => {
                let _ = write!(self.rest, " {name}={value:?}");
            }
        }
    }
}

/// `glidesend_core::server` → `server`; a library keeps its crate name.
fn short_target(target: &str) -> &str {
    match target.split_once("::") {
        Some(("glidesend_app" | "glidesend_core", rest)) => rest.rsplit("::").next().unwrap_or(rest),
        Some((krate, _)) => krate,
        None => target,
    }
}

fn level_letter(level: Level) -> char {
    match level {
        Level::ERROR => 'E',
        Level::WARN => 'W',
        Level::INFO => 'I',
        Level::DEBUG => 'D',
        Level::TRACE => 'T',
    }
}

/// Keeps a line a line: breaks in a message become " | ".
fn one_line(text: &str) -> String {
    text.trim_end().replace("\r\n", " | ").replace(['\n', '\r'], " | ")
}

/// Now, on the local clock: "2026-12-09 23:01:31.123".
fn stamp() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    stamp_at(now.as_secs(), now.subsec_millis())
}

/// `secs` (since 1970) and `millis` on the local clock, as [`stamp`] writes them.
fn stamp_at(secs: u64, millis: u32) -> String {
    match crate::ui::local_time(secs) {
        // Time zones are whole minutes ahead or behind, so the seconds are UTC's.
        Some((year, _, mday, month, hour, min)) => {
            format!("{:04}-{month:02}-{mday:02} {hour:02}:{min:02}:{:02}.{millis:03}", year + 1900, secs % 60)
        }
        None => format!("{secs}.{millis:03}"),
    }
}

#[cfg(target_os = "android")]
fn to_system_log(level: Level, text: &str) {
    use std::ffi::{c_char, c_int, CString};
    #[link(name = "log")]
    unsafe extern "C" {
        fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
    }
    let priority = match level {
        Level::ERROR => 6,
        Level::WARN => 5,
        Level::INFO => 4,
        Level::DEBUG => 3,
        Level::TRACE => 2,
    };
    let Ok(text) = CString::new(text.replace('\0', " ")) else {
        return;
    };
    // SAFETY: both are NUL-terminated strings that outlive the call; liblog copies them.
    unsafe {
        __android_log_write(priority, c"GlideSend".as_ptr(), text.as_ptr());
    }
}

#[cfg(not(target_os = "android"))]
fn to_system_log(_level: Level, _text: &str) {}

/// The last `max` lines, oldest first, from the old file and the current one.
pub fn tail(dir: &Path, max: usize) -> Vec<String> {
    // At most this much of the end is read: the view shows the last few hundred lines.
    const READ_AT_MOST: u64 = 256 * 1024;
    let mut text = String::new();
    let current_len = std::fs::metadata(dir.join(LOG_FILE)).map_or(0, |m| m.len());
    if current_len < READ_AT_MOST {
        text.push_str(&read_end(&dir.join(OLD_FILE), READ_AT_MOST - current_len));
    }
    text.push_str(&read_end(&dir.join(LOG_FILE), READ_AT_MOST));
    let lines: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
    lines[lines.len().saturating_sub(max)..].iter().map(|l| (*l).to_string()).collect()
}

/// The last `at_most` bytes of `path`, from the start of a line.
fn read_end(path: &Path, at_most: u64) -> String {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else {
        return String::new();
    };
    let len = file.metadata().map_or(0, |m| m.len());
    let from = len.saturating_sub(at_most);
    if file.seek(SeekFrom::Start(from)).is_err() {
        return String::new();
    }
    let mut bytes = Vec::new();
    let _ = file.read_to_end(&mut bytes);
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if from > 0 {
        // The first line was cut in the middle.
        text = text.split_once('\n').map(|(_, rest)| rest.to_string()).unwrap_or_default();
    }
    text
}

/// The whole log, headed by what it came from: for sharing, saving and copying.
pub fn full_text(dir: &Path) -> String {
    let mut text = format!(
        "GlideSend {} on {} ({}), log taken {}\n\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        stamp()
    );
    for name in [OLD_FILE, LOG_FILE] {
        if let Ok(part) = std::fs::read(dir.join(name)) {
            text.push_str(&String::from_utf8_lossy(&part));
        }
    }
    text
}

/// "GlideSend-log-2026-12-09-2310.txt"
pub fn export_name() -> String {
    let stamp = stamp();
    match stamp.get(..16).and_then(|minute| minute.split_once(' ')) {
        Some((date, time)) => format!("GlideSend-log-{date}-{}.txt", time.replace(':', "")),
        // Without the local clock: the seconds since 1970.
        None => format!("GlideSend-log-{}.txt", stamp.split('.').next().unwrap_or("0")),
    }
}

/// Writes the whole log as a file in `folder` under a free name; returns where.
pub fn save_copy(dir: &Path, folder: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let path = glidesend_core::sanitize::resolve_non_colliding_path(folder, &export_name())?;
    std::fs::write(&path, full_text(dir))?;
    Ok(path)
}

/// Writes the whole log where the share sheet can take it from (see [`SHARE_DIR`]), replacing
/// the copy shared before; returns the file.
pub fn copy_for_sharing(dir: &Path) -> std::io::Result<PathBuf> {
    let share = dir.join(SHARE_DIR);
    let _ = std::fs::remove_dir_all(&share);
    std::fs::create_dir_all(&share)?;
    let path = share.join(export_name());
    std::fs::write(&path, full_text(dir))?;
    Ok(path)
}

/// Notes that the app ended in a crash that `line` tells of (on Android, one Android reported):
/// the next start offers the log.
pub fn mark_crash(dir: &Path, line: &str) {
    let _ = std::fs::write(dir.join(CRASH_MARK), line);
}

/// Writes the reasons Android kept for the app's earlier ends into the log, each once. A crash,
/// a native crash or "not responding" among them is offered at this start, as a panic is. The
/// very first time, what Android kept from before is only noted, never offered.
pub fn note_earlier_exits(dir: &Path) {
    const SEEN: &str = "exits_seen";
    let seen = crate::platform::load_pref(dir, SEEN).and_then(|s| s.parse::<u64>().ok());
    let text = crate::platform::earlier_exits(seen.unwrap_or(0));
    let mut newest = seen.unwrap_or(0);
    for line in text.lines() {
        let mut parts = line.splitn(4, '|');
        let (Some(time), Some(reason), Some(process), what) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let Ok(time) = time.parse::<u64>() else {
            continue;
        };
        newest = newest.max(time);
        let when = stamp_at(time / 1000, (time % 1000) as u32);
        let what = what.unwrap_or("");
        if matches!(reason, "crash" | "native-crash" | "not-responding" | "start-failed") {
            tracing::error!("an earlier run ended: {reason} of {process} at {when}: {what}");
            if seen.is_some() {
                mark_crash(dir, &format!("{when} {reason}: {what}"));
            }
        } else {
            tracing::info!("an earlier run ended: {reason} of {process} at {when}: {what}");
        }
    }
    if Some(newest) != seen {
        crate::platform::save_pref(dir, SEEN, &newest.to_string());
    }
}

/// The crash the last run ended in, if it ended in one: the line that tells of it. Taken away, so
/// that each crash is offered once.
pub fn take_crash(dir: &Path) -> Option<String> {
    let path = dir.join(CRASH_MARK);
    let text = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    Some(text.trim().to_string())
}

/// Empties the log (both files and any shared copy).
pub fn clear(dir: &Path) {
    let mut sink = lock();
    sink.file = None;
    sink.size = 0;
    let _ = std::fs::remove_file(dir.join(LOG_FILE));
    let _ = std::fs::remove_file(dir.join(OLD_FILE));
    let _ = std::fs::remove_dir_all(dir.join(SHARE_DIR));
}

#[cfg(test)]
mod extra_tests {
    use super::{kept, parse_extras, set_extras, Extra};
    use tracing::callsite::Identifier;
    use tracing::field::FieldSet;
    use tracing::metadata::Kind;
    use tracing::{Level, Metadata};

    struct Site;
    impl tracing::Callsite for Site {
        fn set_interest(&self, _: tracing::subscriber::Interest) {}
        fn metadata(&self) -> &Metadata<'_> {
            unreachable!()
        }
    }
    static SITE: Site = Site;

    fn meta(target: &'static str, level: Level) -> Metadata<'static> {
        Metadata::new(
            "e",
            target,
            level,
            None,
            None,
            None,
            FieldSet::new(&[], Identifier(&SITE)),
            Kind::EVENT,
        )
    }

    /// Detail goes into the log only for the parts whose extra log is on; the rest is as before:
    /// GlideSend's own events from info up, and only warnings from the libraries.
    #[test]
    fn detail_follows_the_extra_logs() {
        set_extras(&[]);
        assert!(kept(&meta("glidesend_core::server", Level::INFO)));
        assert!(!kept(&meta("glidesend_core::server", Level::DEBUG)));
        assert!(kept(&meta("hyper::proto", Level::WARN)));
        assert!(!kept(&meta("hyper::proto", Level::INFO)));

        set_extras(&parse_extras("transfers nonsense"));
        assert!(kept(&meta("glidesend_core::client", Level::DEBUG)));
        assert!(kept(&meta("glidesend_app::transfers", Level::DEBUG)));
        assert!(!kept(&meta("glidesend_core::discovery", Level::DEBUG)));
        assert!(!kept(&meta("glidesend_core::client", Level::TRACE)));
        assert!(!kept(&meta("hyper::proto", Level::DEBUG)));

        set_extras(&[Extra::Devices, Extra::Battery]);
        assert_eq!(super::extras_text(), "battery devices");
        assert!(kept(&meta("glidesend_app::presence", Level::DEBUG)));
        assert!(kept(&meta("glidesend_core::discovery", Level::DEBUG)));
        assert!(!kept(&meta("glidesend_core::client", Level::DEBUG)));
        set_extras(&[]);
    }

    /// A crash mark is offered once.
    #[test]
    fn a_crash_is_offered_once() {
        let dir = std::env::temp_dir().join(format!("gs_crash_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(super::take_crash(&dir), None);
        super::mark_crash(&dir, "2026-12-11 10:00:00.000 native-crash: signal 11\n");
        assert_eq!(
            super::take_crash(&dir).as_deref(),
            Some("2026-12-11 10:00:00.000 native-crash: signal 11")
        );
        assert_eq!(super::take_crash(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_are_shortened() {
        assert_eq!(short_target("glidesend_core::server"), "server");
        assert_eq!(short_target("glidesend_app::platform::android"), "android");
        assert_eq!(short_target("hyper::proto::h1"), "hyper");
        assert_eq!(short_target("tao"), "tao");
    }

    #[test]
    fn breaks_become_one_line() {
        assert_eq!(one_line("a\nb\r\nc\n"), "a | b | c");
    }

    #[test]
    fn the_file_starts_again_past_its_size_and_keeps_the_old_one() {
        let dir = std::env::temp_dir().join(format!("glidesend-diag-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut sink = Sink { dir: Some(dir.clone()), file: None, size: 0, early: Vec::new() };
        let line = "x".repeat(1023);
        for _ in 0..(FILE_MAX / 1024 + 5) {
            sink.append(&line);
        }
        let old = std::fs::metadata(dir.join(OLD_FILE)).map(|m| m.len()).unwrap_or(0);
        let now = std::fs::metadata(dir.join(LOG_FILE)).map(|m| m.len()).unwrap_or(0);
        assert!(old >= FILE_MAX, "old {old}");
        assert!(now > 0 && now < FILE_MAX, "now {now}");
        assert_eq!(tail(&dir, 3).len(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_export_name_has_the_minute() {
        let name = export_name();
        assert!(name.starts_with("GlideSend-log-") && name.ends_with(".txt"), "{name}");
        assert!(!name.contains(' ') && !name.contains(':') && !name.contains("--"), "{name}");
    }
}
