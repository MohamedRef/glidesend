//! Computers: GlideSend keeps receiving with its window closed, as an icon in the menu bar
//! (Mac) or by the clock (Windows, Linux), and can start when the person logs in.
//!
//! Both are switches in Settings › General, off until turned on (prefs `keep_running` and
//! `start_at_login`). Starting at login opens no window: GlideSend waits in the background,
//! ready to receive; its icon opens it.
//!
//! - Start at login: a LaunchAgent on a Mac (`~/Library/LaunchAgents`), the `Run` key of the
//!   user's registry on Windows, an autostart entry on Linux (`~/.config/autostart`). Each is
//!   written again at every start while the switch is on, so it follows the app when it moves.
//! - Android has no window to close: the Receive tile in Quick Settings and the notification
//!   do this job there, and Android does not let an app start receiving by itself at boot.

// Android builds none of it but the switches' answers (off).
#![cfg_attr(not(feature = "desktop"), allow(dead_code))]

use std::path::{Path, PathBuf};

/// Whether this platform has these switches.
pub const AVAILABLE: bool = cfg!(feature = "desktop");

/// The argument a start at login passes: GlideSend starts without its window.
pub const IN_BACKGROUND_ARG: &str = "--background";

/// Whether this start came from logging in.
pub fn started_in_background() -> bool {
    std::env::args().skip(1).any(|a| a == IN_BACKGROUND_ARG)
}

pub fn keep_running(config_dir: &Path) -> bool {
    crate::platform::load_pref(config_dir, "keep_running").as_deref() == Some("on")
}

pub fn start_at_login(config_dir: &Path) -> bool {
    crate::platform::load_pref(config_dir, "start_at_login").as_deref() == Some("on")
}

fn switches() -> &'static tokio::sync::watch::Sender<bool> {
    static KEEP: std::sync::OnceLock<tokio::sync::watch::Sender<bool>> = std::sync::OnceLock::new();
    KEEP.get_or_init(|| tokio::sync::watch::channel(false).0)
}

/// Whether to keep running with the window closed, as it changes (main.rs follows it).
pub fn keep_running_updates(initial: bool) -> tokio::sync::watch::Receiver<bool> {
    switches().send_replace(initial);
    switches().subscribe()
}

/// Settings › General › Keep running in the background.
pub fn set_keep_running(config_dir: &Path, on: bool) {
    crate::platform::save_pref(config_dir, "keep_running", if on { "on" } else { "off" });
    tracing::info!("keep running in the background {}", if on { "on" } else { "off" });
    switches().send_replace(on);
}

/// Settings › General › Start when you log in. Starting at login keeps GlideSend running in
/// the background too, since it opens no window. Returns whether the system took it.
pub fn set_start_at_login(config_dir: &Path, on: bool) -> bool {
    let done = if on { register() } else { unregister() };
    if let Err(err) = &done {
        tracing::warn!("start at login could not be turned {}: {err}", if on { "on" } else { "off" });
        return false;
    }
    crate::platform::save_pref(config_dir, "start_at_login", if on { "on" } else { "off" });
    tracing::info!("start at login {}", if on { "on" } else { "off" });
    if on {
        set_keep_running(config_dir, true);
    }
    true
}

/// At every start: writes the entry again while the switch is on, so it names this copy.
pub fn refresh_start_at_login(config_dir: &Path) {
    if AVAILABLE && start_at_login(config_dir) {
        if let Err(err) = register() {
            tracing::warn!("start at login could not be renewed: {err}");
        }
    }
}

/// The program a start at login runs: the AppImage itself when run from one (Linux), else this
/// executable.
pub fn program() -> std::io::Result<PathBuf> {
    #[cfg(target_os = "linux")]
    if let Some(image) = crate::appdir::image() {
        return Ok(image);
    }
    std::env::current_exe().map(crate::update::plain_path)
}

/// A Mac app opened from its disk image, or from a download that was never moved (macOS runs
/// that from a folder made for the occasion): the path is gone at the next login.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn passing_place(program: &Path) -> bool {
    let text = program.to_string_lossy();
    text.contains("/AppTranslocation/") || text.starts_with("/Volumes/GlideSend")
}

/// What starts GlideSend at login on a Mac: a LaunchAgent that runs this executable.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub fn launch_agent(program: &Path) -> String {
    let escape = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>dev.glidesend.app</string>
    <key>ProgramArguments</key>
    <array>
        <string>{}</string>
        <string>{IN_BACKGROUND_ARG}</string>
    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>ProcessType</key>
    <string>Interactive</string>
</dict>
</plist>
"#,
        escape(&program.to_string_lossy())
    )
}

/// A program in a desktop entry's `Exec`: in double quotes with ", `, $ and \ escaped, that
/// escaped once more as any value there, and % doubled.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub fn desktop_exec(program: &Path) -> String {
    let mut out = String::from('"');
    for c in program.to_string_lossy().chars() {
        match c {
            '"' | '`' | '$' => out.extend(['\\', '\\', c]),
            '\\' => out.push_str(r"\\\\"),
            '%' => out.push_str("%%"),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// What starts GlideSend at login on Linux: an XDG autostart entry.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
pub fn autostart_entry(program: &Path) -> String {
    let program = desktop_exec(program);
    format!(
        "[Desktop Entry]\nType=Application\nName=GlideSend\nExec={program} {IN_BACKGROUND_ARG}\n\
         Icon=dev.glidesend.app\nTerminal=false\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n"
    )
}

#[cfg(target_os = "macos")]
fn agent_path() -> std::io::Result<PathBuf> {
    let home = dirs::home_dir().ok_or_else(|| std::io::Error::other("no home folder"))?;
    Ok(home.join("Library/LaunchAgents/dev.glidesend.app.plist"))
}

#[cfg(target_os = "linux")]
fn autostart_path() -> std::io::Result<PathBuf> {
    let config = dirs::config_dir().ok_or_else(|| std::io::Error::other("no config folder"))?;
    Ok(config.join("autostart/dev.glidesend.app.desktop"))
}

#[cfg(windows)]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";

fn register() -> std::io::Result<()> {
    let program = program()?;
    #[cfg(target_os = "macos")]
    {
        if passing_place(&program) {
            return Err(std::io::Error::other("GlideSend is not in the Applications folder yet"));
        }
        let path = agent_path()?;
        std::fs::create_dir_all(path.parent().expect("a folder"))?;
        std::fs::write(&path, launch_agent(&program))
    }
    #[cfg(target_os = "linux")]
    {
        let path = autostart_path()?;
        std::fs::create_dir_all(path.parent().expect("a folder"))?;
        std::fs::write(&path, autostart_entry(&program))
    }
    #[cfg(windows)]
    {
        let value = format!("\"{}\" {IN_BACKGROUND_ARG}", program.display());
        reg(&["add", RUN_KEY, "/v", "GlideSend", "/t", "REG_SZ", "/d", &value, "/f"])
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        let _ = program;
        Err(std::io::Error::other("not on this platform"))
    }
}

fn unregister() -> std::io::Result<()> {
    let gone = |r: std::io::Result<()>| match r {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    };
    #[cfg(target_os = "macos")]
    {
        gone(std::fs::remove_file(agent_path()?))
    }
    #[cfg(target_os = "linux")]
    {
        gone(std::fs::remove_file(autostart_path()?))
    }
    #[cfg(windows)]
    {
        // No value to delete is fine too.
        let _ = gone;
        let _ = reg(&["delete", RUN_KEY, "/v", "GlideSend", "/f"]);
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        gone(Ok(()))
    }
}

#[cfg(windows)]
fn reg(args: &[&str]) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // reg.exe by its full path: a "reg" earlier on the PATH is not run instead.
    let reg = std::env::var_os("SystemRoot")
        .map(|root| PathBuf::from(root).join("System32").join("reg.exe"))
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32\reg.exe"));
    let status = std::process::Command::new(reg)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(std::io::Error::other(format!("reg {} failed", args[0])))
    }
}

/// The icon and its menu while GlideSend keeps running in the background (main thread only).
#[cfg(feature = "desktop")]
struct Tray {
    _icon: dioxus::desktop::trayicon::TrayIcon,
    open: dioxus::desktop::trayicon::menu::MenuItem,
    receive: dioxus::desktop::trayicon::menu::CheckMenuItem,
    quit: dioxus::desktop::trayicon::menu::MenuItem,
}

#[cfg(feature = "desktop")]
thread_local! {
    static TRAY: std::cell::RefCell<Option<Tray>> = const { std::cell::RefCell::new(None) };
}

#[cfg(feature = "desktop")]
const MENU_OPEN: &str = "glidesend-open";
#[cfg(feature = "desktop")]
const MENU_RECEIVE: &str = "glidesend-receive";
#[cfg(feature = "desktop")]
const MENU_QUIT: &str = "glidesend-quit";

/// Makes the icon by the clock (or in the menu bar) with its menu: Open, Receive, Quit.
/// `None` where the desktop has no tray (Linux without its library).
#[cfg(feature = "desktop")]
fn make_tray(lang: crate::state::UiLang, receiving: bool) -> Option<Tray> {
    use dioxus::desktop::trayicon::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
    use dioxus::desktop::trayicon::{Icon, TrayIconBuilder};
    #[cfg(target_os = "linux")]
    if !tray_library_present() {
        tracing::warn!("no tray on this desktop (libayatana-appindicator3 is not installed)");
        return None;
    }
    let open = MenuItem::with_id(MENU_OPEN, lang.t("background.open_glidesend"), true, None);
    let receive = CheckMenuItem::with_id(MENU_RECEIVE, lang.t("settings_tab.receive"), true, receiving, None);
    let quit = MenuItem::with_id(MENU_QUIT, lang.t("background.quit_glidesend"), true, None);
    let menu = Menu::new();
    menu.append_items(&[
        &open,
        &PredefinedMenuItem::separator(),
        &receive,
        &PredefinedMenuItem::separator(),
        &quit,
    ])
    .ok()?;
    let picture = image::load_from_memory(include_bytes!("../icons/32x32.png")).ok()?.to_rgba8();
    let (width, height) = picture.dimensions();
    let icon = Icon::from_rgba(picture.into_raw(), width, height).ok()?;
    let built = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("GlideSend")
        .with_icon(icon)
        .build();
    match built {
        Ok(icon) => Some(Tray { _icon: icon, open, receive, quit }),
        Err(err) => {
            tracing::warn!("the tray icon could not be made: {err}");
            None
        }
    }
}

/// Keeps GlideSend running with its window closed while the switch is on: the icon by the
/// clock opens it again, and closing the window only hides it.
#[cfg(feature = "desktop")]
pub fn use_background(app_state: dioxus::prelude::Signal<crate::state::AppState>) {
    use dioxus::desktop::{use_tray_menu_event_handler, window, WindowCloseBehaviour};
    use dioxus::prelude::*;

    use_tray_menu_event_handler(move |event| match event.id().as_ref() {
        MENU_OPEN => {
            let window = window();
            window.set_visible(true);
            window.set_minimized(false);
            window.set_focus();
        }
        MENU_RECEIVE => {
            let on = !app_state.peek().receiving;
            crate::actions::set_receiving(app_state, on);
        }
        MENU_QUIT => {
            tracing::info!("tray: Quit");
            TRAY.with(|t| t.borrow_mut().take());
            let window = window();
            window.set_close_behavior(WindowCloseBehaviour::WindowCloses);
            window.close();
        }
        _ => {}
    });

    use_future(move || async move {
        let config_dir = app_state.peek().config_dir.clone();
        let mut keep = keep_running_updates(keep_running(&config_dir));
        loop {
            let on = *keep.borrow_and_update();
            let (lang, receiving) = {
                let st = app_state.peek();
                (st.lang, st.receiving)
            };
            let has_tray = TRAY.with(|t| {
                let mut t = t.borrow_mut();
                if on && t.is_none() {
                    *t = make_tray(lang, receiving);
                } else if !on {
                    t.take();
                }
                t.is_some()
            });
            let window = window();
            // Without a tray (Linux without its library) the window still hides: opening
            // GlideSend again brings it back.
            window.set_close_behavior(if on {
                WindowCloseBehaviour::WindowHides
            } else {
                WindowCloseBehaviour::WindowCloses
            });
            if !on || !has_tray {
                window.set_visible(true);
            }
            if keep.changed().await.is_err() {
                break;
            }
        }
    });

    // The menu follows the app's language and the Receive switch.
    use_effect(move || {
        let (lang, receiving) = {
            let st = app_state.read();
            (st.lang, st.receiving)
        };
        TRAY.with(|t| {
            if let Some(tray) = t.borrow().as_ref() {
                tray.open.set_text(lang.t("background.open_glidesend"));
                tray.receive.set_text(lang.t("settings_tab.receive"));
                tray.receive.set_checked(receiving);
                tray.quit.set_text(lang.t("background.quit_glidesend"));
            }
        });
    });
}

/// Linux: whether the desktop's tray library is there. tray-icon loads it when the icon is
/// made and ends the app if it is missing, so it is looked for first.
#[cfg(target_os = "linux")]
pub fn tray_library_present() -> bool {
    ["libayatana-appindicator3.so.1", "libappindicator3.so.1"].iter().any(|name| {
        let name = std::ffi::CString::new(*name).expect("no NUL");
        // SAFETY: a plain dlopen of a library name; the handle is closed at once.
        unsafe {
            let handle = libc::dlopen(name.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL);
            if handle.is_null() {
                false
            } else {
                libc::dlclose(handle);
                true
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mac_agent_runs_this_app_in_the_background() {
        let plist = launch_agent(Path::new("/Applications/Glide & Send.app/Contents/MacOS/glidesend-app"));
        assert!(plist
            .contains("<string>/Applications/Glide &amp; Send.app/Contents/MacOS/glidesend-app</string>"));
        assert!(plist.contains("<string>--background</string>"));
        assert!(plist.contains("<key>RunAtLoad</key>\n    <true/>"));
    }

    #[test]
    fn a_mac_app_not_yet_moved_is_not_started_at_login() {
        let app = "GlideSend.app/Contents/MacOS/glidesend-app";
        assert!(passing_place(&Path::new("/Volumes/GlideSend 1").join(app)));
        assert!(passing_place(&Path::new("/private/var/folders/x/T/AppTranslocation/9F/d").join(app)));
        assert!(!passing_place(&Path::new("/Applications").join(app)));
        assert!(!passing_place(&Path::new("/Volumes/Work disk/Applications").join(app)));
    }

    #[test]
    fn the_linux_entry_quotes_the_path() {
        let entry = autostart_entry(Path::new("/home/me/Apps/Glide$end \"1\".AppImage"));
        assert!(
            entry.contains("Exec=\"/home/me/Apps/Glide\\\\$end \\\\\"1\\\\\".AppImage\" --background\n"),
            "{entry}"
        );
        assert!(entry.starts_with("[Desktop Entry]\nType=Application\n"));
    }

    #[test]
    fn the_switches_are_off_until_turned_on() {
        let dir = std::env::temp_dir().join(format!("glidesend-bg-{}", uuid::Uuid::new_v4()));
        assert!(!keep_running(&dir));
        assert!(!start_at_login(&dir));
        set_keep_running(&dir, true);
        assert!(keep_running(&dir));
        set_keep_running(&dir, false);
        assert!(!keep_running(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
