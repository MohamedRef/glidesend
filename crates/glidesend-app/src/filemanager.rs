//! Sending from the file manager on Windows and Linux, as Finder's Share menu and Open With do on
//! a Mac: select files or folders, pick GlideSend in the menu, and they wait on the Devices page
//! for a device.
//!
//! The entries ([`offer`]) are written for this user only, once: one that was deleted does not
//! come back, and one that is there follows GlideSend when it moves.
//! - **Windows:** a shortcut in Explorer's Send to menu.
//! - **Linux:** a script for Files (Nautilus), Nemo and Caja (their Scripts menu), an entry in
//!   Thunar's Send To, and a service menu for Dolphin, for each of them that is installed.
//!
//! The file manager starts GlideSend with the paths. That start leaves them in the private folder
//! ([`leave`]) and wakes the GlideSend that runs, or reads them itself when it is the only one.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Paths left by a start that ended before anyone read them do not come up much later.
const FRESH: Duration = Duration::from_secs(120);

/// The files and folders this start was given, as whole paths. Switches (`--background`) and
/// what is not there are left out.
pub fn given(args: impl IntoIterator<Item = OsString>, here: &Path) -> Vec<PathBuf> {
    args.into_iter()
        .filter(|arg| !arg.is_empty() && !arg.as_encoded_bytes().starts_with(b"--"))
        .flat_map(|arg| match arg.to_str() {
            Some(uri) if uri.starts_with("file://") => crate::shortcut::file_uris(uri),
            _ => vec![PathBuf::from(arg)],
        })
        .map(|path| here.join(path))
        .filter(|path| path.exists())
        .collect()
}

fn folder(config_dir: &Path) -> PathBuf {
    config_dir.join("opened")
}

/// Keeps `paths` for the GlideSend that runs.
pub fn leave(config_dir: &Path, paths: &[PathBuf]) -> std::io::Result<()> {
    let dir = folder(config_dir);
    std::fs::create_dir_all(&dir)?;
    // No path has a NUL in it; a line break it may have.
    let mut bytes = Vec::new();
    for path in paths {
        if let Some(path) = path_bytes(path) {
            bytes.extend_from_slice(path);
            bytes.push(0);
        }
    }
    // Under its name only once whole, as the other GlideSend may be reading already.
    let name = uuid::Uuid::new_v4().to_string();
    let part = dir.join(format!("{name}.part"));
    std::fs::write(&part, bytes)?;
    std::fs::rename(&part, dir.join(name))
}

/// Takes the paths left by other starts, oldest first.
pub fn take(config_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder(config_dir)) else { return Vec::new() };
    let mut left: Vec<_> =
        entries.flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
    left.sort();
    let mut paths = Vec::new();
    for (written, file) in left {
        let fresh = written.elapsed().map_or(true, |age| age < FRESH);
        if file.extension().is_some_and(|e| e == "part") && fresh {
            continue;
        }
        let bytes = std::fs::read(&file).unwrap_or_default();
        let _ = std::fs::remove_file(&file);
        if fresh {
            paths.extend(bytes.split(|b| *b == 0).filter(|p| !p.is_empty()).filter_map(path_from));
        }
    }
    paths
}

#[cfg(unix)]
fn path_bytes(path: &Path) -> Option<&[u8]> {
    use std::os::unix::ffi::OsStrExt;
    Some(path.as_os_str().as_bytes())
}

#[cfg(unix)]
fn path_from(bytes: &[u8]) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    Some(PathBuf::from(std::ffi::OsStr::from_bytes(bytes)))
}

#[cfg(not(unix))]
fn path_bytes(path: &Path) -> Option<&[u8]> {
    path.to_str().map(str::as_bytes)
}

#[cfg(not(unix))]
fn path_from(bytes: &[u8]) -> Option<PathBuf> {
    std::str::from_utf8(bytes).ok().map(PathBuf::from)
}

/// Whether an entry is to be written now: the first time, or when it is there but names another
/// copy of GlideSend. `kept` is the program it was last written for.
fn due(kept: Option<&str>, program: &str, there: bool) -> bool {
    match kept {
        None => true,
        Some(kept) => there && kept != program,
    }
}

/// Puts GlideSend in the menus of this user's file managers. Release builds only: a build being
/// worked on leaves the menus alone.
pub fn offer(config_dir: PathBuf) {
    if cfg!(debug_assertions) {
        return;
    }
    let _ = std::thread::Builder::new().name("file-managers".into()).spawn(move || {
        let Ok(program) = crate::background::program() else { return };
        for entry in entries(&program) {
            let key = format!("menu_{}", entry.name);
            let now = program.to_string_lossy();
            if !due(crate::platform::load_pref(&config_dir, &key).as_deref(), &now, entry.path.exists()) {
                continue;
            }
            match entry.write(&program) {
                Ok(()) => {
                    tracing::info!("in the menu of {}", entry.name);
                    crate::platform::save_pref(&config_dir, &key, &now);
                }
                Err(e) => tracing::warn!("not in the menu of {}: {e}", entry.name),
            }
        }
    });
}

/// GlideSend in one file manager's menu.
struct Entry {
    name: &'static str,
    path: PathBuf,
    /// The file; `None` for a Windows shortcut, which Windows writes.
    #[cfg_attr(windows, allow(dead_code))]
    text: Option<String>,
}

#[cfg(windows)]
fn entries(_program: &Path) -> Vec<Entry> {
    dirs::config_dir()
        .map(|roaming| roaming.join(r"Microsoft\Windows\SendTo"))
        .filter(|dir| dir.is_dir())
        .map(|dir| Entry { name: "explorer", path: dir.join("GlideSend.lnk"), text: None })
        .into_iter()
        .collect()
}

#[cfg(windows)]
impl Entry {
    fn write(&self, program: &Path) -> std::io::Result<()> {
        write_shortcut(&self.path, program).map_err(std::io::Error::other)
    }
}

/// Writes a Windows shortcut (`.lnk`) to `program`.
#[cfg(windows)]
fn write_shortcut(lnk: &Path, program: &Path) -> windows::core::Result<()> {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    // SAFETY: COM is set up for this thread before it is used, and every string outlives its call.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(program))?;
        if let Some(dir) = program.parent() {
            link.SetWorkingDirectory(&HSTRING::from(dir))?;
        }
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(lnk), true)
    }
}

#[cfg(target_os = "linux")]
fn entries(program: &Path) -> Vec<Entry> {
    let (Some(data), Some(config)) = (dirs::data_dir(), dirs::config_dir()) else { return Vec::new() };
    let installed = |program: &str| {
        std::env::var_os("PATH")
            .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(program).is_file()))
    };
    let icon = crate::platform::app_icon_file().map(|p| p.display().to_string()).unwrap_or_default();
    all_entries(&data, &config, program, &icon).into_iter().filter(|e| installed(e.name)).collect()
}

/// The entries for every file manager known here, each named by its program.
#[cfg(target_os = "linux")]
fn all_entries(data: &Path, config: &Path, program: &Path, icon: &str) -> Vec<Entry> {
    // Files, Nemo and Caja run a script with the names of what is selected, in their folder.
    let script = format!(
        "#!/bin/sh\n# Sends the selected files and folders with GlideSend.\nexec '{}' \"$@\"\n",
        program.to_string_lossy().replace('\'', r"'\''")
    );
    let exec = format!("{} %F", crate::background::desktop_exec(program));
    let send_to = format!("[Desktop Entry]\nType=Application\nName=GlideSend\nIcon={icon}\nExec={exec}\n");
    let service_menu = format!(
        "[Desktop Entry]\nType=Service\nX-KDE-ServiceTypes=KonqPopupMenu/Plugin\n\
         MimeType=application/octet-stream;inode/directory;\nActions=send;\nX-KDE-Priority=TopLevel\n\n\
         [Desktop Action send]\nName=GlideSend\nIcon={icon}\nExec={exec}\n"
    );
    [
        ("nautilus", data.join("nautilus/scripts/GlideSend"), script.clone()),
        ("nemo", data.join("nemo/scripts/GlideSend"), script.clone()),
        ("caja", config.join("caja/scripts/GlideSend"), script),
        ("thunar", data.join("Thunar/sendto/glidesend.desktop"), send_to),
        ("dolphin", data.join("kio/servicemenus/glidesend.desktop"), service_menu),
    ]
    .into_iter()
    .map(|(name, path, text)| Entry { name, path, text: Some(text) })
    .collect()
}

#[cfg(target_os = "linux")]
impl Entry {
    fn write(&self, _program: &Path) -> std::io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&self.path, self.text.as_deref().unwrap_or_default())?;
        // Scripts are run, and Plasma takes a user's service menu only when it may be.
        std::fs::set_permissions(&self.path, std::fs::Permissions::from_mode(0o755))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("glidesend-menu-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn paths_come_from_the_arguments_whole_and_only_where_they_are() {
        let dir = temp();
        std::fs::write(dir.join("a b.txt"), "x").unwrap();
        std::fs::create_dir(dir.join("Trip")).unwrap();
        let args = ["--background", "a b.txt", "Trip", "gone.txt", ""].map(OsString::from);
        assert_eq!(given(args, &dir), [dir.join("a b.txt"), dir.join("Trip")]);
        #[cfg(unix)]
        {
            let uri = format!("file://{}/a%20b.txt", dir.display());
            assert_eq!(given([OsString::from(uri)], Path::new("/")), [dir.join("a b.txt")]);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn paths_left_by_another_start_are_taken_once() {
        let dir = temp();
        assert!(take(&dir).is_empty());
        let paths = vec![PathBuf::from("/صور/a\nb.jpg"), PathBuf::from("/c d")];
        leave(&dir, &paths).unwrap();
        // One still being written waits.
        std::fs::write(folder(&dir).join("x.part"), "/half").unwrap();
        assert_eq!(take(&dir), paths);
        assert!(take(&dir).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_entry_that_was_deleted_stays_away() {
        assert!(due(None, "/new", false), "the first time");
        assert!(!due(Some("/new"), "/new", true));
        assert!(!due(Some("/old"), "/new", false), "deleted");
        assert!(due(Some("/old"), "/new", true), "GlideSend moved");
    }

    /// Each entry starts the program with the paths as they are, whatever is in its own path.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_entries_start_glidesend_with_what_is_selected() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp();
        let program = dir.join("it's $here 100%/glide send");
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        std::fs::write(&program, "#!/bin/sh\nprintf '%s|' \"$@\"\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let entries = all_entries(&dir.join("data"), &dir.join("config"), &program, "/icon.png");
        assert_eq!(entries.len(), 5);
        for entry in &entries {
            entry.write(&program).unwrap();
            assert_ne!(std::fs::metadata(&entry.path).unwrap().permissions().mode() & 0o111, 0);
        }
        let out = std::process::Command::new(&entries[0].path).args(["a b", "$c"]).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "a b|$c|");
        let thunar = std::fs::read_to_string(&entries[3].path).unwrap();
        assert!(thunar.contains(r#"it's \\$here 100%%/glide send" %F"#), "{thunar}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn windows_writes_the_shortcut() {
        let dir = temp();
        let lnk = dir.join("GlideSend.lnk");
        write_shortcut(&lnk, &std::env::current_exe().unwrap()).unwrap();
        // The header size every shell link begins with.
        assert_eq!(std::fs::read(&lnk).unwrap()[..4], [0x4c, 0, 0, 0]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
