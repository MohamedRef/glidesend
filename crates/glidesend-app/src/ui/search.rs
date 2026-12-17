//! Searching the chats: devices by name, texts by their words, files by their names
//! (`AppState::search`). A result opens its chat on that message.

use super::*;
use crate::state::{HitKind, SearchHit};

/// The search field over the device list, in place of the filter chips.
#[component]
pub(super) fn SearchBar(app_state: Signal<AppState>, mut query: Signal<Option<String>>) -> Element {
    let lang = app_state.read().lang;
    rsx! {
        div { class: "search-bar", role: "search",
            Icon { name: Ic::Search, size: 20 }
            input {
                class: "search-field",
                id: "chat-search",
                r#type: "search",
                autofocus: true,
                dir: "auto",
                placeholder: tr(lang, "search.search_chats"),
                "aria-label": tr(lang, "search.search_chats"),
                oninput: move |ev| query.set(Some(ev.value())),
            }
            button {
                class: "icon-btn",
                "data-back": "0",
                title: tr(lang, "search.close_search"),
                onclick: move |_| query.set(None),
                Icon { name: Ic::Close, size: 20 }
            }
        }
    }
}

/// What the search found, in place of the device list.
#[component]
pub(super) fn SearchResults(app_state: Signal<AppState>, query: String) -> Element {
    let st = app_state.read();
    let lang = st.lang;
    let hits = st.search(&query);
    let today = local_day(crate::state::unix_now());
    let rows: Vec<(SearchHit, String, Ic, String)> = hits
        .into_iter()
        .map(|hit| {
            let alias = st.alias_of(&hit.peer);
            let icon = match hit.kind {
                HitKind::Device => device_icon(st.device(&hit.peer).and_then(|d| d.device_type)),
                HitKind::Text => Ic::Text,
                HitKind::File => icon_for_name(&hit.label),
            };
            let when = match (hit.kind, local_day(hit.created), today) {
                (HitKind::Device, _, _) => String::new(),
                (_, Some(day), Some(today)) if day.number == today.number => hour_minute(hit.created),
                (_, Some(day), Some(today)) => day_label(day, today, lang),
                _ => String::new(),
            };
            (hit, alias, icon, when)
        })
        .collect();
    drop(st);
    if rows.is_empty() {
        return rsx! {
            div { class: "list-empty", {tr(lang, "search.nothing_found")} }
        };
    }
    rsx! {
        div { class: "device-rows search-results", role: "list",
            for (n, (hit, alias, icon, when)) in rows.into_iter().enumerate() {
                button {
                    key: "{n}",
                    class: "device-row search-hit",
                    role: "listitem",
                    onclick: move |_| open_hit(app_state, &hit),
                    span { class: "device-avatar",
                        Icon { name: icon, size: 24 }
                    }
                    span { class: "device-row-body",
                        span { class: "device-row-title", dir: "auto", "{alias}" }
                        if hit.kind != HitKind::Device {
                            span { class: "device-row-line", dir: "auto", "{hit.label}" }
                        }
                    }
                    if !when.is_empty() {
                        span { class: "search-when", "{when}" }
                    }
                }
            }
        }
    }
}

/// Opens the chat a result is in, on its message.
fn open_hit(mut app_state: Signal<AppState>, hit: &SearchHit) {
    app_state.write().focus_message = hit.transfer;
    open_chat(app_state, hit.peer.clone());
}

/// Scrolls the open chat to the message a search result named, and marks it for a moment.
pub(super) fn show_focused_message(id: u64) {
    let _ = document::eval(&format!(
        "setTimeout(() => {{
            const row = document.querySelector('[data-msg=\"{id}\"]');
            if (!row) return;
            row.scrollIntoView({{ block: 'center' }});
            row.classList.add('found');
            setTimeout(() => row.classList.remove('found'), 1600);
        }}, 120);"
    ));
}
