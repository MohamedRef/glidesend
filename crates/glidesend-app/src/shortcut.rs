//! Settings → Send → Send shortcut (computers, off by default): a key pressed anywhere,
//! [`KEY`], sends what was copied last to the device picked there: copied files and folders, a
//! copied picture (a screenshot taken to the clipboard), or copied text.
//!
//! The key is held only while a device is picked ([`SendShortcut`] is on the page only then).
//! It works on Windows, macOS and Linux on X11. Wayland lets no app take a key by itself: there
//! the desktop is asked for it through its portal ([`portal`]), and it may ask the person first,
//! or let them pick another key. On a desktop without that portal there is no such setting.
//!
//! What was copied, by platform:
//! - **Windows:** files and pictures through PowerShell's clipboard, text directly.
//! - **macOS:** files and pictures through `osascript`, text through `pbpaste`.
//! - **Linux:** `wl-paste` or `xclip` (`text/uri-list`, then pictures, then text); without
//!   them, and under GNOME on Wayland, `platform::linux_clipboard`.

use std::path::PathBuf;

use dioxus::prelude::*;
use glidesend_core::model::{FileSource, QueuedFile};

use crate::state::AppState;

/// The key, as the system's hotkey service reads it: Ctrl+Alt+G, or ⌥⌘G on a Mac. On Windows
/// Ctrl+Alt is AltGr, which types a letter or a bracket with G on several keyboards, so Shift is
/// part of it there.
pub const KEY: &str = if cfg!(windows) { "CmdOrCtrl+Alt+Shift+KeyG" } else { "CmdOrCtrl+Alt+KeyG" };

/// The key as people read it: under Wayland the one the desktop gave, once it has.
pub fn label() -> String {
    #[cfg(target_os = "linux")]
    if wayland() {
        if let Some(given) = portal::GIVEN.read().as_ref() {
            return given.clone();
        }
    }
    own_label().to_string()
}

/// [`KEY`] as people read it on this platform.
fn own_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌥⌘G"
    } else if cfg!(windows) {
        "Ctrl+Alt+Shift+G"
    } else {
        "Ctrl+Alt+G"
    }
}

/// Whether this platform can take a key for the whole desktop (not Android; under Wayland only
/// where the desktop has the portal for it).
pub fn available() -> bool {
    #[cfg(target_os = "linux")]
    if wayland() {
        return *portal::THERE.read();
    }
    !cfg!(any(target_os = "android", target_os = "ios"))
}

/// An X11 key grab under Wayland only fires while a window of an X11 app has the focus.
#[cfg(target_os = "linux")]
fn wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
        || std::env::var("XDG_SESSION_TYPE").is_ok_and(|s| s.eq_ignore_ascii_case("wayland"))
}

/// Under Wayland, looks once whether the desktop gives out keys.
#[cfg(all(target_os = "linux", feature = "desktop"))]
pub async fn find_portal() {
    if wayland() && portal::there().await {
        *portal::THERE.write() = true;
    }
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
    #[cfg(target_os = "linux")]
    if wayland() {
        return rsx! {
            PortalShortcut { app_state, peer }
        };
    }
    rsx! {
        OwnShortcut { app_state, peer }
    }
}

/// The key as the desktop's portal gives it (Wayland).
#[cfg(all(target_os = "linux", feature = "desktop"))]
#[component]
fn PortalShortcut(app_state: Signal<AppState>, peer: String) -> Element {
    use_future(move || {
        let peer = peer.clone();
        async move {
            let about = app_state.peek().lang.t("settings_tab.send_shortcut").to_string();
            let mut heard = portal::hold(about);
            while let Some(heard) = heard.recv().await {
                match heard {
                    portal::Heard::Given(key) => *portal::GIVEN.write() = key,
                    portal::Heard::Pressed => send_copied(app_state, peer.clone()).await,
                }
            }
        }
    });
    rsx! {}
}

/// The key as GlideSend takes it itself (Windows, macOS, X11).
#[cfg(feature = "desktop")]
#[component]
fn OwnShortcut(app_state: Signal<AppState>, peer: String) -> Element {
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
    queue_copied(app_state, tokio::task::spawn_blocking(read_copied).await.unwrap_or(Copied::Nothing)).await
}

/// The files or the picture copied last; empty for a text. For a paste of what the page's message
/// field cannot take itself.
pub async fn copied_but_text(app_state: Signal<AppState>) -> Vec<QueuedFile> {
    match tokio::task::spawn_blocking(read_copied).await.unwrap_or(Copied::Nothing) {
        Copied::Text(_) => Vec::new(),
        copied => queue_copied(app_state, copied).await,
    }
}

async fn queue_copied(app_state: Signal<AppState>, copied: Copied) -> Vec<QueuedFile> {
    match copied {
        Copied::Files(paths) => crate::platform::queue_dropped(paths).await,
        Copied::Picture(bytes, mime) => {
            let (dir, unsent) = {
                let st = app_state.peek();
                (crate::paste::folder(&st.config_dir), st.own_copies())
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
        crate::platform::notify(&note, &peer, None, false, None);
    }
}

/// What is on the clipboard: files first, then text, then a picture. Words copied with a picture
/// of themselves (cells of a sheet, a slide's text) are words; a picture copied on its own comes
/// without any.
fn read_copied() -> Copied {
    if let Some(files) = copied_files().filter(|f| !f.is_empty()) {
        return Copied::Files(files);
    }
    if let Some(text) = crate::platform::clipboard_text().filter(|text| !text.trim().is_empty()) {
        return Copied::Text(text);
    }
    match copied_picture() {
        Some((bytes, mime)) => Copied::Picture(bytes, mime),
        None => Copied::Nothing,
    }
}

/// The paths in a `text/uri-list` (or GNOME's copied-files list, whose first line says copy or
/// cut): only `file://` ones that are there.
#[cfg(any(not(target_os = "macos"), test))]
pub fn file_uris(list: &str) -> Vec<PathBuf> {
    list.lines()
        .map(str::trim)
        .filter_map(|line| line.strip_prefix("file://"))
        .map(|rest| rest.strip_prefix("localhost").unwrap_or(rest))
        .map(|path| PathBuf::from(percent_decode(path)))
        .collect()
}

#[cfg(any(not(target_os = "macos"), test))]
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        // `get`: a bare % before a letter of two bytes is no code and no place to cut.
        let code = (bytes[i] == b'%').then(|| s.get(i + 1..i + 3)).flatten();
        if let Some(b) = code.and_then(|code| u8::from_str_radix(code, 16).ok()) {
            out.push(b);
            i += 3;
            continue;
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
        let files = |list: Vec<u8>| existing(file_uris(&String::from_utf8_lossy(&list)));
        crate::platform::linux_clipboard::reading_tools(&lists)
            .iter()
            .find_map(|(tool, args)| files(run(tool, args)?))
            .or_else(|| files(crate::platform::linux_clipboard::contents("text/uri-list")?))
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

/// The send shortcut under Wayland, through `org.freedesktop.portal.GlobalShortcuts` (KDE Plasma,
/// GNOME 48 and later, Hyprland).
#[cfg(target_os = "linux")]
mod portal {
    use std::path::Path;

    use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
    use dioxus::prelude::*;
    use futures_util::StreamExt as _;
    use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

    /// Whether the desktop has the portal.
    pub static THERE: GlobalSignal<bool> = Signal::global(|| false);
    /// The key the desktop gave, as people read it.
    pub static GIVEN: GlobalSignal<Option<String>> = Signal::global(|| None);

    /// Portals know an app by a name with dots, and only one with a desktop entry.
    const APP: &str = "dev.glidesend.app";

    pub enum Heard {
        Given(Option<String>),
        Pressed,
    }

    pub async fn there() -> bool {
        // Connecting succeeds with any portal; its version is there only where it can do this.
        let asked = async {
            let connection = zbus::Connection::session().await?;
            let portal = zbus::Proxy::new(
                &connection,
                "org.freedesktop.portal.Desktop",
                "/org/freedesktop/portal/desktop",
                "org.freedesktop.portal.GlobalShortcuts",
            )
            .await?;
            portal.get_property::<u32>("version").await
        };
        match asked.await {
            Ok(version) => {
                tracing::info!("the desktop gives out shortcuts (portal version {version})");
                true
            }
            Err(e) => {
                tracing::info!("the desktop gives out no shortcuts: {e}");
                false
            }
        }
    }

    /// Asks the desktop for the key and tells of each press, until the receiver is dropped.
    pub fn hold(about: String) -> UnboundedReceiver<Heard> {
        let (tx, rx) = unbounded_channel();
        // Not in the page's own task: that one ends with the page, before it can give the key back.
        tokio::spawn(async move {
            if let Err(e) = listen(&about, &tx).await {
                tracing::warn!("send shortcut not given by the desktop: {e}");
            }
        });
        rx
    }

    async fn listen(about: &str, tx: &UnboundedSender<Heard>) -> ashpd::Result<()> {
        introduce().await;
        let portal = GlobalShortcuts::new().await?;
        let mut pressed = Box::pin(portal.receive_activated().await?);
        let session = portal.create_session().await?;
        let key = NewShortcut::new("send", about).preferred_trigger("CTRL+ALT+g");
        let bound = async { portal.bind_shortcuts(&session, &[key], None).await?.response() };
        let bound = tokio::select! {
            bound = bound => bound,
            () = tx.closed() => return session.close().await,
        };
        match bound {
            Ok(given) => {
                let key = given.shortcuts().first().and_then(|s| readable(s.trigger_description()));
                tracing::info!("send shortcut from the desktop: {key:?}");
                let _ = tx.send(Heard::Given(key));
            }
            Err(e) => {
                let _ = session.close().await;
                return Err(e);
            }
        }
        loop {
            tokio::select! {
                press = pressed.next() => match press {
                    Some(press) if press.shortcut_id() == "send" => {
                        let _ = tx.send(Heard::Pressed);
                    }
                    Some(_) => {}
                    None => break,
                },
                () = tx.closed() => break,
            }
        }
        session.close().await
    }

    /// Tells the portal which app this is; without it some desktops give no key to an app that
    /// is not from Flatpak. Older portals do not have the call and do without.
    async fn introduce() {
        static ONCE: tokio::sync::OnceCell<()> = tokio::sync::OnceCell::const_new();
        ONCE.get_or_init(|| async {
            if let (Some(data), Ok(program)) = (dirs::data_dir(), crate::background::program()) {
                let file = data.join(format!("applications/{APP}.desktop"));
                let entry = entry(&program);
                if std::fs::read_to_string(&file).ok().as_deref() != Some(&entry) {
                    let written = std::fs::create_dir_all(data.join("applications"))
                        .and_then(|()| std::fs::write(&file, entry));
                    if let Err(e) = written {
                        tracing::warn!("{} not written: {e}", file.display());
                    }
                }
            }
            let named = async { ashpd::register_host_app(ashpd::AppID::try_from(APP)?).await };
            if let Err(e) = named.await {
                tracing::info!("the portal took no name: {e}");
            }
        })
        .await;
    }

    /// The desktop entry behind [`APP`], not shown in menus: the package has its own there.
    fn entry(program: &Path) -> String {
        let icon = crate::platform::app_icon_file().map(|p| p.display().to_string()).unwrap_or_default();
        format!(
            "[Desktop Entry]\nType=Application\nName=GlideSend\nIcon={icon}\nExec={}\nNoDisplay=true\n",
            crate::background::desktop_exec(program)
        )
    }

    /// The key as people read it. Plasma says `Ctrl+Alt+G`, GNOME `Press <Control><Alt>g`.
    fn readable(said: &str) -> Option<String> {
        let said = said.trim();
        if !said.contains('<') {
            return (!said.is_empty()).then(|| said.to_string());
        }
        let mut parts: Vec<String> = said[said.find('<')?..]
            .split(['<', '>'])
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(|part| match part {
                "Control" | "Primary" => "Ctrl".to_string(),
                part => part.to_string(),
            })
            .collect();
        if let Some(key) = parts.last_mut().filter(|key| key.chars().count() == 1) {
            *key = key.to_uppercase();
        }
        Some(parts.join("+"))
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn the_key_the_desktop_gave_reads_the_same_everywhere() {
            let readable = |said| super::readable(said);
            assert_eq!(readable("Ctrl+Alt+G").as_deref(), Some("Ctrl+Alt+G"));
            assert_eq!(readable("Press <Control><Alt>g").as_deref(), Some("Ctrl+Alt+G"));
            assert_eq!(readable("<Shift><Super>F5").as_deref(), Some("Shift+Super+F5"));
            assert_eq!(readable(" "), None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_with_a_bare_percent_sign_is_read_as_it_is() {
        assert_eq!(file_uris("file:///a/50%aé.txt"), [PathBuf::from("/a/50%aé.txt")]);
        assert_eq!(file_uris("file:///a/%D9%85.txt"), [PathBuf::from("/a/م.txt")]);
    }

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
        assert!(!own_label().is_empty());
    }
}
