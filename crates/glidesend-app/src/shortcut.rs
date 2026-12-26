//! Settings → Send → Send shortcut (computers, off by default): a key pressed anywhere,
//! [`KEY`], sends what was copied last to the device picked there: copied files and folders, a
//! copied picture (a screenshot taken to the clipboard), or copied text.
//!
//! The key is held only while a device is picked ([`SendShortcut`] is on the page only then).
//! It works on Windows, macOS and Linux on X11; Wayland lets no app take a key for the whole
//! desktop, so there it is not registered (the system's own shortcut settings can run
//! `glidesend` instead, which only brings the window forward).
//!
//! What was copied, by platform:
//! - **Windows:** files and pictures through PowerShell's clipboard, text directly.
//! - **macOS:** files and pictures through `osascript`, text through `pbpaste`.
//! - **Linux:** `wl-paste` or `xclip` (`text/uri-list`, then pictures, then text).

use std::path::PathBuf;

use dioxus::prelude::*;
use glidesend_core::model::{FileSource, QueuedFile};

use crate::state::AppState;

/// The key, as the system's hotkey service reads it: Ctrl+Alt+G, or ⌥⌘G on a Mac. On Windows
/// Ctrl+Alt is AltGr, which types a letter or a bracket with G on several keyboards, so Shift is
/// part of it there.
pub const KEY: &str = if cfg!(windows) { "CmdOrCtrl+Alt+Shift+KeyG" } else { "CmdOrCtrl+Alt+KeyG" };

/// [`KEY`] as people read it on this platform.
pub fn label() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌥⌘G"
    } else if cfg!(windows) {
        "Ctrl+Alt+Shift+G"
    } else {
        "Ctrl+Alt+G"
    }
}

/// Whether this platform can take a key for the whole desktop (not Android, not Wayland).
pub fn available() -> bool {
    if cfg!(any(target_os = "android", target_os = "ios")) {
        return false;
    }
    if cfg!(target_os = "linux") {
        // An X11 key grab under Wayland only fires while a window of an X11 app has the focus.
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some()
            || std::env::var("XDG_SESSION_TYPE").is_ok_and(|s| s.eq_ignore_ascii_case("wayland"));
        return !wayland;
    }
    true
}

/// What was copied last.
#[derive(Debug, PartialEq)]
pub enum Copied {
    Files(Vec<PathBuf>),
    Picture(Vec<u8>, String),
    Text(String),
    Nothing,
}

/// Holds [`KEY`] while it is on the page, and sends what was copied to `peer` each time it is
/// pressed.
#[cfg(feature = "desktop")]
#[component]
pub fn SendShortcut(app_state: Signal<AppState>, peer: String) -> Element {
    let held = dioxus::desktop::use_global_shortcut(KEY, move |state| {
        if state == dioxus::desktop::HotKeyState::Pressed {
            let peer = peer.clone();
            spawn(async move { send_copied(app_state, peer).await });
        }
    });
    if let Err(e) = &held {
        tracing::warn!("send shortcut {KEY} not taken: {e:?}");
    }
    rsx! {}
}

/// What was copied last, as files to send: copied files and folders, a picture (kept with the
/// pasted ones, see paste.rs) or a text. Empty when there is nothing to send.
pub async fn copied_items(app_state: Signal<AppState>) -> Vec<QueuedFile> {
    match tokio::task::spawn_blocking(read_copied).await.unwrap_or(Copied::Nothing) {
        Copied::Files(paths) => crate::platform::queue_dropped(paths).await,
        Copied::Picture(bytes, mime) => {
            let (dir, unsent) = {
                let st = app_state.peek();
                (crate::paste::folder(&st.config_dir), st.unsent_places())
            };
            let name = crate::paste::name_for("", &mime, crate::state::unix_now());
            tokio::task::spawn_blocking(move || crate::paste::keep(&dir, &name, &mime, &bytes, &unsent))
                .await
                .ok()
                .flatten()
                .into_iter()
                .collect()
        }
        Copied::Text(text) => vec![QueuedFile::new(FileSource::from_text_message(text))],
        Copied::Nothing => Vec::new(),
    }
}

/// Sends what was copied last to `peer`, and says so in a notification (or on the page when
/// GlideSend is in front).
pub async fn send_copied(mut app_state: Signal<AppState>, peer: String) {
    let (lang, alias) = {
        let st = app_state.peek();
        (st.lang, st.alias_of(&peer))
    };
    let files = copied_items(app_state).await;
    tracing::info!("send shortcut: {} file(s) to send", files.len());
    let said = if files.is_empty() {
        lang.t("send_shortcut.nothing_copied").to_string()
    } else {
        lang.format("send_shortcut.sending_what_you_copied_to_alias", &[("alias", alias)])
    };
    if !files.is_empty() {
        crate::actions::send_files(app_state, peer.clone(), files);
    }
    if crate::platform::in_front() {
        app_state.write().status_banner = Some(said);
    } else {
        let note = crate::notice::Shown { title: "GlideSend".to_string(), body: said, expand: false };
        crate::platform::notify(&note, &peer, false, None);
    }
}

/// What is on the clipboard: files first, then a picture, then text.
fn read_copied() -> Copied {
    if let Some(files) = copied_files().filter(|f| !f.is_empty()) {
        return Copied::Files(files);
    }
    if let Some((bytes, mime)) = copied_picture() {
        return Copied::Picture(bytes, mime);
    }
    match crate::platform::clipboard_text() {
        Some(text) if !text.trim().is_empty() => Copied::Text(text),
        _ => Copied::Nothing,
    }
}

/// The paths in a `text/uri-list` (or GNOME's copied-files list, whose first line says copy or
/// cut): only `file://` ones that are there.
pub fn file_uris(list: &str) -> Vec<PathBuf> {
    list.lines()
        .map(str::trim)
        .filter_map(|line| line.strip_prefix("file://"))
        .map(|rest| rest.strip_prefix("localhost").unwrap_or(rest))
        .map(|path| PathBuf::from(percent_decode(path)))
        .collect()
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(b) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(b);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn run(program: &str, args: &[&str]) -> Option<Vec<u8>> {
    let mut command = std::process::Command::new(program);
    command.args(args).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let out = command.output().ok()?;
    (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
}

fn existing(paths: Vec<PathBuf>) -> Option<Vec<PathBuf>> {
    let paths: Vec<PathBuf> = paths.into_iter().filter(|p| p.exists()).collect();
    (!paths.is_empty()).then_some(paths)
}

/// Files and folders copied in the file manager.
fn copied_files() -> Option<Vec<PathBuf>> {
    #[cfg(windows)]
    {
        let out = run(
            "powershell.exe",
            &[
                "-NoProfile",
                "-Sta",
                "-Command",
                "Add-Type -AssemblyName System.Windows.Forms; \
                 [Console]::OutputEncoding = [Text.Encoding]::UTF8; \
                 [Windows.Forms.Clipboard]::GetFileDropList() | ForEach-Object { $_ }",
            ],
        )?;
        existing(String::from_utf8_lossy(&out).lines().map(|l| PathBuf::from(l.trim())).collect())
    }
    #[cfg(target_os = "macos")]
    {
        let out = run(
            "osascript",
            &[
                "-l",
                "JavaScript",
                "-e",
                "ObjC.import('AppKit'); \
                 const urls = $.NSPasteboard.generalPasteboard.readObjectsForClassesOptions( \
                   $([$.NSURL]), $({ NSPasteboardURLReadingFileURLsOnlyKey: true })); \
                 const out = []; \
                 if (urls) for (let i = 0; i < urls.count; i++) out.push(urls.objectAtIndex(i).path.js); \
                 out.join('\\n')",
            ],
        )?;
        existing(String::from_utf8_lossy(&out).lines().map(|l| PathBuf::from(l.trim())).collect())
    }
    #[cfg(all(unix, not(target_os = "android"), not(target_os = "macos")))]
    {
        let lists = [
            ("wl-paste", &["--no-newline", "--type", "text/uri-list"][..]),
            ("xclip", &["-selection", "clipboard", "-t", "x-special/gnome-copied-files", "-o"][..]),
            ("xclip", &["-selection", "clipboard", "-t", "text/uri-list", "-o"][..]),
        ];
        lists.iter().find_map(|(tool, args)| existing(file_uris(&String::from_utf8_lossy(&run(tool, args)?))))
    }
    #[cfg(target_os = "android")]
    {
        None
    }
}

/// A picture on the clipboard (a screenshot taken to it), as PNG or the type it was copied as.
fn copied_picture() -> Option<(Vec<u8>, String)> {
    #[cfg(windows)]
    {
        let out = std::env::temp_dir().join(format!("glidesend-copied-{}.png", uuid::Uuid::new_v4()));
        let script = format!(
            "Add-Type -AssemblyName System.Windows.Forms; Add-Type -AssemblyName System.Drawing; \
             $i = [Windows.Forms.Clipboard]::GetImage(); \
             if ($i) {{ $i.Save('{}', [Drawing.Imaging.ImageFormat]::Png); 'ok' }}",
            out.display().to_string().replace('\'', "''")
        );
        let said = run("powershell.exe", &["-NoProfile", "-Sta", "-Command", &script]);
        let bytes = said.and_then(|_| std::fs::read(&out).ok());
        let _ = std::fs::remove_file(&out);
        bytes.filter(|b| !b.is_empty()).map(|b| (b, "image/png".to_string()))
    }
    #[cfg(target_os = "macos")]
    {
        let out = std::env::temp_dir().join(format!("glidesend-copied-{}.png", uuid::Uuid::new_v4()));
        let path = out.display().to_string().replace('"', "\\\"");
        let said = run(
            "osascript",
            &[
                "-e",
                &format!("set f to open for access POSIX file \"{path}\" with write permission"),
                "-e",
                "try",
                "-e",
                "write (the clipboard as «class PNGf») to f",
                "-e",
                "end try",
                "-e",
                "close access f",
                "-e",
                "return \"ok\"",
            ],
        );
        let bytes = said.and_then(|_| std::fs::read(&out).ok());
        let _ = std::fs::remove_file(&out);
        bytes.filter(|b| !b.is_empty()).map(|b| (b, "image/png".to_string()))
    }
    #[cfg(all(unix, not(target_os = "android"), not(target_os = "macos")))]
    {
        crate::platform::clipboard_picture()
    }
    #[cfg(target_os = "android")]
    {
        // Kept already by ImagePaste.kt; read back so that every system goes the same way.
        let (path, mime) = crate::platform::android_copied_picture()?;
        let bytes = std::fs::read(&path).ok();
        let _ = std::fs::remove_file(&path);
        bytes.filter(|b| !b.is_empty()).map(|b| (b, mime))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_files_are_read_from_a_uri_list() {
        let list = "copy\nfile:///home/mo/My%20Photos/%D8%B5%D9%88%D8%B1%D8%A9.jpg\r\nfile://localhost/tmp/a.txt\nhttps://example.com/x\n";
        assert_eq!(
            file_uris(list),
            vec![PathBuf::from("/home/mo/My Photos/صورة.jpg"), PathBuf::from("/tmp/a.txt")]
        );
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("a%2"), "a%2");
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn the_key_parses_on_every_computer() {
        // The desktop's shortcut hook panics on a key it cannot read.
        use std::str::FromStr as _;
        assert!(global_hotkey::hotkey::HotKey::from_str(KEY).is_ok());
        assert!(!label().is_empty());
    }
}
