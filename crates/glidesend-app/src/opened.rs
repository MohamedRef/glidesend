//! Copies of sent files, made to open them from their chat.
//!
//! A tap on a sent file opens it where it was picked. Two kinds cannot be handed to another app
//! from there, so a copy in the private folder's `opened/` is opened instead (Android's
//! FileProvider serves that folder):
//! - A file another app shared in. Android opens it to GlideSend alone, through a descriptor
//!   that lasts while the app runs.
//! - The APK of an installed app, sent with the App button.
//!
//! Only the last few copies are kept, for the apps that may still be reading them.

use std::collections::HashSet;
use std::io::{Error, Result, Write as _};
use std::path::{Path, PathBuf};

use glidesend_core::model::FileSource;

/// How many copies are kept; the oldest go when a new one is made.
const KEPT: usize = 3;

fn folder(config_dir: &Path) -> PathBuf {
    config_dir.join("opened")
}

/// Takes away the copies of earlier runs. Called as the app starts.
pub fn clear(config_dir: &Path) {
    let _ = std::fs::remove_dir_all(folder(config_dir));
}

/// Whether the file at `path` can only be opened as a copy: an installed app's APK on Android.
pub fn needs_copy(path: &Path) -> bool {
    cfg!(target_os = "android") && path.starts_with("/data/app")
}

/// Copies `source` into the private folder as `name`, and returns where. Blocks.
pub fn copy(config_dir: &Path, name: &str, source: &FileSource) -> Result<PathBuf> {
    let dir = folder(config_dir);
    std::fs::create_dir_all(&dir)?;
    // "Trip/beach.jpg" is a file of a sent folder.
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let name = if matches!(name, "" | "." | "..") { "file" } else { name };
    let path = crate::platform::free_path(&dir, name).ok_or_else(|| Error::other("no free name"))?;
    let done = std::fs::File::create_new(&path).and_then(|mut to| write_out(source, &mut to));
    if let Err(e) = done {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    crate::paste::prune(&dir, KEPT, &HashSet::from([path.clone()]));
    Ok(path)
}

fn write_out(source: &FileSource, to: &mut std::fs::File) -> Result<()> {
    match source {
        FileSource::Path { path, .. } => {
            std::io::copy(&mut std::fs::File::open(path)?, to)?;
        }
        FileSource::Bytes { data, .. } => to.write_all(data)?,
        // Read at places of its own: a send of the same file may be reading the descriptor.
        #[cfg(unix)]
        FileSource::AndroidFd { fd, .. } => {
            use std::os::unix::fs::FileExt as _;
            let from = std::fs::File::from(fd.try_clone()?);
            let mut part = vec![0u8; 1024 * 1024];
            let mut at = 0u64;
            loop {
                match from.read_at(&mut part, at) {
                    Ok(0) => break,
                    Ok(n) => {
                        to.write_all(&part[..n])?;
                        at += n as u64;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) => return Err(e),
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("glidesend-opened-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(unix)]
    #[test]
    fn a_shared_file_is_copied_whole_wherever_its_descriptor_stands() {
        use std::io::Read as _;
        let dir = scratch();
        let data: Vec<u8> = (0..2_500_000u32).map(|n| (n % 251) as u8).collect();
        std::fs::write(dir.join("shared"), &data).unwrap();
        let mut file = std::fs::File::open(dir.join("shared")).unwrap();
        // A send has read a part of it already.
        file.read_exact(&mut [0u8; 1000]).unwrap();
        let source = FileSource::AndroidFd {
            fd: std::sync::Arc::new(file.into()),
            display_name: "a.md".into(),
            size: data.len() as u64,
            mime_type: "text/markdown".into(),
        };
        let path = copy(&dir, "a.md", &source).unwrap();
        assert_eq!(path, dir.join("opened/a.md"));
        assert!(std::fs::read(&path).unwrap() == data);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn copies_stay_in_their_folder_and_only_the_last_few_are_kept() {
        let dir = scratch();
        let source = FileSource::from_text_message("x");
        for name in ["../../out.txt", "Trip/a.txt", "..", "a.txt", "a.txt", "a.txt"] {
            let path = copy(&dir, name, &source).unwrap();
            assert_eq!(path.parent(), Some(dir.join("opened").as_path()), "{name}");
            assert!(path.is_file(), "{name}");
        }
        assert_eq!(std::fs::read_dir(dir.join("opened")).unwrap().count(), KEPT);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
