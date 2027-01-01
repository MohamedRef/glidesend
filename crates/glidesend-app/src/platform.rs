use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use tokio::sync::{mpsc, watch};

use glidesend_core::{FileSource, QueuedFile};

/// Files picked or shared on Android, or opened in GlideSend on a computer (the Share menu,
/// Open With), delivered together once all of them are open.
#[derive(Debug, Default)]
pub struct PickedBatch {
    /// From GlideSend's own picker (else shared from another app).
    pub from_picker: bool,
    pub files: Vec<QueuedFile>,
    /// Computer: files and folders handed over by the system, opened when the batch is
    /// handled ([`queue_dropped`]).
    #[cfg_attr(target_os = "android", allow(dead_code))]
    pub paths: Vec<PathBuf>,
    /// The device it was shared to from the system share sheet (Android's Direct Share): it
    /// goes straight there. `None` when the app itself was picked there.
    pub to: Option<String>,
    /// A picture the keyboard pasted into a chat's message field (Android): it goes to the
    /// chat on screen.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub pasted: bool,
    /// Picked or shared items that could not be opened (Android).
    pub failed: usize,
    /// Above 0, a picked folder held more files than this, and only this many were taken.
    pub cut_at: usize,
}

#[derive(Default)]
struct QueueHub {
    sender: Option<mpsc::UnboundedSender<PickedBatch>>,
    early_buffer: Vec<PickedBatch>,
    /// Files of the batch still being opened.
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pending: Vec<QueuedFile>,
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    private_files_dir: Option<PathBuf>,
}

static QUEUE_HUB: OnceLock<Mutex<QueueHub>> = OnceLock::new();

fn hub() -> &'static Mutex<QueueHub> {
    QUEUE_HUB.get_or_init(|| Mutex::new(QueueHub::default()))
}

/// Returns the app's private configuration directory (never shared storage!) for storing
/// the TLS private key (`0600`) and persisted device alias.
pub fn resolve_private_config_dir() -> PathBuf {
    #[cfg(target_os = "android")]
    {
        if let Ok(guard) = hub().lock() {
            if let Some(dir) = &guard.private_files_dir {
                return dir.join("glidesend");
            }
        }
        if let Some(dir) = query_android_files_dir_via_jni() {
            return dir.join("glidesend");
        }
    }

    let base = dirs::config_dir().or_else(dirs::data_local_dir).unwrap_or_else(std::env::temp_dir);
    base.join("glidesend")
}

/// Makes GlideSend's private folder this user's alone. On Linux `~/.config` is often readable
/// by every account on the computer, and the chats, favorites and settings in this folder are
/// written with the usual 0644; behind a 0700 folder no other account reaches them. (The TLS key
/// is 0600 in any case; macOS's `~/Library` and Android's app folder are private already.)
pub fn keep_private(dir: &Path) {
    let _ = std::fs::create_dir_all(dir);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
}

/// The alias the user typed, if any. "GlideSend-android" and the like were the app's own default
/// before it used the device's name, not a choice.
pub fn load_persisted_alias(config_dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(config_dir.join("alias.txt")).ok()?;
    let trimmed = raw.trim();
    (!trimmed.is_empty() && !is_old_default_alias(trimmed)).then(|| trimmed.to_string())
}

/// Keeps the alias the user typed; an empty one goes back to the device's own name.
pub fn save_persisted_alias(config_dir: &Path, alias: &str) {
    let trimmed = alias.trim();
    let file = config_dir.join("alias.txt");
    if trimmed.is_empty() {
        let _ = std::fs::remove_file(file);
    } else {
        let _ = crate::keep::replace(&file, trimmed);
    }
}

fn is_old_default_alias(alias: &str) -> bool {
    alias == format!("GlideSend-{}", std::env::consts::OS)
}

/// What this device is called when the user has not named it: the name it goes by on its own
/// ([`system_device_name`]), else its maker and model, else "GlideSend-<system>".
pub fn own_name() -> String {
    if let Some((name, _)) = played_phone() {
        return name;
    }
    system_device_name()
        .or_else(plain_device_model)
        .unwrap_or_else(|| format!("GlideSend-{}", std::env::consts::OS))
}

/// The name the device has in its own settings: on Android, Settings › About › Device name (the
/// one Bluetooth and Quick Share show); on a Mac, the computer name (System Settings › General ›
/// Sharing); elsewhere the computer's host name.
pub fn system_device_name() -> Option<String> {
    #[cfg(target_os = "android")]
    let name = android_device_name();
    #[cfg(target_os = "macos")]
    let name = std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok());
    #[cfg(not(any(target_os = "android", target_os = "macos")))]
    let name = std::env::var("COMPUTERNAME").ok().or_else(|| std::fs::read_to_string("/etc/hostname").ok());
    name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty())
}

/// Notifies Android's `TransferForegroundService` to hold a wake-lock / foreground notification
/// strictly while a send or receive transfer is active.
/// Whether the app last asked for the transfer service to run.
/// Whether a window of the app is in front, as the desktop shell reports focus changes. It
/// starts true, so nothing is announced before the window has said otherwise; a start without a
/// window (at login, in the background) says so itself (main.rs). Android asks its
/// activity instead, when a notification is about to go out.
static IN_FRONT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
pub fn set_in_front(front: bool) {
    if !IN_FRONT.swap(front, std::sync::atomic::Ordering::Relaxed) && front {
        ON_SCREEN_AGAIN.notify_one();
    }
}

/// False while another app is in front, which is when news should come as a notification.
/// Always false on Android, whose activity answers that itself as each notification goes out.
pub fn in_front() -> bool {
    !cfg!(target_os = "android") && IN_FRONT.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether the app is on screen now: on Android its activity is resumed, on a desktop its window
/// has focus. The background loops slow down while it is not (presence, address checks).
pub fn app_on_screen() -> bool {
    #[cfg(target_os = "android")]
    {
        call_activity_strings("glideSendInFront", &[]).as_deref() != Some("no")
    }
    #[cfg(not(target_os = "android"))]
    {
        IN_FRONT.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// How long Android's transfer wake lock was held since the app started, in milliseconds, for
/// the battery log. 0 elsewhere: only Android holds one.
pub fn wake_lock_millis() -> u64 {
    #[cfg(target_os = "android")]
    {
        call_activity_strings("glideSendWakeLockMillis", &[]).and_then(|s| s.parse().ok()).unwrap_or(0)
    }
    #[cfg(not(target_os = "android"))]
    {
        0
    }
}

/// How the app's earlier runs ended, as Android kept it (Android 11 and later), for those newer
/// than `since` (milliseconds since 1970): "time|reason|process|description" lines, oldest
/// first. Empty elsewhere.
pub fn earlier_exits(since: u64) -> String {
    #[cfg(target_os = "android")]
    {
        call_activity_strings("glideSendEarlierExits", &[&since.to_string()]).unwrap_or_default()
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = since;
        String::new()
    }
}

/// Hands a downloaded APK to Android's installer (`Updater.kt`): "ok", "permission",
/// "package", "signature", "unreadable" or "error:<what>".
pub fn install_update(apk: &Path) -> String {
    #[cfg(target_os = "android")]
    {
        call_activity_strings("glideSendInstallUpdate", &[&apk.to_string_lossy()])
            .unwrap_or_else(|| "error:no answer".to_string())
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = apk;
        "error:not Android".to_string()
    }
}

/// The app that installed GlideSend on Android (`Updater.kt`), "" when Android does not say or
/// on any other system.
pub fn installer() -> String {
    #[cfg(target_os = "android")]
    {
        call_activity_strings("glideSendInstaller", &[]).unwrap_or_default()
    }
    #[cfg(not(target_os = "android"))]
    {
        String::new()
    }
}

/// Wakes the transfer notification's loop at once when the service is asked for, so that the
/// loop can sleep for seconds while nothing moves.
/// A tap on "Turn off Receive" under the service's notification (Android): main.rs turns Receive
/// off, as the switch on the main page does.
pub static RECEIVE_OFF: std::sync::LazyLock<tokio::sync::Notify> =
    std::sync::LazyLock::new(tokio::sync::Notify::new);

/// A tap on the dark Receive tile in Android's Quick Settings opened the app: main.rs turns
/// Receive on. A tap before the app listens is kept until it does.
pub static RECEIVE_ON: std::sync::LazyLock<tokio::sync::Notify> =
    std::sync::LazyLock::new(tokio::sync::Notify::new);

pub static NOTICE_WAKE: std::sync::LazyLock<tokio::sync::Notify> =
    std::sync::LazyLock::new(tokio::sync::Notify::new);

/// A claim waits to be checked (`AppState::to_prove`).
pub static PROVE_WAKE: std::sync::LazyLock<tokio::sync::Notify> =
    std::sync::LazyLock::new(tokio::sync::Notify::new);

/// This device joined a network: discovery starts again there, as it listens only on the
/// networks it had when it started (main.rs).
pub static NETWORK_JOINED: std::sync::LazyLock<tokio::sync::Notify> =
    std::sync::LazyLock::new(tokio::sync::Notify::new);

/// One of this device's addresses is gone while another is left: discovery starts again without
/// a scan, as it may have been announcing from that one (main.rs).
pub static NETWORK_LEFT: std::sync::LazyLock<tokio::sync::Notify> =
    std::sync::LazyLock::new(tokio::sync::Notify::new);

/// The app came back on screen (Android: its activity resumed; a computer: its window has the
/// focus): the addresses are looked at now (main.rs).
pub static ON_SCREEN_AGAIN: std::sync::LazyLock<tokio::sync::Notify> =
    std::sync::LazyLock::new(tokio::sync::Notify::new);

/// The same for the Dock progress bar's loop on a Mac.
pub static DOCK_WAKE: std::sync::LazyLock<tokio::sync::Notify> =
    std::sync::LazyLock::new(tokio::sync::Notify::new);

/// A transfer has something to show: the loops that follow transfers look at once.
pub fn wake_transfer_followers() {
    NOTICE_WAKE.notify_one();
    DOCK_WAKE.notify_one();
}

/// Asks, once, to show notifications where the system wants that asked first (a Mac). Android
/// asks for its notification permission when the app starts.
pub fn prepare_notifications() {
    #[cfg(target_os = "macos")]
    mac_alerts::ask();
}

/// Whether the Android item `item` (`content://…`), where a sent file was picked, can still be
/// opened. False elsewhere: only Android has such items. Blocks.
pub fn kept_item_here(item: &str) -> bool {
    #[cfg(target_os = "android")]
    {
        call_activity_strings("glideSendKeptHere", &[item]).as_deref() == Some("yes")
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = item;
        false
    }
}

/// Opens the Android item `item` again, where a sent file was picked: its descriptor, size and
/// type. `None` where it is gone or no longer open to the app. Blocks.
#[cfg(target_os = "android")]
pub fn open_kept_item(item: &str) -> Option<(std::os::fd::OwnedFd, u64, String)> {
    use std::os::fd::FromRawFd;
    let answer = call_activity_strings("glideSendKeptOpen", &[item])?;
    let mut parts = answer.splitn(3, '\t');
    let fd: i32 = parts.next()?.parse().ok()?;
    let size: u64 = parts.next()?.parse().ok()?;
    let mime = parts.next().unwrap_or("application/octet-stream").to_owned();
    if fd < 0 {
        return None;
    }
    // SAFETY: KeptFiles.kt detached this descriptor for us (`detachFd`); nothing else owns it.
    Some((unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) }, size, mime))
}

/// Android: the thumbnail of `file` (a photo of any kind the phone opens, or a frame of a video)
/// as a JPEG, `size` pixels on its longer side, made by `Thumbnails.kt`.
#[cfg(target_os = "android")]
pub fn android_thumbnail(file: std::fs::File, video: bool, size: u32) -> Option<Vec<u8>> {
    use base64::Engine as _;
    use std::os::fd::AsRawFd;
    // Kotlin reads its own copy of the descriptor; `file` is closed when this returns.
    let fd = file.as_raw_fd().to_string();
    let answer = call_activity_strings(
        "glideSendThumbnail",
        &[&fd, if video { "1" } else { "0" }, &size.to_string()],
    )?;
    if answer.is_empty() {
        return None;
    }
    base64::engine::general_purpose::STANDARD.decode(answer).ok()
}

/// Only Android keeps items open to the app; on Windows there are no descriptors to hand out.
#[cfg(all(unix, not(target_os = "android")))]
pub fn open_kept_item(item: &str) -> Option<(std::os::fd::OwnedFd, u64, String)> {
    let _ = item;
    None
}

/// Accept and Decline under a request's notification, in the app's language. They answer it
/// where the notification is: the app is not opened or brought forward.
pub struct AnswerButtons<'a> {
    pub request: u64,
    pub accept: &'a str,
    pub decline: &'a str,
}

/// Reply under the news of something received, in the app's language. The text is typed right
/// there and goes back to that device. On a Linux desktop whose notifications have no text field
/// (GNOME among them), Reply opens the chat with the message field ready.
pub struct ReplyButton<'a> {
    pub label: &'a str,
    /// The hint in the empty text field.
    pub hint: &'a str,
}

/// The buttons under a notification: a request's answers, or Reply.
pub enum NoteButtons<'a> {
    Answer(AnswerButtons<'a>),
    Reply(ReplyButton<'a>),
}

impl<'a> NoteButtons<'a> {
    #[cfg(any(target_os = "android", windows, target_os = "linux"))]
    fn answer(&self) -> Option<&AnswerButtons<'a>> {
        match self {
            NoteButtons::Answer(b) => Some(b),
            NoteButtons::Reply(_) => None,
        }
    }

    #[cfg(target_os = "android")]
    fn reply(&self) -> Option<&ReplyButton<'a>> {
        match self {
            NoteButtons::Reply(r) => Some(r),
            NoteButtons::Answer(_) => None,
        }
    }
}

/// Shows `note` about the device `peer`, whose chat a tap on it opens. With `popup` it comes on
/// screen with a sound; without, it goes quietly to the notification list. `buttons` answer a
/// request from it, or reply to it; `request` is the request it announces, which takes it back
/// once over ([`withdraw_request`]). False where it could not go out, or (Android) where the app
/// was in front after all.
pub fn notify(
    note: &crate::notice::Shown,
    peer: &str,
    request: Option<u64>,
    popup: bool,
    buttons: Option<NoteButtons<'_>>,
) -> bool {
    #[cfg(not(target_os = "android"))]
    let _ = request;
    #[cfg(target_os = "android")]
    {
        // What Notifier.kt reads: "expand" lets the body open up, "popup" picks the loud channel;
        // the buttons go as "<request>\n<accept>\n<decline>", "<request>" alone for one without
        // them, empty for news of anything else; Reply as
        // "<label>\n<hint>".
        let how = [(note.expand, "expand"), (popup, "popup")]
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, word)| *word)
            .collect::<Vec<_>>()
            .join(",");
        let answer = buttons
            .as_ref()
            .and_then(NoteButtons::answer)
            .map(|b| format!("{}\n{}\n{}", b.request, b.accept, b.decline))
            .or(request.map(|id| id.to_string()))
            .unwrap_or_default();
        let reply = buttons
            .as_ref()
            .and_then(NoteButtons::reply)
            .map(|r| format!("{}\n{}", r.label, r.hint))
            .unwrap_or_default();
        call_activity_strings("glideSendNotify", &[&note.title, &note.body, peer, &how, &answer, &reply])
            .as_deref()
            == Some("ok")
    }
    #[cfg(target_os = "macos")]
    {
        mac_alerts::post(&note.title, &note.body, peer, popup, buttons)
    }
    #[cfg(any(windows, target_os = "linux"))]
    {
        desktop_alerts::post(&note.title, &note.body, peer, popup, buttons)
    }
    #[cfg(not(any(target_os = "android", target_os = "macos", windows, target_os = "linux")))]
    {
        let _ = (note, peer, popup, buttons);
        false
    }
}

/// Android: request `request` is over, and its notification goes.
pub fn withdraw_request(request: u64) {
    #[cfg(target_os = "android")]
    call_activity_string_method("glideSendRequestEnded", &[&request.to_string()]);
    #[cfg(not(target_os = "android"))]
    let _ = request;
}

/// What `WaitingScreen.kt` shows, as JSON; empty while nothing is under way.
static HOLDING: Mutex<String> = Mutex::new(String::new());

/// Keeps what GlideSend would lose if it started again now, for Android to ask at any time.
pub fn note_holding(holding: Option<&crate::notice::Holding>) {
    let json = holding.and_then(|h| serde_json::to_string(h).ok()).unwrap_or_default();
    *HOLDING.lock().unwrap_or_else(|p| p.into_inner()) = json;
}

/// Asked by a second MainActivity before it starts GlideSend again.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_dev_glidesend_app_Notifier_nativeHolding<'local>(
    env: jni::JNIEnv<'local>,
    _class: jni::objects::JClass<'local>,
) -> jni::objects::JString<'local> {
    let json = HOLDING.lock().unwrap_or_else(|p| p.into_inner()).clone();
    env.new_string(json).unwrap_or_default()
}

#[cfg(any(windows, target_os = "linux", test))]
mod desktop_alerts;
#[cfg(target_os = "linux")]
pub use desktop_alerts::icon_file as app_icon_file;
#[cfg(target_os = "linux")]
pub mod linux_clipboard;
#[cfg(target_os = "linux")]
mod linux_dock;
#[cfg(target_os = "linux")]
pub mod x11_clipboard;

/// Requests answered with a notification's own Accept or Decline, not yet passed to the app.
static NOTICE_ANSWERS: std::sync::Mutex<Vec<(u64, bool)>> = std::sync::Mutex::new(Vec::new());
static NOTICE_ANSWER_WAKE: std::sync::LazyLock<tokio::sync::Notify> =
    std::sync::LazyLock::new(tokio::sync::Notify::new);

#[cfg_attr(
    not(any(target_os = "android", target_os = "macos", windows, target_os = "linux")),
    allow(dead_code)
)]
fn answer_from_notice(request: u64, accept: bool) {
    NOTICE_ANSWERS.lock().unwrap_or_else(|e| e.into_inner()).push((request, accept));
    NOTICE_ANSWER_WAKE.notify_one();
}

/// The next requests answered from their notification: (request, accepted).
pub async fn notice_answers() -> Vec<(u64, bool)> {
    loop {
        let taken = std::mem::take(&mut *NOTICE_ANSWERS.lock().unwrap_or_else(|e| e.into_inner()));
        if !taken.is_empty() {
            return taken;
        }
        NOTICE_ANSWER_WAKE.notified().await;
    }
}

/// Texts typed under a notification's Reply, not yet sent: (device, text).
static NOTICE_REPLIES: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());
static NOTICE_REPLY_WAKE: std::sync::LazyLock<tokio::sync::Notify> =
    std::sync::LazyLock::new(tokio::sync::Notify::new);

#[cfg_attr(
    not(any(target_os = "android", target_os = "macos", windows, target_os = "linux")),
    allow(dead_code)
)]
fn reply_from_notice(peer: String, text: String) {
    let text = text.trim().to_string();
    if peer.is_empty() || text.is_empty() {
        return;
    }
    NOTICE_REPLIES.lock().unwrap_or_else(|e| e.into_inner()).push((peer, text));
    NOTICE_REPLY_WAKE.notify_one();
}

/// The next texts typed under a notification's Reply: (device, text), oldest first.
pub async fn notice_replies() -> Vec<(String, String)> {
    loop {
        let taken = std::mem::take(&mut *NOTICE_REPLIES.lock().unwrap_or_else(|e| e.into_inner()));
        if !taken.is_empty() {
            return taken;
        }
        NOTICE_REPLY_WAKE.notified().await;
    }
}

/// The progress of what moves now on the Dock icon or the taskbar button, as a bar: `permille`
/// 0–1000, or below 0 for none (Android shows it in the transfer notification).
pub fn show_dock_progress(permille: i32) {
    #[cfg(target_os = "macos")]
    mac_dock::show(permille);
    #[cfg(all(windows, feature = "desktop"))]
    {
        use dioxus::desktop::tao::window::{ProgressBarState, ProgressState};
        dioxus::desktop::window().set_progress_bar(ProgressBarState {
            state: Some(if permille < 0 { ProgressState::None } else { ProgressState::Normal }),
            progress: u64::try_from(permille).ok().map(|p| p / 10),
            desktop_filename: None,
        });
    }
    #[cfg(target_os = "linux")]
    linux_dock::show(permille);
    #[cfg(not(any(target_os = "macos", target_os = "linux", all(windows, feature = "desktop"))))]
    let _ = permille;
}

/// The app icon in the app's color (Settings › General › Color). Android switches the launcher
/// icon (one activity-alias per color, see patch_android_project.py) once the person leaves the
/// app, since the switch closes its window on some phones; a Mac shows it on the Dock
/// while GlideSend runs (the app bundle keeps indigo); Windows and Linux on the window and the
/// taskbar.
pub fn show_app_color(accent: crate::state::UiAccent) {
    #[cfg(target_os = "android")]
    call_activity_string_method("glideSendShowColor", &[accent.as_str()]);
    #[cfg(target_os = "macos")]
    mac_dock::set_icon(accent);
    #[cfg(all(feature = "desktop", any(windows, target_os = "linux")))]
    dioxus::desktop::window().set_window_icon(crate::window_icon(accent));
    #[cfg(not(any(target_os = "android", target_os = "macos", windows, target_os = "linux")))]
    let _ = accent;
}

/// The Dock icon with a progress bar over its lower part while something moves.
#[cfg(target_os = "macos")]
mod mac_dock {
    use crate::state::UiAccent;
    use objc2::rc::Retained;
    use objc2::AnyThread;
    use objc2::{MainThreadMarker, MainThreadOnly};
    use objc2_app_kit::{NSApplication, NSImage, NSImageView, NSProgressIndicator, NSProgressIndicatorStyle};
    use objc2_foundation::{NSData, NSPoint, NSRect, NSSize};
    use std::cell::RefCell;

    thread_local! {
        static BAR: RefCell<Option<Retained<NSProgressIndicator>>> = const { RefCell::new(None) };
        /// The icon under the bar, redrawn when the color changes while something moves.
        static BAR_ICON: RefCell<Option<Retained<NSImageView>>> = const { RefCell::new(None) };
    }

    /// The Dock icon in `accent`; indigo is the bundle's own icon.
    pub fn set_icon(accent: UiAccent) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let png: Option<&'static [u8]> = match accent {
            UiAccent::Indigo => None,
            UiAccent::Teal => Some(include_bytes!("../icons/dock-teal.png")),
            UiAccent::Coral => Some(include_bytes!("../icons/dock-coral.png")),
        };
        let image = png.and_then(|bytes| NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(bytes)));
        if png.is_some() && image.is_none() {
            tracing::warn!("Dock icon for {} could not be read", accent.as_str());
            return;
        }
        let app = NSApplication::sharedApplication(mtm);
        // None puts the bundle's icon back.
        unsafe { app.setApplicationIconImage(image.as_deref()) };
        BAR_ICON.with_borrow(|view| {
            if let Some(view) = view {
                view.setImage(app.applicationIconImage().as_deref());
                app.dockTile().display();
            }
        });
    }

    pub fn show(permille: i32) {
        // AppKit only from the main thread, where the app's tasks run.
        let Some(mtm) = MainThreadMarker::new() else { return };
        let app = NSApplication::sharedApplication(mtm);
        let tile = app.dockTile();
        if permille < 0 {
            if BAR.with_borrow_mut(Option::take).is_some() {
                BAR_ICON.with_borrow_mut(Option::take);
                tile.setContentView(None);
                tile.display();
                tracing::info!("progress bar taken off the Dock icon");
            }
            return;
        }
        let bar = BAR.with_borrow_mut(|slot| {
            slot.get_or_insert_with(|| {
                let size = tile.size();
                let icon = NSImageView::new(mtm);
                icon.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), size));
                icon.setImage(app.applicationIconImage().as_deref());
                let bar = NSProgressIndicator::initWithFrame(
                    NSProgressIndicator::alloc(mtm),
                    NSRect::new(
                        NSPoint::new(size.width * 0.1, size.height * 0.06),
                        NSSize::new(size.width * 0.8, size.height * 0.16),
                    ),
                );
                bar.setStyle(NSProgressIndicatorStyle::Bar);
                bar.setIndeterminate(false);
                bar.setMinValue(0.0);
                bar.setMaxValue(1000.0);
                icon.addSubview(&bar);
                tile.setContentView(Some(&icon));
                BAR_ICON.with_borrow_mut(|slot| *slot = Some(icon.clone()));
                tracing::info!("progress bar on the Dock icon");
                bar
            })
            .clone()
        });
        bar.setDoubleValue(f64::from(permille.min(1000)));
        tile.display();
    }
}

/// The chat a tapped notification asks to open, by device key: the latest tap.
fn chat_request_sender() -> &'static watch::Sender<Option<String>> {
    static SENDER: OnceLock<watch::Sender<Option<String>>> = OnceLock::new();
    SENDER.get_or_init(|| watch::channel(None).0)
}

/// Taps on notifications, each with the device whose chat it opens. A tap that started the app
/// is there from the start (see `borrow_and_update`).
pub fn chat_requests() -> watch::Receiver<Option<String>> {
    chat_request_sender().subscribe()
}

#[cfg_attr(
    not(any(target_os = "android", target_os = "macos", windows, target_os = "linux")),
    allow(dead_code)
)]
fn request_chat(peer: String) {
    if !peer.is_empty() {
        chat_request_sender().send_replace(Some(peer));
    }
}

/// Replies typed under a notification of an earlier run of the app, which could not send them:
/// each waits for its chat to open and goes into the message field there.
static UNSENT_REPLIES: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// Puts the replies that could not be sent into the drafts of their chats, after any words
/// already there.
pub fn unsent_replies_to_drafts() {
    let waiting = std::mem::take(&mut *UNSENT_REPLIES.lock().unwrap_or_else(|p| p.into_inner()));
    for (peer, text) in waiting {
        let before = crate::drafts::words(&peer);
        let words = if before.trim().is_empty() { text } else { format!("{before}\n{text}") };
        crate::drafts::set_words(&peer, &words);
    }
}

/// Reply tapped with no text typed, or where a notification has no text field (some Linux
/// desktops, Windows 10 before 1903): the chat opens, and its
/// message field takes the keys (`take_compose_request`).
static COMPOSE_ON_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg_attr(not(any(windows, target_os = "linux")), allow(dead_code))]
fn request_reply(peer: String) {
    COMPOSE_ON_OPEN.store(true, std::sync::atomic::Ordering::Release);
    request_chat(peer);
}

/// Whether the chat a notification opens was asked for by its Reply; once.
pub fn take_compose_request() -> bool {
    COMPOSE_ON_OPEN.swap(false, std::sync::atomic::Ordering::AcqRel)
}

/// Makes a tap on one of GlideSend's notifications open the chat it is about (a Mac; Android
/// passes it in the intent that opens the app). Set before the app is up, so that a tap that
/// starts GlideSend is heard too.
#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
pub fn listen_for_alert_taps() {
    #[cfg(target_os = "macos")]
    mac_alerts::listen_for_taps();
}

/// Notifications on a Mac, through the system's notification centre. It only works for an app
/// started from its bundle (GlideSend.app); a bare binary has none and gets no notifications.
#[cfg(target_os = "macos")]
mod mac_alerts {
    use block2::RcBlock;
    use objc2::rc::Retained;
    use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
    use objc2::{define_class, msg_send, AllocAnyThread};
    use objc2_foundation::{NSArray, NSBundle, NSError, NSSet, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationAction,
        UNNotificationActionOptions, UNNotificationCategory, UNNotificationCategoryOptions,
        UNNotificationDefaultActionIdentifier, UNNotificationInterruptionLevel,
        UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
        UNNotificationSound, UNTextInputNotificationAction, UNTextInputNotificationResponse,
        UNUserNotificationCenter, UNUserNotificationCenterDelegate,
    };
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::Mutex;

    static ASKED: AtomicBool = AtomicBool::new(false);
    static NEXT_ID: AtomicU64 = AtomicU64::new(1);

    /// What comes before the device key in a notification's identifier.
    const ID_PREFIX: &str = "glidesend-";

    /// A request's notifications, with Accept and Decline under them, and those buttons' own
    /// identifiers.
    const REQUEST_CATEGORY: &str = "glidesend-request";
    const ACCEPT: &str = "accept";
    const DECLINE: &str = "decline";

    /// The news of something received, with Reply under it: a text field that sends back.
    const REPLY_CATEGORY: &str = "glidesend-reply";
    const REPLY: &str = "reply";

    /// The labels the buttons were set up with ("accept\ndecline\nreply\nhint"), set again
    /// only when the language changes.
    static BUTTON_LABELS: Mutex<String> = Mutex::new(String::new());

    /// The words of the buttons, in the app's language (the system keeps one set for the app).
    struct Labels {
        accept: String,
        decline: String,
        reply: String,
        hint: String,
    }

    static LABELS: Mutex<Option<Labels>> = Mutex::new(None);

    /// What a notification's identifier says ("glidesend-<pid>-<n>[-r<request>]#<key>"): the
    /// device it is about, and the request its buttons answer. That is kept only for this run
    /// (`pid`): a request number of an earlier run names nothing now.
    pub(super) fn parse_id(id: &str, pid: u32) -> Option<(&str, Option<u64>)> {
        let (head, peer) = id.strip_prefix(ID_PREFIX)?.split_once('#')?;
        if peer.is_empty() {
            return None;
        }
        let mut parts = head.split('-');
        let this_run = parts.next().and_then(|p| p.parse::<u32>().ok()) == Some(pid);
        let request = parts.nth(1).and_then(|r| r.strip_prefix('r')?.parse().ok()).filter(|_| this_run);
        Some((peer, request))
    }

    define_class!(
        // SAFETY: NSObject has no subclassing requirements, and this class has no Drop.
        #[unsafe(super(NSObject))]
        #[name = "GlideSendAlertTaps"]
        struct AlertTaps;

        unsafe impl NSObjectProtocol for AlertTaps {}

        unsafe impl UNUserNotificationCenterDelegate for AlertTaps {
            // With its window closed or in the background, GlideSend can still be the active app,
            // whose notifications macOS keeps to itself unless told to show them. One goes out
            // only while no window of GlideSend has the focus (`in_front`), so it is always news.
            #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
            fn will_present(
                &self,
                _center: &UNUserNotificationCenter,
                notification: &UNNotification,
                completion_handler: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
            ) {
                // A quiet one, without a sound, goes only to the list, as elsewhere.
                let quiet = notification.request().content().sound().is_none();
                completion_handler.call((if quiet {
                    UNNotificationPresentationOptions::List
                } else {
                    UNNotificationPresentationOptions::List
                        | UNNotificationPresentationOptions::Banner
                        | UNNotificationPresentationOptions::Sound
                },));
            }

            #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
            fn did_receive(
                &self,
                _center: &UNUserNotificationCenter,
                response: &UNNotificationResponse,
                completion_handler: &block2::DynBlock<dyn Fn()>,
            ) {
                let id = response.notification().request().identifier().to_string();
                let action = response.actionIdentifier().to_string();
                // SAFETY: a constant string of the framework, there for as long as the app.
                let tapped = action == unsafe { UNNotificationDefaultActionIdentifier }.to_string();
                match parse_id(&id, std::process::id()) {
                    // A tap on the notification itself: the app comes forward on that chat.
                    Some((peer, _)) if tapped => super::request_chat(peer.to_string()),
                    // Accept or Decline: answered here, and the app stays where it is (these
                    // buttons are not set to open it).
                    Some((_, Some(request))) if action == ACCEPT || action == DECLINE => {
                        tracing::info!(accept = action == ACCEPT, "notification: a request answered there");
                        super::answer_from_notice(request, action == ACCEPT);
                    }
                    // Reply: the text typed in the notification goes back to that device.
                    Some((peer, _)) if action == REPLY => {
                        if let Some(typed) = response.downcast_ref::<UNTextInputNotificationResponse>() {
                            tracing::info!("notification: a reply typed there");
                            super::reply_from_notice(peer.to_string(), typed.userText().to_string());
                        }
                    }
                    _ => {}
                }
                completion_handler.call(());
            }
        }
    );

    impl AlertTaps {
        fn new() -> Retained<Self> {
            let this = Self::alloc().set_ivars(());
            // SAFETY: NSObject's init on a freshly allocated object.
            unsafe { msg_send![super(this), init] }
        }
    }

    #[cfg(test)]
    #[test]
    fn a_notification_names_its_device_and_request_in_its_identifier() {
        assert_eq!(parse_id("glidesend-12-3#ab:cd", 12), Some(("ab:cd", None)));
        assert_eq!(parse_id("glidesend-12-3-r40#ab#cd", 12), Some(("ab#cd", Some(40))));
        // A request of an earlier run: its chat still opens, its number names nothing now.
        assert_eq!(parse_id("glidesend-12-3-r40#ab", 13), Some(("ab", None)));
        assert_eq!(parse_id("glidesend-12-3#", 12), None);
        assert_eq!(parse_id("other-12-3#ab", 12), None);
    }

    pub fn listen_for_taps() {
        if !in_bundle() {
            return;
        }
        let taps = AlertTaps::new();
        UNUserNotificationCenter::currentNotificationCenter()
            .setDelegate(Some(ProtocolObject::from_ref(&*taps)));
        // The centre holds its delegate weakly: this one lives as long as the app.
        std::mem::forget(taps);
    }

    fn in_bundle() -> bool {
        NSBundle::mainBundle().bundleIdentifier().is_some()
    }

    pub fn ask() {
        if !in_bundle() || ASKED.swap(true, Ordering::Relaxed) {
            return;
        }
        let center = UNUserNotificationCenter::currentNotificationCenter();
        let done = RcBlock::new(|_granted: Bool, _error: *mut NSError| {});
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
            &done,
        );
    }

    /// Sets up Accept and Decline for a request's notifications, and Reply for the news of
    /// something received, in the app's language. Accept asks to unlock the Mac first; none
    /// brings the app forward. The system keeps one set of categories, so both go together.
    fn set_buttons(accept: &str, decline: &str, reply: &str, hint: &str) {
        let labels = format!("{accept}\n{decline}\n{reply}\n{hint}");
        let mut set = BUTTON_LABELS.lock().unwrap_or_else(|e| e.into_inner());
        if *set == labels {
            return;
        }
        let action = |id: &str, label: &str, options| {
            UNNotificationAction::actionWithIdentifier_title_options(
                &NSString::from_str(id),
                &NSString::from_str(label),
                options,
            )
        };
        let actions = NSArray::from_retained_slice(&[
            action(ACCEPT, accept, UNNotificationActionOptions::AuthenticationRequired),
            action(DECLINE, decline, UNNotificationActionOptions::empty()),
        ]);
        let category = UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(
            &NSString::from_str(REQUEST_CATEGORY),
            &actions,
            &NSArray::new(),
            UNNotificationCategoryOptions::empty(),
        );
        let reply_action =
            UNTextInputNotificationAction::actionWithIdentifier_title_options_textInputButtonTitle_textInputPlaceholder(
                &NSString::from_str(REPLY),
                &NSString::from_str(reply),
                UNNotificationActionOptions::empty(),
                &NSString::from_str(reply),
                &NSString::from_str(hint),
            );
        let reply_category = UNNotificationCategory::categoryWithIdentifier_actions_intentIdentifiers_options(
            &NSString::from_str(REPLY_CATEGORY),
            &NSArray::from_retained_slice(&[Retained::into_super(reply_action)]),
            &NSArray::new(),
            UNNotificationCategoryOptions::empty(),
        );
        UNUserNotificationCenter::currentNotificationCenter()
            .setNotificationCategories(&NSSet::from_retained_slice(&[category, reply_category]));
        *set = labels;
    }

    /// Keeps the newest words of the buttons and sets up both categories with them.
    fn set_labels(answer: Option<(&str, &str)>, reply: Option<(&str, &str)>) {
        let mut kept = LABELS.lock().unwrap_or_else(|e| e.into_inner());
        let labels = kept.get_or_insert_with(|| Labels {
            accept: String::new(),
            decline: String::new(),
            reply: String::new(),
            hint: String::new(),
        });
        if let Some((accept, decline)) = answer {
            labels.accept = accept.to_string();
            labels.decline = decline.to_string();
        }
        if let Some((reply, hint)) = reply {
            labels.reply = reply.to_string();
            labels.hint = hint.to_string();
        }
        set_buttons(&labels.accept, &labels.decline, &labels.reply, &labels.hint);
    }

    pub fn post(
        title: &str,
        body: &str,
        peer: &str,
        popup: bool,
        buttons: Option<super::NoteButtons<'_>>,
    ) -> bool {
        if !in_bundle() {
            return false;
        }
        // Asking again is a no-op once answered; it covers a first notification before receiving.
        ask();
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(title));
        content.setBody(&NSString::from_str(body));
        if popup {
            content.setSound(Some(&UNNotificationSound::defaultSound()));
        } else if content.respondsToSelector(objc2::sel!(setInterruptionLevel:)) {
            // Quietly into Notification Centre, no banner (macOS 12 and later; 11 has no level,
            // so there it comes without a sound only).
            content.setInterruptionLevel(UNNotificationInterruptionLevel::Passive);
        }
        // Grouped by device in Notification Centre.
        content.setThreadIdentifier(&NSString::from_str(peer));
        let answers = match buttons {
            Some(super::NoteButtons::Answer(b)) => {
                set_labels(Some((b.accept, b.decline)), None);
                content.setCategoryIdentifier(&NSString::from_str(REQUEST_CATEGORY));
                format!("-r{}", b.request)
            }
            Some(super::NoteButtons::Reply(r)) => {
                set_labels(None, Some((r.label, r.hint)));
                content.setCategoryIdentifier(&NSString::from_str(REPLY_CATEGORY));
                String::new()
            }
            None => String::new(),
        };
        let id = format!(
            "{ID_PREFIX}{}-{}{answers}#{peer}",
            std::process::id(),
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        );
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(&id),
            &content,
            None,
        );
        UNUserNotificationCenter::currentNotificationCenter()
            .addNotificationRequest_withCompletionHandler(&request, None);
        true
    }
}

static TRANSFER_SERVICE_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn transfer_service_active() -> bool {
    TRANSFER_SERVICE_ON.load(std::sync::atomic::Ordering::Acquire)
}

/// Shows `notice` in the transfer service's notification (Android only).
pub fn show_transfer_notice(notice: &crate::notice::TransferNotice, actions: &crate::notice::NoticeActions) {
    #[cfg(target_os = "android")]
    {
        // The status bar's arrow moves only while bytes do; waiting and ready are still.
        let direction = match (notice.sending, notice.permille >= 0) {
            (true, true) => "send",
            (false, true) => "receive",
            (true, false) => "send-wait",
            (false, false) => "receive-wait",
        };
        let permille = notice.permille.to_string();
        call_activity_string_method(
            "updateGlideSendTransferNotice",
            &[
                direction,
                &notice.title,
                &notice.text,
                &notice.details,
                &permille,
                &actions.turn_off,
                &actions.exit,
                &actions.chat,
            ],
        );
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (notice, actions);
    }
}

/// Whether Android runs the transfer service now: it may have refused the start (Android 12+
/// refuses one while the app is in the background). Always true elsewhere.
pub fn transfer_service_running() -> bool {
    #[cfg(target_os = "android")]
    {
        call_activity_strings("glideSendTransferServiceRunning", &[]).as_deref() == Some("yes")
    }
    #[cfg(not(target_os = "android"))]
    {
        true
    }
}

pub fn set_transfer_service_active(active: bool) {
    let was = TRANSFER_SERVICE_ON.swap(active, std::sync::atomic::Ordering::AcqRel);
    if was != active {
        tracing::debug!(target: "glidesend_app::transfers", "transfer service {}", if active { "asked for" } else { "let go" });
    }
    if active {
        wake_transfer_followers();
    }
    #[cfg(target_os = "android")]
    {
        let method = if active { "startGlideSendTransferService" } else { "stopGlideSendTransferService" };
        call_activity_void_method(method);
    }
    #[cfg(any(windows, target_os = "macos", target_os = "linux"))]
    if was != active {
        crate::awake::keep(active);
    }
}

/// Makes the window no taller than the screen it opened on, with room for the taskbar and the
/// title bar, and moves it up if its bottom would be off the screen: 680 points do not fit a
/// 1080-pixel screen at 150%.
#[cfg(all(feature = "desktop", any(windows, target_os = "linux")))]
pub fn fit_window() {
    use dioxus::desktop::tao::dpi::{LogicalPosition, LogicalSize};
    let window = dioxus::desktop::window();
    let Some(monitor) = window.current_monitor().or_else(|| window.primary_monitor()) else {
        return;
    };
    if window.is_maximized() {
        return;
    }
    let scale = window.scale_factor();
    let screen: LogicalSize<f64> = monitor.size().to_logical(scale);
    let size: LogicalSize<f64> = window.inner_size().to_logical(scale);
    let Some(height) = height_that_fits(size.height, screen.height) else {
        return;
    };
    tracing::info!("window: {height} points high, to fit a screen of {}", screen.height);
    window.set_inner_size(LogicalSize::new(size.width.min(screen.width), height));
    if let Ok(at) = window.outer_position() {
        let top: LogicalPosition<f64> = monitor.position().to_logical(scale);
        let at: LogicalPosition<f64> = at.to_logical(scale);
        window.set_outer_position(LogicalPosition::new(at.x, top.y + 8.0));
    }
}

/// The height a window of `height` gets on a screen of `screen` (both in points), or `None` when
/// it fits as it is. 100 points go to the taskbar and the title bar.
#[cfg(any(windows, target_os = "linux"))]
fn height_that_fits(height: f64, screen: f64) -> Option<f64> {
    const AROUND: f64 = 100.0;
    // Never under the least the window may have (main.rs).
    let room = (screen - AROUND).max(560.0);
    (height > room).then_some(room)
}

pub fn init_platform_queue_channel() -> mpsc::UnboundedReceiver<PickedBatch> {
    let (tx, rx) = mpsc::unbounded_channel();
    if let Ok(mut guard) = hub().lock() {
        for batch in guard.early_buffer.drain(..) {
            let _ = tx.send(batch);
        }
        guard.sender = Some(tx);
    }
    rx
}

#[cfg(target_os = "android")]
fn enqueue_from_jni(file: QueuedFile) {
    if let Ok(mut guard) = hub().lock() {
        guard.pending.push(file);
    }
}

/// Hands over the files opened since the last batch. An empty batch from the picker means it
/// was closed without a choice.
#[cfg(target_os = "android")]
fn finish_batch(from_picker: bool, to: Option<String>, failed: usize, cut_at: usize) {
    if let Ok(mut guard) = hub().lock() {
        let count = guard.pending.len();
        if count > 0 {
            let kept = guard.pending.iter().filter(|f| f.origin.is_some()).count();
            let how = if from_picker { "picked" } else { "shared by another app" };
            tracing::info!("{count} file(s) {how}, {kept} kept open to forward later");
        }
        if failed > 0 || cut_at > 0 {
            tracing::warn!("{failed} item(s) could not be opened; folder cut at {cut_at} (0: not cut)");
        }
        let batch = PickedBatch {
            from_picker,
            files: std::mem::take(&mut guard.pending),
            paths: Vec::new(),
            to,
            pasted: false,
            failed,
            cut_at,
        };
        deliver(&mut guard, batch);
    }
}

/// Computer: files and folders the system opened in GlideSend (Finder's Share menu through
/// the share extension, Open With; the file manager's menu on Windows and Linux). They wait on the Devices page for a device, as files
/// shared on Android do. May be called before the app is listening.
#[cfg_attr(target_os = "android", allow(dead_code))]
pub fn hand_off_opened(paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    if let Ok(mut guard) = hub().lock() {
        deliver(&mut guard, PickedBatch { paths, ..Default::default() });
    }
}

/// Sends `batch` to the app, or keeps it until the app listens (a share that started it).
fn deliver(hub: &mut QueueHub, batch: PickedBatch) {
    let unsent = match &hub.sender {
        Some(tx) => tx.send(batch).err().map(|mpsc::error::SendError(batch)| batch),
        None => Some(batch),
    };
    if let Some(batch) = unsent {
        hub.early_buffer.push(batch);
    }
}

/// Whether this platform can pick a whole folder.
pub const CAN_PICK_FOLDER: bool = true;

/// Whether this platform can send installed apps (Android: their APKs, as LocalSend does).
pub const CAN_PICK_APPS: bool = cfg!(target_os = "android");

/// The name and model of the phone a debug build on a computer draws (`GLIDESEND_DEV_PHONE`,
/// see devpage.rs); always `None` on a phone and in release builds.
fn played_phone() -> Option<(String, String)> {
    #[cfg(all(debug_assertions, not(target_os = "android")))]
    {
        crate::devpage::played_phone()
    }
    #[cfg(not(all(debug_assertions, not(target_os = "android"))))]
    {
        None
    }
}

/// Whether the screens are a phone's: Android, or a debug build drawing one.
pub fn draws_phone() -> bool {
    cfg!(target_os = "android") || played_phone().is_some()
}

/// Whether the App tile shows (installed apps can be sent).
pub fn picks_apps() -> bool {
    CAN_PICK_APPS || played_phone().is_some()
}

/// An installed app, for the App button.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct InstalledApp {
    pub label: String,
    pub package: String,
    /// The installed APK (the base APK of a split app).
    pub path: PathBuf,
    pub size: u64,
    #[serde(default)]
    pub system: bool,
    /// A small PNG, base64.
    #[serde(default)]
    pub icon: Option<String>,
}

/// The apps with a launcher icon, by name. Empty where apps cannot be sent.
pub async fn installed_apps() -> Vec<InstalledApp> {
    #[cfg(target_os = "android")]
    {
        let json = tokio::task::spawn_blocking(|| call_activity_returning_string("listGlideSendApps"))
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        let mut apps: Vec<InstalledApp> = serde_json::from_str(&json).unwrap_or_default();
        apps.sort_by_key(|a| a.label.to_lowercase());
        apps
    }
    #[cfg(not(target_os = "android"))]
    {
        Vec::new()
    }
}

/// An app's APK, named after the app ("Maps.apk"), ready to send.
pub async fn queue_app(app: &InstalledApp) -> Option<QueuedFile> {
    let base: String = app
        .label
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    let base = base.trim();
    let name = if base.is_empty() { format!("{}.apk", app.package) } else { format!("{base}.apk") };
    FileSource::from_path_with_name(app.path.clone(), name).await.ok().map(QueuedFile::new)
}

/// GlideSend's own APK, to give the app to a phone that does not have it: the installed APK, on
/// Android only ("Send GlideSend" is a phone's button). None elsewhere, and for an Android app
/// installed in parts, which no single file can install.
pub fn own_apk() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    {
        let path = with_activity(|env, activity| {
            let info = env
                .call_method(activity, "getApplicationInfo", "()Landroid/content/pm/ApplicationInfo;", &[])?
                .l()?;
            let splits = env.get_field(&info, "splitSourceDirs", "[Ljava/lang/String;")?.l()?;
            if !splits.is_null() {
                let splits: jni::objects::JObjectArray<'_> = splits.into();
                if env.get_array_length(&splits)? > 0 {
                    return Ok(None);
                }
            }
            let dir: jni::objects::JString<'_> =
                env.get_field(&info, "sourceDir", "Ljava/lang/String;")?.l()?.into();
            let dir: String = env.get_string(&dir)?.into();
            Ok(Some(PathBuf::from(dir)))
        })
        .flatten()?;
        path.is_file().then_some(path)
    }
    #[cfg(not(target_os = "android"))]
    {
        None
    }
}

/// GlideSend's own APK under the name it goes out with, ready to send or to share by link.
pub async fn queue_own_apk(name: String) -> Option<QueuedFile> {
    let path = own_apk()?;
    FileSource::from_path_with_name(path, name).await.ok().map(QueuedFile::new)
}

/// Opens Android's share sheet with GlideSend's own APK as `file_name` (Quick Share, Bluetooth,
/// a chat app...). Waits for the copy the sheet needs; true once the sheet is up. Off Android
/// there is no such sheet.
pub async fn share_own_app(file_name: &str, chooser_title: &str) -> bool {
    #[cfg(target_os = "android")]
    {
        let (name, title) = (file_name.to_string(), chooser_title.to_string());
        let asked = tokio::task::spawn_blocking(move || {
            call_activity_string_method("shareGlideSendApp", &[&name, &title]);
        })
        .await;
        if asked.is_err() {
            return false;
        }
        // Copying an APK of tens of MB takes well under a second; ten seconds is the limit.
        for _ in 0..100 {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            match call_activity_returning_string("glideSendAppShareAnswer").as_deref() {
                Some("copying") => {}
                Some("shown") => return true,
                other => {
                    eprintln!("glidesend share app: {}", other.unwrap_or("no answer"));
                    return false;
                }
            }
        }
        false
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (file_name, chooser_title);
        false
    }
}

/// True where the system has a share sheet GlideSend can hand its own APK to.
pub const CAN_SHARE_APP_SHEET: bool = cfg!(target_os = "android");

/// Picks files. On Android this opens the system picker; the files arrive later through
/// `init_platform_queue_channel` as one batch, read straight from their descriptors (no copy).
pub async fn pick_files() -> Vec<QueuedFile> {
    #[cfg(target_os = "android")]
    {
        launch_android_picker("launchGlideSendFilePicker")
    }

    #[cfg(not(target_os = "android"))]
    {
        let picked = rfd::AsyncFileDialog::new().pick_files().await.unwrap_or_default();
        queue_paths(picked.iter().map(|h| h.path().to_path_buf()).collect()).await
    }
}

/// Picks photos and videos (the Photo Picker on Android, a filtered file dialog elsewhere).
pub async fn pick_media() -> Vec<QueuedFile> {
    #[cfg(target_os = "android")]
    {
        launch_android_picker("launchGlideSendMediaPicker")
    }

    #[cfg(not(target_os = "android"))]
    {
        const MEDIA_EXTENSIONS: &[&str] = &[
            "jpg", "jpeg", "png", "gif", "heic", "heif", "webp", "bmp", "tif", "tiff", "raw", "dng", "mp4",
            "mov", "m4v", "avi", "mkv", "webm", "3gp",
        ];
        let picked = rfd::AsyncFileDialog::new()
            .add_filter("Photos & videos", MEDIA_EXTENSIONS)
            .pick_files()
            .await
            .unwrap_or_default();
        queue_paths(picked.iter().map(|h| h.path().to_path_buf()).collect()).await
    }
}

/// Picks a folder and queues every file in it as `folder/sub/file`, so the receiver keeps
/// the structure (LocalSend names folder files the same way).
pub async fn pick_folder() -> Vec<QueuedFile> {
    #[cfg(target_os = "android")]
    {
        launch_android_picker("launchGlideSendFolderPicker")
    }

    #[cfg(not(target_os = "android"))]
    {
        let Some(handle) = rfd::AsyncFileDialog::new().pick_folder().await else {
            return Vec::new();
        };
        let root = handle.path().to_path_buf();
        let entries =
            tokio::task::spawn_blocking(move || collect_folder_files(&root)).await.unwrap_or_default();
        let mut out = Vec::with_capacity(entries.len());
        for (path, rel_name) in entries {
            if let Ok(src) = FileSource::from_path_with_name(path, rel_name).await {
                out.push(QueuedFile::new(src));
            }
        }
        out
    }
}

/// Files and folders dragged in from Finder or handed over by the system: a file as itself,
/// a folder as every file in it named `folder/sub/file`, as the Folder button does.
#[cfg(not(target_os = "android"))]
pub async fn queue_dropped(paths: Vec<PathBuf>) -> Vec<QueuedFile> {
    let entries = tokio::task::spawn_blocking(move || {
        let mut entries = Vec::new();
        for path in paths {
            if path.is_dir() {
                entries
                    .extend(collect_folder_files(&path).into_iter().map(|(file, name)| (file, Some(name))));
            } else if path.is_file() {
                entries.push((path, None));
            }
        }
        entries
    })
    .await
    .unwrap_or_default();
    let mut out = Vec::with_capacity(entries.len());
    for (path, name) in entries {
        let source = match name {
            Some(name) => FileSource::from_path_with_name(path, name).await,
            None => FileSource::from_path(path).await,
        };
        if let Ok(src) = source {
            out.push(QueuedFile::new(src));
        }
    }
    out
}

/// Android: nothing is dragged in from a file manager; shared files come through the picker hub.
#[cfg(target_os = "android")]
pub async fn queue_dropped(_paths: Vec<PathBuf>) -> Vec<QueuedFile> {
    Vec::new()
}

#[cfg(not(target_os = "android"))]
async fn queue_paths(paths: Vec<PathBuf>) -> Vec<QueuedFile> {
    let mut out = Vec::with_capacity(paths.len());
    for path in paths {
        if let Ok(src) = FileSource::from_path(path).await {
            out.push(QueuedFile::new(src));
        }
    }
    out
}

/// Walks `root` without following symlinks and returns (path, "root/sub/file") pairs.
#[cfg(not(target_os = "android"))]
fn collect_folder_files(root: &Path) -> Vec<(PathBuf, String)> {
    let base = root.parent().unwrap_or(root);
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if file_type.is_dir() {
                stack.push(path);
            } else if file_type.is_file() && entry.file_name() != ".DS_Store" {
                let rel = path
                    .strip_prefix(base)
                    .unwrap_or(&path)
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                out.push((path, rel));
            }
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

#[cfg(target_os = "android")]
fn launch_android_picker(activity_method: &str) -> Vec<QueuedFile> {
    let _ = hub();
    call_activity_void_method(activity_method);
    Vec::new()
}

/// What to show for a set of saved files: the file itself when there is one, otherwise the
/// deepest folder that holds all of them (a sent folder keeps its structure, so files can sit in
/// subfolders of the save folder).
fn saved_location(paths: &[PathBuf]) -> Option<(PathBuf, bool)> {
    match paths {
        [] => None,
        [only] => Some((only.clone(), true)),
        [first, rest @ ..] => {
            let mut common = first.parent()?.to_path_buf();
            for path in rest {
                while !path.starts_with(&common) {
                    common = common.parent()?.to_path_buf();
                }
            }
            Some((common, false))
        }
    }
}

/// Explorer reads its arguments its own way: `/select,` must stay outside the quotes, and a
/// path with a comma splits unless it is quoted. Rust quotes an argument only when it has a
/// space, and then the whole of it ("/select,C:\a b.jpg"), which made Explorer open Documents
/// instead. Written as Explorer wants them.
#[cfg(windows)]
fn explorer_args(c: &mut std::process::Command, target: &Path, select: bool) {
    use std::os::windows::process::CommandExt;
    let path = target.display();
    c.raw_arg(if select { format!("/select,\"{path}\"") } else { format!("\"{path}\"") });
}

#[cfg(not(windows))]
#[cfg_attr(target_os = "android", allow(dead_code))]
fn explorer_args(c: &mut std::process::Command, target: &Path, select: bool) {
    let _ = (c, target, select);
}

/// Whether a file of a chat opens in its own app. On Android every file does: opening one there
/// runs nothing by itself (the system asks before it installs an APK). On a computer only photos,
/// videos, music and documents do; programs, installers, archives and unknown types are shown in
/// their folder.
pub fn opens_itself(path: &Path) -> bool {
    cfg!(target_os = "android") || is_media_or_document(path)
}

fn is_media_or_document(path: &Path) -> bool {
    path.file_name().and_then(|n| n.to_str()).is_some_and(|name| type_folder(name).is_some())
}

/// Opens one file of a chat in the app the system has for it. `Ok(false)`: the file is gone.
/// On Android `path` may also be an item kept open to the app (`content://…`), `name` tells its
/// type, and the answer comes later, there: `gone_message` is shown when the file is gone, and
/// its folder when no app opens it (`failure_message` when nothing opens that either).
pub fn open_saved_file(
    path: &Path,
    name: &str,
    chooser_title: &str,
    gone_message: &str,
    failure_message: &str,
) -> Result<bool, String> {
    #[cfg(target_os = "android")]
    {
        call_activity_string_method(
            "openGlideSendFile",
            &[&path.to_string_lossy(), name, chooser_title, gone_message, failure_message],
        );
        Ok(true)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (name, chooser_title, gone_message, failure_message);
        if !path.is_file() {
            return Ok(false);
        }
        let mut command = if cfg!(windows) {
            let mut c = std::process::Command::new("explorer");
            explorer_args(&mut c, path, false);
            c
        } else {
            let mut c =
                std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" });
            c.arg(path);
            c
        };
        let mut child = command.spawn().map_err(|e| e.to_string())?;
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(true)
    }
}

/// Shows received files in the system file manager: Finder (the file selected when there is
/// one), Explorer, the desktop's file manager, or on Android the Files app or any other file
/// manager the user picks (`chooser_title` heads that list). `failure_message` is shown on
/// Android when nothing can open it.
pub fn open_saved_location(
    paths: &[PathBuf],
    chooser_title: &str,
    failure_message: &str,
) -> Result<(), String> {
    let Some((target, is_file)) = saved_location(paths) else {
        return Ok(());
    };
    // A single file: its folder, where the platform cannot select the file itself.
    let folder = if is_file { target.parent().unwrap_or(&target) } else { &target };
    #[cfg(target_os = "android")]
    {
        call_activity_string_method(
            "openGlideSendFolder",
            &[&folder.to_string_lossy(), chooser_title, failure_message],
        );
        Ok(())
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (chooser_title, failure_message);
        let mut command = if cfg!(target_os = "macos") {
            let mut c = std::process::Command::new("open");
            // A folder whose name has an extension may be a bundle (X.app, X.pkg, X.prefPane,
            // sent as a folder): `open` would run or install it instead of showing it. Finder
            // shows it selected instead.
            if is_file || target.extension().is_some() {
                c.arg("-R");
            }
            c.arg(&target);
            c
        } else if cfg!(windows) {
            let mut c = std::process::Command::new("explorer");
            explorer_args(&mut c, &target, is_file);
            c
        } else {
            let mut c = std::process::Command::new("xdg-open");
            c.arg(folder);
            c
        };
        let mut child = command.spawn().map_err(|e| e.to_string())?;
        // Reap the helper when it exits, so it does not linger as a zombie process.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }
}

/// The system dark mode as Android last reported it (`None` until it does, and always on other
/// platforms, where the WebView's `prefers-color-scheme` already follows the system).
fn system_dark_sender() -> &'static watch::Sender<Option<bool>> {
    static SENDER: OnceLock<watch::Sender<Option<bool>>> = OnceLock::new();
    SENDER.get_or_init(|| watch::channel(None).0)
}

/// Follows the system dark mode, for the "System" theme. `MainActivity` reports it at start and
/// on every configuration change (it handles `uiMode` changes itself instead of re-creating).
pub fn system_dark_mode() -> watch::Receiver<Option<bool>> {
    system_dark_sender().subscribe()
}

/// The device's language tag ("ar-EG", "en-US"). Android reports it at start and on every
/// configuration change, with the dark mode; elsewhere it is read once from the system.
fn system_lang_sender() -> &'static watch::Sender<Option<String>> {
    static SENDER: OnceLock<watch::Sender<Option<String>>> = OnceLock::new();
    SENDER.get_or_init(|| {
        #[cfg(target_os = "android")]
        let first = None;
        #[cfg(not(target_os = "android"))]
        let first = sys_locale::get_locale();
        watch::channel(first).0
    })
}

/// Follows the device's language, for the "System" language.
pub fn system_language() -> watch::Receiver<Option<String>> {
    system_lang_sender().subscribe()
}

/// What other devices show under this device's name (LocalSend's `deviceModel`). On Android, the
/// name the phone goes by (Settings › About › Device name, the one Bluetooth and Quick Share
/// show) without its owner's name, with the maker in front: "Samsung S24 Ultra" for "Sam's
/// S24 Ultra". A phone with no name gives its maker and model, "Samsung SM-S928B".
pub fn device_model() -> String {
    if let Some((_, model)) = played_phone() {
        return model;
    }
    #[cfg(target_os = "android")]
    {
        let (maker, model) = (android_build_field("MANUFACTURER"), android_build_field("MODEL"));
        if let Some(label) = model_label(android_device_name().as_deref(), maker.as_deref(), model.as_deref())
        {
            return label;
        }
    }
    std::env::consts::OS.to_string()
}

/// What GlideSend showed before it read the device's name: the maker and model
/// ("Samsung SM-X730"). A saved model equal to it was never typed by anyone.
pub fn plain_device_model() -> Option<String> {
    #[cfg(target_os = "android")]
    return model_label(
        None,
        android_build_field("MANUFACTURER").as_deref(),
        android_build_field("MODEL").as_deref(),
    );
    #[cfg(not(target_os = "android"))]
    None
}

/// The label for a device from its name (`device_name`), maker and model; see [`device_model`].
/// Possessives are dropped from the name ("Sam's Tab S11" → "Tab S11"): the model part is
/// what tells devices apart, and the owner's name stays on the phone.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn model_label(name: Option<&str>, maker: Option<&str>, model: Option<&str>) -> Option<String> {
    let clean = |text: Option<&str>| text.map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
    let maker = clean(maker).map(|maker| {
        let mut chars = maker.chars();
        match chars.next() {
            Some(first) => first.to_uppercase().chain(chars).collect::<String>(),
            None => maker,
        }
    });
    let with_maker = |label: String| match &maker {
        Some(maker) if !label.to_lowercase().starts_with(&maker.to_lowercase()) => format!("{maker} {label}"),
        _ => label,
    };
    if let Some(name) = clean(name) {
        let without_owner = ["'s ", "\u{2019}s "]
            .iter()
            .filter_map(|mark| name.split_once(mark).map(|(_, rest)| rest.trim()))
            .find(|rest| !rest.is_empty())
            .map(str::to_string);
        return Some(with_maker(without_owner.unwrap_or(name)));
    }
    clean(model).map(with_maker).or(maker)
}

/// The device's name as Android shows it (`Settings.Global.DEVICE_NAME`, Android 7.1 and later),
/// readable without a permission.
#[cfg(target_os = "android")]
fn android_device_name() -> Option<String> {
    with_activity(|env, activity| {
        use jni::objects::JValue;
        let resolver = env
            .call_method(activity, "getContentResolver", "()Landroid/content/ContentResolver;", &[])?
            .l()?;
        let key = env.new_string("device_name")?;
        let value = env
            .call_static_method(
                "android/provider/Settings$Global",
                "getString",
                "(Landroid/content/ContentResolver;Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&resolver), JValue::Object(&key)],
            )?
            .l()?;
        if value.is_null() {
            return Ok(None);
        }
        let text: String = env.get_string(&value.into())?.into();
        Ok(Some(text))
    })
    .flatten()
}

#[cfg(target_os = "android")]
fn android_build_field(field: &str) -> Option<String> {
    let ctx = ndk_context::android_context();
    let vm = unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    let value = env.get_static_field("android/os/Build", field, "Ljava/lang/String;");
    let Ok(value) = value else {
        clear_java_exception(&env);
        return None;
    };
    let jstr: jni::objects::JString<'_> = value.l().ok()?.into();
    let text: String = env.get_string(&jstr).ok()?.into();
    let text = text.trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// A failed JNI call leaves its Java exception pending, and the next JNI call on this thread
/// would then abort the app. Log and clear it.
#[cfg(target_os = "android")]
fn clear_java_exception(env: &jni::JNIEnv<'_>) {
    if env.exception_check().unwrap_or(false) {
        let _ = env.exception_describe();
        let _ = env.exception_clear();
    }
}

/// Android's clipboard takes a text in one message to the system, which holds about 1 MB (2 bytes
/// a character): a longer text goes there as a link to a file holding it.
#[cfg(target_os = "android")]
const ANDROID_CLIP_TEXT_MAX: usize = 400 * 1024;

/// Puts a text of any length on the clipboard: as text, or on Android, past what its clipboard
/// takes as text, as a link to a file with the text, which apps paste as text. False where
/// neither worked.
pub fn copy_any_text(text: &str) -> bool {
    #[cfg(target_os = "android")]
    {
        if text.len() <= ANDROID_CLIP_TEXT_MAX && copy_text(text) {
            return true;
        }
        call_activity_strings("glideSendCopyLongText", &[text]).as_deref() == Some("ok")
    }
    #[cfg(not(target_os = "android"))]
    {
        copy_text(text)
    }
}

/// Puts `text` on the system clipboard. False where that did not work.
pub fn copy_text(text: &str) -> bool {
    #[cfg(target_os = "android")]
    {
        android_copy_text(text).is_some()
    }
    #[cfg(target_os = "macos")]
    {
        use std::io::Write;
        // pbcopy reads the bytes in the locale's encoding, which a GUI app may not have set.
        let child = std::process::Command::new("pbcopy")
            .env("LC_CTYPE", "UTF-8")
            .stdin(std::process::Stdio::piped())
            .spawn();
        let Ok(mut child) = child else {
            return false;
        };
        let written = child.stdin.take().is_some_and(|mut stdin| stdin.write_all(text.as_bytes()).is_ok());
        child.wait().is_ok_and(|status| status.success()) && written
    }
    #[cfg(windows)]
    {
        win_clipboard::set(text)
    }
    #[cfg(all(unix, not(target_os = "android"), not(target_os = "macos")))]
    {
        // Wayland, then X11: whichever clipboard tool the desktop has.
        let tools = [
            ("wl-copy", &[][..]),
            ("xclip", &["-selection", "clipboard"][..]),
            ("xsel", &["--clipboard", "--input"][..]),
        ];
        (x11_clipboard::needed() && x11_clipboard::set_text(text))
            || tools.iter().any(|(tool, args)| feed(tool, args, text))
            || linux_clipboard::set_text(text)
    }
}

/// Runs `tool` with `args`, writing `text` to it; whether it took it.
#[cfg(all(unix, not(target_os = "android"), not(target_os = "macos")))]
fn feed(tool: &str, args: &[&str], text: &str) -> bool {
    use std::io::Write;
    let Ok(mut child) = std::process::Command::new(tool)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return false;
    };
    let written = child.stdin.take().is_some_and(|mut stdin| stdin.write_all(text.as_bytes()).is_ok());
    child.wait().is_ok_and(|status| status.success()) && written
}

/// A second start of GlideSend on Windows or Linux asks the running one to bring its window
/// forward, as does a click on the Dock icon while the window is hidden on a Mac; main.rs does
/// that.
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub static SHOW_WINDOW: std::sync::LazyLock<tokio::sync::Notify> =
    std::sync::LazyLock::new(tokio::sync::Notify::new);

/// Windows starts a new process each time the app is opened. This keeps one GlideSend per user:
/// false means another one is running, which was asked to come forward, so this start should
/// quit. Mac opens an app only once by itself.
#[cfg(windows)]
pub fn first_instance() -> bool {
    use std::ffi::c_void;
    const ERROR_ALREADY_EXISTS: i32 = 183;
    const INFINITE: u32 = u32::MAX;
    const WAIT_OBJECT_0: u32 = 0;
    const ASFW_ANY: u32 = u32::MAX;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateEventW(
            attributes: *const c_void,
            manual_reset: i32,
            initial_state: i32,
            name: *const u16,
        ) -> *mut c_void;
        fn SetEvent(event: *mut c_void) -> i32;
        fn WaitForSingleObject(handle: *mut c_void, millis: u32) -> u32;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn AllowSetForegroundWindow(process_id: u32) -> i32;
    }

    // A named event in this user's session. Windows removes it when the last process holding
    // it ends, so a crash leaves nothing behind that would block the next start.
    let name: Vec<u16> = "Local\\dev.glidesend.app.show".encode_utf16().chain([0]).collect();
    // SAFETY: default security, auto-reset, not signalled; the name ends in NUL.
    let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) };
    if event.is_null() {
        // Cannot tell whether another one runs: start as usual.
        return true;
    }
    if std::io::Error::last_os_error().raw_os_error() == Some(ERROR_ALREADY_EXISTS) {
        // This start has the foreground (the user just opened it); let the running GlideSend
        // take it, then wake it.
        // SAFETY: plain calls on the event this process holds.
        unsafe {
            AllowSetForegroundWindow(ASFW_ANY);
            SetEvent(event);
        }
        return false;
    }
    // The handle stays open for the life of the process. A raw pointer cannot cross threads,
    // its address can.
    let event = event as usize;
    let _ = std::thread::Builder::new().name("show-window".into()).spawn(move || {
        // SAFETY: the handle is never closed, so it stays valid for this thread.
        while unsafe { WaitForSingleObject(event as *mut c_void, INFINITE) } == WAIT_OBJECT_0 {
            come_forward();
        }
    });
    true
}

/// Another start of GlideSend gave way to this one: the files the file manager gave it, if any,
/// come here, and the window comes forward.
#[cfg(any(windows, target_os = "linux"))]
fn come_forward() {
    hand_off_opened(crate::filemanager::take(&resolve_private_config_dir()));
    SHOW_WINDOW.notify_one();
}

/// Linux starts a new process each time the app is opened. This keeps one GlideSend per user:
/// false means another one is running, which was asked to come forward, so this start should
/// quit.
#[cfg(target_os = "linux")]
pub fn first_instance() -> bool {
    use std::os::linux::net::SocketAddrExt;
    use std::os::unix::net::{SocketAddr, UnixListener, UnixStream};

    // SAFETY: getuid cannot fail.
    let uid = unsafe { libc::getuid() };
    // An abstract socket has no file: it goes when the process ends, so a crash leaves nothing
    // behind that would block the next start. Any local user can reach one, so the name carries
    // the user id and both ends check who is on the other side.
    let Ok(addr) = SocketAddr::from_abstract_name(format!("dev.glidesend.app.show.{uid}")) else {
        return true;
    };
    match UnixListener::bind_addr(&addr) {
        Ok(listener) => {
            let _ = std::thread::Builder::new().name("show-window".into()).spawn(move || {
                for stream in listener.incoming().flatten() {
                    if peer_uid(&stream) == Some(uid) {
                        come_forward();
                    }
                }
            });
            true
        }
        // Held already: when it is this user's GlideSend, connecting is the request to come
        // forward. Held by someone else, it is not a GlideSend to give way to.
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse => {
            !UnixStream::connect_addr(&addr).is_ok_and(|stream| peer_uid(&stream) == Some(uid))
        }
        Err(_) => true,
    }
}

#[cfg(all(test, target_os = "linux"))]
mod first_instance_tests {
    #[test]
    fn a_second_start_gives_way_to_the_first_one() {
        assert!(super::first_instance(), "the first start runs");
        assert!(!super::first_instance(), "a second start of the same user gives way");
    }
}

/// The user id of the process at the other end of a local socket.
#[cfg(target_os = "linux")]
fn peer_uid(stream: &std::os::unix::net::UnixStream) -> Option<u32> {
    use std::os::fd::AsRawFd;
    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: cred and len describe a writable ucred of the size given, on an open socket.
    let ok = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    } == 0;
    ok.then_some(cred.uid)
}

/// The Windows clipboard, as Unicode text.
#[cfg(windows)]
mod win_clipboard {
    use std::ffi::c_void;
    const CF_UNICODETEXT: u32 = 13;
    const GMEM_MOVEABLE: u32 = 0x2;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn OpenClipboard(owner: isize) -> i32;
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
        fn SetClipboardData(format: u32, data: *mut c_void) -> *mut c_void;
        fn GetClipboardData(format: u32) -> *mut c_void;
        fn IsClipboardFormatAvailable(format: u32) -> i32;
        fn RegisterClipboardFormatW(name: *const u16) -> u32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalAlloc(flags: u32, bytes: usize) -> *mut c_void;
        fn GlobalLock(mem: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(mem: *mut c_void) -> i32;
        fn GlobalSize(mem: *mut c_void) -> usize;
        fn GlobalFree(mem: *mut c_void) -> *mut c_void;
    }

    /// Holds the clipboard open; closes it when dropped.
    struct Open;
    impl Open {
        fn new() -> Option<Self> {
            // Another app may hold it for a moment.
            for _ in 0..10 {
                // SAFETY: no owner window; paired with CloseClipboard in Drop.
                if unsafe { OpenClipboard(0) } != 0 {
                    return Some(Open);
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            None
        }
    }
    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: the clipboard was opened by `Open::new`.
            unsafe { CloseClipboard() };
        }
    }

    pub fn set(text: &str) -> bool {
        let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
        let Some(_open) = Open::new() else {
            return false;
        };
        // SAFETY: the memory is allocated for `wide`, filled while locked, and handed to the
        // clipboard, which owns it once SetClipboardData succeeds (freed here otherwise).
        unsafe {
            if EmptyClipboard() == 0 {
                return false;
            }
            let mem = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
            if mem.is_null() {
                return false;
            }
            let at = GlobalLock(mem).cast::<u16>();
            if at.is_null() {
                GlobalFree(mem);
                return false;
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), at, wide.len());
            GlobalUnlock(mem);
            if SetClipboardData(CF_UNICODETEXT, mem).is_null() {
                GlobalFree(mem);
                return false;
            }
        }
        true
    }

    /// The formats Windows documents for keeping a copy out of the clipboard history and other
    /// clipboard watchers: the first by being there at all, the others by holding 0.
    pub fn is_secret() -> bool {
        let format = |name: &str| {
            let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
            // SAFETY: `wide` is a NUL-terminated UTF-16 name.
            unsafe { RegisterClipboardFormatW(wide.as_ptr()) }
        };
        let Some(_open) = Open::new() else {
            return false;
        };
        // SAFETY: asks about a registered format; the clipboard is open.
        let there = |format: u32| format != 0 && unsafe { IsClipboardFormatAvailable(format) } != 0;
        if there(format("ExcludeClipboardContentFromMonitorProcessing")) {
            return true;
        }
        ["CanIncludeInClipboardHistory", "CanUploadToCloudClipboard"].iter().any(|name| {
            let format = format(name);
            if !there(format) {
                return false;
            }
            // SAFETY: the clipboard is open and keeps the handle; a DWORD is read while it is
            // locked, only when it is that long.
            unsafe {
                let mem = GetClipboardData(format);
                if mem.is_null() || GlobalSize(mem) < 4 {
                    return false;
                }
                let at = GlobalLock(mem).cast::<u32>();
                if at.is_null() {
                    return false;
                }
                let allowed = at.read_unaligned();
                GlobalUnlock(mem);
                allowed == 0
            }
        })
    }

    pub fn get() -> Option<String> {
        let _open = Open::new()?;
        // SAFETY: the clipboard is open; the handle stays the clipboard's; the text is read up
        // to its NUL while locked.
        unsafe {
            let mem = GetClipboardData(CF_UNICODETEXT);
            if mem.is_null() {
                return None;
            }
            let at = GlobalLock(mem).cast::<u16>();
            if at.is_null() {
                return None;
            }
            let mut len = 0;
            while *at.add(len) != 0 {
                len += 1;
            }
            let text = String::from_utf16_lossy(std::slice::from_raw_parts(at, len));
            GlobalUnlock(mem);
            Some(text)
        }
    }
}

/// The text on the system clipboard, if there is any.
pub fn clipboard_text() -> Option<String> {
    #[cfg(target_os = "android")]
    {
        android_clipboard_text()
    }
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("pbpaste").env("LC_CTYPE", "UTF-8").output().ok()?;
        let text = String::from_utf8(out.stdout).ok()?;
        (out.status.success() && !text.trim().is_empty()).then_some(text)
    }
    #[cfg(windows)]
    {
        win_clipboard::get().filter(|text| !text.trim().is_empty())
    }
    #[cfg(all(unix, not(target_os = "android"), not(target_os = "macos")))]
    {
        let tools: [(&str, &[&str]); 3] = [
            ("wl-paste", &["--no-newline"]),
            ("xclip", &["-selection", "clipboard", "-o"]),
            ("xsel", &["--clipboard", "--output"]),
        ];
        linux_clipboard::reading_tools(&tools)
            .iter()
            .find_map(|(tool, args)| {
                let out = std::process::Command::new(tool).args(*args).output().ok()?;
                let text = String::from_utf8(out.stdout).ok()?;
                (out.status.success() && !text.trim().is_empty()).then_some(text)
            })
            .or_else(|| linux_clipboard::text().filter(|text| !text.trim().is_empty()))
    }
}

/// Whether what is on the clipboard was marked as secret or not to be kept, as password managers
/// do when they copy a password. Each system has its own mark; an app that sets none cannot be
/// told apart.
pub fn clipboard_is_secret() -> bool {
    #[cfg(target_os = "android")]
    {
        android_clipboard_is_secret().unwrap_or(false)
    }
    #[cfg(target_os = "macos")]
    {
        // The marks of nspasteboard.org, which password managers on the Mac follow.
        mac_clipboard_has(&["org.nspasteboard.ConcealedType", "org.nspasteboard.TransientType"])
    }
    #[cfg(windows)]
    {
        win_clipboard::is_secret()
    }
    // KeePassXC, KDE's own apps and others follow KDE's hint.
    #[cfg(all(unix, not(target_os = "android"), not(target_os = "macos")))]
    {
        // Where nothing can say (the types cannot be listed), it may be
        // a password: not synced rather than sent.
        linux_clipboard_types().is_none_or(|types| types.iter().any(|t| t == "x-kde-passwordManagerHint"))
    }
}

/// Whether the clipboard holds files copied in a file manager. Their names or places come along
/// as text there, which is not a text somebody copied.
pub fn clipboard_holds_files() -> bool {
    #[cfg(target_os = "macos")]
    {
        mac_clipboard_has(&["public.file-url", "NSFilenamesPboardType"])
    }
    #[cfg(all(unix, not(target_os = "android"), not(target_os = "macos")))]
    {
        const FILES: [&str; 3] =
            ["text/uri-list", "x-special/gnome-copied-files", "application/x-kde-cutselection"];
        linux_clipboard_types().is_some_and(|types| types.iter().any(|t| FILES.contains(&t.as_str())))
    }
    // Windows gives no text for copied files, and Android's reading leaves them out
    // (`android_clipboard_text`).
    #[cfg(any(windows, target_os = "android"))]
    {
        false
    }
}

/// The types of what is on the clipboard; `None` where no tool here can list them.
#[cfg(all(unix, not(target_os = "android"), not(target_os = "macos")))]
fn linux_clipboard_types() -> Option<Vec<String>> {
    let tools: [(&str, &[&str]); 2] =
        [("wl-paste", &["--list-types"]), ("xclip", &["-selection", "clipboard", "-t", "TARGETS", "-o"])];
    linux_clipboard::reading_tools(&tools)
        .iter()
        .find_map(|(tool, args)| {
            let out = std::process::Command::new(tool).args(*args).output().ok()?;
            let types = String::from_utf8_lossy(&out.stdout).lines().map(|t| t.trim().to_owned()).collect();
            out.status.success().then_some(types)
        })
        .or_else(|| Some(linux_clipboard::types()).filter(|types| !types.is_empty()))
}

/// Whether what is on the clipboard came with one of `kinds` (pasteboard types).
#[cfg(target_os = "macos")]
fn mac_clipboard_has(kinds: &[&str]) -> bool {
    use objc2::rc::{autoreleasepool, Retained};
    use objc2::runtime::AnyObject;
    use objc2::{class, msg_send};
    use objc2_foundation::NSString;
    autoreleasepool(|_| {
        // SAFETY: `generalPasteboard` and `types` take nothing and return an object or nil;
        // `types` is an NSArray of NSString, which `containsObject:` may be asked about.
        unsafe {
            let board: Option<Retained<AnyObject>> = msg_send![class!(NSPasteboard), generalPasteboard];
            let Some(board) = board else {
                return false;
            };
            let types: Option<Retained<AnyObject>> = msg_send![&*board, types];
            let Some(types) = types else {
                return false;
            };
            kinds.iter().any(|mark| {
                let mark = NSString::from_str(mark);
                let held: bool = msg_send![&*types, containsObject: &*mark];
                held
            })
        }
    })
}

/// The copied text, asked for off the thread that draws: the answer may come through that one
/// (Linux without clipboard tools).
pub async fn clipboard_text_later() -> Option<String> {
    if cfg!(target_os = "android") {
        return clipboard_text();
    }
    tokio::task::spawn_blocking(clipboard_text).await.ok().flatten()
}

/// A picture on the system clipboard, as its file bytes and MIME type: where the WebView does
/// not hand a pasted picture to the page (WebKitGTK on Linux). Elsewhere the page has it.
#[cfg(all(unix, not(target_os = "android"), not(target_os = "macos")))]
pub fn clipboard_picture() -> Option<(Vec<u8>, String)> {
    let run = |tool: &str, args: &[&str]| -> Option<Vec<u8>> {
        let out = std::process::Command::new(tool).args(args).output().ok()?;
        (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
    };
    // What the clipboard offers, then the first picture type in it, PNG first.
    let tools: [(&str, &[&str], &[&str]); 2] = [
        ("wl-paste", &["--list-types"], &["--no-newline", "--type"]),
        (
            "xclip",
            &["-selection", "clipboard", "-t", "TARGETS", "-o"],
            &["-selection", "clipboard", "-o", "-t"],
        ),
    ];
    let picture = |types: &str| -> Option<String> {
        let mut pictures: Vec<&str> =
            types.lines().map(str::trim).filter(|t| t.starts_with("image/")).collect();
        pictures.sort_by_key(|t| *t != "image/png");
        pictures.first().map(|t| t.to_string())
    };
    linux_clipboard::reading_tools(&tools)
        .iter()
        .find_map(|(tool, list, read)| {
            let mime = picture(&String::from_utf8(run(tool, list)?).ok()?)?;
            let mut args = read.to_vec();
            args.push(&mime);
            Some((run(tool, &args)?, mime))
        })
        .or_else(|| {
            let mime = picture(&linux_clipboard::types().join("\n"))?;
            Some((linux_clipboard::contents(&mime)?, mime))
        })
}

/// The link a message holds, when the whole message is one http(s) link.
pub fn link_in(text: &str) -> Option<&str> {
    let t = text.trim();
    let lower = t.get(..8).unwrap_or(t).to_ascii_lowercase();
    let web = lower.starts_with("http://") || lower.starts_with("https://");
    (web && t.len() > 8 && t.len() <= 4096 && !t.chars().any(char::is_whitespace)).then_some(t)
}

/// Opens a link from a message in the browser. Only http(s) links: a message comes from
/// another device and could name anything.
pub fn open_link(text: &str) -> bool {
    let Some(url) = link_in(text) else {
        return false;
    };
    #[cfg(target_os = "android")]
    {
        android_open_link(url).is_some()
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(url).status().is_ok_and(|s| s.success())
    }
    #[cfg(windows)]
    {
        // ShellExecute opens it in the default browser; no command line is parsed.
        #[link(name = "shell32")]
        unsafe extern "system" {
            fn ShellExecuteW(
                hwnd: isize,
                op: *const u16,
                file: *const u16,
                params: *const u16,
                dir: *const u16,
                show: i32,
            ) -> isize;
        }
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let (op, file) = (wide("open"), wide(url));
        // SAFETY: both strings are NUL-terminated UTF-16 that live through the call.
        let code =
            unsafe { ShellExecuteW(0, op.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), 1) };
        code > 32
    }
    #[cfg(all(unix, not(target_os = "android"), not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(url)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .is_ok()
    }
}

/// Runs `f` with a JNI environment and the activity, clearing any Java exception it leaves.
#[cfg(target_os = "android")]
fn with_activity<T>(
    f: impl for<'a> FnOnce(&mut jni::JNIEnv<'a>, &jni::objects::JObject<'a>) -> jni::errors::Result<T>,
) -> Option<T> {
    let ctx = ndk_context::android_context();
    let vm = unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    let activity =
        std::mem::ManuallyDrop::new(unsafe { jni::objects::JObject::from_raw(ctx.context().cast()) });
    let result = f(&mut env, &activity);
    if result.is_err() {
        clear_java_exception(&env);
    }
    result.ok()
}

/// Calls `method_name()` on the activity and returns the string it gives back.
#[cfg(target_os = "android")]
fn call_activity_returning_string(method_name: &str) -> Option<String> {
    with_activity(|env, activity| {
        let value = env.call_method(activity, method_name, "()Ljava/lang/String;", &[])?.l()?;
        let jstr: jni::objects::JString<'_> = value.into();
        let text: String = env.get_string(&jstr)?.into();
        Ok(text)
    })
}

#[cfg(target_os = "android")]
fn clipboard_manager<'a>(
    env: &mut jni::JNIEnv<'a>,
    activity: &jni::objects::JObject<'a>,
) -> jni::errors::Result<jni::objects::JObject<'a>> {
    let name = env.new_string("clipboard")?;
    env.call_method(
        activity,
        "getSystemService",
        "(Ljava/lang/String;)Ljava/lang/Object;",
        &[jni::objects::JValue::Object(&name)],
    )?
    .l()
}

#[cfg(target_os = "android")]
fn android_copy_text(text: &str) -> Option<()> {
    use jni::objects::JValue;
    with_activity(|env, activity| {
        let manager = clipboard_manager(env, activity)?;
        let label = env.new_string("GlideSend")?;
        let value = env.new_string(text)?;
        let clip = env
            .call_static_method(
                "android/content/ClipData",
                "newPlainText",
                "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;",
                &[JValue::Object(&label), JValue::Object(&value)],
            )?
            .l()?;
        env.call_method(
            &manager,
            "setPrimaryClip",
            "(Landroid/content/ClipData;)V",
            &[JValue::Object(&clip)],
        )?;
        Ok(())
    })
}

/// `ClipDescription.EXTRA_IS_SENSITIVE`, which password managers set (Android 13 names it; the
/// mark works before). The description alone is read, so Android shows no "pasted" note for it.
#[cfg(target_os = "android")]
fn android_clipboard_is_secret() -> Option<bool> {
    use jni::objects::JValue;
    with_activity(|env, activity| {
        let manager = clipboard_manager(env, activity)?;
        let about = env
            .call_method(&manager, "getPrimaryClipDescription", "()Landroid/content/ClipDescription;", &[])?
            .l()?;
        if about.is_null() {
            return Ok(false);
        }
        let extras = env.call_method(&about, "getExtras", "()Landroid/os/PersistableBundle;", &[])?.l()?;
        if extras.is_null() {
            return Ok(false);
        }
        let mark = env.new_string("android.content.extra.IS_SENSITIVE")?;
        env.call_method(
            &extras,
            "getBoolean",
            "(Ljava/lang/String;Z)Z",
            &[JValue::Object(&mark), JValue::Bool(0)],
        )?
        .z()
    })
}

#[cfg(target_os = "android")]
fn android_clipboard_text() -> Option<String> {
    use jni::objects::{JString, JValue};
    with_activity(|env, activity| {
        let manager = clipboard_manager(env, activity)?;
        let clip = env.call_method(&manager, "getPrimaryClip", "()Landroid/content/ClipData;", &[])?.l()?;
        if clip.is_null() || env.call_method(&clip, "getItemCount", "()I", &[])?.i()? < 1 {
            return Ok(None);
        }
        let item = env
            .call_method(&clip, "getItemAt", "(I)Landroid/content/ClipData$Item;", &[JValue::Int(0)])?
            .l()?;
        // The text itself. An item without one is a link to what was copied: a long text is read
        // through it, but a file or a picture would only give its address as if it were a text.
        let mut chars = env.call_method(&item, "getText", "()Ljava/lang/CharSequence;", &[])?.l()?;
        if chars.is_null() {
            let about =
                env.call_method(&clip, "getDescription", "()Landroid/content/ClipDescription;", &[])?.l()?;
            let plain = env.new_string("text/plain")?;
            let is_text = !about.is_null()
                && env
                    .call_method(&about, "hasMimeType", "(Ljava/lang/String;)Z", &[JValue::Object(&plain)])?
                    .z()?;
            if !is_text {
                return Ok(None);
            }
            chars = env
                .call_method(
                    &item,
                    "coerceToText",
                    "(Landroid/content/Context;)Ljava/lang/CharSequence;",
                    &[JValue::Object(activity)],
                )?
                .l()?;
        }
        if chars.is_null() {
            return Ok(None);
        }
        let jstr: JString<'_> = env.call_method(&chars, "toString", "()Ljava/lang/String;", &[])?.l()?.into();
        let text: String = env.get_string(&jstr)?.into();
        Ok((!text.trim().is_empty()).then_some(text))
    })
    .flatten()
}

/// A picture copied in another app: the copy `ImagePaste.kt` made of it, and its MIME type.
/// Blocks while it is copied: run it off the screen's thread.
#[cfg(target_os = "android")]
pub fn android_copied_picture() -> Option<(PathBuf, String)> {
    let answer = call_activity_strings("glideSendCopiedPicture", &[])?;
    let (mime, path) = answer.split_once('\n')?;
    Some((PathBuf::from(path), mime.to_string()))
}

#[cfg(target_os = "android")]
fn android_open_link(url: &str) -> Option<()> {
    android_start("android.intent.action.VIEW", url)
}

/// Whether Android lets GlideSend use the camera (`Context.checkSelfPermission`); `None` where
/// there is no such permission to ask about.
pub fn camera_allowed() -> Option<bool> {
    #[cfg(target_os = "android")]
    return with_activity(|env, activity| {
        use jni::objects::JValue;
        const PERMISSION_GRANTED: i32 = 0;
        let name = env.new_string("android.permission.CAMERA")?;
        let answer = env
            .call_method(activity, "checkSelfPermission", "(Ljava/lang/String;)I", &[JValue::Object(&name)])?
            .i()?;
        Ok(answer == PERMISSION_GRANTED)
    });
    #[cfg(not(target_os = "android"))]
    None
}

/// Asks Android for the Camera permission (its own prompt, through `MainActivity`) and waits
/// for the answer: true once allowed. A prompt dismissed with Back is a no. Off Android there is
/// nothing to ask.
pub async fn ask_camera() -> bool {
    #[cfg(target_os = "android")]
    {
        call_activity_void_method("askGlideSendCamera");
        // A person may take a while to answer; after two minutes it counts as a no.
        for _ in 0..1200 {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            match call_activity_returning_string("glideSendCameraAnswer").as_deref() {
                Some("asking") => {}
                Some("granted") => return true,
                _ => return false,
            }
        }
        false
    }
    #[cfg(not(target_os = "android"))]
    true
}

/// Asks for the microphone before a voice message is recorded: on Android the app asks for the
/// Microphone permission itself (wry would take a dismissed prompt for yes, as with the camera).
/// Elsewhere the WebView or the system asks when the page starts recording.
pub async fn ask_microphone() -> bool {
    #[cfg(target_os = "android")]
    {
        call_activity_void_method("askGlideSendMic");
        for _ in 0..1200 {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            match call_activity_returning_string("glideSendMicAnswer").as_deref() {
                Some("asking") => {}
                Some("granted") => return true,
                _ => return false,
            }
        }
        false
    }
    #[cfg(not(target_os = "android"))]
    true
}

/// Asks for the Storage permission, which Android 10 and older want before an app saves into
/// Download; later versions allow it without. A prompt dismissed with Back is a no.
pub async fn ask_storage() -> bool {
    #[cfg(target_os = "android")]
    {
        call_activity_void_method("askGlideSendStorage");
        for _ in 0..1200 {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            match call_activity_returning_string("glideSendStorageAnswer").as_deref() {
                Some("asking") => {}
                Some("granted") => return true,
                _ => return false,
            }
        }
        false
    }
    #[cfg(not(target_os = "android"))]
    true
}

/// Android: the GlideSend folder in one that all apps share, "Download" or "Pictures". Android
/// says where those are: a work profile, or another user of the phone, has its own, and may not
/// open the ones at /storage/emulated/0.
#[cfg(target_os = "android")]
fn public_folder(kind: &str) -> PathBuf {
    let shared = call_activity_strings("glideSendPublicFolder", &[kind])
        .filter(|dir| dir.starts_with('/'))
        .unwrap_or_else(|| format!("/storage/emulated/0/{kind}"));
    Path::new(&shared).join("GlideSend")
}

/// Android: Download/GlideSend, made if need be, where received files go. `None` while Android
/// lets this app save nowhere but inside itself ([`ask_storage`]).
pub fn public_downloads() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    {
        let dir = public_folder("Download");
        let allowed = call_activity_strings("glideSendStorageAllowed", &[]).as_deref() != Some("no");
        (allowed && std::fs::create_dir_all(&dir).is_ok()).then_some(dir)
    }
    #[cfg(not(target_os = "android"))]
    None
}

/// Whether GlideSend is recording a voice message: on Linux the page gets the microphone only
/// then ([`allow_microphone`]).
static MIC_WANTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Says whether a voice message is being recorded (see [`MIC_WANTED`]).
pub fn want_microphone(on: bool) {
    MIC_WANTED.store(on, std::sync::atomic::Ordering::SeqCst);
    // The screen stays on meanwhile: nobody touches it while talking, and once it is off Android
    // gives the app only silence.
    #[cfg(target_os = "android")]
    let _ = call_activity_strings("glideSendKeepScreenOn", &[if on { "1" } else { "0" }]);
}

/// Linux: turns on WebKitGTK's media stream for the page and answers its microphone requests:
/// yes while GlideSend is recording a voice message, no otherwise (and no to the camera and the
/// screen, which the page never asks for). Without this WebKitGTK refuses every request.
#[cfg(all(target_os = "linux", feature = "desktop"))]
pub fn allow_microphone() {
    use dioxus::desktop::wry::WebViewExtUnix as _;
    use webkit2gtk::glib::object::Cast as _;
    use webkit2gtk::{
        PermissionRequestExt as _, SettingsExt as _, UserMediaPermissionRequest,
        UserMediaPermissionRequestExt as _, WebViewExt as _,
    };
    let view = dioxus::desktop::window().webview.webview();
    if let Some(settings) = view.settings() {
        settings.set_enable_media_stream(true);
    }
    view.connect_permission_request(|_, request| {
        let Some(media) = request.downcast_ref::<UserMediaPermissionRequest>() else {
            return false;
        };
        let audio_only = media.is_for_audio_device() && !media.is_for_video_device();
        if audio_only && MIC_WANTED.load(std::sync::atomic::Ordering::SeqCst) {
            request.allow();
        } else {
            request.deny();
        }
        true
    });
}

/// Opens GlideSend's page in Android's settings (App info), where its permissions are allowed.
pub fn open_app_settings() -> bool {
    #[cfg(target_os = "android")]
    return with_activity(|env, activity| {
        let package: jni::objects::JString<'_> =
            env.call_method(activity, "getPackageName", "()Ljava/lang/String;", &[])?.l()?.into();
        let package: String = env.get_string(&package)?.into();
        Ok(package)
    })
    .and_then(|package| {
        android_start("android.settings.APPLICATION_DETAILS_SETTINGS", &format!("package:{package}"))
    })
    .is_some();
    #[cfg(not(target_os = "android"))]
    false
}

/// Starts what Android has for `action` on `uri`, in a task of its own.
#[cfg(target_os = "android")]
fn android_start(action: &str, uri: &str) -> Option<()> {
    use jni::objects::JValue;
    const FLAG_ACTIVITY_NEW_TASK: i32 = 0x1000_0000;
    with_activity(|env, activity| {
        let text = env.new_string(uri)?;
        let uri = env
            .call_static_method(
                "android/net/Uri",
                "parse",
                "(Ljava/lang/String;)Landroid/net/Uri;",
                &[JValue::Object(&text)],
            )?
            .l()?;
        let action = env.new_string(action)?;
        let intent = env.new_object(
            "android/content/Intent",
            "(Ljava/lang/String;Landroid/net/Uri;)V",
            &[JValue::Object(&action), JValue::Object(&uri)],
        )?;
        env.call_method(
            &intent,
            "addFlags",
            "(I)Landroid/content/Intent;",
            &[JValue::Int(FLAG_ACTIVITY_NEW_TASK)],
        )?;
        env.call_method(
            activity,
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(&intent)],
        )?;
        Ok(())
    })
}

/// Small UI preferences (language, theme), one file each in the private config dir.
pub fn load_pref(config_dir: &Path, key: &str) -> Option<String> {
    let raw = std::fs::read_to_string(config_dir.join(format!("pref-{key}.txt"))).ok()?;
    let value = raw.trim();
    (!value.is_empty()).then(|| value.to_string())
}

pub fn save_pref(config_dir: &Path, key: &str, value: &str) {
    if let Err(e) = crate::keep::replace(&config_dir.join(format!("pref-{key}.txt")), value) {
        tracing::warn!("the setting {key} was not saved: {e}");
    }
}

#[cfg(target_os = "android")]
pub(crate) fn call_activity_void_method(method_name: &str) {
    let ctx = ndk_context::android_context();
    let Ok(vm) = (unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }) else {
        return;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return;
    };
    let activity =
        std::mem::ManuallyDrop::new(unsafe { jni::objects::JObject::from_raw(ctx.context().cast()) });
    if env.call_method(&*activity, method_name, "()V", &[]).is_err() {
        clear_java_exception(&env);
    }
}

/// Calls `method_name(String, String, ...)` on the activity (returning void).
#[cfg(target_os = "android")]
fn call_activity_string_method(method_name: &str, args: &[&str]) {
    let ctx = ndk_context::android_context();
    let Ok(vm) = (unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }) else {
        return;
    };
    let Ok(mut env) = vm.attach_current_thread() else {
        return;
    };
    let activity =
        std::mem::ManuallyDrop::new(unsafe { jni::objects::JObject::from_raw(ctx.context().cast()) });
    let mut strings = Vec::with_capacity(args.len());
    for arg in args {
        match env.new_string(arg) {
            Ok(s) => strings.push(s),
            Err(_) => {
                clear_java_exception(&env);
                return;
            }
        }
    }
    let values: Vec<jni::objects::JValue<'_, '_>> =
        strings.iter().map(|s| jni::objects::JValue::Object(s)).collect();
    let signature = format!("({})V", "Ljava/lang/String;".repeat(args.len()));
    if env.call_method(&*activity, method_name, &signature, &values).is_err() {
        clear_java_exception(&env);
    }
}

/// Calls `method_name(String, ...)` on the activity and returns the string it gives back.
#[cfg(target_os = "android")]
pub(crate) fn call_activity_strings(method_name: &str, args: &[&str]) -> Option<String> {
    with_activity(|env, activity| {
        let mut strings = Vec::with_capacity(args.len());
        for arg in args {
            strings.push(env.new_string(arg)?);
        }
        let values: Vec<jni::objects::JValue<'_, '_>> =
            strings.iter().map(|s| jni::objects::JValue::Object(s)).collect();
        let signature = format!("({})Ljava/lang/String;", "Ljava/lang/String;".repeat(args.len()));
        let value = env.call_method(activity, method_name, &signature, &values)?.l()?;
        if value.is_null() {
            return Ok(String::new());
        }
        let jstr: jni::objects::JString<'_> = value.into();
        let text: String = env.get_string(&jstr)?.into();
        // Each call may run on a long-lived worker thread: free the local references now.
        for s in strings {
            env.delete_local_ref(s)?;
        }
        env.delete_local_ref(jstr)?;
        Ok(text)
    })
}

#[cfg(target_os = "android")]
fn query_android_files_dir_via_jni() -> Option<PathBuf> {
    let ctx = ndk_context::android_context();
    let vm = unsafe { jni::JavaVM::from_raw(ctx.vm().cast()) }.ok()?;
    let mut env = vm.attach_current_thread().ok()?;
    let context_obj =
        std::mem::ManuallyDrop::new(unsafe { jni::objects::JObject::from_raw(ctx.context().cast()) });
    let files_dir_obj = match env.call_method(&*context_obj, "getFilesDir", "()Ljava/io/File;", &[]) {
        Ok(value) => value.l().ok()?,
        Err(_) => {
            clear_java_exception(&env);
            return None;
        }
    };
    let path_obj = match env.call_method(files_dir_obj, "getAbsolutePath", "()Ljava/lang/String;", &[]) {
        Ok(value) => value.l().ok()?,
        Err(_) => {
            clear_java_exception(&env);
            return None;
        }
    };
    let path_jstr: jni::objects::JString<'_> = path_obj.into();
    let path_str: String = env.get_string(&path_jstr).ok()?.into();
    Some(PathBuf::from(path_str))
}

/// Hands `path`, the copy of the diagnostic log in the config folder's `diag/`, to another app
/// through Android's share sheet. False where there is none (the desktops save it instead).
pub fn share_log(path: &Path, chooser_title: &str) -> bool {
    #[cfg(target_os = "android")]
    {
        call_activity_string_method("shareGlideSendLog", &[&path.to_string_lossy(), chooser_title]);
        true
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (path, chooser_title);
        false
    }
}

/// "Turn off Receive" was tapped under the service's notification.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_dev_glidesend_app_Notifier_nativeTurnOffReceive<'local>(
    _env: jni::JNIEnv<'local>,
    _class: jni::objects::JClass<'local>,
) {
    RECEIVE_OFF.notify_one();
}

/// "Exit" was tapped under the service's notification. Receive is saved as off before Kotlin ends
/// the process, so GlideSend opens next time with Receive off and stays unseen until then. Written
/// here, at once, rather than by the UI's task, which the end of the process would cut short.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_dev_glidesend_app_Notifier_nativeBeforeExit<'local>(
    _env: jni::JNIEnv<'local>,
    _class: jni::objects::JClass<'local>,
) {
    tracing::info!("notification: Exit tapped; Receive saved as off, every process ends");
    save_pref(&resolve_private_config_dir(), "receive", "off");
}

/// Accept or Decline under a request's notification: the request is answered, the app stays
/// where it is.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_dev_glidesend_app_Notifier_nativeAnswerRequest<'local>(
    _env: jni::JNIEnv<'local>,
    _class: jni::objects::JClass<'local>,
    request: jni::sys::jlong,
    accept: jni::sys::jboolean,
) {
    tracing::info!(accept = accept != 0, "notification: a request answered there");
    if let Ok(request) = u64::try_from(request) {
        answer_from_notice(request, accept != 0);
    }
}

/// A text typed under a notification's Reply, for the device `peer` the notification is about.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_dev_glidesend_app_Notifier_nativeReply<'local>(
    mut env: jni::JNIEnv<'local>,
    _class: jni::objects::JClass<'local>,
    peer: jni::objects::JString<'local>,
    text: jni::objects::JString<'local>,
) {
    let peer = env.get_string(&peer).map(String::from);
    let text = env.get_string(&text).map(String::from);
    match (peer, text) {
        (Ok(peer), Ok(text)) => {
            tracing::info!("notification: a reply typed there");
            reply_from_notice(peer, text);
        }
        _ => clear_java_exception(&env),
    }
}

/// A reply typed under a notification while GlideSend was not running, given back as the app
/// opens from the note that said so.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_dev_glidesend_app_Notifier_nativeUnsentReply<'local>(
    mut env: jni::JNIEnv<'local>,
    _class: jni::objects::JClass<'local>,
    peer: jni::objects::JString<'local>,
    text: jni::objects::JString<'local>,
) {
    let peer = env.get_string(&peer).map(String::from);
    let text = env.get_string(&text).map(String::from);
    match (peer, text) {
        (Ok(peer), Ok(text)) => {
            tracing::info!("notification: a reply that was not sent goes to its chat");
            UNSENT_REPLIES.lock().unwrap_or_else(|p| p.into_inner()).push((peer, text));
        }
        _ => clear_java_exception(&env),
    }
}

/// A tap on one of GlideSend's notifications opened the app: the chat with `peer` opens.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_dev_glidesend_app_Notifier_nativeOnOpenChat<'local>(
    mut env: jni::JNIEnv<'local>,
    _class: jni::objects::JClass<'local>,
    peer: jni::objects::JString<'local>,
) {
    match env.get_string(&peer).map(String::from) {
        Ok(peer) => {
            tracing::info!("notification tapped: opening a chat");
            request_chat(peer)
        }
        Err(_) => clear_java_exception(&env),
    }
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_dev_glidesend_app_ZeroCopyPickerBridge_nativeOnNightModeChanged<'local>(
    _env: jni::JNIEnv<'local>,
    _class: jni::objects::JClass<'local>,
    night: jni::sys::jboolean,
) {
    system_dark_sender().send_replace(Some(night != 0));
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_dev_glidesend_app_ZeroCopyPickerBridge_nativeOnLanguageChanged<'local>(
    mut env: jni::JNIEnv<'local>,
    _class: jni::objects::JClass<'local>,
    tag: jni::objects::JString<'local>,
) {
    let Ok(tag) = env.get_string(&tag).map(String::from) else {
        clear_java_exception(&env);
        return;
    };
    if !tag.is_empty() {
        system_lang_sender().send_replace(Some(tag));
    }
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_dev_glidesend_app_ZeroCopyPickerBridge_nativeInitPrivateDir<'local>(
    mut env: jni::JNIEnv<'local>,
    _class: jni::objects::JClass<'local>,
    files_dir: jni::objects::JString<'local>,
) {
    if let Ok(s) = env.get_string(&files_dir) {
        let dir = PathBuf::from(String::from(s));
        if let Ok(mut guard) = hub().lock() {
            guard.private_files_dir = Some(dir);
        }
    }
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_dev_glidesend_app_ZeroCopyPickerBridge_nativeOnMediaPicked<'local>(
    mut env: jni::JNIEnv<'local>,
    _class: jni::objects::JClass<'local>,
    raw_fd: jni::sys::jint,
    display_name: jni::objects::JString<'local>,
    size_bytes: jni::sys::jlong,
    mime_type: jni::objects::JString<'local>,
    origin: jni::objects::JString<'local>,
) {
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::sync::Arc;

    if raw_fd < 0 {
        return;
    }

    // SAFETY: `ZeroCopyPickerBridge.kt` calls `pfd.detachFd()` on a background thread.
    let owned_fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };

    let name: String =
        env.get_string(&display_name).map(Into::into).unwrap_or_else(|_| "media.bin".to_string());
    let mime: String =
        env.get_string(&mime_type).map(Into::into).unwrap_or_else(|_| "application/octet-stream".to_string());
    let size = u64::try_from(size_bytes).unwrap_or(0);

    // Where it was picked, when the app keeps that open: forwarded from there after a restart.
    let origin: String = env.get_string(&origin).map(Into::into).unwrap_or_default();

    let source = FileSource::AndroidFd { fd: Arc::new(owned_fd), display_name: name, size, mime_type: mime };
    let file = QueuedFile::new(source);
    enqueue_from_jni(if origin.is_empty() { file } else { file.with_origin(origin) });
}

/// A picture the keyboard pasted into a chat's message field, kept by `ImagePaste.kt` at
/// `path`: it goes to the chat on screen.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_dev_glidesend_app_ImagePaste_nativeOnImagePasted<'local>(
    mut env: jni::JNIEnv<'local>,
    _class: jni::objects::JClass<'local>,
    path: jni::objects::JString<'local>,
    mime_type: jni::objects::JString<'local>,
) {
    let (Ok(path), Ok(mime)) =
        (env.get_string(&path).map(String::from), env.get_string(&mime_type).map(String::from))
    else {
        clear_java_exception(&mut env);
        return;
    };
    let file = crate::paste::as_file(PathBuf::from(path), &mime);
    if let Ok(mut guard) = hub().lock() {
        deliver(&mut guard, PickedBatch { files: vec![file], pasted: true, ..Default::default() });
    }
}

/// A line from the picker for the log (why a picked item was not kept open, say).
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_dev_glidesend_app_ZeroCopyPickerBridge_nativeNote<'local>(
    mut env: jni::JNIEnv<'local>,
    _class: jni::objects::JClass<'local>,
    text: jni::objects::JString<'local>,
) {
    if let Ok(text) = env.get_string(&text) {
        tracing::info!("picker: {}", String::from(text));
    }
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_dev_glidesend_app_ZeroCopyPickerBridge_nativeOnBatchDone<'local>(
    mut env: jni::JNIEnv<'local>,
    _class: jni::objects::JClass<'local>,
    from_picker: jni::sys::jboolean,
    target: jni::objects::JString<'local>,
    failed: jni::sys::jint,
    cut_at: jni::sys::jint,
) {
    let to = share_target(&mut env, &target);
    let count = |n: jni::sys::jint| usize::try_from(n).unwrap_or(0);
    finish_batch(from_picker != 0, to, count(failed), count(cut_at));
}

/// The device a share was sent to from the share sheet: `None` for "" (none picked there).
#[cfg(target_os = "android")]
fn share_target(env: &mut jni::JNIEnv<'_>, target: &jni::objects::JString<'_>) -> Option<String> {
    match env.get_string(target).map(String::from) {
        Ok(key) => Some(key.trim().to_string()).filter(|k| !k.is_empty()),
        Err(_) => {
            clear_java_exception(env);
            None
        }
    }
}

/// A tap on the dark Receive tile in Quick Settings opened the app.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_dev_glidesend_app_ReceiveTile_nativeTurnOnReceive<'local>(
    _env: jni::JNIEnv<'local>,
    _class: jni::objects::JClass<'local>,
) {
    tracing::info!("Quick Settings: the Receive tile turned Receive on");
    RECEIVE_ON.notify_one();
}

/// GlideSend's screen is in front again (`Notifier.onScreen`).
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_dev_glidesend_app_Notifier_nativeOnScreen<'local>(
    _env: jni::JNIEnv<'local>,
    _class: jni::objects::JClass<'local>,
) {
    ON_SCREEN_AGAIN.notify_one();
}

/// Offers `targets` (device key and name, the first first) in Android's share sheet and on the
/// held app icon. Elsewhere nothing is done.
pub fn offer_share_targets(targets: &[(String, String)]) {
    #[cfg(target_os = "android")]
    call_activity_string_method("setGlideSendShareTargets", &[&share_target_lines(targets)]);
    #[cfg(not(target_os = "android"))]
    let _ = targets;
}

/// One line per device, its key and its name split by a tab (ShareTargets.kt reads it); tabs
/// and line breaks in a name become spaces.
#[cfg_attr(not(any(target_os = "android", test)), allow(dead_code))]
pub fn share_target_lines(targets: &[(String, String)]) -> String {
    targets
        .iter()
        .map(|(key, name)| {
            let name: String = name.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
            format!("{key}\t{}", name.trim())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A text or a link another app shared to GlideSend: it waits on the Devices page for a device
/// as a message, as shared files do.
#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_dev_glidesend_app_ZeroCopyPickerBridge_nativeOnSharedText<'local>(
    mut env: jni::JNIEnv<'local>,
    _class: jni::objects::JClass<'local>,
    text: jni::objects::JString<'local>,
    target: jni::objects::JString<'local>,
) {
    let to = share_target(&mut env, &target);
    let Ok(text) = env.get_string(&text).map(String::from) else {
        clear_java_exception(&env);
        return;
    };
    if text.trim().is_empty() {
        return;
    }
    if let Ok(mut guard) = hub().lock() {
        let files = vec![QueuedFile::new(FileSource::from_text_message(text))];
        deliver(&mut guard, PickedBatch { files, to, ..Default::default() });
    }
}

/// Android keeps received photos and videos in the gallery when asked (LocalSend's "Save media
/// to gallery"): they move from the download folder into Pictures/GlideSend.
/// Fast Mode's network is opened by an Android phone (Wi-Fi Direct); a computer joins it.
pub const CAN_HOST_FAST_MODE: bool = cfg!(target_os = "android");

/// Whether this device shows the screens for opening a Fast Mode network: Android, or a debug
/// build playing the phone (`GLIDESEND_DEV_FAST_MODE`, see devpage.rs).
pub fn hosts_fast_mode() -> bool {
    #[cfg(all(debug_assertions, not(target_os = "android")))]
    if crate::devpage::hosts_fast_mode() {
        return true;
    }
    CAN_HOST_FAST_MODE
}

/// Android: tells the activity whether Receive is on, for its Quick Settings tile.
pub fn note_receiving(on: bool) {
    #[cfg(target_os = "android")]
    call_activity_string_method("setGlideSendReceiving", &[if on { "1" } else { "0" }]);
    #[cfg(not(target_os = "android"))]
    let _ = on;
}

/// Has the phone carry out a Fast Mode action (`FastModeHost.kt`, through `MainActivity`). Each
/// call only posts to the main thread; the answer comes back as an event.
pub fn fast_mode_on_phone(action: &crate::fastmode::Action) {
    #[cfg(target_os = "android")]
    {
        use crate::fastmode::Action;
        match action {
            Action::Create { ssid, passphrase, band } => {
                call_activity_string_method("startGlideSendFastMode", &[ssid, passphrase, &band.as_arg()])
            }
            Action::QueryGroup { .. } => call_activity_void_method("queryGlideSendFastMode"),
            Action::Remove => call_activity_void_method("stopGlideSendFastMode"),
            Action::Join { ssid, passphrase } => {
                call_activity_string_method("joinGlideSendFastMode", &[ssid, passphrase])
            }
            Action::QueryLink => call_activity_void_method("queryGlideSendFastLink"),
            Action::Leave => call_activity_void_method("leaveGlideSendFastMode"),
            // Carried out in Rust (main.rs).
            Action::ScanNetwork { .. } | Action::CheckJoin { .. } | Action::FindHost { .. } => {}
        }
    }
    #[cfg(all(debug_assertions, not(target_os = "android")))]
    crate::devpage::fake_phone(action);
    #[cfg(not(any(target_os = "android", debug_assertions)))]
    let _ = action;
}

/// The frequency (MHz) of the Wi-Fi network this device is on, where the platform says
/// (Android); Fast Mode opens its network on the same channel.
pub fn wifi_frequency() -> Option<u32> {
    #[cfg(target_os = "android")]
    return call_activity_returning_string("glideSendWifiFrequency")
        .and_then(|mhz| mhz.trim().parse::<u32>().ok())
        .filter(|mhz| *mhz > 0);
    #[cfg(not(target_os = "android"))]
    None
}

#[cfg(target_os = "android")]
#[no_mangle]
pub extern "system" fn Java_dev_glidesend_app_FastModeHost_nativeOnFastModeEvent<'local>(
    mut env: jni::JNIEnv<'local>,
    _class: jni::objects::JClass<'local>,
    json: jni::objects::JString<'local>,
) {
    let Ok(json) = env.get_string(&json).map(String::from) else {
        clear_java_exception(&env);
        return;
    };
    if let Some(event) = crate::fastmode::parse_event(&json) {
        crate::fastmode::send(crate::fastmode::FastInput::Host(event));
    }
}

pub const CAN_SAVE_TO_GALLERY: bool = cfg!(target_os = "android");

/// Whether a file received into `root` goes to the gallery: a photo or a video sent by itself.
/// One inside a received folder keeps its place, so that the folder stays whole.
fn belongs_in_gallery(file: &Path, root: &Path) -> bool {
    is_media_file(file) && file.parent() == Some(root)
}

/// Moves a photo or video received straight into `root` into the gallery folder; `None` leaves
/// it where it is (not media, inside a received folder, not Android, or the move failed).
pub fn move_to_gallery(file: &Path, root: &Path) -> Option<PathBuf> {
    if !CAN_SAVE_TO_GALLERY || !belongs_in_gallery(file, root) {
        return None;
    }
    #[cfg(target_os = "android")]
    {
        let dir = public_folder("Pictures");
        std::fs::create_dir_all(&dir).ok()?;
        take_free_path(file, &dir, file.file_name()?.to_str()?).ok()
    }
    #[cfg(not(target_os = "android"))]
    None
}

/// Android: a photo or video received by path is in the gallery once the system is asked to look
/// at it, which it otherwise does only now and then. Wherever it is: also inside a folder.
pub fn show_in_gallery(file: &Path) {
    #[cfg(target_os = "android")]
    if is_media_file(file) {
        if let Some(path) = file.to_str() {
            call_activity_strings("glideSendShowInGallery", &[path]);
        }
    }
    #[cfg(not(target_os = "android"))]
    let _ = file;
}

/// Computers can put what arrives in the folder for its type; Android already sends photos
/// and videos to the gallery, and its other files belong in Downloads, where its apps look.
pub const CAN_SORT_BY_TYPE: bool = !cfg!(target_os = "android");

/// The system folder a received file of each type goes to when sorting by type is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypeFolder {
    Pictures,
    Videos,
    Music,
    Documents,
}

/// Which system folder a file of this name belongs in; `None` keeps it where it was saved
/// (programs, archives and anything else).
pub fn type_folder(name: &str) -> Option<TypeFolder> {
    use crate::thumbs::{visual, Visual};
    const MUSIC: [&str; 10] = ["mp3", "m4a", "aac", "flac", "wav", "ogg", "oga", "opus", "wma", "aiff"];
    const DOCUMENTS: [&str; 20] = [
        "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "odp", "rtf", "txt", "md", "csv",
        "epub", "pages", "numbers", "key", "tex", "djvu",
    ];
    if crate::voice::playable(name) {
        return Some(TypeFolder::Music);
    }
    match visual(name) {
        Some(Visual::Photo) => return Some(TypeFolder::Pictures),
        Some(Visual::Video) => return Some(TypeFolder::Videos),
        None => {}
    }
    let ext = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
    if MUSIC.contains(&ext.as_str()) {
        Some(TypeFolder::Music)
    } else if DOCUMENTS.contains(&ext.as_str()) {
        Some(TypeFolder::Documents)
    } else {
        None
    }
}

/// Moves a file received straight into `root` (not one inside a received folder, which keeps
/// its structure) into a GlideSend folder in the system folder for its type: Pictures, Videos,
/// Music or Documents. `None` leaves it where it is: another type, a system without that
/// folder, or a move that failed.
pub fn sort_by_type(file: &Path, root: &Path) -> Option<PathBuf> {
    if !CAN_SORT_BY_TYPE || file.parent()? != root {
        return None;
    }
    let system = match type_folder(file.file_name()?.to_str()?)? {
        TypeFolder::Pictures => dirs::picture_dir(),
        TypeFolder::Videos => dirs::video_dir(),
        TypeFolder::Music => dirs::audio_dir(),
        TypeFolder::Documents => dirs::document_dir(),
    }?;
    move_into(file, &system.join("GlideSend"))
}

/// Moves `file` into `dir` under a name not yet taken there, copying when the two are on
/// different drives. A copy keeps the file's date, gets its name only once it is whole, and has
/// reached the drive before the original is deleted.
fn move_into(file: &Path, dir: &Path) -> Option<PathBuf> {
    use glidesend_core::io::flush_to_drive;
    std::fs::create_dir_all(dir).ok()?;
    let name = file.file_name()?.to_str()?;
    if let Ok(target) = take_free_path(file, dir, name) {
        return Some(target);
    }
    let partial = dir.join(format!(".{}.glidesend.moving", uuid::Uuid::new_v4()));
    let copied = std::fs::copy(file, &partial).and_then(|_| {
        if let Ok(changed) = std::fs::metadata(file).and_then(|m| m.modified()) {
            let _ = glidesend_core::folder::set_modified(&partial, changed);
        }
        // Windows flushes only a file open for writing.
        flush_to_drive(&std::fs::OpenOptions::new().write(true).open(&partial)?)?;
        take_free_path(&partial, dir, name)
    });
    let target = match copied {
        Ok(target) => target,
        Err(err) => {
            tracing::warn!("{} stays where it was saved: {err}", file.display());
            let _ = std::fs::remove_file(&partial);
            return None;
        }
    };
    // The copy's name too. Windows opens no folder this way, nor needs it.
    #[cfg(unix)]
    if let Ok(dir) = std::fs::File::open(dir) {
        let _ = flush_to_drive(&dir);
    }
    let _ = std::fs::remove_file(file);
    Some(target)
}

/// Renames `file` to [`free_path`] of `name` in `dir`, on the same drive. Two files moving at
/// the same time never take the same name.
fn take_free_path(file: &Path, dir: &Path, name: &str) -> std::io::Result<PathBuf> {
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _turn = TURN.lock().unwrap_or_else(|p| p.into_inner());
    let target = free_path(dir, name).ok_or(std::io::ErrorKind::AlreadyExists)?;
    std::fs::rename(file, &target).map(|()| target)
}

/// Photos and videos, by file name extension.
pub fn is_media_file(path: &Path) -> bool {
    const MEDIA: [&str; 17] = [
        "jpg", "jpeg", "png", "gif", "webp", "heic", "heif", "bmp", "dng", "avif", "mp4", "mov", "m4v",
        "3gp", "mkv", "webm", "avi",
    ];
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| MEDIA.iter().any(|m| m.eq_ignore_ascii_case(e)))
}

/// `dir/name`, or `dir/name (2).ext`, `(3)` and so on when that is taken.
pub fn free_path(dir: &Path, name: &str) -> Option<PathBuf> {
    let first = dir.join(name);
    if !first.exists() {
        return Some(first);
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    (2..10_000).map(|n| dir.join(format!("{stem} ({n}){ext}"))).find(|p| !p.exists())
}

#[cfg(test)]
mod tests {
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn a_window_too_tall_for_the_screen_is_made_to_fit() {
        assert_eq!(super::height_that_fits(800.0, 1080.0), None);
        assert_eq!(super::height_that_fits(800.0, 768.0), Some(668.0));
        assert_eq!(super::height_that_fits(800.0, 600.0), Some(560.0));
    }

    #[tokio::test]
    async fn notice_replies_skip_empty_input_and_keep_peer_order() {
        super::reply_from_notice("mac".into(), "  ".into());
        super::reply_from_notice(String::new(), "skip".into());
        super::reply_from_notice("phone".into(), "  أهلا  ".into());
        super::reply_from_notice("mac".into(), "next".into());
        let replies =
            tokio::time::timeout(std::time::Duration::from_secs(1), super::notice_replies()).await.unwrap();
        assert_eq!(replies, [("phone".into(), "أهلا".into()), ("mac".into(), "next".into())]);
    }

    /// Rust reaches the activity's own methods by name over JNI, and a release build's R8 drops
    /// any that its keep rules do not name: 0.5.51's color switch was dropped that way.
    #[test]
    fn every_activity_method_called_by_name_is_kept() {
        let script = include_str!("../../../scripts/patch_android_project.py");
        let start =
            script.find("PROGUARD_RULES = \"\"\"").expect("the rules") + "PROGUARD_RULES = ".len() + 3;
        let rules = &script[start..start + script[start..].find("\"\"\"").expect("their end")];
        let mut checked = 0;
        for source in [include_str!("platform.rs"), include_str!("savefolder.rs")] {
            for (at, _) in source.match_indices("call_activity_") {
                let rest = &source[at..];
                let Some(open) = rest.find('(') else { continue };
                // The method's name is the first argument, a string literal.
                let Some(name) =
                    rest[open + 1..].trim_start().strip_prefix('"').and_then(|a| a.split('"').next())
                else {
                    continue;
                };
                assert!(
                    rules.contains(&format!(" {name}(")),
                    "{name} is called over JNI: keep it in PROGUARD_RULES"
                );
                checked += 1;
            }
        }
        assert!(checked > 20, "only {checked} calls found");
    }

    /// ShareTargets.kt splits each line at the first tab: a name's own tabs and line breaks
    /// must not cut it into two devices.
    #[test]
    fn share_sheet_lines_hold_one_device_each() {
        let targets =
            [("aa".to_string(), "Phone".to_string()), ("bb".to_string(), " Big\tTV\nroom ".to_string())];
        assert_eq!(super::share_target_lines(&targets), "aa\tPhone\nbb\tBig TV room");
        assert_eq!(super::share_target_lines(&[]), "");
    }

    #[test]
    fn received_files_sort_into_the_folder_for_their_type() {
        use super::{move_into, type_folder, TypeFolder};
        assert_eq!(type_folder("IMG_1.JPG"), Some(TypeFolder::Pictures));
        assert_eq!(type_folder("clip.mov"), Some(TypeFolder::Videos));
        assert_eq!(type_folder("song.flac"), Some(TypeFolder::Music));
        assert_eq!(type_folder("Lecture 3.PDF"), Some(TypeFolder::Documents));
        assert_eq!(type_folder("setup.exe"), None);
        assert_eq!(type_folder("notes"), None);

        let tmp = std::env::temp_dir().join(format!("glidesend-sort-{}", std::process::id()));
        let root = tmp.join("Downloads");
        let to = tmp.join("Documents").join("GlideSend");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::create_dir_all(&to).unwrap();
        std::fs::write(to.join("a.pdf"), b"old").unwrap();
        std::fs::write(root.join("a.pdf"), b"new").unwrap();
        let moved = move_into(&root.join("a.pdf"), &to).unwrap();
        assert_eq!(moved, to.join("a (2).pdf"));
        assert_eq!(std::fs::read(&moved).unwrap(), b"new");
        assert!(!root.join("a.pdf").exists());

        // A file inside a received folder keeps its place.
        std::fs::create_dir_all(root.join("Trip")).unwrap();
        std::fs::write(root.join("Trip").join("b.jpg"), b"x").unwrap();
        assert_eq!(super::sort_by_type(&root.join("Trip").join("b.jpg"), &root), None);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn only_media_goes_to_the_gallery_under_a_free_name() {
        use super::{free_path, is_media_file};
        use std::path::Path;
        assert!(is_media_file(Path::new("/d/IMG_1.JPG")));
        assert!(is_media_file(Path::new("clip.mp4")));
        assert!(!is_media_file(Path::new("notes.txt")));
        assert!(!is_media_file(Path::new("app.apk")));
        assert!(!is_media_file(Path::new("jpg")));

        let dir = std::env::temp_dir().join(format!("ss_gallery_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_path(&dir, "a.jpg"), Some(dir.join("a.jpg")));
        std::fs::write(dir.join("a.jpg"), b"1").unwrap();
        assert_eq!(free_path(&dir, "a.jpg"), Some(dir.join("a (2).jpg")));
        std::fs::write(dir.join("a (2).jpg"), b"2").unwrap();
        assert_eq!(free_path(&dir, "a.jpg"), Some(dir.join("a (3).jpg")));
        std::fs::write(dir.join(".hidden"), b"3").unwrap();
        assert_eq!(free_path(&dir, ".hidden"), Some(dir.join(".hidden (2)")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_picture_inside_a_received_folder_stays_in_it() {
        use super::belongs_in_gallery;
        use std::path::Path;
        let root = Path::new("/storage/emulated/0/Download/GlideSend");
        assert!(belongs_in_gallery(&root.join("IMG_1.jpg"), root));
        assert!(belongs_in_gallery(&root.join("clip.mp4"), root));
        assert!(!belongs_in_gallery(&root.join("notes.txt"), root));
        assert!(!belongs_in_gallery(&root.join("Cargo").join("cover.png"), root));
        assert!(!belongs_in_gallery(&root.join("Cargo/Saari/Yö/Marker.png"), root));
    }

    #[test]
    fn only_whole_web_links_open() {
        use super::link_in;
        assert_eq!(link_in("https://example.com/a?b=1"), Some("https://example.com/a?b=1"));
        assert_eq!(link_in("  HTTP://example.com  "), Some("HTTP://example.com"));
        assert_eq!(link_in("look at https://example.com"), None);
        assert_eq!(link_in("file:///etc/passwd"), None);
        assert_eq!(link_in("javascript:alert(1)"), None);
        assert_eq!(link_in("intent://scan#Intent;end"), None);
        assert_eq!(link_in("https://"), None);
        assert_eq!(link_in("مرحبا"), None);
    }

    #[test]
    fn only_media_and_documents_open_by_themselves() {
        let opens = |name: &str| {
            super::is_media_or_document(std::path::Path::new("/d/GlideSend").join(name).as_path())
        };
        for name in ["IMG_1.JPG", "clip.mp4", "song.mp3", "report.pdf", "notes.txt"] {
            assert!(opens(name), "{name}");
        }
        for name in ["setup.exe", "app.apk", "run.sh", "page.html", "drawing.svg", "all.zip", "no_ending"] {
            assert!(!opens(name), "{name}");
        }
    }

    use super::saved_location;
    use std::path::PathBuf;

    #[test]
    fn saved_location_picks_the_file_or_the_common_folder() {
        let p = |s: &str| PathBuf::from(s);
        assert_eq!(saved_location(&[]), None);
        assert_eq!(saved_location(&[p("/d/GlideSend/a.jpg")]), Some((p("/d/GlideSend/a.jpg"), true)));
        assert_eq!(
            saved_location(&[p("/d/GlideSend/a.jpg"), p("/d/GlideSend/b.jpg")]),
            Some((p("/d/GlideSend"), false))
        );
        // A sent folder keeps its structure: the common folder is the one that holds it all.
        assert_eq!(
            saved_location(&[p("/d/GlideSend/Trip/x.jpg"), p("/d/GlideSend/Trip/day2/y.jpg")]),
            Some((p("/d/GlideSend/Trip"), false))
        );
        assert_eq!(
            saved_location(&[p("/d/GlideSend/Trip/x.jpg"), p("/d/GlideSend/z.txt")]),
            Some((p("/d/GlideSend"), false))
        );
    }
}

#[cfg(test)]
mod alias_tests {
    use super::{load_persisted_alias, save_persisted_alias};

    /// A typed name is kept; clearing it goes back to the device's own name, and the app's old
    /// old default ("GlideSend-android" and the like) never counts as typed.
    #[test]
    fn a_typed_alias_is_kept_and_cleared() {
        let dir = std::env::temp_dir().join(format!("ss_alias_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load_persisted_alias(&dir), None);
        save_persisted_alias(&dir, "  Living room  ");
        assert_eq!(load_persisted_alias(&dir).as_deref(), Some("Living room"));
        save_persisted_alias(&dir, "");
        assert_eq!(load_persisted_alias(&dir), None);
        save_persisted_alias(&dir, &format!("GlideSend-{}", std::env::consts::OS));
        assert_eq!(load_persisted_alias(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod model_label_tests {
    use super::model_label;

    /// The phone's own name, without its owner, with the maker: as the user asked, "Samsung S24
    /// Ultra" and "Samsung Tab S11" rather than "Samsung SM-S928B" and "Samsung SM-X730".
    #[test]
    fn the_device_shows_by_its_name_without_its_owner() {
        let samsung = |name: Option<&str>, model: &str| model_label(name, Some("samsung"), Some(model));
        assert_eq!(samsung(Some("Sam's S24 Ultra"), "SM-S928B").as_deref(), Some("Samsung S24 Ultra"));
        assert_eq!(samsung(Some("Sam\u{2019}s Tab S11"), "SM-X730").as_deref(), Some("Samsung Tab S11"));
        assert_eq!(
            samsung(Some("Galaxy S24 Ultra"), "SM-S928B").as_deref(),
            Some("Samsung Galaxy S24 Ultra")
        );
        assert_eq!(
            samsung(Some("Samsung Galaxy Tab S11"), "SM-X730").as_deref(),
            Some("Samsung Galaxy Tab S11")
        );
        // No name: the maker and the model, as before.
        assert_eq!(samsung(None, "SM-X730").as_deref(), Some("Samsung SM-X730"));
        assert_eq!(samsung(Some("  "), "SM-X730").as_deref(), Some("Samsung SM-X730"));
        // A name that is only an owner's keeps it whole.
        assert_eq!(samsung(Some("Sam's "), "SM-X730").as_deref(), Some("Samsung Sam's"));
        assert_eq!(
            model_label(Some("Pixel 9"), Some("Google"), Some("Pixel 9")).as_deref(),
            Some("Google Pixel 9")
        );
        assert_eq!(model_label(None, None, None), None);
    }
}

#[cfg(all(test, not(target_os = "android")))]
mod opened_tests {
    use super::{hand_off_opened, init_platform_queue_channel, queue_dropped};

    /// Files and folders from Finder (a drop, the Share menu, Open With): a file goes as
    /// itself, a folder as every file in it named `folder/sub/file`; what is not there is left
    /// out.
    #[tokio::test]
    async fn dropped_files_and_folders_are_queued_by_name() {
        let base = std::env::temp_dir().join(format!("ss_drop_{}", uuid::Uuid::new_v4()));
        let folder = base.join("Trip");
        std::fs::create_dir_all(folder.join("day 1")).unwrap();
        std::fs::write(base.join("notes.txt"), b"hello").unwrap();
        std::fs::write(folder.join("day 1/beach.jpg"), b"jpg").unwrap();
        std::fs::write(folder.join("plan.md"), b"md").unwrap();
        std::fs::write(folder.join(".DS_Store"), b"x").unwrap();

        let queued = queue_dropped(vec![base.join("notes.txt"), folder.clone(), base.join("gone.bin")]).await;
        let names: Vec<&str> = queued.iter().map(|q| q.source.display_name()).collect();
        assert_eq!(names, ["notes.txt", "Trip/day 1/beach.jpg", "Trip/plan.md"]);

        // Opened before the app listens (the share that started it): kept, then delivered.
        hand_off_opened(vec![base.join("notes.txt")]);
        let mut rx = init_platform_queue_channel();
        let batch = rx.try_recv().expect("the opened files wait for the app");
        assert!(!batch.from_picker);
        assert_eq!(batch.paths, [base.join("notes.txt")]);
        let _ = std::fs::remove_dir_all(&base);
    }
}
