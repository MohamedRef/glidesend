//! Small pictures of the photos and videos in a chat, shown in place of a file's icon.
//!
//! Each is made once, from the file where it was saved (received) or picked (sent), and kept as
//! a small JPEG in the private folder's `thumbs/`, named by the file and its size and last
//! change, so a changed file gets a new one. The page gets it as a `data:` URL.
//!
//! How each platform makes them:
//! - **Android:** the system's own decoders (`Thumbnails.kt`): photos of every kind the phone
//!   opens (HEIC too), read at a fraction of their size, and a frame of each video.
//! - **Computers:** photos in the common formats (JPEG, PNG, WebP, GIF, BMP, TIFF) are decoded
//!   here, turned as their camera noted. Other photos (HEIC) and videos go to the system's
//!   thumbnailer where there is one: Quick Look on a Mac, `ffmpegthumbnailer` or `ffmpeg` on
//!   Windows and Linux when installed. Without one, the file keeps its icon.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use crate::state::TransferFile;

/// The longer side of a thumbnail, in pixels: sharp at the 38 px of a file's icon on a 3x screen.
pub const SIZE: u32 = 160;

/// Thumbnails kept in `thumbs/` at most; the oldest go first.
const KEPT: usize = 2000;

/// Thumbnails held in memory at most (about 10 KB each); past it they are read from `thumbs/`
/// again.
const HELD: usize = 400;

/// What a file is, for its thumbnail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visual {
    Photo,
    Video,
}

/// Whether a file of this name gets a thumbnail, and how.
pub fn visual(name: &str) -> Option<Visual> {
    let ext = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "jfif" | "png" | "webp" | "gif" | "bmp" | "tif" | "tiff" | "heic" | "heif"
        | "avif" => Some(Visual::Photo),
        "mp4" | "m4v" | "mov" | "3gp" | "3g2" | "mkv" | "webm" | "avi" | "wmv" | "mpg" | "mpeg" | "ts"
        | "mts" | "m2ts" => Some(Visual::Video),
        _ => None,
    }
}

/// Where a finished file can be read for its thumbnail: where it was saved, or where it was
/// picked to send. `None` for a text, a file not yet complete, or one that went out from memory.
pub fn place(f: &TransferFile) -> Option<String> {
    if f.text.is_some() || !f.finished {
        return None;
    }
    visual(&f.name)?;
    f.saved_path.as_ref().map(|p| p.to_string_lossy().into_owned()).or_else(|| f.origin.clone())
}

/// The same versioned path identifies a thumbnail in memory and on disk.
fn made() -> &'static Mutex<HashMap<PathBuf, String>> {
    static MADE: OnceLock<Mutex<HashMap<PathBuf, String>>> = OnceLock::new();
    MADE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// One thumbnail is made at a time: decoding a big photo takes a lot of memory for a moment.
fn one_at_a_time() -> &'static tokio::sync::Semaphore {
    static ONE: OnceLock<tokio::sync::Semaphore> = OnceLock::new();
    ONE.get_or_init(|| tokio::sync::Semaphore::new(1))
}

/// The thumbnail of the file at `place` as a `data:` URL, made if needed; `None` when it has
/// none (gone, unreadable, or no way to make one here).
pub async fn thumbnail(
    place: String,
    name: String,
    config_dir: PathBuf,
    folders: Vec<crate::savefolder::Picked>,
) -> Option<String> {
    let kind = visual(&name)?;
    let turn = one_at_a_time().acquire().await.ok()?;
    tokio::task::spawn_blocking(move || {
        // A cancelled UI task must not release the permit while a decoder is still running.
        let _turn = turn;
        make_or_reuse(&place, kind, &config_dir, &folders)
    })
    .await
    .ok()
    .flatten()
}

/// The JPEG thumbnail of the file at `place`: from `thumbs/` when made before, else made now and
/// kept there.
fn make_or_reuse(
    place: &str,
    kind: Visual,
    config_dir: &Path,
    folders: &[crate::savefolder::Picked],
) -> Option<String> {
    let file = open(place, folders)?;
    let meta = file.metadata().ok()?;
    let changed = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    let dir = config_dir.join("thumbs");
    let kept = dir.join(format!("{}.jpg", cache_name(place, meta.len(), changed)));
    // Check the source before consulting either cache. A path may have been reused,
    // deleted or temporarily unavailable (e.g. a document provider on Android).
    if let Some(known) = made().lock().ok()?.get(&kept) {
        return Some(known.clone());
    }
    let bytes = match std::fs::read(&kept) {
        Ok(bytes) if !bytes.is_empty() => bytes,
        _ => {
            let bytes = make(file, place, kind)?;
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(&kept, &bytes);
            prune(&dir, KEPT);
            bytes
        }
    };
    use base64::Engine as _;
    let url = format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes));
    if let Ok(mut cache) = made().lock() {
        if cache.len() >= HELD {
            cache.clear();
        }
        cache.insert(kept, url.clone());
    }
    Some(url)
}

/// The name a thumbnail is kept under: a hash of the file's place, size and last change.
pub fn cache_name(place: &str, size: u64, changed: u128) -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(place.as_bytes());
    hash.update(size.to_le_bytes());
    hash.update(changed.to_le_bytes());
    hash.finalize().iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// Leaves the newest `keep` files in `dir`.
fn prune(dir: &Path, keep: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    if files.len() <= keep {
        return;
    }
    files.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in files.into_iter().skip(keep) {
        let _ = std::fs::remove_file(path);
    }
}

/// Opens the file at `place`: a path (through the folder picked on Android when it is in one),
/// or an item Android keeps open to the app.
pub(crate) fn open(place: &str, folders: &[crate::savefolder::Picked]) -> Option<std::fs::File> {
    #[cfg(unix)]
    if place.starts_with("content://") {
        let (fd, _, _) = crate::platform::open_kept_item(place)?;
        return Some(std::fs::File::from(fd));
    }
    crate::savefolder::open_saved(Path::new(place), folders).ok()
}

/// Makes the thumbnail of `file` (at `place`) on this platform.
fn make(file: std::fs::File, place: &str, kind: Visual) -> Option<Vec<u8>> {
    #[cfg(target_os = "android")]
    {
        let _ = place;
        crate::platform::android_thumbnail(file, kind == Visual::Video, SIZE)
    }
    #[cfg(not(target_os = "android"))]
    {
        if kind == Visual::Photo {
            if let Some(bytes) = photo(std::io::BufReader::new(file), SIZE) {
                return Some(bytes);
            }
        } else {
            drop(file);
        }
        system_thumbnail(Path::new(place), SIZE)
    }
}

/// A photo in one of the common formats, made `size` pixels on its longer side, turned as the
/// camera noted, as a JPEG. (Android uses its own decoders instead.)
#[cfg_attr(all(target_os = "android", not(test)), allow(dead_code))]
pub fn photo<R: std::io::BufRead + std::io::Seek>(reader: R, size: u32) -> Option<Vec<u8>> {
    use image::ImageDecoder as _;
    let mut reader = image::ImageReader::new(reader).with_guessed_format().ok()?;
    // A picture this large would take more memory than a thumbnail is worth.
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(512 * 1024 * 1024);
    limits.max_image_width = Some(20_000);
    limits.max_image_height = Some(20_000);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut picture = image::DynamicImage::from_decoder(decoder).ok()?.thumbnail(size, size);
    picture.apply_orientation(orientation);
    let mut out = Vec::new();
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 80);
    picture.to_rgb8().write_with_encoder(encoder).ok()?;
    Some(out)
}

/// The thumbnail the system's own tools make of `path` (videos, and photos not decoded here).
#[cfg(not(target_os = "android"))]
fn system_thumbnail(path: &Path, size: u32) -> Option<Vec<u8>> {
    let dir = std::env::temp_dir().join(format!("glidesend-thumb-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).ok()?;
    let made = system_thumbnail_into(path, size, &dir);
    let _ = std::fs::remove_dir_all(&dir);
    made
}

#[cfg(not(target_os = "android"))]
fn quiet(c: &mut std::process::Command) {
    use std::process::Stdio;
    c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
}

#[cfg(not(target_os = "android"))]
fn read_frame(made: &Path, size: u32) -> Option<Vec<u8>> {
    let file = std::fs::File::open(made).ok()?;
    photo(std::io::BufReader::new(file), size)
}

#[cfg(not(target_os = "android"))]
fn system_thumbnail_into(path: &Path, size: u32, dir: &Path) -> Option<Vec<u8>> {
    use std::process::Command;
    if cfg!(target_os = "macos") {
        // Quick Look writes <name>.png into the folder.
        let mut c = Command::new("qlmanage");
        c.args(["-t", "-s", &size.to_string(), "-o"]).arg(dir).arg(path);
        quiet(&mut c);
        if c.status().ok()?.success() {
            let made = std::fs::read_dir(dir).ok()?.filter_map(Result::ok).next()?.path();
            return read_frame(&made, size);
        }
        return None;
    }
    let out = dir.join("thumb.png");
    let mut c = Command::new("ffmpegthumbnailer");
    c.arg("-i").arg(path).arg("-o").arg(&out).args(["-s", &size.to_string(), "-c", "png"]);
    quiet(&mut c);
    if c.status().is_ok_and(|s| s.success()) {
        if let Some(bytes) = read_frame(&out, size) {
            return Some(bytes);
        }
    }
    ffmpeg_frame(path, size, &out)
}

#[cfg(not(target_os = "android"))]
fn ffmpeg_frame(path: &Path, size: u32, out: &Path) -> Option<Vec<u8>> {
    use std::process::Command;
    // ffmpeg may succeed without writing a frame when seeking past the end.
    // Accept a frame only after decoding it, otherwise retry from the beginning.
    for seek in [true, false] {
        let mut c = Command::new("ffmpeg");
        c.args(["-hide_banner", "-loglevel", "error", "-y"]);
        if seek {
            c.args(["-ss", "1"]);
        }
        c.arg("-i")
            .arg(path)
            .args([
                "-frames:v",
                "1",
                "-vf",
                &format!("scale={size}:{size}:force_original_aspect_ratio=decrease"),
            ])
            .arg(out);
        quiet(&mut c);
        if c.status().ok()?.success() {
            if let Some(bytes) = read_frame(out, size) {
                return Some(bytes);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photos_and_videos_get_thumbnails_other_files_do_not() {
        assert_eq!(visual("IMG_0001.JPG"), Some(Visual::Photo));
        assert_eq!(visual("trip/IMG_0002.heic"), Some(Visual::Photo));
        assert_eq!(visual("clip.MOV"), Some(Visual::Video));
        assert_eq!(visual("notes.pdf"), None);
        assert_eq!(visual("jpg"), None);
    }

    #[test]
    fn only_finished_files_with_a_place_have_one() {
        let mut f = TransferFile {
            id: "1".into(),
            name: "a.jpg".into(),
            size: 10,
            transferred: 10,
            finished: true,
            saved_path: Some("/dl/a.jpg".into()),
            text: None,
            origin: None,
        };
        assert_eq!(place(&f).as_deref(), Some("/dl/a.jpg"));
        f.saved_path = None;
        f.origin = Some("content://media/1".into());
        assert_eq!(place(&f).as_deref(), Some("content://media/1"));
        f.finished = false;
        assert_eq!(place(&f), None);
        f.finished = true;
        f.name = "a.txt".into();
        assert_eq!(place(&f), None);
    }

    /// A photo taken with the phone on its side is made upright and small.
    #[test]
    fn a_photo_is_made_small_and_upright() {
        let mut wide = image::RgbImage::new(400, 200);
        for (x, _, p) in wide.enumerate_pixels_mut() {
            *p = if x < 200 { image::Rgb([255, 0, 0]) } else { image::Rgb([0, 0, 255]) };
        }
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(wide)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let jpeg = photo(std::io::Cursor::new(png), SIZE).expect("a thumbnail");
        let small = image::load_from_memory(&jpeg).unwrap();
        assert_eq!((small.width(), small.height()), (SIZE, SIZE / 2));

        assert_eq!(photo(std::io::Cursor::new(b"not a picture".to_vec()), SIZE), None);
    }

    #[cfg(not(target_os = "android"))]
    #[tokio::test]
    async fn thumbnail_tracks_replacements_and_deletions_in_the_same_session() {
        let dir = std::env::temp_dir().join(format!("glidesend-thumb-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sent.png");
        let get = || thumbnail(file.to_string_lossy().into_owned(), "sent.png".into(), dir.clone(), vec![]);
        assert!(get().await.is_none());
        image::RgbImage::from_pixel(48, 32, image::Rgb([255, 0, 0])).save(&file).unwrap();
        let first = get().await.expect("the file became readable");
        image::RgbImage::from_pixel(32, 48, image::Rgb([0, 0, 255])).save(&file).unwrap();
        let second = get().await.expect("replacement");
        assert_ne!(first, second);
        std::fs::remove_file(&file).unwrap();
        assert!(get().await.is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    #[ignore = "requires ffmpeg on PATH"]
    fn a_subsecond_video_still_gets_a_frame() {
        let dir = std::env::temp_dir().join(format!("glidesend-frame-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = dir.join("short.mp4");
        assert!(std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "color=blue:s=320x240:r=10:d=0.3", "-c:v", "mpeg4"])
            .arg(&clip)
            .status()
            .unwrap()
            .success());
        let frame = ffmpeg_frame(&clip, 160, &dir.join("frame.png"));
        std::fs::remove_dir_all(dir).unwrap();
        let image = image::load_from_memory(&frame.expect("the first frame")).unwrap();
        assert_eq!((image.width(), image.height()), (160, 120));
    }

    #[test]
    fn a_changed_file_gets_a_new_name_and_old_thumbnails_go() {
        let a = cache_name("/dl/a.jpg", 10, 1);
        assert_eq!(a, cache_name("/dl/a.jpg", 10, 1));
        assert_ne!(a, cache_name("/dl/a.jpg", 11, 1));
        assert_ne!(a, cache_name("/dl/a.jpg", 10, 2));
        assert_eq!(a.len(), 32);

        let dir = std::env::temp_dir().join(format!("glidesend-thumbs-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in 0..5 {
            std::fs::write(dir.join(format!("{n}.jpg")), b"x").unwrap();
        }
        prune(&dir, 3);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
