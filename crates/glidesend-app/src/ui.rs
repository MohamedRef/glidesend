//! The GlideSend interface. Devices nearby, and those sent to before, are listed like chats; each
//! opens a conversation with everything sent to and received from it. In a conversation, photos,
//! videos, files, folders and text go out as soon as they are picked, and more can be added
//! while others are still moving; requests from that device appear there too. Sends to one
//! device go one after another, while sends to other devices and receives run at the same time.
//! Wide windows show the list and the open conversation side by side; phones show one at a time,
//! and Android's back button closes the conversation. Material 3 colors with a teal seed; see
//! main.css.

use dioxus::html::HasFileData;
use dioxus::prelude::*;
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::actions::{
    answer_request, answer_request_for, cancel_transfer, copy_arrived_texts, forward, save_auto_copy,
    save_favorites, save_history, save_trusted, send_again, send_files, send_only, sync_quick_save,
};
use crate::fastmode::{on_fast_mode_network, FastInput, FastJoin, FastMode, JoinError, StopReason};
use crate::fit;
use crate::icons::{Emblem, Ic, Icon};
use crate::notice::NoteStyle;
use crate::platform::{
    clipboard_text, copy_text, hosts_fast_mode, installed_apps, link_in, open_link, open_saved_location,
    own_apk, pick_files, pick_folder, pick_media, queue_app, queue_dropped, queue_own_apk, save_pref,
    share_own_app, InstalledApp, CAN_PICK_FOLDER, CAN_SAVE_TO_GALLERY, CAN_SHARE_APP_SHEET,
};
use crate::state::{
    ActiveTab, AppState, Clip, LangChoice, LinkEvent, PartKind, PickedPart, PresenceEvent, QuickSave,
    SendMode, Transfer, TransferDirection, TransferFile, TransferStatus, UiAccent, UiLang, UiTheme,
};
use futures_util::StreamExt;
use glidesend_core::{
    scan_local_subnets, ChecksumMode, DeviceType, FileSource, GlideSendClient, PeerDevice, ProtocolType,
    QueuedFile, DEFAULT_PORT,
};

/// The version people see (MAJOR.MINOR.PATCH, Cargo.toml's [workspace.package]); every release
/// has its own (scripts/release.sh).
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The name GlideSend's own APK goes out with, the release's own file name
/// ("GlideSend-0.5.1-android-arm64v8.apk", as LocalSend names its APKs).
fn own_apk_name() -> String {
    format!("GlideSend-{APP_VERSION}-android-arm64v8.apk")
}

/// GlideSend's logo (scripts/icon/logo.svg) as an inline vector, sharp at any size, in the
/// app's color: the squircle takes --logo-top and --logo-bottom (main.css).
const APP_LOGO_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="100 100 824 824" aria-hidden="true"><defs><linearGradient id="gs-logo-body" x1="0" y1="0" x2="1" y2="1"><stop offset="0" style="stop-color: var(--logo-top)"/><stop offset="1" style="stop-color: var(--logo-bottom)"/></linearGradient></defs><rect x="100" y="100" width="824" height="824" rx="186" fill="url(#gs-logo-body)"/><g transform="rotate(-12 512 512)" fill="none" stroke="#fff" stroke-width="112.7" stroke-linecap="round"><path d="M676.2 365.5A210.8 210.8 0 1 0 719.6 550.6"/><path d="M719.6 534.5H550.6"/></g></svg>"##;

/// The text named `key` in the chosen language, from `i18n/<tag>.json`.
pub(crate) fn tr(lang: UiLang, key: &'static str) -> &'static str {
    lang.t(key)
}

#[component]
pub fn AppShell(mut app_state: Signal<AppState>) -> Element {
    use_effect(install_back);

    // Desktop keys, as in LocalSend 1.19: Enter accepts the request on screen, Escape closes
    // an open dialog or else declines it. In the walkthrough Enter goes on and Escape skips it. Typing in a field is left alone.
    use_effect(|| {
        if !cfg!(any(target_os = "android", target_os = "ios")) {
            let _ = document::eval(
                "if (!window.__ssKeys) { window.__ssKeys = true; document.addEventListener('keydown', (e) => {
                    if (e.target.closest && e.target.closest('input, textarea, select')) return;
                    if (e.key === 'Escape') {
                        const scrim = document.querySelector('.scrim, .menu-scrim, [data-tour-skip]');
                        const target = scrim || document.querySelector('[data-pick-close]') || document.querySelector('[data-decline]');
                        if (target) { target.click(); e.preventDefault(); }
                    } else if (e.key === 'Enter' && !document.querySelector('.scrim')) {
                        const accept = document.querySelector('[data-tour-next]') || document.querySelector('[data-accept]:not([disabled])');
                        if (accept) { accept.click(); e.preventDefault(); }
                    }
                }); }",
            );
        }
    });

    // Files dragged in from Finder are dropped on the device list or a chat (DevicesPage).
    // Dropped anywhere else, the page must not open them in place of GlideSend.
    use_effect(|| {
        if DROPS_FILES {
            let _ = document::eval(
                "if (!window.__ssDrop) { window.__ssDrop = true;
                    const files = (e) => !!e.dataTransfer && Array.from(e.dataTransfer.types || []).includes('Files');
                    for (const kind of ['dragover', 'drop']) {
                        document.addEventListener(kind, (e) => { if (files(e)) e.preventDefault(); });
                    }
                }",
            );
        }
    });

    let st = app_state.read();
    let lang = st.lang;
    let dir = lang.direction();
    let theme = match (st.theme, st.system_dark) {
        (UiTheme::System, Some(true)) => "dark",
        (UiTheme::System, Some(false)) => "light",
        (theme, _) => theme.as_str(),
    };
    let accent = st.accent.as_str();
    let current_tab = st.tab;
    let banner = st.status_banner.clone();
    let app_class = if st.opening { "app opening" } else { "app" };
    drop(st);

    let destinations = [
        (ActiveTab::Devices, Ic::Chat, tr(lang, "common.devices")),
        (ActiveTab::Settings, Ic::Settings, tr(lang, "common.settings")),
    ];

    rsx! {
        div { class: "{app_class}", "data-theme": "{theme}", "data-accent": "{accent}", dir: "{dir}", lang: lang.tag(),
            nav { class: "rail",
                div { class: "rail-title", "GlideSend" }
                for (tab , icon , label) in destinations {
                    NavItem { app_state, tab, icon, label, active: current_tab == tab, variant: "rail-item" }
                }
            }

            main { class: if current_tab == ActiveTab::Devices { "content devices-content" } else { "content" },
                match current_tab {
                    ActiveTab::Devices => rsx! { DevicesPage { app_state } },
                    ActiveTab::Settings => rsx! { SettingsTab { app_state } },
                }
            }

            nav { class: "navbar",
                for (tab , icon , label) in destinations {
                    NavItem { app_state, tab, icon, label, active: current_tab == tab, variant: "navbar-item" }
                }
            }

            RequestBanner { app_state }
            PinDialog { app_state }
            WhatsNewDialog { app_state }
            BatteryDialog { app_state }
            DiagDialog { app_state }
            CrashDialog { app_state }
            Tour { app_state }

            if let Some(msg) = banner {
                Snackbar { key: "{msg}", app_state, msg, lang }
            }
        }
    }
}

/// A message at the bottom of the window that hides itself after a few seconds. Keyed by its
/// text, so a new message starts a new timer.
#[component]
fn Snackbar(mut app_state: Signal<AppState>, msg: String, lang: UiLang) -> Element {
    let shown = msg.clone();
    use_hook(move || {
        spawn(async move {
            tokio::time::sleep(Duration::from_secs(5)).await;
            if app_state.read().status_banner.as_deref() == Some(shown.as_str()) {
                app_state.write().status_banner = None;
            }
        });
    });
    // About a chat ("2 files from Galaxy"): a tap anywhere on it opens that chat.
    let chat = app_state.read().status_chat_now().map(str::to_string);
    let opens = chat.is_some();
    rsx! {
        div {
            class: if opens { "snackbar opens-chat" } else { "snackbar" },
            role: "status",
            onclick: move |_| {
                if let Some(peer) = chat.clone() {
                    app_state.write().status_banner = None;
                    open_chat(app_state, peer);
                }
            },
            span { class: "snackbar-text", "{msg}" }
            button {
                class: "text-btn on-inverse",
                onclick: move |ev| {
                    ev.stop_propagation();
                    app_state.write().status_banner = None;
                },
                {tr(lang, "common.ok")}
            }
        }
    }
}

#[component]
fn NavItem(
    mut app_state: Signal<AppState>,
    tab: ActiveTab,
    icon: Ic,
    label: &'static str,
    active: bool,
    variant: &'static str,
) -> Element {
    rsx! {
        button {
            class: if active { "{variant} active" } else { "{variant}" },
            "data-tour": if tab == ActiveTab::Settings { "settings" } else { "" },
            // Back from another tab comes here (see `install_back`).
            "data-back": if !active && tab == ActiveTab::Devices { "0" } else { "" },
            onclick: move |_| app_state.write().tab = tab,
            span { class: "nav-pill",
                Icon { name: icon }
                if tab == ActiveTab::Settings && !active && matches!(app_state.read().update.as_ref(),
                    Some(crate::update::View::Available(_) | crate::update::View::Ready { .. } | crate::update::View::Downloading { .. })) {
                    span { class: "update-dot", "aria-label": tr(app_state.read().lang, "settings_tab.updates") }
                }
            }
            span { class: "nav-label", "{label}" }
        }
    }
}

/// Back, step by step: Android's Back (gesture or button) asks `window.__ssBack()`, which presses
/// what closes the topmost layer on screen, by the `data-back` rank its control carries:
///
/// - 3: the camera scanner;
/// - 2: a dialog or menu (its backdrop, or its Cancel button where the backdrop does not close it);
/// - 1: an open chat (its back arrow, which may first ask about ending a Fast Mode link);
/// - 0: the Devices tab, from another tab.
///
/// It answers false when nothing is open (the Devices page itself): only then does Back leave
/// the app (MainActivity moves it to the background). A layer whose control carries no rank is
/// not closed by Back, such as a request waiting for an answer.
fn install_back() {
    let _ = document::eval(
        "window.__ssBack = () => {
            let best = null, rank = -1;
            for (const el of document.querySelectorAll('[data-back]')) {
                if (el.dataset.back === '' || !el.getClientRects().length) continue;
                const r = Number(el.dataset.back);
                if (r >= rank) { best = el; rank = r; }
            }
            if (!best) return false;
            best.click();
            return true;
        };",
    );
}

/// Opens the chat with `key`.
pub fn open_chat(mut app_state: Signal<AppState>, key: String) {
    let mut st = app_state.write();
    st.open_chat = Some(key);
    st.tab = ActiveTab::Devices;
}

fn close_chat(app_state: Signal<AppState>) {
    leave_chat(app_state, false);
}

/// Closes the open chat, ending its Fast Mode link (see [`end_link_on_leave`]); `asked` once the
/// person said yes to ending it during a transfer.
fn leave_chat(mut app_state: Signal<AppState>, asked: bool) {
    let Some(peer) = app_state.peek().open_chat.clone() else {
        return;
    };
    if !end_link_on_leave(app_state, &peer, asked) {
        return;
    }
    app_state.write().open_chat = None;
}

/// Leaving a chat ends its Fast Mode link, as leaving SHAREit's transfer screen does: this phone
/// leaves the network it joined, or closes the one it opened when that device is the only one
/// on it. During a transfer with that device it asks first (`leave_asked`, shown by the chat)
/// and returns false; `asked` once the answer was yes.
fn end_link_on_leave(mut app_state: Signal<AppState>, peer: &str, asked: bool) -> bool {
    let (link, transferring, others) = {
        let st = app_state.peek();
        (
            st.link_with(peer),
            st.transfers.iter().any(|t| t.peer == peer && t.status.is_active()),
            st.fast_links.iter().filter(|(other, hosted)| other != peer && *hosted).count(),
        )
    };
    let Some(hosted) = link else {
        return true;
    };
    if transferring && !asked {
        app_state.write().leave_asked = true;
        return false;
    }
    app_state.write().leave_asked = false;
    if !hosted {
        crate::fastmode::send(FastInput::Leave);
    } else if others == 0 {
        crate::fastmode::send(FastInput::Stop);
    }
    true
}

// ---------------------------------------------------------------------------------------------
// Devices: the list of chats, and the open chat
// ---------------------------------------------------------------------------------------------

/// Whether files can be dragged in from the system's file manager (Finder on a Mac).
const DROPS_FILES: bool = cfg!(not(any(target_os = "android", target_os = "ios")));

/// Files dragged from Finder over one pane. `dragenter` and `dragleave` come for every element
/// the pointer crosses, so the drag is over the pane while `depth` is above zero.
#[derive(Clone, Copy, Default, PartialEq)]
struct FileDrag {
    depth: u32,
    files: bool,
}

impl FileDrag {
    fn shown(self) -> bool {
        DROPS_FILES && self.depth > 0 && self.files
    }
}

fn drag_enter(mut drag: Signal<FileDrag>, e: &DragEvent) {
    let mut d = drag.write();
    if d.depth == 0 {
        d.files = !e.files().is_empty();
    }
    d.depth += 1;
}

fn drag_leave(mut drag: Signal<FileDrag>) {
    let mut d = drag.write();
    d.depth = d.depth.saturating_sub(1);
}

/// A drag that ended without a drop (Escape) may leave a pane marked; the pointer moving
/// again, which it cannot while dragging, clears it. Called on `mouseover` (the pointer
/// crossing into another element), not on every move, which on desktop crossed from the page
/// into Rust many times a second.
fn drag_reset(mut drag: Signal<FileDrag>) {
    if drag.peek().depth > 0 {
        drag.set(FileDrag::default());
    }
}

/// The files and folders of a drop. A drag from inside the page carries no files: the paths
/// kept from the last drag in from Finder must not be sent again.
fn dropped(mut drag: Signal<FileDrag>, e: &DragEvent) -> Vec<PathBuf> {
    e.prevent_default();
    let shown = drag.peek().shown();
    drag.set(FileDrag::default());
    if !shown || e.data_transfer().files().is_empty() {
        return Vec::new();
    }
    e.files().iter().map(|f| f.path()).collect()
}

#[component]
fn DropHint(text: String) -> Element {
    rsx! {
        div { class: "drop-hint", role: "status",
            div { class: "drop-hint-pill",
                Icon { name: Ic::Send }
                span { "{text}" }
            }
        }
    }
}

#[component]
fn DevicesPage(app_state: Signal<AppState>) -> Element {
    let (open, lang, chat_name) = {
        let st = app_state.read();
        let open = st.open_chat.clone();
        let name = open.as_deref().map(|peer| st.alias_of(peer));
        (open, st.lang, name)
    };
    let list_drag = use_signal(FileDrag::default);
    let chat_drag = use_signal(FileDrag::default);
    let pick_later = tr(lang, "devices_page.drop_here_then_pick_who_gets");
    let chat_hint = match &chat_name {
        Some(name) => lang.format("devices_page.drop_to_send_to_name", &[("name", name.clone())]),
        None => pick_later.to_string(),
    };
    let chat_peer = open.clone();
    rsx! {
        div { class: if open.is_some() { "devices chat-open" } else { "devices" },
            div { class: if list_drag().shown() { "device-pane drop-over" } else { "device-pane" },
                ondragenter: move |e| drag_enter(list_drag, &e),
                ondragleave: move |_| drag_leave(list_drag),
                ondragover: move |e| if list_drag.peek().shown() { e.prevent_default() },
                onmouseover: move |_| drag_reset(list_drag),
                ondrop: move |e| {
                    let paths = dropped(list_drag, &e);
                    if !paths.is_empty() {
                        spawn(async move { add_to_selection(app_state, queue_dropped(paths).await) });
                    }
                },
                if list_drag().shown() {
                    DropHint { text: pick_later.to_string() }
                }
                DeviceList { app_state }
            }
            div { class: if chat_drag().shown() { "chat-pane drop-over" } else { "chat-pane" },
                ondragenter: move |e| drag_enter(chat_drag, &e),
                ondragleave: move |_| drag_leave(chat_drag),
                ondragover: move |e| if chat_drag.peek().shown() { e.prevent_default() },
                onmouseover: move |_| drag_reset(chat_drag),
                ondrop: move |e| {
                    let paths = dropped(chat_drag, &e);
                    if paths.is_empty() {
                        return;
                    }
                    let peer = chat_peer.clone();
                    spawn(async move {
                        let files = queue_dropped(paths).await;
                        match peer {
                            Some(peer) => send_files(app_state, peer, files),
                            None => add_to_selection(app_state, files),
                        }
                    });
                },
                if chat_drag().shown() {
                    DropHint { text: chat_hint }
                }
                if let Some(peer) = open.clone() {
                    ChatView { key: "{peer}", app_state, peer: peer.clone() }
                } else {
                    ChatPlaceholder { app_state }
                }
            }
        }
    }
}

/// The label at the top of a device's row while something is under way with it. `tone` picks
/// its colours: "ask" (your answer is needed), "moving" or "wait".
#[derive(Debug, Clone, PartialEq)]
struct RowStatus {
    icon: Ic,
    text: String,
    tone: &'static str,
}

/// One device in the list, with the latest of its chat.
#[derive(Debug, Clone, PartialEq)]
struct DeviceRow {
    key: String,
    alias: String,
    icon: Ic,
    online: bool,
    address: Option<String>,
    /// The latest message, or what is happening now.
    line: String,
    time: Option<u64>,
    /// Something is moving or waiting, with its progress (0–100) once bytes move.
    busy: bool,
    /// What accessibility services read instead of `line` while it changes with a transfer's
    /// progress: the percent in steps of ten (see [`spoken_percent`]).
    spoken: Option<String>,
    progress: Option<f64>,
    /// A request from this device waits for an answer.
    asking: bool,
    /// What is under way with it, as a label at the top of its row: waiting for an answer,
    /// receiving, sending or waiting its turn.
    status: Option<RowStatus>,
    /// While bytes move: how much of how much ("12.4 MB / 64.0 MB").
    sizes: Option<String>,
    favorite: bool,
    /// Pinned to the top: its place among the pinned (0 first).
    pinned: Option<usize>,
    /// Shown while the device is on the network: its model and how it is reached.
    model: Option<String>,
    https: Option<bool>,
    /// Its Fast Mode link ended and nothing links them now: the row offers to connect again,
    /// the way the link was made (`true`: this device showed the code).
    reconnect: Option<bool>,
    /// Linked through Fast Mode now: the row offers to end the link.
    linked: bool,
}

/// Which devices the list shows: the chips above it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ListFilter {
    All,
    Online,
    Favorites,
}

impl ListFilter {
    fn shows(self, row: &DeviceRow) -> bool {
        match self {
            // What is under way shows under every chip: a request is never hidden by one.
            _ if row.busy => true,
            ListFilter::All => true,
            ListFilter::Online => row.online,
            ListFilter::Favorites => row.favorite,
        }
    }
}

/// The chip the list shows under: Online when the app opens, then the one picked, until it
/// closes.
static LIST_FILTER: GlobalSignal<ListFilter> = Signal::global(|| ListFilter::Online);

/// The first seconds after the app opens, while devices are still being found: an empty Online
/// list says it is looking, not that none is there.
static FIRST_LOOK: GlobalSignal<bool> = Signal::global(|| true);
const FIRST_LOOK_FOR: Duration = Duration::from_secs(4);

/// How long a press lasts before it picks the device instead of opening it.
const LONG_PRESS_MS: u64 = 450;

/// Picks or unpicks `key` (a device, or a message); picking ends with the last one unpicked.
fn toggle_pick<K: Clone + PartialEq + 'static>(mut picked: Signal<Option<Vec<K>>>, key: &K) {
    let mut keys = picked.peek().clone().unwrap_or_default();
    match keys.iter().position(|k| k == key) {
        Some(i) => {
            keys.remove(i);
        }
        None => keys.push(key.clone()),
    }
    picked.set((!keys.is_empty()).then_some(keys));
}

/// A long press (or a right-click) starts picking with `key`, or adds it.
fn start_pick<K: Clone + PartialEq + 'static>(mut picked: Signal<Option<Vec<K>>>, key: &K) {
    let mut keys = picked.peek().clone().unwrap_or_default();
    if !keys.contains(key) {
        keys.push(key.clone());
    }
    picked.set(Some(keys));
}

/// A transfer's percent for accessibility services, in steps of ten. Every change of what they
/// read is an event to them; whole percents changed several times a second and kept them from
/// ever seeing the screen settle.
fn spoken_percent(pct: f64) -> u32 {
    ((pct.clamp(0.0, 100.0) / 10.0).floor() * 10.0) as u32
}

/// How long the list offers Reconnect after a Fast Mode link drops; the chat offers it as long as
/// nothing links the two.
const RECONNECT_IN_LIST_SECS: u64 = 3 * 60;

/// The devices, with what is going on first, then the pinned chats, then those on the network,
/// then the rest; within each, the latest chat first. `wall` is the time now in seconds since
/// 1970.
fn device_rows(st: &AppState, now: Instant, wall: u64) -> Vec<DeviceRow> {
    let lang = st.lang;
    let mut keys: Vec<&String> = st.peers.keys().chain(st.contacts.keys()).collect();
    keys.sort();
    keys.dedup();
    let mut rows: Vec<DeviceRow> = Vec::new();
    for key in keys {
        if *key == st.self_info.fingerprint {
            continue;
        }
        let Some(dev) = st.device(key) else {
            continue;
        };
        let mine: Vec<&Transfer> = st.transfers.iter().filter(|t| &t.peer == key).collect();
        let asking = mine
            .iter()
            .any(|t| t.direction == TransferDirection::Receiving && t.status == TransferStatus::Asking);
        let running: Vec<&&Transfer> = mine.iter().filter(|t| t.status == TransferStatus::Running).collect();
        let busy = mine.iter().any(|t| t.status.is_active());
        let total: u64 = running.iter().map(|t| t.total_bytes()).sum();
        let moved: u64 = running.iter().map(|t| t.moved_bytes()).sum();
        let progress =
            (!running.is_empty()).then(|| if total > 0 { moved as f64 * 100.0 / total as f64 } else { 0.0 });
        let asked_message = mine
            .iter()
            .find(|t| t.direction == TransferDirection::Receiving && t.status == TransferStatus::Asking)
            .and_then(|t| t.message_text());
        // The newest line about its Fast Mode link, when it is newer than its last transfer.
        let link_line = st
            .link_events
            .iter()
            .rev()
            .find(|e| &e.peer == key)
            .filter(|e| mine.last().is_none_or(|t| e.created >= t.created));
        let mut spoken = None;
        let line = if let Some(text) = asked_message {
            format!("{} {}", tr(lang, "device_rows.message"), first_chars(text, 120))
        } else if asking {
            tr(lang, "device_rows.wants_to_send_you_files").to_string()
        } else if !running.is_empty() {
            let speed: f64 = running.iter().filter_map(|t| t.speed(now)).sum();
            let pct = progress.unwrap_or(0.0);
            spoken = Some(format!("{}%", spoken_percent(pct)));
            if speed > 0.0 {
                format!("{pct:.0}% · {}", speed_text(speed as u64))
            } else {
                format!("{pct:.0}%")
            }
        } else if let Some(e) = link_line {
            if e.connected {
                tr(lang, "device_rows.connected_by_fast_mode").to_string()
            } else {
                tr(lang, "common.disconnected").to_string()
            }
        } else if let Some(t) = mine.last() {
            summary(t, lang)
        } else {
            tr(lang, "device_rows.tap_to_send").to_string()
        };
        // Said as in its chat, so the list and the chat agree.
        let receiving_now = running.iter().any(|t| t.direction == TransferDirection::Receiving);
        let status = if asking {
            Some(RowStatus {
                icon: Ic::Down,
                text: tr(lang, "common.waiting_for_your_answer").to_string(),
                tone: "ask",
            })
        } else if !running.is_empty() {
            Some(RowStatus {
                icon: if receiving_now { Ic::Down } else { Ic::Up },
                text: if receiving_now {
                    tr(lang, "common.receiving").to_string()
                } else {
                    tr(lang, "common.sending").to_string()
                },
                tone: "moving",
            })
        } else if mine
            .iter()
            .any(|t| t.direction == TransferDirection::Sending && t.status == TransferStatus::Asking)
        {
            Some(RowStatus {
                icon: Ic::Clock,
                text: lang.format("common.waiting_for_alias_to_accept", &[("alias", dev.alias.to_string())]),
                tone: "wait",
            })
        } else if mine.iter().any(|t| t.status == TransferStatus::Queued) {
            Some(RowStatus {
                icon: Ic::Clock,
                text: tr(lang, "common.waiting_for_its_turn").to_string(),
                tone: "wait",
            })
        } else {
            None
        };
        let sizes = (!running.is_empty() && total > 0)
            .then(|| format!("{} / {}", format_size(moved), format_size(total)));
        rows.push(DeviceRow {
            status,
            sizes,
            spoken,
            key: key.clone(),
            alias: dev.alias.clone(),
            icon: device_icon(dev.device_type),
            online: st.peers.contains_key(key.as_str()),
            address: st.peers.get(key.as_str()).map(short_address),
            line,
            time: mine.last().map(|t| t.created).max(link_line.map(|e| e.created)),
            busy,
            progress,
            asking,
            favorite: st.is_favorite(key),
            pinned: st.pinned.iter().position(|k| k == key),
            model: dev.device_model.clone().filter(|m| !m.trim().is_empty()),
            https: st.peers.get(key.as_str()).map(|p| p.protocol == ProtocolType::Https),
            reconnect: st
                .reconnect_offer(key)
                .filter(|e| wall.saturating_sub(e.created) < RECONNECT_IN_LIST_SECS)
                .map(|e| e.hosted),
            linked: st.link_with(key).is_some(),
        });
    }
    rows.sort_by(|a, b| {
        // Pinned before the rest, the latest pinned first.
        let pin = |r: &DeviceRow| r.pinned.map_or(usize::MAX, |rank| rank);
        b.asking
            .cmp(&a.asking)
            .then(b.busy.cmp(&a.busy))
            .then(pin(a).cmp(&pin(b)))
            // Then the latest sent to or received from: a device on the network keeps its
            // place (the Online chip lists those alone).
            .then(b.time.cmp(&a.time))
            .then(a.alias.to_lowercase().cmp(&b.alias.to_lowercase()))
    });
    rows
}

/// One line about a finished transfer, for the device list.
fn summary(t: &Transfer, lang: UiLang) -> String {
    let arrow = if t.direction == TransferDirection::Sending { "↑" } else { "↓" };
    let what = if let Some(text) = t.files.iter().find_map(|f| f.text.as_deref()) {
        let mut short: String = text.chars().take(60).collect();
        if text.chars().count() > 60 {
            short.push('…');
        }
        short.replace('\n', " ")
    } else if t.files.len() == 1 {
        t.files[0].name.clone()
    } else {
        lang.plural("common.n_files", t.files.len() as u64, &[])
    };
    let note = match t.status {
        TransferStatus::Declined => tr(lang, "summary.declined"),
        TransferStatus::Cancelled => tr(lang, "summary.cancelled"),
        TransferStatus::Failed => tr(lang, "summary.not_delivered"),
        _ => "",
    };
    format!("{arrow} {what}{note}")
}

fn short_address(peer: &PeerDevice) -> String {
    match peer.ip {
        IpAddr::V4(v4) if peer.port == DEFAULT_PORT => format!("#{}", v4.octets()[3]),
        ip => format!("{ip}:{}", peer.port),
    }
}

#[component]
fn DeviceList(mut app_state: Signal<AppState>) -> Element {
    let mut address_open = use_signal(|| false);
    let mut text_open = use_signal(|| false);
    let mut quick_save_help = use_signal(|| false);
    let mut apps_open = use_signal(|| false);
    let mut share_app_open = use_signal(|| false);
    // Whether this device has its own APK to give: the Android app only.
    let has_own_apk = use_hook(|| own_apk().is_some() || crate::platform::draws_phone());
    let mut favorites_open = use_signal(|| false);
    let mut send_menu_open = use_signal(|| false);
    let mut troubleshoot_open = use_signal(|| false);
    let mut fast_open = use_signal(|| false);
    // A device joined the network this phone opened from its code: as in SHAREit, the code gives
    // way to that device's chat, and what was chosen first goes to it.
    // Only the first device to join gets what was chosen, and not in Multiple mode, where
    // the files stay chosen: anyone who reads the code off this screen can join too, and every
    // later device (or one more fingerprint) would get the files again without being picked.
    use_effect(move || {
        let Some(key) = app_state.read().guest_arrived.clone() else {
            return;
        };
        let first = {
            let st = app_state.peek();
            st.fast_guests.1.len() == 1 && st.send_mode != SendMode::Multiple
        };
        app_state.write().guest_arrived = None;
        fast_open.set(false);
        if first {
            tap_device(app_state, key);
        } else {
            open_chat(app_state, key);
        }
    });
    let mut scan_open = use_signal(|| false);
    // Reconnect leaves the list a few minutes after a link drops: while one may still be up, the
    // list looks again every half minute.
    let mut list_clock = use_signal(crate::state::unix_now);
    use_future(move || async move {
        let mut tick = tokio::time::interval(Duration::from_secs(30));
        loop {
            tick.tick().await;
            let wall = crate::state::unix_now();
            let offered = app_state
                .peek()
                .link_events
                .iter()
                .any(|e| !e.connected && wall.saturating_sub(e.created) <= RECONNECT_IN_LIST_SECS + 30);
            if offered {
                list_clock.set(wall);
            }
        }
    });
    let info_for = use_signal(|| None::<String>);
    // Devices picked by a long press (None: not picking), the chip that filters the list, and
    // the question before picked chats are deleted.
    let mut picked = use_signal(|| None::<Vec<String>>);
    let mut filter = LIST_FILTER.signal();
    use_hook(|| {
        // Not bound to this page: it ends the first look even when a chat opens meanwhile.
        if *FIRST_LOOK.peek() {
            crate::actions::spawn_detached(async {
                tokio::time::sleep(FIRST_LOOK_FOR).await;
                *FIRST_LOOK.write() = false;
            });
        }
    });
    let mut show_info = use_signal(|| false);
    // Renaming this device from its card: the name being typed, while the field is open.
    let mut renaming = use_signal(|| None::<String>);
    let st = app_state.read();
    let lang = st.lang;
    let alias = st.self_info.alias.clone();
    let own_name = st.own_name.clone();
    let model = st.self_info.device_model.clone().filter(|m| m != &alias && m != &own_name);
    let https = st.is_https();
    let port = st.self_info.port;
    let ips = st.local_ips.clone();
    let quick_save = st.quick_save;
    let any_trusted = !st.trusted.is_empty();
    let send_mode = st.send_mode;
    let receive_link = st.receive_link;
    let link_scheme = st.self_info.protocol.as_scheme();
    let server_error = st.server_error.clone();
    let receiving = st.receiving;
    let scanning = st.scanning;
    let web_share = st.web_share_active;
    let discovery_off = st.discovery_error.is_some();
    let has_queue = !st.queue.is_empty();
    let open = st.open_chat.clone();
    let all_rows = device_rows(&st, Instant::now(), list_clock().max(crate::state::unix_now()));
    let fast_running = st.fast_mode.is_running();
    let fast_join = st.fast_join.clone();
    // Joined from a scanned code, this phone keeps its own Wi-Fi beside the Fast Mode network.
    let on_phone_network = !fast_running && !fast_join.is_active() && on_fast_mode_network(&st.local_ips);
    drop(st);

    let online_count = all_rows.iter().filter(|r| r.online).count();
    let favorite_count = all_rows.iter().filter(|r| r.favorite).count();
    let any_rows = !all_rows.is_empty();
    let shown = filter();
    let rows: Vec<DeviceRow> = all_rows.into_iter().filter(|r| shown.shows(r)).collect();
    let picking = picked();
    let visible_keys: Vec<String> = rows.iter().map(|r| r.key.clone()).collect();

    // Receiving off is the user's choice, not a failure: the server's error only counts while on.
    let server_error = server_error.filter(|_| receiving);
    let running = receiving && server_error.is_none();
    let mut suffixes: Vec<String> =
        ips.iter().filter_map(|ip| ip.rsplit('.').next()).map(|o| format!("#{o}")).collect();
    suffixes.dedup();
    let id_line =
        if server_error.is_none() { suffixes.join(" ") } else { tr(lang, "device_list.offline").to_string() };

    rsx! {
        div { class: "tab list-view device-list",
            div { class: "me-card",
                Emblem { size: 52, live: running }
                div { class: "me-text",
                    // The name other devices see. Empty goes back to the device's own name.
                    if let Some(draft) = renaming() {
                        input {
                            class: "me-alias-field",
                            value: "{draft}",
                            placeholder: "{own_name}",
                            maxlength: "64",
                            "aria-label": tr(lang, "device_list.this_devices_name_on_other_devices"),
                            onmounted: move |ev| async move {
                                let _ = ev.set_focus(true).await;
                            },
                            oninput: move |ev| renaming.set(Some(ev.value())),
                            onkeydown: move |ev| match ev.key() {
                                Key::Enter => {
                                    if let Some(name) = renaming() {
                                        crate::actions::set_alias(app_state, &name);
                                    }
                                    renaming.set(None);
                                }
                                Key::Escape => renaming.set(None),
                                _ => {}
                            },
                            onblur: move |_| {
                                if let Some(name) = renaming() {
                                    crate::actions::set_alias(app_state, &name);
                                    renaming.set(None);
                                }
                            },
                        }
                    } else {
                        button {
                            class: "me-alias",
                            "data-tour": "me",
                            title: tr(lang, "device_list.rename"),
                            onclick: {
                                let typed = if alias != own_name { alias.clone() } else { String::new() };
                                move |_| renaming.set(Some(typed.clone()))
                            },
                            span { class: "me-alias-text", "{alias}" }
                            Icon { name: Ic::Edit, size: 16 }
                        }
                    }
                    div { class: "me-sub",
                        span { dir: "ltr", "{id_line}" }
                        if running {
                            span { {tr(lang, "device_list.ready_to_receive")} }
                        } else if !receiving {
                            span { {tr(lang, "device_list.not_receiving")} }
                        }
                    }
                }
                div { class: "me-receive",
                    "data-tour": "receive",
                    button {
                        class: if receiving { "switch on" } else { "switch" },
                        role: "switch",
                        title: tr(lang, "device_list.while_off_other_devices_neither_see"),
                        "aria-label": tr(lang, "device_list.receive"),
                        "aria-checked": if receiving { "true" } else { "false" },
                        onclick: move |_| crate::actions::set_receiving(app_state, !receiving),
                        span { class: "switch-thumb" }
                    }
                    span { class: "me-receive-label", {tr(lang, "device_list.receive")} }
                }
                button {
                    class: "icon-btn",
                    "data-tour": "info",
                    title: tr(lang, "device_list.info"),
                    onclick: move |_| show_info.set(!show_info()),
                    Icon { name: Ic::Info }
                }
                // What other devices show about this one, as on their rows: the device's own
                // name when it goes by another, its model, and how to reach it. A row of its own
                // under the name, so a long name keeps the card's width.
                div { class: "row-badges me-badges", dir: "ltr",
                    if alias != own_name {
                        span { class: "badge", title: tr(lang, "device_list.device_name"), "{own_name}" }
                    }
                    if let Some(model) = model {
                        span { class: "badge", title: tr(lang, "device_list.model"), "{model}" }
                    }
                    if running {
                        span { class: "badge", if https { "HTTPS" } else { "HTTP" } }
                    }
                    for ip in ips.iter().take(2) {
                        span { class: "badge",
                            if running { "{ip}:{port}" } else { "{ip}" }
                        }
                    }
                }
            }
            if let Some(err) = server_error {
                div { class: "notice error",
                    Icon { name: Ic::Error, size: 20 }
                    span { "{err}" }
                }
            } else if port != DEFAULT_PORT {
                div { class: "notice",
                    Icon { name: Ic::Info, size: 20 }
                    span {
                        {lang.format("device_list.port_default_port_is_in_use", &[("DEFAULT_PORT", DEFAULT_PORT.to_string()), ("port", port.to_string())])}
                    }
                }
            }
            if show_info() {
                div { class: "card info-card",
                    div { class: "info-grid",
                        span { {tr(lang, "device_list.alias")} }
                        span { class: "selectable", "{alias}" }
                        span { "IP:" }
                        span { class: "selectable",
                            if ips.is_empty() {
                                {tr(lang, "device_list.unknown")}
                            }
                            for ip in ips.iter() {
                                div { "{ip}" }
                            }
                        }
                        span { {tr(lang, "common.port")} }
                        span { class: "selectable", "{port}" }
                    }
                }
            }
            div { class: "quick-save-row",
                "data-tour": "quick-save",
                div {
                    div { class: "quick-save-label",
                        {tr(lang, "common.quick_save")}
                        // Phone only (CSS): the explanation below opens from here.
                        button {
                            class: "quick-save-info",
                            title: tr(lang, "device_list.info"),
                            "aria-expanded": if quick_save_help() { "true" } else { "false" },
                            onclick: move |_| quick_save_help.set(!quick_save_help()),
                            Icon { name: Ic::Info, size: 18 }
                        }
                    }
                    div { class: "body-small muted quick-save-hint",
                        {quick_save_hint(quick_save, any_trusted, lang)}
                    }
                }
                div {
                    class: "segmented",
                    role: "radiogroup",
                    "aria-label": tr(lang, "common.quick_save"),
                    for (mode, key) in [
                        (QuickSave::Off, "settings_tab.off"),
                        (QuickSave::Favorites, "common.favorites"),
                        (QuickSave::On, "settings_tab.on"),
                    ] {
                        button {
                            key: "{mode.as_str()}",
                            class: if quick_save == mode { "segment selected" } else { "segment" },
                            role: "radio",
                            "aria-checked": if quick_save == mode { "true" } else { "false" },
                            onclick: move |_| set_quick_save(app_state, mode),
                            {tr(lang, key)}
                        }
                    }
                }
            }
            if quick_save_help() {
                div { class: "body-small muted quick-save-help",
                    {quick_save_hint(quick_save, any_trusted, lang)}
                }
            }

            if receive_link {
                div { class: "card selection-card",
                    div { class: "selection-head",
                        div { class: "title-medium", {tr(lang, "common.receive_via_link")} }
                        button {
                            class: "icon-btn secondary",
                            title: tr(lang, "device_list.turn_off"),
                            onclick: move |_| set_receive_link(app_state, false),
                            Icon { name: Ic::Close }
                        }
                    }
                    div { class: "muted",
                        {tr(lang, "device_list.open_this_link_in_a_browser")}
                    }
                    for ip in ips.iter() {
                        div { key: "{ip}", class: "link-text selectable", dir: "ltr", "{link_scheme}://{ip}:{port}/receive" }
                    }
                    div { class: "muted",
                        {tr(lang, "device_list.each_transfer_asks_you_first_unless")}
                    }
                }
            }

            // Choose first, then tap a device: the files wait in the card below until then.
            if !web_share {
                div { class: "send-bar",
                    button {
                        class: "send-chip",
                        "data-tour": "send-files",
                        onclick: move |_| async move { add_to_selection(app_state, pick_files().await) },
                        Icon { name: Ic::File, size: 24 }
                        span { {tr(lang, "device_list.file")} }
                    }
                    button {
                        class: "send-chip",
                        "data-tour": "send-media",
                        title: tr(lang, "common.photos_videos"),
                        onclick: move |_| async move { add_to_selection(app_state, pick_media().await) },
                        Icon { name: Ic::Image, size: 24 }
                        span { {tr(lang, "device_list.media")} }
                    }
                    button {
                        class: "send-chip",
                        "data-tour": "send-paste",
                        title: tr(lang, "device_list.what_is_on_the_clipboard"),
                        onclick: move |_| paste_into_selection(app_state),
                        Icon { name: Ic::Paste, size: 24 }
                        span { {tr(lang, "common.paste")} }
                    }
                    button {
                        class: "send-chip text-chip",
                        "data-tour": "send-text",
                        onclick: move |_| text_open.set(true),
                        Icon { name: Ic::Text, size: 24 }
                        span { {tr(lang, "common.text")} }
                    }
                    if CAN_PICK_FOLDER {
                        button {
                            class: "send-chip",
                            "data-tour": "send-folder",
                            onclick: move |_| async move { add_to_selection(app_state, pick_folder().await) },
                            Icon { name: Ic::Folder, size: 24 }
                            span { {tr(lang, "common.folder")} }
                        }
                    }
                    if crate::platform::picks_apps() {
                        button {
                            class: "send-chip",
                            "data-tour": "send-apps",
                            title: tr(lang, "device_list.installed_apps"),
                            onclick: move |_| apps_open.set(true),
                            Icon { name: Ic::Apps, size: 24 }
                            span { {tr(lang, "device_list.app")} }
                        }
                    }
                    // As in SHAREit: the app itself, for a phone that does not have it yet. The
                    // dialog it opens says what it is for.
                    if has_own_apk {
                        button {
                            class: "send-chip app-chip",
                            "data-tour": "share-app",
                            title: tr(lang, "common.send_glidesend"),
                            onclick: move |_| share_app_open.set(true),
                            span { class: "app-logo", dangerous_inner_html: APP_LOGO_SVG }
                            span { "GlideSend" }
                        }
                    }
                }
            }
            if text_open() {
                TextDialog { app_state, open: text_open }
            }
            if apps_open() {
                AppsDialog { app_state, open: apps_open }
            }
            if share_app_open() {
                ShareAppDialog { app_state, open: share_app_open }
            }
            if has_queue || web_share {
                SelectionCard { app_state }
            }

            if let Some(keys) = picking.clone() {
                PickBar { app_state, picked, keys, visible: visible_keys.clone() }
            } else {
            div { class: "devices-head",
                div { class: "title-medium", {tr(lang, "common.devices")} }
                button {
                    class: if scanning { "icon-btn spinning" } else { "icon-btn" },
                    "data-tour": "scan",
                    title: tr(lang, "device_list.scan"),
                    onclick: move |_| {
                        // Done now, not at the next round: the devices listed are asked at once
                        // and the network is scanned for new ones.
                        crate::actions::check_devices_now(app_state);
                        if !scanning {
                            start_network_scan(app_state);
                        }
                    },
                    Icon { name: Ic::Sync }
                }
                button {
                    class: "icon-btn",
                    "data-tour": "address",
                    title: tr(lang, "device_list.manual_sending"),
                    onclick: move |_| address_open.set(true),
                    Icon { name: Ic::Target }
                }
                button {
                    class: if fast_running || on_phone_network || fast_join.is_active() { "icon-btn selected" } else { "icon-btn" },
                    "data-tour": "fast-mode",
                    title: tr(lang, "common.fast_mode"),
                    onclick: move |_| fast_open.set(true),
                    Icon { name: Ic::FastMode }
                }
                if hosts_fast_mode() {
                    button {
                        class: "icon-btn",
                        "data-tour": "scan-code",
                        title: tr(lang, "common.scan_code"),
                        onclick: move |_| scan_open.set(true),
                        Icon { name: Ic::Scan }
                    }
                }
                button {
                    class: "icon-btn",
                    "data-tour": "favorites",
                    title: tr(lang, "common.favorites"),
                    onclick: move |_| favorites_open.set(true),
                    Icon { name: Ic::FavoriteBorder }
                }
                span { class: "menu-anchor",
                    button {
                        class: if send_menu_open() { "icon-btn selected" } else { "icon-btn" },
                        "data-tour": "send-menu",
                        title: tr(lang, "device_list.send_mode"),
                        onclick: move |_| send_menu_open.set(!send_menu_open()),
                        Icon { name: Ic::Settings }
                    }
                    if send_menu_open() {
                        div { class: "menu-scrim", "data-back": "2", onclick: move |_| send_menu_open.set(false) }
                        div { class: "menu",
                            for (mode, key) in [
                                (Some(SendMode::Single), "device_list.single_recipient"),
                                (Some(SendMode::Multiple), "device_list.multiple_recipients"),
                                (None, "selection_card.share_via_link"),
                            ] {
                                button {
                                    key: "{key}",
                                    class: "menu-item",
                                    onclick: move |_| {
                                        send_menu_open.set(false);
                                        choose_send_mode(app_state, mode);
                                    },
                                    span { class: "menu-check",
                                        if (mode.is_none() && web_share) || (!web_share && mode == Some(send_mode)) {
                                            Icon { name: Ic::CheckCircle, size: 18 }
                                        }
                                    }
                                    span { {tr(lang, key)} }
                                }
                            }
                        }
                    }
                }
            }
            }

            // Always there, also with no device on the network: All still holds every chat.
            div { class: "list-filters", role: "tablist",
                "data-tour": "filters",
                for (choice, key, count) in [
                    (ListFilter::All, "device_list.all", None),
                    (ListFilter::Online, "device_list.online", Some(online_count)),
                    (ListFilter::Favorites, "common.favorites", Some(favorite_count)),
                ] {
                    button {
                        key: "{key}",
                        class: if shown == choice { "filter-chip on" } else { "filter-chip" },
                        role: "tab",
                        "aria-selected": if shown == choice { "true" } else { "false" },
                        "data-filter": "{key}",
                        onclick: move |_| {
                            // What is picked stays what is shown.
                            filter.set(choice);
                            picked.set(None);
                        },
                        if shown == choice {
                            Icon { name: Ic::Check, size: 18 }
                        }
                        span { {tr(lang, key)} }
                        if let Some(n) = count {
                            span { class: "filter-count", "{n}" }
                        }
                    }
                }
            }

            if discovery_off && receiving {
                div { class: "notice",
                    Icon { name: Ic::Info, size: 20 }
                    span {
                        {tr(lang, "device_list.automatic_discovery_is_off_because_another")}
                    }
                }
            }

            if fast_running {
                FastModeCard { app_state, open: fast_open }
            }
            if fast_join != FastJoin::Off {
                FastJoinCard { app_state, scan_open }
            }
            if on_phone_network {
                div { class: "notice",
                    Icon { name: Ic::FastMode, size: 20 }
                    span {
                        {tr(lang, "device_list.this_device_is_on_another_devices")}
                    }
                }
            }

            if rows.is_empty()
                && (shown == ListFilter::Favorites
                    || (any_rows && !(shown == ListFilter::Online && (scanning || FIRST_LOOK()))))
            {
                div { class: "list-empty",
                    if shown == ListFilter::Favorites {
                        {if cfg!(any(target_os = "android", target_os = "ios")) {
                            tr(lang, "device_list.no_favorites_yet_long_press_a")
                        } else {
                            tr(lang, "device_list.no_favorites_yet_right_click_a")
                        }}
                    } else {
                        {tr(lang, "device_list.no_devices_on_the_network_right")}
                    }
                }
            } else if rows.is_empty() {
                div { class: "device-row placeholder",
                    span { class: "device-avatar cycling",
                        Icon { name: Ic::Mobile, size: 28 }
                        Icon { name: Ic::Desktop, size: 28 }
                        Icon { name: Ic::Web, size: 28 }
                        Icon { name: Ic::Terminal, size: 28 }
                    }
                    span { class: "device-row-body",
                        span { class: "device-row-title", {tr(lang, "device_list.looking_for_devices")} }
                        span { class: "device-row-line", {tr(lang, "device_list.open_glidesend_on_the_other_device")} }
                    }
                }
            } else {
                div { class: "device-rows",
                    for row in rows {
                        DeviceRowView { key: "{row.key}", app_state, selected: open.as_deref() == Some(row.key.as_str()), row, info_for, fast_open, scan_open, picked }
                    }
                }
            }

            div { class: "troubleshoot-row",
                button {
                    class: "text-btn",
                    onclick: move |_| troubleshoot_open.set(true),
                    {tr(lang, "common.troubleshoot")}
                }
            }
            p { class: "help-text",
                {tr(lang, "device_list.please_ensure_that_the_desired_target")}
            }
            div { style: "height: 24px;" }

            if address_open() {
                AddressDialog { app_state, open: address_open }
            }
            if favorites_open() {
                FavoritesDialog { app_state, open: favorites_open }
            }
            if troubleshoot_open() {
                TroubleshootDialog { app_state, open: troubleshoot_open }
            }
            if fast_open() {
                FastModeDialog { app_state, open: fast_open, scan_open }
            }
            if scan_open() {
                crate::scanner::ScanDialog { app_state, open: scan_open }
            }
            if let Some(key) = info_for() {
                DeviceInfoDialog { app_state, device_key: key, open: info_for }
            }
        }
    }
}

/// The bar over the list while devices are picked: how many, and what to do with them all at
/// once. Back, Escape or the cross ends picking.
#[component]
fn PickBar(
    app_state: Signal<AppState>,
    mut picked: Signal<Option<Vec<String>>>,
    keys: Vec<String>,
    visible: Vec<String>,
) -> Element {
    let mut confirm_delete = use_signal(|| false);
    let delete_files = use_signal(|| false);
    let st = app_state.read();
    let lang = st.lang;
    let (received, received_bytes) = received_in(&st, &keys);
    let all_favorite = keys.iter().all(|k| st.is_favorite(k));
    let all_pinned = keys.iter().all(|k| st.pinned.contains(k));
    let any_online = keys.iter().any(|k| st.peers.contains_key(k.as_str()));
    drop(st);
    let count = keys.len();
    let all_picked = visible.iter().all(|k| keys.contains(k));
    let send_keys = keys.clone();
    let fav_keys = keys.clone();
    let pin_keys = keys.clone();
    let delete_keys = keys.clone();
    rsx! {
        div { class: "devices-head pick-bar",
            button {
                class: "icon-btn",
                "data-back": "2",
                "data-pick-close": "",
                title: tr(lang, "pick_bar.done"),
                onclick: move |_| picked.set(None),
                Icon { name: Ic::Close }
            }
            div { class: "title-medium", "aria-live": "polite",
                {lang.format("pick_bar.count_selected", &[("count", count.to_string())])}
            }
            if !all_picked {
                button {
                    class: "icon-btn",
                    title: tr(lang, "pick_bar.select_all"),
                    onclick: move |_| picked.set(Some(visible.clone())),
                    Icon { name: Ic::SelectAll }
                }
            }
            button {
                class: "icon-btn",
                "data-pick-send": "",
                disabled: !any_online,
                title: if any_online {
                    tr(lang, "pick_bar.send_files_to_them")
                } else {
                    tr(lang, "pick_bar.none_of_them_is_on_the")
                },
                onclick: move |_| send_to_picked(app_state, picked, send_keys.clone()),
                Icon { name: Ic::Send }
            }
            button {
                class: if all_favorite { "icon-btn selected" } else { "icon-btn" },
                "data-pick-favorite": "",
                title: if all_favorite {
                    tr(lang, "pick_bar.remove_from_favorites")
                } else {
                    tr(lang, "pick_bar.add_to_favorites")
                },
                onclick: move |_| favorite_picked(app_state, picked, &fav_keys),
                Icon { name: if all_favorite { Ic::Favorite } else { Ic::FavoriteBorder } }
            }
            button {
                class: if all_pinned { "icon-btn selected" } else { "icon-btn" },
                "data-pick-pin": "",
                title: if all_pinned { tr(lang, "pick_bar.unpin") } else { tr(lang, "pick_bar.pin_to_the_top") },
                onclick: move |_| pin_picked(app_state, picked, &pin_keys),
                Icon { name: Ic::Pin }
            }
            button {
                class: "icon-btn",
                "data-pick-delete": "",
                title: tr(lang, "common.delete"),
                onclick: move |_| confirm_delete.set(true),
                Icon { name: Ic::Delete }
            }
        }
        if confirm_delete() {
            div { class: "scrim", "data-back": "2", onclick: move |_| confirm_delete.set(false),
                div { class: "dialog", onclick: move |ev| ev.stop_propagation(),
                    div { class: "dialog-title",
                        if count == 1 {
                            {tr(lang, "pick_bar.delete_this_chat")}
                        } else {
                            {lang.format("pick_bar.delete_count_chats", &[("count", count.to_string())])}
                        }
                    }
                    div { class: "muted",
                        if delete_files() {
                            {tr(lang, "pick_bar.their_messages_go_from_this_device")}
                        } else {
                            {tr(lang, "pick_bar.their_messages_go_from_this_device_2")}
                        }
                    }
                    if !received.is_empty() {
                        CheckRow {
                            on: delete_files,
                            text: discard_words(None, received.len(), received_bytes, lang).0,
                            sub: discard_words(None, received.len(), received_bytes, lang).1,
                        }
                    }
                    div { class: "dialog-actions",
                        button { class: "text-btn", onclick: move |_| confirm_delete.set(false), {tr(lang, "common.cancel")} }
                        button {
                            class: "text-btn danger",
                            "data-confirm-delete": "",
                            onclick: move |_| {
                                confirm_delete.set(false);
                                delete_picked(app_state, picked, &delete_keys, delete_files());
                            },
                            {tr(lang, "common.delete")}
                        }
                    }
                }
            }
        }
    }
}

/// Sends to the picked devices on the network the files waiting in the card, or, with none,
/// the files picked now.
fn send_to_picked(
    mut app_state: Signal<AppState>,
    mut picked: Signal<Option<Vec<String>>>,
    keys: Vec<String>,
) {
    spawn(async move {
        let (online, waiting, lang) = {
            let st = app_state.peek();
            let online: Vec<String> =
                keys.iter().filter(|k| st.peers.contains_key(k.as_str())).cloned().collect();
            let waiting = if st.web_share_active { Vec::new() } else { st.queue.clone() };
            (online, waiting, st.lang)
        };
        if online.is_empty() {
            return;
        }
        let files = if waiting.is_empty() { pick_files().await } else { waiting.clone() };
        if files.is_empty() {
            return;
        }
        if !waiting.is_empty() {
            app_state.write().queue.clear();
        }
        picked.set(None);
        for key in &online {
            send_files(app_state, key.clone(), files.clone());
        }
        if let [only] = online.as_slice() {
            open_chat(app_state, only.clone());
            return;
        }
        let left_out = keys.len() - online.len();
        let mut note =
            lang.format("send_to_picked.sending_to_value_devices", &[("value", online.len().to_string())]);
        if left_out > 0 {
            note.push_str(&lang.format(
                "send_to_picked.left_out_off_the_network_were",
                &[("left_out", left_out.to_string())],
            ));
        }
        app_state.write().status_banner = Some(note);
    });
}

/// Adds the picked devices to the favorites, or takes them off when all are.
fn favorite_picked(
    mut app_state: Signal<AppState>,
    mut picked: Signal<Option<Vec<String>>>,
    keys: &[String],
) {
    {
        let mut st = app_state.write();
        let lang = st.lang;
        let on = st.toggle_favorites(keys);
        save_favorites(&st);
        st.status_banner = Some(
            if on {
                tr(lang, "favorite_picked.added_to_favorites")
            } else {
                tr(lang, "favorite_picked.removed_from_favorites")
            }
            .to_string(),
        );
    }
    sync_quick_save(app_state);
    picked.set(None);
}

/// Pins the picked chats to the top of the list, or unpins them when all are.
fn pin_picked(mut app_state: Signal<AppState>, mut picked: Signal<Option<Vec<String>>>, keys: &[String]) {
    {
        let mut st = app_state.write();
        let lang = st.lang;
        let on = st.toggle_pins(keys);
        save_pref(&st.config_dir, "pinned", &st.pinned.join(" "));
        st.status_banner = Some(
            if on { tr(lang, "pin_picked.pinned_to_the_top") } else { tr(lang, "pin_picked.unpinned") }
                .to_string(),
        );
    }
    picked.set(None);
}

/// Deletes the picked chats (see [`AppState::delete_chats`]); with `files`, also the files
/// they received, from this device (see [`crate::trash`]).
fn delete_picked(
    mut app_state: Signal<AppState>,
    mut picked: Signal<Option<Vec<String>>>,
    keys: &[String],
    files: bool,
) {
    let (list, folders, lang) = {
        let mut st = app_state.write();
        let lang = st.lang;
        // Before the messages go: what they saved, and the folders they saved it to.
        let list = if files { received_in(&st, keys).0 } else { Vec::new() };
        let folders = st.save_folders();
        st.delete_chats(keys);
        crate::actions::save_history(&st);
        save_auto_copy(&st);
        save_pref(&st.config_dir, "pinned", &st.pinned.join(" "));
        (list, folders, lang)
    };
    crate::actions::discard_and_say(
        app_state,
        list,
        folders,
        crate::actions::Deleted::Chats(keys.len()),
        lang,
    );
    picked.set(None);
}

/// The files the finished messages of these chats received and saved here (deleting a chat
/// keeps what is still moving), and their bytes.
fn received_in(st: &AppState, keys: &[String]) -> (Vec<(PathBuf, usize)>, u64) {
    AppState::received_files(st.transfers.iter().filter(|t| keys.contains(&t.peer) && !t.status.is_active()))
}

#[component]
fn DeviceRowView(
    app_state: Signal<AppState>,
    row: DeviceRow,
    selected: bool,
    mut info_for: Signal<Option<String>>,
    mut fast_open: Signal<bool>,
    mut scan_open: Signal<bool>,
    picked: Signal<Option<Vec<String>>>,
) -> Element {
    // A press in progress (its number, 0 for none), and whether it became a long press: the
    // click that follows a long press is not a tap.
    let mut press = use_signal(|| 0u64);
    let mut held = use_signal(|| false);
    let key = row.key.clone();
    let press_key = row.key.clone();
    let menu_key = row.key.clone();
    let info_key = row.key.clone();
    let lang = app_state.read().lang;
    let time = row.time.map(|t| clock(t, lang));
    let spoken_line = row.spoken.is_some();
    let picking = picked.read().is_some();
    let is_picked = picked.read().as_ref().is_some_and(|keys| keys.contains(&row.key));
    let moving = row.progress.is_some();
    let class = match (is_picked, selected, row.asking, moving) {
        (true, ..) => "device-row picked",
        (false, true, ..) => "device-row selected",
        (false, false, true, _) => "device-row asking",
        (false, false, false, true) => "device-row moving",
        _ => "device-row",
    };
    rsx! {
        div { class: "device-row-wrap",
            "data-tour": "device-row",
        button {
            class,
            "aria-pressed": picking.then_some(if is_picked { "true" } else { "false" }),
            onclick: move |_| {
                if held() {
                    held.set(false);
                } else if picked.peek().is_some() {
                    toggle_pick(picked, &key);
                } else {
                    tap_device(app_state, key.clone());
                }
            },
            // Held down: the device is picked, as in a chat list. A right-click picks it at once.
            onpointerdown: move |ev| {
                held.set(false);
                if ev.trigger_button().is_some_and(|b| b != dioxus::html::input_data::MouseButton::Primary) {
                    return;
                }
                static PRESSES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
                let n = PRESSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                press.set(n);
                let key = press_key.clone();
                spawn(async move {
                    tokio::time::sleep(Duration::from_millis(LONG_PRESS_MS)).await;
                    if *press.peek() == n {
                        press.set(0);
                        held.set(true);
                        start_pick(picked, &key);
                    }
                });
            },
            onpointerup: move |_| press.set(0),
            onpointercancel: move |_| press.set(0),
            onpointerleave: move |_| press.set(0),
            oncontextmenu: move |ev| {
                ev.prevent_default();
                press.set(0);
                start_pick(picked, &menu_key);
            },
            span { class: if is_picked { "device-avatar picked" } else { "device-avatar" },
                if is_picked {
                    Icon { name: Ic::Check, size: 28 }
                } else {
                    Icon { name: row.icon, size: 28 }
                }
                if row.online {
                    span { class: "online-dot" }
                }
            }
            span { class: "device-row-body",
                span { class: "device-row-top",
                    span { class: "device-row-title", "{row.alias}" }
                    if row.pinned.is_some() {
                        span { class: "fav-mark pin-mark", title: tr(lang, "device_row_view.pinned"),
                            Icon { name: Ic::Pin, size: 14 }
                        }
                    }
                    if row.favorite {
                        span { class: "fav-mark", title: tr(lang, "device_row_view.in_favorites"),
                            Icon { name: Ic::Favorite, size: 14 }
                        }
                    }
                    if let Some(t) = time {
                        span { class: "device-row-time", "{t}" }
                    }
                }
                if let Some(status) = row.status.clone() {
                    span { class: "row-status {status.tone}",
                        Icon { name: status.icon, size: 16 }
                        span { "{status.text}" }
                    }
                }
                span {
                    class: if row.busy { "device-row-line busy" } else { "device-row-line" },
                    dir: "auto",
                    "aria-hidden": if spoken_line { "true" } else { "false" },
                    "{row.line}"
                }
                if let Some(spoken) = row.spoken {
                    span { class: "sr-only", "{spoken}" }
                }
                // The same bar as the chat's.
                if let Some(pct) = row.progress {
                    span { class: "progress-bar row-bar", "aria-hidden": "true",
                        span { class: "progress-bar-fill", style: "width: {pct:.1}%;" }
                    }
                    if let Some(sizes) = row.sizes.clone() {
                        span { class: "row-sizes", dir: "ltr", "{sizes}" }
                    }
                }
                if row.online {
                    span { class: "row-badges", dir: "ltr",
                        if let Some(model) = row.model {
                            span { class: "badge", "{model}" }
                        }
                        if let Some(https) = row.https {
                            span { class: "badge", if https { "HTTPS" } else { "HTTP" } }
                        }
                        if let Some(addr) = row.address {
                            span { class: "badge", "{addr}" }
                        }
                    }
                }
            }
        }
        // Connect again from the list too: the code shown again, or the scanner. The chat and
        // its history stay the device's.
        if let Some(hosted) = row.reconnect.filter(|_| !picking) {
            button {
                class: "row-again",
                title: if hosted { tr(lang, "device_row_view.show_your_code_again") } else { tr(lang, "device_row_view.scan_the_code_again") },
                onclick: move |_| {
                    if hosted {
                        if !matches!(app_state.peek().fast_mode, FastMode::On(_) | FastMode::Starting) {
                            crate::fastmode::send(FastInput::Start);
                        }
                        fast_open.set(true);
                    } else {
                        scan_open.set(true);
                    }
                },
                Icon { name: Ic::Retry, size: 18 }
                span { {tr(lang, "common.reconnect")} }
            }
        }
        // Linked now: end the link from the list too, as the chat's Fast Mode switch does. Not
        // while a transfer with it runs (that would cut it).
        if row.linked && !picking {
            button {
                class: "row-again row-unlink",
                disabled: row.busy,
                title: if row.busy {
                    tr(lang, "common.wait_for_the_transfer_to_finish")
                } else {
                    tr(lang, "device_row_view.end_the_direct_link_with_this")
                },
                onclick: {
                    let key = row.key.clone();
                    move |_| {
                        end_link_on_leave(app_state, &key, true);
                    }
                },
                Icon { name: Ic::Close, size: 18 }
                span { {tr(lang, "device_row_view.disconnect")} }
            }
        }
        if !picking {
            button {
                class: "icon-btn row-info",
                title: tr(lang, "device_row_view.device_info"),
                onclick: move |_| info_for.set(Some(info_key.clone())),
                Icon { name: Ic::Info, size: 20 }
            }
        }
        }
    }
}

/// Tapping a device: what was chosen first goes to it. With one recipient the choice is
/// cleared and the chat opens; with several, the choice stays for the next device.
fn tap_device(mut app_state: Signal<AppState>, key: String) {
    let (chosen, keep, lang) = {
        let mut st = app_state.write();
        let lang = st.lang;
        if st.web_share_active {
            (Vec::new(), false, lang)
        } else if st.send_mode == SendMode::Multiple && !st.queue.is_empty() {
            (st.queue.clone(), true, lang)
        } else {
            (std::mem::take(&mut st.queue), false, lang)
        }
    };
    if chosen.is_empty() {
        open_chat(app_state, key);
        return;
    }
    send_files(app_state, key.clone(), chosen);
    if keep {
        let alias = app_state.read().alias_of(&key);
        app_state.write().status_banner = Some(
            lang.format("tap_device.sending_to_alias_pick_another_device", &[("alias", alias.to_string())]),
        );
    } else {
        open_chat(app_state, key);
    }
}

/// Send-mode menu choice: one recipient, several, or a link (web share).
fn choose_send_mode(mut app_state: Signal<AppState>, mode: Option<SendMode>) {
    let web_share = app_state.read().web_share_active;
    match mode {
        None => {
            if !web_share {
                toggle_web_share(app_state);
            }
        }
        Some(mode) => {
            if web_share {
                toggle_web_share(app_state);
            }
            let dir = {
                let mut st = app_state.write();
                st.send_mode = mode;
                st.config_dir.clone()
            };
            save_pref(&dir, "send_mode", mode.as_str());
        }
    }
}

/// What is known about a device: LocalSend's device info, plus the heart.
#[component]
fn DeviceInfoDialog(
    app_state: Signal<AppState>,
    device_key: String,
    mut open: Signal<Option<String>>,
) -> Element {
    let key = device_key;
    let st = app_state.read();
    let lang = st.lang;
    let device = st.device(&key).cloned();
    let online = st.peers.contains_key(&key);
    let favorite = st.is_favorite(&key);
    drop(st);
    let Some(d) = device else {
        return rsx! {};
    };
    let kind = match d.device_type {
        Some(DeviceType::Mobile) => tr(lang, "device_info_dialog.mobile"),
        Some(DeviceType::Desktop) => tr(lang, "device_info_dialog.desktop"),
        Some(DeviceType::Web) => tr(lang, "device_info_dialog.web"),
        Some(DeviceType::Headless) => tr(lang, "device_info_dialog.headless"),
        Some(DeviceType::Server) => tr(lang, "device_info_dialog.server"),
        None => "—",
    };
    let model = d.device_model.clone().unwrap_or_else(|| "—".into());
    let connection = match d.protocol {
        ProtocolType::Https => tr(lang, "device_info_dialog.https_encrypted"),
        ProtocolType::Http => tr(lang, "device_info_dialog.http_not_encrypted"),
    };
    let state = if online { tr(lang, "common.online") } else { tr(lang, "device_info_dialog.not_seen_now") };
    let chat_key = key.clone();
    let fav_key = key.clone();
    rsx! {
        div { class: "scrim", "data-back": "2", onclick: move |_| open.set(None),
            div { class: "dialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "dialog-title", "{d.alias}" }
                div { class: "info-grid device-info",
                    span { {tr(lang, "device_info_dialog.status")} }
                    span { "{state}" }
                    span { {tr(lang, "device_info_dialog.type")} }
                    span { "{kind}" }
                    span { {tr(lang, "device_info_dialog.model")} }
                    span { class: "selectable", "{model}" }
                    span { "IP:" }
                    span { class: "selectable", dir: "ltr", "{d.ip}" }
                    span { {tr(lang, "common.port")} }
                    span { class: "selectable", dir: "ltr", "{d.port}" }
                    span { {tr(lang, "device_info_dialog.connection")} }
                    span { "{connection}" }
                    span { {tr(lang, "device_info_dialog.protocol_version")} }
                    span { dir: "ltr", "{d.version}" }
                    span { {tr(lang, "device_info_dialog.fingerprint")} }
                    span { class: "selectable fingerprint", dir: "ltr", "{d.fingerprint}" }
                }
                div { class: "dialog-actions",
                    button {
                        class: "text-btn",
                        onclick: move |_| toggle_favorite(app_state, &fav_key),
                        if favorite {
                            {tr(lang, "common.remove_from_favorites")}
                        } else {
                            {tr(lang, "common.add_to_favorites")}
                        }
                    }
                    span { class: "grow" }
                    button { class: "text-btn", onclick: move |_| open.set(None), {tr(lang, "common.close")} }
                    button {
                        class: "text-btn",
                        onclick: move |_| {
                            open.set(None);
                            open_chat(app_state, chat_key.clone());
                        },
                        {tr(lang, "device_info_dialog.open_chat")}
                    }
                }
            }
        }
    }
}

/// "Nobody yet", "1 device", "3 devices".
fn joined_text(lang: UiLang, clients: u32) -> String {
    if clients == 0 {
        lang.t("joined_text.nobody_yet").to_owned()
    } else {
        lang.plural("joined_text.devices", u64::from(clients), &[])
    }
}

/// Why Fast Mode stopped, in words.
fn fast_stop_text(lang: UiLang, reason: StopReason) -> String {
    let key = match reason {
        StopReason::Permission => "fast_stop_text.fast_mode_needs_the_nearby_devices",
        StopReason::WifiOff => "fast_stop_text.turn_wi_fi_on_first_it",
        StopReason::Unsupported => "fast_stop_text.this_device_doesnt_support_wi_fi",
        StopReason::Busy => "fast_stop_text.wi_fi_direct_is_busy_another",
        StopReason::NoGroup => "fast_stop_text.the_network_didnt_open_try_again",
        StopReason::Error(code) => {
            return lang
                .format("fast_stop_text.fast_mode_couldnt_start_error_code", &[("code", code.to_string())]);
        }
        StopReason::Lost => "fast_stop_text.the_network_closed_wi_fi_or",
        StopReason::Idle => "fast_stop_text.fast_mode_turned_off_after_10",
    };
    tr(lang, key).to_string()
}

/// The running Fast Mode on the Devices page (Android): its network, and Stop.
#[component]
fn FastModeCard(app_state: Signal<AppState>, mut open: Signal<bool>) -> Element {
    let st = app_state.read();
    let lang = st.lang;
    let fast = st.fast_mode.clone();
    drop(st);
    let (title, line, on) = match &fast {
        FastMode::Starting => (tr(lang, "fast_mode_card.fast_mode_is_starting"), String::new(), false),
        FastMode::On(net) => {
            // The name and the password are in the dialog; the line keeps what changes.
            let mut parts: Vec<String> = net.band_label().map(str::to_string).into_iter().collect();
            parts.push(joined_text(lang, net.clients));
            (tr(lang, "fast_mode_card.fast_mode_is_on"), parts.join(" · "), true)
        }
        _ => return rsx! {},
    };
    rsx! {
        div { class: "card fast-card",
            Icon { name: Ic::FastMode, size: 24 }
            div { class: "fast-card-body",
                div { class: "fast-card-title", "{title}" }
                if !line.is_empty() {
                    div { class: "muted fast-card-line", dir: "auto", "{line}" }
                }
            }
            if on {
                button { class: "text-btn", onclick: move |_| open.set(true), {tr(lang, "fast_mode_card.code")} }
            }
            button {
                class: "text-btn",
                onclick: move |_| crate::fastmode::send(FastInput::Stop),
                {tr(lang, "common.stop")}
            }
        }
    }
}

/// Why joining a scanned network stopped, in words.
fn join_error_text(lang: UiLang, error: JoinError) -> String {
    let key = match error {
        JoinError::Permission => "join_error_text.joining_needs_the_nearby_devices_permission",
        JoinError::WifiOff => "fast_stop_text.turn_wi_fi_on_first_it",
        JoinError::Unsupported => "join_error_text.joining_by_code_needs_android_10",
        JoinError::Busy => "join_error_text.wi_fi_direct_is_busy_right",
        JoinError::NotFound => "join_error_text.couldnt_find_the_other_phones_network",
        JoinError::Lost => "join_error_text.the_other_phones_network_closed",
        JoinError::Error(code) => {
            return lang.format(
                "join_error_text.couldnt_join_the_network_error_code",
                &[("code", code.to_string())],
            );
        }
    };
    tr(lang, key).to_string()
}

/// Joining another phone's Fast Mode network from its scanned code, on the Devices page.
#[component]
fn FastJoinCard(app_state: Signal<AppState>, mut scan_open: Signal<bool>) -> Element {
    let st = app_state.read();
    let lang = st.lang;
    let join = st.fast_join.clone();
    drop(st);
    let (title, line, failed) = match &join {
        FastJoin::Joining { ssid } => {
            (tr(lang, "fast_join_card.joining_the_other_phone"), ssid.clone(), false)
        }
        FastJoin::Joined { ssid, .. } => {
            (tr(lang, "fast_join_card.connected_to_the_other_phones_fast"), ssid.clone(), false)
        }
        FastJoin::Failed(error) => {
            (tr(lang, "fast_join_card.couldnt_connect"), join_error_text(lang, *error), true)
        }
        FastJoin::Off => return rsx! {},
    };
    rsx! {
        div { class: if failed { "card fast-card failed" } else { "card fast-card" },
            Icon { name: if failed { Ic::Error } else { Ic::FastMode }, size: 24 }
            div { class: "fast-card-body",
                div { class: "fast-card-title", "{title}" }
                div { class: if failed { "muted fast-card-why" } else { "muted fast-card-line" }, dir: "auto", "{line}" }
            }
            if failed {
                button {
                    class: "text-btn",
                    onclick: move |_| {
                        crate::fastmode::send(FastInput::Leave);
                        scan_open.set(true);
                    },
                    {tr(lang, "fast_join_card.scan_again")}
                }
                button {
                    class: "icon-btn",
                    title: tr(lang, "fast_join_card.dismiss"),
                    onclick: move |_| crate::fastmode::send(FastInput::Leave),
                    Icon { name: Ic::Close, size: 20 }
                }
            } else {
                button {
                    class: "text-btn",
                    onclick: move |_| crate::fastmode::send(FastInput::Leave),
                    {tr(lang, "fast_join_card.leave")}
                }
            }
        }
    }
}

/// How long to look for the app on the phone whose network was joined from its code.
const FIND_HOST_FOR: Duration = Duration::from_secs(20);

/// Finds GlideSend on the phone whose Fast Mode network this one joined from its code, tells it
/// about this device, and opens it as a tap would: files waiting go to it at once. Android
/// reports the join before this phone has its address there, so the phone is asked every second
/// for a while. GlideSend listens on the next port when another app holds the standard one.
pub fn find_fast_mode_host(mut app_state: Signal<AppState>, address: Ipv4Addr) {
    let (tuning, identity, me, lang) = {
        let st = app_state.read();
        (st.tuning.clone(), st.tls_identity.clone(), st.self_info.clone(), st.lang)
    };
    let Ok(client) = GlideSendClient::new(tuning, identity) else {
        return;
    };
    crate::actions::spawn_detached(async move {
        let started = Instant::now();
        let ip = IpAddr::V4(address);
        while started.elapsed() < FIND_HOST_FOR {
            let still_joined =
                matches!(&app_state.peek().fast_join, FastJoin::Joined { host, .. } if *host == address);
            if !still_joined {
                return;
            }
            let wait = Duration::from_secs(2);
            let (standard, next) =
                tokio::join!(client.probe(ip, DEFAULT_PORT, wait), client.probe(ip, DEFAULT_PORT + 1, wait));
            if let Some(peer) = standard.or(next) {
                let key = peer.fingerprint.clone();
                eprintln!(
                    "glidesend fast join: GlideSend found there after {} ms",
                    started.elapsed().as_millis()
                );
                client.register_with(&peer, &me, Duration::from_secs(2)).await;
                {
                    let mut st = app_state.write();
                    st.probed(peer);
                    st.link_up(&key, false);
                    crate::actions::save_history(&st);
                }
                tap_device(app_state, key);
                return;
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
        app_state.write().status_banner =
            Some(tr(lang, "find_fast_mode_host.joined_the_other_phones_network_but").to_string());
    });
}

/// Fast Mode, as in SHAREit. On Android this phone either opens its own Wi-Fi network and shows
/// its code (a QR code, the name and the password), or scans another phone's code and joins its
/// network; on a computer it says how to join a phone's.
#[component]
fn FastModeDialog(
    app_state: Signal<AppState>,
    mut open: Signal<bool>,
    mut scan_open: Signal<bool>,
) -> Element {
    let st = app_state.read();
    let lang = st.lang;
    let fast = st.fast_mode.clone();
    let joined_here = on_fast_mode_network(&st.local_ips);
    drop(st);

    let intro = tr(lang, "fast_mode_dialog.one_device_opens_its_own_wi");
    let join_intro = tr(lang, "fast_mode_dialog.an_android_phone_or_tablet_with");

    if !hosts_fast_mode() {
        return rsx! {
            div { class: "scrim", "data-back": "2", onclick: move |_| open.set(false),
                div { class: "dialog fast-dialog", onclick: move |ev| ev.stop_propagation(),
                    div { class: "dialog-title", {tr(lang, "common.fast_mode")} }
                    div { class: "muted", {join_intro} }
                    ol { class: "fast-steps",
                        li { {tr(lang, "fast_mode_dialog.on_the_phone_or_tablet_open")} }
                        li { {tr(lang, "fast_mode_dialog.here_open_the_wi_fi_menu")} }
                        li { {tr(lang, "fast_mode_dialog.type_the_password_it_shows")} }
                    }
                    div { class: "muted",
                        {tr(lang, "fast_mode_dialog.glidesend_finds_it_by_itself_once")}
                    }
                    if joined_here {
                        div { class: "notice fast-joined",
                            Icon { name: Ic::CheckCircle, size: 20 }
                            span { {tr(lang, "fast_mode_dialog.this_computer_is_on_a_fast")} }
                        }
                    }
                    div { class: "dialog-actions",
                        button { class: "text-btn", onclick: move |_| open.set(false), {tr(lang, "common.ok")} }
                    }
                }
            }
        };
    }

    let pass_for_copy = match &fast {
        FastMode::On(net) => Some(net.passphrase.clone()),
        _ => None,
    };
    rsx! {
        div { class: "scrim", "data-back": "2", onclick: move |_| open.set(false),
            div { class: "dialog fast-dialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "dialog-title", {tr(lang, "common.fast_mode")} }
                match &fast {
                    FastMode::On(net) => {
                        let qr = crate::fastmode::qr_svg(&net.join_code()).unwrap_or_default();
                        let band = net.band_label();
                        let joined = joined_text(lang, net.clients);
                        rsx! {
                            div { class: "fast-qr", role: "img", dangerous_inner_html: "{qr}" }
                            div { class: "info-grid fast-info",
                                span { {tr(lang, "fast_mode_dialog.network")} }
                                span { class: "selectable", dir: "ltr", "{net.ssid}" }
                                span { {tr(lang, "fast_mode_dialog.password")} }
                                span { class: "selectable fast-pass", dir: "ltr", "{net.passphrase}" }
                                if let Some(b) = band {
                                    span { {tr(lang, "fast_mode_dialog.band")} }
                                    span { dir: "ltr", "{b}" }
                                }
                                span { {tr(lang, "fast_mode_dialog.joined")} }
                                span { "{joined}" }
                            }
                            div { class: "muted",
                                {tr(lang, "fast_mode_dialog.while_it_is_on_this_devices")}
                            }
                            if band == Some("2.4 GHz") {
                                div { class: "muted",
                                    {tr(lang, "fast_mode_dialog.5_ghz_wasnt_available_right_now")}
                                }
                            }
                            div { class: "muted",
                                {tr(lang, "fast_mode_dialog.another_phone_with_glidesend_tap_scan")}
                            }
                        }
                    }
                    FastMode::Starting => rsx! {
                        div { class: "muted",
                            {tr(lang, "fast_mode_dialog.opening_the_network_if_android_asks")}
                        }
                    },
                    FastMode::Off | FastMode::Stopped(_) => {
                        let stopped = match &fast {
                            FastMode::Stopped(reason) => Some((fast_stop_text(lang, *reason), *reason != StopReason::Idle)),
                            _ => None,
                        };
                        rsx! {
                            div { class: "muted", {intro} }
                            if let Some((why, failed)) = stopped {
                                div { class: if failed { "notice error" } else { "notice" },
                                    Icon { name: if failed { Ic::Error } else { Ic::Info }, size: 20 }
                                    span { "{why}" }
                                }
                            }
                            div { class: "fast-choices",
                                button {
                                    class: "fast-choice",
                                    onclick: move |_| {
                                        // Showing the code means receiving from the device that scans it.
                                        crate::actions::set_receiving(app_state, true);
                                        crate::fastmode::send(FastInput::Start);
                                    },
                                    Icon { name: Ic::QrCode, size: 32 }
                                    span { class: "fast-choice-text",
                                        span { class: "fast-choice-title", {tr(lang, "fast_mode_dialog.show_code")} }
                                        span { class: "muted",
                                            {tr(lang, "fast_mode_dialog.this_device_opens_its_network_the")}
                                        }
                                    }
                                }
                                button {
                                    class: "fast-choice",
                                    onclick: move |_| {
                                        open.set(false);
                                        scan_open.set(true);
                                    },
                                    Icon { name: Ic::Scan, size: 32 }
                                    span { class: "fast-choice-text",
                                        span { class: "fast-choice-title", {tr(lang, "common.scan_code")} }
                                        span { class: "muted",
                                            {tr(lang, "fast_mode_dialog.scan_the_code_on_the_other")}
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                div { class: "dialog-actions",
                    if let Some(pass) = pass_for_copy {
                        button {
                            class: "text-btn",
                            onclick: move |_| copy_message(app_state, &pass),
                            {tr(lang, "fast_mode_dialog.copy_password")}
                        }
                        span { class: "grow" }
                    }
                    if fast.is_running() {
                        button {
                            class: "text-btn",
                            onclick: move |_| crate::fastmode::send(FastInput::Stop),
                            {tr(lang, "common.stop")}
                        }
                        button { class: "text-btn", onclick: move |_| open.set(false), {tr(lang, "fast_mode_dialog.done")} }
                    } else {
                        button { class: "text-btn", onclick: move |_| open.set(false), {tr(lang, "common.close")} }
                    }
                }
            }
        }
    }
}

/// Why devices may not find each other, and what to try (LocalSend's "Troubleshoot").
#[component]
fn TroubleshootDialog(app_state: Signal<AppState>, mut open: Signal<bool>) -> Element {
    let st = app_state.read();
    let lang = st.lang;
    let port = st.self_info.port;
    let addresses: Vec<String> = st.local_ips.iter().map(|ip| format!("{ip}:{port}")).collect();
    drop(st);
    let tips: [(&str, &str); 4] = [
        ("troubleshoot_dialog.other_device_hidden_title", "troubleshoot_dialog.other_device_hidden_body"),
        ("troubleshoot_dialog.this_device_hidden_title", "troubleshoot_dialog.this_device_hidden_body"),
        ("troubleshoot_dialog.sending_fails_title", "troubleshoot_dialog.sending_fails_body"),
        ("troubleshoot_dialog.port_taken_title", "troubleshoot_dialog.port_taken_body"),
    ];
    rsx! {
        div { class: "scrim", "data-back": "2", onclick: move |_| open.set(false),
            div { class: "dialog apps-dialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "dialog-title", {tr(lang, "common.troubleshoot")} }
                div { class: "apps-list troubleshoot",
                    for (title, body) in tips {
                        div { key: "{title}", class: "tip",
                            div { class: "tip-title", {tr(lang, title)} }
                            div { class: "tip-body", {tr(lang, body)} }
                        }
                    }
                    div { class: "tip",
                        div { class: "tip-title", {tr(lang, "troubleshoot_dialog.this_devices_addresses")} }
                        if addresses.is_empty() {
                            div { class: "tip-body", {tr(lang, "troubleshoot_dialog.not_connected_to_a_network")} }
                        }
                        for a in addresses {
                            div { key: "{a}", class: "tip-body selectable", dir: "ltr", "{a}" }
                        }
                    }
                }
                div { class: "dialog-actions",
                    button { class: "text-btn", onclick: move |_| open.set(false), {tr(lang, "common.close")} }
                }
            }
        }
    }
}

/// Files chosen before a device: shared from another app, or for a link share.
#[component]
fn SelectionCard(mut app_state: Signal<AppState>) -> Element {
    let mut editing = use_signal(|| false);
    let st = app_state.read();
    let lang = st.lang;
    let queue = st.queue.clone();
    let web_share = st.web_share_active;
    let scheme = st.self_info.protocol.as_scheme();
    let port = st.self_info.port;
    let ips = st.local_ips.clone();
    let pin_set = st.receive_pin.is_some();
    drop(st);
    let total: u64 = queue.iter().map(|q| q.source.size()).sum();
    let count = queue.len();
    // The code for the link a phone most likely reaches: the Fast Mode network's when this
    // device opened one (a phone that joined from its code is there), else the first address.
    let share_qr = web_share
        .then(|| ips.iter().find(|ip| ip.as_str() == "192.168.49.1").or(ips.first()))
        .flatten()
        .and_then(|ip| crate::fastmode::qr_svg(&format!("{scheme}://{ip}:{port}")));

    rsx! {
        div { class: "card selection-card",
            div { class: "selection-head",
                div { class: "title-medium",
                    if web_share {
                        {tr(lang, "selection_card.share_via_link")}
                    } else {
                        {tr(lang, "selection_card.files_waiting_for_a_device")}
                    }
                }
                if count > 0 {
                    button {
                        class: "text-btn plain",
                        onclick: move |_| editing.set(!editing()),
                        if editing() {
                            {tr(lang, "selection_card.done")}
                        } else {
                            {tr(lang, "selection_card.edit")}
                        }
                    }
                    button {
                        class: "icon-btn secondary",
                        title: tr(lang, "selection_card.clear_selection"),
                        onclick: move |_| clear_selection(app_state),
                        Icon { name: Ic::Close }
                    }
                }
            }
            if count > 0 {
                div { class: "selection-meta",
                    {lang.format("selection_card.count_file_s_size", &[("count", count.to_string()), ("size", format_size(total))])}
                }
                div { class: "thumb-strip",
                    for item in queue.iter() {
                        if editing() {
                            button {
                                key: "{item.id}",
                                class: "thumb removable",
                                title: "{thumb_title(item)}",
                                onclick: {
                                    let id = item.id.clone();
                                    move |_| remove_from_selection(app_state, &id)
                                },
                                Icon { name: icon_for_name(item.source.display_name()), size: 26 }
                                span { class: "thumb-remove",
                                    Icon { name: Ic::Close, size: 14 }
                                }
                            }
                        } else {
                            span { key: "{item.id}", class: "thumb", title: "{thumb_title(item)}",
                                Icon { name: icon_for_name(item.source.display_name()), size: 26 }
                            }
                        }
                    }
                }
            }
            if web_share {
                div { class: "muted",
                    if count == 0 {
                        {tr(lang, "selection_card.choose_files_then_open_the_link")}
                    } else {
                        {tr(lang, "selection_card.open_this_link_in_any_browser")}
                    }
                }
                if count > 0 {
                    if let Some(qr) = share_qr.as_ref() {
                        div { class: "share-qr", role: "img", "aria-label": tr(lang, "selection_card.the_links_code"), dangerous_inner_html: "{qr}" }
                    }
                }
                for ip in ips.iter() {
                    div { class: "link-text selectable", "{scheme}://{ip}:{port}" }
                }
                if pin_set {
                    div { class: "muted", {tr(lang, "selection_card.protected_by_your_pin")} }
                }
            } else {
                div { class: "muted", {tr(lang, "selection_card.tap_a_device_below_to_send")} }
            }
            if web_share {
                div { class: "selection-actions",
                    // Back to sending to devices; the files chosen stay chosen.
                    button {
                        class: "text-btn plain selection-stop",
                        onclick: move |_| {
                            if app_state.peek().web_share_active {
                                toggle_web_share(app_state);
                            }
                        },
                        Icon { name: Ic::Close, size: 18 }
                        span { {tr(lang, "selection_card.stop_sharing")} }
                    }
                    button {
                        class: "text-btn plain",
                        onclick: move |_| async move { add_to_selection(app_state, pick_media().await) },
                        Icon { name: Ic::Image, size: 18 }
                        span { {tr(lang, "common.photos_videos")} }
                    }
                    button {
                        class: "elevated-btn primary",
                        onclick: move |_| async move { add_to_selection(app_state, pick_files().await) },
                        Icon { name: Ic::Add, size: 18 }
                        span { {tr(lang, "common.files")} }
                    }
                }
            }
        }
    }
}

/// Adds what is on the clipboard to the files waiting for a device, as LocalSend's Paste does.
fn paste_into_selection(mut app_state: Signal<AppState>) {
    match clipboard_text() {
        Some(text) => add_to_selection(app_state, vec![QueuedFile::new(FileSource::from_text_message(text))]),
        None => {
            let mut st = app_state.write();
            let lang = st.lang;
            st.status_banner = Some(tr(lang, "paste_into_selection.there_is_no_text_on_the").to_string());
        }
    }
}

/// Copies a message and says so.
fn copy_message(mut app_state: Signal<AppState>, text: &str) {
    let copied = copy_text(text);
    let mut st = app_state.write();
    let lang = st.lang;
    st.status_banner = Some(if copied {
        tr(lang, "common.copied").to_string()
    } else {
        tr(lang, "common.copying_is_not_available_here_select").to_string()
    });
}

/// Writes a message to send: short text goes as a message, longer text (over 4 KB) as a
/// .txt file, as LocalSend does.
#[component]
fn TextDialog(app_state: Signal<AppState>, mut open: Signal<bool>) -> Element {
    let mut draft = use_signal(String::new);
    // The field is never written back while typing: a write lands after keys typed meanwhile
    // and erases them. Paste puts a new field in place, holding the pasted text.
    let mut pastes = use_signal(|| 0u32);
    let lang = app_state.read().lang;
    let bytes = draft.read().len();
    let as_file = bytes > TEXT_AS_MESSAGE_MAX;
    rsx! {
        div { class: "scrim", "data-back": "2", onclick: move |_| open.set(false),
            div { class: "dialog text-dialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "dialog-title", {tr(lang, "common.text")} }
                textarea {
                    key: "{pastes}",
                    class: "filled-field text-area",
                    dir: "auto",
                    placeholder: tr(lang, "common.type_a_message_or_a_link"),
                    initial_value: "{draft}",
                    oninput: move |ev| draft.set(ev.value()),
                }
                if as_file {
                    div { class: "muted", {tr(lang, "text_dialog.this_text_is_long_so_it")} }
                }
                div { class: "dialog-actions",
                    button {
                        class: "text-btn",
                        onclick: move |_| {
                            if let Some(text) = clipboard_text() {
                                draft.set(text);
                                pastes += 1;
                            }
                        },
                        {tr(lang, "common.paste")}
                    }
                    span { class: "grow" }
                    button { class: "text-btn", onclick: move |_| open.set(false), {tr(lang, "common.cancel")} }
                    button {
                        class: "text-btn",
                        disabled: draft.read().trim().is_empty(),
                        onclick: move |_| {
                            let text = draft.read().trim().to_string();
                            if !text.is_empty() {
                                add_to_selection(app_state, vec![QueuedFile::new(FileSource::from_text_message(text))]);
                            }
                            open.set(false);
                        },
                        {tr(lang, "text_dialog.add")}
                    }
                }
            }
        }
    }
}

/// Installed apps to send, as LocalSend's App button: search, tap to choose, then Add.
#[component]
fn AppsDialog(app_state: Signal<AppState>, mut open: Signal<bool>) -> Element {
    let apps = use_resource(|| async { installed_apps().await });
    let mut query = use_signal(String::new);
    let chosen = use_signal(Vec::<String>::new);
    let mut adding = use_signal(|| false);
    let lang = app_state.read().lang;
    let loaded: Option<Vec<InstalledApp>> = apps.read().clone();
    let needle = query.read().trim().to_lowercase();
    let shown: Vec<InstalledApp> = loaded
        .clone()
        .unwrap_or_default()
        .into_iter()
        .filter(|a| {
            needle.is_empty() || a.label.to_lowercase().contains(&needle) || a.package.contains(&needle)
        })
        .collect();
    let picked = chosen.read().len();
    rsx! {
        div { class: "scrim", "data-back": "2", onclick: move |_| open.set(false),
            div { class: "dialog apps-dialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "dialog-title", {tr(lang, "apps_dialog.apps")} }
                input {
                    class: "filled-field",
                    placeholder: tr(lang, "apps_dialog.search"),
                    oninput: move |ev| query.set(ev.value()),
                }
                div { class: "apps-list",
                    if loaded.is_none() {
                        div { class: "muted", {tr(lang, "apps_dialog.loading_the_apps")} }
                    } else if shown.is_empty() {
                        div { class: "muted", {tr(lang, "apps_dialog.no_apps_found")} }
                    }
                    for app in shown {
                        AppRow { key: "{app.package}", app: app.clone(), chosen }
                    }
                }
                div { class: "dialog-actions",
                    button { class: "text-btn", onclick: move |_| open.set(false), {tr(lang, "common.cancel")} }
                    button {
                        class: "text-btn",
                        disabled: picked == 0 || adding(),
                        onclick: move |_| async move {
                            adding.set(true);
                            let wanted = chosen.read().clone();
                            let all = apps.read().clone().unwrap_or_default();
                            let mut files = Vec::new();
                            for app in all.iter().filter(|a| wanted.contains(&a.package)) {
                                if let Some(file) = queue_app(app).await {
                                    files.push(file);
                                }
                            }
                            add_to_selection(app_state, files);
                            adding.set(false);
                            open.set(false);
                        },
                        {lang.format("apps_dialog.add_picked", &[("picked", picked.to_string())])}
                    }
                }
            }
        }
    }
}

/// Gives GlideSend itself to someone who does not have it: Android's share sheet (Quick Share,
/// Bluetooth...), a link any phone's browser downloads it from, or a device in the list.
#[component]
fn ShareAppDialog(app_state: Signal<AppState>, mut open: Signal<bool>) -> Element {
    let mut busy = use_signal(|| false);
    let mut note = use_signal(|| None::<&'static str>);
    let st = app_state.read();
    let lang = st.lang;
    let web_share = st.web_share_active;
    drop(st);
    let name = own_apk_name();

    // Puts the APK with the files waiting for a device; with `by_link`, shares them by link.
    let queue_it = move |by_link: bool| async move {
        busy.set(true);
        match queue_own_apk(own_apk_name()).await {
            Some(file) => {
                add_to_selection(app_state, vec![file]);
                if by_link && !app_state.peek().web_share_active {
                    toggle_web_share(app_state);
                }
                open.set(false);
            }
            None => note.set(Some(tr(lang, "share_app_dialog.the_apps_file_was_not_found"))),
        }
        busy.set(false);
    };

    rsx! {
        div { class: "scrim", "data-back": "2", onclick: move |_| open.set(false),
            div { class: "dialog share-app-dialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "share-app-head",
                    span { class: "app-logo large", dangerous_inner_html: APP_LOGO_SVG }
                    div {
                        div { class: "dialog-title", {tr(lang, "common.send_glidesend")} }
                        div { class: "share-app-why", {tr(lang, "share_app_dialog.to_someone_who_doesnt_have_the")} }
                        div { class: "muted body-small", dir: "ltr", "{name}" }
                    }
                }
                div { class: "share-app-options",
                    if CAN_SHARE_APP_SHEET {
                        button {
                            class: "app-row",
                            disabled: busy(),
                            onclick: move |_| async move {
                                busy.set(true);
                                note.set(None);
                                let shown = share_own_app(
                                    &own_apk_name(),
                                    tr(lang, "common.send_glidesend"),
                                )
                                .await;
                                busy.set(false);
                                if shown {
                                    open.set(false);
                                } else {
                                    note.set(Some(tr(lang, "share_app_dialog.the_share_sheet_did_not_open")));
                                }
                            },
                            span { class: "app-icon", Icon { name: Ic::Share, size: 26 } }
                            span { class: "app-row-body",
                                span { class: "app-row-title", {tr(lang, "share_app_dialog.quick_share_bluetooth_and_more")} }
                                span { class: "app-row-sub", {tr(lang, "share_app_dialog.your_phones_share_sheet")} }
                            }
                        }
                    }
                    button {
                        class: "app-row",
                        disabled: busy(),
                        onclick: move |_| queue_it(true),
                        span { class: "app-icon", Icon { name: Ic::Link, size: 26 } }
                        span { class: "app-row-body",
                            span { class: "app-row-title", {tr(lang, "share_app_dialog.by_link_and_qr_code")} }
                            span { class: "app-row-sub",
                                {tr(lang, "share_app_dialog.they_scan_the_code_with_their")}
                            }
                        }
                    }
                    if !web_share {
                        button {
                            class: "app-row",
                            disabled: busy(),
                            onclick: move |_| queue_it(false),
                            span { class: "app-icon", Icon { name: Ic::Send, size: 24 } }
                            span { class: "app-row-body",
                                span { class: "app-row-title", {tr(lang, "share_app_dialog.to_a_device_in_the_list")} }
                                span { class: "app-row-sub", {tr(lang, "share_app_dialog.one_already_in_your_list")} }
                            }
                        }
                    }
                }
                if hosts_fast_mode() {
                    div { class: "muted",
                        {tr(lang, "share_app_dialog.not_on_the_same_wi_fi")}
                    }
                }
                if let Some(text) = note() {
                    div { class: "error-text", "{text}" }
                }
                div { class: "dialog-actions",
                    button { class: "text-btn", onclick: move |_| open.set(false), {tr(lang, "share_app_dialog.close")} }
                }
            }
        }
    }
}

#[component]
fn AppRow(app: InstalledApp, mut chosen: Signal<Vec<String>>) -> Element {
    let package = app.package.clone();
    let on = chosen.read().contains(&package);
    rsx! {
        button {
            class: if on { "app-row chosen" } else { "app-row" },
            onclick: move |_| {
                let mut list = chosen.write();
                if let Some(pos) = list.iter().position(|p| p == &package) {
                    list.remove(pos);
                } else {
                    list.push(package.clone());
                }
            },
            if let Some(icon) = &app.icon {
                img { class: "app-icon", src: "data:image/png;base64,{icon}", alt: "" }
            } else {
                span { class: "app-icon", Icon { name: Ic::Apk, size: 28 } }
            }
            span { class: "app-row-body",
                span { class: "app-row-title", "{app.label}" }
                span { class: "app-row-sub", dir: "ltr", "{format_size(app.size)}" }
            }
            if on {
                Icon { name: Ic::CheckCircle, size: 22 }
            }
        }
    }
}

/// Text up to this many bytes goes as a message the receiver reads in the chat; longer text
/// goes as a .txt file (`QueuedFile::to_dto` puts the text in `preview` up to this size).
const TEXT_AS_MESSAGE_MAX: usize = 4096;

fn add_to_selection(mut app_state: Signal<AppState>, files: Vec<QueuedFile>) {
    // On Android the picker answers later; its files land here because no chat opened it.
    let (files, srv) = {
        let mut st = app_state.write();
        st.pick_target = None;
        st.queue.extend(files);
        let list = if st.web_share_active { st.queue.clone() } else { Vec::new() };
        (list, st.server_handle.clone().filter(|_| st.web_share_active))
    };
    // Detached: dialogs (Apps, Send GlideSend) add files and close at once, and a task tied to
    // them would be dropped before the link's server heard of the files.
    if let Some(server) = srv {
        crate::actions::spawn_detached(async move { server.set_web_share_files(files).await });
    }
}

#[component]
fn ChatPlaceholder(app_state: Signal<AppState>) -> Element {
    let lang = app_state.read().lang;
    rsx! {
        div { class: "chat-placeholder",
            Emblem { size: 160, live: true }
            div { class: "title-medium",
                {tr(lang, "chat_placeholder.choose_a_device")}
            }
            div { class: "muted",
                {tr(lang, "chat_placeholder.send_and_receive_photos_videos_files")}
            }
        }
    }
}

/// A transfer as one chat message.
#[derive(Debug, Clone, PartialEq)]
struct Bubble {
    id: u64,
    sending: bool,
    status: TransferStatus,
    files: Vec<TransferFile>,
    error: Option<String>,
    pin_required: bool,
    created: u64,
    total: u64,
    moved: u64,
    speed: Option<u64>,
    can_retry: bool,
    skipped: usize,
    unverified: bool,
    /// A received file that runs as a program or installs one, while the request is asked.
    program: Option<String>,
    /// Bytes already on the receiver when this try began (see `Transfer::carried`).
    carried: u64,
    /// Free space the receiving end reported (see `Transfer::room`).
    room: Option<u64>,
    dropped: usize,
    /// The folder picked for this request alone (its name), if any.
    save_to: Option<String>,
    /// A received text on its way to the clipboard.
    clip: Clip,
    /// It can be sent on to another device (see `Transfer::forwardable`).
    can_forward: bool,
}

impl Bubble {
    fn of(t: &Transfer, now: Instant) -> Self {
        Self {
            id: t.id,
            sending: t.direction == TransferDirection::Sending,
            status: t.status,
            files: t.files.clone(),
            error: t.error.clone(),
            pin_required: t.pin_required,
            created: t.created,
            total: t.total_bytes(),
            moved: t.moved_bytes(),
            speed: t.speed(now).map(|s| s as u64),
            skipped: t.skipped,
            unverified: t.unverified,
            program: (t.direction == TransferDirection::Receiving && t.status == TransferStatus::Asking)
                .then(|| first_program(&t.files))
                .flatten(),
            carried: t.carried,
            room: t.room,
            dropped: t.dropped,
            save_to: t.save_to.as_ref().map(|(p, _)| folder_name(&p.dir)),
            clip: t.clip,
            can_forward: t.can_forward(),
            // Not while the cancelled try is still winding down (its task clears `cancel`).
            can_retry: t.direction == TransferDirection::Sending
                && !t.sources.is_empty()
                && t.cancel.is_none()
                && matches!(
                    t.status,
                    TransferStatus::Failed | TransferStatus::Cancelled | TransferStatus::Declined
                ),
        }
    }
}

/// The free-space part of a request card: how the files chosen compare with the room on this
/// device, and, when they do not fit, one-tap picks of what does.
#[derive(Clone, PartialEq)]
struct SpaceView {
    line: String,
    /// How much of the free space the files chosen would take, in percent (at most 100).
    fill: f64,
    over: bool,
    note: Option<String>,
    /// Each pick's label, the files it leaves out, and whether it is the current choice.
    picks: Vec<(String, HashSet<String>, bool)>,
}

impl SpaceView {
    /// Shown for a request here that takes more than half the free space.
    fn of(b: &Bubble, left_out: &HashSet<String>, is_text: bool, lang: UiLang) -> Option<Self> {
        if b.sending || is_text || b.status != TransferStatus::Asking {
            return None;
        }
        // Files that arrived on an earlier try of a continued transfer need no room.
        let asked: Vec<&TransferFile> = b.files.iter().filter(|f| !f.finished).collect();
        let asked_total: u64 = asked.iter().map(|f| f.size).sum();
        let room = b.room.filter(|&room| asked_total > room / 2)?;
        let selected: u64 = asked.iter().filter(|f| !left_out.contains(&f.id)).map(|f| f.size).sum();
        let over = selected > room;
        let fill = match room {
            0 if selected > 0 => 100.0,
            0 => 0.0,
            _ => (selected as f64 * 100.0 / room as f64).min(100.0),
        };
        let line = lang.format(
            "of.needs_value_value2_free_here",
            &[("value", format_size(selected)), ("value2", format_size(room))],
        );
        let mut picks = Vec::new();
        if asked_total > room && asked.len() > 1 {
            let sizes: Vec<(String, u64)> = asked.iter().map(|f| (f.id.clone(), f.size)).collect();
            let many = fit::most_files(&sizes, room);
            let big = fit::most_data(&sizes, room);
            let mut add = |pick: &fit::Pick, key: &'static str| {
                if pick.ids.is_empty() {
                    return;
                }
                let out: HashSet<String> =
                    sizes.iter().map(|f| &f.0).filter(|id| !pick.ids.contains(id)).cloned().collect();
                let on = out == *left_out;
                let label = format!("{} ({} · {})", tr(lang, key), pick.ids.len(), format_size(pick.bytes));
                picks.push((label, out, on));
            };
            if many == big {
                add(&many, "of.take_what_fits");
            } else {
                add(&many, "of.most_files");
                add(&big, "of.most_data");
            }
        }
        let note = if over {
            let extra = format_size(selected - room);
            let key = if picks.is_empty() {
                "of.doesnt_fit_free_up_extra_on"
            } else {
                "of.doesnt_fit_extra_more_than_the"
            };
            Some(lang.format(key, &[("extra", extra)]))
        } else if b.total > room {
            let spare = format_size(room - selected);
            Some(lang.format("of.fits_now_with_spare_to_spare", &[("spare", spare)]))
        } else {
            None
        };
        Some(Self { line, fill, over, note, picks })
    }
}

#[component]
fn ChatView(mut app_state: Signal<AppState>, peer: String) -> Element {
    let mut confirm_clear = use_signal(|| false);
    let mut menu_open = use_signal(|| false);
    // Reconnect: the code shown again (this phone opened the network), or the scanner.
    let mut code_open = use_signal(|| false);
    let mut scan_open = use_signal(|| false);
    // Groups of Joined/Left lines opened here, by when their first line came.
    let mut opened_groups = use_signal(HashSet::<u64>::new);
    // Messages picked to forward or delete together: `Some` while picking, even with none yet.
    let mut picked = use_signal(|| None::<Vec<u64>>);
    let mut forward_picked = use_signal(|| false);
    let mut delete_picked = use_signal(|| false);
    let st = app_state.read();
    let lang = st.lang;
    let now = Instant::now();
    let device = st.device(&peer).cloned();
    let online = st.peers.get(&peer).map(short_address);
    let bubbles: Vec<Bubble> =
        st.transfers.iter().filter(|t| t.peer == peer).map(|t| Bubble::of(t, now)).collect();
    let lines: Vec<LinkEvent> = st.link_events.iter().filter(|e| e.peer == peer).cloned().collect();
    let presence: Vec<PresenceEvent> = st.chat_presence(&peer);
    let offer = st.reconnect_offer(&peer).cloned();
    let leave_asked = st.leave_asked;
    let hosting = matches!(st.fast_mode, FastMode::On(_) | FastMode::Starting);
    let linked = st.link_with(&peer).is_some();
    let transferring = st.transfers.iter().any(|t| t.peer == peer && t.status.is_active());
    // A browser cannot join a Fast Mode network.
    let can_link = device.as_ref().and_then(|d| d.device_type) != Some(DeviceType::Web);
    // What can be picked: the messages that are over, in whatever way.
    let pickable: Vec<u64> = bubbles.iter().filter(|b| !b.status.is_active()).map(|b| b.id).collect();
    // Those picked that are still here and over (one may go, or start again, meanwhile).
    let chosen: Option<Vec<u64>> =
        picked.read().as_ref().map(|ids| ids.iter().copied().filter(|id| pickable.contains(id)).collect());
    drop(st);
    let picking = chosen.is_some();
    let all_ids = pickable.clone();
    // The device is back: the code it scanned has done its work. Read inside the effect, so
    // it runs again when the link comes (the view is keyed by its peer).
    let link_peer = peer.clone();
    use_effect(move || {
        if code_open() && app_state.read().link_with(&link_peer).is_some() {
            code_open.set(false);
        }
    });
    let mut reconnect = move |hosted: bool| {
        if hosted {
            if !hosting {
                crate::fastmode::send(FastInput::Start);
            }
            code_open.set(true);
        } else {
            scan_open.set(true);
        }
    };
    let items = grouped_presence(with_days(
        chat_items(bubbles.clone(), lines, presence),
        crate::state::unix_now(),
        lang,
    ));

    let alias = device.as_ref().map_or_else(|| "?".to_string(), |d| d.alias.clone());
    let icon = device_icon(device.as_ref().and_then(|d| d.device_type));
    let model = device.as_ref().and_then(|d| d.device_model.clone());
    let subtitle = match (&online, &model) {
        (Some(addr), Some(m)) => format!("{} · {addr} · {m}", tr(lang, "common.online")),
        (Some(addr), None) => format!("{} · {addr}", tr(lang, "common.online")),
        (None, _) => tr(lang, "chat_view.not_seen_on_the_network_now").to_string(),
    };
    let can_clear = bubbles.iter().any(|b| !b.status.is_active());
    let clear_peer = peer.clone();
    let favorite = app_state.read().is_favorite(&peer);
    let fav_peer = peer.clone();
    let trusted = app_state.read().is_trusted(&peer);
    let trust_peer = peer.clone();
    // Off, Quick Save may still let this device in without asking.
    let quick_saved = {
        let st = app_state.read();
        st.quick_save == QuickSave::On || (st.quick_save == QuickSave::Favorites && favorite)
    };
    let trust_hint = match (trusted, quick_saved) {
        (true, _) => tr(lang, "chat_view.on_what_it_sends_arrives_at"),
        (false, true) => tr(lang, "chat_view.off_but_quick_save_already_accepts"),
        (false, false) => tr(lang, "chat_view.off_you_are_asked_before_anything"),
    };
    let copies = app_state.read().copies_texts(&peer);
    let copy_peer = peer.clone();
    let copy_hint = if copies {
        tr(lang, "chat_view.on_each_text_it_sends_goes")
    } else {
        tr(lang, "chat_view.off_you_copy_its_texts_yourself")
    };

    rsx! {
        div { class: if picking { "chat picking" } else { "chat" },
            if let Some(ids) = chosen.clone() {
                div { class: "chat-bar pick-bar chat-pick-bar",
                    button {
                        class: "icon-btn",
                        "data-back": "2",
                        "data-pick-close": "",
                        title: tr(lang, "pick_bar.done"),
                        onclick: move |_| picked.set(None),
                        Icon { name: Ic::Close }
                    }
                    div { class: "title-medium", "aria-live": "polite",
                        {lang.format("pick_bar.count_selected", &[("count", ids.len().to_string())])}
                    }
                    if ids.len() < pickable.len() {
                        button {
                            class: "text-btn",
                            "data-pick-all": "",
                            onclick: move |_| picked.set(Some(all_ids.clone())),
                            {tr(lang, "pick_bar.select_all")}
                        }
                    }
                }
            } else {
            div { class: "chat-bar",
                button {
                    class: "icon-btn chat-back",
                    "data-back": "1",
                    title: tr(lang, "chat_view.back"),
                    onclick: move |_| close_chat(app_state),
                    span { class: "flip-rtl",
                        Icon { name: Ic::Back }
                    }
                }
                span { class: "device-avatar small",
                    Icon { name: icon, size: 24 }
                    if online.is_some() {
                        span { class: "online-dot" }
                    }
                }
                span { class: "chat-title",
                    span { class: "chat-alias",
                        "{alias}"
                        if trusted {
                            span {
                                class: "trust-mark",
                                title: tr(lang, "chat_view.received_from_without_asking"),
                                Icon { name: Ic::VerifiedUser, size: 16 }
                            }
                        }
                    }
                    span { class: "chat-sub", dir: "auto", "{subtitle}" }
                }
                if device.is_some() {
                    button {
                        class: if favorite { "icon-btn fav-on" } else { "icon-btn" },
                        title: if favorite { tr(lang, "common.remove_from_favorites") } else { tr(lang, "common.add_to_favorites") },
                        onclick: move |_| toggle_favorite(app_state, &fav_peer),
                        Icon { name: if favorite { Ic::Favorite } else { Ic::FavoriteBorder } }
                    }
                }
                span { class: "menu-anchor",
                    button {
                        class: if menu_open() { "icon-btn selected" } else { "icon-btn" },
                        title: tr(lang, "chat_view.more_options"),
                        "aria-haspopup": "menu",
                        onclick: move |_| menu_open.set(!menu_open()),
                        Icon { name: Ic::MoreVert }
                    }
                    if menu_open() {
                        div { class: "menu-scrim", "data-back": "2", onclick: move |_| menu_open.set(false) }
                        div { class: "menu chat-menu", role: "menu",
                            if !pickable.is_empty() {
                                button {
                                    class: "menu-item",
                                    role: "menuitem",
                                    "data-pick-messages": "",
                                    onclick: move |_| {
                                        menu_open.set(false);
                                        picked.set(Some(Vec::new()));
                                    },
                                    span { class: "menu-icon",
                                        Icon { name: Ic::SelectAll, size: 22 }
                                    }
                                    span { class: "menu-title", {tr(lang, "chat_pick.select_messages")} }
                                }
                                div { class: "menu-divider" }
                            }
                            // A switch, not a tick: it shows its state either way. The menu stays
                            // open so the switch is seen to turn.
                            button {
                                class: "menu-item menu-toggle",
                                role: "menuitemcheckbox",
                                "aria-checked": if trusted { "true" } else { "false" },
                                "data-trust": "1",
                                onclick: move |_| toggle_trusted(app_state, &trust_peer),
                                span { class: if trusted { "menu-icon on" } else { "menu-icon" },
                                    Icon { name: Ic::VerifiedUser, size: 22 }
                                }
                                span { class: "menu-text",
                                    span { class: "menu-title", {tr(lang, "chat_view.receive_without_asking")} }
                                    span { class: "menu-hint", "{trust_hint}" }
                                }
                                span {
                                    class: if trusted { "switch on" } else { "switch" },
                                    "aria-hidden": "true",
                                    span { class: "switch-thumb" }
                                }
                            }
                            button {
                                class: "menu-item menu-toggle",
                                role: "menuitemcheckbox",
                                "aria-checked": if copies { "true" } else { "false" },
                                "data-auto-copy": "1",
                                onclick: move |_| toggle_auto_copy(app_state, &copy_peer),
                                span { class: if copies { "menu-icon on" } else { "menu-icon" },
                                    Icon { name: Ic::Copy, size: 22 }
                                }
                                span { class: "menu-text",
                                    span { class: "menu-title", {tr(lang, "chat_view.copy_texts_automatically")} }
                                    span { class: "menu-hint", "{copy_hint}" }
                                }
                                span {
                                    class: if copies { "switch on" } else { "switch" },
                                    "aria-hidden": "true",
                                    span { class: "switch-thumb" }
                                }
                            }
                            if can_clear {
                                div { class: "menu-divider" }
                                button {
                                    class: "menu-item",
                                    role: "menuitem",
                                    onclick: move |_| {
                                        menu_open.set(false);
                                        confirm_clear.set(true);
                                    },
                                    span { class: "menu-icon",
                                        Icon { name: Ic::Delete, size: 22 }
                                    }
                                    span { class: "menu-title", {tr(lang, "chat_view.clear_chat")} }
                                }
                            }
                        }
                    }
                }
            }
            }
            // Fast Mode from the chat itself, as in SHAREit: its state with this device, and the
            // switch that opens (or ends) the direct link, or Reconnect once it dropped.
            if can_link {
                div { class: if linked { "link-strip on" } else { "link-strip" },
                    Icon { name: Ic::FastMode, size: 20 }
                    div { class: "link-strip-text",
                        span { class: "link-strip-title", {tr(lang, "common.fast_mode")} }
                        span { class: "link-strip-line",
                            if linked {
                                {tr(lang, "chat_view.connected_directly_no_router")}
                            } else if offer.is_some() {
                                {tr(lang, "common.disconnected")}
                            } else if online.is_none() {
                                {tr(lang, "chat_view.not_on_the_same_wi_fi")}
                            } else {
                                {tr(lang, "chat_view.a_faster_direct_link_no_router")}
                            }
                        }
                    }
                    if let Some(e) = offer.clone() {
                        button {
                            class: "text-btn link-strip-again",
                            onclick: move |_| reconnect(e.hosted),
                            Icon { name: Ic::Retry, size: 18 }
                            span { {tr(lang, "common.reconnect")} }
                        }
                    } else {
                        button {
                            class: if linked { "switch on" } else { "switch" },
                            role: "switch",
                            "aria-label": tr(lang, "common.fast_mode"),
                            "aria-checked": if linked { "true" } else { "false" },
                            disabled: linked && transferring,
                            title: if linked && transferring {
                                tr(lang, "common.wait_for_the_transfer_to_finish")
                            } else if linked {
                                tr(lang, "chat_view.end_the_direct_link")
                            } else {
                                tr(lang, "chat_view.turn_on_fast_mode")
                            },
                            onclick: {
                                let peer = peer.clone();
                                move |_| {
                                    if linked {
                                        end_link_on_leave(app_state, &peer, true);
                                    } else {
                                        code_open.set(true);
                                    }
                                }
                            },
                            span { class: "switch-thumb" }
                        }
                    }
                }
            }
            div { class: "chat-scroll",
                if bubbles.is_empty() {
                    div { class: "chat-empty",
                        Icon { name: Ic::Chat, size: 44 }
                        div {
                            {lang.format("chat_view.send_alias_photos_videos_files_or", &[("alias", alias.to_string())])}
                        }
                    }
                }
                for item in items.into_iter().rev() {
                    match item {
                        ChatItem::Bubble(b) => {
                            let on = chosen.as_ref().map(|ids| ids.contains(&b.id));
                            rsx! {
                                BubbleView { key: "{b.id}", app_state, b, lang, alias: alias.clone(), picking: on, picked }
                            }
                        }
                        ChatItem::Link(n, line) => {
                            let last = offer.as_ref() == Some(&line);
                            rsx! {
                                LinkLine {
                                    key: "link-{n}",
                                    line: line.clone(),
                                    lang,
                                    alias: alias.clone(),
                                    on_reconnect: if last { Some(EventHandler::new(move |_| reconnect(line.hosted))) } else { None },
                                }
                            }
                        }
                        ChatItem::Presence(n, line) => rsx! {
                            PresenceLine { key: "presence-{n}", line, lang, alias: alias.clone() }
                        },
                        ChatItem::Presences(group) => {
                            let first = group[0].1.created;
                            let open = opened_groups.read().contains(&first);
                            rsx! {
                                PresenceGroup {
                                    key: "presences-{first}",
                                    lines: group,
                                    lang,
                                    alias: alias.clone(),
                                    open,
                                    on_toggle: move |_| {
                                        let mut opened = opened_groups.write();
                                        if !opened.remove(&first) {
                                            opened.insert(first);
                                        }
                                    },
                                }
                            }
                        }
                        ChatItem::Day(n, label) => rsx! {
                            div { key: "day-{n}", class: "day-divider", role: "heading", "aria-level": "3",
                                span { "{label}" }
                            }
                        },
                    }
                }
            }
            if let Some(ids) = chosen.clone() {
                div { class: "pick-actions",
                    button {
                        class: "pick-action",
                        "data-pick-forward": "",
                        // Open whenever something is picked: the sheet says what goes and why the
                        // rest cannot.
                        disabled: ids.is_empty(),
                        onclick: move |_| forward_picked.set(true),
                        Icon { name: Ic::Forward, size: 20 }
                        span { {lang.format("chat_pick.forward_count", &[("count", ids.len().to_string())])} }
                    }
                    button {
                        class: "pick-action danger",
                        "data-pick-delete": "",
                        disabled: ids.is_empty(),
                        onclick: move |_| delete_picked.set(true),
                        Icon { name: Ic::Delete, size: 20 }
                        span { {lang.format("chat_pick.delete_count", &[("count", ids.len().to_string())])} }
                    }
                }
                if forward_picked() {
                    ForwardPickedDialog { app_state, ids: ids.clone(), from: peer.clone(), lang, open: forward_picked, picked }
                }
                if delete_picked() {
                    DeletePickedDialog { app_state, ids: ids.clone(), lang, open: delete_picked, picked }
                }
            } else {
                Composer { app_state, peer: peer.clone() }
            }
            if code_open() {
                FastModeDialog { app_state, open: code_open, scan_open }
            }
            if scan_open() {
                crate::scanner::ScanDialog { app_state, open: scan_open }
            }
            if leave_asked {
                div { class: "scrim", "data-back": "2", onclick: move |_| app_state.write().leave_asked = false,
                    div { class: "dialog", onclick: move |ev| ev.stop_propagation(),
                        div { class: "dialog-title",
                            {lang.format("chat_view.disconnect_from_alias", &[("alias", alias.to_string())])}
                        }
                        div { class: "muted",
                            {tr(lang, "chat_view.leaving_the_chat_ends_the_direct")}
                        }
                        div { class: "dialog-actions",
                            button { class: "text-btn", onclick: move |_| app_state.write().leave_asked = false, {tr(lang, "chat_view.stay")} }
                            button { class: "text-btn", onclick: move |_| leave_chat(app_state, true), {tr(lang, "chat_view.disconnect")} }
                        }
                    }
                }
            }
            if confirm_clear() {
                div { class: "scrim", "data-back": "2", onclick: move |_| confirm_clear.set(false),
                    div { class: "dialog", onclick: move |ev| ev.stop_propagation(),
                        div { class: "dialog-title", {tr(lang, "chat_view.clear_this_chat")} }
                        div { class: "muted",
                            {tr(lang, "chat_view.the_files_themselves_stay_where_they")}
                        }
                        div { class: "dialog-actions",
                            button { class: "text-btn", onclick: move |_| confirm_clear.set(false), {tr(lang, "common.cancel")} }
                            button {
                                class: "text-btn",
                                onclick: move |_| {
                                    let gone = {
                                        let mut st = app_state.write();
                                        st.clear_chat(&clear_peer);
                                        crate::actions::save_history(&st);
                                        st.device(&clear_peer).is_none()
                                    };
                                    confirm_clear.set(false);
                                    // The device was known only from this chat: nobody is left to write to.
                                    if gone {
                                        close_chat(app_state);
                                    }
                                },
                                {tr(lang, "chat_view.clear")}
                            }
                        }
                    }
                }
            }
        }
    }
}

/// What a chat shows, in order: its transfers and messages, the lines about its Fast Mode link,
/// and when the device joined and left the network.
#[derive(Clone, PartialEq)]
enum ChatItem {
    Bubble(Bubble),
    /// A Connected/Disconnected line, with its place among this chat's lines (its key: two
    /// lines can come in the same second).
    Link(usize, LinkEvent),
    /// A Joined/Left line, with its place among this chat's presence lines.
    Presence(usize, PresenceEvent),
    /// [`PRESENCE_GROUP_MIN`] or more Joined/Left lines in a row, shown as one line that opens.
    Presences(Vec<(usize, PresenceEvent)>),
    /// Where a new day starts: its running number (its key) and its name.
    Day(i64, String),
}

impl ChatItem {
    fn created(&self) -> u64 {
        match self {
            ChatItem::Bubble(b) => b.created,
            ChatItem::Link(_, e) => e.created,
            ChatItem::Presence(_, e) => e.created,
            ChatItem::Presences(group) => group.first().map_or(0, |(_, e)| e.created),
            ChatItem::Day(..) => 0,
        }
    }
}

/// The chat's items with a divider before the first item of each day, as chat apps show it:
/// Today, Yesterday, a weekday in the last week, else the date. The items under it show only
/// their hour.
fn with_days(items: Vec<ChatItem>, now: u64, lang: UiLang) -> Vec<ChatItem> {
    let Some(today) = local_day(now) else {
        return items;
    };
    let mut out = Vec::with_capacity(items.len() + 4);
    let mut last = None;
    for item in items {
        if let Some(day) = local_day(item.created()) {
            if last != Some(day.number) {
                last = Some(day.number);
                out.push(ChatItem::Day(day.number, day_label(day, today, lang)));
            }
        }
        out.push(item);
    }
    out
}

/// The chat's transfers and lines in time order. Within the same second the device joins, then
/// its link connects, then come the transfers, then the link ends, then the device leaves;
/// transfers keep their order.
fn chat_items(bubbles: Vec<Bubble>, lines: Vec<LinkEvent>, presence: Vec<PresenceEvent>) -> Vec<ChatItem> {
    let mut items: Vec<(u64, u8, ChatItem)> =
        bubbles.into_iter().map(|b| (b.created, 2, ChatItem::Bubble(b))).collect();
    items.extend(
        lines
            .into_iter()
            .enumerate()
            .map(|(n, e)| (e.created, if e.connected { 1 } else { 3 }, ChatItem::Link(n, e))),
    );
    items.extend(
        presence
            .into_iter()
            .enumerate()
            .map(|(n, e)| (e.created, if e.online { 0 } else { 4 }, ChatItem::Presence(n, e))),
    );
    items.sort_by_key(|(created, rank, _)| (*created, *rank));
    items.into_iter().map(|(_, _, item)| item).collect()
}

/// From this many Joined/Left lines in a row, they show as one line that opens to show them.
const PRESENCE_GROUP_MIN: usize = 3;

/// Gathers Joined/Left lines that come one after another, [`PRESENCE_GROUP_MIN`] or more,
/// under one line ("8 updates · 23:04 – 23:06"), so that a device going on and off the network
/// does not push the messages apart. A message, a file, a Fast Mode line or a new day ends a
/// run; fewer lines stay as they are.
fn grouped_presence(items: Vec<ChatItem>) -> Vec<ChatItem> {
    fn end_run(run: &mut Vec<(usize, PresenceEvent)>, out: &mut Vec<ChatItem>) {
        if run.len() >= PRESENCE_GROUP_MIN {
            out.push(ChatItem::Presences(std::mem::take(run)));
        } else {
            out.extend(run.drain(..).map(|(n, e)| ChatItem::Presence(n, e)));
        }
    }
    let mut out = Vec::with_capacity(items.len());
    let mut run = Vec::new();
    for item in items {
        match item {
            ChatItem::Presence(n, e) => run.push((n, e)),
            other => {
                end_run(&mut run, &mut out);
                out.push(other);
            }
        }
    }
    end_run(&mut run, &mut out);
    out
}

/// The line that stands for a run of Joined/Left lines: how many, and from when to when. A tap
/// shows them in place under it, as ordinary lines, and another tap folds them again.
#[component]
fn PresenceGroup(
    lines: Vec<(usize, PresenceEvent)>,
    lang: UiLang,
    alias: String,
    open: bool,
    on_toggle: EventHandler<()>,
) -> Element {
    let count = lines.len();
    let from = lines.first().map(|(_, e)| hour_minute(e.created)).unwrap_or_default();
    let to = lines.last().map(|(_, e)| hour_minute(e.created)).unwrap_or_default();
    let span = if from == to { from } else { format!("{from} – {to}") };
    let label = lang.plural("common.n_updates", count as u64, &[]);
    let hint = if open {
        tr(lang, "presence_group.hide_the_updates")
    } else {
        tr(lang, "presence_group.show_the_updates")
    };
    rsx! {
        div { class: "presence-group",
            button {
                class: "presence-summary",
                "aria-expanded": if open { "true" } else { "false" },
                title: "{hint}",
                onclick: move |_| on_toggle.call(()),
                span { class: "presence-pair",
                    span { class: "presence-dot on" }
                    span { class: "presence-dot" }
                }
                span { class: "presence-count", "{label}" }
                span { class: "link-time", "· {span}" }
                span { class: if open { "presence-chevron open" } else { "presence-chevron" }, "⌄" }
            }
            if open {
                for (n , line) in lines {
                    PresenceLine { key: "presence-{n}", line, lang, alias: alias.clone() }
                }
            }
        }
    }
}

/// "S24 Ultra joined · 14:05" or "… left" (for this device: "You joined", "You left"), centred
/// and quiet between the messages: a dot that is lit when the device came on the network.
#[component]
fn PresenceLine(line: PresenceEvent, lang: UiLang, alias: String) -> Element {
    let time = hour_minute(line.created);
    let text = match (line.is_mine(), line.online) {
        (true, true) => lang.t("presence_line.you_joined").to_owned(),
        (true, false) => lang.t("presence_line.you_left").to_owned(),
        (false, true) => lang.format("presence_line.alias_joined", &[("alias", alias.to_string())]),
        (false, false) => lang.format("presence_line.alias_left", &[("alias", alias.to_string())]),
    };
    rsx! {
        div { class: "presence-line", role: "status",
            span { class: if line.online { "presence-dot on" } else { "presence-dot" } }
            span { class: "presence-text", "{text}" }
            span { class: "link-time", "{time}" }
        }
    }
}

/// A Connected or Disconnected line in a chat; the last Disconnected one offers to connect again.
#[component]
fn LinkLine(line: LinkEvent, lang: UiLang, alias: String, on_reconnect: Option<EventHandler<()>>) -> Element {
    let time = hour_minute(line.created);
    let text = if line.connected {
        tr(lang, "link_line.connected_by_fast_mode")
    } else {
        tr(lang, "common.disconnected")
    };
    let hint = if line.hosted {
        lang.format("link_line.shows_your_code_again_for_alias", &[("alias", alias.to_string())])
    } else {
        lang.format("link_line.opens_the_camera_to_scan_alias", &[("alias", alias.to_string())])
    };
    rsx! {
        div { class: "link-line", role: "status",
            div { class: if line.connected { "link-chip on" } else { "link-chip off" },
                Icon { name: if line.connected { Ic::FastMode } else { Ic::Close }, size: 16 }
                span { "{text}" }
                span { class: "link-time", "{time}" }
            }
            if let Some(on_reconnect) = on_reconnect {
                button {
                    class: "elevated-btn primary link-again",
                    onclick: move |_| on_reconnect.call(()),
                    Icon { name: Ic::Retry, size: 18 }
                    span { {tr(lang, "common.reconnect")} }
                }
                div { class: "link-hint", "{hint}" }
            }
        }
    }
}

#[component]
fn BubbleView(
    app_state: Signal<AppState>,
    b: Bubble,
    lang: UiLang,
    alias: String,
    /// While messages are picked in the chat: whether this one is.
    picking: Option<bool>,
    picked: Signal<Option<Vec<u64>>>,
) -> Element {
    let mut expanded = use_signal(|| false);
    // A finger held on it: picked once LONG_PRESS_MS pass (see the device list).
    let mut press = use_signal(|| 0u64);
    let mut held = use_signal(|| false);
    // The whole folder tree, in its own window.
    let mut tree_open = use_signal(|| false);
    // The devices to forward it to, in their own window.
    let mut forward_open = use_signal(|| false);
    // Asks whether to delete it, and what it received too.
    let mut delete_open = use_signal(|| false);
    // Finished, in whatever way: it can go from the chat.
    let deletable = !b.status.is_active();
    let can_forward = b.can_forward;
    // Files of an incoming request that the user left out (tapped off).
    let mut left_out = use_signal(HashSet::<String>::new);
    let id = b.id;
    let pct = if b.total > 0 { (b.moved as f64 * 100.0 / b.total as f64).clamp(0.0, 100.0) } else { 0.0 };
    let is_text = !b.files.is_empty() && b.files.iter().all(|f| f.text.is_some());
    let message: String = b.files.iter().filter_map(|f| f.text.as_deref()).collect::<Vec<_>>().join("\n");
    const SHOWN: usize = 4;
    let hidden = if expanded() { 0 } else { b.files.len().saturating_sub(SHOWN) };
    let shown: Vec<TransferFile> = b.files.iter().take(b.files.len() - hidden).cloned().collect();
    let saved: Vec<PathBuf> = b.files.iter().filter_map(|f| f.saved_path.clone()).collect();
    let count = b.files.len();
    let running = b.status == TransferStatus::Running;
    let speed = b.speed.map(speed_text);
    // A request asks about the files that have not arrived: a continued transfer also shows
    // those that came on an earlier try, which are not asked about again.
    let asked = b.files.iter().filter(|f| !f.finished).count();
    let asked_total: u64 = b.files.iter().filter(|f| !f.finished).map(|f| f.size).sum();
    let choosing = b.status == TransferStatus::Asking && !b.sending && !is_text && asked > 1;
    let taking = asked - b.files.iter().filter(|f| !f.finished && left_out.read().contains(&f.id)).count();
    let all_ids: Vec<String> = b.files.iter().filter(|f| !f.finished).map(|f| f.id.clone()).collect();
    let skipped = b.skipped;
    let space = SpaceView::of(&b, &left_out.read(), is_text, lang);
    // A send the receiver had no room for: one tap sends again what fits there.
    let fits_there = b.room.filter(|_| b.sending && b.can_retry).and_then(|room| {
        let left: Vec<(String, u64)> =
            b.files.iter().filter(|f| !f.finished).map(|f| (f.id.clone(), f.size)).collect();
        let pick = fit::most_data(&left, room);
        (!pick.ids.is_empty() && pick.ids.len() < left.len()).then_some(pick)
    });
    let dropped = b.dropped;
    // Where an incoming request will be saved: the folder picked for it, else the usual one.
    let save_to_here = (b.status == TransferStatus::Asking && !b.sending && !is_text).then(|| {
        b.save_to.clone().unwrap_or_else(|| {
            let st = app_state.read();
            if st.save_folder.is_some() {
                folder_name(&st.destination_dir)
            } else {
                tr(lang, "common.downloads").to_string()
            }
        })
    });
    let own_folder = b.save_to.is_some();

    let (status_icon, status_text): (Option<Ic>, String) = match (b.status, b.sending) {
        (TransferStatus::Queued, _) => (Some(Ic::Clock), tr(lang, "common.waiting_for_its_turn").into()),
        (TransferStatus::Asking, true) => (
            Some(Ic::Clock),
            lang.format("common.waiting_for_alias_to_accept", &[("alias", alias.to_string())]),
        ),
        (TransferStatus::Asking, false) => (None, tr(lang, "common.waiting_for_your_answer").into()),
        (TransferStatus::Running, true) => (Some(Ic::Up), tr(lang, "common.sending").into()),
        (TransferStatus::Running, false) => (Some(Ic::Down), tr(lang, "common.receiving").into()),
        (TransferStatus::Done, true) => (Some(Ic::CheckCircle), tr(lang, "bubble_view.sent").into()),
        (TransferStatus::Done, false) => (Some(Ic::CheckCircle), tr(lang, "bubble_view.received").into()),
        (TransferStatus::Declined, true) => {
            (Some(Ic::Close), lang.format("bubble_view.alias_declined", &[("alias", alias.to_string())]))
        }
        (TransferStatus::Declined, false) => (Some(Ic::Close), tr(lang, "bubble_view.you_declined").into()),
        (TransferStatus::Cancelled, _) => (Some(Ic::Close), tr(lang, "bubble_view.cancelled").into()),
        (TransferStatus::Failed, _) if b.pin_required => (
            Some(Ic::Error),
            lang.format("bubble_view.alias_asks_for_a_pin", &[("alias", alias.to_string())]),
        ),
        // The sender broke it off: what arrived waits for it to go on (in this message).
        (TransferStatus::Failed, false) if b.error.is_none() => {
            (Some(Ic::Error), lang.format("bubble_view.stopped_at_pct", &[("pct", format!("{:.0}", pct))]))
        }
        (TransferStatus::Failed, _) => (
            Some(Ic::Error),
            b.error.clone().unwrap_or_else(|| tr(lang, "bubble_view.not_delivered").to_string()),
        ),
    };
    // How far it got: the bar, and under it how much of how much and how fast. It stays on a
    // transfer that ended, full or where it stopped; a receive cancelled here was deleted.
    let stopped = match b.status {
        TransferStatus::Failed => b.moved > 0,
        TransferStatus::Cancelled => b.moved > 0 && b.sending,
        _ => false,
    };
    let show_bar = !is_text && (running || b.status == TransferStatus::Done || stopped);
    let summary_line = match b.status {
        _ if stopped => Some(format!("{pct:.0}% · {} / {}", format_size(b.moved), format_size(b.total))),
        TransferStatus::Running => {
            let mut line = format!("{pct:.0}% · {} / {}", format_size(b.moved), format_size(b.total));
            if let Some(s) = &speed {
                line.push_str(&format!(" · {s}"));
            }
            Some(line)
        }
        TransferStatus::Done if !is_text => Some(
            speed
                .as_ref()
                .map_or_else(|| format_size(b.total), |s| format!("{} · {s}", format_size(b.total))),
        ),
        _ => None,
    };
    // Files sent with their folders are drawn as the tree they came from; a deep or long one
    // shows its top here and the whole of it behind "… more".
    let tree = if is_text { None } else { file_tree(&b.files) };
    let (tree_top, tree_hidden) = tree.as_deref().map_or((Vec::new(), 0), tree_in_bubble);
    let tree_top: Vec<(TreeRow, Vec<bool>)> = {
        let guides = tree_guides(&tree_top.iter().map(TreeRow::drawn_depth).collect::<Vec<_>>());
        tree_top.into_iter().zip(guides).collect()
    };
    // Where received files went, for the line under the status.
    let saved_where = (!b.sending && b.status == TransferStatus::Done)
        .then(|| {
            let home = std::env::var_os("HOME").map(PathBuf::from);
            saved_places(&b.files, home.as_deref())
        })
        .flatten();
    let tree_title = tree.as_deref().map(|rows| tree_window_title(rows, count, lang)).unwrap_or_default();
    let tree_summary = files_summary(count, b.total, lang);
    let time = hour_minute(b.created);
    let row_class = if b.sending { "bubble-row out" } else { "bubble-row in" };
    // Over, in whatever way: it can be picked with others, to forward or delete.
    let pickable = deletable;
    let row_class = match picking {
        Some(true) if pickable => format!("{row_class} picked"),
        Some(_) if pickable => format!("{row_class} pickable"),
        _ => row_class.to_string(),
    };
    // Its own buttons give way to the picking bar while it is picked with others.
    let own_actions = picking.is_none() || !pickable;
    let bubble_class = match b.status {
        TransferStatus::Failed | TransferStatus::Declined | TransferStatus::Cancelled => "bubble ended",
        _ => "bubble",
    };

    rsx! {
        div {
            class: "{row_class}",
            onclick: move |_| {
                if *held.peek() {
                    held.set(false);
                } else if picking.is_some() && pickable {
                    toggle_pick(picked, &id);
                }
            },
            // Held down on a touch screen, it starts picking; a right-click (or Android's long
            // press, which comes as one) does too. A mouse held down still selects text.
            onpointerdown: move |ev| {
                held.set(false);
                if picking.is_some() || !pickable || ev.pointer_type() != "touch" {
                    return;
                }
                static PRESSES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
                let n = PRESSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                press.set(n);
                spawn(async move {
                    tokio::time::sleep(Duration::from_millis(LONG_PRESS_MS)).await;
                    if *press.peek() == n {
                        press.set(0);
                        held.set(true);
                        start_pick(picked, &id);
                    }
                });
            },
            onpointerup: move |_| press.set(0),
            onpointercancel: move |_| press.set(0),
            onpointerleave: move |_| press.set(0),
            oncontextmenu: move |ev| {
                if !pickable {
                    return;
                }
                ev.prevent_default();
                press.set(0);
                // The held finger already picked it: the long press that follows is the same one.
                if *held.peek() {
                    return;
                }
                held.set(true);
                if picking.is_some() {
                    toggle_pick(picked, &id);
                } else {
                    start_pick(picked, &id);
                }
            },
            if let (Some(on), true) = (picking, pickable) {
                span { class: if on { "pick-tick on" } else { "pick-tick" }, "aria-hidden": "true",
                    if on {
                        Icon { name: Ic::Check, size: 16 }
                    }
                }
            }
            div { class: bubble_class,
                if b.unverified {
                    div { class: "bubble-warning", role: "note",
                        Icon { name: Ic::Error, size: 16 }
                        span { {unverified_text(&alias, lang)} }
                    }
                }
                if let Some(name) = b.program.as_deref() {
                    div { class: "bubble-warning", role: "note",
                        Icon { name: Ic::Error, size: 16 }
                        span { {program_text(name, lang)} }
                    }
                }
                if is_text {
                    for f in b.files.iter() {
                        div { class: "bubble-text selectable", dir: "auto", {f.text.clone().unwrap_or_default()} }
                    }
                } else if tree.is_some() {
                    div { class: "bubble-files tree",
                        for (row, guides) in tree_top {
                            TreeLine {
                                key: "{row.key()}",
                                app_state,
                                row: row.clone(),
                                guides,
                                running,
                                lang,
                                left_out: if choosing { Some(left_out) } else { None },
                            }
                        }
                        if tree_hidden > 0 {
                            button {
                                class: "more-files",
                                title: lang.format("bubble_view.show_all_count_files", &[("count", count.to_string())]),
                                onclick: move |_| tree_open.set(true),
                                {tr(lang, "bubble_view.more")}
                            }
                        }
                    }
                } else {
                    div { class: "bubble-files",
                        for f in shown {
                            FileLine {
                                key: "{f.id}",
                                app_state,
                                left_out: if choosing && !f.finished { Some(left_out) } else { None },
                                f,
                                running,
                                lang,
                            }
                        }
                        if hidden > 0 {
                            button { class: "more-files", onclick: move |_| expanded.set(true),
                                {lang.format("bubble_view.hidden_more", &[("hidden", hidden.to_string())])}
                            }
                        }
                    }
                }
                if b.status == TransferStatus::Asking && !b.sending {
                    div { class: "bubble-ask",
                        div {
                            if is_text && count == 1 {
                                {lang.format("common.message_from_alias", &[("alias", alias.to_string())])}
                            } else {
                                {lang.format("bubble_view.alias_wants_to_send_you_asked", &[("alias", alias.to_string()), ("asked", asked.to_string()), ("size", format_size(asked_total))])}
                            }
                        }
                        if choosing {
                            div { class: "bubble-hint",
                                {tr(lang, "bubble_view.tap_a_file_to_leave_it")}
                            }
                        }
                        if let Some(v) = space.clone() {
                            div { class: if v.over { "space over" } else { "space" },
                                div { class: "space-line",
                                    Icon { name: Ic::Folder, size: 15 }
                                    span { "{v.line}" }
                                }
                                span {
                                    class: "space-bar",
                                    role: "meter",
                                    "aria-valuenow": "{v.fill:.0}",
                                    "aria-valuemin": "0",
                                    "aria-valuemax": "100",
                                    span { class: "space-fill", style: "width: {v.fill:.1}%;" }
                                }
                                if let Some(note) = v.note {
                                    div { class: "space-note", "{note}" }
                                }
                                if !v.picks.is_empty() {
                                    div { class: "space-picks",
                                        for (label , out , on) in v.picks {
                                            button {
                                                class: if on { "space-pick on" } else { "space-pick" },
                                                "aria-pressed": if on { "true" } else { "false" },
                                                onclick: move |_| left_out.set(out.clone()),
                                                "{label}"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if let Some(place) = save_to_here {
                            div { class: "save-to-line",
                                Icon { name: Ic::Folder, size: 15 }
                                span { {tr(lang, "bubble_view.save_to")} }
                                button {
                                    class: "save-to-link",
                                    "data-request-save-to": "1",
                                    title: tr(lang, "bubble_view.pick_a_folder_for_this_request"),
                                    onclick: move |_| {
                                        spawn(pick_request_folder(app_state, id));
                                    },
                                    "{place}"
                                }
                                if own_folder {
                                    button {
                                        class: "icon-btn save-to-undo",
                                        "data-request-save-usual": "1",
                                        "aria-label": tr(lang, "bubble_view.usual_folder"),
                                        onclick: move |_| set_request_folder(app_state, id, None, None),
                                        Icon { name: Ic::Close, size: 16 }
                                    }
                                }
                            }
                        }
                        div { class: "bubble-actions",
                            button {
                                class: "text-btn",
                                "data-decline": "1",
                                onclick: move |_| answer_request(app_state, id, false),
                                {tr(lang, "common.decline")}
                            }
                            button {
                                class: "elevated-btn primary",
                                "data-accept": "1",
                                disabled: taking == 0 || space.as_ref().is_some_and(|v| v.over),
                                onclick: move |_| {
                                    let out = left_out.read().clone();
                                    if out.is_empty() {
                                        answer_request(app_state, id, true);
                                    } else {
                                        let keep = all_ids.iter().filter(|i| !out.contains(*i)).cloned().collect();
                                        answer_request_for(app_state, id, Some(keep));
                                    }
                                },
                                Icon { name: Ic::CheckCircle, size: 18 }
                                span {
                                    if taking < asked {
                                        {lang.format("bubble_view.accept_taking", &[("taking", taking.to_string())])}
                                    } else {
                                        {tr(lang, "common.accept")}
                                    }
                                }
                            }
                        }
                    }
                }
                if show_bar {
                    span {
                        class: if stopped { "progress-bar stopped" } else { "progress-bar" },
                        role: "progressbar",
                        "aria-valuenow": "{spoken_percent(pct)}",
                        "aria-valuemin": "0",
                        "aria-valuemax": "100",
                        span { class: "progress-bar-fill", style: "width: {pct:.1}%;" }
                    }
                }
                if let Some(line) = summary_line {
                    // While it moves, the bar above tells accessibility services the percent.
                    div {
                        class: "bubble-meta",
                        "aria-hidden": if b.status == TransferStatus::Running { "true" } else { "false" },
                        "{line}"
                    }
                }
                if b.carried > 0 && matches!(b.status, TransferStatus::Running | TransferStatus::Done) {
                    div { class: "bubble-meta resumed",
                        Icon { name: Ic::Retry, size: 14 }
                        span {
                            {lang.format("bubble_view.went_on_from_the_size_already", &[("size", format_size(b.carried))])}
                        }
                    }
                }
                if skipped > 0 {
                    div { class: "bubble-meta",
                        if b.sending {
                            {lang.format("bubble_view.alias_left_out_skipped_file_s", &[("alias", alias.to_string()), ("skipped", skipped.to_string())])}
                        } else {
                            {lang.format("bubble_view.you_left_out_skipped_file_s", &[("skipped", skipped.to_string())])}
                        }
                    }
                }
                if dropped > 0 {
                    div { class: "bubble-meta",
                        {lang.format("bubble_view.you_left_out_dropped_file_s", &[("dropped", dropped.to_string())])}
                    }
                }
                div { class: "bubble-foot",
                    if let Some(icon) = status_icon {
                        Icon { name: icon, size: 15 }
                    }
                    span { class: "bubble-status", dir: "auto", "{status_text}" }
                    span { class: "bubble-time", "{time}" }
                }
                match b.clip {
                    Clip::Copied => rsx! {
                        div { class: "bubble-meta clip-mark",
                            Icon { name: Ic::Copy, size: 14 }
                            span { {tr(lang, "bubble_view.copied")} }
                        }
                    },
                    Clip::Waiting | Clip::Copying => rsx! {
                        div { class: "bubble-meta clip-mark",
                            Icon { name: Ic::Copy, size: 14 }
                            span { {tr(lang, "bubble_view.copying")} }
                        }
                    },
                    Clip::Failed => rsx! {
                        div { class: "bubble-meta clip-mark failed",
                            Icon { name: Ic::Copy, size: 14 }
                            span { {tr(lang, "bubble_view.couldnt_copy_it")} }
                        }
                    },
                    Clip::None => rsx! {},
                }
                if let Some((place, full)) = saved_where {
                    div { class: "bubble-meta saved-where", title: "{full}",
                        Icon { name: Ic::Folder, size: 14 }
                        span { {tr(lang, "bubble_view.saved_in")} }
                        span { class: "saved-place", dir: "auto", "{place}" }
                    }
                }
                if own_actions && is_text && b.status != TransferStatus::Asking {
                    div { class: "bubble-actions",
                        if let Some(link) = link_in(&message).map(str::to_string) {
                            button {
                                class: "text-btn plain",
                                onclick: move |_| {
                                    open_link(&link);
                                },
                                Icon { name: Ic::Link, size: 18 }
                                span { {tr(lang, "bubble_view.open_link")} }
                            }
                        }
                        button {
                            class: "text-btn plain",
                            onclick: move |_| copy_message(app_state, &message),
                            Icon { name: Ic::Copy, size: 18 }
                            span { {tr(lang, "bubble_view.copy")} }
                        }
                        if can_forward {
                            button {
                                class: "text-btn plain",
                                "data-forward": "{id}",
                                onclick: move |_| forward_open.set(true),
                                Icon { name: Ic::Forward, size: 18 }
                                span { {tr(lang, "bubble_view.forward")} }
                            }
                        }
                        if deletable {
                            button {
                                class: "text-btn plain icon-only",
                                "data-delete-message": "{id}",
                                title: tr(lang, "common.delete"),
                                "aria-label": tr(lang, "common.delete"),
                                onclick: move |_| delete_open.set(true),
                                Icon { name: Ic::Delete, size: 18 }
                            }
                        }
                    }
                }
                if own_actions && (b.status.is_active() || b.can_retry || (b.status == TransferStatus::Done && !saved.is_empty()) || (can_forward && !is_text) || (deletable && !is_text)) {
                    div { class: "bubble-actions",
                        if b.status == TransferStatus::Done && !saved.is_empty() {
                            button {
                                class: "text-btn plain",
                                onclick: move |_| open_files(app_state, &saved, lang),
                                Icon { name: Ic::Folder, size: 18 }
                                span {
                                    if count == 1 {
                                        {tr(lang, "bubble_view.open")}
                                    } else {
                                        {tr(lang, "bubble_view.open_folder")}
                                    }
                                }
                            }
                        }
                        if can_forward && !is_text {
                            button {
                                class: "text-btn plain",
                                "data-forward": "{id}",
                                onclick: move |_| forward_open.set(true),
                                Icon { name: Ic::Forward, size: 18 }
                                span { {tr(lang, "bubble_view.forward")} }
                            }
                        }
                        if let Some(pick) = fits_there {
                            button {
                                class: "text-btn plain",
                                "data-send-fits": "1",
                                onclick: {
                                    let keep: HashSet<String> = pick.ids.iter().cloned().collect();
                                    move |_| send_only(app_state, id, keep.clone())
                                },
                                Icon { name: Ic::Up, size: 18 }
                                span {
                                    {lang.format("bubble_view.send_what_fits_count_size", &[("count", pick.ids.len().to_string()), ("size", format_size(pick.bytes))])}
                                }
                            }
                        }
                        if b.can_retry {
                            button {
                                class: "text-btn plain",
                                onclick: move |_| {
                                    if b.pin_required {
                                        app_state.write().pin_for = Some(id);
                                    } else {
                                        send_again(app_state, id, None);
                                    }
                                },
                                Icon { name: Ic::Retry, size: 18 }
                                span {
                                    if b.pin_required {
                                        {tr(lang, "bubble_view.enter_pin")}
                                    } else {
                                        {tr(lang, "bubble_view.retry")}
                                    }
                                }
                            }
                        }
                        if b.status.is_active() && (b.sending || b.status != TransferStatus::Asking) {
                            button {
                                class: "text-btn plain",
                                onclick: move |_| cancel_transfer(app_state, id),
                                Icon { name: Ic::Close, size: 18 }
                                span { {tr(lang, "common.cancel")} }
                            }
                        }
                        if deletable && !is_text {
                            button {
                                class: "text-btn plain icon-only",
                                "data-delete-message": "{id}",
                                title: tr(lang, "common.delete"),
                                "aria-label": tr(lang, "common.delete"),
                                onclick: move |_| delete_open.set(true),
                                Icon { name: Ic::Delete, size: 18 }
                            }
                        }
                    }
                }
            }
            // Over the whole row while picking: a tap anywhere picks or unpicks it.
            if let (Some(on), true) = (picking, pickable) {
                button {
                    class: "pick-cover",
                    "aria-pressed": if on { "true" } else { "false" },
                    "aria-label": tr(lang, "chat_pick.select"),
                    "data-pick-message": "{id}",
                }
            }
            // Outside the bubble, whose entry animation would hold a fixed window inside it.
            if forward_open() {
                ForwardDialog { app_state, id, lang, open: forward_open }
            }
            if delete_open() {
                DeleteMessageDialog { app_state, id, lang, open: delete_open }
            }
            if tree_open() {
                if let Some(rows) = tree {
                    TreeDialog {
                        app_state,
                        rows,
                        title: tree_title,
                        summary: tree_summary,
                        running,
                        lang,
                        left_out: if choosing { Some(left_out) } else { None },
                        open: tree_open,
                    }
                }
            }
        }
    }
}

/// One row of files sent with their folders, drawn as a tree: a folder with what it holds, or
/// a file, and how deep it sits.
#[derive(Debug, Clone, PartialEq)]
enum TreeRow {
    Folder {
        /// Its place in the send ("Trip/day 1"), which also keys the row.
        path: String,
        name: String,
        depth: usize,
        /// The files anywhere under it: how many, their ids, their sizes, and how much moved.
        ids: Vec<String>,
        size: u64,
        moved: u64,
        done: bool,
        /// Where it was saved, once a file under it was.
        saved: Option<PathBuf>,
    },
    File {
        file: TransferFile,
        name: String,
        depth: usize,
    },
}

impl TreeRow {
    fn key(&self) -> String {
        match self {
            TreeRow::Folder { path, .. } => format!("d:{path}"),
            TreeRow::File { file, .. } => format!("f:{}", file.id),
        }
    }

    fn depth(&self) -> usize {
        match self {
            TreeRow::Folder { depth, .. } | TreeRow::File { depth, .. } => *depth,
        }
    }

    /// How far in the row is drawn: deeper levels than [`TREE_DEPTH_DRAWN`] step in no further.
    fn drawn_depth(&self) -> usize {
        self.depth().min(TREE_DEPTH_DRAWN)
    }

    /// The folder this row is in or is ("Trip/day 1"; "" for a file outside any folder).
    fn path(&self) -> &str {
        match self {
            TreeRow::Folder { path, .. } => path,
            TreeRow::File { file, .. } => file.name.rsplit_once('/').map_or("", |(dir, _)| dir),
        }
    }
}

/// A folder of the tree while it is built: its subfolders and files (by index), in the order
/// they were sent.
#[derive(Default)]
struct TreeNode {
    name: String,
    path: String,
    folders: Vec<TreeNode>,
    files: Vec<usize>,
}

impl TreeNode {
    fn all_files(&self, into: &mut Vec<usize>) {
        for folder in &self.folders {
            folder.all_files(into);
        }
        into.extend(&self.files);
    }
}

/// Files sent with their folders ("Trip/day 1/beach.jpg") as the tree they came from: each
/// folder followed by what is in it, folders before files, in the order they were sent. `None`
/// when no file sits in a folder: the plain list shows those.
fn file_tree(files: &[TransferFile]) -> Option<Vec<TreeRow>> {
    if !files.iter().any(|f| f.name.contains('/')) {
        return None;
    }
    let mut root = TreeNode::default();
    for (i, f) in files.iter().enumerate() {
        let parts: Vec<&str> = f.name.split('/').filter(|p| !p.is_empty()).collect();
        let Some((_, dirs)) = parts.split_last() else {
            continue;
        };
        let mut node = &mut root;
        for dir in dirs {
            let at = match node.folders.iter().position(|n| n.name == *dir) {
                Some(at) => at,
                None => {
                    let path = if node.path.is_empty() {
                        (*dir).to_string()
                    } else {
                        format!("{}/{dir}", node.path)
                    };
                    node.folders.push(TreeNode { name: (*dir).to_string(), path, ..TreeNode::default() });
                    node.folders.len() - 1
                }
            };
            node = &mut node.folders[at];
        }
        node.files.push(i);
    }
    let mut rows = Vec::new();
    tree_rows(&root, 0, files, &mut rows);
    Some(rows)
}

fn tree_rows(node: &TreeNode, depth: usize, files: &[TransferFile], rows: &mut Vec<TreeRow>) {
    for folder in &node.folders {
        let mut under = Vec::new();
        folder.all_files(&mut under);
        let under: Vec<&TransferFile> = under.into_iter().map(|i| &files[i]).collect();
        // A saved file's folder is as many steps up as the file sits below this folder.
        let saved = under.iter().find_map(|f| {
            let below =
                f.name.strip_prefix(folder.path.as_str())?.split('/').filter(|p| !p.is_empty()).count();
            f.saved_path.as_ref()?.ancestors().nth(below).map(Path::to_path_buf)
        });
        rows.push(TreeRow::Folder {
            path: folder.path.clone(),
            name: folder.name.clone(),
            depth,
            ids: under.iter().map(|f| f.id.clone()).collect(),
            size: under.iter().map(|f| f.size).sum(),
            moved: under.iter().map(|f| if f.finished { f.size } else { f.transferred.min(f.size) }).sum(),
            done: under.iter().all(|f| f.finished),
            saved,
        });
        tree_rows(folder, depth + 1, files, rows);
    }
    for &i in &node.files {
        let file = files[i].clone();
        let name = file.name.rsplit('/').next().unwrap_or(&file.name).to_string();
        rows.push(TreeRow::File { file, name, depth });
    }
}

/// How deep a bubble draws the tree (0 is the top), and how many rows at most.
const TREE_DEPTH_SHOWN: usize = 2;
const TREE_ROWS_SHOWN: usize = 8;

/// The rows a bubble shows, and how many files are left for the whole tree's window.
fn tree_in_bubble(rows: &[TreeRow]) -> (Vec<TreeRow>, usize) {
    let top: Vec<TreeRow> =
        rows.iter().filter(|r| r.depth() <= TREE_DEPTH_SHOWN).take(TREE_ROWS_SHOWN).cloned().collect();
    let files = |rows: &[TreeRow]| rows.iter().filter(|r| matches!(r, TreeRow::File { .. })).count();
    let hidden = files(rows) - files(&top);
    (top, hidden)
}

/// The window's title: the one folder sent, else how many files.
fn tree_window_title(rows: &[TreeRow], count: usize, lang: UiLang) -> String {
    let mut tops = rows.iter().filter(|r| r.depth() == 0);
    match (tops.next(), tops.next()) {
        (Some(TreeRow::Folder { name, .. }), None) => name.clone(),
        _ => files_count(count, lang),
    }
}

fn files_count(count: usize, lang: UiLang) -> String {
    lang.plural("common.n_files", count as u64, &[])
}

fn files_summary(count: usize, size: u64, lang: UiLang) -> String {
    format!("{} · {}", files_count(count, lang), format_size(size))
}

/// A row of the tree: a file (as in the plain list, by its own name), or a folder with how
/// many files it holds. While a request waits, tapping a folder leaves all its files out or
/// takes them all; a saved folder opens; in the whole tree's window (`folded`) it folds.
#[component]
fn TreeLine(
    app_state: Signal<AppState>,
    row: TreeRow,
    running: bool,
    lang: UiLang,
    #[props(default)] left_out: Option<Signal<HashSet<String>>>,
    /// In the whole tree's window: whether this folder is folded, and what folds it.
    #[props(default)]
    folded: Option<bool>,
    #[props(default)] on_fold: Option<EventHandler<()>>,
    /// The tree lines beside the row, as [`tree_guides`] gives them.
    #[props(default)]
    guides: Vec<bool>,
) -> Element {
    let indent = format!("margin-inline-start: {}px;", row.drawn_depth() * TREE_STEP);
    let lines = guide_lines(&guides);
    let body = match row {
        TreeRow::File { file, name, .. } => rsx! {
            FileLine {
                app_state,
                left_out: if file.finished { None } else { left_out },
                f: file,
                label: Some(name),
                style: indent,
                running,
                lang,
            }
        },
        TreeRow::Folder { path, name, ids, size, moved, done, saved, .. } => {
            let count = ids.len();
            let out = left_out.is_some_and(|s| {
                let s = s.read();
                ids.iter().all(|id| s.contains(id))
            });
            let pct = if size > 0 { (moved as f64 * 100.0 / size as f64).clamp(0.0, 100.0) } else { 0.0 };
            let openable = saved.is_some() && left_out.is_none() && on_fold.is_none();
            let class = match (left_out.is_some(), out, openable) {
                (true, true, _) => "file-line folder-line choosable left-out",
                (true, false, _) => "file-line folder-line choosable",
                (false, _, true) => "file-line folder-line openable",
                _ if on_fold.is_some() => "file-line folder-line choosable",
                _ => "file-line folder-line",
            };
            let summary = files_summary(count, size, lang);
            rsx! {
                div {
                    class,
                    style: indent,
                    title: "{path}",
                    onclick: move |_| {
                        if let Some(mut set) = left_out {
                            let mut set = set.write();
                            if out {
                                for id in &ids {
                                    set.remove(id);
                                }
                            } else {
                                set.extend(ids.iter().cloned());
                            }
                        } else if let Some(on_fold) = on_fold {
                            on_fold.call(());
                        } else if let Some(folder) = &saved {
                            open_files(app_state, std::slice::from_ref(folder), lang);
                        }
                    },
                    if let Some(folded) = folded {
                        button {
                            class: if folded { "tree-fold flip-rtl" } else { "tree-fold open" },
                            "aria-label": if folded { tr(lang, "tree_line.open_the_folder") } else { tr(lang, "tree_line.fold_the_folder") },
                            "aria-expanded": if folded { "false" } else { "true" },
                            onclick: move |ev| {
                                ev.stop_propagation();
                                if let Some(on_fold) = on_fold {
                                    on_fold.call(());
                                }
                            },
                            Icon { name: Ic::ChevronForward, size: 18 }
                        }
                    }
                    span { class: "file-icon folder-icon",
                        Icon { name: Ic::Folder, size: 22 }
                    }
                    span { class: "file-body",
                        span { class: "file-name", "{name}" }
                        span { class: "file-size", "{summary}" }
                        if running && !done {
                            span { class: "progress-bar thin", "aria-hidden": "true",
                                span { class: "progress-bar-fill", style: "width: {pct:.1}%;" }
                            }
                        }
                    }
                    if done {
                        span { class: "file-done",
                            Icon { name: Ic::CheckCircle, size: 16 }
                        }
                    }
                    if left_out.is_some() {
                        span { class: if out { "file-check off" } else { "file-check" },
                            Icon { name: if out { Ic::Close } else { Ic::CheckCircle }, size: 18 }
                        }
                    }
                }
            }
        }
    };
    rsx! {
        div { class: "tree-branch",
            for (n , (class , style)) in lines.into_iter().enumerate() {
                span { key: "{n}", class, style, "aria-hidden": "true" }
            }
            {body}
        }
    }
}

/// How far each level of the tree steps in, in CSS pixels.
const TREE_STEP: usize = 18;
/// The deepest level drawn further in; deeper rows line up with it.
const TREE_DEPTH_DRAWN: usize = 8;

/// The tree lines beside each row of a tree drawn from `depths` (the rows' levels, in order):
/// for every level above a row, whether a line goes on down past it to a later row at that
/// level. The last entry is the row's own branch: on when a sibling comes after it (├), off when
/// it is the last (└).
fn tree_guides(depths: &[usize]) -> Vec<Vec<bool>> {
    depths
        .iter()
        .enumerate()
        .map(|(k, &depth)| {
            (0..depth)
                .map(|level| depths[k + 1..].iter().find(|&&later| later <= level + 1) == Some(&(level + 1)))
                .collect()
        })
        .collect()
}

/// The spans that draw one row's lines: a line on down at each level above it where the tree
/// goes on, then the branch to the row itself, with a rounded corner when it is the last.
fn guide_lines(guides: &[bool]) -> Vec<(&'static str, String)> {
    let Some((goes_on, above)) = guides.split_last() else {
        return Vec::new();
    };
    let at = |level: usize| format!("inset-inline-start: {}px;", level * TREE_STEP + TREE_STEP / 2);
    let mut lines: Vec<(&'static str, String)> =
        above.iter().enumerate().filter(|(_, on)| **on).map(|(level, _)| ("tree-guide", at(level))).collect();
    let own = above.len();
    if *goes_on {
        lines.push(("tree-guide", at(own)));
        lines.push(("tree-elbow", at(own)));
    } else {
        lines.push(("tree-guide tree-end", at(own)));
    }
    lines
}

/// Where received files were saved, the short way, and the whole path: "Download › GlideSend"
/// on a phone, "Downloads" or "Documents › Work" in a computer's home folder, else the path.
/// Files that went to different folders (photos to the gallery) name each; past two, a count.
fn saved_places(files: &[TransferFile], home: Option<&Path>) -> Option<(String, String)> {
    let mut places: Vec<PathBuf> = Vec::new();
    for f in files {
        // The folder the sent item went into: above the file by as many levels as its name has.
        let levels = f.name.split('/').count();
        if let Some(dir) = f.saved_path.as_deref().and_then(|p| p.ancestors().nth(levels)) {
            if !places.iter().any(|p| p == dir) {
                places.push(dir.to_path_buf());
            }
        }
    }
    let short: Vec<String> = places.iter().map(|p| short_place(p, home)).collect();
    let full = places.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n");
    let place = match short.as_slice() {
        [] => return None,
        [one] => one.clone(),
        [one, two] => format!("{one}, {two}"),
        [one, rest @ ..] => format!("{one} +{}", rest.len()),
    };
    Some((place, full))
}

/// A folder named from the phone's storage or the home folder down, its parts joined by "›".
fn short_place(dir: &Path, home: Option<&Path>) -> String {
    const PHONE_STORAGE: [&str; 2] = ["/storage/emulated/0", "/sdcard"];
    let rest = PHONE_STORAGE
        .iter()
        .find_map(|top| dir.strip_prefix(top).ok())
        .or_else(|| home.and_then(|home| dir.strip_prefix(home).ok()))
        .filter(|rest| !rest.as_os_str().is_empty());
    match rest {
        Some(rest) => rest.iter().map(|part| part.to_string_lossy()).collect::<Vec<_>>().join(" › "),
        None => dir.display().to_string(),
    }
}

/// A row of the whole tree's window: its key, whether it is a folded folder, what folds it.
type ShownRow = (String, Option<bool>, Option<EventHandler<()>>, TreeRow, Vec<bool>);

/// The whole tree of a folder send, in a window that scrolls; folders fold with their arrow.
#[component]
fn TreeDialog(
    app_state: Signal<AppState>,
    rows: Vec<TreeRow>,
    title: String,
    summary: String,
    running: bool,
    lang: UiLang,
    #[props(default)] left_out: Option<Signal<HashSet<String>>>,
    mut open: Signal<bool>,
) -> Element {
    let mut folded = use_signal(HashSet::<String>::new);
    let shut = folded.read().clone();
    // A row under a folded folder is not shown.
    let shown: Vec<ShownRow> = rows
        .into_iter()
        .filter(|r| {
            let path = r.path();
            !shut.iter().any(|f| {
                let inside = path.strip_prefix(f.as_str()).is_some_and(|rest| rest.starts_with('/'));
                let is_it = matches!(r, TreeRow::File { .. }) && path == f;
                inside || is_it
            })
        })
        .map(|row| {
            let fold = match &row {
                TreeRow::Folder { path, .. } => {
                    let path = path.clone();
                    let is_folded = shut.contains(&path);
                    let fold = EventHandler::new(move |_| {
                        let mut set = folded.write();
                        if !set.remove(&path) {
                            set.insert(path.clone());
                        }
                    });
                    (Some(is_folded), Some(fold))
                }
                TreeRow::File { .. } => (None, None),
            };
            (row.key(), fold.0, fold.1, row, Vec::new())
        })
        .collect();
    let mut shown = shown;
    let guides = tree_guides(&shown.iter().map(|r| r.3.drawn_depth()).collect::<Vec<_>>());
    for (row, g) in shown.iter_mut().zip(guides) {
        row.4 = g;
    }
    rsx! {
        div { class: "scrim", "data-back": "2", onclick: move |_| open.set(false),
            div { class: "dialog tree-dialog", role: "dialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "tree-head",
                    span { class: "file-icon folder-icon", Icon { name: Ic::Folder, size: 22 } }
                    span { class: "file-body",
                        span { class: "dialog-title", "{title}" }
                        span { class: "file-size", "{summary}" }
                    }
                }
                div { class: "tree-list",
                    for (key, is_folded, on_fold, row, guides) in shown {
                        TreeLine {
                            key: "{key}",
                            guides,
                            app_state,
                            folded: is_folded,
                            on_fold,
                            row,
                            running,
                            lang,
                            left_out,
                        }
                    }
                }
                div { class: "dialog-actions",
                    button { class: "text-btn", onclick: move |_| open.set(false), {tr(lang, "common.close")} }
                }
            }
        }
    }
}

#[component]
fn FileLine(
    app_state: Signal<AppState>,
    f: TransferFile,
    running: bool,
    lang: UiLang,
    /// While a request waits: the files left out, which a tap on this line toggles.
    #[props(default)]
    left_out: Option<Signal<HashSet<String>>>,
    /// The name shown, when not the file's whole name (in a folder tree, its own name).
    #[props(default)]
    label: Option<String>,
    /// Its indent in a folder tree.
    #[props(default)]
    style: String,
) -> Element {
    let pct = if f.size > 0 { (f.transferred as f64 * 100.0 / f.size as f64).clamp(0.0, 100.0) } else { 0.0 };
    let icon = icon_for_name(&f.name);
    let saved: Vec<PathBuf> = f.saved_path.iter().cloned().collect();
    let openable = !saved.is_empty();
    let out = left_out.is_some_and(|s| s.read().contains(&f.id));
    let file_id = f.id.clone();
    let class = match (left_out.is_some(), out, openable) {
        (true, true, _) => "file-line choosable left-out",
        (true, false, _) => "file-line choosable",
        (false, _, true) => "file-line openable",
        _ => "file-line",
    };
    let shown_name = label.unwrap_or_else(|| f.name.clone());
    rsx! {
        div {
            class,
            style,
            title: "{f.name}",
            onclick: move |_| {
                if let Some(mut set) = left_out {
                    let mut set = set.write();
                    if !set.remove(&file_id) {
                        set.insert(file_id.clone());
                    }
                } else if openable {
                    open_files(app_state, &saved, lang);
                }
            },
            span { class: "file-icon",
                Icon { name: icon, size: 22 }
            }
            span { class: "file-body",
                span { class: "file-name", "{shown_name}" }
                span { class: "file-size", "{format_size(f.size)}" }
                if running && !f.finished {
                    span { class: "progress-bar thin", "aria-hidden": "true",
                        span { class: "progress-bar-fill", style: "width: {pct:.1}%;" }
                    }
                }
            }
            if f.finished {
                span { class: "file-done",
                    Icon { name: Ic::CheckCircle, size: 16 }
                }
            }
            if left_out.is_some() {
                span { class: if out { "file-check off" } else { "file-check" },
                    Icon { name: if out { Ic::Close } else { Ic::CheckCircle }, size: 18 }
                }
            }
        }
    }
}

fn open_files(mut app_state: Signal<AppState>, paths: &[PathBuf], lang: UiLang) {
    let nothing_opens = tr(lang, "open_files.no_file_manager_can_open_the");
    let open_with = tr(lang, "open_files.open_with");
    if let Err(err) = open_saved_location(paths, open_with, nothing_opens) {
        app_state.write().status_banner = Some(format!("{nothing_opens}: {err}"));
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Pick {
    Media,
    Files,
    Folder,
}

/// Picks files and sends them to `peer` at once. On Android the picker answers later, as one
/// batch that `main` hands to the chat that opened it.
async fn pick_into_chat(mut app_state: Signal<AppState>, peer: String, what: Pick) {
    app_state.write().pick_target = Some(peer.clone());
    let files = match what {
        Pick::Media => pick_media().await,
        Pick::Files => pick_files().await,
        Pick::Folder => pick_folder().await,
    };
    if cfg!(not(target_os = "android")) {
        app_state.write().pick_target = None;
        send_files(app_state, peer, files);
    }
}

#[component]
fn Composer(app_state: Signal<AppState>, peer: String) -> Element {
    let mut draft = use_signal(String::new);
    let lang = app_state.read().lang;
    let (p_media, p_files, p_folder, p_enter, p_send) =
        (peer.clone(), peer.clone(), peer.clone(), peer.clone(), peer);
    let mut send_text = move |peer: String| {
        let text = draft.read().trim().to_string();
        if !text.is_empty() {
            send_files(app_state, peer, vec![QueuedFile::new(FileSource::from_text_message(text))]);
            draft.set(String::new());
            // The field is not bound to `draft` (a write-back erases keys typed meanwhile), so it
            // is emptied here; it keeps its focus and keyboard.
            let _ = document::eval(
                "const field = document.getElementById('composer-input'); if (field) field.value = '';",
            );
        }
    };
    let has_text = !draft.read().trim().is_empty();
    rsx! {
        div { class: "composer",
            button {
                class: "composer-btn",
                title: tr(lang, "common.photos_videos"),
                onclick: move |_| pick_into_chat(app_state, p_media.clone(), Pick::Media),
                Icon { name: Ic::Image }
                span { class: "composer-label", {tr(lang, "composer.media")} }
            }
            button {
                class: "composer-btn",
                title: tr(lang, "common.files"),
                onclick: move |_| pick_into_chat(app_state, p_files.clone(), Pick::Files),
                Icon { name: Ic::File }
                span { class: "composer-label", {tr(lang, "common.files")} }
            }
            if CAN_PICK_FOLDER {
                button {
                    class: "composer-btn",
                    title: tr(lang, "common.folder"),
                    onclick: move |_| pick_into_chat(app_state, p_folder.clone(), Pick::Folder),
                    Icon { name: Ic::Folder }
                    span { class: "composer-label", {tr(lang, "common.folder")} }
                }
            }
            input {
                id: "composer-input",
                class: "composer-input",
                dir: "auto",
                placeholder: tr(lang, "common.type_a_message_or_a_link"),
                oninput: move |ev| draft.set(ev.value()),
                onkeydown: move |ev| {
                    if ev.key() == Key::Enter {
                        send_text(p_enter.clone());
                    }
                },
            }
            button {
                class: if has_text { "send-btn ready" } else { "send-btn" },
                title: tr(lang, "composer.send"),
                disabled: !has_text,
                onclick: move |_| send_text(p_send.clone()),
                span { class: "flip-rtl",
                    Icon { name: Ic::Send }
                }
            }
        }
    }
}

/// A request from another device, shown over any page except its own chat.
#[component]
fn RequestBanner(app_state: Signal<AppState>) -> Element {
    let st = app_state.read();
    let lang = st.lang;
    let on_screen = (st.tab == ActiveTab::Devices).then(|| st.open_chat.clone()).flatten();
    #[allow(clippy::type_complexity)]
    let asks: Vec<(u64, String, String, usize, u64, Option<String>, bool, Option<u64>, Option<String>)> = st
        .transfers
        .iter()
        .filter(|t| t.direction == TransferDirection::Receiving && t.status == TransferStatus::Asking)
        .filter(|t| on_screen.as_deref() != Some(t.peer.as_str()))
        .map(|t| {
            let message = t.message_text().map(|m| first_chars(m, 300));
            (
                t.id,
                t.peer.clone(),
                st.alias_of(&t.peer),
                t.files.iter().filter(|f| !f.finished).count(),
                t.asked_bytes(),
                message,
                t.unverified,
                // Too big for the free space here: the free space.
                t.room.filter(|&room| t.asked_bytes() > room),
                first_program(&t.files),
            )
        })
        .collect();
    drop(st);
    let Some((id, peer, alias, count, total, message, unverified, too_big, program)) = asks.first().cloned()
    else {
        return rsx! {};
    };
    let more = asks.len() - 1;
    // Accept here would take everything: a request that does not fit is answered in its chat,
    // where its card offers what fits.
    let chat_peer = peer.clone();
    let banner_peer = peer.clone();
    rsx! {
        // A tap anywhere on it but its buttons opens the chat it is about.
        div { class: "request-banner", role: "alertdialog",
            onclick: move |_| open_chat(app_state, banner_peer.clone()),
            button {
                class: "request-who",
                onclick: move |ev| {
                    ev.stop_propagation();
                    open_chat(app_state, peer.clone());
                },
                span { class: "device-avatar small",
                    Icon { name: Ic::Down, size: 22 }
                }
                span { class: "request-text",
                    if message.is_some() {
                        {lang.format("common.message_from_alias", &[("alias", alias.to_string())])}
                    } else {
                        {lang.format("request_banner.alias_wants_to_send_you_count", &[("alias", alias.to_string()), ("count", count.to_string()), ("size", format_size(total))])}
                    }
                    if more > 0 {
                        span { class: "muted", " +{more}" }
                    }
                    if unverified {
                        span { class: "request-warning", {unverified_text(&alias, lang)} }
                    }
                    if let Some(name) = program.as_deref() {
                        span { class: "request-warning", {program_text(name, lang)} }
                    }
                    if let Some(room) = too_big {
                        span { class: "request-warning",
                            {lang.format("request_banner.doesnt_fit_size_free_here", &[("size", format_size(room))])}
                        }
                    }
                    if let Some(text) = message {
                        span { class: "request-message", "{text}" }
                    }
                }
            }
            div { class: "request-actions",
                button {
                    class: "text-btn on-inverse",
                    "data-decline": "1",
                    onclick: move |ev| {
                        ev.stop_propagation();
                        answer_request(app_state, id, false);
                    },
                    {tr(lang, "common.decline")}
                }
                if too_big.is_some() {
                    button {
                        class: "elevated-btn primary",
                        "data-choose": "1",
                        onclick: move |ev| {
                            ev.stop_propagation();
                            open_chat(app_state, chat_peer.clone());
                        },
                        {tr(lang, "request_banner.choose")}
                    }
                } else {
                    button {
                        class: "elevated-btn primary",
                        "data-accept": "1",
                        onclick: move |ev| {
                            ev.stop_propagation();
                            answer_request(app_state, id, true);
                        },
                        {tr(lang, "common.accept")}
                    }
                }
            }
        }
    }
}

/// Device type or model from Settings: saved, and told to the server at once. Discovery
/// announcements carry the new values after the next start.
fn set_device(mut app_state: Signal<AppState>, kind: Option<DeviceType>, model: Option<String>) {
    let model_typed = model.is_some();
    let (dir, device_type, device_model, server) = {
        let mut st = app_state.write();
        if let Some(kind) = kind {
            st.self_info.device_type = Some(kind);
        }
        if let Some(model) = model {
            let model = model.trim().to_string();
            st.self_info.device_model = (!model.is_empty()).then_some(model);
        }
        (
            st.config_dir.clone(),
            st.self_info.device_type,
            st.self_info.device_model.clone(),
            st.server_handle.clone(),
        )
    };
    if let Some(kind) = device_type {
        if let Ok(serde_json::Value::String(s)) = serde_json::to_value(kind) {
            save_pref(&dir, "device_type", &s);
        }
    }
    // The model only when it was typed: otherwise it follows the device's name.
    if model_typed {
        save_pref(&dir, "device_model", device_model.as_deref().unwrap_or(""));
    }
    if let Some(server) = server {
        crate::actions::spawn_detached(async move {
            server.update_device(device_type, device_model).await;
        });
    }
}

fn set_quick_save(mut app_state: Signal<AppState>, mode: QuickSave) {
    let dir = {
        let mut st = app_state.write();
        st.quick_save = mode;
        st.config_dir.clone()
    };
    save_pref(&dir, "quick_save", mode.as_str());
    sync_quick_save(app_state);
}

/// What Quick Save does; `any_trusted` when some device is received from without asking (set
/// in its chat's menu), which no mode changes.
fn quick_save_hint(mode: QuickSave, any_trusted: bool, lang: UiLang) -> &'static str {
    match mode {
        QuickSave::Off if any_trusted => {
            tr(lang, "quick_save_hint.asks_before_receiving_except_from_devices")
        }
        QuickSave::Favorites if any_trusted => {
            tr(lang, "quick_save_hint.accepts_from_your_favorites_and_the")
        }
        QuickSave::Off => tr(lang, "quick_save_hint.asks_before_receiving_anything"),
        QuickSave::Favorites => tr(lang, "quick_save_hint.accepts_from_your_favorite_devices_without"),
        QuickSave::On => tr(lang, "quick_save_hint.accepts_from_any_device_without_asking"),
    }
}

/// Receives from a device without asking, or asks again (its chat's menu).
/// Copies a device's texts as they arrive, or stops. Turned on, a text of it waiting here is taken.
fn toggle_auto_copy(mut app_state: Signal<AppState>, key: &str) {
    {
        let mut st = app_state.write();
        let lang = st.lang;
        let alias = st.alias_of(key);
        let on = st.toggle_auto_copy(key);
        save_auto_copy(&st);
        let key = if on {
            "toggle_auto_copy.texts_from_alias_now_go_to"
        } else {
            "toggle_auto_copy.texts_from_alias_are_no_longer"
        };
        st.status_banner = Some(lang.format(key, &[("alias", alias.to_string())]));
    }
    copy_arrived_texts(app_state);
}

fn toggle_trusted(mut app_state: Signal<AppState>, key: &str) {
    {
        let mut st = app_state.write();
        let lang = st.lang;
        let alias = st.alias_of(key);
        let on = st.toggle_trusted(key);
        save_trusted(&st);
        let key = if on {
            "toggle_trusted.what_alias_sends_now_arrives_without"
        } else {
            "toggle_trusted.you_will_be_asked_again_before"
        };
        st.status_banner = Some(lang.format(key, &[("alias", alias.to_string())]));
    }
    sync_quick_save(app_state);
}

fn toggle_favorite(mut app_state: Signal<AppState>, key: &str) {
    let lang = app_state.read().lang;
    {
        let mut st = app_state.write();
        let on = st.toggle_favorite(key);
        save_favorites(&st);
        let note = if on {
            tr(lang, "toggle_favorite.added_to_favorites")
        } else {
            tr(lang, "toggle_favorite.removed_from_favorites")
        };
        st.status_banner = Some(note.to_string());
    }
    sync_quick_save(app_state);
}

/// The devices marked with the heart, like LocalSend's favorites list: tap one to open its
/// chat (and send what was chosen first), or take it off the list.
#[component]
fn FavoritesDialog(mut app_state: Signal<AppState>, mut open: Signal<bool>) -> Element {
    let st = app_state.read();
    let lang = st.lang;
    let mut list: Vec<(PeerDevice, bool)> = st
        .favorites
        .values()
        .map(|f| {
            (
                st.device(&f.fingerprint).cloned().unwrap_or_else(|| f.clone()),
                st.peers.contains_key(&f.fingerprint),
            )
        })
        .collect();
    drop(st);
    list.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.alias.to_lowercase().cmp(&b.0.alias.to_lowercase())));

    rsx! {
        div { class: "scrim", "data-back": "2", onclick: move |_| open.set(false),
            div { class: "dialog apps-dialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "dialog-title", {tr(lang, "common.favorites")} }
                if list.is_empty() {
                    div { class: "muted",
                        {tr(lang, "favorites_dialog.no_favorites_yet_open_a_devices")}
                    }
                } else {
                    div { class: "apps-list",
                        for (device, online) in list {
                            FavoriteRow { key: "{device.fingerprint}", app_state, open, device, online }
                        }
                    }
                }
                div { class: "dialog-actions",
                    button { class: "text-btn", onclick: move |_| open.set(false), {tr(lang, "common.close")} }
                }
            }
        }
    }
}

#[component]
fn FavoriteRow(
    app_state: Signal<AppState>,
    mut open: Signal<bool>,
    device: PeerDevice,
    online: bool,
) -> Element {
    let lang = app_state.read().lang;
    let key = device.fingerprint.clone();
    let remove_key = key.clone();
    let address = short_address(&device);
    let sub = if online {
        format!("{} · {address}", tr(lang, "common.online"))
    } else {
        format!("{} · {address}", tr(lang, "favorite_row.last_address"))
    };
    rsx! {
        div { class: "app-row",
            button {
                class: "fav-open",
                onclick: move |_| {
                    open.set(false);
                    tap_device(app_state, key.clone());
                },
                span { class: "device-avatar small",
                    Icon { name: device_icon(device.device_type), size: 24 }
                    if online {
                        span { class: "online-dot" }
                    }
                }
                span { class: "app-row-body",
                    span { class: "app-row-title", "{device.alias}" }
                    span { class: "app-row-sub", dir: "ltr", "{sub}" }
                }
            }
            button {
                class: "icon-btn",
                title: tr(lang, "common.remove_from_favorites"),
                onclick: move |_| toggle_favorite(app_state, &remove_key),
                Icon { name: Ic::Delete, size: 20 }
            }
        }
    }
}

/// Takes one item out of the files waiting for a device (and out of the link share).
fn remove_from_selection(mut app_state: Signal<AppState>, id: &str) {
    let (files, server) = {
        let mut st = app_state.write();
        st.queue.retain(|q| q.id != id);
        (st.web_share_active.then(|| st.queue.clone()), st.server_handle.clone())
    };
    if let (Some(files), Some(server)) = (files, server) {
        crate::actions::spawn_detached(async move {
            server.set_web_share_files(files).await;
        });
    }
}

fn set_receive_link(mut app_state: Signal<AppState>, on: bool) {
    let server = {
        let mut st = app_state.write();
        st.receive_link = on;
        save_pref(&st.config_dir, "receive_link", if on { "on" } else { "off" });
        st.server_handle.clone()
    };
    if let Some(server) = server {
        server.set_receive_link(on);
    }
}

fn clear_selection(mut app_state: Signal<AppState>) {
    let mut s = app_state.write();
    s.queue.clear();
    if s.web_share_active {
        if let Some(server) = s.server_handle.clone() {
            crate::actions::spawn_detached(async move { server.set_web_share_files(Vec::new()).await });
        }
    }
}

fn toggle_web_share(mut app_state: Signal<AppState>) {
    // Browsers download from this device's server, which runs only while receiving.
    if !app_state.peek().web_share_active {
        crate::actions::set_receiving(app_state, true);
    }
    let (files, srv) = {
        let mut s = app_state.write();
        s.web_share_active = !s.web_share_active;
        let list = if s.web_share_active { s.queue.clone() } else { Vec::new() };
        (list, s.server_handle.clone())
    };
    if let Some(server) = srv {
        // Detached, as in add_to_selection: Send GlideSend's dialog turns the link on and closes.
        crate::actions::spawn_detached(async move {
            server.set_web_share_files(files).await;
        });
    }
}

#[component]
fn AddressDialog(mut app_state: Signal<AppState>, mut open: Signal<bool>) -> Element {
    let mut ip_draft = use_signal(String::new);
    let mut port_draft = use_signal(|| DEFAULT_PORT.to_string());
    let mut status = use_signal(|| None::<String>);
    let mut busy = use_signal(|| false);
    let lang = app_state.read().lang;

    rsx! {
        div { class: "scrim", "data-back": "2", onclick: move |_| open.set(false),
            div { class: "dialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "dialog-title", {tr(lang, "address_dialog.manual_sending")} }
                div { class: "field-row",
                    input {
                        class: "filled-field grow",
                        placeholder: "IP (192.168.1.20)",
                        oninput: move |ev| ip_draft.set(ev.value()),
                    }
                    input {
                        class: "filled-field port",
                        inputmode: "numeric",
                        initial_value: DEFAULT_PORT.to_string(),
                        oninput: move |ev| port_draft.set(ev.value()),
                    }
                }
                if let Some(msg) = status() {
                    div { class: "muted", "{msg}" }
                }
                div { class: "dialog-actions",
                    button { class: "text-btn", onclick: move |_| open.set(false), {tr(lang, "common.cancel")} }
                    button {
                        class: "text-btn",
                        disabled: busy(),
                        onclick: move |_| async move {
                            let ip: Option<IpAddr> = ip_draft.read().trim().parse().ok();
                            let port: Option<u16> = port_draft.read().trim().parse().ok();
                            let (Some(ip), Some(port)) = (ip, port) else {
                                status.set(Some(tr(lang, "address_dialog.that_address_is_not_valid").to_string()));
                                return;
                            };
                            let (tuning, identity) = {
                                let st = app_state.read();
                                (st.tuning.clone(), st.tls_identity.clone())
                            };
                            let Ok(client) = GlideSendClient::new(tuning, identity) else {
                                return;
                            };
                            busy.set(true);
                            status.set(Some(tr(lang, "address_dialog.contacting_the_device").to_string()));
                            let found = client.probe(ip, port, Duration::from_secs(3)).await;
                            busy.set(false);
                            match found {
                                Some(peer) => {
                                    let key = peer.fingerprint.clone();
                                    app_state.write().probed(peer);
                                    open.set(false);
                                    // As in LocalSend: files waiting go to this device at once.
                                    tap_device(app_state, key);
                                }
                                None => status.set(Some(tr(lang, "address_dialog.no_device_answered_at_that_address").to_string())),
                            }
                        },
                        {tr(lang, "common.confirm")}
                    }
                }
            }
        }
    }
}

/// Probes the local /24 networks for LocalSend devices (works where multicast is blocked,
/// e.g. phone hotspots) and adds every device as soon as it answers. Asked for while a scan
/// runs (the network changed meanwhile), it scans again when that one ends.
pub fn start_network_scan(mut app_state: Signal<AppState>) {
    if app_state.peek().scanning {
        app_state.write().rescan_wanted = true;
        return;
    }
    crate::battery::count(crate::battery::Job::Scan);
    // Devices listen on LocalSend's standard port. Our own port can differ (53318… when another
    // app holds 53317), so it must not be used as the port to probe.
    let port = DEFAULT_PORT;
    let (tuning, identity, me) = {
        let st = app_state.read();
        (st.tuning.clone(), st.tls_identity.clone(), st.self_info.clone())
    };
    let Ok(client) = GlideSendClient::new(tuning, identity) else {
        return;
    };
    app_state.write().scanning = true;
    // Detached: a scan cut short with its screen would leave `scanning` set for good.
    crate::actions::spawn_detached(async move {
        let mut found = std::pin::pin!(scan_local_subnets(client.clone(), port, me.fingerprint.clone()));
        while let Some(peer) = found.next().await {
            // Tell the device about this one too, as LocalSend's HTTP discovery does: where
            // multicast does not get through (hotspots, Fast Mode) it would not list us otherwise.
            // Not while receiving is off: it would list a device it cannot reach.
            if app_state.peek().receiving {
                let (client, me, to) = (client.clone(), me.clone(), peer.clone());
                tokio::spawn(async move {
                    client.register_with(&to, &me, Duration::from_secs(2)).await;
                });
            }
            app_state.write().probed(peer);
        }
        let again = {
            let mut st = app_state.write();
            st.scanning = false;
            std::mem::take(&mut st.rescan_wanted)
        };
        if again {
            start_network_scan(app_state);
        }
    });
}

#[component]
fn PinDialog(mut app_state: Signal<AppState>) -> Element {
    let mut pin_input = use_signal(String::new);
    let st = app_state.read();
    let lang = st.lang;
    let Some(id) = st.pin_for else {
        return rsx! {};
    };
    let peer_alias = st.transfer(id).map(|t| st.alias_of(&t.peer)).unwrap_or_default();
    drop(st);

    rsx! {
        div { class: "scrim",
            div { class: "dialog",
                div { class: "dialog-title", "PIN" }
                div { class: "muted",
                    {lang.format("pin_dialog.peer_alias_requires_a_pin", &[("peer_alias", peer_alias.clone())])}
                }
                input {
                    class: "filled-field",
                    r#type: "password",
                    oninput: move |ev| pin_input.set(ev.value()),
                }
                div { class: "dialog-actions",
                    button {
                        class: "text-btn",
                        "data-back": "2",
                        onclick: move |_| {
                            app_state.write().pin_for = None;
                            pin_input.set(String::new());
                        },
                        {tr(lang, "common.cancel")}
                    }
                    button {
                        class: "text-btn",
                        onclick: move |_| {
                            let code = pin_input.read().trim().to_string();
                            if !code.is_empty() {
                                app_state.write().pin_for = None;
                                pin_input.set(String::new());
                                send_again(app_state, id, Some(code));
                            }
                        },
                        {tr(lang, "common.confirm")}
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------------

#[component]
fn SettingsTab(mut app_state: Signal<AppState>) -> Element {
    // The field holds a typed name; the device's own name shows as its placeholder.
    let (initial_alias, own_name) = {
        let st = app_state.read();
        let typed =
            if st.self_info.alias != st.own_name { st.self_info.alias.clone() } else { String::new() };
        (typed, st.own_name.clone())
    };
    let initial_pin = app_state.read().receive_pin.clone().unwrap_or_default();
    let mut alias_draft = use_signal(move || initial_alias);
    let mut pin_draft = use_signal(move || initial_pin);

    let st = app_state.read();
    let lang = st.lang;
    let lang_choice = st.lang_choice;
    let theme = st.theme;
    let accent = st.accent;
    let checksum_on = st.is_checksum_enabled();
    let parallel = st.tuning.parallel_files;
    let quick_save = st.quick_save;
    let any_trusted = !st.trusted.is_empty();
    let save_to_gallery = st.save_to_gallery;
    let keep_history = st.keep_history;
    let notifications = st.notifications;
    let note_style = st.note_style;
    let note_popup = st.note_popup;
    let receive_link = st.receive_link;
    let developer = st.developer;
    let device_type = st.self_info.device_type;
    let device_model_now = st.self_info.device_model.clone().unwrap_or_default();
    let https = st.is_https();
    let port = st.self_info.port;
    let dest = st.destination_dir.clone();
    let picked_folder = st.save_folder.is_some();
    drop(st);

    let dest_name = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| dest.display().to_string());
    let dest_full = dest.display().to_string();
    let dest_label = if picked_folder { dest_name } else { tr(lang, "common.downloads").to_string() };

    rsx! {
        div { class: "tab list-view settings",
            div { class: "title-large center", {tr(lang, "common.settings")} }
            div { style: "height: 30px;" }

            if crate::update::offered() {
                UpdatePanel { app_state }
            }

            SettingsSection { title: tr(lang, "settings_tab.general"),
                SettingsEntry { label: tr(lang, "settings_tab.brightness"),
                    select {
                        class: "dropdown",
                        value: theme.as_str(),
                        onchange: move |ev| {
                            if let Some(next) = UiTheme::parse(&ev.value()) {
                                let mut s = app_state.write();
                                s.theme = next;
                                save_pref(&s.config_dir, "theme", next.as_str());
                            }
                        },
                        option { value: "system", selected: theme == UiTheme::System, {tr(lang, "settings_tab.system")} }
                        option { value: "light", selected: theme == UiTheme::Light, {tr(lang, "settings_tab.light")} }
                        option { value: "dark", selected: theme == UiTheme::Dark, {tr(lang, "settings_tab.dark")} }
                    }
                }
                // The app's color, and the app icon's with it.
                SettingsEntry {
                    label: tr(lang, "settings_tab.color"),
                    description: if cfg!(target_os = "android") {
                        Some(tr(lang, "settings_tab.color_icon_note"))
                    } else if cfg!(target_os = "macos") {
                        Some(tr(lang, "settings_tab.color_dock_note"))
                    } else {
                        None
                    },
                    select {
                        class: "dropdown",
                        value: accent.as_str(),
                        onchange: move |ev| {
                            if let Some(next) = UiAccent::parse(&ev.value()) {
                                let mut s = app_state.write();
                                if s.accent != next {
                                    s.accent = next;
                                    save_pref(&s.config_dir, "accent", next.as_str());
                                    crate::platform::show_app_color(next);
                                }
                            }
                        },
                        for choice in UiAccent::ALL {
                            option { value: choice.as_str(), selected: accent == choice, {accent_label(lang, choice)} }
                        }
                    }
                }
                SettingsEntry { label: tr(lang, "settings_tab.language"),
                    select {
                        class: "dropdown",
                        value: lang_choice.as_str(),
                        onchange: move |ev| {
                            if let Some(next) = LangChoice::parse(&ev.value()) {
                                let mut s = app_state.write();
                                s.lang_choice = next;
                                s.refresh_lang();
                                save_pref(&s.config_dir, "lang", next.as_str());
                            }
                        },
                        option { value: "system", selected: lang_choice == LangChoice::System, {tr(lang, "settings_tab.system")} }
                        for locale in &crate::locale::LANGUAGES {
                            option {
                                key: "{locale.tag}",
                                value: locale.tag,
                                // Without it the list shows its first entry (System) each time Settings opens.
                                selected: lang_choice.as_str() == locale.tag,
                                {locale.name}
                            }
                        }
                    }
                }
                BooleanEntry {
                    label: tr(lang, "settings_tab.notifications"),
                    description: tr(lang, "settings_tab.while_glidesend_is_in_the_background"),
                    value: notifications,
                    on_change: move |v: bool| {
                        let mut st = app_state.write();
                        st.notifications = v;
                        if !v {
                            st.alerts.clear();
                        }
                        save_pref(&st.config_dir, "notifications", if v { "on" } else { "off" });
                        drop(st);
                        if v {
                            crate::platform::prepare_notifications();
                        }
                    },
                }
                if notifications {
                    SettingsEntry {
                        label: tr(lang, "settings_tab.notification_style"),
                        description: note_style_hint(note_style, lang),
                        select {
                            class: "dropdown",
                            "data-note-style": "",
                            value: note_style.as_str(),
                            onchange: move |ev| {
                                if let Some(next) = NoteStyle::parse(&ev.value()) {
                                    let mut s = app_state.write();
                                    s.note_style = next;
                                    save_pref(&s.config_dir, "note_style", next.as_str());
                                }
                            },
                            for style in NoteStyle::ALL {
                                option { value: style.as_str(), selected: style == note_style, {note_style_name(style, lang)} }
                            }
                        }
                    }
                    BooleanEntry {
                        label: tr(lang, "settings_tab.pop_up_with_sound"),
                        description: tr(lang, "settings_tab.off_they_go_quietly_to_the"),
                        value: note_popup,
                        on_change: move |v: bool| {
                            let mut st = app_state.write();
                            st.note_popup = v;
                            save_pref(&st.config_dir, "note_popup", if v { "on" } else { "off" });
                        },
                    }
                }
            }

            SettingsSection { title: tr(lang, "settings_tab.receive"),
                SettingsEntry {
                    label: tr(lang, "common.quick_save"),
                    description: quick_save_hint(quick_save, any_trusted, lang),
                    select {
                        class: "dropdown",
                        value: quick_save.as_str(),
                        onchange: move |ev| {
                            if let Some(next) = QuickSave::parse(&ev.value()) {
                                set_quick_save(app_state, next);
                            }
                        },
                        option { value: "off", selected: quick_save == QuickSave::Off, {tr(lang, "settings_tab.off")} }
                        option { value: "favorites", selected: quick_save == QuickSave::Favorites, {tr(lang, "common.favorites")} }
                        option { value: "on", selected: quick_save == QuickSave::On, {tr(lang, "settings_tab.on")} }
                    }
                }
                if CAN_SAVE_TO_GALLERY {
                    BooleanEntry {
                        label: tr(lang, "settings_tab.save_media_to_gallery"),
                        description: picked_folder.then(|| tr(lang, "settings_tab.photos_and_videos_stay_in_the")),
                        disabled: picked_folder,
                        value: save_to_gallery && !picked_folder,
                        on_change: move |v: bool| {
                            let dir = {
                                let mut s = app_state.write();
                                s.save_to_gallery = v;
                                s.config_dir.clone()
                            };
                            save_pref(&dir, "save_to_gallery", if v { "on" } else { "off" });
                        },
                    }
                }
                BooleanEntry {
                    label: tr(lang, "common.receive_via_link"),
                    value: receive_link,
                    on_change: move |v: bool| set_receive_link(app_state, v),
                }
                BooleanEntry {
                    label: tr(lang, "settings_tab.save_to_history"),
                    value: keep_history,
                    on_change: move |v: bool| {
                        let mut st = app_state.write();
                        st.keep_history = v;
                        save_pref(&st.config_dir, "keep_history", if v { "on" } else { "off" });
                        save_history(&st);
                    },
                }
                SettingsEntry {
                    label: "PIN",
                    description: tr(lang, "settings_tab.empty_no_pin"),
                    input {
                        class: "filled-field center",
                        r#type: "password",
                        initial_value: "{pin_draft}",
                        oninput: move |ev| pin_draft.set(ev.value()),
                        onchange: move |_| {
                            let val = pin_draft.read().trim().to_string();
                            let opt = if val.is_empty() { None } else { Some(val) };
                            let srv = {
                                let mut s = app_state.write();
                                s.receive_pin = opt.clone();
                                save_pref(&s.config_dir, "receive_pin", opt.as_deref().unwrap_or(""));
                                s.server_handle.clone()
                            };
                            if let Some(server) = srv {
                                crate::actions::spawn_detached(async move {
                                    server.update_pin(opt).await;
                                });
                            }
                        },
                    }
                }
                div { class: "settings-entry",
                    div { class: "settings-entry-text",
                        div { {tr(lang, "settings_tab.save_to")} }
                        div { class: "body-small muted save-to-path", dir: "ltr", "{dest_full}" }
                    }
                    div { class: "settings-entry-control save-to",
                        button {
                            class: "value-box save-to-pick",
                            title: "{dest_full}",
                            "data-save-to": "",
                            onclick: move |_| {
                                spawn(change_save_folder(app_state));
                            },
                            span { class: "save-to-name", "{dest_label}" }
                            Icon { name: Ic::Folder, size: 18 }
                        }
                        if picked_folder {
                            button {
                                class: "text-btn save-to-default",
                                "data-save-default": "",
                                onclick: move |_| set_save_folder(app_state, None),
                                {tr(lang, "settings_tab.back_to_downloads")}
                            }
                        }
                    }
                }
            }

            SettingsSection { title: tr(lang, "settings_tab.send"),
                BooleanEntry {
                    label: tr(lang, "settings_tab.create_checksums"),
                    value: checksum_on,
                    on_change: move |v: bool| {
                        let mut st = app_state.write();
                        st.tuning.checksum_mode = if v { ChecksumMode::VerifyIntegrity } else { ChecksumMode::Disabled };
                        save_pref(&st.config_dir, "checksums", if v { "on" } else { "off" });
                    },
                }
                SettingsEntry {
                    label: tr(lang, "settings_tab.parallel_uploads"),
                    description: tr(lang, "settings_tab.how_many_files_go_out_at"),
                    select {
                        class: "dropdown",
                        value: "{parallel}",
                        onchange: move |ev| {
                            if let Ok(n) = ev.value().parse::<usize>() {
                                let mut st = app_state.write();
                                st.tuning.parallel_files = n.clamp(1, 6);
                                save_pref(&st.config_dir, "parallel_uploads", &st.tuning.parallel_files.to_string());
                            }
                        },
                        for n in [1usize, 2, 4, 6] {
                            option { value: "{n}", selected: n == parallel, "{n}" }
                        }
                    }
                }
            }

            SettingsSection { title: tr(lang, "settings_tab.network"),
                SettingsEntry { label: tr(lang, "settings_tab.alias"),
                    // Empty goes back to the device's own name, shown as the placeholder.
                    input {
                        class: "filled-field center",
                        initial_value: "{alias_draft}",
                        placeholder: "{own_name}",
                        maxlength: "64",
                        oninput: move |ev| alias_draft.set(ev.value()),
                        onchange: move |_| crate::actions::set_alias(app_state, &alias_draft.read()),
                    }
                }
                SettingsEntry { label: tr(lang, "settings_tab.device_type"),
                    select {
                        class: "dropdown",
                        onchange: move |ev| {
                            if let Some(next) = crate::parse_device_type(&ev.value()) {
                                set_device(app_state, Some(next), None);
                            }
                        },
                        for (value, kind, key) in [
                            ("mobile", DeviceType::Mobile, "device_info_dialog.mobile"),
                            ("desktop", DeviceType::Desktop, "device_info_dialog.desktop"),
                            ("web", DeviceType::Web, "device_info_dialog.web"),
                            ("headless", DeviceType::Headless, "device_info_dialog.headless"),
                            ("server", DeviceType::Server, "device_info_dialog.server"),
                        ] {
                            option { key: "{value}", value, selected: device_type == Some(kind), {tr(lang, key)} }
                        }
                    }
                }
                SettingsEntry { label: tr(lang, "settings_tab.device_model"),
                    input {
                        class: "filled-field center",
                        initial_value: "{device_model_now}",
                        onchange: move |ev| set_device(app_state, None, Some(ev.value())),
                    }
                }
                SettingsEntry { label: tr(lang, "settings_tab.port"),
                    div { class: "value-box", "{port}" }
                }
                BooleanEntry { label: tr(lang, "settings_tab.encryption"), value: https, disabled: true, on_change: move |_| {} }
            }

            SettingsSection { title: tr(lang, "settings_tab.advanced"),
                SettingsEntry {
                    label: tr(lang, "common.log"),
                    description: tr(lang, "settings_tab.everything_glidesend_did_to_find_what"),
                    button {
                        class: "text-btn",
                        "data-diag": "1",
                        onclick: move |_| app_state.write().diag_open = true,
                        {tr(lang, "settings_tab.show")}
                    }
                }
                BooleanEntry {
                    label: tr(lang, "settings_tab.developer_options"),
                    description: tr(lang, "settings_tab.extra_logs_for_tracking_down_a"),
                    value: developer,
                    on_change: move |on: bool| {
                        let mut st = app_state.write();
                        st.developer = on;
                        save_pref(&st.config_dir, "developer", if on { "on" } else { "off" });
                        // Off, every extra log stops; on again, the ones chosen before come back.
                        let chosen = crate::platform::load_pref(&st.config_dir, "extra_logs").unwrap_or_default();
                        crate::diag::set_extras(&if on { crate::diag::parse_extras(&chosen) } else { Vec::new() });
                        tracing::info!("developer options {}", if on { "on" } else { "off" });
                    },
                }
                if developer {
                    for (extra, label, note) in [
                        (crate::diag::Extra::Battery, "settings_tab.battery_use", "settings_tab.time_on_and_off_screen_cpu"),
                        (crate::diag::Extra::Transfers, "settings_tab.sending_and_receiving", "settings_tab.every_request_answer_and_file_with"),
                        (crate::diag::Extra::Devices, "settings_tab.finding_devices", "settings_tab.every_announcement_scan_and_check_with"),
                    ] {
                        BooleanEntry {
                            key: "{extra.as_str()}",
                            label: tr(lang, label),
                            description: tr(lang, note),
                            value: crate::diag::extra_on(extra),
                            on_change: move |on: bool| {
                                let st = app_state.write();
                                let mut chosen: Vec<_> = crate::diag::Extra::ALL
                                    .into_iter()
                                    .filter(|e| *e != extra && crate::diag::extra_on(*e))
                                    .collect();
                                if on {
                                    chosen.push(extra);
                                }
                                crate::diag::set_extras(&chosen);
                                save_pref(&st.config_dir, "extra_logs", &crate::diag::extras_text());
                                tracing::info!("extra log {}: {}", extra.as_str(), if on { "on" } else { "off" });
                            },
                        }
                    }
                    if crate::diag::extra_on(crate::diag::Extra::Battery) {
                        SettingsEntry { label: tr(lang, "common.battery_log"),
                            button {
                                class: "text-btn",
                                "data-battery": "1",
                                onclick: move |_| app_state.write().battery_open = true,
                                {tr(lang, "settings_tab.show")}
                            }
                        }
                    }
                }
            }

            SettingsSection { title: tr(lang, "settings_tab.other"),
                SettingsEntry { label: tr(lang, "common.whats_new"),
                    button {
                        class: "text-btn",
                        "data-whats-new": "1",
                        onclick: move |_| app_state.write().whats_new = Some(crate::whatsnew::history()),
                        {tr(lang, "settings_tab.show")}
                    }
                }
                SettingsEntry { label: tr(lang, "settings_tab.walkthrough"),
                    button {
                        class: "text-btn",
                        onclick: move |_| {
                            let mut st = app_state.write();
                            st.tab = ActiveTab::Devices;
                            st.open_chat = None;
                            st.tour = Some(0);
                        },
                        {tr(lang, "settings_tab.show")}
                    }
                }
                AboutEntry { app_state }
            }
        }
    }
}

#[component]
fn SettingsSection(title: &'static str, children: Element) -> Element {
    rsx! {
        div { class: "card settings-section",
            div { class: "title-medium", "{title}" }
            div { style: "height: 10px;" }
            {children}
        }
    }
}

/// A color's name in Settings › General › Color.
fn accent_label(lang: UiLang, accent: UiAccent) -> &'static str {
    match accent {
        UiAccent::Indigo => tr(lang, "settings_tab.indigo"),
        UiAccent::Teal => tr(lang, "settings_tab.teal"),
        UiAccent::Coral => tr(lang, "settings_tab.coral"),
    }
}

/// Settings › About, the app's version. Held down (or right-clicked), it opens the log, so that
/// it can be found quickly when something went wrong.
#[component]
fn AboutEntry(mut app_state: Signal<AppState>) -> Element {
    let lang = app_state.read().lang;
    let mut press = use_signal(|| 0u64);
    rsx! {
        div {
            class: "settings-entry about-entry",
            "data-about": "1",
            onpointerdown: move |ev| {
                if ev.trigger_button().is_some_and(|b| b != dioxus::html::input_data::MouseButton::Primary) {
                    return;
                }
                static PRESSES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
                let n = PRESSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                press.set(n);
                spawn(async move {
                    tokio::time::sleep(Duration::from_millis(LONG_PRESS_MS)).await;
                    if *press.peek() == n {
                        press.set(0);
                        app_state.write().diag_open = true;
                    }
                });
            },
            onpointerup: move |_| press.set(0),
            onpointercancel: move |_| press.set(0),
            onpointerleave: move |_| press.set(0),
            oncontextmenu: move |ev| {
                ev.prevent_default();
                press.set(0);
                app_state.write().diag_open = true;
            },
            div { class: "settings-entry-text",
                div { {tr(lang, "settings_tab.about")} }
            }
            div { class: "settings-entry-control",
                div { class: "value-box", "GlideSend {APP_VERSION}" }
            }
        }
    }
}

#[component]
fn SettingsEntry(label: &'static str, description: Option<&'static str>, children: Element) -> Element {
    rsx! {
        div { class: "settings-entry",
            div { class: "settings-entry-text",
                div { "{label}" }
                if let Some(d) = description {
                    div { class: "body-small muted", "{d}" }
                }
            }
            div { class: "settings-entry-control", {children} }
        }
    }
}

#[component]
fn BooleanEntry(
    label: &'static str,
    value: bool,
    #[props(default)] description: Option<&'static str>,
    #[props(default)] disabled: bool,
    on_change: EventHandler<bool>,
) -> Element {
    rsx! {
        SettingsEntry { label, description,
            div { class: "value-box switch-box",
                button {
                    class: if value { "switch on" } else { "switch" },
                    role: "switch",
                    "aria-label": label,
                    disabled,
                    "aria-checked": if value { "true" } else { "false" },
                    onclick: move |_| on_change.call(!value),
                    span { class: "switch-thumb" }
                }
            }
        }
    }
}

/// A notification style's name in Settings.
fn note_style_name(style: NoteStyle, lang: UiLang) -> &'static str {
    match style {
        NoteStyle::Detailed => tr(lang, "note_style_name.detailed"),
        NoteStyle::Compact => tr(lang, "note_style_name.compact"),
        NoteStyle::Minimal => tr(lang, "note_style_name.minimal"),
        NoteStyle::Private => tr(lang, "note_style_name.private"),
    }
}

/// What a notification in `style` tells, under its name in Settings.
fn note_style_hint(style: NoteStyle, lang: UiLang) -> &'static str {
    match style {
        NoteStyle::Detailed => tr(lang, "note_style_hint.who_sent_it_file_names_and"),
        NoteStyle::Compact => tr(lang, "note_style_hint.who_sent_it_and_one_short"),
        NoteStyle::Minimal => tr(lang, "note_style_hint.who_sent_what_without_names_or"),
        NoteStyle::Private => tr(lang, "note_style_hint.only_that_something_came_not_who"),
    }
}

/// The last part of a folder's path, to name it in a line.
fn folder_name(dir: &std::path::Path) -> String {
    dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| dir.display().to_string())
}

/// "Save to" on a request: the folder picker, then this request alone goes to the folder picked,
/// and its free space is the one that counts.
async fn pick_request_folder(app_state: Signal<AppState>, id: u64) {
    use crate::savefolder::Pick;
    match crate::savefolder::pick().await {
        Pick::Folder(picked) => {
            let folder = crate::savefolder::folder(&picked.dir, picked.tree.as_deref());
            let free = tokio::task::spawn_blocking(move || folder.free_space()).await.ok().flatten();
            // What the receiver keeps back (FREE_SPACE_MARGIN in the server).
            let room = free.map(|free| free.saturating_sub(32 * 1024 * 1024));
            set_request_folder(app_state, id, Some(picked), room);
        }
        Pick::Nothing => {}
        Pick::Unsupported => unsupported_folder(app_state),
    }
}

/// Takes request `id` into `picked` with `room` free there; `None` goes back to the usual folder.
fn set_request_folder(
    mut app_state: Signal<AppState>,
    id: u64,
    picked: Option<crate::savefolder::Picked>,
    room: Option<u64>,
) {
    let mut st = app_state.write();
    let Some(t) = st.transfer_mut(id).filter(|t| t.status == TransferStatus::Asking) else {
        return;
    };
    let usual_room = match t.save_to.take() {
        Some((_, usual_room)) => usual_room,
        None => t.room,
    };
    match picked {
        Some(picked) => {
            t.room = room;
            t.save_to = Some((picked, usual_room));
        }
        None => t.room = usual_room,
    }
}

fn unsupported_folder(mut app_state: Signal<AppState>) {
    let lang = app_state.read().lang;
    app_state.write().status_banner =
        Some(tr(lang, "unsupported_folder.pick_a_folder_on_this_devices").to_string());
}

/// Settings → Save to: the system folder picker, then received files go to the folder picked.
async fn change_save_folder(app_state: Signal<AppState>) {
    use crate::savefolder::Pick;
    match crate::savefolder::pick().await {
        Pick::Folder(picked) => set_save_folder(app_state, Some(picked)),
        Pick::Nothing => {}
        Pick::Unsupported => unsupported_folder(app_state),
    }
}

/// Saves received files to `picked` (the default folder for `None`) from the next transfer on;
/// transfers under way finish where they started.
fn set_save_folder(mut app_state: Signal<AppState>, picked: Option<crate::savefolder::Picked>) {
    let (server, folder) = {
        let mut st = app_state.write();
        st.destination_dir =
            picked.as_ref().map_or_else(|| st.default_destination.clone(), |p| p.dir.clone());
        crate::savefolder::store(&st.config_dir, picked.as_ref());
        let tree = picked.as_ref().and_then(|p| p.tree.as_deref());
        let folder = crate::savefolder::folder(&st.destination_dir, tree);
        st.save_folder = picked;
        (st.server_handle.clone(), folder)
    };
    if let Some(server) = server {
        crate::actions::spawn_detached(async move { server.update_folder(folder).await });
    }
}

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// Said on a request from a device that claimed a favorite's fingerprint without proving it.
/// The first of `files` that runs as a program or installs one, by its extension.
fn first_program(files: &[TransferFile]) -> Option<String> {
    files.iter().find(|f| runs_as_program(&f.name)).map(|f| f.name.clone())
}

/// Whether a file of this name runs as a program, a script or an installer when opened on
/// some system GlideSend runs on.
fn runs_as_program(name: &str) -> bool {
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "exe"
            | "msi"
            | "msix"
            | "appx"
            | "bat"
            | "cmd"
            | "com"
            | "scr"
            | "pif"
            | "cpl"
            | "msc"
            | "hta"
            | "vbs"
            | "vbe"
            | "js"
            | "jse"
            | "wsf"
            | "wsh"
            | "ps1"
            | "psm1"
            | "lnk"
            | "reg"
            | "inf"
            | "jar"
            | "apk"
            | "xapk"
            | "apks"
            | "aab"
            | "pkg"
            | "mpkg"
            | "app"
            | "command"
            | "tool"
            | "scpt"
            | "workflow"
            | "terminal"
            | "sh"
            | "run"
            | "bin"
            | "appimage"
            | "deb"
            | "rpm"
    )
}

fn program_text(name: &str, lang: UiLang) -> String {
    let name = first_chars(name, 60);
    lang.format("program_text.has_a_program_name_open_it", &[("name", name.to_string())])
}

fn unverified_text(alias: &str, lang: UiLang) -> String {
    lang.format("unverified_text.not_verified_this_device_did_not", &[("alias", alias.to_string())])
}

fn device_icon(device_type: Option<DeviceType>) -> Ic {
    match device_type {
        Some(DeviceType::Mobile) => Ic::Mobile,
        Some(DeviceType::Web) => Ic::Web,
        Some(DeviceType::Headless) => Ic::Terminal,
        Some(DeviceType::Server) => Ic::Server,
        Some(DeviceType::Desktop) | None => Ic::Desktop,
    }
}

/// What a waiting item shows when pointed at: a file's name, or the start of a message.
fn thumb_title(item: &QueuedFile) -> String {
    match item.to_dto().preview {
        Some(text) => {
            let mut short: String = text.chars().take(80).collect();
            if text.chars().count() > 80 {
                short.push('…');
            }
            short
        }
        None => item.source.display_name().to_string(),
    }
}

fn icon_for_name(name: &str) -> Ic {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "heic" | "heif" | "webp" | "bmp" | "tif" | "tiff" | "dng"
        | "raw" | "svg" | "avif" => Ic::Image,
        "mp4" | "mov" | "m4v" | "avi" | "mkv" | "webm" | "3gp" | "wmv" => Ic::Video,
        "mp3" | "m4a" | "aac" | "wav" | "flac" | "ogg" | "opus" | "amr" => Ic::Audio,
        "apk" | "apks" | "xapk" => Ic::Apk,
        "txt" | "md" => Ic::Text,
        _ => Ic::File,
    }
}

/// A size such as "150.3 MB", wrapped in Unicode left-to-right isolates (U+2066 … U+2069) so
/// Arabic text around it does not flip it to "MB 150.3".
pub(crate) fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    let plain = if b >= KB * KB * KB {
        format!("{:.2} GB", b / (KB * KB * KB))
    } else if b >= KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    };
    format!("\u{2066}{plain}\u{2069}")
}

fn speed_text(bytes_per_sec: u64) -> String {
    format!("\u{2066}{}/s\u{2069}", format_size(bytes_per_sec))
}

/// The local date and time of `secs` (seconds since 1970): year, day of the year, day of the
/// month, month, hour, minute.
#[cfg(unix)]
pub(crate) fn local_time(secs: u64) -> Option<(i32, i32, i32, i32, i32, i32)> {
    let t: libc::time_t = secs.try_into().ok()?;
    // SAFETY: `tm` is plain data that `localtime_r` fills in; nothing else is shared.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let filled = unsafe { libc::localtime_r(&t, &mut tm) };
    (!filled.is_null()).then_some((tm.tm_year, tm.tm_yday, tm.tm_mday, tm.tm_mon + 1, tm.tm_hour, tm.tm_min))
}

/// Without the C library: the local clock from the system's time zone (see [`local_offset`]).
#[cfg(not(unix))]
pub(crate) fn local_time(secs: u64) -> Option<(i32, i32, i32, i32, i32, i32)> {
    let day = local_day(secs)?;
    let in_day = (i64::try_from(secs).ok()? + local_offset(secs)).rem_euclid(86_400);
    let yday = i32::try_from(day.number - days_from_civil(day.year, 1, 1)).ok()?;
    Some((day.year - 1900, yday, day.mday, day.month, (in_day / 3600) as i32, (in_day % 3600 / 60) as i32))
}

/// Seconds the local clock is ahead of UTC at `secs`, summer time included: Windows says it
/// for that date (SystemTimeToTzSpecificLocalTime).
#[cfg(windows)]
fn local_offset(secs: u64) -> i64 {
    #[repr(C)]
    #[derive(Default)]
    struct SystemTime {
        year: u16,
        month: u16,
        wday: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        ms: u16,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SystemTimeToTzSpecificLocalTime(
            tz: *const std::ffi::c_void,
            utc: *const SystemTime,
            local: *mut SystemTime,
        ) -> i32;
    }
    let Ok(utc_secs) = i64::try_from(secs) else {
        return 0;
    };
    let Some(day) = civil_day(utc_secs.div_euclid(86_400)) else {
        return 0;
    };
    let in_day = utc_secs.rem_euclid(86_400);
    let utc = SystemTime {
        year: day.year as u16,
        month: day.month as u16,
        wday: day.wday as u16,
        day: day.mday as u16,
        hour: (in_day / 3600) as u16,
        minute: (in_day % 3600 / 60) as u16,
        second: (in_day % 60) as u16,
        ms: 0,
    };
    let mut local = SystemTime::default();
    // SAFETY: both are valid SYSTEMTIMEs; a null zone means the system's current one.
    if unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) } == 0 {
        return 0;
    }
    let local_secs = days_from_civil(i32::from(local.year), i32::from(local.month), i32::from(local.day))
        * 86_400
        + i64::from(local.hour) * 3600
        + i64::from(local.minute) * 60
        + i64::from(local.second);
    local_secs - utc_secs
}

#[cfg(not(any(unix, windows)))]
fn local_offset(_secs: u64) -> i64 {
    0
}

/// When a message was sent: "14:05" today, "Yesterday 22:10", else "3/12 09:41".
fn clock(created: u64, lang: UiLang) -> String {
    let (Some(t), Some(now)) = (local_time(created), local_time(crate::state::unix_now())) else {
        return String::new();
    };
    let hm = format!("{:02}:{:02}", t.4, t.5);
    if (t.0, t.1) == (now.0, now.1) {
        hm
    } else if t.0 == now.0 && now.1 - t.1 == 1 {
        format!("{} {hm}", tr(lang, "common.yesterday"))
    } else if t.2 > 0 {
        format!("{}/{} {hm}", t.2, t.3)
    } else {
        hm
    }
}

/// The hour and minute of `created` ("14:05"), for a chat line under its day's divider.
fn hour_minute(created: u64) -> String {
    local_time(created).map(|t| format!("{:02}:{:02}", t.4, t.5)).unwrap_or_default()
}

/// A local calendar day: a running number (consecutive days differ by one), the year, the month
/// (1 to 12), the day of the month, and the day of the week (0 is Sunday).
#[derive(Debug, Clone, Copy, PartialEq)]
struct LocalDay {
    number: i64,
    year: i32,
    month: i32,
    mday: i32,
    wday: i32,
}

#[cfg(unix)]
fn local_day(secs: u64) -> Option<LocalDay> {
    let t: libc::time_t = secs.try_into().ok()?;
    // SAFETY: `tm` is plain data that `localtime_r` fills in; nothing else is shared.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let filled = unsafe { libc::localtime_r(&t, &mut tm) };
    if filled.is_null() {
        return None;
    }
    // Seconds since 1970 on the local clock, so a day starts at local midnight. The offset is a
    // C `long`: 32 bits on 32-bit Android, 64 elsewhere.
    #[allow(clippy::useless_conversion)]
    let offset = i64::from(tm.tm_gmtoff);
    let local = i64::try_from(secs).ok()? + offset;
    Some(LocalDay {
        number: local.div_euclid(86_400),
        year: tm.tm_year + 1900,
        month: tm.tm_mon + 1,
        mday: tm.tm_mday,
        wday: tm.tm_wday,
    })
}

/// Without the C library: the local day from the system's time zone (see [`local_offset`]).
#[cfg(not(unix))]
fn local_day(secs: u64) -> Option<LocalDay> {
    civil_day((i64::try_from(secs).ok()? + local_offset(secs)).div_euclid(86_400))
}

/// The calendar day of day `number` since 1970-01-01 (Howard Hinnant's `civil_from_days`).
#[cfg_attr(unix, allow(dead_code))]
fn civil_day(number: i64) -> Option<LocalDay> {
    let z = number + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let mday = i32::try_from(doy - (153 * mp + 2) / 5 + 1).ok()?;
    let month = i32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).ok()?;
    let year = i32::try_from(yoe + era * 400 + i64::from(month <= 2)).ok()?;
    let wday = i32::try_from((number + 4).rem_euclid(7)).ok()?;
    Some(LocalDay { number, year, month, mday, wday })
}

/// "What's new": the notes of the releases since the version that ran before (after an update),
/// or of every release (from Settings), on a timeline, newest first. The newest is open; a tap on
/// a release opens or folds it.
#[component]
fn WhatsNewDialog(mut app_state: Signal<AppState>) -> Element {
    let mut toggled = use_signal(HashSet::<u32>::new);
    let st = app_state.read();
    let Some(shown) = st.whats_new.clone() else {
        return rsx! {};
    };
    let lang = st.lang;
    drop(st);
    let today = local_day(crate::state::unix_now());
    let summary = match &shown.from {
        Some(from) => format!(
            "\u{2066}{from} → {}\u{2069} · {}",
            shown.to,
            lang.plural("common.n_updates", shown.notes.len() as u64, &[])
        ),
        None => format!("GlideSend {}", shown.to),
    };
    let flipped = toggled.read().clone();
    let releases: Vec<(u32, String, String, bool, Vec<&'static str>)> = shown
        .notes
        .iter()
        .enumerate()
        .map(|(i, note)| {
            let open = (i == 0) != flipped.contains(&note.code);
            let date = note
                .ymd()
                .and_then(|(y, m, d)| {
                    // Noon UTC of that day lands on the same day in every time zone near it.
                    let secs = u64::try_from(days_from_civil(y, m, d)).ok()? * 86_400 + 43_200;
                    Some(day_label(local_day(secs)?, today?, lang))
                })
                .unwrap_or_default();
            (note.code, note.version.to_string(), date, open, note.changes(lang))
        })
        .collect();
    let after_update = shown.after_update;
    let close = move |_| {
        let mut st = app_state.write();
        if st.whats_new.as_ref().is_some_and(|w| w.after_update) {
            crate::whatsnew::mark_seen(&st.config_dir);
        }
        st.whats_new = None;
        drop(st);
        toggled.write().clear();
    };
    rsx! {
        div { class: "scrim", "data-back": "2", onclick: close,
            div { class: "dialog whats-new", role: "dialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "whats-new-head",
                    span { class: "dialog-title", {tr(lang, "common.whats_new")} }
                    span { class: "file-size", "{summary}" }
                }
                div { class: "whats-new-list",
                    for (code, version, date, open, changes) in releases {
                        div { key: "{code}", class: if open { "release open" } else { "release" },
                            button {
                                class: "release-head",
                                "aria-expanded": if open { "true" } else { "false" },
                                onclick: move |_| {
                                    let mut set = toggled.write();
                                    if !set.remove(&code) {
                                        set.insert(code);
                                    }
                                },
                                span { class: "release-dot" }
                                span { class: "release-version", "{version}" }
                                span { class: "release-date", "{date}" }
                                if !open {
                                    span { class: "release-count",
                                        {lang.plural("whats_new.n_changes", changes.len() as u64, &[])}
                                    }
                                }
                            }
                            if open {
                                ul { class: "release-changes",
                                    for change in changes {
                                        li { "{change}" }
                                    }
                                }
                            }
                        }
                    }
                }
                div { class: "dialog-actions",
                    button { class: "text-btn", "data-whats-new-close": "1", onclick: close,
                        if after_update { {tr(lang, "whats_new_dialog.got_it")} } else { {tr(lang, "common.close")} }
                    }
                }
            }
        }
    }
}

/// The battery log, day by day (see `battery.rs`): how long GlideSend was on screen and off it,
/// how long it stayed ready to receive off screen, the CPU time it used, how long it kept the
/// phone awake for transfers, and how often it looked for devices. Copy puts the log on the
/// clipboard hour by hour, to paste into a chat and send.
#[component]
fn BatteryDialog(mut app_state: Signal<AppState>) -> Element {
    let st = app_state.read();
    if !st.battery_open {
        return rsx! {};
    }
    let lang = st.lang;
    let dir = st.config_dir.clone();
    drop(st);
    let today = local_day(crate::state::unix_now());
    let days: Vec<(String, crate::battery::Totals)> =
        crate::battery::days(&dir, |t| local_day(t).map(|d| d.number))
            .into_iter()
            .take(7)
            .filter_map(|(t, totals)| Some((day_label(local_day(t)?, today?, lang), totals)))
            .collect();
    let close = move |_| app_state.write().battery_open = false;
    let copy = move |_| {
        let dir = app_state.peek().config_dir.clone();
        let copied = crate::platform::copy_any_text(&crate::battery::hourly_text(&dir));
        let mut st = app_state.write();
        st.status_banner = Some(if copied {
            tr(lang, "common.copied").to_string()
        } else {
            tr(lang, "common.copying_is_not_available_here_select").to_string()
        });
    };
    rsx! {
        div { class: "scrim", "data-back": "2", onclick: close,
            div { class: "dialog battery-log", role: "dialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "whats-new-head",
                    span { class: "dialog-title", {tr(lang, "common.battery_log")} }
                    span { class: "file-size",
                        {tr(lang, "battery_dialog.what_glidesend_did_each_day_to")}
                    }
                }
                div { class: "battery-days",
                    if days.is_empty() {
                        div { class: "body-small muted",
                            {tr(lang, "battery_dialog.nothing_yet_the_log_fills_in")}
                        }
                    }
                    for (label, t) in days {
                        div { key: "{label}", class: "battery-day",
                            div { class: "battery-day-head", "{label}" }
                            div { class: "battery-grid",
                                span { {tr(lang, "battery_dialog.on_screen")} }
                                span { {span_text(t.front, lang)} }
                                span { {tr(lang, "battery_dialog.off_screen")} }
                                span { {span_text(t.back, lang)} }
                                span { {tr(lang, "battery_dialog.ready_to_receive_off_screen")} }
                                span { {span_text(t.ready, lang)} }
                                span { {tr(lang, "battery_dialog.cpu_time")} }
                                span { {span_text(t.cpu_ms.div_ceil(1000), lang)} }
                                if cfg!(target_os = "android") {
                                    span { {tr(lang, "battery_dialog.kept_awake_for_transfers")} }
                                    span { {span_text(t.wake_ms.div_ceil(1000), lang)} }
                                }
                                span { {tr(lang, "battery_dialog.presence_checks")} }
                                span { "{t.probes}" }
                                span { {tr(lang, "battery_dialog.network_scans")} }
                                span { "{t.scans}" }
                                span { {tr(lang, "battery_dialog.app_starts")} }
                                span { "{t.starts}" }
                            }
                        }
                    }
                }
                div { class: "body-small muted",
                    {tr(lang, "battery_dialog.copy_the_log_then_paste_it")}
                }
                div { class: "dialog-actions",
                    button { class: "text-btn", "data-battery-copy": "1", onclick: copy, {tr(lang, "battery_dialog.copy_log")} }
                    button { class: "text-btn", "data-battery-close": "1", onclick: close, {tr(lang, "common.close")} }
                }
            }
        }
    }
}

/// One stop of the walkthrough: the element marked `data-tour="<target>"` and what it does.
struct TourStop {
    target: &'static str,
    title: &'static str,
    text: &'static str,
}

/// The walkthrough's stops, in the order of the main screen. A stop whose element this device
/// does not show (the Apps tile on a computer, a device row while there is none) is left out.
const TOUR: [TourStop; 19] = [
    TourStop { target: "me", title: "tour.this_is_you", text: "tour.the_name_others_see_tap_it" },
    TourStop { target: "receive", title: "device_list.receive", text: "tour.turn_it_on_when_you_want" },
    TourStop { target: "info", title: "tour.this_device", text: "tour.its_name_address_and_port_for" },
    TourStop { target: "quick-save", title: "common.quick_save", text: "tour.off_asks_before_each_transfer" },
    TourStop { target: "send-files", title: "device_list.file", text: "tour.pick_files_to_send" },
    TourStop {
        target: "send-media",
        title: "device_list.media",
        text: "tour.pick_from_your_photos_and_videos",
    },
    TourStop { target: "send-paste", title: "common.paste", text: "tour.send_what_you_copied" },
    TourStop { target: "send-text", title: "common.text", text: "tour.type_a_message_or_paste_a" },
    TourStop { target: "send-folder", title: "common.folder", text: "tour.a_whole_folder_with_the_folders" },
    TourStop { target: "send-apps", title: "device_list.app", text: "tour.send_an_app_installed_on_this" },
    TourStop {
        target: "share-app",
        title: "common.send_glidesend",
        text: "tour.give_glidesend_to_a_phone_nearby",
    },
    TourStop { target: "scan", title: "device_list.scan", text: "tour.look_for_devices_on_the_network" },
    TourStop {
        target: "address",
        title: "device_list.manual_sending",
        text: "tour.reach_a_device_by_its_address",
    },
    TourStop { target: "fast-mode", title: "common.fast_mode", text: "tour.a_direct_wi_fi_link_between" },
    TourStop { target: "scan-code", title: "common.scan_code", text: "tour.join_the_fast_mode_of_another" },
    TourStop { target: "favorites", title: "common.favorites", text: "tour.the_devices_you_marked_with_a" },
    TourStop { target: "send-menu", title: "device_list.send_mode", text: "tour.one_device_at_a_time_or" },
    TourStop {
        target: "filters",
        title: "tour.all_online_favorites",
        text: "tour.show_every_device_the_ones_online",
    },
    TourStop { target: "device-row", title: "tour.a_device", text: "tour.tap_it_to_open_its_chat" },
];

/// The settings tab, the walkthrough's last stop.
const TOUR_LAST: TourStop = TourStop {
    target: "settings",
    title: "tour.settings",
    text: "tour.your_name_colors_language_where_files",
};

/// Where an element of the walkthrough is in the window, and the window's size, in CSS pixels.
#[derive(Clone, Copy, PartialEq, Debug, serde::Deserialize)]
struct TourSpot {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    vw: f64,
    vh: f64,
}

/// The stops this device shows (indexes into [`TOUR`], then [`TOUR_LAST`] as `TOUR.len()`).
async fn tour_stops_here() -> Vec<usize> {
    let targets: Vec<&str> = TOUR.iter().chain([&TOUR_LAST]).map(|s| s.target).collect();
    let script = format!(
        "const shown = (t) => Array.from(document.querySelectorAll(`[data-tour=\"${{t}}\"]`))
            .some((e) => {{ const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0; }});
        return {}.map((t, i) => shown(t) ? i : -1).filter((i) => i >= 0);",
        serde_json::to_string(&targets).unwrap_or_default()
    );
    document::eval(&script).join::<Vec<usize>>().await.unwrap_or_default()
}

/// Brings the element of `target` into view and measures it.
async fn tour_measure(target: &str) -> Option<TourSpot> {
    let script = format!(
        "const e = Array.from(document.querySelectorAll('[data-tour=\"{target}\"]'))
            .find((e) => {{ const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0; }});
        if (!e) return null;
        e.scrollIntoView({{ block: 'nearest', inline: 'nearest' }});
        const r = e.getBoundingClientRect();
        return {{ x: r.left, y: r.top, w: r.width, h: r.height, vw: window.innerWidth, vh: window.innerHeight }};"
    );
    document::eval(&script).join::<Option<TourSpot>>().await.ok().flatten()
}

/// Ends the walkthrough; the first start does not show it again.
fn end_tour(mut app_state: Signal<AppState>) {
    let mut st = app_state.write();
    st.tour = None;
    save_pref(&st.config_dir, "tour_seen", "1");
    tracing::info!("walkthrough closed");
}

/// The walkthrough: the screen dimmed around one element of the main screen at a time, a card
/// saying what it does, and the spot gliding to the next one (CSS transitions; nothing moves
/// between stops). It waits while a window is open over the device list.
#[component]
fn Tour(mut app_state: Signal<AppState>) -> Element {
    let step = use_memo(move || app_state.read().tour);
    let waiting = use_memo(move || {
        let st = app_state.read();
        st.whats_new.is_some()
            || st.crash_note.is_some()
            || st.diag_open
            || st.battery_open
            || st.pin_for.is_some()
            || st.tab != ActiveTab::Devices
            // On a phone a chat covers the device list.
            || st.open_chat.is_some()
            // A request to receive comes first.
            || st
                .transfers
                .iter()
                .any(|t| t.direction == TransferDirection::Receiving && t.status == TransferStatus::Asking)
    });
    let mut stops = use_signal(Vec::<usize>::new);
    let mut spot = use_signal(|| None::<(usize, TourSpot)>);
    let mut resized = use_signal(|| 0u32);
    let lang = app_state.peek().lang;
    use_effect(move || {
        let (Some(at), false) = (step(), waiting()) else {
            spot.set(None);
            return;
        };
        let _ = resized();
        spawn(async move {
            // The stops are found once, as the walkthrough starts; a computer has fewer.
            if at == 0 || stops.peek().is_empty() {
                stops.set(tour_stops_here().await);
            }
            let here = stops.peek().clone();
            let Some(&stop) = here.get(at) else {
                if !here.is_empty() {
                    end_tour(app_state);
                }
                return;
            };
            let target = TOUR.get(stop).unwrap_or(&TOUR_LAST).target;
            match tour_measure(target).await {
                Some(found) => spot.set(Some((stop, found))),
                // Gone meanwhile (a device left the list): on to the next.
                None => app_state.write().tour = Some(at + 1),
            }
        });
    });
    let (Some(at), false, Some((stop, s))) = (step(), waiting(), spot()) else {
        return rsx! {};
    };
    let count = stops.read().len();
    let info = TOUR.get(stop).unwrap_or(&TOUR_LAST);
    let last = at + 1 >= count;
    const PAD: f64 = 6.0;
    const GAP: f64 = 14.0;
    let (x, y, w, h) = (s.x - PAD, s.y - PAD, s.w + 2.0 * PAD, s.h + 2.0 * PAD);
    // The card goes under the spot when the lower part of the window has room, else over it;
    // always inside the window.
    let card_w = (s.vw - 32.0).min(340.0);
    let card_x = (x + w / 2.0 - card_w / 2.0).clamp(16.0, (s.vw - card_w - 16.0).max(16.0));
    let under = y + h / 2.0 < s.vh * 0.55;
    let (card_y, lift) = if under { (y + h + GAP, "0%") } else { (y - GAP, "-100%") };
    let next = move |_| {
        if last {
            end_tour(app_state);
        } else {
            app_state.write().tour = Some(at + 1);
        }
    };
    let back = move |_| app_state.write().tour = Some(at.saturating_sub(1));
    rsx! {
        div {
            class: "tour",
            onresize: move |_| resized += 1,
            div {
                class: "tour-spot",
                style: "left: {x}px; top: {y}px; width: {w}px; height: {h}px;",
            }
            div {
                class: "tour-card",
                role: "dialog",
                style: "left: {card_x}px; top: {card_y}px; width: {card_w}px; transform: translateY({lift});",
                div { class: "tour-count",
                    {lang.format("tour.step_of_count", &[("step", (at + 1).to_string()), ("count", count.to_string())])}
                }
                div { class: "tour-title", {tr(lang, info.title)} }
                div { class: "tour-text", {tr(lang, info.text)} }
                div { class: "tour-actions",
                    button {
                        class: "text-btn",
                        "data-back": "3",
                        "data-tour-skip": "1",
                        onclick: move |_| end_tour(app_state),
                        {tr(lang, "tour.skip")}
                    }
                    span { class: "grow" }
                    if at > 0 {
                        button { class: "text-btn", onclick: back, {tr(lang, "tour.back")} }
                    }
                    button { class: "tour-next", "data-tour-next": "1", onclick: next,
                        if last {
                            {tr(lang, "tour.done")}
                        } else {
                            {tr(lang, "tour.next")}
                        }
                    }
                }
            }
        }
    }
}

/// Root-scoped, so a tab switch never cancels a check. No background service or wake lock.
pub(crate) async fn scheduled_updates(app_state: Signal<AppState>) {
    use crate::update::{self, SCHEDULE_CHANGED};
    let offered = update::offered();
    if !offered {
        return;
    }
    let dir = app_state.peek().config_dir.clone();
    let initial = app_state.peek().update_schedule;
    if initial.on_launch(&dir, offered) {
        check_for_update(app_state, true);
    }
    loop {
        let schedule = app_state.peek().update_schedule;
        let last = crate::platform::load_pref(&dir, update::LAST_CHECK).and_then(|v| v.parse().ok());
        let Some(delay) = schedule.next_check(last, update::now()) else {
            SCHEDULE_CHANGED.notified().await;
            continue;
        };
        if delay.is_zero() && update::can_check(app_state.peek().update.as_ref()) {
            check_for_update(app_state, true);
        }
        // A busy or offline session must not turn a due check into a tight retry loop.
        let wait =
            if delay.is_zero() { Duration::from_secs(3600) } else { delay.min(Duration::from_secs(3600)) };
        tokio::select! {
            _ = tokio::time::sleep(wait) => {},
            _ = SCHEDULE_CHANGED.notified() => {},
        }
    }
}

fn check_for_update(mut app_state: Signal<AppState>, automatic: bool) {
    use crate::update::{self, View};
    if !update::offered() || !update::can_check(app_state.peek().update.as_ref()) {
        return;
    }
    let dir = app_state.peek().config_dir.clone();
    save_pref(&dir, update::LAST_CHECK, &update::now().to_string());
    let previous = app_state.write().update.replace(View::Checking);
    crate::actions::spawn_detached(async move {
        let view = match update::check().await {
            Ok(None) => Some(View::UpToDate),
            Ok(Some(release)) => Some(View::Available(release)),
            Err(_) if automatic => previous,
            Err(failure) => Some(View::Failed(failure)),
        };
        app_state.write().update = view;
    });
}

/// Whether this copy can put `release` in place by itself; else its page is offered.
fn can_update_to(release: &crate::update::Release) -> bool {
    release.file.as_ref().is_some_and(|f| f.sha256.is_some())
        && crate::update::this_install() != crate::update::Install::Unknown
}

/// Downloads live under the app root. Only the explicit Cancel action stops one.
fn start_update(mut app_state: Signal<AppState>, release: crate::update::Release) {
    use crate::update::{self, View};
    let Some(file) = release.file.clone() else {
        return;
    };
    if !update::offered()
        || !matches!(app_state.peek().update.as_ref(), Some(View::Available(r)) if r == &release)
    {
        return;
    }
    let (cancel, stopped) = tokio::sync::oneshot::channel();
    let dir = {
        let mut st = app_state.write();
        st.update_cancel = Some(cancel);
        st.update = Some(View::Downloading { release: release.clone(), got: 0 });
        st.config_dir.join(update::UPDATES_DIR)
    };
    crate::actions::spawn_detached(async move {
        let mut shown = 0;
        let mut last = Instant::now();
        let result = tokio::select! {
            biased;
            _ = stopped => None,
            result = update::download(&file, &dir, |got| {
                let share = update::percent(got, file.size);
                if share > shown || last.elapsed() >= Duration::from_millis(400) {
                    shown = share;
                    last = Instant::now();
                    if let Some(View::Downloading { got: bytes, .. }) = app_state.write().update.as_mut() {
                        *bytes = got;
                    }
                }
                true
            }) => Some(result),
        };
        if !matches!(result, Some(Ok(_))) {
            let _ = tokio::fs::remove_file(dir.join(format!("{}.part", file.name))).await;
        }
        let mut st = app_state.write();
        st.update_cancel = None;
        st.update = Some(update::after_download(release, result));
    });
}

/// Only an explicit Install action may restart the app or open the system installer.
fn install_update(mut app_state: Signal<AppState>, release: crate::update::Release, path: PathBuf) {
    use crate::update::{Done, Failure, View};
    if !crate::update::offered()
        || !matches!(app_state.peek().update.as_ref(), Some(View::Ready { file, .. }) if file == &path)
    {
        return;
    }
    app_state.write().update = Some(View::Installing(release.clone()));
    crate::actions::spawn_detached(async move {
        let install = crate::update::this_install();
        let file = path.clone();
        // It runs programs (tar, hdiutil, codesign): not on the thread that draws.
        let expected = release.file.clone();
        let done = tokio::task::spawn_blocking(move || {
            crate::update::verify_download(&file, expected.as_ref().ok_or(Failure::Damaged)?)?;
            crate::update::install(&install, &file)
        })
        .await
        .unwrap_or_else(|_| Err(Failure::Other("stopped".into())));
        let view = match done {
            Ok(Done::Restarting) => {
                tracing::info!("update: quitting for GlideSend {}", release.version);
                tokio::time::sleep(Duration::from_millis(300)).await;
                std::process::exit(0);
            }
            Ok(Done::Handed) => View::Handed(release),
            Ok(Done::NeedsPermission) => View::Ready { release, file: path, needs_permission: true },
            Err(failure) => View::Failed(failure),
        };
        app_state.write().update = Some(view);
    });
}

fn schedule_label(schedule: crate::update::Schedule, lang: UiLang) -> String {
    use crate::update::Schedule::*;
    match schedule {
        Off => tr(lang, "settings_tab.off").to_owned(),
        Daily => tr(lang, "updates.daily").to_owned(),
        Weekly => tr(lang, "updates.weekly").to_owned(),
        EachLaunch => tr(lang, "updates.on_launch").to_owned(),
        ThirdLaunch | FourthLaunch => lang.format(
            "updates.every_n_launches",
            &[("count", if schedule == ThirdLaunch { "3" } else { "4" }.to_owned())],
        ),
    }
}

/// A persistent, nonmodal update section on every supported direct installation.
#[component]
fn UpdatePanel(mut app_state: Signal<AppState>) -> Element {
    use crate::update::{self, Failure, View};
    let (lang, schedule, view) = {
        let st = app_state.read();
        (st.lang, st.update_schedule, st.update.clone())
    };
    let check = move |_| check_for_update(app_state, false);
    let page = match &view {
        Some(View::Available(release)) => release.page.clone(),
        _ => update::RELEASE_PAGE.to_string(),
    };
    let open_page = move |_| {
        crate::platform::open_link(&page);
    };
    let version = |r: &crate::update::Release| r.version.clone();
    let text = match view.as_ref() {
        None if schedule != update::Schedule::Off => String::new(),
        None => tr(lang, "settings_tab.asks_github_for_a_newer_version").to_string(),
        Some(view) => match view {
            View::Checking => tr(lang, "update_dialog.asking_github_for_the_latest").to_string(),
            View::UpToDate => lang.format(
                "update_dialog.glidesend_version_is_the_newest",
                &[("version", APP_VERSION.to_string())],
            ),
            View::Available(r) if can_update_to(r) => lang.format(
                "update_dialog.glidesend_version_is_available",
                &[("version", version(r)), ("current", APP_VERSION.to_string())],
            ),
            View::Available(r) => lang.format(
                "update_dialog.glidesend_version_is_on_the_download",
                &[("version", version(r)), ("current", APP_VERSION.to_string())],
            ),
            View::Downloading { release, got } => {
                let per_cent = update::percent(*got, release.file.as_ref().map_or(0, |f| f.size));
                lang.format("update_dialog.downloading_percent", &[("percent", per_cent.to_string())])
            }
            View::Ready { release, needs_permission: false, .. } => format!(
                "✓ GlideSend {} · {}",
                release.version,
                format_size(release.file.as_ref().map_or(0, |f| f.size))
            ),
            View::Ready { .. } => tr(lang, "update_dialog.allow_glidesend_to_install_apps").to_string(),
            View::Installing(_) => tr(lang, "update_dialog.putting_the_new_version_in").to_string(),
            View::Handed(_) => tr(lang, "update_dialog.the_system_installer_takes_it").to_string(),
            View::Failed(Failure::NoAnswer) => {
                tr(lang, "update_dialog.github_could_not_be_reached").to_string()
            }
            View::Failed(Failure::Damaged) => {
                tr(lang, "update_dialog.the_download_did_not_match").to_string()
            }
            View::Failed(Failure::Signature) => {
                tr(lang, "update_dialog.the_new_version_is_not_signed").to_string()
            }
            View::Failed(Failure::CannotReplace) => {
                tr(lang, "update_dialog.glidesend_s_folder_cannot_be_changed").to_string()
            }
            View::Failed(Failure::Other(_)) => tr(lang, "update_dialog.the_update_did_not_work").to_string(),
        },
    };
    let progress = match &view {
        Some(View::Downloading { release, got }) => release
            .file
            .as_ref()
            .map(|f| (update::percent(*got, f.size), format_size(*got), format_size(f.size))),
        _ => None,
    };
    let notes =
        match &view {
            Some(
                View::Available(r) | View::Downloading { release: r, .. } | View::Ready { release: r, .. },
            ) if !r.notes.is_empty() => Some(r.notes.clone()),
            _ => None,
        };
    let style = if cfg!(target_os = "android") { "update-card android-update" } else { "update-card" };
    rsx! {
        section { class: "card settings-section {style}", "data-update-panel": "1",
            div { class: "update-heading",
                div { class: "title-medium", {tr(lang, "settings_tab.updates")} }
                span { class: "update-version", dir: "ltr", "GlideSend {APP_VERSION}" }
            }
            div { class: "update-body",
                div { class: "update-detail",
                    if !text.is_empty() {
                        div { class: "update-status", role: "status", "{text}" }
                    }
                    if let Some((percent, got, total)) = progress {
                        div { class: "update-amount", dir: "ltr", "{got} / {total}" }
                        div { class: "progress-bar", role: "progressbar", "aria-label": tr(lang, "settings_tab.updates"),
                            "aria-valuenow": "{percent}", "aria-valuemin": "0", "aria-valuemax": "100",
                            span { class: "progress-bar-fill", style: "width: {percent}%;" }
                        }
                    }
                }
                div { class: "update-actions",
                    match view {
                        None | Some(View::UpToDate | View::Handed(_)) => rsx! {
                            button { class: "update-primary", "data-update": "1", onclick: check, {tr(lang, "settings_tab.check_now")} }
                        },
                        Some(View::Available(release)) if can_update_to(&release) => {
                            let size = format_size(release.file.as_ref().map_or(0, |f| f.size));
                            rsx! {
                                button { class: "update-primary", "data-update-now": "1",
                                    onclick: move |_| start_update(app_state, release.clone()),
                                    {tr(lang, "updates.download")} " · {size}"
                                }
                            }
                        },
                        Some(View::Available(_) | View::Failed(_)) => rsx! {
                            button { class: "text-btn", onclick: open_page, {tr(lang, "update_dialog.download_page")} }
                            button { class: "update-primary", "data-update": "1", onclick: check, {tr(lang, "settings_tab.check_now")} }
                        },
                        Some(View::Downloading { .. }) => rsx! {
                            button { class: "text-btn", "data-update-cancel": "1", onclick: move |_| {
                                if let Some(cancel) = app_state.write().update_cancel.take() { let _ = cancel.send(()); }
                            }, {tr(lang, "common.cancel")} }
                        },
                        Some(View::Ready {release, file, ..}) => rsx! {
                            button { class: "update-primary", "data-update-install": "1",
                                onclick: move |_| install_update(app_state, release.clone(), file.clone()),
                                {tr(lang, "update_dialog.install")}
                            }
                        },
                        Some(View::Installing(_) | View::Checking) => rsx! {},
                    }
                }
            }
            if let Some(notes) = notes {
                details { class: "update-changes",
                    summary { {tr(lang, "common.whats_new")} }
                    div { class: "update-notes", dir: "auto", "{notes}" }
                }
            }
            label { class: "update-schedule",
                span { {tr(lang, "updates.automatic")} }
                select { class: "dropdown", "data-update-schedule": "1", value: schedule.key(),
                    onchange: move |event| {
                        let chosen = update::Schedule::parse(&event.value());
                        let mut st = app_state.write();
                        if st.update_schedule != chosen {
                            st.update_schedule = chosen;
                            chosen.save(&st.config_dir);
                        }
                    },
                    for choice in update::Schedule::ALL {
                        option { value: choice.key(), selected: choice == schedule, {schedule_label(choice, lang)} }
                    }
                }
            }
        }
    }
}

/// Offered once after a run that ended in a crash: what happened is in the log, which can be
/// opened (and shared from there) or left for later.
#[component]
fn CrashDialog(mut app_state: Signal<AppState>) -> Element {
    let st = app_state.read();
    if st.crash_note.is_none() || st.diag_open {
        return rsx! {};
    }
    let lang = st.lang;
    drop(st);
    let close = move |_| app_state.write().crash_note = None;
    let show = move |_| {
        let mut st = app_state.write();
        st.crash_note = None;
        st.diag_open = true;
    };
    rsx! {
        div { class: "scrim", "data-back": "2", onclick: close,
            div { class: "dialog", role: "dialog", "data-crash": "1", onclick: move |ev| ev.stop_propagation(),
                div { class: "dialog-title", {tr(lang, "crash_dialog.glidesend_closed_unexpectedly")} }
                div { class: "muted", {tr(lang, "crash_dialog.the_last_time_it_ran")} }
                div { class: "dialog-actions",
                    span { class: "grow" }
                    button { class: "text-btn", onclick: close, {tr(lang, "common.close")} }
                    button { class: "text-btn", onclick: show, {tr(lang, "crash_dialog.show_the_log")} }
                }
            }
        }
    }
}

/// The diagnostic log (see `diag.rs`), its latest lines last, following new ones while open.
/// Share hands the whole log to another app in one tap (Android's share sheet; a desktop saves
/// it and shows it in the file manager instead, to attach from there); Save puts a copy in the
/// Downloads folder; Copy puts it on the clipboard; Clear empties it.
#[component]
fn DiagDialog(mut app_state: Signal<AppState>) -> Element {
    let st = app_state.read();
    let open = st.diag_open;
    let lang = st.lang;
    let dir = st.config_dir.clone();
    let downloads = st.default_destination.clone();
    drop(st);
    // The lines written so far: the view reads the log again when that changes.
    let mut seen = use_signal(crate::diag::written);
    use_future(move || async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if app_state.peek().diag_open && *seen.peek() != crate::diag::written() {
                seen.set(crate::diag::written());
            }
        }
    });
    if !open {
        return rsx! {};
    }
    let _ = seen();
    const SHOWN: usize = 400;
    let lines = crate::diag::tail(&dir, SHOWN);
    let close = move |_| app_state.write().diag_open = false;
    let mut say = move |text: String| app_state.write().status_banner = Some(text);
    let save_dir = downloads.clone();
    let save = move |_| {
        let dir = app_state.peek().config_dir.clone();
        match crate::diag::save_copy(&dir, &save_dir) {
            Ok(path) => {
                tracing::info!("log saved to {}", path.display());
                let place = short_place(path.parent().unwrap_or(&save_dir), dirs::home_dir().as_deref());
                say(lang.format(tr(lang, "diag_dialog.saved_in_place"), &[("place", place)]));
            }
            Err(err) => {
                tracing::warn!("log not saved: {err}");
                say(tr(lang, "diag_dialog.the_log_could_not_be_saved").to_string());
            }
        }
    };
    let share = move |_| {
        let dir = app_state.peek().config_dir.clone();
        let title = tr(lang, "diag_dialog.send_the_log");
        if cfg!(target_os = "android") {
            match crate::diag::copy_for_sharing(&dir) {
                Ok(path) => {
                    tracing::info!("log handed to the share sheet");
                    crate::platform::share_log(&path, title);
                }
                Err(err) => {
                    tracing::warn!("log not shared: {err}");
                    say(tr(lang, "diag_dialog.the_log_could_not_be_prepared").to_string());
                }
            }
            return;
        }
        // A desktop: saved in Downloads and shown there, ready to attach or drag into a chat.
        match crate::diag::save_copy(&dir, &downloads) {
            Ok(path) => {
                tracing::info!("log saved to {} to share", path.display());
                let _ = crate::platform::open_saved_location(&[path], title, "");
            }
            Err(err) => {
                tracing::warn!("log not saved: {err}");
                say(tr(lang, "diag_dialog.the_log_could_not_be_saved").to_string());
            }
        }
    };
    let copy = move |_| {
        let dir = app_state.peek().config_dir.clone();
        let copied = crate::platform::copy_any_text(&crate::diag::full_text(&dir));
        say(if copied {
            tr(lang, "common.copied").to_string()
        } else {
            tr(lang, "diag_dialog.copying_is_not_available_here_save").to_string()
        });
    };
    let clear = move |_| {
        let dir = app_state.peek().config_dir.clone();
        crate::diag::clear(&dir);
        tracing::info!("log cleared");
        seen.set(crate::diag::written());
    };
    rsx! {
        div { class: "scrim", "data-back": "2", onclick: close,
            div { class: "dialog diag-log", role: "dialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "whats-new-head",
                    span { class: "dialog-title", {tr(lang, "common.log")} }
                    span { class: "file-size",
                        {tr(lang, "diag_dialog.it_stays_on_this_device_until")}
                    }
                }
                // Newest at the bottom, and the view starts there.
                div { class: "diag-lines", dir: "ltr",
                    div {
                        if lines.is_empty() {
                            div { class: "body-small muted", {tr(lang, "diag_dialog.the_log_is_empty")} }
                        }
                        for (i , line) in lines.iter().enumerate() {
                            div { key: "{i}", class: "diag-line", "{line}" }
                        }
                    }
                }
                div { class: "dialog-actions diag-actions",
                    button { class: "text-btn", "data-diag-clear": "1", onclick: clear, {tr(lang, "diag_dialog.clear")} }
                    button { class: "text-btn", "data-diag-copy": "1", onclick: copy, {tr(lang, "diag_dialog.copy")} }
                    button { class: "text-btn", "data-diag-save": "1", onclick: save, {tr(lang, "diag_dialog.save_to_downloads")} }
                    button { class: "elevated-btn primary", "data-diag-share": "1", onclick: share, {tr(lang, "diag_dialog.share")} }
                    button { class: "text-btn", "data-diag-close": "1", onclick: close, {tr(lang, "common.close")} }
                }
            }
        }
    }
}

/// A stretch of time, short: "45 s", "12 min", "3 h 05 min".
fn span_text(secs: u64, lang: UiLang) -> String {
    let (h, m, s) = (secs / 3600, secs % 3600 / 60, secs % 60);
    match (h, m) {
        (0, 0) => lang.format("span_text.s_s", &[("s", s.to_string())]),
        (0, _) => lang.format("span_text.m_min", &[("m", m.to_string())]),
        _ => lang.format("span_text.h_h_m_min", &[("h", h.to_string()), ("m", format!("{m:02}"))]),
    }
}

/// Forwarding a message: the devices on the network now, but the one it is with. A tap sends it
/// there and opens that chat, where it shows as any send does.
/// A tick box in a dialog: `text`, with `sub` under it in smaller type.
#[component]
fn CheckRow(mut on: Signal<bool>, text: String, sub: String) -> Element {
    let ticked = on();
    rsx! {
        button {
            class: "check-row",
            role: "checkbox",
            "aria-checked": if ticked { "true" } else { "false" },
            "data-check": "",
            onclick: move |_| on.set(!ticked),
            span { class: if ticked { "check-box on" } else { "check-box" },
                if ticked {
                    Icon { name: Ic::Check, size: 18 }
                }
            }
            span { class: "check-text",
                span { "{text}" }
                span { class: "check-sub", dir: "auto", "{sub}" }
            }
        }
    }
}

/// The tick box that also deletes what was received, from this device: its words, and the
/// line under them. `files` names the files of one message; `None` is a whole chat's.
fn discard_words(files: Option<&str>, count: usize, bytes: u64, lang: UiLang) -> (String, String) {
    use crate::trash::{Bin, BIN};
    let size = format_size(bytes);
    let text = match (files, BIN) {
        (Some(files), Bin::Trash) => {
            lang.format("discard_words.also_move_its_files_to_the", &[("files", files.to_string())])
        }
        (Some(files), Bin::Recycle) => {
            lang.format("discard_words.also_move_its_files_to_the_2", &[("files", files.to_string())])
        }
        (Some(files), Bin::None) => {
            lang.format("discard_words.also_delete_its_files_from_this", &[("files", files.to_string())])
        }
        (None, Bin::Trash) => lang.t("discard_words.also_move_the_files_you_received").to_owned(),
        (None, Bin::Recycle) => lang.t("discard_words.also_move_the_files_you_received_2").to_owned(),
        (None, Bin::None) => lang.t("discard_words.also_delete_the_files_you_received").to_owned(),
    };
    let mut sub = match BIN {
        Bin::Trash => lang.format("discard_words.size_you_can_put_them_back", &[("size", size)]),
        Bin::Recycle => lang.format("discard_words.size_you_can_put_them_back_2", &[("size", size)]),
        Bin::None => lang.format("discard_words.size_they_cant_be_brought_back", &[("size", size)]),
    };
    if files.is_none() {
        let files = lang.plural("common.n_files", count as u64, &[]);
        sub = format!("{files} · {sub}");
    }
    (text, sub)
}

/// Asks before deleting a message from its chat. One that received files offers to delete
/// them from this device too (to the Trash where there is one); off until ticked. One that sent
/// files never touches them: they are the user's own originals.
#[component]
fn DeleteMessageDialog(
    app_state: Signal<AppState>,
    id: u64,
    lang: UiLang,
    mut open: Signal<bool>,
) -> Element {
    let with_files = use_signal(|| false);
    let st = app_state.read();
    let Some(t) = st.transfer(id) else {
        return rsx! {};
    };
    let sent_files = t.direction == TransferDirection::Sending && !t.is_text();
    let (received, bytes) = AppState::received_files([t]);
    drop(st);
    let count = received.len();
    let files = lang.plural("delete_message_dialog.its_files", count as u64, &[]);
    let (text, sub) = discard_words(Some(&files), count, bytes, lang);
    rsx! {
        div { class: "scrim", "data-back": "2", onclick: move |_| open.set(false),
            div { class: "dialog", role: "alertdialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "dialog-title", {tr(lang, "delete_message_dialog.delete_this_message")} }
                div { class: "muted",
                    if sent_files {
                        {tr(lang, "delete_message_dialog.it_goes_from_this_chat_only")}
                    } else {
                        {tr(lang, "delete_message_dialog.it_goes_from_this_chat")}
                    }
                }
                if count > 0 {
                    CheckRow { on: with_files, text, sub }
                }
                div { class: "dialog-actions",
                    button { class: "text-btn", onclick: move |_| open.set(false), {tr(lang, "common.cancel")} }
                    button {
                        class: "text-btn danger",
                        "data-confirm-delete": "",
                        onclick: move |_| {
                            open.set(false);
                            crate::actions::delete_message(app_state, id, with_files());
                        },
                        {tr(lang, "common.delete")}
                    }
                }
            }
        }
    }
}

#[component]
fn ForwardDialog(app_state: Signal<AppState>, id: u64, lang: UiLang, mut open: Signal<bool>) -> Element {
    let st = app_state.read();
    let Some(t) = st.transfer(id) else {
        return rsx! {};
    };
    let what = if t.is_text() {
        lang.plural("forward_dialog.n_texts", t.files.len() as u64, &[])
    } else {
        let files = lang.plural("common.n_files", t.files.len() as u64, &[]);
        format!("{files} · {}", format_size(t.total_bytes()))
    };
    let from = t.peer.clone();
    drop(st);
    rsx! {
        div { class: "scrim", "data-back": "2", onclick: move |_| open.set(false),
            div { class: "dialog forward-dialog", role: "dialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "forward-head",
                    div { class: "forward-head-row",
                        span { class: "dialog-title", {tr(lang, "forward_dialog.forward_to")} }
                        ScanButton { app_state, lang }
                    }
                    span { class: "file-size", "{what}" }
                }
                TargetList {
                    app_state,
                    from: from.clone(),
                    lang,
                    disabled: false,
                    on_pick: move |key: String| {
                        open.set(false);
                        forward(app_state, id, key.clone());
                        open_chat(app_state, key);
                    },
                }
                div { class: "dialog-actions",
                    button { class: "text-btn", onclick: move |_| open.set(false), {tr(lang, "common.cancel")} }
                }
            }
        }
    }
}

/// A device a Forward sheet lists, and how it shows now.
#[derive(Debug, Clone, PartialEq)]
struct TargetRow {
    key: String,
    alias: String,
    kind: Option<DeviceType>,
    /// Came online while the sheet was open: it fades in.
    joined: bool,
    /// Went offline while the sheet was open: it fades out, then leaves the list.
    leaving: bool,
}

/// How long a device that went offline takes to fade out of a Forward sheet (`target-out` in
/// main.css) before it leaves the list.
const TARGET_FADE_MS: u64 = 460;

/// A Forward sheet's rows from the devices online `now`, after the rows `before`. One that
/// came is marked joined (as is one that left and came back); one that left stays where it was,
/// marked leaving, until its fade ends.
fn next_target_rows(before: &[TargetRow], now: Vec<(String, String, Option<DeviceType>)>) -> Vec<TargetRow> {
    let mut rows: Vec<TargetRow> = now
        .into_iter()
        .map(|(key, alias, kind)| {
            let joined = before.iter().find(|r| r.key == key).is_none_or(|r| r.joined || r.leaving);
            TargetRow { key, alias, kind, joined, leaving: false }
        })
        .collect();
    for (at, row) in before.iter().enumerate() {
        if !rows.iter().any(|r| r.key == row.key) {
            rows.insert(at.min(rows.len()), TargetRow { leaving: true, ..row.clone() });
        }
    }
    rows
}

/// The devices online now that a Forward sheet sends to, the chat's own (`from`) first. While
/// the sheet is open, one that goes offline fades out and one that comes online fades in.
#[component]
fn TargetList(
    app_state: Signal<AppState>,
    from: String,
    lang: UiLang,
    disabled: bool,
    on_pick: EventHandler<String>,
) -> Element {
    // Those online when the sheet opened are simply there.
    let mut rows = use_signal({
        let from = from.clone();
        move || {
            let now = app_state.peek().forward_targets(&from);
            next_target_rows(&[], now)
                .into_iter()
                .map(|r| TargetRow { joined: false, ..r })
                .collect::<Vec<_>>()
        }
    });
    use_effect({
        let from = from.clone();
        move || {
            let now = app_state.read().forward_targets(&from);
            let before = rows.peek().clone();
            let next = next_target_rows(&before, now);
            if next == before {
                return;
            }
            for row in
                next.iter().filter(|r| r.leaving && !before.iter().any(|b| b.key == r.key && b.leaving))
            {
                let key = row.key.clone();
                spawn(async move {
                    tokio::time::sleep(Duration::from_millis(TARGET_FADE_MS)).await;
                    rows.with_mut(|list| list.retain(|r| !(r.key == key && r.leaving)));
                });
            }
            rows.set(next);
        }
    });
    let list = rows.read().clone();
    rsx! {
        if list.is_empty() {
            div { class: "body-small muted targets-empty", {tr(lang, "forward_dialog.no_device_online_now")} }
        } else {
            div { class: "forward-list targets",
                for row in list {
                    button {
                        key: "{row.key}",
                        class: if row.leaving {
                            "forward-target leaving"
                        } else if row.joined {
                            "forward-target joined"
                        } else {
                            "forward-target"
                        },
                        "data-forward-to": "{row.key}",
                        disabled: disabled || row.leaving,
                        onclick: {
                            let key = row.key.clone();
                            move |_| on_pick.call(key.clone())
                        },
                        span { class: "forward-icon",
                            Icon { name: device_icon(row.kind), size: 22 }
                            if !row.leaving {
                                span { class: "online-dot" }
                            }
                        }
                        span { class: "forward-text",
                            span { class: "forward-name", dir: "auto", "{row.alias}" }
                            if row.key == from {
                                span { class: "forward-hint", {tr(lang, "forward_dialog.this_chat")} }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Looks for devices on the network again, beside a Forward sheet's devices: those it finds
/// join the list as they answer. It turns while it looks.
#[component]
fn ScanButton(app_state: Signal<AppState>, lang: UiLang) -> Element {
    let scanning = app_state.read().scanning;
    rsx! {
        button {
            class: if scanning { "icon-btn scan-btn spinning" } else { "icon-btn scan-btn" },
            title: tr(lang, "device_list.scan"),
            "aria-label": tr(lang, "device_list.scan"),
            "data-scan": "1",
            onclick: move |_| {
                if !app_state.peek().scanning {
                    start_network_scan(app_state);
                }
            },
            Icon { name: Ic::Sync, size: 20 }
        }
    }
}

/// One part of the picked messages as a sheet lists it: what it is, and what becomes of it.
#[derive(Debug, Clone, PartialEq)]
struct PartLine {
    icon: Ic,
    name: String,
    /// It goes (Forward), or can be deleted (Delete).
    ok: bool,
    /// ✓ or ⚠ before the state, once it is known.
    mark: Option<Ic>,
    state: String,
}

/// The folder a received file's transfer saved into, named short ("Download › GlideSend").
fn saved_place(path: &Path, depth: usize, home: Option<&Path>) -> Option<String> {
    path.ancestors().nth(depth + 1).map(|dir| short_place(dir, home))
}

/// What forwarding does with `part`: `here` holds the saved files still on this device (`None`
/// while that is being looked at).
fn forward_line(
    part: &PickedPart,
    here: Option<&HashSet<PathBuf>>,
    home: Option<&Path>,
    lang: UiLang,
) -> PartLine {
    let named = |icon: Ic| (icon, format!("{} · {}", part.name, format_size(part.size)));
    let (icon, name) = match &part.kind {
        PartKind::Text => {
            (Ic::Text, format!("\u{201c}{}\u{201d}", part.name.lines().next().unwrap_or_default()))
        }
        _ => named(icon_for_name(&part.name)),
    };
    let ok =
        |state: String| PartLine { icon, name: name.clone(), ok: true, mark: Some(Ic::CheckCircle), state };
    let left_out = |key: &'static str| PartLine {
        icon,
        name: name.clone(),
        ok: false,
        mark: Some(Ic::Error),
        state: lang.t(key).to_owned(),
    };
    if !part.can_go() {
        return match part.kind {
            PartKind::Sent { held: false } if part.done => left_out("forward_picked.not_held_left_out"),
            _ => left_out("forward_picked.unfinished_left_out"),
        };
    }
    match &part.kind {
        PartKind::Text => ok(lang.t("forward_picked.text").to_owned()),
        PartKind::Kept { origin, depth } => {
            // A file's place is shown where it has a path; an Android item has none to show.
            let mut state = lang.t("forward_picked.on_this_device").to_owned();
            let path = Path::new(origin);
            if path.is_absolute() {
                if let Some(place) = saved_place(path, *depth, home) {
                    state = format!("{state} · {place}");
                }
            }
            match here.map(|here| here.contains(path)) {
                Some(false) => left_out("forward_picked.gone_left_out"),
                Some(true) => ok(state),
                None => PartLine { mark: None, ..ok(state) },
            }
        }
        PartKind::Saved { path, depth, .. } => {
            let mut state = lang.t("forward_picked.on_this_device").to_owned();
            if let Some(place) = saved_place(path, *depth, home) {
                state = format!("{state} · {place}");
            }
            match here.map(|here| here.contains(path)) {
                Some(false) => left_out("forward_picked.gone_left_out"),
                Some(true) => ok(state),
                // Still looking: where it should be, without a mark yet.
                None => PartLine { mark: None, ..ok(state) },
            }
        }
        _ => ok(lang.t("forward_picked.on_this_device").to_owned()),
    }
}

/// Looks, away from the screen's thread, which saved files of `parts` are still on this device;
/// `None` until it knows.
fn use_still_here(app_state: Signal<AppState>, parts: &[PickedPart]) -> Signal<Option<HashSet<PathBuf>>> {
    let mut found = use_signal(|| None);
    let paths: Vec<PathBuf> = parts
        .iter()
        .filter_map(|p| match &p.kind {
            PartKind::Saved { path, .. } => Some(path.clone()),
            PartKind::Kept { origin, .. } => Some(PathBuf::from(origin)),
            _ => None,
        })
        .collect();
    use_hook(move || {
        let folders = app_state.peek().save_folders();
        spawn(async move {
            let here = tokio::task::spawn_blocking(move || crate::actions::still_here(paths, &folders))
                .await
                .unwrap_or_default();
            found.set(Some(here));
        });
    });
    found
}

/// Forwards the messages picked in a chat: each file and text with what becomes of it (on this
/// device, or gone and left out), then the devices to send what goes to.
#[component]
fn ForwardPickedDialog(
    app_state: Signal<AppState>,
    ids: Vec<u64>,
    from: String,
    lang: UiLang,
    mut open: Signal<bool>,
    mut picked: Signal<Option<Vec<u64>>>,
) -> Element {
    // What the messages held when the sheet opened.
    let parts = use_hook(|| app_state.peek().picked_parts(&ids));
    let here = use_still_here(app_state, &parts);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let lines: Vec<PartLine> =
        parts.iter().map(|p| forward_line(p, here.read().as_ref(), home.as_deref(), lang)).collect();
    let total = lines.len();
    let goes = lines.iter().filter(|l| l.ok).count();
    let note = if goes == total {
        None
    } else if goes == 0 {
        Some(tr(lang, "forward_picked.none_can_go").to_owned())
    } else {
        Some(lang.format(
            "forward_picked.some_left_out",
            &[("goes", goes.to_string()), ("total", total.to_string())],
        ))
    };
    rsx! {
        div { class: "scrim", "data-back": "2", onclick: move |_| open.set(false),
            div { class: "dialog forward-dialog picked-sheet", role: "dialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "forward-head",
                    span { class: "dialog-title", {lang.plural("forward_picked.title", ids.len() as u64, &[])} }
                    if let Some(note) = note {
                        span { class: "body-small muted", "{note}" }
                    }
                }
                div { class: "part-list",
                    for (n, line) in lines.into_iter().enumerate() {
                        PartRow { key: "{n}", line }
                    }
                }
                div { class: "part-section",
                    span { {tr(lang, "forward_picked.send_to")} }
                    ScanButton { app_state, lang }
                }
                TargetList {
                    app_state,
                    from: from.clone(),
                    lang,
                    disabled: goes == 0,
                    on_pick: move |key: String| {
                        open.set(false);
                        picked.set(None);
                        crate::actions::forward_many(app_state, &ids, key.clone());
                        open_chat(app_state, key);
                    },
                }
                div { class: "dialog-actions",
                    button { class: "text-btn", onclick: move |_| open.set(false), {tr(lang, "common.cancel")} }
                }
            }
        }
    }
}

/// A part of the picked messages in a sheet, as [`PartLine`] says.
#[component]
fn PartRow(line: PartLine) -> Element {
    let (ok, icon) = (line.ok, line.icon);
    rsx! {
        div { class: if ok { "part-row" } else { "part-row dim" },
            span { class: "part-icon", Icon { name: icon, size: 20 } }
            PartText { line }
        }
    }
}

/// The name and state lines of a part.
#[component]
fn PartText(line: PartLine) -> Element {
    rsx! {
        span { class: "part-text",
            span { class: "part-name", dir: "auto", "{line.name}" }
            span { class: if line.ok { "part-state" } else { "part-state warn" },
                if let Some(mark) = line.mark {
                    Icon { name: mark, size: 14 }
                }
                span { dir: "auto", "{line.state}" }
            }
        }
    }
}

/// Asks before deleting the messages picked in a chat. The files they received are listed, each
/// with its own tick to delete it from this device too, and All; none is ticked until the user
/// ticks it. A file already gone says so. Files sent are never touched: they are the originals.
#[component]
fn DeletePickedDialog(
    app_state: Signal<AppState>,
    ids: Vec<u64>,
    lang: UiLang,
    mut open: Signal<bool>,
    mut picked: Signal<Option<Vec<u64>>>,
) -> Element {
    let parts = use_hook(|| app_state.peek().picked_parts(&ids));
    let here = use_still_here(app_state, &parts);
    let mut ticked = use_signal(HashSet::<PathBuf>::new);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let sent_any = parts.iter().any(|p| matches!(p.kind, PartKind::Sent { .. } | PartKind::Kept { .. }));
    // The received files: where, how deep, their line, and whether they are still here.
    let saved: Vec<(PathBuf, usize, u64, PartLine, bool)> = parts
        .iter()
        .filter_map(|p| {
            let PartKind::Saved { path, depth, .. } = &p.kind else {
                return None;
            };
            let gone = here.read().as_ref().is_some_and(|here| !here.contains(path));
            let state = if gone {
                tr(lang, "delete_picked.gone_nothing_to_delete").to_owned()
            } else {
                saved_place(path, *depth, home.as_deref()).unwrap_or_default()
            };
            let line = PartLine {
                icon: icon_for_name(&p.name),
                name: format!("{} · {}", p.name, format_size(p.size)),
                ok: !gone,
                mark: gone.then_some(Ic::Error),
                state,
            };
            Some((path.clone(), *depth, p.size, line, gone))
        })
        .collect();
    let can_tick: HashSet<PathBuf> = saved.iter().filter(|s| !s.4).map(|s| s.0.clone()).collect();
    let chosen: Vec<(PathBuf, usize)> =
        saved.iter().filter(|s| !s.4 && ticked.read().contains(&s.0)).map(|s| (s.0.clone(), s.1)).collect();
    let chosen_bytes: u64 = saved.iter().filter(|s| !s.4 && ticked.read().contains(&s.0)).map(|s| s.2).sum();
    let all = !can_tick.is_empty() && chosen.len() == can_tick.len();
    let some = !chosen.is_empty() && !all;
    let footer = if chosen.is_empty() {
        tr(lang, "delete_picked.files_stay").to_owned()
    } else {
        discard_words(None, chosen.len(), chosen_bytes, lang).1
    };
    rsx! {
        div { class: "scrim", "data-back": "2", onclick: move |_| open.set(false),
            div { class: "dialog forward-dialog picked-sheet", role: "alertdialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "forward-head",
                    span { class: "dialog-title", {lang.plural("delete_picked.title", ids.len() as u64, &[])} }
                    span { class: "body-small muted",
                        if sent_any {
                            {tr(lang, "delete_picked.they_go_sent_stay")}
                        } else {
                            {tr(lang, "delete_picked.they_go")}
                        }
                    }
                }
                if !saved.is_empty() {
                    div { class: "part-section",
                        span { {tr(lang, "delete_picked.also_from_this_device")} }
                        if !can_tick.is_empty() {
                            button {
                                class: "part-all",
                                role: "checkbox",
                                "aria-checked": if all { "true" } else if some { "mixed" } else { "false" },
                                "data-tick-all": "",
                                onclick: move |_| ticked.set(if all { HashSet::new() } else { can_tick.clone() }),
                                span { {tr(lang, "delete_picked.all")} }
                                TickBox { on: all, some }
                            }
                        }
                    }
                    div { class: "part-list",
                        for (path, _, _, line, gone) in saved {
                            button {
                                key: "{path.display()}",
                                class: if gone { "part-row tick dim" } else { "part-row tick" },
                                role: "checkbox",
                                disabled: gone,
                                "aria-checked": if ticked.read().contains(&path) && !gone { "true" } else { "false" },
                                "data-tick": "",
                                onclick: {
                                    let path = path.clone();
                                    move |_| {
                                        let mut ticked = ticked.write();
                                        if !ticked.remove(&path) {
                                            ticked.insert(path.clone());
                                        }
                                    }
                                },
                                TickBox { on: ticked.read().contains(&path) && !gone, some: false, off: gone }
                                span { class: "part-icon", Icon { name: line.icon, size: 20 } }
                                PartText { line }
                            }
                        }
                    }
                    div { class: "part-foot", dir: "auto", "{footer}" }
                }
                div { class: "dialog-actions",
                    button { class: "text-btn", onclick: move |_| open.set(false), {tr(lang, "common.cancel")} }
                    button {
                        class: "text-btn danger",
                        "data-confirm-delete": "",
                        onclick: move |_| {
                            open.set(false);
                            picked.set(None);
                            crate::actions::delete_messages(app_state, &ids, chosen.clone());
                        },
                        {tr(lang, "common.delete")}
                    }
                }
            }
        }
    }
}

/// A tick box: ticked, partly (some of a list), or off; `off` for one that cannot be ticked.
#[component]
fn TickBox(on: bool, some: bool, #[props(default)] off: bool) -> Element {
    let class = match (on, some, off) {
        (_, _, true) => "check-box none",
        (true, _, _) => "check-box on",
        (_, true, _) => "check-box on some",
        _ => "check-box",
    };
    rsx! {
        span { class, "aria-hidden": "true",
            if on {
                Icon { name: Ic::Check, size: 16 }
            } else if some {
                span { class: "check-dash" }
            }
        }
    }
}

/// Days from 1970-01-01 to a civil date (Howard Hinnant's `days_from_civil`).
fn days_from_civil(year: i32, month: i32, day: i32) -> i64 {
    let y = i64::from(if month <= 2 { year - 1 } else { year });
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// A day divider's words: "Today", "Yesterday", a weekday within the last week, "Fri 5 Dec"
/// this year, else "5 Dec 2025".
fn day_label(day: LocalDay, today: LocalDay, lang: UiLang) -> String {
    const DAYS: [&str; 7] = [
        "date.sunday",
        "date.monday",
        "date.tuesday",
        "date.wednesday",
        "date.thursday",
        "date.friday",
        "date.saturday",
    ];
    const SHORT_DAYS: [&str; 7] = [
        "date.sunday_short",
        "date.monday_short",
        "date.tuesday_short",
        "date.wednesday_short",
        "date.thursday_short",
        "date.friday_short",
        "date.saturday_short",
    ];
    const MONTHS: [&str; 12] = [
        "date.jan", "date.feb", "date.mar", "date.apr", "date.may", "date.jun", "date.jul", "date.aug",
        "date.sep", "date.oct", "date.nov", "date.dec",
    ];
    let weekday = usize::try_from(day.wday).unwrap_or(0) % 7;
    let month = usize::try_from(day.month - 1).unwrap_or(0) % 12;
    let month = tr(lang, MONTHS[month]).to_string();
    match today.number - day.number {
        0 => tr(lang, "day_label.today").to_string(),
        1 => tr(lang, "common.yesterday").to_string(),
        2..=6 => tr(lang, DAYS[weekday]).to_string(),
        _ if day.year == today.year => lang.format(
            "date.this_year",
            &[
                ("weekday", tr(lang, SHORT_DAYS[weekday]).to_string()),
                ("day", day.mday.to_string()),
                ("month", month),
            ],
        ),
        _ => lang.format(
            "date.other_year",
            &[("day", day.mday.to_string()), ("month", month), ("year", day.year.to_string())],
        ),
    }
}

/// At most `n` characters of `text`, with "…" when cut.
fn first_chars(text: &str, n: usize) -> String {
    match text.char_indices().nth(n) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every stop of the walkthrough points at an element the main screen marks for it, once.
    #[test]
    fn every_walkthrough_stop_has_its_element() {
        let source = include_str!("ui.rs");
        for stop in TOUR.iter().chain([&TOUR_LAST]) {
            let marked = if stop.target == "settings" {
                source.matches("{ \"settings\" } else").count()
            } else {
                source.matches(&format!("\"data-tour\": \"{}\",", stop.target)).count()
            };
            assert_eq!(marked, 1, "{}", stop.target);
        }
    }

    /// While a Forward sheet is open, a device that comes online is marked to fade in; one that
    /// goes offline stays where it was, marked to fade out; one that comes back fades in again.
    #[test]
    fn forward_rows_fade_devices_in_and_out_where_they_are() {
        let t = |key: &str| (key.to_string(), key.to_uppercase(), None);
        let shown = |rows: &[TargetRow]| -> Vec<String> {
            rows.iter()
                .map(|r| {
                    format!(
                        "{}{}",
                        r.key,
                        if r.leaving {
                            "-"
                        } else if r.joined {
                            "+"
                        } else {
                            ""
                        }
                    )
                })
                .collect()
        };
        let open: Vec<TargetRow> = next_target_rows(&[], vec![t("mac"), t("phone"), t("tab")])
            .into_iter()
            .map(|r| TargetRow { joined: false, ..r })
            .collect();
        assert_eq!(shown(&open), ["mac", "phone", "tab"]);
        // The phone goes offline: it keeps its place while it fades out.
        let left = next_target_rows(&open, vec![t("mac"), t("tab")]);
        assert_eq!(shown(&left), ["mac", "phone-", "tab"]);
        // A pc comes online meanwhile; the phone fading out keeps the place it had.
        let came = next_target_rows(&left, vec![t("mac"), t("pc"), t("tab")]);
        assert_eq!(shown(&came), ["mac", "phone-", "pc+", "tab"]);
        // Its fade over, the phone is gone; then it comes back and fades in again.
        let gone: Vec<TargetRow> = came.into_iter().filter(|r| !r.leaving).collect();
        let back = next_target_rows(&gone, vec![t("mac"), t("pc"), t("phone"), t("tab")]);
        assert_eq!(shown(&back), ["mac", "pc+", "phone+", "tab"]);
        // Nothing changed: the same rows.
        assert_eq!(next_target_rows(&back, vec![t("mac"), t("pc"), t("phone"), t("tab")]), back);
    }

    /// Devices on the network come first, the latest chat first among them; then the rest.
    /// Reconnect leaves a row a few minutes after the link dropped, and stays in the chat.
    #[test]
    fn a_device_sending_here_comes_first_says_so_and_shows_its_bar() {
        use glidesend_core::model::PROTOCOL_VERSION;
        let device = |alias: &str| PeerDevice {
            alias: alias.into(),
            version: PROTOCOL_VERSION.into(),
            device_model: None,
            device_type: None,
            fingerprint: alias.to_lowercase(),
            ip: IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
            port: DEFAULT_PORT,
            protocol: ProtocolType::Https,
            download: false,
        };
        let me = glidesend_core::RegisterDto {
            alias: "Me".into(),
            version: PROTOCOL_VERSION.into(),
            device_model: None,
            device_type: None,
            fingerprint: "me".into(),
            port: DEFAULT_PORT,
            protocol: ProtocolType::Https,
            download: false,
        };
        let mut st = AppState::new("/cfg".into(), me, Vec::new(), "/dl".into());
        for alias in ["Mac", "Tab", "Phone"] {
            st.remember(device(alias));
        }
        st.favorites.insert("mac".into(), device("Mac"));
        let file = |moved: u64| TransferFile {
            origin: None,
            id: "f".into(),
            name: "a.mp4".into(),
            size: 4 * 1024 * 1024,
            transferred: moved,
            finished: false,
            saved_path: None,
            text: None,
        };
        st.add_transfer(
            TransferDirection::Receiving,
            "tab".into(),
            vec![file(1024 * 1024)],
            TransferStatus::Running,
        );
        st.add_transfer(TransferDirection::Receiving, "phone".into(), vec![file(0)], TransferStatus::Asking);
        let rows = device_rows(&st, Instant::now(), 1_800_000_000);
        let keys: Vec<&str> = rows.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(keys, ["phone", "tab", "mac"], "waiting for an answer, then receiving, then the rest");
        let status = |i: usize| rows[i].status.as_ref().map(|s| (s.text.as_str(), s.tone));
        assert_eq!(status(0), Some(("Waiting for your answer", "ask")));
        assert_eq!(status(1), Some(("Receiving", "moving")));
        assert_eq!(rows[1].progress, Some(25.0));
        let sizes = rows[1].sizes.as_deref().unwrap_or("").replace(['\u{2066}', '\u{2069}'], "");
        assert_eq!(sizes, "1.0 MB / 4.0 MB");
        assert_eq!(status(2), None);
        // Neither is a favorite, but no chip hides what is under way.
        let favorites: Vec<&str> =
            rows.iter().filter(|r| ListFilter::Favorites.shows(r)).map(|r| r.key.as_str()).collect();
        assert_eq!(favorites, ["phone", "tab", "mac"]);
    }

    #[test]
    fn the_list_puts_devices_on_the_network_first_and_lets_reconnect_go() {
        use crate::state::LinkEvent;
        use glidesend_core::model::PROTOCOL_VERSION;
        let device = |alias: &str| PeerDevice {
            alias: alias.into(),
            version: PROTOCOL_VERSION.into(),
            device_model: None,
            device_type: None,
            fingerprint: alias.to_lowercase().replace(' ', "-"),
            ip: IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
            port: DEFAULT_PORT,
            protocol: ProtocolType::Https,
            download: false,
        };
        let me = device("Me");
        let me = glidesend_core::RegisterDto {
            alias: me.alias,
            version: me.version,
            device_model: None,
            device_type: None,
            fingerprint: me.fingerprint,
            port: DEFAULT_PORT,
            protocol: ProtocolType::Https,
            download: false,
        };
        let mut st = AppState::new("/cfg".into(), me, Vec::new(), "/dl".into());
        for alias in ["Old Mac", "Tab", "Phone"] {
            st.remember(device(alias));
        }
        for alias in ["Tab", "Phone"] {
            st.peers.insert(device(alias).fingerprint, device(alias));
        }
        let wall = 1_800_000_000;
        let event = |peer: &str, connected: bool, ago: u64| LinkEvent {
            peer: peer.into(),
            connected,
            hosted: true,
            created: wall - ago,
        };
        // The Mac, off the network, has the latest chat, and comes first: a device on the network
        // keeps its place by its own latest; the tablet's link dropped 4 min ago.
        st.link_events =
            vec![event("tab", false, 4 * 60), event("phone", true, 100), event("old-mac", false, 10)];

        let rows = device_rows(&st, Instant::now(), wall);
        let order: Vec<&str> = rows.iter().map(|r| r.key.as_str()).collect();
        assert_eq!(order, ["old-mac", "phone", "tab"]);
        let reconnect = |key: &str| rows.iter().find(|r| r.key == key).unwrap().reconnect;
        assert_eq!(reconnect("old-mac"), Some(true), "a link that just dropped is offered again");
        assert_eq!(reconnect("tab"), None, "minutes later the list lets it go");
        assert!(st.reconnect_offer("tab").is_some(), "the chat still offers it");

        // A pinned chat comes before the rest, the latest pinned first.
        st.pinned = vec!["old-mac".into(), "tab".into()];
        let order: Vec<String> = device_rows(&st, Instant::now(), wall).into_iter().map(|r| r.key).collect();
        assert_eq!(order, ["old-mac", "tab", "phone"]);
    }

    /// The chips above the list show every device, those on the network, or the favorites.
    #[test]
    fn the_chips_filter_the_list() {
        let row = |key: &str, online: bool, favorite: bool, pinned: Option<usize>, time: u64| DeviceRow {
            key: key.into(),
            alias: key.into(),
            icon: Ic::Mobile,
            online,
            address: None,
            line: String::new(),
            time: Some(time),
            busy: false,
            spoken: None,
            progress: None,
            asking: false,
            status: None,
            sizes: None,
            favorite,
            pinned,
            model: None,
            https: None,
            reconnect: None,
            linked: false,
        };
        let rows = [
            row("phone", true, false, None, 50),
            row("old-pc", false, true, Some(1), 10),
            row("tv", false, false, Some(0), 5),
            row("tab", true, true, None, 90),
        ];
        let shown = |filter: ListFilter| -> Vec<&str> {
            rows.iter().filter(|r| filter.shows(r)).map(|r| r.key.as_str()).collect()
        };
        assert_eq!(shown(ListFilter::Online), ["phone", "tab"]);
        assert_eq!(shown(ListFilter::Favorites), ["old-pc", "tab"]);
        assert_eq!(shown(ListFilter::All).len(), 4);
    }

    /// Back closed the whole app from the scanner and from a chat. Every layer a person closes
    /// must carry its `data-back` rank (see `install_back`), or Back walks past it out of the app.
    #[test]
    fn every_closable_layer_answers_back() {
        for (file, source) in [("ui.rs", include_str!("ui.rs")), ("scanner.rs", include_str!("scanner.rs"))] {
            for (n, line) in source.lines().enumerate() {
                let closes = (line.contains("class: \"scrim\"") || line.contains("class: \"menu-scrim\""))
                    && line.contains("onclick");
                if closes {
                    assert!(
                        line.contains("\"data-back\": \"2\""),
                        "{file}:{}: a dialog Back does not close",
                        n + 1
                    );
                }
            }
        }
        let scanner = include_str!("scanner.rs");
        let close = scanner.find("scan-close\",").expect("the scanner's close button");
        assert!(
            scanner[close..close + 80].contains("\"data-back\": \"3\""),
            "the scanner is not closed by Back"
        );
        let ui = include_str!("ui.rs");
        let chat_back = ui.find("class: \"icon-btn chat-back\",").expect("the chat's back arrow");
        assert!(
            ui[chat_back..chat_back + 80].contains("\"data-back\": \"1\""),
            "a chat is not closed by Back"
        );
    }

    /// An animation that never ends keeps the WebView drawing every frame: the main card's halo
    /// cost the tablet about 80% of a core while nothing happened. Only animations that stop with
    /// what they show may run without end: the refresh button while a scan runs, and the
    /// scanner's sweep while the camera is open.
    #[test]
    fn nothing_animates_without_end_while_idle() {
        let css = include_str!("../assets/main.css");
        let endless: Vec<&str> = css
            .lines()
            .filter(|l| l.contains("infinite") && !l.trim_start().starts_with("/*"))
            .map(str::trim)
            .collect();
        assert_eq!(
            endless,
            [
                "animation: spin 1s linear infinite;",
                "animation: scan-sweep 1.7s ease-in-out infinite alternate;"
            ],
            "a new endless animation; make it end, or tie it to something that does"
        );
    }

    /// What accessibility services read of a transfer changes in steps of ten.
    #[test]
    fn the_spoken_percent_moves_in_tens() {
        assert_eq!(spoken_percent(0.0), 0);
        assert_eq!(spoken_percent(9.9), 0);
        assert_eq!(spoken_percent(18.0), 10);
        assert_eq!(spoken_percent(99.9), 90);
        assert_eq!(spoken_percent(100.0), 100);
        assert_eq!(spoken_percent(140.0), 100);
    }

    /// AppSharer.kt takes the name only as one plain file name ending in ".apk", and the person
    /// who gets it should see which version it is.
    #[test]
    fn the_app_goes_out_as_one_apk_named_after_its_version() {
        let name = own_apk_name();
        assert!(name.starts_with(&format!("GlideSend-{APP_VERSION}-android-")), "{name}");
        assert!(name.ends_with(".apk"), "{name}");
        assert!(!name.contains(['/', '\\', ':', ' ', '+']), "{name}");
    }

    /// A chat shows its Fast Mode lines among its messages in time order: Connected before the
    /// messages of the same second, Disconnected after them; Joined comes first and Left last.
    #[test]
    fn a_chat_shows_its_fast_mode_lines_among_its_messages() {
        let bubble = |id: u64, created: u64| Bubble {
            id,
            sending: true,
            status: TransferStatus::Done,
            files: Vec::new(),
            error: None,
            pin_required: false,
            created,
            total: 0,
            moved: 0,
            speed: None,
            skipped: 0,
            unverified: false,
            program: None,
            can_retry: false,
            can_forward: false,
            carried: 0,
            room: None,
            dropped: 0,
            save_to: None,
            clip: Clip::None,
        };
        let line =
            |connected: bool, created: u64| LinkEvent { peer: "p".into(), connected, hosted: true, created };
        let seen = |online: bool, created: u64| PresenceEvent { peer: "p".into(), online, created };
        let items = chat_items(
            vec![bubble(1, 100), bubble(2, 100), bubble(3, 160)],
            vec![line(false, 100), line(true, 100), line(true, 150)],
            vec![seen(false, 100), seen(true, 100), seen(false, 170)],
        );
        let order: Vec<String> = items
            .iter()
            .map(|item| match item {
                ChatItem::Bubble(b) => format!("m{}", b.id),
                ChatItem::Link(_, e) => format!("{}{}", if e.connected { "on" } else { "off" }, e.created),
                ChatItem::Presence(_, e) => {
                    format!("{}{}", if e.online { "joined" } else { "left" }, e.created)
                }
                ChatItem::Presences(group) => format!("group{}", group.len()),
                ChatItem::Day(n, _) => format!("day{n}"),
            })
            .collect();
        assert_eq!(order, ["joined100", "on100", "m1", "m2", "off100", "left100", "on150", "m3", "left170"]);
    }

    /// Three or more Joined/Left lines in a row become one line that opens; two stay as they
    /// are; a message, a Fast Mode line or a new day ends a run.
    #[test]
    fn joined_and_left_lines_in_a_row_are_gathered_under_one_line() {
        let seen = |n: usize, online: bool, created: u64| {
            ChatItem::Presence(
                n,
                PresenceEvent {
                    peer: if n.is_multiple_of(2) { String::new() } else { "p".into() },
                    online,
                    created,
                },
            )
        };
        let link =
            ChatItem::Link(0, LinkEvent { peer: "p".into(), connected: true, hosted: true, created: 500 });
        let items = vec![
            ChatItem::Day(1, "Today".into()),
            seen(0, false, 100),
            seen(1, true, 110),
            seen(2, true, 120),
            seen(3, false, 130),
            link,
            seen(4, true, 600),
            seen(5, false, 610),
            ChatItem::Day(2, "Tomorrow".into()),
            seen(6, true, 90_000),
            seen(7, false, 90_010),
            seen(8, true, 90_020),
        ];
        let shape: Vec<String> = grouped_presence(items)
            .iter()
            .map(|item| match item {
                ChatItem::Presences(group) => {
                    format!("group of {} from {}", group.len(), group[0].1.created)
                }
                ChatItem::Presence(n, _) => format!("line {n}"),
                ChatItem::Link(..) => "link".into(),
                ChatItem::Day(n, _) => format!("day {n}"),
                ChatItem::Bubble(_) => "message".into(),
            })
            .collect();
        assert_eq!(
            shape,
            ["day 1", "group of 4 from 100", "link", "line 4", "line 5", "day 2", "group of 3 from 90000"]
        );
    }

    /// A day divider says Today, Yesterday, the weekday within a week, then the date, with the
    /// year only when it is not this one.
    #[test]
    fn a_day_divider_names_its_day_as_chat_apps_do() {
        // Sunday 6 Dec 2026 is day 20793 since 1970.
        let today = LocalDay { number: 20_793, year: 2026, month: 12, mday: 6, wday: 0 };
        let back = |days: i64, month: i32, mday: i32, year: i32| LocalDay {
            number: today.number - days,
            year,
            month,
            mday,
            wday: i32::try_from((i64::from(today.wday) - days).rem_euclid(7)).unwrap(),
        };
        let words = |day: LocalDay, lang: UiLang| day_label(day, today, lang);
        assert_eq!(words(today, UiLang::En), "Today");
        assert_eq!(words(back(1, 12, 5, 2026), UiLang::En), "Yesterday");
        assert_eq!(words(back(2, 12, 4, 2026), UiLang::En), "Friday");
        assert_eq!(words(back(6, 11, 30, 2026), UiLang::En), "Monday");
        assert_eq!(words(back(7, 11, 29, 2026), UiLang::En), "Sun 29 Nov");
        assert_eq!(words(back(339, 1, 1, 2026), UiLang::En), "Thu 1 Jan");
        assert_eq!(words(back(340, 12, 31, 2025), UiLang::En), "31 Dec 2025");
        assert_eq!(words(today, UiLang::Ar), "النهارده");
        assert_eq!(words(back(1, 12, 5, 2026), UiLang::Ar), "امبارح");
        assert_eq!(words(back(2, 12, 4, 2026), UiLang::Ar), "الجمعة");
        assert_eq!(words(back(340, 12, 31, 2025), UiLang::Ar), "31 ديسمبر 2025");
        // The real calendar agrees: this day number is a Sunday, 6 December 2026.
        if let Some(real) = local_day(20_793 * 86_400 + 12 * 3600) {
            assert_eq!((real.year, real.month, real.mday, real.wday), (2026, 12, 6, 0));
        }
    }

    /// Each day's first item gets a divider before it; items of the same day share one.
    #[test]
    fn a_chat_marks_where_each_day_starts() {
        let line = |online: bool, created: u64| PresenceEvent { peer: "p".into(), online, created };
        // 06:00 UTC, which is the same local day for a minute after in every time zone.
        let day = 20_425 * 86_400 + 6 * 3600;
        let items = chat_items(
            Vec::new(),
            Vec::new(),
            vec![line(true, day), line(false, day + 60), line(true, day + 3 * 86_400)],
        );
        let marked = with_days(items, day + 3 * 86_400 + 60, UiLang::En);
        let kinds: Vec<String> = marked
            .iter()
            .map(|item| match item {
                ChatItem::Day(_, label) => format!("[{label}]"),
                other => other.created().to_string(),
            })
            .collect();
        assert_eq!(kinds.len(), 5, "{kinds:?}");
        assert!(kinds[0].starts_with('[') && kinds[3] == "[Today]", "{kinds:?}");
        assert_eq!(&kinds[1..3], [day.to_string(), (day + 60).to_string()]);
    }

    fn tree_file(id: &str, name: &str, size: u64, saved: Option<&str>) -> TransferFile {
        TransferFile {
            origin: None,
            id: id.into(),
            name: name.into(),
            size,
            transferred: 0,
            finished: saved.is_some(),
            saved_path: saved.map(PathBuf::from),
            text: None,
        }
    }

    /// The tree as the rows show it: "d"/"f", depth, name, and a folder's file count and size.
    fn tree_lines(rows: &[TreeRow]) -> Vec<String> {
        rows.iter()
            .map(|r| match r {
                TreeRow::Folder { name, depth, ids, size, .. } => {
                    format!("d{depth} {name} {}/{size}", ids.len())
                }
                TreeRow::File { name, depth, .. } => format!("f{depth} {name}"),
            })
            .collect()
    }

    /// A folder send is drawn as the tree it came from: each folder, then what is in it,
    /// folders before files, in the order sent; loose files come after. A plain send is no tree.
    #[test]
    fn files_sent_with_their_folders_show_as_a_tree() {
        let files = vec![
            tree_file("1", "drop-note.txt", 21, None),
            tree_file("2", "Trip/plan.md", 5, None),
            tree_file("3", "Trip/day1/photo.bin", 2900, None),
            tree_file("4", "Trip/day1/clip.mp4", 100, None),
            tree_file("5", "Trip/day2/sea.jpg", 7, None),
        ];
        let rows = file_tree(&files).expect("a tree");
        assert_eq!(
            tree_lines(&rows),
            [
                "d0 Trip 4/3012",
                "d1 day1 2/3000",
                "f2 photo.bin",
                "f2 clip.mp4",
                "d1 day2 1/7",
                "f2 sea.jpg",
                "f1 plan.md",
                "f0 drop-note.txt",
            ]
        );
        assert_eq!(tree_window_title(&rows, files.len(), UiLang::En), "5 files");
        let one_folder = file_tree(&files[1..]).expect("a tree");
        assert_eq!(tree_window_title(&one_folder, 4, UiLang::En), "Trip");
        assert!(file_tree(&[tree_file("1", "a.txt", 1, None), tree_file("2", "b.txt", 1, None)]).is_none());
    }

    /// A bubble shows the tree three levels deep and eight rows long; the files it leaves out
    /// are counted for "… more", which opens the whole tree.
    #[test]
    fn a_deep_or_long_tree_shows_its_top_and_counts_the_rest() {
        let deep = vec![
            tree_file("1", "A/B/C/D/deep.txt", 1, None),
            tree_file("2", "A/B/near.txt", 1, None),
            tree_file("3", "A/top.txt", 1, None),
        ];
        let (top, hidden) = tree_in_bubble(&file_tree(&deep).unwrap());
        assert_eq!(tree_lines(&top), ["d0 A 3/3", "d1 B 2/2", "d2 C 1/1", "f2 near.txt", "f1 top.txt"]);
        assert_eq!(hidden, 1, "deep.txt sits below what the bubble shows");

        let long: Vec<TransferFile> =
            (0..20).map(|i| tree_file(&i.to_string(), &format!("Album/{i:02}.jpg"), 1, None)).collect();
        let (top, hidden) = tree_in_bubble(&file_tree(&long).unwrap());
        assert_eq!(top.len(), TREE_ROWS_SHOWN);
        assert_eq!(hidden, 20 - (TREE_ROWS_SHOWN - 1));

        let small = file_tree(&deep[1..]).unwrap();
        assert_eq!(tree_in_bubble(&small).1, 0, "a small tree needs no window");
    }

    /// A received folder opens where it was saved, even when a file in it was renamed.
    #[test]
    fn a_received_folder_knows_where_it_was_saved() {
        let files = vec![
            tree_file("1", "Trip/day1/photo.bin", 3, Some("/home/me/Downloads/Trip/day1/photo (1).bin")),
            tree_file("2", "Trip/plan.md", 5, Some("/home/me/Downloads/Trip/plan.md")),
        ];
        let rows = file_tree(&files).unwrap();
        let saved: Vec<Option<PathBuf>> = rows
            .iter()
            .filter_map(|r| match r {
                TreeRow::Folder { saved, .. } => Some(saved.clone()),
                TreeRow::File { .. } => None,
            })
            .collect();
        assert_eq!(
            saved,
            [
                Some(PathBuf::from("/home/me/Downloads/Trip")),
                Some(PathBuf::from("/home/me/Downloads/Trip/day1"))
            ]
        );
    }

    /// The lines of a tree: each level's line goes on down while that level has rows to come,
    /// and a row's branch is rounded off when it is the last of its folder.
    #[test]
    fn tree_lines_join_each_row_to_its_folder() {
        // Atlas/            0
        //   docs/           1  ├ (src follows)
        //     api/          2  │ ├ (guide.md follows)
        //       v1.md       3  │ │ └
        //     guide.md      2  │ └
        //   src/            1  └
        //     main.rs       2     └
        let depths = [0, 1, 2, 3, 2, 1, 2];
        let guides = tree_guides(&depths);
        assert_eq!(
            guides,
            vec![
                vec![],
                vec![true],
                vec![true, true],
                vec![true, true, false],
                vec![true, false],
                vec![false],
                vec![false, false],
            ]
        );
        // Under "src", the last folder, no line runs down at its level.
        let lines = guide_lines(&guides[6]);
        assert_eq!(
            lines,
            vec![("tree-guide tree-end", format!("inset-inline-start: {}px;", TREE_STEP * 3 / 2))]
        );
        // "api" goes on: a line through, then a straight branch with the line going on.
        let lines: Vec<&str> = guide_lines(&guides[2]).into_iter().map(|(class, _)| class).collect();
        assert_eq!(lines, ["tree-guide", "tree-guide", "tree-elbow"]);
        assert!(guide_lines(&guides[0]).is_empty(), "the top folder has no line");
    }

    /// Received files say where they went, the short way.
    #[test]
    fn a_received_file_says_where_it_was_saved() {
        let home = Path::new("/Users/me");
        let file = |name: &str, saved: Option<&str>| TransferFile {
            origin: None,
            id: name.into(),
            name: name.into(),
            size: 1,
            transferred: 1,
            finished: true,
            saved_path: saved.map(PathBuf::from),
            text: None,
        };
        let phone = [file("app.apk", Some("/storage/emulated/0/Download/GlideSend/app (2).apk"))];
        assert_eq!(
            saved_places(&phone, None),
            Some(("Download › GlideSend".to_string(), "/storage/emulated/0/Download/GlideSend".to_string()))
        );
        // A folder send: where the folder went, not the folder itself.
        let folder = [
            file("Atlas/docs/guide.md", Some("/Users/me/Downloads/Atlas/docs/guide.md")),
            file("Atlas/README.md", Some("/Users/me/Downloads/Atlas/README.md")),
        ];
        assert_eq!(saved_places(&folder, Some(home)).unwrap().0, "Downloads");
        // Photos to the gallery, the rest to Downloads.
        let split = [
            file("a.jpg", Some("/storage/emulated/0/Pictures/GlideSend/a.jpg")),
            file("b.pdf", Some("/storage/emulated/0/Download/GlideSend/b.pdf")),
            file("c.jpg", Some("/storage/emulated/0/Pictures/GlideSend/c.jpg")),
        ];
        assert_eq!(saved_places(&split, None).unwrap().0, "Pictures › GlideSend, Download › GlideSend");
        // Outside the home folder: the whole path.
        assert_eq!(short_place(Path::new("/Volumes/Disk/In"), Some(home)), "/Volumes/Disk/In");
        // Nothing saved (a send, or a file left out): no line.
        assert_eq!(saved_places(&[file("x.bin", None)], Some(home)), None);
    }

    /// 10 GB offered to a device with 5 GB free: the card says it does not fit, Accept stays
    /// off, and each pick makes it fit and shows as chosen.
    #[test]
    fn a_request_bigger_than_the_free_space_offers_what_fits() {
        const GB: u64 = 1_000_000_000;
        let file = |id: &str, size: u64| TransferFile {
            origin: None,
            id: id.into(),
            name: format!("{id}.mp4"),
            size,
            transferred: 0,
            finished: false,
            saved_path: None,
            text: None,
        };
        let files = vec![
            file("a", 4 * GB),
            file("b", 3 * GB),
            file("c", 2 * GB),
            file("d", GB / 2),
            file("e", GB / 2),
        ];
        let asked = Bubble {
            id: 1,
            sending: false,
            status: TransferStatus::Asking,
            total: files.iter().map(|f| f.size).sum(),
            files,
            error: None,
            pin_required: false,
            created: 0,
            moved: 0,
            speed: None,
            skipped: 0,
            unverified: false,
            program: None,
            can_retry: false,
            can_forward: false,
            carried: 0,
            room: Some(5 * GB),
            dropped: 0,
            save_to: None,
            clip: Clip::None,
        };
        let none = HashSet::new();
        let v = SpaceView::of(&asked, &none, false, UiLang::En).expect("no space card");
        assert!(v.over && v.fill == 100.0);
        assert!(v.note.as_deref().is_some_and(|n| n.starts_with("Doesn't fit")), "{:?}", v.note);
        let labels: Vec<&str> = v.picks.iter().map(|p| p.0.as_str()).collect();
        assert!(labels[0].starts_with("Most files (3 · "), "{labels:?}");
        assert!(
            labels[1].starts_with("Most data (2 · ") || labels[1].starts_with("Most data (3 · "),
            "{labels:?}"
        );
        assert!(v.picks.iter().all(|p| !p.2), "a pick shows as chosen before any tap");

        for (_, out, _) in &v.picks {
            let after = SpaceView::of(&asked, out, false, UiLang::En).expect("no space card");
            assert!(!after.over, "a pick still does not fit");
            assert!(after.note.as_deref().is_some_and(|n| n.starts_with("Fits now")), "{:?}", after.note);
            assert_eq!(after.picks.iter().filter(|p| p.2).count(), 1, "the pick taken is not marked");
        }

        // Far from full: no card. One file too big: no picks, only what to free up.
        let small = Bubble { room: Some(100 * GB), ..asked.clone() };
        assert!(SpaceView::of(&small, &none, false, UiLang::En).is_none());
        let one = Bubble { files: vec![file("a", 8 * GB)], total: 8 * GB, ..asked.clone() };
        let v = SpaceView::of(&one, &none, false, UiLang::Ar).expect("no space card");
        assert!(v.over && v.picks.is_empty());
        assert!(v.note.as_deref().is_some_and(|n| n.contains("فضّي")), "{:?}", v.note);
        // A send shows no card: the receiver decides.
        assert!(SpaceView::of(&Bubble { sending: true, ..asked }, &none, false, UiLang::En).is_none());
    }

    /// The logo is drawn as a vector, in the same 824-unit square as scripts/icon/logo.svg.
    #[test]
    fn the_logo_is_a_vector_of_the_whole_squircle() {
        assert!(APP_LOGO_SVG.starts_with("<svg ") && APP_LOGO_SVG.ends_with("</svg>"));
        assert!(APP_LOGO_SVG.contains(r#"viewBox="100 100 824 824""#));
        assert!(!APP_LOGO_SVG.contains("<image"), "no bitmap inside");
    }
}
