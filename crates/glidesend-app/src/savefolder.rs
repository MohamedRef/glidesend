//! Settings → Receive → Save to: the folder received files go to (LocalSend's "Destination").
//!
//! By default that is the Downloads folder (Download/GlideSend on Android). The user can pick
//! another one: on a computer through the system folder dialog, written by path; on Android
//! through the system folder picker, which hands GlideSend lasting access to the folder's
//! document tree, written through its provider ([`Documents`], with `SaveFolder.kt`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use glidesend_core::sanitize::{sanitize_file_name, sanitize_relative_path};
use glidesend_core::{DocumentFolder, FileDto, Folder, KnownCopy};

use crate::platform::{load_pref, save_pref};

/// A folder the user picked to save into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picked {
    pub dir: PathBuf,
    /// Android: the document tree GlideSend may write to, which `dir` stands for.
    pub tree: Option<String>,
}

const PREF: &str = "save_folder";

/// The folder picked earlier, as Settings saved it.
pub fn load(config_dir: &Path) -> Option<Picked> {
    let saved = load_pref(config_dir, PREF)?;
    let (dir, tree) = saved.split_once('\t').unwrap_or((saved.as_str(), ""));
    (!dir.is_empty())
        .then(|| Picked { dir: PathBuf::from(dir), tree: (!tree.is_empty()).then(|| tree.to_string()) })
}

/// Saves the picked folder; `None` goes back to the default.
pub fn store(config_dir: &Path, picked: Option<&Picked>) {
    let value = picked
        .map(|p| format!("{}\t{}", p.dir.to_string_lossy(), p.tree.as_deref().unwrap_or("")))
        .unwrap_or_default();
    save_pref(config_dir, PREF, &value);
}

/// Opens a received file for reading: through the picked folder it was saved in when that is a
/// document tree (Android lets an app read those only through it), else by path.
pub fn open_saved(path: &Path, folders: &[Picked]) -> std::io::Result<std::fs::File> {
    let tree = folders.iter().find(|f| f.tree.is_some() && path.starts_with(&f.dir));
    match tree {
        Some(picked) => folder(&picked.dir, picked.tree.as_deref()).open(path),
        None => std::fs::File::open(path),
    }
}

/// Where files go: `dir`, through the document tree `tree` when there is one.
pub fn folder(dir: &Path, tree: Option<&str>) -> Folder {
    Folder { dir: dir.to_path_buf(), documents: documents(tree) }
}

/// The provider for an Android document tree; `None` (write by path) for no tree.
pub fn documents(tree: Option<&str>) -> Option<Arc<dyn DocumentFolder>> {
    let tree = tree?;
    #[cfg(target_os = "android")]
    {
        Some(Arc::new(Documents { tree: tree.to_string() }))
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = tree;
        None
    }
}

/// Whether GlideSend can still save into `picked`: the folder is there and, on Android, the
/// user has not taken the access back.
pub fn usable(picked: &Picked) -> bool {
    #[cfg(target_os = "android")]
    if let Some(tree) = &picked.tree {
        return crate::platform::call_activity_strings("glideSendSaveFolderUsable", &[tree]).as_deref()
            == Some("yes");
    }
    picked.dir.is_dir()
}

/// Whether a file can be made in `picked`: a folder can be there and take none (a card with its
/// lock on, a folder of another user).
pub fn takes_files(picked: &Picked) -> bool {
    if picked.tree.is_some() {
        return usable(picked);
    }
    let probe = picked.dir.join(format!(".glidesend-{}", uuid::Uuid::new_v4()));
    let made = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(probe);
    made
}

/// What is said while `picked` cannot be used and files go to `here`.
pub fn away_text(picked: &Picked, here: &Path, lang: crate::state::UiLang) -> String {
    lang.format(
        "main.cant_save_to_gone_right_now",
        &[("gone", picked.dir.display().to_string()), ("here", here.display().to_string())],
    )
}

/// The most folders picked before whose access is kept; Android keeps only a limited number.
const EARLIER_KEPT: usize = 20;

const EARLIER_PREF: &str = "earlier_save_folders";

/// Notes an Android folder files are about to be saved in, so that those files can still be opened
/// once another folder is picked.
pub fn note_used(config_dir: &Path, picked: &Picked) {
    let Some(tree) = &picked.tree else { return };
    let mut list = earlier(config_dir);
    list.retain(|p| p.tree.as_ref() != Some(tree));
    list.insert(0, picked.clone());
    store_earlier(config_dir, &list);
}

fn earlier(config_dir: &Path) -> Vec<Picked> {
    let list: Vec<(String, String)> = load_pref(config_dir, EARLIER_PREF)
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default();
    list.into_iter().map(|(dir, tree)| Picked { dir: dir.into(), tree: Some(tree) }).collect()
}

fn store_earlier(config_dir: &Path, list: &[Picked]) {
    let list: Vec<(String, &str)> = list
        .iter()
        .filter_map(|p| Some((p.dir.to_string_lossy().into_owned(), p.tree.as_deref()?)))
        .collect();
    save_pref(config_dir, EARLIER_PREF, &serde_json::to_string(&list).unwrap_or_default());
}

/// Keeps the access to the folder files are saved in now and to those picked before that still hold
/// files of the chats, and gives back the rest. Done at start, while nothing is being received
/// into them: a folder changed in Settings may still be finishing a transfer.
pub fn keep_needed(st: &mut crate::state::AppState) {
    let now = load(&st.config_dir);
    let mut needed = earlier(&st.config_dir);
    needed.retain(|p| {
        let holds =
            |f: &crate::state::TransferFile| f.saved_path.as_ref().is_some_and(|at| at.starts_with(&p.dir));
        st.transfers.iter().any(|t| t.files.iter().any(holds)) || st.device_folders.values().any(|f| f == p)
    });
    needed.truncate(EARLIER_KEPT);
    #[cfg(target_os = "android")]
    {
        let trees: Vec<&str> = needed
            .iter()
            .chain(&now)
            .chain(st.device_folders.values())
            .filter_map(|p| p.tree.as_deref())
            .collect();
        let _ = crate::platform::call_activity_strings("keepOnlyGlideSendSaveFolders", &[&trees.join("\n")]);
    }
    // The one in use is noted too: files may be left in it when another is picked.
    if let Some(now) = now.filter(|p| p.tree.is_some() && !needed.contains(p)) {
        needed.insert(0, now);
    }
    if needed != earlier(&st.config_dir) {
        store_earlier(&st.config_dir, &needed);
    }
    st.earlier_folders = needed;
}

/// Which of `files` are on this device already, by id, and where: under its own name in
/// `folder`, or received before (`known`). Told by name and size, and one changed at the
/// sender since the one here was saved does not count, nor does an empty one.
pub fn here_already(files: &[FileDto], folder: &Folder, known: Vec<KnownCopy>) -> HashMap<String, PathBuf> {
    let known: HashMap<(String, u64), KnownCopy> =
        known.into_iter().map(|copy| ((sanitize_file_name(&copy.name), copy.size), copy)).collect();
    // A file written by the sender's clock and one by this drive's can be this far apart.
    const SLACK: Duration = Duration::from_secs(2);
    let mut here = HashMap::new();
    for file in files.iter().filter(|f| f.size > 0) {
        let same = |at: &Folder, path: &Path| {
            let Ok(meta) = at.open(path).and_then(|found| found.metadata()) else {
                return false;
            };
            let newer_there = match (file.last_changed(), meta.modified()) {
                (Some(there), Ok(here)) => there > here + SLACK,
                _ => false,
            };
            meta.is_file() && meta.len() == file.size && !newer_there
        };
        let taken = folder.dir.join(sanitize_relative_path(&file.file_name));
        if same(folder, &taken) {
            here.insert(file.id.clone(), taken);
        } else if let Some(copy) = known.get(&(sanitize_file_name(&file.file_name), file.size)) {
            if same(&copy.folder, &copy.path) {
                here.insert(file.id.clone(), copy.path.clone());
            }
        }
    }
    here
}

/// What the folder picker gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    Folder(Picked),
    /// Closed without a pick.
    Nothing,
    /// A place GlideSend cannot save to (on Android, one outside the device's storage, such as
    /// a cloud drive).
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    Unsupported,
}

/// Opens the system's folder picker and waits for the user.
pub async fn pick() -> Pick {
    #[cfg(target_os = "android")]
    {
        use crate::platform::{call_activity_strings, call_activity_void_method};
        call_activity_void_method("pickGlideSendSaveFolder");
        // Picking a folder can take a while; after ten minutes it counts as closed.
        for _ in 0..6000 {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            let answer = call_activity_strings("glideSendSaveFolderAnswer", &[]).unwrap_or_default();
            match answer.split('\t').collect::<Vec<_>>().as_slice() {
                ["asking"] => {}
                ["picked", tree, dir] => {
                    return Pick::Folder(Picked { dir: PathBuf::from(dir), tree: Some(tree.to_string()) })
                }
                ["unsupported"] => return Pick::Unsupported,
                _ => return Pick::Nothing,
            }
        }
        Pick::Nothing
    }
    #[cfg(not(target_os = "android"))]
    {
        #[cfg(debug_assertions)]
        if let Some(answer) = crate::devpage::picked_folder() {
            return match answer {
                Some(dir) => Pick::Folder(Picked { dir, tree: None }),
                None => Pick::Nothing,
            };
        }
        match rfd::AsyncFileDialog::new().pick_folder().await {
            Some(handle) => Pick::Folder(Picked { dir: handle.path().to_path_buf(), tree: None }),
            None => Pick::Nothing,
        }
    }
}

/// An Android document tree, reached through `SaveFolder.kt`. Every call answers with a
/// string, "" when it failed.
#[cfg(target_os = "android")]
#[derive(Debug)]
struct Documents {
    tree: String,
}

#[cfg(target_os = "android")]
impl Documents {
    fn call(&self, method: &str, paths: &[&Path], what: &str) -> std::io::Result<String> {
        let paths: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        let mut args: Vec<&str> = vec![&self.tree];
        args.extend(paths.iter().map(String::as_str));
        match crate::platform::call_activity_strings(method, &args) {
            Some(answer) if !answer.is_empty() => Ok(answer),
            _ => Err(std::io::Error::other(format!("could not {what} in the save folder"))),
        }
    }
}

#[cfg(target_os = "android")]
impl DocumentFolder for Documents {
    fn create(&self, path: &Path) -> std::io::Result<std::fs::File> {
        use std::os::fd::FromRawFd;
        let fd: i32 = self
            .call("glideSendDocCreate", &[path], "make a file")?
            .parse()
            .map_err(|_| std::io::Error::other("the save folder gave no file"))?;
        if fd < 0 {
            return Err(std::io::Error::other("the save folder gave no file"));
        }
        // SAFETY: SaveFolder.kt detached this descriptor for us (`detachFd`); nothing else owns it.
        Ok(unsafe { std::fs::File::from_raw_fd(fd) })
    }

    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<PathBuf> {
        self.call("glideSendDocRename", &[from, to], "name a file").map(PathBuf::from)
    }

    fn remove(&self, path: &Path) -> std::io::Result<()> {
        self.call("glideSendDocRemove", &[path], "delete a file").map(|_| ())
    }

    fn open(&self, path: &Path) -> std::io::Result<std::fs::File> {
        use std::os::fd::FromRawFd;
        let fd: i32 = self
            .call("glideSendDocOpen", &[path], "open a file")?
            .parse()
            .map_err(|_| std::io::Error::other("the save folder gave no file"))?;
        if fd < 0 {
            return Err(std::io::Error::other("the save folder gave no file"));
        }
        // SAFETY: SaveFolder.kt detached this descriptor for us (`detachFd`); nothing else owns it.
        Ok(unsafe { std::fs::File::from_raw_fd(fd) })
    }

    fn set_modified(&self, path: &Path, changed: std::time::SystemTime) -> std::io::Result<()> {
        self.open(path)?.set_modified(changed)
    }

    fn files(&self) -> std::io::Result<Vec<(PathBuf, std::time::SystemTime)>> {
        let listed = self.call("glideSendDocList", &[], "list the files")?;
        Ok(listed
            .lines()
            .filter_map(|line| {
                let (ms, path) = line.split_once('\t')?;
                let changed = std::time::UNIX_EPOCH + std::time::Duration::from_millis(ms.parse().ok()?);
                Some((PathBuf::from(path), changed))
            })
            .collect())
    }

    fn place(&self) -> Option<String> {
        Some(self.tree.clone())
    }

    fn free_space(&self) -> Option<u64> {
        self.call("glideSendDocFree", &[], "measure the free space").ok()?.parse().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picked_folder_is_kept_and_cleared() {
        let dir = std::env::temp_dir().join(format!("ss_savefolder_{}", uuid::Uuid::new_v4()));
        assert_eq!(load(&dir), None);

        let on_disk = Picked { dir: "/Users/me/Movies/From phone".into(), tree: None };
        store(&dir, Some(&on_disk));
        assert_eq!(load(&dir), Some(on_disk));

        let tree = "content://com.android.externalstorage.documents/tree/primary%3AMovies%2FFrom%20phone";
        let android = Picked { dir: "/storage/emulated/0/Movies/From phone".into(), tree: Some(tree.into()) };
        store(&dir, Some(&android));
        assert_eq!(load(&dir), Some(android));

        store(&dir, None);
        assert_eq!(load(&dir), None);
    }

    #[test]
    fn a_folder_that_is_gone_takes_no_files() {
        let dir = std::env::temp_dir().join(format!("ss_savefolder_{}", uuid::Uuid::new_v4()));
        let picked = Picked { dir: dir.clone(), tree: None };
        assert!(!takes_files(&picked));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(takes_files(&picked));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "the try left a file");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_a_tree_is_written_through_a_provider() {
        assert!(folder(Path::new("/tmp/x"), None).documents.is_none());
        // Off Android there is no provider to reach; the path is used.
        if !cfg!(target_os = "android") {
            assert!(folder(Path::new("/tmp/x"), Some("content://t")).documents.is_none());
        }
    }

    /// A file with the same name and size counts as here, under its own name in the folder or where
    /// it was received before; one of another size, one the sender changed since, and one that is
    /// gone do not.
    #[test]
    fn what_is_here_is_told_by_name_size_and_date() {
        let dir = std::env::temp_dir().join(format!("ss_here_{}", uuid::Uuid::new_v4()));
        let (into, gallery) = (dir.join("into"), dir.join("gallery"));
        std::fs::create_dir_all(into.join("Trip")).unwrap();
        std::fs::create_dir_all(&gallery).unwrap();
        for (at, bytes) in [
            (into.join("Trip/a.jpg"), "1234"),
            (into.join("edited.txt"), "1234"),
            (into.join("grown.txt"), "1234"),
            (gallery.join("b (1).jpg"), "12345"),
        ] {
            std::fs::write(at, bytes).unwrap();
        }
        let hour = Duration::from_secs(3600);
        let ms =
            |at: std::time::SystemTime| at.duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
        let now = std::time::SystemTime::now();
        let old = std::fs::OpenOptions::new().write(true).open(into.join("edited.txt")).unwrap();
        old.set_modified(now - hour).unwrap();
        let file = |id: &str, name: &str, size: u64, modified: Option<u64>| FileDto {
            id: id.into(),
            file_name: name.into(),
            size,
            file_type: "application/octet-stream".into(),
            sha256: None,
            preview: None,
            modified,
            metadata: None,
        };
        let known = |name: &str, at: PathBuf| KnownCopy {
            name: name.into(),
            size: 5,
            folder: Folder::on_disk(at.parent().unwrap()),
            path: at,
        };
        let here = here_already(
            &[
                file("a", "Trip/a.jpg", 4, Some(ms(now - hour))),
                file("edited", "edited.txt", 4, Some(ms(now - hour / 2))),
                file("grown", "grown.txt", 9, None),
                file("b", "Camera/b.jpg", 5, None),
                file("gone", "gone.jpg", 5, None),
                file("new", "new.jpg", 5, None),
            ],
            &Folder::on_disk(&into),
            vec![known("b.jpg", gallery.join("b (1).jpg")), known("gone.jpg", gallery.join("gone.jpg"))],
        );
        let wanted =
            [("a".to_string(), into.join("Trip/a.jpg")), ("b".to_string(), gallery.join("b (1).jpg"))];
        assert_eq!(here, HashMap::from(wanted));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
