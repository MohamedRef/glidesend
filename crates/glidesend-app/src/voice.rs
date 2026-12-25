//! Voice messages: recorded in a chat with the microphone button, sent as an audio file the
//! moment Send is pressed, and played in the chat where they arrive.
//!
//! The page records ([`RECORDER`]): the WebView's `MediaRecorder` where it can make a compressed
//! file (AAC in `.m4a` first, which every phone and computer plays; else Opus in `.webm` or
//! `.ogg`), and otherwise a 16 kHz mono `.wav` made from the microphone's samples (WebKitGTK on
//! Linux, whose recorder has no encoders). Rust keeps the file in the private folder's `voice/`
//! and sends it like any other file, so LocalSend and other apps get an ordinary audio file.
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

use glidesend_core::model::QueuedFile;
use serde::Deserialize;

/// How many recorded voice messages are kept; older ones go when a new one comes, but none that
/// still waits to be sent.
const KEPT: usize = 300;

/// The longest voice message; recording stops and it is sent when it gets there.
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

/// Keeps a recorded voice message in `dir` and returns it as a file to send.
pub fn keep(
    dir: &Path,
    name: &str,
    mime: &str,
    bytes: &[u8],
    unsent: &HashSet<PathBuf>,
) -> Option<QueuedFile> {
    std::fs::create_dir_all(dir).ok()?;
    let path = crate::platform::free_path(dir, name)?;
    std::fs::write(&path, bytes).ok()?;
    crate::paste::prune(dir, KEPT, unsent);
    Some(crate::paste::as_file(path, sent_mime(mime)))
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
    /// `recording`, `failed`, `done` or `cancelled`.
    pub event: String,
    /// `failed`: the browser's error name (`NotAllowedError`, `NotFoundError`, …).
    #[serde(default)]
    pub reason: String,
    /// `done`: the recording's MIME type and its bytes in base64.
    #[serde(default)]
    pub mime: String,
    #[serde(default)]
    pub data: String,
}

/// Records from the microphone until Rust sends `"stop"` (then hands the recording over) or
/// `"cancel"` (then drops it). The microphone is let go either way.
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
    const types = ['audio/mp4;codecs=mp4a.40.2', 'audio/mp4', 'audio/webm;codecs=opus', 'audio/ogg;codecs=opus'];
    const type = (window.MediaRecorder && types.find((t) => MediaRecorder.isTypeSupported(t))) || '';
    let finish;
    let drop;
    if (type) {
        const chunks = [];
        const rec = new MediaRecorder(stream, { mimeType: type, audioBitsPerSecond: 64000 });
        rec.ondataavailable = (e) => { if (e.data && e.data.size) chunks.push(e.data); };
        const stopped = new Promise((r) => { rec.onstop = r; });
        rec.start(1000);
        // A microphone unplugged meanwhile has ended the recording already: what it holds goes.
        finish = async () => { if (rec.state !== 'inactive') rec.stop(); await stopped; return new Blob(chunks, { type: rec.mimeType || type }); };
        drop = () => { try { rec.stop(); } catch (_) {} };
    } else {
        // No encoder in this WebView: 16 kHz mono 16-bit WAV from the microphone's samples.
        const Ctx = window.AudioContext || window.webkitAudioContext;
        const ctx = new Ctx();
        const source = ctx.createMediaStreamSource(stream);
        const node = ctx.createScriptProcessor(4096, 1, 1);
        const parts = [];
        node.onaudioprocess = (e) => parts.push(new Float32Array(e.inputBuffer.getChannelData(0)));
        source.connect(node);
        node.connect(ctx.destination);
        const end = async () => { node.disconnect(); source.disconnect(); await ctx.close(); };
        finish = async () => {
            await end();
            const from = ctx.sampleRate, to = 16000, step = from / to;
            let total = 0;
            for (const p of parts) total += p.length;
            const count = Math.floor(total / step);
            const all = new Float32Array(total);
            let at = 0;
            for (const p of parts) { all.set(p, at); at += p.length; }
            const out = new DataView(new ArrayBuffer(44 + count * 2));
            const text = (o, s) => { for (let i = 0; i < s.length; i++) out.setUint8(o + i, s.charCodeAt(i)); };
            text(0, 'RIFF'); out.setUint32(4, 36 + count * 2, true); text(8, 'WAVE');
            text(12, 'fmt '); out.setUint32(16, 16, true); out.setUint16(20, 1, true); out.setUint16(22, 1, true);
            out.setUint32(24, to, true); out.setUint32(28, to * 2, true); out.setUint16(32, 2, true);
            out.setUint16(34, 16, true); text(36, 'data'); out.setUint32(40, count * 2, true);
            for (let i = 0; i < count; i++) {
                // The mean of the samples this one stands for.
                const a = Math.floor(i * step), b = Math.min(total, Math.floor((i + 1) * step));
                let sum = 0;
                for (let j = a; j < b; j++) sum += all[j];
                const v = Math.max(-1, Math.min(1, sum / Math.max(1, b - a)));
                out.setInt16(44 + i * 2, v < 0 ? v * 0x8000 : v * 0x7fff, true);
            }
            return new Blob([out.buffer], { type: 'audio/wav' });
        };
        drop = () => { end(); };
    }
    say({ event: 'recording' });
    const order = await dioxus.recv();
    let blob = null;
    if (order === 'stop') {
        try { blob = await finish(); } catch (_) { blob = null; }
    } else {
        drop();
    }
    stream.getTracks().forEach((t) => t.stop());
    if (blob && blob.size) {
        const data = await new Promise((r) => {
            const reader = new FileReader();
            reader.onload = () => r(String(reader.result).split(',')[1] || '');
            reader.readAsDataURL(blob);
        });
        say({ event: 'done', mime: blob.type, data });
    } else if (order !== 'stop') {
        say({ event: 'cancelled' });
    } else {
        say({ event: 'failed', reason: 'Empty' });
    }
}
await new Promise(() => {});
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

    #[tokio::test]
    async fn a_kept_voice_message_plays_from_where_it_was_kept() {
        let dir = std::env::temp_dir().join(format!("glidesend-voice-{}", uuid::Uuid::new_v4()));
        let name = name_for("audio/mp4", 0);
        let kept = keep(&dir, &name, "audio/mp4;codecs=mp4a.40.2", b"voice", &HashSet::new()).unwrap();
        assert_eq!(kept.source.mime_type(), "audio/mp4");
        assert_eq!(kept.source.display_name(), name);
        let url = data_url(kept.origin.clone().unwrap(), name, Vec::new()).await.unwrap();
        assert_eq!(url, "data:audio/mp4;base64,dm9pY2U=");
        let _ = std::fs::remove_dir_all(dir);
    }
}
