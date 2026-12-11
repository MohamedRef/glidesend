//! The battery log: what GlideSend did while it ran, kept so that its battery use can be measured
//! over days and brought down where it counts.
//!
//! It is off until the user turns it on (Settings › Advanced › Developer options › Battery use,
//! see `diag::Extra`); off, nothing is sampled or written. The job counters below are only
//! atomic additions, kept always.
//!
//! Every five minutes one line goes to `battery-log.jsonl` in the config folder. A line holds:
//! - how long the app was on screen and off it;
//! - how much of the off-screen time it stayed ready to receive (Receive on, so Android's
//!   foreground service keeps it running);
//! - the CPU time the process used;
//! - how long Android's transfer wake lock was held;
//! - how often each background job ran.
//!
//! Taking the samples costs no wake-up of its own: the presence loop, which runs anyway, takes
//! them. Each start of the app adds a line of its own, so restarts show. The file keeps about two
//! weeks; Settings shows it day by day and copies it hour by hour.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

const LOG_FILE: &str = "battery-log.jsonl";

/// A line every this many seconds.
const LINE_EVERY: u64 = 300;

/// Past this size the file is cut back to its newer half (two weeks are about 600 KB).
const LOG_MAX: u64 = 800 * 1024;

/// The background jobs the log counts.
#[derive(Clone, Copy)]
pub enum Job {
    /// One device asked whether it is still there (presence).
    Probe,
    /// A presence round that asked at least one device.
    PresenceRound,
    /// A scan of the local network for devices.
    Scan,
    /// A look at this device's own addresses.
    AddressCheck,
    /// A turn of the transfer notification's loop.
    NoticeTick,
}

const JOBS: usize = 5;
const JOB_NAMES: [&str; JOBS] = ["probes", "rounds", "scans", "addr", "notice"];
static COUNTS: [AtomicU64; JOBS] = [const { AtomicU64::new(0) }; JOBS];

/// Counts one run of `job`.
pub fn count(job: Job) {
    count_n(job, 1);
}

/// Counts `n` runs of `job`.
pub fn count_n(job: Job, n: u64) {
    COUNTS[job as usize].fetch_add(n, Ordering::Relaxed);
}

fn counts_now() -> [u64; JOBS] {
    std::array::from_fn(|i| COUNTS[i].load(Ordering::Relaxed))
}

/// The CPU time the whole process used so far, in milliseconds (0 where unknown).
fn cpu_millis() -> u64 {
    #[cfg(unix)]
    {
        // SAFETY: `rusage` is plain data that `getrusage` fills in; nothing else is shared.
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } == 0 {
            let ms = |t: libc::timeval| {
                u64::try_from(t.tv_sec).unwrap_or(0) * 1000 + u64::try_from(t.tv_usec).unwrap_or(0) / 1000
            };
            return ms(usage.ru_utime) + ms(usage.ru_stime);
        }
    }
    0
}

/// Adds the time between samples to the state the app was in, and writes a line once a window
/// is full.
pub struct Sampler {
    window_start: u64,
    last: u64,
    front: u64,
    back: u64,
    ready: u64,
    cpu_at_start: u64,
    wake_at_start: u64,
    counts_at_start: [u64; JOBS],
}

impl Sampler {
    /// Starts the log for this run of the app, at `now` (seconds since 1970).
    pub fn start(dir: &Path, now: u64) -> Self {
        let line = serde_json::json!({ "t": now, "start": env!("CARGO_PKG_VERSION") });
        append(dir, &line.to_string());
        Self {
            window_start: now,
            last: now,
            front: 0,
            back: 0,
            ready: 0,
            cpu_at_start: cpu_millis(),
            wake_at_start: crate::platform::wake_lock_millis(),
            counts_at_start: counts_now(),
        }
    }

    /// Adds the time since the last sample to the state the app is in now: on screen, or off it,
    /// and then whether it stays ready to receive. Writes a line once five minutes are full.
    pub fn sample(&mut self, dir: &Path, now: u64, front: bool, ready: bool) {
        let spent = now.saturating_sub(self.last);
        self.last = now;
        if front {
            self.front += spent;
        } else {
            self.back += spent;
            if ready {
                self.ready += spent;
            }
        }
        if now.saturating_sub(self.window_start) >= LINE_EVERY {
            let line = self.take_line(now, cpu_millis(), crate::platform::wake_lock_millis(), counts_now());
            append(dir, &line);
        }
    }

    /// The line for the window that ends at `now`; the next window starts there.
    fn take_line(&mut self, now: u64, cpu: u64, wake: u64, counts: [u64; JOBS]) -> String {
        let mut line = serde_json::Map::new();
        line.insert("t".into(), now.into());
        line.insert("span".into(), now.saturating_sub(self.window_start).into());
        line.insert("front".into(), self.front.into());
        line.insert("back".into(), self.back.into());
        line.insert("ready".into(), self.ready.into());
        line.insert("cpu_ms".into(), cpu.saturating_sub(self.cpu_at_start).into());
        line.insert("wake_ms".into(), wake.saturating_sub(self.wake_at_start).into());
        for (i, name) in JOB_NAMES.iter().enumerate() {
            line.insert((*name).into(), counts[i].saturating_sub(self.counts_at_start[i]).into());
        }
        self.window_start = now;
        self.front = 0;
        self.back = 0;
        self.ready = 0;
        self.cpu_at_start = cpu;
        self.wake_at_start = wake;
        self.counts_at_start = counts;
        serde_json::Value::Object(line).to_string()
    }
}

/// Adds `line` to the log, and cuts the log back to its newer half once it is too long.
fn append(dir: &Path, line: &str) {
    let path = dir.join(LOG_FILE);
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut file| writeln!(file, "{line}"));
    if written.is_err() {
        return;
    }
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_MAX) {
        if let Ok(text) = std::fs::read_to_string(&path) {
            let tmp = dir.join(format!("{LOG_FILE}.tmp"));
            if std::fs::write(&tmp, newer_half(&text)).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        }
    }
}

/// The whole lines in the second half of `text`.
fn newer_half(text: &str) -> &str {
    let mut middle = text.len() / 2;
    while !text.is_char_boundary(middle) {
        middle += 1;
    }
    text[middle..].split_once('\n').map_or("", |(_, rest)| rest)
}

/// What the log adds up to over a stretch of time.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Totals {
    pub front: u64,
    pub back: u64,
    pub ready: u64,
    pub cpu_ms: u64,
    pub wake_ms: u64,
    pub probes: u64,
    pub rounds: u64,
    pub scans: u64,
    pub addr: u64,
    pub notice: u64,
    /// How many times the app started.
    pub starts: u64,
}

impl Totals {
    fn add(&mut self, line: &serde_json::Value) {
        let n = |key: &str| line.get(key).and_then(serde_json::Value::as_u64).unwrap_or(0);
        if line.get("start").is_some() {
            self.starts += 1;
            return;
        }
        self.front += n("front");
        self.back += n("back");
        self.ready += n("ready");
        self.cpu_ms += n("cpu_ms");
        self.wake_ms += n("wake_ms");
        self.probes += n("probes");
        self.rounds += n("rounds");
        self.scans += n("scans");
        self.addr += n("addr");
        self.notice += n("notice");
    }
}

/// The log's lines, oldest first, each with its time.
fn lines(dir: &Path) -> Vec<(u64, serde_json::Value)> {
    let Ok(text) = std::fs::read_to_string(dir.join(LOG_FILE)) else {
        return Vec::new();
    };
    parse(&text)
}

fn parse(text: &str) -> Vec<(u64, serde_json::Value)> {
    text.lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| Some((v.get("t")?.as_u64()?, v)))
        .collect()
}

/// The totals of each day the log has, newest first, each with a time on that day; `day_of`
/// gives a time's local day number.
pub fn days(dir: &Path, day_of: impl Fn(u64) -> Option<i64>) -> Vec<(u64, Totals)> {
    by_day(&lines(dir), day_of)
}

fn by_day(lines: &[(u64, serde_json::Value)], day_of: impl Fn(u64) -> Option<i64>) -> Vec<(u64, Totals)> {
    let mut days: BTreeMap<i64, (u64, Totals)> = BTreeMap::new();
    for (t, line) in lines {
        if let Some(day) = day_of(*t) {
            let entry = days.entry(day).or_insert((*t, Totals::default()));
            entry.1.add(line);
        }
    }
    days.into_values().rev().collect()
}

/// The log hour by hour, as text to copy: a heading line, the columns, then one row per hour
/// (its start in seconds since 1970, UTC) that has anything in it.
pub fn hourly_text(dir: &Path) -> String {
    hourly(&lines(dir))
}

fn hourly(lines: &[(u64, serde_json::Value)]) -> String {
    let mut hours: BTreeMap<u64, Totals> = BTreeMap::new();
    for (t, line) in lines {
        hours.entry(t - t % 3600).or_default().add(line);
    }
    let mut out = format!(
        "GlideSend {} battery log, hour by hour (hour = its start, seconds since 1970, UTC)\n\
         hour,on_screen_s,off_screen_s,ready_off_screen_s,cpu_ms,wake_lock_ms,probes,rounds,scans,address_checks,notice_ticks,starts\n",
        env!("CARGO_PKG_VERSION")
    );
    for (hour, t) in hours {
        out.push_str(&format!(
            "{hour},{},{},{},{},{},{},{},{},{},{},{}\n",
            t.front,
            t.back,
            t.ready,
            t.cpu_ms,
            t.wake_ms,
            t.probes,
            t.rounds,
            t.scans,
            t.addr,
            t.notice,
            t.starts
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sampler(now: u64) -> Sampler {
        Sampler {
            window_start: now,
            last: now,
            front: 0,
            back: 0,
            ready: 0,
            cpu_at_start: 1000,
            wake_at_start: 0,
            counts_at_start: [0; JOBS],
        }
    }

    #[test]
    fn time_goes_to_the_state_the_app_was_in() {
        let dir = std::env::temp_dir().join(format!("ss-battery-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let mut s = sampler(1000);
        s.sample(&dir, 1010, true, false);
        s.sample(&dir, 1040, false, true);
        s.sample(&dir, 1100, false, false);
        assert_eq!((s.front, s.back, s.ready), (10, 90, 30));
        let line: serde_json::Value =
            serde_json::from_str(&s.take_line(1100, 1250, 400, [3, 1, 0, 9, 20])).unwrap();
        assert_eq!(line["span"], 100);
        assert_eq!(line["cpu_ms"], 250);
        assert_eq!(line["wake_ms"], 400);
        assert_eq!(line["probes"], 3);
        assert_eq!(line["notice"], 20);
        // The next window starts from there.
        assert_eq!((s.front, s.back, s.ready, s.cpu_at_start), (0, 0, 0, 1250));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn days_and_hours_add_up_and_restarts_count() {
        let text = concat!(
            "{\"t\":3600,\"start\":\"0.5.30\"}\n",
            "{\"t\":3900,\"front\":100,\"back\":200,\"ready\":150,\"cpu_ms\":40,\"wake_ms\":0,\"probes\":2}\n",
            "{\"t\":7300,\"front\":0,\"back\":300,\"ready\":300,\"cpu_ms\":10,\"wake_ms\":5,\"scans\":1}\n",
            "not json\n",
            "{\"t\":90000,\"front\":5,\"back\":0,\"ready\":0,\"cpu_ms\":1}\n",
        );
        let lines = parse(text);
        let days = by_day(&lines, |t| i64::try_from(t / 86_400).ok());
        assert_eq!(days.len(), 2);
        assert_eq!(days[0].0, 90000, "newest first");
        let first = days[1].1;
        assert_eq!((first.front, first.back, first.ready, first.cpu_ms), (100, 500, 450, 50));
        assert_eq!((first.wake_ms, first.probes, first.scans, first.starts), (5, 2, 1, 1));
        let text = hourly(&lines);
        assert!(text.contains("\n3600,100,200,150,40,0,2,0,0,0,0,1\n"), "{text}");
        assert!(text.contains("\n7200,0,300,300,10,5,0,0,1,0,0,0\n"), "{text}");
    }

    #[test]
    fn the_newer_half_keeps_whole_lines() {
        let text = "aaaa\nbbbb\ncccc\ndddd\n";
        assert_eq!(newer_half(text), "dddd\n");
        assert_eq!(newer_half("é\né\né\n"), "é\n");
        assert_eq!(newer_half(""), "");
    }
}
