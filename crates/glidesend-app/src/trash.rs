//! Deleting received files from this device, when a message or a chat is deleted with "also
//! delete the files". On a computer they go to the Trash (macOS, Linux) or the Recycle Bin
//! (Windows), so a mistake can be undone. Android has no shared Trash for them, so there they
//! are deleted.
//!
//! Only files GlideSend saved are ever given here: what the user sent are their own originals.

use std::io;
use std::path::{Path, PathBuf};

use crate::savefolder::Picked;

/// Where deleted files go on this system, for the words in the delete dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bin {
    /// macOS and Linux.
    Trash,
    /// Windows.
    Recycle,
    /// Android: deleted.
    None,
}

pub const BIN: Bin = if cfg!(target_os = "android") {
    Bin::None
} else if cfg!(windows) {
    Bin::Recycle
} else {
    Bin::Trash
};

/// What [`discard`] did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Discarded {
    /// Files that are gone from where they were saved (in the Trash, or deleted).
    pub gone: usize,
    /// Files that are still there.
    pub failed: usize,
}

/// Sends `files` to the Trash (deletes them on Android), then removes the folders a received
/// folder left that are empty now. `folders` are the save folders they may be in: on Android a
/// folder picked through the system picker is written through its document provider, and so
/// is deleted through it. A file that is not there any more counts as gone.
pub fn discard(files: &[(PathBuf, usize)], folders: &[Picked]) -> Discarded {
    let mut done = Discarded::default();
    for (path, depth) in files {
        match discard_one(path, folders) {
            Ok(()) => {
                done.gone += 1;
                remove_empty_parents(path, *depth);
            }
            Err(err) => {
                tracing::warn!("could not delete {}: {err}", path.display());
                done.failed += 1;
            }
        }
    }
    done
}

/// Removes the folders above `path` that a received folder made (`depth` of them: "Trip/Day
/// 1/a.jpg" made two) once they are empty. Folders with anything left in them stay.
fn remove_empty_parents(path: &Path, depth: usize) {
    let mut dir = path.parent();
    for _ in 0..depth {
        let Some(d) = dir else { return };
        if std::fs::remove_dir(d).is_err() {
            return;
        }
        dir = d.parent();
    }
}

fn discard_one(path: &Path, folders: &[Picked]) -> io::Result<()> {
    if let Some(documents) = folders
        .iter()
        .filter(|f| f.tree.is_some() && path.starts_with(&f.dir))
        .find_map(|f| crate::savefolder::documents(f.tree.as_deref()))
    {
        return documents.remove(path);
    }
    if std::fs::symlink_metadata(path).is_err() {
        return Ok(());
    }
    to_bin(path)
}

#[cfg(target_os = "macos")]
fn to_bin(path: &Path) -> io::Result<()> {
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    let text = path.to_str().ok_or_else(|| io::Error::other("the name is not UTF-8"))?;
    let url = NSURL::fileURLWithPath(&NSString::from_str(text));
    NSFileManager::defaultManager()
        .trashItemAtURL_resultingItemURL_error(&url, None)
        .map_err(|err| io::Error::other(err.localizedDescription().to_string()))
}

#[cfg(windows)]
fn to_bin(path: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    /// SHFILEOPSTRUCTW (shellapi.h), as laid out on 64-bit Windows.
    #[repr(C)]
    struct FileOp {
        hwnd: isize,
        func: u32,
        from: *const u16,
        to: *const u16,
        flags: u16,
        any_aborted: i32,
        name_mappings: *mut std::ffi::c_void,
        progress_title: *const u16,
    }
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHFileOperationW(op: *mut FileOp) -> i32;
    }
    const FO_DELETE: u32 = 3;
    const FOF_SILENT: u16 = 0x4;
    const FOF_NOCONFIRMATION: u16 = 0x10;
    const FOF_ALLOWUNDO: u16 = 0x40;
    const FOF_NOERRORUI: u16 = 0x400;
    // Windows asks before it deletes for good what the bin cannot take (a USB stick, a network
    // drive, a file larger than the bin): the user was told the files can be put back.
    const FOF_WANTNUKEWARNING: u16 = 0x4000;
    let full = std::path::absolute(path)?;
    // A list of paths, each ending in NUL, the list in one more.
    let from: Vec<u16> = full.as_os_str().encode_wide().chain([0, 0]).collect();
    let mut op = FileOp {
        hwnd: 0,
        func: FO_DELETE,
        from: from.as_ptr(),
        to: std::ptr::null(),
        flags: FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_SILENT | FOF_NOERRORUI | FOF_WANTNUKEWARNING,
        any_aborted: 0,
        name_mappings: std::ptr::null_mut(),
        progress_title: std::ptr::null(),
    };
    // SAFETY: `op` is a valid SHFILEOPSTRUCTW whose `from` (alive until the call returns) is a
    // double-NUL-terminated UTF-16 list; the other pointers may be null for FO_DELETE.
    let code = unsafe { SHFileOperationW(&mut op) };
    if code != 0 || op.any_aborted != 0 {
        return Err(io::Error::other(format!("the Recycle Bin refused it ({code})")));
    }
    Ok(())
}

#[cfg(target_os = "android")]
fn to_bin(path: &Path) -> io::Result<()> {
    std::fs::remove_file(path)
}

/// Linux and other unix desktops: the freedesktop.org Trash in the user's data folder.
#[cfg(all(unix, not(target_os = "macos"), not(target_os = "android")))]
fn to_bin(path: &Path) -> io::Result<()> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| dirs::home_dir().map(|home| home.join(".local/share")))
        .ok_or_else(|| io::Error::other("no home folder"))?;
    trash_into(path, &data.join("Trash"), &deletion_date())
}

/// Moves `path` into the freedesktop.org Trash at `trash`: the file into `files/`, a note of
/// where it was and when into `info/`, so a file manager can put it back. Fails, leaving the
/// file where it is, when the Trash is on another drive.
#[cfg(unix)]
#[cfg_attr(any(target_os = "macos", target_os = "android"), allow(dead_code))]
fn trash_into(path: &Path, trash: &Path, deleted_at: &str) -> io::Result<()> {
    use std::io::Write;
    let full = if path.is_absolute() { path.to_path_buf() } else { std::env::current_dir()?.join(path) };
    let name =
        full.file_name().ok_or_else(|| io::Error::other("no file name"))?.to_string_lossy().into_owned();
    let files = trash.join("files");
    let info = trash.join("info");
    std::fs::create_dir_all(&files)?;
    std::fs::create_dir_all(&info)?;
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), format!(".{ext}")),
        _ => (name.clone(), String::new()),
    };
    for n in 1..10_000 {
        let candidate = if n == 1 { name.clone() } else { format!("{stem} ({n}){ext}") };
        let info_path = info.join(format!("{candidate}.trashinfo"));
        let mut note = match std::fs::OpenOptions::new().write(true).create_new(true).open(&info_path) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        };
        if files.join(&candidate).exists() {
            let _ = std::fs::remove_file(&info_path);
            continue;
        }
        let written = write!(note, "[Trash Info]\nPath={}\nDeletionDate={deleted_at}\n", url_path(&full));
        let moved = written.and_then(|()| std::fs::rename(&full, files.join(&candidate)));
        if let Err(err) = moved {
            let _ = std::fs::remove_file(&info_path);
            return Err(err);
        }
        return Ok(());
    }
    Err(io::Error::other("the Trash has no free name"))
}

/// `path` as the Trash notes it: every byte but letters, digits, `/` and `-_.~` written as %XX.
#[cfg(unix)]
#[cfg_attr(any(target_os = "macos", target_os = "android"), allow(dead_code))]
fn url_path(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::new();
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Now, in local time, as the Trash notes it (2026-12-09T17:40:05).
#[cfg(all(unix, not(target_os = "macos"), not(target_os = "android")))]
fn deletion_date() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as libc::time_t)
        .unwrap_or(0);
    // SAFETY: `tm` is a writable struct tm; `now` is a valid time_t.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&now, &mut tm) };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ss_trash_{name}_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A file goes into the Trash with a note a file manager can put it back from; a second
    /// file of the same name gets a free one.
    #[test]
    fn a_file_goes_to_the_trash_with_where_it_was() {
        let home = scratch("home");
        let trash = home.join("Trash");
        let saved = home.join("Download/Trip photos");
        std::fs::create_dir_all(&saved).unwrap();
        let photo = saved.join("Beach 1.jpg");
        std::fs::write(&photo, b"sand").unwrap();
        trash_into(&photo, &trash, "2026-12-09T17:40:05").unwrap();
        assert!(!photo.exists());
        assert_eq!(std::fs::read(trash.join("files/Beach 1.jpg")).unwrap(), b"sand");
        let note = std::fs::read_to_string(trash.join("info/Beach 1.jpg.trashinfo")).unwrap();
        assert!(note.starts_with("[Trash Info]\n"), "{note}");
        assert!(note.contains("/Download/Trip%20photos/Beach%201.jpg\n"), "{note}");
        assert!(note.contains("DeletionDate=2026-12-09T17:40:05\n"), "{note}");

        std::fs::write(&photo, b"again").unwrap();
        trash_into(&photo, &trash, "2026-12-09T17:41:00").unwrap();
        assert_eq!(std::fs::read(trash.join("files/Beach 1 (2).jpg")).unwrap(), b"again");
        assert!(trash.join("info/Beach 1 (2).jpg.trashinfo").exists());
    }

    /// The folders a received folder made go once their files are gone, but not a folder that
    /// still holds something, and never the save folder itself.
    #[test]
    fn empty_folders_of_a_received_folder_go_with_its_files() {
        let root = scratch("tree");
        let day1 = root.join("Trip/Day 1");
        let day2 = root.join("Trip/Day 2");
        std::fs::create_dir_all(&day1).unwrap();
        std::fs::create_dir_all(&day2).unwrap();
        std::fs::write(day1.join("a.jpg"), b"a").unwrap();
        std::fs::write(day2.join("b.jpg"), b"b").unwrap();
        std::fs::remove_file(day1.join("a.jpg")).unwrap();
        remove_empty_parents(&day1.join("a.jpg"), 2);
        assert!(!day1.exists());
        assert!(day2.exists() && root.join("Trip").exists(), "Trip still holds Day 2");
        std::fs::remove_file(day2.join("b.jpg")).unwrap();
        remove_empty_parents(&day2.join("b.jpg"), 2);
        assert!(!root.join("Trip").exists());
        assert!(root.exists(), "the save folder stays");
    }

    /// A file that is gone already counts as gone; nothing else is touched.
    #[test]
    fn a_file_gone_already_counts_as_gone() {
        let root = scratch("gone");
        let done = discard(&[(root.join("never.txt"), 0)], &[]);
        assert_eq!(done, Discarded { gone: 1, failed: 0 });
        assert!(root.exists());
    }
}

/// The real Trash, run by hand (`cargo test -- --ignored`): a scratch file goes into the
/// user's Trash, and is deleted from there again.
#[cfg(all(test, target_os = "macos"))]
mod mac_trash {
    #[test]
    #[ignore]
    fn a_file_goes_to_the_mac_trash() {
        use objc2_foundation::{NSFileManager, NSString, NSURL};
        let file = std::env::temp_dir().join(format!("glidesend-trash-check-{}.txt", uuid::Uuid::new_v4()));
        std::fs::write(&file, b"check").unwrap();
        let url = NSURL::fileURLWithPath(&NSString::from_str(file.to_str().unwrap()));
        let mut put = None;
        NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&url, Some(&mut put)).unwrap();
        assert!(!file.exists());
        let put = put.expect("where it went").path().expect("a path").to_string();
        assert!(put.contains("/.Trash"), "{put}");
        std::fs::remove_file(&put).unwrap();
        assert!(super::discard(&[(file, 0)], &[]).gone == 1, "gone already counts as gone");
    }
}
