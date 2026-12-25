//! Pictures pasted into a chat's message field: from the keyboard's clipboard on Android (the
//! keyboard hands the picture over, see `ImagePaste.kt`), or with Ctrl+V or Cmd+V and the
//! field's Paste on every system. Each is kept in a `pasted` folder, so the chat can show it and
//! forward it later, and sent to the open chat as a file.

use glidesend_core::model::{FileSource, QueuedFile};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// How many pasted pictures are kept; older ones go when a new one comes, but none that still
/// waits to be sent ([`crate::state::AppState::unsent_places`]).
const KEPT: usize = 40;

/// The folder pasted pictures are kept in.
pub fn folder(config_dir: &Path) -> PathBuf {
    config_dir.join("pasted")
}

/// The file extension for a picture's MIME type.
pub fn extension(mime: &str) -> &'static str {
    match mime.trim().to_ascii_lowercase().as_str() {
        "image/jpeg" | "image/jpg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/heic" => "heic",
        "image/heif" => "heif",
        "image/avif" => "avif",
        "image/bmp" => "bmp",
        "image/tiff" => "tiff",
        _ => "png",
    }
}

/// A pasted picture's name: the one it came with when that says something, else "Pasted image"
/// and the local time it was pasted ("Pasted image 2026-12-19 17.40.12.png").
pub fn name_for(given: &str, mime: &str, now: u64) -> String {
    let given = given.trim();
    // Browsers name every pasted picture "image.png"; keyboards give no name at all.
    let generic = given.is_empty() || given.eq_ignore_ascii_case(&format!("image.{}", extension(mime)));
    if !generic && !given.contains(['/', '\\']) {
        return given.to_string();
    }
    let stamp = crate::ui::local_time(now)
        .map(|(y, _, d, m, h, mi)| format!(" {}-{m:02}-{d:02} {h:02}.{mi:02}.{:02}", y + 1900, now % 60))
        .unwrap_or_default();
    format!("Pasted image{stamp}.{}", extension(mime))
}

/// Keeps a pasted picture in `dir` under `name` (or `name (2)` and so on) and returns it as a
/// file to send. The oldest pictures past [`KEPT`] go, except those `unsent`.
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
    prune(dir, KEPT, unsent);
    Some(as_file(path, mime))
}

/// Lets the oldest pictures in `dir` go after Android's keyboard path added one.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn tidy(dir: &Path, unsent: &HashSet<PathBuf>) {
    prune(dir, KEPT, unsent);
}

/// A picture already kept (Android's keyboard path) as a file to send.
pub fn as_file(path: PathBuf, mime: &str) -> QueuedFile {
    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let display_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    QueuedFile::new(FileSource::Path { path, display_name, size, mime_type: mime.to_string() })
}

/// Leaves the `keep` newest files in `dir`, and every one of `unsent`.
pub(crate) fn prune(dir: &Path, keep: usize, unsent: &HashSet<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| (e.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), e.path()))
        .collect();
    if files.len() <= keep {
        return;
    }
    files.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, old) in files.into_iter().skip(keep).filter(|(_, path)| !unsent.contains(path)) {
        let _ = std::fs::remove_file(old);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasted_pictures_get_a_name_and_a_kept_copy() {
        assert_eq!(extension("image/JPEG"), "jpg");
        assert_eq!(extension("image/png"), "png");
        assert_eq!(extension("application/x-unknown"), "png");
        assert_eq!(name_for("Holiday.webp", "image/webp", 0), "Holiday.webp");
        let made = name_for("image.png", "image/png", 1_797_694_643);
        assert!(made.starts_with("Pasted image 20") && made.ends_with(".png"), "{made}");
        assert!(name_for("", "image/gif", 1_797_694_643).ends_with(".gif"));
        assert!(name_for("../x.png", "image/png", 0).starts_with("Pasted image"));

        let dir = std::env::temp_dir().join(format!("glidesend-paste-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let first = keep(&dir, "a.png", "image/png", b"one", &HashSet::new()).unwrap();
        let second = keep(&dir, "a.png", "image/png", b"two", &HashSet::new()).unwrap();
        assert_eq!(first.origin.as_deref(), Some(dir.join("a.png").to_string_lossy().as_ref()));
        assert_eq!(second.origin.as_deref(), Some(dir.join("a (2).png").to_string_lossy().as_ref()));
        assert_eq!(std::fs::read(dir.join("a (2).png")).unwrap(), b"two");

        for n in 0..5 {
            std::fs::write(dir.join(format!("old{n}.png")), b"x").unwrap();
        }
        // The oldest one still waits above a message field: it stays.
        let day = std::time::Duration::from_secs(24 * 60 * 60);
        let waiting = dir.join("a.png");
        std::fs::File::options()
            .write(true)
            .open(&waiting)
            .and_then(|f| f.set_modified(std::time::SystemTime::now() - day))
            .unwrap();
        prune(&dir, 3, &HashSet::from([waiting.clone()]));
        assert!(waiting.exists());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 4);
        prune(&dir, 3, &HashSet::new());
        assert!(!waiting.exists());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
