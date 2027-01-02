//! The folder received files are written to.
//!
//! On a computer, and in Android's Download folder, that is a folder on disk, written by path.
//! A folder chosen through Android's folder picker (another folder, an SD card, a USB drive) is
//! written through its document provider instead, because Android lets apps write by path only
//! into Download and Documents. The provider hands out ordinary file descriptors, so the bytes
//! still go straight to the file, parts and resumed transfers included; only creating, naming,
//! listing and deleting files go through it ([`DocumentFolder`]).

use std::fmt;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

/// A folder written through a document provider. Every path given to it lies inside
/// [`Folder::dir`]; it stands for the document at that place.
pub trait DocumentFolder: Send + Sync + fmt::Debug {
    /// Creates a new empty file at `path`, with the folders above it, and opens it for reading
    /// and writing.
    fn create(&self, path: &Path) -> io::Result<File>;
    /// Moves the file at `from` to `to`, with the folders above it, under a free name: `to`
    /// itself, or "name (1).ext" and so on when that is taken. Returns where it ended.
    fn rename(&self, from: &Path, to: &Path) -> io::Result<PathBuf>;
    /// Deletes the file at `path`.
    fn remove(&self, path: &Path) -> io::Result<()>;
    /// Opens the file at `path` for reading (a received file sent on, or a text copied). The
    /// default reads by path.
    fn open(&self, path: &Path) -> io::Result<File> {
        File::open(path)
    }
    /// Dates the file at `path`. A folder that cannot leaves the date as it is.
    fn set_modified(&self, _path: &Path, _changed: SystemTime) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    /// The files directly in the folder, with when each last changed.
    fn files(&self) -> io::Result<Vec<(PathBuf, SystemTime)>>;
    /// Free bytes on the drive holding the folder, when known.
    fn free_space(&self) -> Option<u64>;
    /// What the app opens this folder by again in a later run (see [`crate::leftovers`]).
    fn place(&self) -> Option<String> {
        None
    }
}

/// Where received files go: `dir`, written by path or through `documents`.
#[derive(Clone, Debug)]
pub struct Folder {
    pub dir: PathBuf,
    pub documents: Option<Arc<dyn DocumentFolder>>,
}

impl Folder {
    /// A folder written by path.
    pub fn on_disk(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into(), documents: None }
    }

    /// Creates a new empty file at `path` (and the folders above it), open for reading and
    /// writing. Fails if something is there already.
    pub fn create(&self, path: &Path) -> io::Result<File> {
        if let Some(documents) = &self.documents {
            return documents.create(path);
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(path)
    }

    /// Deletes the file at `path`; a file that is gone already is no error.
    pub fn remove(&self, path: &Path) {
        let _ = match &self.documents {
            Some(documents) => documents.remove(path),
            None => std::fs::remove_file(path),
        };
    }

    /// Opens the received file at `path` for reading.
    pub fn open(&self, path: &Path) -> io::Result<File> {
        match &self.documents {
            Some(documents) => documents.open(path),
            None => File::open(path),
        }
    }

    /// Whether a file of `size` bytes is at `path`.
    pub fn holds(&self, path: &Path, size: u64) -> bool {
        let meta = match &self.documents {
            Some(documents) => documents.open(path).and_then(|file| file.metadata()),
            None => std::fs::metadata(path),
        };
        meta.is_ok_and(|meta| meta.is_file() && meta.len() == size)
    }

    /// Gives the received file at `temp` its name: `file_name` as the sender sent it, with the
    /// folders in it, kept inside this folder and under a free name. Returns where it ended.
    /// `changed` dates it like the sender's file. That comes last: temp files left behind are
    /// told by their age, and the note that it came from the network dates the file on Windows.
    pub fn finish(&self, temp: &Path, file_name: &str, changed: Option<SystemTime>) -> io::Result<PathBuf> {
        let ended = self.name(temp, file_name)?;
        if let Some(changed) = changed {
            let dated = match &self.documents {
                Some(documents) => documents.set_modified(&ended, changed),
                None => set_modified(&ended, changed),
            };
            if let Err(err) = dated {
                tracing::debug!("the date of {} was not kept: {err}", ended.display());
            }
        }
        Ok(ended)
    }

    fn name(&self, temp: &Path, file_name: &str) -> io::Result<PathBuf> {
        match &self.documents {
            Some(documents) => {
                let wanted = self.dir.join(crate::sanitize::sanitize_relative_path(file_name));
                if !wanted.starts_with(&self.dir) || wanted == self.dir {
                    return Err(io::Error::new(io::ErrorKind::InvalidInput, "outside the folder"));
                }
                documents.rename(temp, &wanted)
            }
            None => {
                let to = crate::sanitize::resolve_non_colliding_path(&self.dir, file_name)?;
                std::fs::rename(temp, &to)?;
                mark_from_network(&to);
                Ok(to)
            }
        }
    }

    /// The files directly in this folder, with when each last changed.
    pub fn files(&self) -> io::Result<Vec<(PathBuf, SystemTime)>> {
        if let Some(documents) = &self.documents {
            return documents.files();
        }
        let mut found = Vec::new();
        for entry in std::fs::read_dir(&self.dir)?.flatten() {
            // Only plain files, never a link.
            let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if let (true, Ok(changed)) = (meta.file_type().is_file(), meta.modified()) {
                found.push((entry.path(), changed));
            }
        }
        Ok(found)
    }

    /// Free bytes on the drive holding this folder, when known.
    pub fn free_space(&self) -> Option<u64> {
        match &self.documents {
            Some(documents) => documents.free_space(),
            None => available_space(&self.dir),
        }
    }

    /// Whether `other` is this same folder, written the same way.
    pub fn same_as(&self, other: &Folder) -> bool {
        self.dir == other.dir && self.documents.is_some() == other.documents.is_some()
    }
}

/// Dates the file at `path`.
pub fn set_modified(path: &Path, changed: SystemTime) -> io::Result<()> {
    std::fs::OpenOptions::new().write(true).open(path)?.set_modified(changed)
}

/// Free bytes on the filesystem holding `dir` (or its nearest existing parent).
#[cfg(unix)]
pub fn available_space(dir: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let mut probe = dir;
    while !probe.exists() {
        probe = probe.parent()?;
    }
    let c_path = std::ffi::CString::new(probe.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c_path` is a valid NUL-terminated string and `st` is a writable statvfs.
    if unsafe { libc::statvfs(c_path.as_ptr(), &mut st) } != 0 {
        return None;
    }
    #[allow(clippy::unnecessary_cast)]
    Some((st.f_bavail as u64).saturating_mul(st.f_frsize as u64))
}

/// Free bytes on the drive holding `dir` (or its nearest existing parent), for this user (a
/// quota counts).
#[cfg(windows)]
pub fn available_space(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(
            dir: *const u16,
            free_to_caller: *mut u64,
            total: *mut u64,
            total_free: *mut u64,
        ) -> i32;
    }
    let mut probe = dir;
    while !probe.exists() {
        probe = probe.parent()?;
    }
    let wide: Vec<u16> = probe.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0u64;
    // SAFETY: `wide` is a NUL-terminated UTF-16 path; ULARGE_INTEGER is a u64; the totals may
    // be null.
    let ok =
        unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) };
    (ok != 0).then_some(free)
}

#[cfg(not(any(unix, windows)))]
pub fn available_space(_dir: &Path) -> Option<u64> {
    None
}

/// Marks a received file as come from another computer, as browsers and AirDrop do: macOS's
/// Gatekeeper checks it (an app, an installer, a script) before it first runs, and Windows'
/// SmartScreen and Office's Protected View treat it as from the network. Best effort: a file
/// system without extended attributes or streams just keeps the file unmarked.
pub fn mark_from_network(path: &Path) {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;
        let secs = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let value = format!("0081;{secs:08x};GlideSend;");
        if let Ok(c_path) = std::ffi::CString::new(path.as_os_str().as_bytes()) {
            // SAFETY: both strings are NUL-terminated and live through the call; `value` is
            // read for exactly its length.
            unsafe {
                libc::setxattr(
                    c_path.as_ptr(),
                    c"com.apple.quarantine".as_ptr(),
                    value.as_ptr().cast(),
                    value.len(),
                    0,
                    0,
                );
            }
        }
    }
    #[cfg(windows)]
    {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        let _ = std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = path;
}

#[cfg(all(test, target_os = "macos"))]
mod quarantine_tests {
    #[test]
    fn a_received_file_is_marked_for_gatekeeper() {
        let dir = std::env::temp_dir().join(format!("glidesend-q-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("tool.command");
        std::fs::write(&file, b"#!/bin/sh\n").unwrap();
        super::mark_from_network(&file);
        let out = std::process::Command::new("xattr")
            .arg("-p")
            .arg("com.apple.quarantine")
            .arg(&file)
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(String::from_utf8_lossy(&out.stdout).contains(";GlideSend;"));
    }
}
