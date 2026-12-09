//! Scanning a Fast Mode code inside GlideSend, as SHAREit's "Send" does: the camera shows in the
//! app, and pointing it at the code on the other phone joins that phone's network.
//!
//! The page only runs the camera (`getUserMedia`, which wry allows on Android after asking for
//! the Camera permission) and hands Rust a greyscale copy of what is on the screen. Rust finds the
//! QR codes there (rqrr), reads them, and decides what they mean ([`judge`]). The page then moves
//! the corner brackets onto the code Rust found: they glide to a code as soon as it shows, follow
//! it while the camera moves, and lock onto it once it reads as a Fast Mode code. One picture at a
//! time: the page waits for Rust's answer before it takes the next, so nothing queues up on a slow
//! phone. Once caught, the code is drawn to the front of the screen and read there, a check shows,
//! and the scanner closes while the phone joins the network (the page's `showCatch`).

use std::time::Duration;

use base64::Engine as _;
use dioxus::prelude::*;
use serde::{Deserialize, Serialize};

use crate::fastmode::{read_scanned_code, Credentials, FastInput, ScannedCode};
use crate::icons::{Ic, Icon};
use crate::state::{AppState, UiLang};
use crate::ui::tr;

/// The longer side of the picture the page sends, in pixels. The camera's 1280 × 720 is scaled
/// down to it; a Fast Mode code (version 4, 33 modules) a fifth of the screen wide still has 3
/// pixels a module. Reading one 640 × 360 picture took 2.8 ms without a code and 4.4 ms with one on
/// the test tablet (SM-X730), so the page can send pictures as fast as the camera makes them.
pub const LONG_SIDE: usize = 640;
/// Larger pictures are refused: a page bug must not make Rust allocate without bound.
const MAX_SIDE: usize = 1024;
const MIN_SIDE: usize = 32;
/// The longest the scanner waits for the page to finish showing the catch (the code coming to the
/// front, read, checked) before it closes anyway. The page takes about 1.2 s; the phone joins the
/// network meanwhile.
const CATCH_SHOWN_MAX: Duration = Duration::from_millis(2500);

/// The four corners of a code: (x, y) as fractions of the picture's width and height, going round
/// the code clockwise from its own top-left corner.
pub type Corners = [[f32; 2]; 4];

/// What the page sends. With a picture or what was found in one comes how long the page took
/// over the previous one (`prep_ms`) and how long Rust took to answer it (`trip_ms`).
#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum CameraMessage {
    /// A greyscale picture, `width` × `height` bytes row by row, base64.
    Frame {
        width: usize,
        height: usize,
        data: String,
        #[serde(default)]
        prep_ms: f64,
        #[serde(default)]
        trip_ms: f64,
    },
    /// The codes Android's own reader found in a picture (the page's `BarcodeDetector`).
    Codes {
        codes: Vec<PageCode>,
        #[serde(default)]
        prep_ms: f64,
        #[serde(default)]
        trip_ms: f64,
    },
    /// The camera is on: how long after Rust's go the page had the camera's stream
    /// (`getUserMedia`), the video playing, and its QR reader ready, in ms.
    Started {
        #[serde(default)]
        camera_ms: f64,
        #[serde(default)]
        play_ms: f64,
        #[serde(default)]
        reader_ms: f64,
    },
    /// The camera did not start: the `name` of the browser's error (`NotAllowedError`, …).
    Error { name: String },
    /// The app went to the background, or the camera stopped.
    Hidden,
    /// The page has finished showing the catch of a Fast Mode code.
    Caught,
}

/// What Rust answers for each picture: where the brackets go, and how they look there.
#[derive(Debug, Serialize)]
struct Answer {
    /// `none` (no code: back to the middle), `track` (a code not read yet), `wrong` (a code that
    /// isn't a Fast Mode code) or `lock` (a Fast Mode code: the page stops taking pictures).
    state: &'static str,
    corners: Option<Corners>,
    /// With `lock`: the code read, drawn again (SVG), so the catch can show it sharp where the
    /// camera's picture of it is blurred.
    #[serde(skip_serializing_if = "Option::is_none")]
    code: Option<String>,
}

/// The camera on the page. It ends by itself, and lets the camera go, once the scanner's video
/// element has left the page. The script can arrive before the page shows the scanner (the two
/// travel separately), so it waits up to 2 s for the video element.
///
/// It sends the part of the camera picture that the screen shows (`object-fit: cover` crops the
/// rest), so a code is found anywhere in view and its corners, as fractions of that part, are
/// fractions of the screen too.
const CAMERA_JS: &str = r#"
let video = null;
for (let i = 0; i < 40 && !(video = document.getElementById('ss-scan-video')); i++) {
  await new Promise((r) => setTimeout(r, 50));
}
const target = document.getElementById('ss-scan-target');
if (!video || !target) {
  dioxus.send({ kind: 'error', name: 'NoVideo' });
  return;
}
// The brackets: a box placed by its centre, size and turn.
let angle = 0;
const place = (cx, cy, size, state) => {
  target.style.width = size + 'px';
  target.style.height = size + 'px';
  target.style.transform =
    'translate(' + cx + 'px, ' + cy + 'px) translate(-50%, -50%) rotate(' + angle + 'deg)';
  if (target.dataset.state !== state) target.dataset.state = state;
};
// Waiting upright in the clear space between the close button and the words at the bottom.
const rest = () => {
  angle = Math.round(angle / 90) * 90;
  const w = video.clientWidth;
  const h = video.clientHeight;
  const words = document.querySelector('.scan-bottom');
  const top = 72;
  const bottom = Math.max(top + 160, words ? words.getBoundingClientRect().top + 40 : h);
  place(w / 2, (top + bottom) / 2, Math.min(w * 0.68, (bottom - top) * 0.86), 'idle');
};
// The first place without gliding there.
target.style.transition = 'none';
rest();
void target.offsetWidth;
target.style.transition = '';
// Android's own QR reader, where the WebView offers it (the Shape Detection API, backed by Google
// Play services): it reads the whole camera picture in place, so only what it found goes to
// Rust. Without it, Rust reads a greyscale copy of each picture (rqrr). It gets ready while the
// camera starts.
let readerAt = 0;
const readerReady = (async () => {
  let found = null;
  try {
    if ('BarcodeDetector' in window) {
      const formats = await BarcodeDetector.getSupportedFormats();
      if (formats.includes('qr_code')) found = new BarcodeDetector({ formats: ['qr_code'] });
    }
  } catch (e) {}
  readerAt = performance.now();
  return found;
})();
// Rust first makes sure Android lets GlideSend use the camera.
if ((await dioxus.recv()) !== 'go') return;
const goAt = performance.now();

const media = navigator.mediaDevices;
if (!media || !media.getUserMedia) {
  dioxus.send({ kind: 'error', name: 'NoCamera' });
  return;
}
let stream;
try {
  stream = await media.getUserMedia({
    audio: false,
    video: { facingMode: { ideal: 'environment' }, width: { ideal: 1280 }, height: { ideal: 720 } },
  });
} catch (e) {
  dioxus.send({ kind: 'error', name: String((e && e.name) || 'Error') });
  return;
}
const cameraAt = performance.now();
const stop = () => stream.getTracks().forEach((t) => t.stop());
// Closed while Android asked for the permission.
if (!video.isConnected) {
  stop();
  return;
}
// Keep focusing while the phone moves, where the camera can. The video doesn't wait for it.
try {
  const track = stream.getVideoTracks()[0];
  const caps = track && track.getCapabilities ? track.getCapabilities() : {};
  if (caps.focusMode && caps.focusMode.includes('continuous')) {
    track.applyConstraints({ advanced: [{ focusMode: 'continuous' }] }).catch(() => {});
  }
} catch (e) {}
video.muted = true;
video.setAttribute('playsinline', '');
// Shown once pictures come: until then Android's WebView draws a large play icon in it.
video.addEventListener('playing', () => (video.dataset.live = ''), { once: true });
video.srcObject = stream;
try {
  await video.play();
} catch (e) {}
const playAt = performance.now();
let detector = await readerReady;
// For the scanner's timings: where the time until the first picture went.
dioxus.send({
  kind: 'started',
  camera_ms: cameraAt - goAt,
  play_ms: playAt - goAt,
  reader_ms: Math.max(0, readerAt - goAt),
});

const LONG = __LONG__;
const canvas = document.createElement('canvas');
const ctx = canvas.getContext('2d', { willReadFrequently: true });
let grey = new Uint8Array(0);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const gone = (async () => {
  while (video.isConnected) await sleep(250);
  return 'gone';
})();
// The camera's next picture, or a quarter of a second, whichever comes first.
const nextPicture = () =>
  new Promise((r) => {
    const t = setTimeout(r, 250);
    if (video.requestVideoFrameCallback) {
      video.requestVideoFrameCallback(() => {
        clearTimeout(t);
        r();
      });
    }
  });
const dist = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1]);

// Caught. The picture has stopped; the code, cut out of it, comes to the front of the dimmed
// picture, upright and larger, with the brackets round it; a line reads it; a check shows and
// rings go out from it, into the network; then the scanner fades. The page marks each step on the
// scanner (data-catch, words added one by one) and the stylesheet draws it. Where motion is
// reduced, only the check, in place.
const scanner = document.getElementById('ss-scan-screen');
const card = document.getElementById('ss-scan-card');
const shot = document.getElementById('ss-scan-shot');
const HOLD = 200;
const FLY = 380;
const READ = 280;
const DONE = 260;
const LEAVE = 180;
const showCatch = async (spot, crop, w, h, code) => {
  const steps = [];
  const step = (name) => {
    steps.push(name);
    scanner.dataset.catch = steps.join(' ');
  };
  if (!scanner) return;
  if (!card || !shot || !spot || matchMedia('(prefers-reduced-motion: reduce)').matches) {
    step('done');
    await sleep(450);
    return;
  }
  scanner.style.setProperty('--scan-read', READ + 'ms');
  scanner.style.setProperty('--scan-leave', LEAVE + 'ms');
  // At the front: in the middle, upright (the nearest quarter turn), larger.
  const big = Math.max(spot.size, Math.min(w * 0.62, h * 0.4, 340));
  const endX = w / 2;
  const endY = h * 0.44;
  const endAngle = Math.round(angle / 90) * 90;
  // The square under the brackets as the screen shows it, in the brackets' own frame, at the
  // card's largest size.
  const dpr = window.devicePixelRatio || 1;
  shot.width = shot.height = Math.max(1, Math.round(big * dpr));
  const g = shot.getContext('2d');
  g.fillStyle = '#000';
  g.fillRect(0, 0, shot.width, shot.height);
  const k = shot.width / spot.size;
  g.translate(shot.width / 2, shot.height / 2);
  g.scale(k, k);
  g.rotate((-angle * Math.PI) / 180);
  g.translate(-spot.cx, -spot.cy);
  g.scale(crop.scale, crop.scale);
  g.translate(-crop.sx, -crop.sy);
  g.imageSmoothingQuality = 'high';
  try {
    g.drawImage(video, 0, 0);
  } catch (e) {}
  // The code drawn again, sharp, revealed under the reading line: its modules fill the middle
  // 1/1.2 of the card, as the code fills the brackets, and it is turned as the code was in them.
  const crisp = document.getElementById('ss-scan-crisp');
  const viewBox = code && /viewBox="0 0 (\d+) /.exec(code);
  if (crisp && viewBox) {
    const side = Number(viewBox[1]);
    // qr_svg leaves a margin of 4 modules round the code.
    const grow = side / ((side - 8) * 1.2);
    crisp.innerHTML = code;
    crisp.style.width = crisp.style.height = grow * 100 + '%';
    crisp.style.transform =
      'translate(-50%, -50%) rotate(' + Math.round((spot.turn - angle) / 90) * 90 + 'deg)';
  }
  const box = (x, y, size, turn) => ({
    width: size + 'px',
    height: size + 'px',
    transform: 'translate(' + x + 'px, ' + y + 'px) translate(-50%, -50%) rotate(' + turn + 'deg)',
  });
  const from = box(spot.cx, spot.cy, spot.size, angle);
  Object.assign(card.style, from);
  target.style.transition = 'none';
  Object.assign(target.style, from);
  step('hold');
  await sleep(HOLD);
  step('fly');
  const fly = { duration: FLY, easing: 'cubic-bezier(0.05, 0.7, 0.1, 1)', fill: 'forwards' };
  card.animate([from, box(endX, endY, big, endAngle)], fly);
  target.animate([from, box(endX, endY, big * 1.16, endAngle)], fly);
  await sleep(FLY);
  step('read');
  await sleep(READ);
  step('done');
  await sleep(DONE);
  step('leave');
  await sleep(LEAVE);
};

// Where the brackets are on the code: centre and size, in screen pixels.
let spot = null;
let lastSeen = 0;
let lastSent = 0;
// How long the last picture took here and there and back, for the scanner's timings.
let prepMs = 0;
let tripMs = 0;
while (video.isConnected) {
  await nextPicture();
  const wait = 40 - (performance.now() - lastSent);
  if (wait > 0) await sleep(wait);
  if (document.hidden || stream.getVideoTracks().every((t) => t.readyState === 'ended')) {
    dioxus.send({ kind: 'hidden' });
    break;
  }
  const vw = video.videoWidth;
  const vh = video.videoHeight;
  const w = video.clientWidth;
  const h = video.clientHeight;
  if (!vw || !vh || !w || !h) continue;
  // The part of the picture on the screen, in camera pixels.
  const scale = Math.max(w / vw, h / vh);
  const sw = w / scale;
  const sh = h / scale;
  const sx = (vw - sw) / 2;
  const sy = (vh - sh) / 2;
  const started = performance.now();
  let message;
  if (detector) {
    let found;
    try {
      found = await detector.detect(video);
    } catch (e) {
      detector = null;
      continue;
    }
    const codes = found.map((code) => ({
      text: String(code.rawValue || ''),
      corners: code.cornerPoints.map((pt) => [(pt.x - sx) / sw, (pt.y - sy) / sh]),
    }));
    message = { kind: 'codes', codes };
  } else {
    const k = Math.min(1, LONG / Math.max(sw, sh));
    const fw = Math.max(1, Math.round(sw * k));
    const fh = Math.max(1, Math.round(sh * k));
    if (canvas.width !== fw || canvas.height !== fh) {
      canvas.width = fw;
      canvas.height = fh;
      grey = new Uint8Array(fw * fh);
    }
    ctx.drawImage(video, sx, sy, sw, sh, 0, 0, fw, fh);
    const px = ctx.getImageData(0, 0, fw, fh).data;
    for (let i = 0, j = 0; i < grey.length; i++, j += 4) {
      grey[i] = (px[j] * 77 + px[j + 1] * 150 + px[j + 2] * 29) >> 8;
    }
    let bin = '';
    for (let i = 0; i < grey.length; i += 0x8000) {
      bin += String.fromCharCode.apply(null, grey.subarray(i, i + 0x8000));
    }
    message = { kind: 'frame', width: fw, height: fh, data: btoa(bin) };
  }
  message.prep_ms = prepMs;
  message.trip_ms = tripMs;
  lastSent = performance.now();
  prepMs = lastSent - started;
  dioxus.send(message);
  const answer = await Promise.race([dioxus.recv(), gone]);
  if (!answer || answer === 'gone') break;
  tripMs = performance.now() - lastSent;
  const now = performance.now();
  if (answer.corners) {
    // Fractions of the picture on the screen are fractions of the video box.
    const p = answer.corners.map((c) => [c[0] * w, c[1] * h]);
    const cx = (p[0][0] + p[1][0] + p[2][0] + p[3][0]) / 4;
    const cy = (p[0][1] + p[1][1] + p[2][1] + p[3][1]) / 4;
    const side = (dist(p[0], p[1]) + dist(p[1], p[2]) + dist(p[2], p[3]) + dist(p[3], p[0])) / 4;
    const turn = (Math.atan2(p[1][1] - p[0][1], p[1][0] - p[0][0]) * 180) / Math.PI;
    // The brackets look the same a quarter turn round, so they turn the shortest way.
    angle += ((((turn - angle) % 90) + 135) % 90) - 45;
    spot = { cx, cy, turn, size: Math.max(48, side * 1.2) };
    place(cx, cy, spot.size, answer.state);
    lastSeen = now;
  } else if (now - lastSeen > 500) {
    rest();
  }
  if (answer.state === 'lock') {
    // Hold the picture still, show the catch, and tell Rust, which closes the scanner.
    video.pause();
    try {
      await showCatch(spot, { scale, sx, sy }, w, h, answer.code);
    } catch (e) {}
    dioxus.send({ kind: 'caught' });
    await gone;
    break;
  }
}
stop();
video.srcObject = null;
"#;

/// A code Android's reader found: its text and its corners, as fractions of the picture on the
/// screen.
#[derive(Debug, Deserialize)]
pub struct PageCode {
    text: String,
    corners: Vec<[f64; 2]>,
}

/// Longer texts are not codes this scanner acts on (a Wi-Fi code is well under 200 bytes).
const MAX_TEXT: usize = 2048;

/// The codes Android's reader found, as sightings: only those with four finite corners and a
/// text of a sane length.
pub fn page_sightings(codes: Vec<PageCode>) -> Vec<Sighting> {
    codes
        .into_iter()
        .filter(|code| code.text.len() <= MAX_TEXT)
        .filter_map(|code| {
            let points: [[f64; 2]; 4] = code.corners.try_into().ok()?;
            if !points.iter().flatten().all(|v| v.is_finite() && v.abs() < 10.0) {
                return None;
            }
            let corners = points.map(|[x, y]| [x as f32, y as f32]);
            Some(Sighting { corners, text: Some(code.text) })
        })
        .collect()
}

/// How a scan went, written to the log when the scanner closes (Android's logcat shows it under
/// `RustStdoutStderr`): which reader, where the time until the camera's first picture went (the
/// permission, the camera's stream, the video playing, the reader), how long each picture took,
/// how soon a code was first seen, read, and locked onto, and when the catch had shown.
struct ScanTimes {
    opened: std::time::Instant,
    reader: &'static str,
    first_picture: Option<Duration>,
    pictures: u32,
    prep_ms: f64,
    trip_ms: f64,
    read_ms: f64,
    first_seen: Option<Duration>,
    first_read: Option<Duration>,
    locked: Option<Duration>,
    /// When Rust told the page to start the camera (after Android's permission).
    go: Option<Duration>,
    /// The page's marks after that go, in ms: the camera's stream, the video playing, its QR
    /// reader ready.
    started: Option<[f64; 3]>,
    /// When the page had finished showing the catch.
    caught: Option<Duration>,
}

impl ScanTimes {
    fn new() -> Self {
        ScanTimes {
            opened: std::time::Instant::now(),
            reader: "none",
            first_picture: None,
            pictures: 0,
            prep_ms: 0.0,
            trip_ms: 0.0,
            read_ms: 0.0,
            first_seen: None,
            first_read: None,
            locked: None,
            go: None,
            started: None,
            caught: None,
        }
    }

    fn picture(&mut self, reader: &'static str, prep_ms: f64, trip_ms: f64, read: Duration) {
        self.reader = reader;
        self.first_picture.get_or_insert(self.opened.elapsed());
        self.pictures += 1;
        // The page reports each picture's times with the next one.
        if self.pictures > 1 {
            self.prep_ms += prep_ms;
            self.trip_ms += trip_ms;
        }
        self.read_ms += read.as_secs_f64() * 1000.0;
    }

    fn verdict(&mut self, verdict: &Verdict) {
        let now = self.opened.elapsed();
        match verdict {
            Verdict::Nothing => {}
            Verdict::Seen(_) => {
                self.first_seen.get_or_insert(now);
            }
            Verdict::Wrong(..) | Verdict::Join(..) => {
                self.first_seen.get_or_insert(now);
                self.first_read.get_or_insert(now);
            }
        }
        if matches!(verdict, Verdict::Join(..)) {
            self.locked = Some(now);
        }
    }
}

impl Drop for ScanTimes {
    fn drop(&mut self) {
        let ms = |d: Option<Duration>| d.map_or("-".to_string(), |d| d.as_millis().to_string());
        let per = |total: f64, n: u32| {
            if n == 0 {
                "-".to_string()
            } else {
                format!("{:.1}", total / f64::from(n))
            }
        };
        let later = self.pictures.saturating_sub(1);
        let mark = |i: usize| self.started.map_or("-".to_string(), |marks| format!("{:.0}", marks[i]));
        eprintln!(
            "glidesend scanner: reader={} go_ms={} camera_ms={} play_ms={} reader_ms={} first_picture_ms={} pictures={} open_ms={} page_ms_per_picture={} answer_ms_per_picture={} read_ms_per_picture={} first_seen_ms={} first_read_ms={} locked_ms={} caught_ms={}",
            self.reader,
            ms(self.go),
            mark(0),
            mark(1),
            mark(2),
            ms(self.first_picture),
            self.pictures,
            self.opened.elapsed().as_millis(),
            per(self.prep_ms, later),
            per(self.trip_ms, later),
            per(self.read_ms, self.pictures),
            ms(self.first_seen),
            ms(self.first_read),
            ms(self.locked),
            ms(self.caught),
        );
    }
}

/// A QR code in a camera picture: where its corners are, and its text when it could be read.
#[derive(Debug, Clone, PartialEq)]
pub struct Sighting {
    pub corners: Corners,
    pub text: Option<String>,
}

/// The QR codes in a greyscale picture (`width` × `height` bytes, base64). Nothing for a picture
/// of the wrong size.
pub fn read_frame(width: usize, height: usize, base64: &str) -> Vec<Sighting> {
    if !fits(width, height) {
        return Vec::new();
    }
    let Ok(pixels) = base64::engine::general_purpose::STANDARD.decode(base64) else {
        return Vec::new();
    };
    read_codes(width, height, &pixels)
}

fn fits(width: usize, height: usize) -> bool {
    (MIN_SIDE..=MAX_SIDE).contains(&width) && (MIN_SIDE..=MAX_SIDE).contains(&height)
}

/// The QR codes in a greyscale picture of `width` × `height` bytes, row by row: the ones read,
/// and the ones found but not read yet (blurred, far, at a slant), so the brackets can go to a
/// code before it reads.
pub fn read_codes(width: usize, height: usize, pixels: &[u8]) -> Vec<Sighting> {
    if !fits(width, height) || pixels.len() != width * height {
        return Vec::new();
    }
    let mut image = rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| pixels[y * width + x]);
    image
        .detect_grids()
        .into_iter()
        .filter_map(|grid| {
            let points = grid.bounds.map(|p| [p.x as f32, p.y as f32]);
            let text = grid.decode().ok().map(|(_, text)| text);
            if text.is_none() && !looks_like_a_code(&points, width as f32, height as f32) {
                return None;
            }
            let corners = points.map(|[x, y]| [x / width as f32, y / height as f32]);
            Some(Sighting { corners, text })
        })
        .collect()
}

/// Whether four corners found in a picture can be a code's: inside the picture, at least 12 pixels
/// a side, no side more than 3 times another, and convex. A code that reads needs no such check;
/// one that doesn't may be a pattern in the room, and the brackets must not jump to it.
fn looks_like_a_code(points: &[[f32; 2]; 4], width: f32, height: f32) -> bool {
    let inside = points.iter().all(|&[x, y]| {
        (-0.1 * width..=1.1 * width).contains(&x) && (-0.1 * height..=1.1 * height).contains(&y)
    });
    let sides: Vec<f32> = (0..4)
        .map(|i| {
            let ([ax, ay], [bx, by]) = (points[i], points[(i + 1) % 4]);
            (bx - ax).hypot(by - ay)
        })
        .collect();
    let shortest = sides.iter().copied().fold(f32::INFINITY, f32::min);
    let longest = sides.iter().copied().fold(0.0, f32::max);
    let turns: Vec<f32> = (0..4)
        .map(|i| {
            let ([ax, ay], [bx, by], [cx, cy]) = (points[i], points[(i + 1) % 4], points[(i + 2) % 4]);
            (bx - ax) * (cy - by) - (by - ay) * (cx - bx)
        })
        .collect();
    let convex = turns.iter().all(|&t| t > 0.0) || turns.iter().all(|&t| t < 0.0);
    inside && shortest >= 12.0 && longest <= 3.0 * shortest && convex
}

/// What the scanner makes of one picture.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    /// No code in view: the brackets go back to the middle.
    Nothing,
    /// A code not read yet: the brackets go to it and follow it.
    Seen(Corners),
    /// A code that isn't a Fast Mode code: the brackets show it is the wrong one.
    Wrong(Corners, ScannedCode),
    /// A Fast Mode code: the brackets lock onto it and the phone joins its network.
    Join(Corners, Credentials),
}

/// The code to act on among those in one picture: a Fast Mode code first, then any code read,
/// then the largest code not read yet.
pub fn judge(sightings: Vec<Sighting>) -> Verdict {
    let mut wrong = None;
    let mut seen: Option<(f32, Corners)> = None;
    for sighting in sightings {
        match sighting.text {
            Some(text) => match read_scanned_code(&text) {
                ScannedCode::FastMode(network) => return Verdict::Join(sighting.corners, network),
                other => {
                    wrong.get_or_insert((sighting.corners, other));
                }
            },
            None => {
                let size = area(&sighting.corners);
                if seen.is_none_or(|(largest, _)| size > largest) {
                    seen = Some((size, sighting.corners));
                }
            }
        }
    }
    match (wrong, seen) {
        (Some((corners, code)), _) => Verdict::Wrong(corners, code),
        (None, Some((_, corners))) => Verdict::Seen(corners),
        (None, None) => Verdict::Nothing,
    }
}

/// The area inside four corners (shoelace formula), in squared fractions of the picture.
fn area(corners: &Corners) -> f32 {
    let twice: f32 = (0..4)
        .map(|i| {
            let ([ax, ay], [bx, by]) = (corners[i], corners[(i + 1) % 4]);
            ax * by - bx * ay
        })
        .sum();
    twice.abs() / 2.0
}

/// The camera's problem, in words, and whether Android's settings are where to fix it.
/// `allowed` is Android's own answer about the Camera permission: a refused permission doesn't
/// always reach the page as `NotAllowedError` (when wry asked, a dismissed prompt let the page
/// try the camera anyway, and it failed as if another app had it).
fn camera_problem(lang: UiLang, name: &str, allowed: Option<bool>) -> (String, bool) {
    if allowed == Some(false) || matches!(name, "NotAllowedError" | "SecurityError") {
        let text = tr(
            lang,
            "GlideSend محتاج الكاميرا عشان يصوّر الكود. اسمح له بيها وجرّب تاني.",
            "GlideSend needs the camera to scan the code. Allow it, then try again.",
        );
        return (text.to_string(), true);
    }
    let text = match name {
        "NotFoundError" | "OverconstrainedError" | "NoCamera" => {
            tr(lang, "مفيش كاميرا على الجهاز ده.", "This device has no camera.").to_string()
        }
        "NotReadableError" | "AbortError" => tr(
            lang,
            "الكاميرا مستخدمة في برنامج تاني. اقفله وجرّب تاني.",
            "Another app is using the camera. Close it and try again.",
        )
        .to_string(),
        other => {
            if lang.is_ar() {
                format!("الكاميرا ماشتغلتش ({other}).")
            } else {
                lang.format("The camera didn't start ({other}).", &[("other", other.to_string())])
            }
        }
    };
    (text, false)
}

/// What to say about a code that isn't a Fast Mode code.
fn wrong_code_note(lang: UiLang, code: &ScannedCode) -> String {
    match code {
        ScannedCode::OtherWifi { ssid } => {
            if lang.is_ar() {
                format!("ده كود شبكة الواي فاي «{ssid}»، مش كود الوضع السريع. ادخلها من إعدادات الواي فاي.")
            } else {
                lang.format("That's the code of the Wi-Fi network “{ssid}”, not a Fast Mode code. Join it in Wi-Fi settings.", &[("ssid", ssid.to_string())])
            }
        }
        _ => tr(
            lang,
            "ده مش كود الوضع السريع. صوّر الكود اللي ظاهر على الموبايل التاني.",
            "That isn't a Fast Mode code. Scan the code the other phone shows.",
        )
        .to_string(),
    }
}

/// The scanner, over the whole screen. A Fast Mode code locks the brackets, joins that network and
/// closes it; another code says what it is and keeps scanning.
#[component]
pub fn ScanDialog(app_state: Signal<AppState>, mut open: Signal<bool>) -> Element {
    let lang = app_state.read().lang;
    // What stopped the camera, and whether Android's settings are where to fix it.
    let mut problem = use_signal(|| None::<(String, bool)>);
    let mut note = use_signal(|| None::<String>);
    let mut locked = use_signal(|| false);

    let mut camera_task = use_future(move || async move {
        let mut times = ScanTimes::new();
        let mut camera = document::eval(&CAMERA_JS.replace("__LONG__", &LONG_SIDE.to_string()));
        // Android's permission first, asked by GlideSend itself (see `platform::ask_camera`).
        if crate::platform::camera_allowed() == Some(false) && !crate::platform::ask_camera().await {
            let _ = camera.send("stop");
            problem.set(Some(camera_problem(lang, "NotAllowedError", crate::platform::camera_allowed())));
            return;
        }
        if camera.send("go").is_err() {
            return;
        }
        times.go = Some(times.opened.elapsed());
        loop {
            let Ok(message) = camera.recv::<CameraMessage>().await else {
                return;
            };
            match message {
                message @ (CameraMessage::Frame { .. } | CameraMessage::Codes { .. }) => {
                    let started = std::time::Instant::now();
                    let (reader, sightings, prep_ms, trip_ms) = match message {
                        CameraMessage::Frame { width, height, data, prep_ms, trip_ms } => {
                            let sightings =
                                tokio::task::spawn_blocking(move || read_frame(width, height, &data))
                                    .await
                                    .unwrap_or_default();
                            ("rqrr", sightings, prep_ms, trip_ms)
                        }
                        CameraMessage::Codes { codes, prep_ms, trip_ms } => {
                            ("android", page_sightings(codes), prep_ms, trip_ms)
                        }
                        _ => continue,
                    };
                    times.picture(reader, prep_ms, trip_ms, started.elapsed());
                    let verdict = judge(sightings);
                    times.verdict(&verdict);
                    let answer = match verdict {
                        Verdict::Nothing => Answer { state: "none", corners: None, code: None },
                        Verdict::Seen(corners) => {
                            Answer { state: "track", corners: Some(corners), code: None }
                        }
                        Verdict::Wrong(corners, code) => {
                            note.set(Some(wrong_code_note(lang, &code)));
                            Answer { state: "wrong", corners: Some(corners), code: None }
                        }
                        Verdict::Join(corners, network) => {
                            // The code the other phone shows is GlideSend's own drawing of this text.
                            let code = crate::fastmode::qr_svg(&crate::fastmode::wifi_qr_text(
                                &network.ssid,
                                &network.passphrase,
                            ));
                            let _ = camera.send(Answer { state: "lock", corners: Some(corners), code });
                            locked.set(true);
                            note.set(None);
                            crate::fastmode::send(FastInput::Join(network));
                            // A Fast Mode link goes both ways: the device that showed the code
                            // sends here too, as showing a code turns Receive on there.
                            crate::actions::set_receiving(app_state, true);
                            // The page shows the catch and says when it's done; the phone joins
                            // the network meanwhile.
                            let shown = async {
                                while let Ok(message) = camera.recv::<CameraMessage>().await {
                                    if matches!(message, CameraMessage::Caught | CameraMessage::Hidden) {
                                        break;
                                    }
                                }
                            };
                            let _ = tokio::time::timeout(CATCH_SHOWN_MAX, shown).await;
                            times.caught = Some(times.opened.elapsed());
                            open.set(false);
                            return;
                        }
                    };
                    if camera.send(answer).is_err() {
                        return;
                    }
                }
                CameraMessage::Error { name } => {
                    problem.set(Some(camera_problem(lang, &name, crate::platform::camera_allowed())));
                    return;
                }
                CameraMessage::Started { camera_ms, play_ms, reader_ms } => {
                    times.started = Some([camera_ms, play_ms, reader_ms]);
                }
                CameraMessage::Hidden => {
                    open.set(false);
                    return;
                }
                CameraMessage::Caught => {}
            }
        }
    });

    rsx! {
        div { id: "ss-scan-screen", class: "scan-screen",
            video { id: "ss-scan-video", class: "scan-video", autoplay: true, muted: true, playsinline: true }
            // Shown once a Fast Mode code is caught: the picture dims, and the code, cut out of
            // it, comes to the front (see the page's `showCatch`).
            div { class: "scan-dim" }
            div { id: "ss-scan-card", class: "scan-card", "aria-hidden": "true",
                div { class: "scan-shot",
                    canvas { id: "ss-scan-shot" }
                    div { class: "scan-sharp",
                        div { id: "ss-scan-crisp", class: "scan-crisp" }
                    }
                    i { class: "scan-read" }
                }
                i { class: "scan-pulse" }
                i { class: "scan-pulse later" }
            }
            div { id: "ss-scan-target", class: "scan-target", "aria-hidden": "true",
                div { class: "scan-catch",
                    i { class: "scan-corner tl" }
                    i { class: "scan-corner tr" }
                    i { class: "scan-corner br" }
                    i { class: "scan-corner bl" }
                    i { class: "scan-sweep" }
                    span { class: "scan-check", Icon { name: Ic::CheckCircle, size: 64 } }
                }
            }
            div { class: "scan-top",
                button {
                    class: "icon-btn scan-close",
                    "data-back": "3",
                    title: tr(lang, "قفل", "Close"),
                    "aria-label": tr(lang, "قفل", "Close"),
                    onclick: move |_| open.set(false),
                    Icon { name: Ic::Close }
                }
            }
            div { class: "scan-bottom",
                if locked() {
                    div { class: "scan-title", role: "status", {tr(lang, "لقيت الكود، بيتوصل…", "Got it. Connecting…")} }
                } else {
                    div { class: "scan-title", {tr(lang, "صوّر الكود", "Scan the code")} }
                }
                if let Some((text, in_settings)) = problem() {
                    div { class: "scan-problem", role: "alert", "{text}" }
                    div { class: "scan-actions",
                        if in_settings {
                            button {
                                class: "text-btn on-inverse",
                                onclick: move |_| {
                                    crate::platform::open_app_settings();
                                },
                                {tr(lang, "افتح الإعدادات", "Open settings")}
                            }
                        }
                        button {
                            class: "elevated-btn primary",
                            onclick: move |_| {
                                problem.set(None);
                                note.set(None);
                                camera_task.restart();
                            },
                            {tr(lang, "جرّب تاني", "Try again")}
                        }
                    }
                } else if !locked() {
                    div { class: "scan-hint",
                        {tr(lang,
                            "على الموبايل التاني: افتح GlideSend ودوس على الوضع السريع ثم «اعرض الكود»، ووجّه الكاميرا دي على الكود.",
                            "On the other phone: open GlideSend, tap Fast Mode, then Show code, and point this camera at the code.")}
                    }
                }
                if let Some(n) = note() {
                    div { class: "scan-note", role: "status", "{n}" }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fastmode::{credentials_from, wifi_qr_text};
    use qrcodegen::{QrCode, QrCodeEcc};

    /// How a code shows in a camera picture: `px` pixels per module, placed at (`left`, `top`) on
    /// a grey background, dark modules `dark` and light ones `light`, with deterministic noise of
    /// ± `noise`. `spoil` turns that share (out of 100) of the data modules the wrong way.
    struct Shot {
        px: usize,
        left: usize,
        top: usize,
        dark: u8,
        light: u8,
        noise: u8,
        spoil: u32,
    }

    impl Shot {
        fn at(px: usize, left: usize, top: usize) -> Self {
            Shot { px, left, top, dark: 30, light: 220, noise: 0, spoil: 0 }
        }

        /// Where the code's corners are, as fractions of a `width` × `height` picture.
        fn corners(&self, size: usize, width: usize, height: usize) -> Corners {
            let (x0, y0) = ((self.left + 4 * self.px) as f32, (self.top + 4 * self.px) as f32);
            let s = (size * self.px) as f32;
            [[x0, y0], [x0 + s, y0], [x0 + s, y0 + s], [x0, y0 + s]]
                .map(|[x, y]| [x / width as f32, y / height as f32])
        }
    }

    /// Whether a module is part of a finder pattern (with its separator), the timing lines, or the
    /// alignment pattern of a version 2–6 code: the parts a reader finds the code by.
    fn finding_part(x: i32, y: i32, size: i32) -> bool {
        let finder = |a: i32, b: i32| ((a < 8 || a >= size - 8) && b < 8) || (a < 8 && b >= size - 8);
        let align = (x - (size - 7)).abs() <= 2 && (y - (size - 7)).abs() <= 2;
        finder(x, y) || x == 6 || y == 6 || align
    }

    fn photo(text: &str, width: usize, height: usize, shot: &Shot) -> Vec<u8> {
        let qr = QrCode::encode_text(text, QrCodeEcc::Medium).unwrap();
        let size = qr.size() as usize;
        let mut seed = 0x2545_f491_u32;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        // Which modules are spoilt, chosen once per module.
        let spoilt: Vec<bool> = (0..size * size)
            .map(|i| {
                let (x, y) = ((i % size) as i32, (i / size) as i32);
                !finding_part(x, y, size as i32) && next() % 100 < shot.spoil
            })
            .collect();
        let mut img = vec![140u8; width * height];
        for y in 0..height {
            for x in 0..width {
                // The code with its 4-module white margin, as qr_svg draws it.
                let (mx, my) = (
                    (x as isize - shot.left as isize) / shot.px as isize - 4,
                    (y as isize - shot.top as isize) / shot.px as isize - 4,
                );
                let inside =
                    x >= shot.left && y >= shot.top && mx < size as isize + 4 && my < size as isize + 4;
                let in_code = (0..size as isize).contains(&mx) && (0..size as isize).contains(&my);
                let mut v = if !inside {
                    140
                } else if in_code
                    && (qr.get_module(mx as i32, my as i32) != spoilt[my as usize * size + mx as usize])
                {
                    shot.dark
                } else {
                    shot.light
                };
                if shot.noise > 0 {
                    let n = (next() % (2 * u32::from(shot.noise) + 1)) as i32 - i32::from(shot.noise);
                    v = (i32::from(v) + n).clamp(0, 255) as u8;
                }
                img[y * width + x] = v;
            }
        }
        img
    }

    fn code_size(text: &str) -> usize {
        QrCode::encode_text(text, QrCodeEcc::Medium).unwrap().size() as usize
    }

    /// Whether corners found in a `width` × `height` picture are within `px` pixels of those
    /// expected.
    fn near(found: &Corners, expected: &Corners, width: usize, height: usize, px: f32) -> bool {
        found.iter().zip(expected).all(|(a, b)| {
            ((a[0] - b[0]) * width as f32).abs() <= px && ((a[1] - b[1]) * height as f32).abs() <= px
        })
    }

    #[test]
    fn a_fast_mode_code_is_read_from_the_camera_picture() {
        let network = credentials_from([9; 16]);
        let text = wifi_qr_text(&network.ssid, &network.passphrase);
        // Small and dim, as across a desk, near the edge of a wide picture: 3 px per module,
        // washed-out contrast, noise.
        let shot = Shot { dark: 60, light: 190, noise: 25, ..Shot::at(3, 470, 200) };
        let (w, h) = (LONG_SIDE, 360);
        let pixels = photo(&text, w, h, &shot);
        let found = read_codes(w, h, &pixels);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].text.as_deref(), Some(text.as_str()));
        assert!(matches!(judge(found), Verdict::Join(_, n) if n == network));
        // Through base64, as the page sends it.
        let b64 = base64::engine::general_purpose::STANDARD.encode(&pixels);
        assert_eq!(read_frame(w, h, &b64)[0].text.as_deref(), Some(text.as_str()));
    }

    /// The brackets are drawn on the corners Rust gives, so those must be where the code is: going
    /// round it from its top-left, within a module (rqrr puts the far corners a module out).
    #[test]
    fn the_corners_given_are_where_the_code_is() {
        let text = wifi_qr_text("DIRECT-k3-GlideSend-ABCD", "abcd-efgh-ijkm-nopq");
        let size = code_size(&text);
        for (w, h, shot) in [
            (640, 360, Shot::at(4, 40, 30)),
            (360, 640, Shot::at(3, 150, 400)),
            (480, 480, Shot::at(5, 100, 120)),
        ] {
            let found = read_codes(w, h, &photo(&text, w, h, &shot));
            assert_eq!(found.len(), 1, "{w}x{h}");
            assert!(
                near(&found[0].corners, &shot.corners(size, w, h), w, h, shot.px as f32 + 0.5),
                "{w}x{h}: {:?} vs {:?}",
                found[0].corners,
                shot.corners(size, w, h)
            );
        }
    }

    /// A code too blurred or spoilt to read still has its corners found, so the brackets go to it
    /// before it reads.
    #[test]
    fn a_code_that_does_not_read_yet_is_still_followed() {
        let text = wifi_qr_text("DIRECT-k3-GlideSend-ABCD", "abcd-efgh-ijkm-nopq");
        let shot = Shot { spoil: 45, ..Shot::at(4, 200, 60) };
        let (w, h) = (640, 360);
        let found = read_codes(w, h, &photo(&text, w, h, &shot));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].text, None);
        assert!(near(&found[0].corners, &shot.corners(code_size(&text), w, h), w, h, shot.px as f32 + 0.5));
        assert!(matches!(judge(found), Verdict::Seen(_)));
    }

    #[test]
    fn the_fast_mode_code_is_chosen_over_others_in_view() {
        let corners = |x: f32| [[x, 0.1], [x + 0.2, 0.1], [x + 0.2, 0.3], [x, 0.3]];
        let network = credentials_from([4; 16]);
        let fast = wifi_qr_text(&network.ssid, &network.passphrase);
        let cafe = wifi_qr_text("Cafe Wi-Fi", "espresso-42");
        let seen =
            |x: f32, text: Option<&str>| Sighting { corners: corners(x), text: text.map(str::to_string) };

        assert_eq!(judge(vec![]), Verdict::Nothing);
        assert_eq!(
            judge(vec![seen(0.0, None), seen(0.3, Some(&cafe)), seen(0.6, Some(&fast))]),
            Verdict::Join(corners(0.6), network)
        );
        assert_eq!(
            judge(vec![seen(0.0, None), seen(0.3, Some(&cafe))]),
            Verdict::Wrong(corners(0.3), ScannedCode::OtherWifi { ssid: "Cafe Wi-Fi".into() })
        );
        assert_eq!(
            judge(vec![seen(0.0, Some("https://example.com"))]),
            Verdict::Wrong(corners(0.0), ScannedCode::Other)
        );
        // Of codes not read yet, the nearest (largest) one.
        let big = Sighting { corners: [[0.5, 0.5], [0.9, 0.5], [0.9, 0.9], [0.5, 0.9]], text: None };
        assert_eq!(judge(vec![seen(0.0, None), big.clone()]), Verdict::Seen(big.corners));
    }

    /// Corners that can't be a code's are dropped when nothing was read there, so the brackets
    /// don't jump to a pattern in the room.
    #[test]
    fn shapes_that_are_not_codes_are_not_followed() {
        let (w, h) = (640.0, 360.0);
        let square = [[100.0, 100.0], [200.0, 100.0], [200.0, 200.0], [100.0, 200.0]];
        assert!(looks_like_a_code(&square, w, h));
        // Tilted and in perspective, still a code.
        assert!(looks_like_a_code(&[[100.0, 120.0], [210.0, 95.0], [230.0, 210.0], [95.0, 200.0]], w, h));
        // Tiny, a sliver, crossed over, or far outside the picture.
        assert!(!looks_like_a_code(&[[10.0, 10.0], [18.0, 10.0], [18.0, 18.0], [10.0, 18.0]], w, h));
        assert!(!looks_like_a_code(&[[100.0, 100.0], [400.0, 100.0], [400.0, 130.0], [100.0, 130.0]], w, h));
        assert!(!looks_like_a_code(&[[100.0, 100.0], [200.0, 200.0], [200.0, 100.0], [100.0, 200.0]], w, h));
        assert!(!looks_like_a_code(&[[700.0, 100.0], [800.0, 100.0], [800.0, 200.0], [700.0, 200.0]], w, h));
    }

    /// Android's own answer wins: a refused Camera permission is reported as such (with the way to
    /// Android's settings) whatever error name the page got; without it, the name decides.
    #[test]
    fn a_refused_camera_is_named_whatever_error_the_page_got() {
        let refused = camera_problem(UiLang::En, "NotReadableError", Some(false));
        assert!(refused.1 && refused.0.contains("needs the camera"), "{refused:?}");
        assert!(camera_problem(UiLang::En, "AbortError", Some(false)).1);
        assert!(camera_problem(UiLang::En, "NotAllowedError", None).1);
        let busy = camera_problem(UiLang::En, "NotReadableError", Some(true));
        assert!(!busy.1 && busy.0.contains("Another app"), "{busy:?}");
        assert!(!camera_problem(UiLang::En, "NotFoundError", None).1);
        assert!(camera_problem(UiLang::Ar, "Weird", None).0.contains("Weird"));
    }

    /// What Android's reader found comes from the page: only codes with four finite corners and a
    /// text of a sane length are acted on, and a Fast Mode code among them is joined.
    #[test]
    fn codes_found_by_android_are_checked_before_use() {
        let network = credentials_from([5; 16]);
        let fast = wifi_qr_text(&network.ssid, &network.passphrase);
        let square = vec![[0.4, 0.4], [0.6, 0.4], [0.6, 0.6], [0.4, 0.6]];
        let code = |text: &str, corners: Vec<[f64; 2]>| PageCode { text: text.to_string(), corners };
        let found = page_sightings(vec![
            code("three corners", vec![[0.1, 0.1], [0.2, 0.1], [0.2, 0.2]]),
            code("far away", vec![[1e9, 0.1], [0.2, 0.1], [0.2, 0.2], [0.1, 0.2]]),
            code(&"x".repeat(MAX_TEXT + 1), square.clone()),
            code(&fast, square.clone()),
        ]);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].corners, [[0.4, 0.4], [0.6, 0.4], [0.6, 0.6], [0.4, 0.6]]);
        assert_eq!(judge(found), Verdict::Join([[0.4, 0.4], [0.6, 0.4], [0.6, 0.6], [0.4, 0.6]], network));
        // As the page sends it.
        let message: CameraMessage = serde_json::from_str(
            r#"{"kind":"codes","codes":[{"text":"hi","corners":[[0,0],[1,0],[1,1],[0,1]]}],"prep_ms":3.5,"trip_ms":7}"#,
        )
        .unwrap();
        assert!(
            matches!(message, CameraMessage::Codes { ref codes, prep_ms, .. } if codes.len() == 1 && prep_ms == 3.5)
        );
    }

    #[test]
    fn pictures_of_the_wrong_size_or_without_a_code_give_nothing() {
        let (w, h) = (LONG_SIDE, 360);
        assert!(read_codes(w, h, &[0; 10]).is_empty());
        assert!(read_frame(w, h, "not base64!").is_empty());
        assert!(read_frame(MAX_SIDE + 1, 100, "").is_empty());
        assert!(read_frame(100, MAX_SIDE + 1, "").is_empty());
        assert!(read_frame(8, 100, "AAAA").is_empty());
        assert!(read_codes(w, h, &vec![255; w * h]).is_empty());
    }

    /// A panic would close the app (release builds abort), so pictures of all kinds must be read
    /// without one: noise, stripes, blocks, and codes cut off at the edge, in pictures of all
    /// shapes.
    #[test]
    fn no_picture_makes_the_reader_panic() {
        let mut seed = 0x9e37_79b9_u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let text = wifi_qr_text("DIRECT-SS-GlideSend-ABCD", "abcd-efgh-ijkm");
        for round in 0..400u32 {
            let (w, h) = [(160, 160), (200, 96), (96, 200)][(round % 3) as usize];
            let pixels: Vec<u8> = match round % 4 {
                0 => (0..w * h).map(|_| next() as u8).collect(),
                1 => {
                    let b = (next() % 12 + 1) as usize;
                    (0..w * h).map(|i| if (i % w / b).is_multiple_of(2) { 0 } else { 255 }).collect()
                }
                2 => {
                    let b = (next() % 9 + 2) as usize;
                    (0..w * h)
                        .map(|i| if ((i % w / b) + (i / w / b)).is_multiple_of(2) { 20 } else { 230 })
                        .collect()
                }
                _ => {
                    let shot = Shot {
                        noise: (next() % 60) as u8,
                        spoil: next() % 50,
                        ..Shot::at(
                            (next() % 3 + 1) as usize,
                            (next() % 150) as usize,
                            (next() % 150) as usize,
                        )
                    };
                    photo(&text, w, h, &shot)
                }
            };
            for sighting in read_codes(w, h, &pixels) {
                assert!(sighting.corners.iter().flatten().all(|v| v.is_finite()));
            }
        }
    }

    /// The page's two new messages reach Rust: the camera's start marks, and the end of the
    /// catch.
    #[test]
    fn the_page_reports_the_camera_start_and_the_end_of_the_catch() {
        let started: CameraMessage =
            serde_json::from_str(r#"{"kind":"started","camera_ms":812.5,"play_ms":1004,"reader_ms":0}"#)
                .unwrap();
        assert!(matches!(
            started,
            CameraMessage::Started { camera_ms, play_ms, reader_ms }
                if camera_ms == 812.5 && play_ms == 1004.0 && reader_ms == 0.0
        ));
        let caught: CameraMessage = serde_json::from_str(r#"{"kind":"caught"}"#).unwrap();
        assert!(matches!(caught, CameraMessage::Caught));
    }

    /// Every element the page looks for is in the scanner's markup, and every step of the catch
    /// the page marks has a rule in the stylesheet: otherwise the catch would not show.
    #[test]
    fn the_catch_has_its_elements_and_its_styles() {
        let markup = include_str!("scanner.rs");
        let css = include_str!("../assets/main.css");
        let ids: Vec<&str> =
            CAMERA_JS.split("getElementById('").skip(1).filter_map(|rest| rest.split('\'').next()).collect();
        assert!(ids.len() >= 5, "{ids:?}");
        for id in ids {
            assert!(markup.contains(&format!("id: \"{id}\"")), "no element {id}");
        }
        for step in ["hold", "fly", "read", "done", "leave"] {
            assert!(CAMERA_JS.contains(&format!("step('{step}')")), "the page doesn't mark {step}");
            assert!(css.contains(&format!("[data-catch~=\"{step}\"]")), "no style for {step}");
        }
    }
}
