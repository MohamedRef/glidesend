//! Small private files kept between runs: the chats, favorites, trusted devices and settings.
//!
//! Each is written whole beside the old one, reaches the disk, and only then takes its place, so a
//! crash or a flat battery leaves the old file or the new one. The lists also have a copy
//! (`<name>.bak`) that is read when the file is damaged: read as an empty list, a damaged one was
//! saved over by the next change. The copy holds the same as the file, so what was deleted is gone
//! from both.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

fn copy_of(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.bak"))
}

static WRITING: AtomicUsize = AtomicUsize::new(0);

/// Runs `write`, which saves something, off the thread that draws. [`settle`] waits for it.
pub(crate) fn in_background(write: impl FnOnce() + Send + 'static) {
    /// Counts down also when the write panics.
    struct Under;
    impl Drop for Under {
        fn drop(&mut self) {
            WRITING.fetch_sub(1, Ordering::AcqRel);
        }
    }
    WRITING.fetch_add(1, Ordering::AcqRel);
    std::thread::spawn(move || {
        let _under = Under;
        write();
    });
}

/// GlideSend is about to end: waits for what is being saved, `most` at the longest.
pub(crate) fn settle(most: Duration) {
    let until = Instant::now() + most;
    while WRITING.load(Ordering::Acquire) > 0 && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Puts `text` in the place of `path`. When that fails, the file stays as it was.
pub(crate) fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    put(path, text, true)
}

fn put(path: &Path, text: &str, sync: bool) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let done = std::fs::File::create(&tmp)
        .and_then(|mut file| {
            file.write_all(text.as_bytes())?;
            if sync {
                file.sync_all()?;
            }
            Ok(())
        })
        .and_then(|()| std::fs::rename(&tmp, path));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

/// Saves the JSON file `name` in `dir`, then its copy.
pub(crate) fn save(dir: &Path, name: &str, json: &str) {
    match replace(&dir.join(name), json) {
        Ok(()) => {
            let _ = put(&copy_of(dir, name), json, false);
        }
        Err(e) => tracing::warn!("{name} was not saved: {e}"),
    }
}

/// The JSON file `name` in `dir`, or its copy when the file is damaged. A file that neither can
/// stand in for is set aside as `<name>.damaged`, so the next save does not write over it.
pub(crate) fn load(dir: &Path, name: &str) -> Option<String> {
    let whole = |path: &Path| {
        std::fs::read_to_string(path)
            .ok()
            .filter(|text| serde_json::from_str::<serde::de::IgnoredAny>(text).is_ok())
    };
    let path = dir.join(name);
    if let Some(text) = whole(&path) {
        return Some(text);
    }
    let kept = whole(&copy_of(dir, name));
    if kept.is_some() {
        tracing::warn!("{name} could not be read: its copy is used");
    } else if std::fs::metadata(&path).is_ok_and(|m| m.len() > 0) {
        tracing::warn!("{name} could not be read, nor a copy of it");
        let _ = std::fs::copy(&path, dir.join(format!("{name}.damaged")));
    }
    kept
}

/// Removes the file `name` and every copy of it.
pub(crate) fn remove(dir: &Path, name: &str) {
    for path in [dir.join(name), copy_of(dir, name), dir.join(format!("{name}.damaged"))] {
        let _ = std::fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("glidesend-keep-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_damaged_list_is_read_from_its_copy() {
        let dir = folder("damaged");
        assert_eq!(load(&dir, "a.json"), None);
        save(&dir, "a.json", "[1]");
        save(&dir, "a.json", "[1,2]");
        for damage in ["", "[1,", "\0\0\0\0"] {
            std::fs::write(dir.join("a.json"), damage).unwrap();
            assert_eq!(load(&dir, "a.json").as_deref(), Some("[1,2]"));
        }
        std::fs::remove_file(dir.join("a.json")).unwrap();
        assert_eq!(load(&dir, "a.json").as_deref(), Some("[1,2]"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_nothing_can_stand_in_for_is_set_aside() {
        let dir = folder("aside");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.json"), "[1,2").unwrap();
        assert_eq!(load(&dir, "a.json"), None);
        save(&dir, "a.json", "[3]");
        assert_eq!(load(&dir, "a.json").as_deref(), Some("[3]"));
        assert_eq!(std::fs::read_to_string(dir.join("a.json.damaged")).unwrap(), "[1,2");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_was_deleted_is_in_no_copy() {
        let dir = folder("deleted");
        save(&dir, "a.json", "[\"secret\"]");
        save(&dir, "a.json", "[]");
        for entry in std::fs::read_dir(&dir).unwrap() {
            assert_eq!(std::fs::read_to_string(entry.unwrap().path()).unwrap(), "[]");
        }
        remove(&dir, "a.json");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn quitting_waits_for_what_is_being_saved() {
        let dir = folder("settle");
        let to = dir.clone();
        in_background(move || {
            std::thread::sleep(Duration::from_millis(150));
            save(&to, "a.json", "[1]");
        });
        settle(Duration::from_secs(10));
        assert_eq!(load(&dir, "a.json").as_deref(), Some("[1]"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_write_leaves_the_file() {
        let dir = folder("failed");
        save(&dir, "a.json", "[1]");
        std::fs::create_dir(dir.join("a.json.tmp")).unwrap();
        assert!(replace(&dir.join("a.json"), "[2]").is_err());
        assert_eq!(load(&dir, "a.json").as_deref(), Some("[1]"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
