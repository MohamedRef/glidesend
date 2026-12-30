//! A chat's Media and files page: every photo and video it holds in a grid, and its other
//! files in a list, the newest first (`AppState::chat_files`). A photo or file opens; each can
//! also be shown where it is in the chat. Held down (or with Select above), they are picked, to
//! forward or delete together, as messages are in the chat.

use super::*;
use crate::thumbs::{visual, Visual};

/// How many photos or files are drawn at first, and how many more each time the end is reached:
/// a chat may hold thousands.
const FILES_PAGE: usize = 60;

#[component]
pub(super) fn ChatFiles(app_state: Signal<AppState>, peer: String, mut open: Signal<bool>) -> Element {
    // 0: photos and videos; 1: the other files.
    let mut tab = use_signal(|| 0u8);
    let mut shown = use_signal(|| FILES_PAGE);
    // What is picked, by message and file: `Some` while picking, even with none yet.
    let mut picked = use_signal(|| None::<Vec<FileKey>>);
    let mut forward_picked = use_signal(|| false);
    let mut delete_picked = use_signal(|| false);
    let st = app_state.read();
    let lang = st.lang;
    let alias = st.alias_of(&peer);
    let (media, files): (Vec<_>, Vec<_>) =
        st.chat_files(&peer).into_iter().partition(|(_, _, f)| visual(&f.name).is_some());
    let media_count = media.len();
    let files_count = files.len();
    // Everything on this tab, drawn yet or not: what Select all takes.
    let here: Vec<FileKey> = if picked.read().is_some() {
        let list = if tab() == 0 { &media } else { &files };
        list.iter().map(|(id, _, f)| (*id, f.id.clone())).collect()
    } else {
        Vec::new()
    };
    // Those picked that are still here: a file may have gone meanwhile.
    let chosen: Option<HashSet<FileKey>> = picked.read().as_ref().map(|keys| {
        let keys: HashSet<&FileKey> = keys.iter().collect();
        here.iter().filter(|key| keys.contains(key)).cloned().collect()
    });
    // Only what is drawn is copied.
    let drawn = |list: Vec<(u64, u64, &TransferFile)>| -> Vec<(u64, u64, TransferFile)> {
        list.into_iter().take(shown()).map(|(id, created, f)| (id, created, f.clone())).collect()
    };
    let more = if tab() == 0 { media_count } else { files_count } > shown();
    let (media, files) = if tab() == 0 { (drawn(media), Vec::new()) } else { (Vec::new(), drawn(files)) };
    drop(st);
    let mut open_tab = move |to: u8| {
        if tab() != to {
            // What is picked stays what is shown.
            picked.set(None);
            tab.set(to);
            shown.set(FILES_PAGE);
        }
    };
    let today = local_day(crate::state::unix_now());
    let when = move |created: u64| match (local_day(created), today) {
        (Some(day), Some(today)) if day.number == today.number => hour_minute(created),
        (Some(day), Some(today)) => day_label(day, today, lang),
        _ => String::new(),
    };
    let can_pick = !(media.is_empty() && files.is_empty());
    let is_on = |id: u64, f: &TransferFile| chosen.as_ref().map(|keys| keys.contains(&(id, f.id.clone())));
    rsx! {
        if let Some(keys) = &chosen {
            PickHead {
                count: keys.len(),
                all_picked: keys.len() == here.len(),
                lang,
                on_all: move |_| picked.set(Some(here.clone())),
                on_close: move |_| picked.set(None),
            }
        } else {
        div { class: "chat-bar",
            button {
                class: "icon-btn",
                "data-back": "2",
                "data-files-close": "",
                title: tr(lang, "chat_view.back"),
                onclick: move |_| open.set(false),
                span { class: "flip-rtl",
                    Icon { name: Ic::Back }
                }
            }
            span { class: "chat-title",
                span { class: "chat-alias", {tr(lang, "chat_files.media_and_files")} }
                span { class: "chat-sub", dir: "auto", "{alias}" }
            }
            if can_pick {
                button {
                    class: "icon-btn",
                    "data-pick-files": "",
                    title: tr(lang, "chat_pick.select"),
                    "aria-label": tr(lang, "chat_pick.select"),
                    onclick: move |_| picked.set(Some(Vec::new())),
                    Icon { name: Ic::SelectAll }
                }
            }
        }
        }
        div { class: "files-tabs", role: "tablist",
            button {
                class: if tab() == 0 { "files-tab on" } else { "files-tab" },
                role: "tab",
                "aria-selected": if tab() == 0 { "true" } else { "false" },
                onclick: move |_| open_tab(0),
                {tr(lang, "chat_files.photos_and_videos")}
                span { class: "files-tab-count", "{media_count}" }
            }
            button {
                class: if tab() == 1 { "files-tab on" } else { "files-tab" },
                role: "tab",
                "aria-selected": if tab() == 1 { "true" } else { "false" },
                onclick: move |_| open_tab(1),
                {tr(lang, "chat_files.files")}
                span { class: "files-tab-count", "{files_count}" }
            }
        }
        div { class: "chat-files-scroll",
            if tab() == 0 {
                if media.is_empty() {
                    div { class: "list-empty", {tr(lang, "chat_files.no_photos_or_videos_yet")} }
                } else {
                    div { class: "media-grid",
                        for (id, _, f) in media {
                            PickItem { key: "{id}-{f.id}", class: "media-tile", on: is_on(id, &f), item: (id, f.id.clone()), name: f.name.clone(), picked,
                                MediaTile { app_state, f, id, lang, open }
                            }
                        }
                    }
                }
            } else if files.is_empty() {
                div { class: "list-empty", {tr(lang, "chat_files.no_files_yet")} }
            } else {
                div { class: "files-list",
                    for (id, created, f) in files {
                        PickItem { key: "{id}-{f.id}", class: "files-row", on: is_on(id, &f), item: (id, f.id.clone()), name: f.name.clone(), picked,
                            FileLine { app_state, f, running: false, lang }
                            span { class: "search-when", {when(created)} }
                            button {
                                class: "icon-btn",
                                "data-show-in-chat": "",
                                title: tr(lang, "chat_files.show_in_chat"),
                                "aria-label": tr(lang, "chat_files.show_in_chat"),
                                onclick: move |_| show_in_chat(app_state, open, id),
                                Icon { name: Ic::Chat, size: 20 }
                            }
                        }
                    }
                }
            }
            if more {
                MoreRows { key: "more-{tab}-{shown}", shown, page: FILES_PAGE, lang }
            }
        }
        if let Some(keys) = chosen.clone().map(|keys| keys.into_iter().collect::<Vec<_>>()) {
            PickActions {
                count: keys.len(),
                lang,
                on_forward: move |_| forward_picked.set(true),
                on_delete: move |_| delete_picked.set(true),
                on_copy: None,
            }
            if forward_picked() {
                ForwardPickedDialog {
                    app_state,
                    picks: Picks::Files(keys.clone()),
                    from: peer.clone(),
                    lang,
                    open: forward_picked,
                    // The chat it went to is on screen now, which may be this one.
                    on_done: move |()| {
                        picked.set(None);
                        open.set(false);
                    },
                }
            }
            if delete_picked() {
                DeletePickedDialog {
                    app_state,
                    picks: Picks::Files(keys),
                    lang,
                    open: delete_picked,
                    on_done: move |()| picked.set(None),
                }
            }
        }
    }
}

/// A file on the page: the message it came in, and its id there.
type FileKey = (u64, String);

/// One photo or file of the page, around what shows it: held down or right-clicked it is picked,
/// and while picking a tap anywhere on it picks or unpicks it.
#[component]
fn PickItem(
    class: &'static str,
    item: FileKey,
    name: String,
    /// While picking: whether this one is.
    on: Option<bool>,
    picked: Signal<Option<Vec<FileKey>>>,
    children: Element,
) -> Element {
    // A finger held on it: its number (0 for none), and whether it picked (see the device list).
    let mut press = use_signal(|| 0u64);
    let mut held = use_signal(|| false);
    let state = match on {
        Some(true) => "picking picked",
        Some(false) => "picking",
        None => "",
    };
    let (hold_item, menu_item) = (item.clone(), item.clone());
    rsx! {
        div {
            class: "pick-item {class} {state}",
            onclick: move |_| {
                if *held.peek() {
                    held.set(false);
                } else if on.is_some() {
                    toggle_pick(picked, &item);
                }
            },
            onpointerdown: move |ev| {
                held.set(false);
                if on.is_some() || ev.pointer_type() != "touch" {
                    return;
                }
                static PRESSES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
                let n = PRESSES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                press.set(n);
                let item = hold_item.clone();
                spawn(async move {
                    tokio::time::sleep(Duration::from_millis(LONG_PRESS_MS)).await;
                    if *press.peek() == n {
                        press.set(0);
                        held.set(true);
                        start_pick(picked, &item);
                    }
                });
            },
            onpointerup: move |_| press.set(0),
            onpointercancel: move |_| press.set(0),
            onpointerleave: move |_| press.set(0),
            oncontextmenu: move |ev| {
                ev.prevent_default();
                press.set(0);
                // The held finger already picked it: the long press that follows is the same one.
                if *held.peek() {
                    return;
                }
                held.set(true);
                if on.is_some() {
                    toggle_pick(picked, &menu_item);
                } else {
                    start_pick(picked, &menu_item);
                }
            },
            {children}
            if let Some(on) = on {
                span { class: if on { "pick-tick on" } else { "pick-tick" }, "aria-hidden": "true",
                    if on {
                        Icon { name: Ic::Check, size: 16 }
                    }
                }
                button {
                    class: "pick-cover",
                    "aria-pressed": if on { "true" } else { "false" },
                    "aria-label": "{name}",
                    "data-pick-file": "",
                }
            }
        }
    }
}

/// One photo or video of the grid: a tap opens it (or, when this device has no copy, shows it
/// in the chat); its corner button shows it in the chat.
#[component]
fn MediaTile(
    app_state: Signal<AppState>,
    f: TransferFile,
    id: u64,
    lang: UiLang,
    open: Signal<bool>,
) -> Element {
    let thumb = use_thumbnail(app_state, &f);
    let video = visual(&f.name) == Some(Visual::Video);
    let tapped = f.clone();
    rsx! {
        button {
            class: "media-open",
            title: "{f.name}",
            "aria-label": "{f.name}",
            onclick: move |_| {
                let held = tapped.place().is_some() || app_state.peek().held_source(&tapped.id).is_some();
                if held {
                    open_file(app_state, &tapped, lang);
                } else {
                    show_in_chat(app_state, open, id);
                }
            },
            if let Some(src) = thumb {
                img { class: "file-thumb", src, alt: "", draggable: "false" }
            } else {
                Icon { name: icon_for_name(&f.name), size: 32 }
            }
            if video {
                span { class: "thumb-play", "aria-hidden": "true",
                    Icon { name: Ic::Play, size: 14 }
                }
            }
        }
        button {
            class: "media-locate",
            title: tr(lang, "chat_files.show_in_chat"),
            "aria-label": tr(lang, "chat_files.show_in_chat"),
            onclick: move |_| show_in_chat(app_state, open, id),
            Icon { name: Ic::Chat, size: 16 }
        }
    }
}

/// Back to the chat, on the message the file came in.
fn show_in_chat(mut app_state: Signal<AppState>, mut open: Signal<bool>, id: u64) {
    {
        let mut st = app_state.write();
        st.focus_message = Some(id);
        st.focus_words.clear();
    }
    open.set(false);
}
