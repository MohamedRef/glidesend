//! A chat's Media and files page: every photo and video it holds in a grid, and its other
//! files in a list, the newest first (`AppState::chat_files`). A photo or file opens; each can
//! also be shown where it is in the chat.

use super::*;
use crate::thumbs::{visual, Visual};

#[component]
pub(super) fn ChatFiles(app_state: Signal<AppState>, peer: String, mut open: Signal<bool>) -> Element {
    // 0: photos and videos; 1: the other files.
    let mut tab = use_signal(|| 0u8);
    let st = app_state.read();
    let lang = st.lang;
    let alias = st.alias_of(&peer);
    let (media, files): (Vec<_>, Vec<_>) =
        st.chat_files(&peer).into_iter().partition(|(_, _, f)| visual(&f.name).is_some());
    drop(st);
    let today = local_day(crate::state::unix_now());
    let when = move |created: u64| match (local_day(created), today) {
        (Some(day), Some(today)) if day.number == today.number => hour_minute(created),
        (Some(day), Some(today)) => day_label(day, today, lang),
        _ => String::new(),
    };
    let media_count = media.len();
    let files_count = files.len();
    rsx! {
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
                span { class: "chat-sub", "{alias}" }
            }
        }
        div { class: "files-tabs", role: "tablist",
            button {
                class: if tab() == 0 { "files-tab on" } else { "files-tab" },
                role: "tab",
                "aria-selected": if tab() == 0 { "true" } else { "false" },
                onclick: move |_| tab.set(0),
                {tr(lang, "chat_files.photos_and_videos")}
                span { class: "files-tab-count", "{media_count}" }
            }
            button {
                class: if tab() == 1 { "files-tab on" } else { "files-tab" },
                role: "tab",
                "aria-selected": if tab() == 1 { "true" } else { "false" },
                onclick: move |_| tab.set(1),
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
                        for (n, (id, _, f)) in media.into_iter().enumerate() {
                            MediaTile { key: "{id}-{n}", app_state, f, id, lang, open }
                        }
                    }
                }
            } else if files.is_empty() {
                div { class: "list-empty", {tr(lang, "chat_files.no_files_yet")} }
            } else {
                div { class: "files-list",
                    for (n, (id, created, f)) in files.into_iter().enumerate() {
                        div { key: "{id}-{n}", class: "files-row",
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
    let saved: Vec<PathBuf> = f.saved_path.iter().cloned().collect();
    rsx! {
        div { class: "media-tile",
            button {
                class: "media-open",
                title: "{f.name}",
                "aria-label": "{f.name}",
                onclick: move |_| {
                    if saved.is_empty() {
                        show_in_chat(app_state, open, id);
                    } else {
                        open_files(app_state, &saved, lang);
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
}

/// Back to the chat, on the message the file came in.
fn show_in_chat(mut app_state: Signal<AppState>, mut open: Signal<bool>, id: u64) {
    app_state.write().focus_message = Some(id);
    open.set(false);
}
