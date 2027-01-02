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
    save_favorites, save_history, save_trusted, send_again, send_draft, send_files, send_only, stage_files,
    sync_quick_save, unstage_all, unstage_file,
};
use crate::fastmode::{on_fast_mode_network, FastInput, FastJoin, FastMode, JoinError, StopReason};
use crate::fit;
use crate::icons::{Emblem, Ic, Icon};
use crate::notice::NoteStyle;
use crate::platform::{
    copy_text, hosts_fast_mode, installed_apps, link_in, open_link, open_saved_location, own_apk, pick_files,
    pick_folder, pick_media, queue_app, queue_dropped, queue_own_apk, save_pref, share_own_app, InstalledApp,
    CAN_PICK_FOLDER, CAN_SAVE_TO_GALLERY, CAN_SHARE_APP_SHEET,
};
use crate::state::{
    ActiveTab, AppState, Clip, LangChoice, LinkEvent, PartKind, PickedPart, Picks, PresenceEvent, QuickSave,
    SendMode, Transfer, TransferDirection, TransferFile, TransferStatus, UiAccent, UiLang, UiTheme,
};
use futures_util::StreamExt;
use glidesend_core::{
    scan_local_subnets, ChecksumMode, DeviceType, FileSource, GlideSendClient, PeerDevice, ProtocolType,
    QueuedFile, DEFAULT_PORT,
};

mod chat;
mod chat_files;
mod devices;
mod dialogs;
mod format;
mod network;
mod release_notes;
mod search;
mod selection;
mod settings;
mod tour;
mod tree;
pub(crate) use chat::*;
pub(crate) use chat_files::*;
pub(crate) use devices::*;
pub(crate) use dialogs::*;
pub(crate) use format::*;
pub(crate) use network::*;
pub(crate) use search::*;
pub(crate) use selection::*;
pub(crate) use settings::*;
pub(crate) use tour::*;
pub(crate) use tree::*;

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
    // an open dialog or else declines it. In the walkthrough Enter goes on and Escape skips it.
    // Typing in a field is left alone, and Enter on a button presses that button: on Decline it
    // must not accept. Rows made of a plain box (a file) are pressed with Enter or Space.
    //
    // An open window takes the keys: its first field, else the window itself. Tab stays inside
    // it, Escape closes it from a field too, and what had the keys before gets them back.
    use_effect(|| {
        if !cfg!(any(target_os = "android", target_os = "ios")) {
            let _ = document::eval(
                "if (!window.__ssKeys) { window.__ssKeys = true;
                const topWindow = () => Array.from(document.querySelectorAll('.scrim')).pop() || null;
                const closer = (shown) => (shown.matches('[data-back]') ? shown : shown.querySelector('[data-back]')) || shown;
                const keepInside = (e, shown) => {
                    const stops = Array.from(shown.querySelectorAll('button, input, textarea, select, a[href], [tabindex=\"0\"]'))
                        .filter((el) => !el.disabled && el.offsetParent !== null);
                    const [first, last] = [stops[0], stops[stops.length - 1]];
                    if (!first) { e.preventDefault(); return; }
                    const now = document.activeElement;
                    const inside = stops.includes(now);
                    if (e.shiftKey ? (!inside || now === first) : (!inside || now === last)) {
                        (e.shiftKey ? last : first).focus(); e.preventDefault();
                    }
                };
                // Arrow keys, Home and End go along a menu, a row of tabs or of choices. In an
                // open menu they start from its button too.
                const alongGroup = (e, at) => {
                    if (e.ctrlKey || e.altKey || e.metaKey) return false;
                    const upDown = e.key === 'ArrowUp' || e.key === 'ArrowDown';
                    const ends = e.key === 'Home' || e.key === 'End';
                    const menu = at.closest('[role=menu]') || at.parentElement?.querySelector(':scope > [role=menu]');
                    const group = menu || at.closest('[role=tablist], [role=radiogroup]');
                    if (!group || (menu && !upDown && !ends)) return false;
                    if (!menu && upDown && !group.matches('[role=radiogroup]')) return false;
                    const stops = Array.from(group.querySelectorAll('button')).filter((el) => !el.disabled && el.offsetParent !== null);
                    if (!stops.length) return false;
                    const now = stops.indexOf(at.closest('button')), last = stops.length - 1;
                    const rtl = getComputedStyle(group).direction === 'rtl';
                    const forward = e.key === 'ArrowDown' || e.key === (rtl ? 'ArrowLeft' : 'ArrowRight');
                    const next = e.key === 'Home' ? 0 : e.key === 'End' ? last
                        : forward ? (now >= last ? 0 : now + 1) : (now <= 0 ? last : now - 1);
                    stops[next].focus();
                    return true;
                };
                let shownNow = null, before = null;
                new MutationObserver(() => {
                    const shown = topWindow();
                    if (shown === shownNow) return;
                    if (!shownNow) before = document.activeElement;
                    shownNow = shown;
                    if (!shown) {
                        const lost = !document.activeElement || document.activeElement === document.body;
                        if (lost && before && before.isConnected) before.focus({ preventScroll: true });
                        before = null;
                        return;
                    }
                    const box = shown.firstElementChild;
                    if (!box) return;
                    if (!box.hasAttribute('role')) box.setAttribute('role', 'dialog');
                    box.setAttribute('aria-modal', 'true');
                    const title = box.querySelector('.dialog-title');
                    if (title && !box.hasAttribute('aria-label')) box.setAttribute('aria-label', title.textContent);
                    if (shown.contains(document.activeElement)) return;
                    const field = box.querySelector('input:not([type=checkbox]):not([type=radio]):not([type=range]), textarea');
                    if (!field) box.tabIndex = -1;
                    (field || box).focus({ preventScroll: true });
                }).observe(document.body, { childList: true, subtree: true });
                document.addEventListener('keydown', (e) => {
                    const at = e.target.closest ? e.target : document.body;
                    const shown = topWindow();
                    if (e.key === 'Tab' && shown) { keepInside(e, shown); return; }
                    if (at.closest('input, textarea, select')) {
                        if (e.key === 'Escape' && !e.isComposing && shown && shown.contains(at) && !at.closest('select')) {
                            closer(shown).click(); e.preventDefault();
                        }
                        return;
                    }
                    // While things are picked: Ctrl+A (or Cmd+A) picks all, Delete asks to delete
                    // them. With the list and a chat both picking, the one that has the keys.
                    const bar = document.querySelector('[data-pick-close]');
                    const picks = !shown && bar && [at.closest('.device-list, .chat'), bar.closest('.device-list, .chat')]
                        .find((box) => box?.querySelector('[data-pick-close]'));
                    if (picks) {
                        const all = (e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.code === 'KeyA';
                        if (all || e.key === 'Delete') {
                            const does = all ? '[data-pick-all]' : '[data-pick-delete]:not([disabled])';
                            picks.querySelector(does)?.click(); e.preventDefault(); return;
                        }
                    }
                    if (/^(Arrow|Home$|End$)/.test(e.key) && alongGroup(e, at)) { e.preventDefault(); return; }
                    if ((e.key === 'Enter' || e.key === ' ') && at.matches('div[role=button], div[role=checkbox]')) {
                        at.click(); e.preventDefault(); return;
                    }
                    if (e.key === 'Escape') {
                        const scrim = shown ? closer(shown) : document.querySelector('.menu-scrim, [data-tour-skip]');
                        const target = scrim || document.querySelector('[data-pick-close]') || document.querySelector('[data-decline]');
                        if (target) {
                            // A closed menu gives the keys back to its button.
                            const opener = at.closest('[role=menu]')?.parentElement?.querySelector('[aria-haspopup]');
                            target.click(); opener?.focus(); e.preventDefault();
                        }
                    } else if (e.key === 'Enter' && !document.querySelector('.scrim')) {
                        if (at.closest('button, a, summary, [role=button], [tabindex]')) return;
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
    let settings_restarts = st.settings_restarts;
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
                    // Keyed, so going back to its list also ends a search and scrolls to the top.
                    ActiveTab::Settings => rsx! { SettingsTab { key: "{settings_restarts}", app_state } },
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
            "aria-current": if active { Some("page") } else { None },
            "data-tour": if tab == ActiveTab::Settings { "settings" } else { "" },
            // Back from another tab comes here (see `install_back`).
            "data-back": if !active && tab == ActiveTab::Devices { "0" } else { "" },
            onclick: move |_| app_state.write().open_tab(tab),
            span { class: "nav-pill",
                Icon { name: icon }
                if tab == ActiveTab::Settings && !active && settings::update_waiting(app_state.read().update.as_ref()) {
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
            // A field takes what was typed when it loses the focus, which a click made by a
            // script does not do: a PIN would be lost with its page.
            if (document.activeElement && document.activeElement !== document.body) {
                document.activeElement.blur();
            }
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

/// Puts the keys in the open chat's message field, as soon as the chat is on screen (it may
/// still be on its way); gives up after a second.
pub fn focus_composer() {
    let _ = document::eval(
        "let tries = 0; const wait = setInterval(() => { \
           const field = document.getElementById('composer-input'); \
           if (field) { field.focus(); clearInterval(wait); } \
           else if (++tries > 20) clearInterval(wait); \
         }, 50);",
    );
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Every file of the interface, for the tests that read its markup.
    const UI_FILES: [(&str, &str); 13] = [
        ("ui/mod.rs", include_str!("mod.rs")),
        ("ui/devices.rs", include_str!("devices.rs")),
        ("ui/network.rs", include_str!("network.rs")),
        ("ui/selection.rs", include_str!("selection.rs")),
        ("ui/chat.rs", include_str!("chat.rs")),
        ("ui/tree.rs", include_str!("tree.rs")),
        ("ui/settings.rs", include_str!("settings.rs")),
        ("ui/release_notes.rs", include_str!("release_notes.rs")),
        ("ui/format.rs", include_str!("format.rs")),
        ("ui/tour.rs", include_str!("tour.rs")),
        ("ui/dialogs.rs", include_str!("dialogs.rs")),
        ("ui/search.rs", include_str!("search.rs")),
        ("ui/chat_files.rs", include_str!("chat_files.rs")),
    ];

    /// The whole interface as one text.
    fn ui_source() -> String {
        UI_FILES.iter().map(|(_, source)| *source).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn the_last_check_is_told_in_minutes_then_hours_then_its_day() {
        let now = 1_800_000_000;
        let told = |seconds: u64, tag: &str| ago(now - seconds, now, UiLang::from_tag(tag).unwrap());
        for (seconds, english, arabic) in [
            (0, "just now", "الآن"),
            (59, "just now", "الآن"),
            (60, "1 minute ago", "قبل دقيقة"),
            (5 * 60, "5 minutes ago", "قبل 5 دقائق"),
            (59 * 60 + 59, "59 minutes ago", "قبل 59 دقيقة"),
            (2 * 3600, "2 hours ago", "قبل ساعتين"),
            (86_399, "23 hours ago", "قبل 23 ساعة"),
        ] {
            assert_eq!((told(seconds, "en").as_str(), told(seconds, "ar").as_str()), (english, arabic));
        }
        assert_eq!(told(86_400, "en"), "Yesterday");
        assert_eq!(ago(now + 500, now, UiLang::En), "just now", "the clock went back");
        // The choices of the schedule, in a language with three plural forms.
        let russian = UiLang::from_tag("ru").unwrap();
        let hours = |schedule| settings::schedule_label(schedule, russian);
        assert_eq!(hours(crate::update::Schedule::FourHours), "Каждые 4 часа");
        assert_eq!(hours(crate::update::Schedule::TwelveHours), "Каждые 12 часов");
    }

    /// No file of the interface is left out of [`UI_FILES`].
    #[test]
    fn an_address_typed_on_an_arabic_keyboard_is_read() {
        assert_eq!(
            typed_number(" ١٩٢٫١٦٨٫١٫٢٠ ").parse::<IpAddr>().unwrap(),
            IpAddr::from([192, 168, 1, 20])
        );
        assert_eq!(typed_number("۵۳۳۱۷").parse::<u16>(), Ok(53317));
        assert_eq!(typed_number("fe80::1"), "fe80::1");
        // The form Troubleshoot shows, pasted whole.
        let both = |text: &str| {
            super::network::typed_address_and_port(text).map(|(ip, port)| (ip.to_string(), port))
        };
        assert_eq!(both(" 192.168.1.20:53318\n"), Some(("192.168.1.20".into(), 53318)));
        assert_eq!(both("١٩٢٫١٦٨٫١٫٢٠:٥٣٣١٧"), Some(("192.168.1.20".into(), 53317)));
        assert_eq!(both("[fe80::1]:53317"), Some(("fe80::1".into(), 53317)));
        assert_eq!(both("192.168.1.20"), None);
        assert_eq!(both("fe80::1"), None);
    }

    /// Every field says its name to a screen reader: a placeholder goes once something is typed.
    #[test]
    fn every_field_has_a_name() {
        let source = ui_source();
        for field in ["select {", "input {", "textarea {"] {
            for (at, _) in source.match_indices(field) {
                if !source[..at].ends_with([' ', '\n']) {
                    continue;
                }
                let body: String = source[at..].chars().take(700).collect();
                assert!(body.contains("\"aria-label\""), "no name: {body}");
            }
        }
    }

    #[test]
    fn every_ui_file_is_read_by_the_markup_tests() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|f| format!("ui/{}", f.unwrap().file_name().to_string_lossy()))
            .filter(|name| name.ends_with(".rs"))
            .collect();
        on_disk.sort();
        let mut listed: Vec<String> = UI_FILES.iter().map(|(name, _)| name.to_string()).collect();
        listed.sort();
        assert_eq!(on_disk, listed);
    }

    /// Every stop of the walkthrough points at an element the main screen marks for it, once.
    #[test]
    fn every_walkthrough_stop_has_its_element() {
        let source = ui_source();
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
            own_name: None,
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

    /// A long chat draws its newest messages, never leaving out one that is still going on.
    #[test]
    fn a_long_chat_opens_on_its_newest_messages() {
        let me = glidesend_core::RegisterDto {
            alias: "Me".into(),
            version: glidesend_core::model::PROTOCOL_VERSION.into(),
            device_model: None,
            device_type: None,
            fingerprint: "me".into(),
            port: DEFAULT_PORT,
            protocol: ProtocolType::Https,
            download: false,
        };
        let mut st = AppState::new("/cfg".into(), me, Vec::new(), "/dl".into());
        for at in 0..120 {
            let id =
                st.add_transfer(TransferDirection::Sending, "p".into(), Vec::new(), TransferStatus::Done);
            st.transfer_mut(id).unwrap().created = at;
        }
        let window = |st: &AppState, shown: usize| {
            let (window, since) = chat_window(st.transfers.iter().collect(), shown);
            (window.len(), window.last().map(|t| t.created), since)
        };
        assert_eq!(window(&st, CHAT_PAGE), (50, Some(119), Some(70)));
        assert_eq!(window(&st, CHAT_PAGE * 2), (100, Some(119), Some(20)));
        assert_eq!(window(&st, CHAT_PAGE * 3), (120, Some(119), None));
        st.transfers[30].status = TransferStatus::Asking;
        assert_eq!(window(&st, CHAT_PAGE), (90, Some(119), Some(30)));
        st.transfers.truncate(3);
        assert_eq!(window(&st, CHAT_PAGE), (3, Some(2), None));
        st.transfers.clear();
        assert_eq!(window(&st, CHAT_PAGE), (0, None, None));
    }

    /// Back closed the whole app from the scanner and from a chat. Every layer a person closes
    /// must carry its `data-back` rank (see `install_back`), or Back walks past it out of the app.
    #[test]
    fn every_closable_layer_answers_back() {
        for (file, source) in UI_FILES.into_iter().chain([("scanner.rs", include_str!("../scanner.rs"))]) {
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
        let scanner = include_str!("../scanner.rs");
        let close = scanner.find("scan-close\",").expect("the scanner's close button");
        assert!(
            scanner[close..close + 80].contains("\"data-back\": \"3\""),
            "the scanner is not closed by Back"
        );
        let ui = ui_source();
        let chat_back = ui.find("class: \"icon-btn chat-back\",").expect("the chat's back arrow");
        assert!(
            ui[chat_back..chat_back + 80].contains("\"data-back\": \"1\""),
            "a chat is not closed by Back"
        );
    }

    /// An animation that never ends keeps the WebView drawing every frame: the main card's halo
    /// cost the tablet about 80% of a core while nothing happened. Only animations that stop with
    /// what they show may run without end: the refresh button while a scan runs, the scanner's
    /// sweep while the camera is open, and the red dot while a voice message is recorded.
    #[test]
    fn nothing_animates_without_end_while_idle() {
        let css = include_str!("../../assets/main.css");
        let endless: Vec<&str> = css
            .lines()
            .filter(|l| l.contains("infinite") && !l.trim_start().starts_with("/*"))
            .map(str::trim)
            .collect();
        assert_eq!(
            endless,
            [
                "animation: spin 1s linear infinite;",
                "animation: rec-blink 1.2s ease-in-out infinite;",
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
            here: HashSet::new(),
            already: 0,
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
        assert_eq!(words(today, UiLang::Ar), "اليوم");
        assert_eq!(words(back(1, 12, 5, 2026), UiLang::Ar), "أمس");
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
    fn a_sent_folder_opens_where_it_was_picked() {
        let sent = |name: &str, origin: &str| TransferFile {
            origin: Some(origin.into()),
            ..tree_file("1", name, 1, None)
        };
        let folders = |file: TransferFile| -> Vec<Option<PathBuf>> {
            file_tree(&[file])
                .unwrap()
                .into_iter()
                .filter_map(|row| match row {
                    TreeRow::Folder { saved, .. } => Some(saved),
                    TreeRow::File { .. } => None,
                })
                .collect()
        };
        assert_eq!(
            folders(sent("Trip/day 1/a.jpg", "/home/me/Trip/day 1/a.jpg")),
            [Some("/home/me/Trip".into()), Some("/home/me/Trip/day 1".into())]
        );
        // It goes on from a copy received earlier, in a folder of another name.
        assert_eq!(folders(sent("Trip/a.jpg", "/home/me/Downloads/a.jpg")), [None]);
        assert_eq!(folders(sent("Trip/a.jpg", "content://docs/tree/1/document/2")), [None]);
    }

    #[test]
    fn a_tap_opens_sent_files_too() {
        let file = tree_file("1", "a.md", 1, None);
        assert!(opens_on_tap(&TransferFile { finished: true, ..file.clone() }), "sent, or shared in");
        assert!(!opens_on_tap(&TransferFile { finished: false, ..file.clone() }), "still arriving");
        let picked = TransferFile { finished: false, origin: Some("/d/a.md".into()), ..file.clone() };
        assert!(opens_on_tap(&picked), "picked here, still going out");
        assert_eq!(picked.place().as_deref(), Some("/d/a.md"));
        assert!(!opens_on_tap(&TransferFile { finished: true, text: Some("hi".into()), ..file }));
    }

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
        // In a work profile, whose storage has a number of its own.
        assert_eq!(
            short_place(Path::new("/storage/emulated/10/Download/GlideSend"), None),
            "Download › GlideSend"
        );
        assert_eq!(short_place(Path::new("/storage/emulated/obb"), None), "/storage/emulated/obb");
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
            here: HashSet::new(),
            already: 0,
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
        assert!(v.note.as_deref().is_some_and(|n| n.contains("أفرغ")), "{:?}", v.note);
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
