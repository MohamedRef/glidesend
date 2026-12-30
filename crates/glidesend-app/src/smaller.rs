//! Settings → Send → Smaller photos (off by default): each photo goes out as a JPEG at most
//! [`LONGEST`] pixels on its longer side, the way chat apps send them. Turned upright as the
//! camera noted, and without the camera's other notes (where it was taken).
//!
//! The smaller copy is made just before the send starts, once, and kept in the private folder's
//! `smaller/` so the chat's thumbnail, a Retry and a send that goes on later read the same bytes.
//! Copies older than [`KEPT_DAYS`] go.
//!
//! What each platform shrinks:
//! - **Android:** every photo the phone opens (HEIC too), with its own decoders (`Thumbnails.kt`).
//! - **Computers:** JPEG, WebP, BMP and TIFF, decoded here. HEIC by the system: `sips` on a Mac,
//!   Explorer's picture on Windows (with Windows' HEIF and HEVC extensions), libheif's tools on
//!   Linux. Where the system cannot read it, it goes as it is.
//!
//! PNG and GIF go as they are (screenshots, drawings and moving pictures lose more than they
//! gain as a JPEG), and so does a photo the smaller copy would not make at least a tenth smaller.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use glidesend_core::{FileSource, QueuedFile};

/// The longer side of a smaller photo, in pixels.
pub const LONGEST: u32 = 2048;

/// JPEG quality of a smaller photo (the phone's decoders on Android use their own 80).
#[cfg(not(target_os = "android"))]
const QUALITY: u8 = 82;

/// Smaller copies kept this long, then removed, except those a message still needs.
const KEPT_DAYS: u64 = 30;

/// The folder the smaller copies are kept in.
pub fn folder(config_dir: &Path) -> PathBuf {
    config_dir.join("smaller")
}

/// Whether a file of this name is a photo made smaller on this platform.
pub fn shrinks(name: &str) -> bool {
    let Some(ext) = Path::new(name).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let ext = ext.to_ascii_lowercase();
    if matches!(ext.as_str(), "jpg" | "jpeg" | "jfif" | "webp" | "bmp" | "tif" | "tiff") {
        return true;
    }
    matches!(ext.as_str(), "heic" | "heif")
}

/// The name of the smaller copy: the same name ending in `.jpg`.
pub fn jpeg_name(name: &str) -> String {
    let path = Path::new(name);
    match path.extension().and_then(|e| e.to_str()) {
        Some(ext) if matches!(ext.to_ascii_lowercase().as_str(), "jpg" | "jpeg") => name.to_string(),
        Some(ext) => format!("{}.jpg", &name[..name.len() - ext.len() - 1]),
        None => format!("{name}.jpg"),
    }
}

/// Puts a smaller copy in place of each photo in `files` that gets one, keeping its id; the rest
/// stay as they are. `dir` is the app's private folder. Once `cancel` is set, no other photo is
/// started and the rest stay as they are. The copies `in_use` are kept however old.
pub async fn shrink(
    files: Vec<QueuedFile>,
    dir: PathBuf,
    in_use: HashSet<PathBuf>,
    cancel: Arc<AtomicBool>,
) -> Vec<QueuedFile> {
    let as_they_are = files.clone();
    let work = tokio::task::spawn_blocking(move || {
        prune(&folder(&dir), &in_use);
        let one = |q| if cancel.load(Ordering::Acquire) { q } else { smaller_file(q, &dir) };
        files.into_iter().map(one).collect()
    });
    work.await.unwrap_or_else(|e| {
        tracing::warn!("smaller photos: {e}");
        as_they_are
    })
}

fn smaller_file(q: QueuedFile, dir: &Path) -> QueuedFile {
    let name = q.source.display_name().to_string();
    if !shrinks(&name) {
        return q;
    }
    let size = q.source.size();
    let Some(bytes) = smaller_bytes(&q.source) else {
        tracing::info!("smaller photos: {name} goes as it is (not decoded here)");
        return q;
    };
    // Not worth what it loses.
    if bytes.len() as u64 >= size / 10 * 9 {
        return q;
    }
    let folder = folder(dir);
    // Named after when it was made ([`prune`]), as its date is the photo's own.
    let path = folder.join(format!("{}-{}.jpg", crate::state::unix_now(), uuid::Uuid::new_v4()));
    if let Err(e) = std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&path, &bytes)) {
        tracing::warn!("smaller photos: could not keep a copy: {e}");
        return q;
    }
    if let Some(ms) = q.source.modified() {
        let changed = std::time::UNIX_EPOCH + std::time::Duration::from_millis(ms);
        let _ = glidesend_core::folder::set_modified(&path, changed);
    }
    tracing::info!("smaller photos: {name} {size} -> {} bytes", bytes.len());
    let source = FileSource::Path {
        path: path.clone(),
        display_name: jpeg_name(&name),
        size: bytes.len() as u64,
        mime_type: "image/jpeg".to_string(),
    };
    // Opened and sent again later from the photo itself, which outlives the copy; from the copy
    // when there is no such place, or when the copy is another kind of file (HEIC made JPEG).
    let origin =
        q.origin.filter(|_| jpeg_name(&name) == name).unwrap_or_else(|| path.to_string_lossy().into_owned());
    QueuedFile { id: q.id, source, sha256: None, origin: Some(origin) }
}

/// The photo in `source` as a smaller JPEG; `None` when it cannot be decoded here.
fn smaller_bytes(source: &FileSource) -> Option<Vec<u8>> {
    match source {
        FileSource::Path { path, display_name, .. } => {
            from_file(std::fs::File::open(path).ok()?, path, display_name)
        }
        #[cfg(unix)]
        FileSource::AndroidFd { fd, display_name, .. } => {
            let file = std::fs::File::from(fd.try_clone().ok()?);
            from_file(file, Path::new(""), display_name)
        }
        // The Android app only holds texts in memory, never a photo. Decoding here would also put
        // every decoder of the image crate, 0.7 MB, into its APK.
        #[cfg(target_os = "android")]
        FileSource::Bytes { .. } => None,
        #[cfg(not(target_os = "android"))]
        FileSource::Bytes { data, .. } => photo(std::io::Cursor::new(data.as_ref())),
    }
}

#[cfg(target_os = "android")]
fn from_file(file: std::fs::File, _path: &Path, _name: &str) -> Option<Vec<u8>> {
    crate::platform::android_thumbnail(file, false, LONGEST)
}

#[cfg(not(target_os = "android"))]
fn from_file(file: std::fs::File, path: &Path, name: &str) -> Option<Vec<u8>> {
    if crate::thumbs::is_heic(Path::new(name)) {
        drop(file);
        return heic(path);
    }
    photo(std::io::BufReader::new(file))
}

/// A HEIC photo made smaller with what the system reads it with. `None` where it cannot: the
/// photo then goes as it is.
#[cfg(not(target_os = "android"))]
fn heic(path: &Path) -> Option<Vec<u8>> {
    #[cfg(target_os = "linux")]
    return photo(std::io::Cursor::new(crate::thumbs::decoded_heic(path, LONGEST)?));
    #[cfg(windows)]
    {
        let picture = crate::shellimage::picture(path, LONGEST)?;
        // Windows may only have a small preview at hand; that is not the photo to send.
        if picture.width().max(picture.height()) < LONGEST / 10 * 9 {
            return None;
        }
        jpeg(&picture)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    mac_heic(path)
}

/// A HEIC photo made smaller by the Mac's own `sips`.
#[cfg(not(any(target_os = "android", target_os = "linux", windows)))]
fn mac_heic(path: &Path) -> Option<Vec<u8>> {
    if !cfg!(target_os = "macos") || path.as_os_str().is_empty() {
        return None;
    }
    let out = std::env::temp_dir().join(format!("glidesend-smaller-{}.jpg", uuid::Uuid::new_v4()));
    let made = std::process::Command::new("sips")
        .args([
            "-s",
            "format",
            "jpeg",
            "-s",
            "formatOptions",
            &QUALITY.to_string(),
            "-Z",
            &LONGEST.to_string(),
        ])
        .arg(path)
        .arg("--out")
        .arg(&out)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .ok()?
        .success();
    let bytes = if made { std::fs::read(&out).ok() } else { None };
    let _ = std::fs::remove_file(&out);
    bytes
}

/// A photo in one of the common formats, at most [`LONGEST`] on its longer side (never made
/// larger), turned as the camera noted, as a JPEG.
#[cfg(not(target_os = "android"))]
pub fn photo<R: std::io::BufRead + std::io::Seek>(reader: R) -> Option<Vec<u8>> {
    use image::ImageDecoder as _;
    let mut reader = image::ImageReader::new(reader).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(768 * 1024 * 1024);
    limits.max_image_width = Some(20_000);
    limits.max_image_height = Some(20_000);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut picture = image::DynamicImage::from_decoder(decoder).ok()?;
    if picture.width().max(picture.height()) > LONGEST {
        picture = picture.resize(LONGEST, LONGEST, image::imageops::FilterType::Triangle);
    }
    picture.apply_orientation(orientation);
    jpeg(&picture)
}

#[cfg(not(target_os = "android"))]
fn jpeg(picture: &image::DynamicImage) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, QUALITY);
    picture.to_rgb8().write_with_encoder(encoder).ok()?;
    Some(out)
}

/// Removes the smaller copies older than [`KEPT_DAYS`] that are not `in_use`.
fn prune(folder: &Path, in_use: &HashSet<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let limit = std::time::Duration::from_secs(KEPT_DAYS * 24 * 3600);
    for entry in entries.flatten() {
        let name = entry.file_name();
        // Copies made by 1.3.1 and earlier have no time in their name, and their own date.
        let made = match name.to_str().and_then(|n| n.split_once('-')).map(|(at, _)| at.parse::<u64>()) {
            Some(Ok(at)) if at > 1_000_000_000 => {
                Some(std::time::UNIX_EPOCH + std::time::Duration::from_secs(at))
            }
            _ => entry.metadata().and_then(|m| m.modified()).ok(),
        };
        let old = made.and_then(|t| t.elapsed().ok()).is_some_and(|age| age > limit);
        if old && !in_use.contains(&entry.path()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("glidesend-smaller-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn photos_but_not_screenshots_or_gifs_are_made_smaller() {
        assert!(shrinks("IMG_1.JPG"));
        assert!(shrinks("a.webp"));
        assert!(!shrinks("shot.png"));
        assert!(!shrinks("fun.gif"));
        assert!(!shrinks("notes.txt"));
        assert!(shrinks("IMG_2.HEIC"));
        assert_eq!(jpeg_name("IMG_2.HEIC"), "IMG_2.jpg");
        assert_eq!(jpeg_name("صورة.jpeg"), "صورة.jpeg");
        assert_eq!(jpeg_name("scan.tiff"), "scan.jpg");
    }

    fn big_photo(w: u32, h: u32) -> Vec<u8> {
        // Noise, so the JPEG is about as large as a camera's.
        let mut seed = 7u32;
        let picture = image::RgbImage::from_fn(w, h, |_, _| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let v = (seed >> 16) as u8;
            image::Rgb([v, v / 2, 255 - v])
        });
        let mut out = Vec::new();
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95);
        picture.write_with_encoder(encoder).unwrap();
        out
    }

    #[tokio::test]
    async fn a_big_photo_goes_as_a_smaller_jpeg_kept_in_the_private_folder() {
        let dir = scratch();
        let original = dir.as_path().join("IMG_9.jpeg");
        std::fs::write(&original, big_photo(4000, 3000)).unwrap();
        let taken = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        glidesend_core::folder::set_modified(&original, taken).unwrap();
        let size = std::fs::metadata(&original).unwrap().len();
        let photo = QueuedFile::new(FileSource::Path {
            path: original.clone(),
            display_name: "IMG_9.jpeg".into(),
            size,
            mime_type: "image/jpeg".into(),
        });
        let words = QueuedFile::new(FileSource::from_text_message("hi"));
        let (photo_id, words_id) = (photo.id.clone(), words.id.clone());

        let out = shrink(vec![photo, words], dir.as_path().to_path_buf(), HashSet::new(), going()).await;
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].id, photo_id);
        assert_eq!(out[1].id, words_id);
        assert_eq!(out[1].source.display_name(), "message.txt");
        let FileSource::Path { path, size: small, display_name, .. } = &out[0].source else {
            panic!("a smaller copy on disk");
        };
        assert_eq!(display_name, "IMG_9.jpeg");
        assert!(path.starts_with(dir.as_path().join("smaller")));
        assert_eq!(
            out[0].origin.as_deref(),
            Some(original.to_string_lossy().as_ref()),
            "opened from the photo itself"
        );
        assert!(*small < size / 2, "{small} of {size}");
        let made = image::open(path).unwrap();
        assert_eq!((made.width(), made.height()), (LONGEST, 1536));
        assert_eq!(std::fs::metadata(path).unwrap().modified().unwrap(), taken);
        // An old photo's copy is as new as any other: it is not cleared away.
        prune(path.parent().unwrap(), &HashSet::new());
        assert!(path.exists());
        // The original is untouched.
        assert_eq!(std::fs::metadata(&original).unwrap().len(), size);
    }

    fn going() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    #[tokio::test]
    async fn a_cancelled_send_makes_no_more_photos_smaller() {
        let dir = scratch();
        let original = dir.as_path().join("IMG_1.jpg");
        std::fs::write(&original, big_photo(1200, 900)).unwrap();
        let photo = QueuedFile::new(FileSource::from_path(original).await.unwrap());
        let cancelled = Arc::new(AtomicBool::new(true));
        let out = shrink(vec![photo.clone()], dir.as_path().to_path_buf(), HashSet::new(), cancelled).await;
        assert_eq!(out[0].source, photo.source);
        assert!(!dir.as_path().join("smaller").exists());
    }

    #[tokio::test]
    async fn a_photo_already_small_goes_as_it_is() {
        let dir = scratch();
        let original = dir.as_path().join("small.jpg");
        let mut out = Vec::new();
        image::RgbImage::from_pixel(300, 200, image::Rgb([10, 200, 30]))
            .write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 60))
            .unwrap();
        std::fs::write(&original, &out).unwrap();
        let photo = QueuedFile::new(FileSource::Path {
            path: original.clone(),
            display_name: "small.jpg".into(),
            size: out.len() as u64,
            mime_type: "image/jpeg".into(),
        });
        let kept = shrink(vec![photo.clone()], dir.as_path().to_path_buf(), HashSet::new(), going()).await;
        assert_eq!(kept[0].source, photo.source);
    }
}
