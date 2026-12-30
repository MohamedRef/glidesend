//! Voice messages: recorded in a chat with the microphone button, sent as an audio file the
//! moment Send is pressed, and played in the chat where they arrive.
//!
//! The page records ([`RECORDER`]): the WebView's `MediaRecorder` where it can make a compressed
//! file (AAC in `.m4a` first, which every phone and computer plays; else Opus in `.webm` or
//! `.ogg`), and otherwise a 16 kHz mono `.wav` made from the microphone's samples (WebKitGTK on
//! Linux, whose recorder has no encoders). Rust writes what was said to disk every second
//! ([`Recording`]), so a recording outlives the app closing in the middle of it; the finished file
//! is kept in the private folder's `voice/` and sent like any other file, so LocalSend and other
//! apps get an ordinary audio file.
//!
//! While it records the page draws the sound's level; in the chat the message shows the shape of
//! its sound ([`WAVE`]), which fills as it plays ([`PLAYER`]).
//!
//! The microphone on each platform:
//! - **Android:** the app asks for the Microphone permission itself first (`askGlideSendMic`),
//!   as it does for the camera; wry then lets the page use it.
//! - **macOS:** the system asks once (`NSMicrophoneUsageDescription`, scripts/macos-bundle.sh).
//! - **Windows:** WebView2 asks once.
//! - **Linux:** WebKitGTK's media stream is turned on, and its permission request is answered
//!   yes only while GlideSend itself is recording (`platform::allow_microphone`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use glidesend_core::model::QueuedFile;
use serde::{Deserialize, Serialize};

/// How many recorded voice messages are kept; older ones go when a new one comes, but none that
/// a message, a draft or the queue still shows.
const KEPT: usize = 300;

/// The longest voice message; recording stops there, and what was said waits to be sent.
pub const LONGEST_SECS: u64 = 15 * 60;

/// A voice message larger than this is not played in the chat (it can still be opened).
pub const MOST_PLAYED: u64 = 40 * 1024 * 1024;

/// The folder recorded voice messages are kept in.
pub fn folder(config_dir: &Path) -> PathBuf {
    config_dir.join("voice")
}

/// The file extension for what the page recorded.
pub fn extension(mime: &str) -> &'static str {
    let mime = mime.trim().to_ascii_lowercase();
    let base = mime.split(';').next().unwrap_or_default().trim().to_string();
    match base.as_str() {
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" | "audio/aac" => "m4a",
        "audio/webm" => "webm",
        "audio/ogg" => "ogg",
        "audio/wav" | "audio/wave" | "audio/x-wav" => "wav",
        _ => "webm",
    }
}

/// The MIME type a voice message is sent as (without the codec).
pub fn sent_mime(mime: &str) -> &'static str {
    match extension(mime) {
        "m4a" => "audio/mp4",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        _ => "audio/webm",
    }
}

/// What a voice message is called: "Voice message" and the local time it was recorded
/// ("Voice message 2026-12-22 17.40.12.m4a").
pub fn name_for(mime: &str, now: u64) -> String {
    let stamp = crate::ui::local_time(now)
        .map(|(y, _, d, m, h, mi)| format!(" {}-{m:02}-{d:02} {h:02}.{mi:02}.{:02}", y + 1900, now % 60))
        .unwrap_or_default();
    format!("Voice message{stamp}.{}", extension(mime))
}

/// Whether a file of this name plays in the chat: audio files, and a `.webm` that is a voice
/// message (other `.webm` files are videos).
pub fn playable(name: &str) -> bool {
    let Some(ext) = Path::new(name).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    match ext.to_ascii_lowercase().as_str() {
        "m4a" | "mp3" | "ogg" | "oga" | "opus" | "wav" | "aac" | "flac" => true,
        "webm" => name.starts_with("Voice message"),
        _ => false,
    }
}

/// The MIME type the page plays a file of this name as.
fn play_mime(name: &str) -> &'static str {
    let ext = Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    match ext.as_str() {
        "m4a" | "aac" => "audio/mp4",
        "mp3" => "audio/mpeg",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        _ => "audio/webm",
    }
}

/// The folder recordings are written to while they are made.
fn unfinished(config_dir: &Path) -> PathBuf {
    config_dir.join("recording")
}

/// Less than this many bytes say nothing worth bringing back after the app closed.
const LEAST_KEPT: u64 = 2048;

/// What is noted beside a recording while it is made, to bring it back.
#[derive(Serialize, Deserialize)]
struct Note {
    peer: String,
    mime: String,
    started: u64,
}

/// A voice message being recorded, on disk from its first second on. Dropping it leaves the files
/// for [`recover`]; [`Recording::finish`] and [`Recording::discard`] take them away.
pub struct Recording {
    note: Note,
    sound: PathBuf,
    beside: PathBuf,
    file: std::fs::File,
}

impl Recording {
    /// Starts the file of a recording for the chat with `peer`.
    pub fn start(config_dir: &Path, peer: &str, mime: &str, now: u64) -> std::io::Result<Self> {
        use std::io::Write as _;
        let dir = unfinished(config_dir);
        std::fs::create_dir_all(&dir)?;
        let id = uuid::Uuid::new_v4().to_string();
        let (sound, beside) = (dir.join(format!("{id}.part")), dir.join(format!("{id}.json")));
        let note = Note { peer: peer.to_string(), mime: mime.to_string(), started: now };
        std::fs::write(&beside, serde_json::to_vec(&note)?)?;
        let mut file = std::fs::File::create(&sound)?;
        if extension(mime) == "wav" {
            // Its sizes are filled in once the length is known.
            file.write_all(&wav_header(0))?;
        }
        Ok(Self { note, sound, beside, file })
    }

    /// Adds the next second of sound.
    pub fn add(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        use std::io::Write as _;
        self.file.write_all(bytes)
    }

    /// The recording is over: keeps it among the voice messages and returns it as a file to send.
    pub fn finish(self, config_dir: &Path, in_use: &HashSet<PathBuf>) -> Option<QueuedFile> {
        let Self { note, sound, beside, file } = self;
        drop(file);
        let kept = keep(&folder(config_dir), &note, &sound, in_use);
        if kept.is_some() {
            let _ = std::fs::remove_file(beside);
        }
        kept
    }

    /// Deletes what was recorded.
    pub fn discard(self) {
        let Self { sound, beside, file, .. } = self;
        drop(file);
        let _ = std::fs::remove_file(sound);
        let _ = std::fs::remove_file(beside);
    }
}

/// Brings back the recordings the app was closed in the middle of, each with the chat it was made
/// in. Called once, at the start, before anything records.
pub fn recover(config_dir: &Path, in_use: &HashSet<PathBuf>) -> Vec<(String, QueuedFile)> {
    let Ok(entries) = std::fs::read_dir(unfinished(config_dir)) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for beside in entries.flatten().map(|e| e.path()) {
        if beside.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let sound = beside.with_extension("part");
        let note = std::fs::read(&beside).ok().and_then(|b| serde_json::from_slice::<Note>(&b).ok());
        let enough = std::fs::metadata(&sound).is_ok_and(|m| m.len() >= LEAST_KEPT);
        if let (Some(note), true) = (note, enough) {
            let Some(file) = keep(&folder(config_dir), &note, &sound, in_use) else {
                // Not now (no room, say): it stays for the next start.
                continue;
            };
            found.push((note.started, note.peer, file));
        }
        let _ = std::fs::remove_file(&sound);
        let _ = std::fs::remove_file(&beside);
    }
    found.sort_by_key(|(started, _, _)| *started);
    found.into_iter().map(|(_, peer, file)| (peer, file)).collect()
}

/// Moves the recorded `sound` into `dir` under a voice message's name.
fn keep(dir: &Path, note: &Note, sound: &Path, in_use: &HashSet<PathBuf>) -> Option<QueuedFile> {
    if extension(&note.mime) == "wav" {
        finish_wav(sound).ok()?;
    }
    std::fs::create_dir_all(dir).ok()?;
    let path = crate::platform::free_path(dir, &name_for(&note.mime, note.started))?;
    std::fs::rename(sound, &path).ok()?;
    crate::paste::prune(dir, KEPT, in_use);
    Some(crate::paste::as_file(path, sent_mime(&note.mime)))
}

/// The samples a second of the `.wav` the page makes where it has no encoder.
const WAV_RATE: u32 = 16_000;

/// The header of a mono 16-bit `.wav` with `data` bytes of samples.
fn wav_header(data: u32) -> Vec<u8> {
    let mut h = Vec::with_capacity(44);
    h.extend(b"RIFF");
    h.extend(data.saturating_add(36).to_le_bytes());
    h.extend(b"WAVEfmt ");
    h.extend(16u32.to_le_bytes());
    h.extend(1u16.to_le_bytes());
    h.extend(1u16.to_le_bytes());
    h.extend(WAV_RATE.to_le_bytes());
    h.extend((WAV_RATE * 2).to_le_bytes());
    h.extend(2u16.to_le_bytes());
    h.extend(16u16.to_le_bytes());
    h.extend(b"data");
    h.extend(data.to_le_bytes());
    h
}

/// Writes a recorded `.wav`'s real length into its header.
fn finish_wav(path: &Path) -> std::io::Result<()> {
    use std::io::{Seek as _, Write as _};
    let mut file = std::fs::OpenOptions::new().write(true).open(path)?;
    let data = file.metadata()?.len().saturating_sub(44);
    file.seek(std::io::SeekFrom::Start(0))?;
    file.write_all(&wav_header(u32::try_from(data).unwrap_or(u32::MAX)))
}

/// Whether the shape of this file's sound is drawn before it is played: voice messages and other
/// short sounds, which are quick to read.
pub fn drawn_early(name: &str, size: u64) -> bool {
    size <= if name.starts_with("Voice message") { 8 * 1024 * 1024 } else { 1024 * 1024 }
}

/// The largest file whose sound is drawn at all; a longer song only shows how far it got.
pub const MOST_DRAWN: u64 = 12 * 1024 * 1024;

/// How many bars show a sound's shape.
pub const BARS: usize = 48;

/// The shape of a sound: its length in seconds and the height of each bar (0 to 100).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct Shape {
    pub length: f64,
    pub bars: Vec<u8>,
}

static SHAPES: Mutex<Vec<(String, Shape)>> = Mutex::new(Vec::new());

/// How many shapes are remembered while the app runs.
const SHAPES_KEPT: usize = 400;

/// The shape of the sound at `place`, when it was read before.
pub fn known_shape(place: &str) -> Option<Shape> {
    let shapes = SHAPES.lock().unwrap_or_else(|p| p.into_inner());
    shapes.iter().find(|(at, _)| at == place).map(|(_, shape)| shape.clone())
}

/// Remembers the shape of the sound at `place`.
pub fn remember_shape(place: String, shape: Shape) {
    let mut shapes = SHAPES.lock().unwrap_or_else(|p| p.into_inner());
    shapes.retain(|(at, _)| *at != place);
    if shapes.len() >= SHAPES_KEPT {
        shapes.remove(0);
    }
    shapes.push((place, shape));
}

/// One sound is read for its shape at a time, so a chat full of them opens at once.
pub static READING: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

/// The bars of a sound as an SVG path in a box `BARS * 4` wide and 28 high; low even bars while
/// its shape is not known.
pub fn bars_path(shape: Option<&Shape>) -> String {
    use std::fmt::Write as _;
    let mut path = String::new();
    for i in 0..BARS {
        let level = shape.and_then(|s| s.bars.get(i)).copied().unwrap_or(0).min(100);
        let height = 3.0 + f64::from(level) * 0.23;
        let _ = write!(path, "M{} {:.1}v{height:.1}", i * 4 + 2, 14.0 - height / 2.0);
    }
    path
}

/// "1:05": a time in a sound.
pub fn clock(seconds: f64) -> String {
    let s = if seconds.is_finite() && seconds > 0.0 { seconds as u64 } else { 0 };
    format!("{}:{:02}", s / 60, s % 60)
}

/// The file at `place` (where it was saved or recorded) as a `data:` URL the page plays; `None`
/// when it cannot be read or is larger than [`MOST_PLAYED`].
pub async fn data_url(
    place: String,
    name: String,
    folders: Vec<crate::savefolder::Picked>,
) -> Option<String> {
    use base64::Engine as _;
    tokio::task::spawn_blocking(move || {
        use std::io::Read as _;
        let file = crate::thumbs::open(&place, &folders)?;
        let mut bytes = Vec::new();
        file.take(MOST_PLAYED + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 > MOST_PLAYED || bytes.is_empty() {
            return None;
        }
        let data = base64::engine::general_purpose::STANDARD.encode(&bytes);
        Some(format!("data:{};base64,{data}", play_mime(&name)))
    })
    .await
    .ok()
    .flatten()
}

/// What the page says while it records ([`RECORDER`]).
#[derive(Debug, Deserialize)]
pub struct Said {
    /// `recording`, `part`, `failed`, `done` or `cancelled`.
    pub event: String,
    /// `failed`: the browser's error name (`NotAllowedError`, `NotFoundError`, …). `done`: what
    /// ended it, when Send did not (`lost`, `hidden`, `long`); it then waits to be sent.
    #[serde(default)]
    pub reason: String,
    /// `recording`: the MIME type of what follows.
    #[serde(default)]
    pub mime: String,
    /// `part`: the next bytes of the recording, in base64.
    #[serde(default)]
    pub data: String,
}

/// Records from the microphone until Rust sends `"stop"`, `"long"` or `"cancel"`, the microphone
/// goes away, or Android takes the app off the screen, handing over each second as it is recorded;
/// `done` comes after the last of them. The microphone is let go in every case.
/// Meanwhile it draws the sound's level on the canvas `rec-wave`, the newest on the right.
pub const RECORDER: &str = r#"
const say = (m) => dioxus.send(m);
let stream = null;
try {
    stream = await navigator.mediaDevices.getUserMedia({
        audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true },
    });
} catch (e) {
    say({ event: 'failed', reason: (e && e.name) || 'Error' });
}
if (stream) {
    let drawing = 0;
    let ctx = null;
    try {
    let sent = 0;
    // What ends it other than an order: the microphone went away, or Android took the app off the
    // screen, where a microphone hears only silence.
    const over = new Promise((r) => {
        stream.getTracks().forEach((t) => t.addEventListener('ended', () => r('lost')));
        if (/Android/.test(navigator.userAgent)) {
            document.addEventListener('visibilitychange', () => { if (document.hidden) r('hidden'); });
        }
    });
    // Parts go over one after another, in the order they were recorded.
    let sending = Promise.resolve();
    const part = (blob) => {
        sending = sending.then(() => new Promise((done) => {
            const reader = new FileReader();
            reader.onload = () => {
                const data = String(reader.result).split(',')[1] || '';
                if (data) { sent += blob.size; say({ event: 'part', data }); }
                done();
            };
            reader.onerror = () => done();
            reader.readAsDataURL(blob);
        }));
    };
    const types = ['audio/mp4;codecs=mp4a.40.2', 'audio/webm;codecs=opus', 'audio/mp4', 'audio/ogg;codecs=opus'];
    const type = (window.MediaRecorder && types.find((t) => MediaRecorder.isTypeSupported(t))) || '';
    const Ctx = window.AudioContext || window.webkitAudioContext;
    let source = null;
    try {
        ctx = new Ctx();
        source = ctx.createMediaStreamSource(stream);
        ctx.resume();
    } catch (_) {}
    let finish;
    let drop;
    if (type) {
        let heard = stream;
        if (source && /Linux/.test(navigator.userAgent) && !/Android/.test(navigator.userAgent)) {
            // WebKitGTK's recorder makes an empty file of the microphone itself, not of this.
            const through = ctx.createMediaStreamDestination();
            source.connect(through);
            heard = through.stream;
        }
        const rec = new MediaRecorder(heard, { mimeType: type, audioBitsPerSecond: 64000 });
        say({ event: 'recording', mime: type });
        rec.ondataavailable = (e) => { if (e.data && e.data.size) part(e.data); };
        const stopped = new Promise((r) => { rec.onstop = r; });
        rec.start(1000);
        // A microphone unplugged meanwhile has ended the recording already: what it holds goes.
        finish = async () => { if (rec.state !== 'inactive') rec.stop(); await stopped; };
        drop = () => { rec.ondataavailable = null; try { rec.stop(); } catch (_) {} };
    } else {
        // No encoder in this WebView: 16 kHz mono 16-bit samples, which Rust makes a WAV of.
        say({ event: 'recording', mime: 'audio/wav' });
        const node = ctx.createScriptProcessor(4096, 1, 1);
        const step = ctx.sampleRate / 16000;
        let waiting = [];
        // The sample being averaged, and how much of the next one this block still owes.
        let sum = 0, count = 0, at = 0;
        const hand = () => {
            if (!waiting.length) return;
            const out = new DataView(new ArrayBuffer(waiting.length * 2));
            waiting.forEach((v, i) => out.setInt16(i * 2, v < 0 ? v * 0x8000 : v * 0x7fff, true));
            waiting = [];
            part(new Blob([out.buffer]));
        };
        node.onaudioprocess = (e) => {
            for (const v of e.inputBuffer.getChannelData(0)) {
                // The mean of the samples each new one stands for.
                sum += v; count += 1; at += 1;
                if (at >= step) {
                    waiting.push(Math.max(-1, Math.min(1, sum / count)));
                    at -= step; sum = 0; count = 0;
                }
            }
            if (waiting.length >= 16000) hand();
        };
        source.connect(node);
        node.connect(ctx.destination);
        const end = () => { node.onaudioprocess = null; node.disconnect(); };
        finish = async () => { end(); hand(); };
        drop = end;
    }
    // The level, about 14 times a second.
    if (source) {
        const meter = ctx.createAnalyser();
        meter.fftSize = 2048;
        source.connect(meter);
        const wave = new Uint8Array(meter.fftSize);
        const levels = [];
        drawing = setInterval(() => {
            meter.getByteTimeDomainData(wave);
            let peak = 0;
            for (const v of wave) peak = Math.max(peak, Math.abs(v - 128) / 128);
            levels.push(Math.sqrt(peak));
            if (levels.length > 400) levels.shift();
            const canvas = document.getElementById('rec-wave');
            if (!canvas || !canvas.clientWidth) return;
            const dense = window.devicePixelRatio || 1;
            const [w, h] = [canvas.clientWidth, canvas.clientHeight];
            if (canvas.width !== Math.round(w * dense)) { canvas.width = Math.round(w * dense); canvas.height = Math.round(h * dense); }
            const pen = canvas.getContext('2d');
            pen.setTransform(dense, 0, 0, dense, 0, 0);
            pen.clearRect(0, 0, w, h);
            pen.fillStyle = getComputedStyle(canvas).color;
            for (let i = 0; i * 5 < w; i++) {
                const level = levels[levels.length - 1 - i];
                const tall = Math.max(3, (level || 0) * h);
                pen.globalAlpha = level === undefined ? 0.35 : 1;
                pen.fillRect(w - 3 - i * 5, (h - tall) / 2, 3, tall);
            }
        }, 70);
    }
    const order = await Promise.race([dioxus.recv(), over]);
    if (order === 'cancel') {
        drop();
        say({ event: 'cancelled' });
    } else {
        await finish();
        await sending;
        if (sent) say({ event: 'done', reason: order === 'stop' ? '' : order });
        else say({ event: 'failed', reason: 'Empty' });
    }
    } catch (e) {
        say({ event: 'failed', reason: 'Recorder' });
    }
    clearInterval(drawing);
    stream.getTracks().forEach((t) => t.stop());
    if (ctx) { try { ctx.close(); } catch (_) {} }
}
await new Promise(() => {});
"#;

/// Reads a sound (sent as how many bars to make, then its `data:` URL) and answers with its
/// [`Shape`], or `null`.
pub const WAVE: &str = r#"
const BARS = await dioxus.recv();
const url = await dioxus.recv();
let answer = null;
try {
    const bytes = await (await fetch(url)).arrayBuffer();
    const Off = window.OfflineAudioContext || window.webkitOfflineAudioContext;
    // Few samples a second are enough for its shape, and keep a long one small.
    const sound = await new Off(1, 1, 8000).decodeAudioData(bytes);
    const heard = sound.getChannelData(0);
    const peaks = [];
    for (let i = 0; i < BARS; i++) {
        const from = Math.floor(i * heard.length / BARS), to = Math.floor((i + 1) * heard.length / BARS);
        let sum = 0;
        for (let j = from; j < to; j++) sum += heard[j] * heard[j];
        peaks.push(Math.sqrt(sum / Math.max(1, to - from)));
    }
    const top = Math.max(...peaks, 0.01);
    answer = { length: sound.duration, bars: peaks.map((p) => Math.round(100 * Math.sqrt(p / top))) };
} catch (_) {}
dioxus.send(answer);
"#;

/// Where a playing sound is ([`PLAYER`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Playing {
    pub at: f64,
    /// Its length in seconds; 0 while the page does not know it.
    pub length: f64,
    pub on: bool,
    pub failed: bool,
}

/// Runs one `audio` element of the chat: takes its id, then `toggle`, `seek:<0 to 1>` and
/// `speed:<rate>`, and tells where it is. Starting one pauses the others.
pub const PLAYER: &str = r#"
const audio = document.getElementById(await dioxus.recv());
if (audio) {
    const tell = (failed) => dioxus.send({
        at: audio.currentTime || 0,
        length: Number.isFinite(audio.duration) ? audio.duration : 0,
        on: !audio.paused && !audio.ended,
        failed: failed === true,
    });
    for (const event of ['play', 'pause', 'ended', 'timeupdate', 'seeked', 'durationchange']) {
        audio.addEventListener(event, () => tell());
    }
    audio.addEventListener('error', () => tell(true));
    const start = () => {
        document.querySelectorAll('audio.voice-audio').forEach((other) => { if (other !== audio) other.pause(); });
        audio.play().catch((e) => { if (e.name !== 'AbortError') tell(true); });
    };
    start();
    while (true) {
        const order = String(await dioxus.recv());
        if (order === 'toggle') {
            if (audio.paused || audio.ended) start(); else audio.pause();
        } else if (order.startsWith('seek:')) {
            const [part, length] = order.slice(5).split('/').map(Number);
            const whole = Number.isFinite(audio.duration) ? audio.duration : length;
            if (whole > 0) audio.currentTime = part * whole;
        } else if (order.startsWith('speed:')) {
            audio.playbackRate = Number(order.slice(6)) || 1;
        }
    }
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_is_named_and_typed_by_what_the_page_made() {
        assert_eq!(extension("audio/mp4;codecs=mp4a.40.2"), "m4a");
        assert_eq!(extension("audio/webm;codecs=opus"), "webm");
        assert_eq!(extension("audio/ogg; codecs=opus"), "ogg");
        assert_eq!(extension("audio/wav"), "wav");
        assert_eq!(sent_mime("audio/mp4;codecs=mp4a.40.2"), "audio/mp4");
        let name = name_for("audio/webm;codecs=opus", 1_797_694_643);
        assert!(name.starts_with("Voice message 20") && name.ends_with(".webm"), "{name}");
    }

    #[test]
    fn audio_files_and_voice_messages_play_in_the_chat_videos_do_not() {
        assert!(playable("Voice message 2026-12-22 10.00.00.webm"));
        assert!(playable("song.MP3"));
        assert!(playable("note.m4a"));
        assert!(!playable("clip.webm"));
        assert!(!playable("clip.mp4"));
        assert!(!playable("readme"));
    }

    fn temp() -> PathBuf {
        std::env::temp_dir().join(format!("glidesend-voice-{}", uuid::Uuid::new_v4()))
    }

    #[tokio::test]
    async fn a_kept_voice_message_plays_from_where_it_was_kept() {
        let dir = temp();
        let mut rec = Recording::start(&dir, "tab", "audio/mp4;codecs=mp4a.40.2", 0).unwrap();
        rec.add(b"voi").unwrap();
        rec.add(b"ce").unwrap();
        let kept = rec.finish(&dir, &HashSet::new()).unwrap();
        let name = name_for("audio/mp4", 0);
        assert_eq!(kept.source.mime_type(), "audio/mp4");
        assert_eq!(kept.source.display_name(), name);
        let url = data_url(kept.origin.clone().unwrap(), name, Vec::new()).await.unwrap();
        assert_eq!(url, "data:audio/mp4;base64,dm9pY2U=");
        assert_eq!(std::fs::read_dir(unfinished(&dir)).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_recording_the_app_closed_in_comes_back_in_its_chat() {
        let dir = temp();
        let mut cut = Recording::start(&dir, "tab", "audio/wav", 50).unwrap();
        cut.add(&[7u8; 4000]).unwrap();
        // The app ends here: nothing says the recording is over.
        drop(cut);
        // One with nothing in it, and one thrown away, do not come back.
        drop(Recording::start(&dir, "tab", "audio/webm", 60).unwrap());
        let mut thrown = Recording::start(&dir, "tab", "audio/webm", 70).unwrap();
        thrown.add(&[1u8; 4000]).unwrap();
        thrown.discard();

        let found = recover(&dir, &HashSet::new());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "tab");
        let bytes = std::fs::read(found[0].1.origin.as_deref().unwrap()).unwrap();
        assert_eq!(bytes.len(), 4044);
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 4000);
        assert!(recover(&dir, &HashSet::new()).is_empty(), "only once");
        assert_eq!(std::fs::read_dir(unfinished(&dir)).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_sound_is_drawn_as_bars_and_its_time_reads_as_a_clock() {
        let shape = Shape { length: 3.0, bars: vec![100; BARS] };
        let drawn = bars_path(Some(&shape));
        assert_eq!(drawn.matches('M').count(), BARS);
        assert!(drawn.starts_with("M2 1.0v26.0"), "{drawn}");
        assert!(bars_path(None).starts_with("M2 12.5v3.0"));
        assert_eq!(clock(65.9), "1:05");
        assert_eq!(clock(f64::NAN), "0:00");
        assert!(drawn_early("Voice message 2026.m4a", 5 << 20) && !drawn_early("song.mp3", 5 << 20));
        remember_shape("a".into(), shape.clone());
        assert_eq!(known_shape("a"), Some(shape));
        assert_eq!(known_shape("b"), None);
    }
}
