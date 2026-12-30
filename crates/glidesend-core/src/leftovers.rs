//! Temp files of runs that ended in the middle of a transfer.
//!
//! What a run was receiving lives in its memory, so nobody finishes its temp files once it is
//! gone. Each run has an id, which is in the name of every temp file it makes, and a note in the
//! config folder: a file named by that id, listing the folders it received into, which the run
//! keeps locked for as long as it lives. A note that can be locked is a dead run's, and only
//! files with that run's id go: never one of a run still alive (a second app, the
//! command line), of another computer saving to the same network folder, or anything else.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use crate::folder::Folder;

/// Opens a folder noted earlier: its path, and its [`crate::DocumentFolder::place`].
pub type OpenFolder = fn(&Path, Option<&str>) -> Folder;

/// Notes of dead runs whose folders cannot be reached (a drive left unplugged) go after this.
const FORGET_AFTER: Duration = Duration::from_secs(60 * 24 * 60 * 60);

static THIS_RUN: OnceLock<Run> = OnceLock::new();

/// Gives this run its id. Call it once, before anything is received. When the note cannot be
/// written or locked, temp files go without an id, and only their age tells them later.
pub fn start(config_dir: &Path, open: OpenFolder) {
    if THIS_RUN.get().is_some() {
        return;
    }
    match Run::begin(&config_dir.join("runs"), open) {
        Ok(run) => drop(THIS_RUN.set(run)),
        Err(err) => tracing::warn!("this run's temp files cannot be told apart later: {err}"),
    }
}

/// Deletes what dead runs left in every folder they received into. It reads those folders:
/// not for a thread that draws.
pub fn sweep() {
    let Some(run) = THIS_RUN.get() else { return };
    let swept = run.sweep_dead();
    if swept > 0 {
        tracing::info!("deleted {swept} temp file(s) left by an earlier run");
    }
}

/// This run ends: deletes its unfinished files, waiting `most` at the longest. What is left then
/// goes at the next start.
pub fn finish(most: Duration) {
    if THIS_RUN.get().is_none() {
        return;
    }
    let (done, wait) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        if let Some(run) = THIS_RUN.get() {
            run.finish();
        }
        let _ = done.send(());
    });
    let _ = wait.recv_timeout(most);
}

/// The id for the names of this run's temp files.
pub(crate) fn run_id() -> Option<&'static str> {
    THIS_RUN.get().map(|run| run.id.as_str())
}

/// Notes that this run receives into `folder`. Call it before the first file is made there.
pub(crate) fn receiving_into(folder: &Folder) {
    if let Some(run) = THIS_RUN.get() {
        if let Err(err) = run.note(folder) {
            tracing::warn!("the folder files go to was not noted: {err}");
        }
    }
}

struct Run {
    id: String,
    notes: PathBuf,
    open: OpenFolder,
    /// This run's note, locked, and the folders in it.
    note: Mutex<(File, Vec<String>)>,
}

impl Run {
    fn begin(notes: &Path, open: OpenFolder) -> io::Result<Self> {
        std::fs::create_dir_all(notes)?;
        let id = uuid::Uuid::new_v4().simple().to_string()[..12].to_string();
        let note = lock(&notes.join(&id), true)?;
        Ok(Self { id, notes: notes.to_path_buf(), open, note: Mutex::new((note, Vec::new())) })
    }

    fn note(&self, folder: &Folder) -> io::Result<()> {
        let place = folder.documents.as_ref().map(|d| d.place());
        // From wherever a later run is started.
        let dir = if place.is_none() { std::path::absolute(&folder.dir)? } else { folder.dir.clone() };
        let (Some(dir), false) = (dir.to_str(), matches!(place, Some(None))) else {
            return Ok(()); // could not be opened again
        };
        let line = format!("{dir}\t{}", place.flatten().unwrap_or_default());
        if line.contains('\n') {
            return Ok(());
        }
        let mut note = self.note.lock().unwrap_or_else(|p| p.into_inner());
        if !note.1.contains(&line) {
            note.0.write_all(format!("{line}\n").as_bytes())?;
            note.1.push(line);
        }
        Ok(())
    }

    fn sweep_dead(&self) -> usize {
        let mut deleted = 0;
        for entry in std::fs::read_dir(&self.notes).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let Some(id) = name.to_str().filter(|id| is_run_id(id) && *id != self.id) else {
                continue;
            };
            // Locked: that run is alive.
            let Ok(mut note) = lock(&entry.path(), false) else {
                continue;
            };
            let mut folders = String::new();
            if note.read_to_string(&mut folders).is_err() {
                continue;
            }
            let old = entry
                .metadata()
                .and_then(|m| m.modified())
                .is_ok_and(|at| at.elapsed().is_ok_and(|age| age >= FORGET_AFTER));
            let (count, all) = delete_files_of(id, folders.lines(), self.open);
            deleted += count;
            if all || old {
                // Windows deletes no file that is open.
                drop(note);
                let _ = std::fs::remove_file(entry.path());
            }
        }
        deleted
    }

    fn finish(&self) {
        let mut note = self.note.lock().unwrap_or_else(|p| p.into_inner());
        let (_, all) = delete_files_of(&self.id, note.1.iter().map(String::as_str), self.open);
        if all {
            // Emptied, as Windows deletes no open file: the next start does that.
            let _ = note.0.set_len(0).and_then(|()| note.0.seek(SeekFrom::Start(0)));
            note.1.clear();
        }
    }
}

/// Deletes the temp files of the run `id` in the noted `folders`. Returns how many, and whether
/// every folder could be read.
fn delete_files_of<'a>(id: &str, folders: impl Iterator<Item = &'a str>, open: OpenFolder) -> (usize, bool) {
    let (mut deleted, mut all) = (0, true);
    for line in folders {
        let (dir, place) = line.split_once('\t').unwrap_or((line, ""));
        let folder = open(Path::new(dir), Some(place).filter(|p| !p.is_empty()));
        let Ok(files) = folder.files() else {
            all = false;
            continue;
        };
        for (path, _) in files {
            if path.file_name().and_then(|n| n.to_str()).and_then(run_of) == Some(id) {
                folder.remove(&path);
                deleted += 1;
            }
        }
    }
    (deleted, all)
}

fn is_run_id(id: &str) -> bool {
    id.len() == 12 && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// What a temp file name holds before its ending, less the unique part; `None` for any other
/// name (see [`temp_name`]).
fn known(name: &str) -> Option<&str> {
    let rest = name.strip_prefix('.')?.strip_suffix(ENDING)?;
    let (rest, unique) = rest.rsplit_once('.')?;
    (unique.len() == 36 && uuid::Uuid::try_parse(unique).is_ok()).then_some(rest)
}

const ENDING: &str = ".glidesend.part";

/// A new temp file name for `leaf`: `.{leaf}.{run id}.{uuid}.glidesend.part`. Runs without an id,
/// and versions up to 1.8, leave it out.
pub(crate) fn temp_name(leaf: &str) -> String {
    let run = run_id().map(|id| format!(".{id}")).unwrap_or_default();
    format!(".{leaf}{run}.{}{ENDING}", uuid::Uuid::new_v4())
}

/// Whether `name` is a temp file's, of any run.
pub(crate) fn is_temp_name(name: &str) -> bool {
    known(name).is_some()
}

/// The run that made the temp file `name`.
fn run_of(name: &str) -> Option<&str> {
    known(name)?.rsplit_once('.').map(|(_, id)| id).filter(|id| is_run_id(id))
}

/// Opens the note at `path` and locks it until it is closed, which the system does for a run
/// that dies. Fails when another run holds it.
#[cfg(unix)]
fn lock(path: &Path, new: bool) -> io::Result<File> {
    use std::os::fd::AsRawFd;
    let file = std::fs::OpenOptions::new().read(true).write(true).create_new(new).open(path)?;
    // SAFETY: the descriptor is open.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // Another run may have taken a new note for a dead run's before it was locked.
    if new && !path.exists() {
        return Err(io::ErrorKind::NotFound.into());
    }
    Ok(file)
}

#[cfg(windows)]
fn lock(path: &Path, new: bool) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    // Shared with nobody: it opens for no one else.
    std::fs::OpenOptions::new().read(true).write(true).create_new(new).share_mode(0).open(path)
}

#[cfg(not(any(unix, windows)))]
fn lock(_path: &Path, _new: bool) -> io::Result<File> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on_disk(dir: &Path, _place: Option<&str>) -> Folder {
        Folder::on_disk(dir)
    }

    /// A temp file as the run `id` makes them.
    fn part(dir: &Path, id: &str) -> PathBuf {
        let path = dir.join(format!(".film.mp4.{id}.{}{ENDING}", uuid::Uuid::new_v4()));
        std::fs::write(&path, b"half").unwrap();
        path
    }

    #[test]
    fn only_a_dead_runs_files_go_in_every_folder_it_used() {
        let base = std::env::temp_dir().join(format!("ss_runs_{}", uuid::Uuid::new_v4()));
        let (usual, picked, unplugged) = (base.join("usual"), base.join("picked"), base.join("usb"));
        for dir in [&usual, &picked, &unplugged] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let notes = base.join("runs");
        let begin = || Run::begin(&notes, on_disk).unwrap();
        let (dead, alive, me) = (begin(), begin(), begin());
        for run in [&dead, &alive] {
            for dir in [&usual, &picked, &unplugged, &usual] {
                run.note(&Folder::on_disk(dir)).unwrap();
            }
        }
        let of_dead = [part(&usual, &dead.id), part(&picked, &dead.id)];
        let on_usb = part(&unplugged, &dead.id);
        let stays = [
            part(&usual, &alive.id),
            part(&usual, &me.id),
            part(&usual, "0123456789ab"), // of another computer
            usual.join(format!(".old.mp4.{}{ENDING}", uuid::Uuid::new_v4())),
            usual.join(format!("film.{}.part", dead.id)),
            usual.join(format!(".film.{}.glidesend.part", dead.id)),
        ];
        for path in &stays[3..] {
            std::fs::write(path, b"mine").unwrap();
        }
        let away = base.join("away");
        std::fs::rename(&unplugged, &away).unwrap();

        // Locks go with the run, as when its process dies.
        let dead_note = notes.join(&dead.id);
        drop(dead);
        assert_eq!(me.sweep_dead(), 2);
        assert!(of_dead.iter().all(|p| !p.exists()));
        assert!(stays.iter().all(|p| p.exists()), "{stays:?}");
        assert!(dead_note.exists(), "forgotten with a folder still to be swept");

        std::fs::rename(&away, &unplugged).unwrap();
        assert_eq!(me.sweep_dead(), 1);
        assert!(!on_usb.exists() && !dead_note.exists());

        // An orderly end deletes what is unfinished at once, and nothing of the others.
        alive.finish();
        assert!(!stays[0].exists());
        assert!(stays[1..].iter().all(|p| p.exists()));
        // Windows deletes no file that is open.
        drop((alive, me));
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn temp_names_say_which_run_made_them() {
        let unique = uuid::Uuid::new_v4();
        assert_eq!(run_of(&format!(".a.b.mp4.0123456789ab.{unique}{ENDING}")), Some("0123456789ab"));
        assert_eq!(run_of(&format!(".a.b.mp4.{unique}{ENDING}")), None);
        assert!(is_temp_name(&format!(".a.b.mp4.{unique}{ENDING}")));
        for other in [format!("a.{unique}{ENDING}"), format!(".a.{unique}.part"), format!(".notes{ENDING}")] {
            assert!(!is_temp_name(&other), "{other}");
        }
    }
}
