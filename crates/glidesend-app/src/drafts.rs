//! What each chat's message field holds, kept between runs: the words typed and not sent yet,
//! and the pictures and files waiting above the field ([`crate::state::AppState::drafts`]). A
//! file is kept by where it can be opened again (its path, or on Android an item kept open to
//! the app), so one that cannot be opened again (shared in by another app without access that
//! lasts) is not kept. With Settings → Save to history off nothing is written to disk.
//!
//! The words live here, not in the app state, so that typing does not draw the screen again.

use glidesend_core::model::QueuedFile;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

const FILE: &str = "drafts.json";

/// How long typing must pause before the words are written to disk.
const QUIET: Duration = Duration::from_millis(600);

/// One chat's draft as saved.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Draft {
    pub words: String,
    pub files: Vec<KeptFile>,
}

impl Draft {
    fn is_empty(&self) -> bool {
        self.words.trim().is_empty() && self.files.is_empty()
    }
}

/// A file waiting above a chat's message field, by where it is opened again.
#[derive(Serialize, Deserialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct KeptFile {
    pub origin: String,
    pub name: String,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Stored {
    version: u32,
    chats: BTreeMap<String, Draft>,
}

#[derive(Default)]
struct Store {
    /// Where the drafts are saved; `None` until [`init`].
    dir: Option<PathBuf>,
    /// Settings → Save to history.
    keep: bool,
    chats: BTreeMap<String, Draft>,
}

static STORE: Mutex<Store> = Mutex::new(Store { dir: None, keep: false, chats: BTreeMap::new() });

fn store() -> std::sync::MutexGuard<'static, Store> {
    STORE.lock().unwrap_or_else(|p| p.into_inner())
}

/// Reads the drafts saved in `dir` (none when `keep` is off) and returns them, so that their
/// files can be opened again ([`crate::actions::restore_drafts`]). Their words are kept here.
pub fn init(dir: &Path, keep: bool) -> BTreeMap<String, Draft> {
    let chats = if keep {
        crate::keep::load(dir, FILE)
            .and_then(|json| serde_json::from_str::<Stored>(&json).ok())
            .map(|s| s.chats)
            .unwrap_or_default()
    } else {
        BTreeMap::new()
    };
    let mut st = store();
    st.dir = Some(dir.to_path_buf());
    st.keep = keep;
    st.chats = chats.clone();
    chats
}

/// Settings → Save to history changed: off removes the saved drafts from disk (the ones on
/// screen stay until the app closes), on saves them.
pub fn set_keep(keep: bool) {
    store().keep = keep;
    save_now();
}

/// Every chat's draft as kept now.
pub fn saved() -> BTreeMap<String, Draft> {
    store().chats.clone()
}

/// The words not sent yet in the chat with `peer`.
pub fn words(peer: &str) -> String {
    store().chats.get(peer).map(|d| d.words.clone()).unwrap_or_default()
}

/// Notes the words in the chat with `peer`'s field, saved once typing pauses.
pub fn set_words(peer: &str, words: &str) {
    {
        let mut st = store();
        let draft = st.chats.entry(peer.to_string()).or_default();
        if draft.words == words {
            return;
        }
        // Whole, however long: the field is filled from here when its chat opens again.
        draft.words = words.to_string();
        if draft.is_empty() {
            st.chats.remove(peer);
        }
    }
    save_later();
}

/// Notes the files waiting in the chat with `peer` and saves at once. Files that cannot be
/// opened again are left out.
pub fn set_files(peer: &str, files: &[QueuedFile]) {
    let kept: Vec<KeptFile> = files
        .iter()
        .filter_map(|f| {
            Some(KeptFile { origin: f.origin.clone()?, name: f.source.display_name().to_string() })
        })
        .collect();
    {
        let mut st = store();
        let draft = st.chats.entry(peer.to_string()).or_default();
        if draft.files == kept {
            if draft.is_empty() {
                st.chats.remove(peer);
            }
            return;
        }
        draft.files = kept;
        if draft.is_empty() {
            st.chats.remove(peer);
        }
    }
    save_now();
}

/// The chat with `peer` was sent or forgotten: its draft goes.
pub fn clear(peer: &str) {
    if store().chats.remove(peer).is_some() {
        save_now();
    }
}

static GENERATION: AtomicU64 = AtomicU64::new(0);
static WRITTEN: Mutex<u64> = Mutex::new(0);

fn save_later() {
    let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    std::thread::spawn(move || {
        std::thread::sleep(QUIET);
        // Typed again meanwhile: that later save writes.
        if GENERATION.load(Ordering::Acquire) == generation {
            write(generation);
        }
    });
}

fn save_now() {
    let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    crate::keep::in_background(move || write(generation));
}

/// GlideSend is about to end: writes the words typed since the last pause.
pub fn flush() {
    let generation = GENERATION.load(Ordering::Acquire);
    let written = *WRITTEN.lock().unwrap_or_else(|p| p.into_inner());
    if written < generation {
        write(generation);
    }
}

/// Writes the drafts as they are now, unless a newer write already did.
fn write(generation: u64) {
    let mut written = WRITTEN.lock().unwrap_or_else(|p| p.into_inner());
    if *written > generation {
        return;
    }
    *written = generation;
    let (dir, json) = {
        let st = store();
        let Some(dir) = st.dir.clone() else {
            return;
        };
        let json = (st.keep && !st.chats.is_empty()).then(|| {
            serde_json::to_string(&Stored { version: 1, chats: st.chats.clone() }).unwrap_or_default()
        });
        (dir, json)
    };
    write_to(&dir, json.as_deref());
}

/// Writes `json` as the drafts file in `dir`, or removes the file for `None`.
fn write_to(dir: &Path, json: Option<&str>) {
    let Some(json) = json.filter(|j| !j.is_empty()) else {
        crate::keep::remove(dir, FILE);
        return;
    };
    crate::keep::save(dir, FILE, json);
}

#[cfg(test)]
mod tests {
    use super::*;
    use glidesend_core::model::FileSource;

    fn wait_for(path: &Path, present: bool) {
        for _ in 0..100 {
            if path.exists() == present {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("{} never became present={present}", path.display());
    }

    #[test]
    fn drafts_are_kept_between_runs_only_with_history_on() {
        let dir = std::env::temp_dir().join(format!("glidesend-drafts-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("photo.jpg");
        std::fs::write(&file, b"jpg").unwrap();

        assert!(init(&dir, true).is_empty());
        let picked = QueuedFile::new(FileSource::Path {
            path: file.clone(),
            display_name: "photo.jpg".into(),
            size: 3,
            mime_type: "image/jpeg".into(),
        });
        // Shared in without access that lasts: nothing to open it again with.
        let bytes = QueuedFile::new(FileSource::from_text_message("x"));
        set_files("aa", &[picked, bytes]);
        set_words("aa", "see you at 5");
        set_words("bb", "  ");
        let saved = dir.join(FILE);
        wait_for(&saved, true);
        std::thread::sleep(QUIET + Duration::from_millis(300));

        let again = init(&dir, true);
        assert_eq!(again.len(), 1, "an empty field is not kept: {again:?}");
        let aa = &again["aa"];
        assert_eq!(aa.words, "see you at 5");
        assert_eq!(
            aa.files,
            vec![KeptFile { origin: file.to_string_lossy().into_owned(), name: "photo.jpg".into() }]
        );
        assert_eq!(words("aa"), "see you at 5");

        // Quitting right after typing saves the words, and a long text stays whole.
        let long = "word ".repeat(10_000);
        set_words("dd", &long);
        assert_eq!(words("dd"), long);
        flush();
        assert_eq!(init(&dir, true)["dd"].words, long);
        clear("dd");

        // Sent: gone from disk too.
        clear("aa");
        wait_for(&saved, false);

        // With Save to history off nothing is written, and turning it off removes the file.
        set_words("cc", "hello");
        std::thread::sleep(QUIET + Duration::from_millis(300));
        wait_for(&saved, true);
        set_keep(false);
        wait_for(&saved, false);
        set_words("cc", "hello again");
        std::thread::sleep(QUIET + Duration::from_millis(300));
        assert!(!saved.exists());
        assert!(init(&dir, false).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
