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

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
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

/// What GlideSend's own code and the libraries below it put in the log.
const KEPT: &str = "warn,glidesend_app=info,glidesend_core=info";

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
    let kept = DiagLayer.with_filter(EnvFilter::new(KEPT));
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
            sink.append(&format!("{} E {text}", stamp()));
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
    let secs = now.as_secs();
    let millis = now.subsec_millis();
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
