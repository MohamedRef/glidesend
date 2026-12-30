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
                onkeydown: move |ev| {
                    if ev.key() == Key::Escape {
                        query.set(None);
                    }
                },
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
                    onclick: {
                        let words = query.clone();
                        move |_| open_hit(app_state, &hit, &words)
                    },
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

/// Opens the chat a result is in, on its message, where the words searched for are lit.
fn open_hit(mut app_state: Signal<AppState>, hit: &SearchHit, words: &str) {
    {
        let mut st = app_state.write();
        st.focus_message = hit.transfer;
        st.focus_words = crate::state::fold_for_search(words.trim());
    }
    open_chat(app_state, hit.peer.clone());
}

/// Scrolls the open chat to the message a search result named, and marks it for a moment.
pub(super) fn show_focused_message(id: u64) {
    let _ = document::eval(&format!(
        "setTimeout(function show(n = 40) {{
            const row = document.querySelector('[data-msg=\"{id}\"]');
            // An older message is drawn only once it is asked for.
            if (!row) {{ if (n > 0) setTimeout(() => show(n - 1), 50); return; }}
            // In a long message, to the words found in it.
            (row.querySelector('.find-mark, .find-hit') || row).scrollIntoView({{ block: 'center' }});
            row.classList.add('found');
            setTimeout(() => row.classList.remove('found'), 1600);
        }}, 120);"
    ));
}

/// Opens the search inside a chat, empty.
pub(super) fn open_chat_search(mut query: Signal<Option<String>>, mut at: Signal<usize>) {
    query.set(Some(String::new()));
    at.set(0);
    focus_field("chat-find");
}

/// Gives the keys to the field `id` once it is on screen: `autofocus` does not reach a field put
/// in after the page loaded.
pub(super) fn focus_field(id: &str) {
    let _ = document::eval(&format!(
        "(function tryFocus(n) {{
            const field = document.getElementById('{id}');
            if (field) field.focus();
            else if (n > 0) setTimeout(() => tryFocus(n - 1), 50);
        }})(20);"
    ));
}

/// The search inside one chat, in place of its top bar: the field, which match is shown out
/// of how many, and the arrows to the older and newer ones. Typing shows the newest match;
/// Enter goes to the older one, Shift+Enter to the newer one, Escape closes it.
#[component]
pub(super) fn ChatFindBar(
    app_state: Signal<AppState>,
    peer: String,
    mut query: Signal<Option<String>>,
    mut at: Signal<usize>,
    found: Vec<u64>,
) -> Element {
    let lang = app_state.read().lang;
    let typed = query().unwrap_or_default();
    let asked = typed.trim().chars().count() >= 2;
    let shown = at().min(found.len().saturating_sub(1));
    let count = match (asked, found.len()) {
        (false, _) => String::new(),
        (true, 0) => tr(lang, "search.nothing_found").to_string(),
        (true, total) => {
            lang.format("search.n_of_total", &[("n", (shown + 1).to_string()), ("total", total.to_string())])
        }
    };
    let older = found.clone();
    let newer = found.clone();
    let keys = found.clone();
    let mut step = move |ids: &[u64], by: isize| {
        if ids.is_empty() {
            return;
        }
        let now = at().min(ids.len() - 1) as isize;
        let next = (now + by).clamp(0, ids.len() as isize - 1) as usize;
        at.set(next);
        show_found_message(ids[next]);
    };
    let mut close = move || {
        query.set(None);
        clear_found_message();
    };
    rsx! {
        div { class: "chat-bar chat-find-bar", role: "search",
            button {
                class: "icon-btn",
                "data-back": "2",
                "data-chat-search-close": "",
                title: tr(lang, "search.close_search"),
                onclick: move |_| close(),
                Icon { name: Ic::Close }
            }
            input {
                class: "search-field",
                id: "chat-find",
                r#type: "search",
                autofocus: true,
                dir: "auto",
                placeholder: tr(lang, "search.search_in_chat"),
                "aria-label": tr(lang, "search.search_in_chat"),
                oninput: move |ev| {
                    let text = ev.value();
                    let ids = app_state.read().chat_search(&peer, &text);
                    // The newest match first, as the chat opens on its newest messages.
                    at.set(ids.len().saturating_sub(1));
                    match ids.last() {
                        Some(&id) => show_found_message(id),
                        None => clear_found_message(),
                    }
                    query.set(Some(text));
                },
                onkeydown: move |ev| match ev.key() {
                    Key::Enter => {
                        ev.prevent_default();
                        step(&keys, if ev.modifiers().shift() { 1 } else { -1 });
                    }
                    Key::Escape => close(),
                    _ => {}
                },
            }
            span { class: "find-count", "aria-live": "polite", "{count}" }
            button {
                class: "icon-btn",
                "data-find-older": "",
                disabled: found.is_empty() || shown == 0,
                title: tr(lang, "search.older_match"),
                "aria-label": tr(lang, "search.older_match"),
                onclick: move |_| step(&older, -1),
                Icon { name: Ic::Up }
            }
            button {
                class: "icon-btn",
                "data-find-newer": "",
                disabled: found.is_empty() || shown + 1 >= found.len(),
                title: tr(lang, "search.newer_match"),
                "aria-label": tr(lang, "search.newer_match"),
                onclick: move |_| step(&newer, 1),
                Icon { name: Ic::Down }
            }
        }
    }
}

/// Scrolls the chat to the match the search inside it shows, and keeps that message marked
/// until another match is shown or the search closes. The words found are lit as the chat
/// draws its texts (`mark_matches`).
fn show_found_message(id: u64) {
    let _ = document::eval(&format!(
        "window.glidesendFind = {id};
        setTimeout(function show(n = 40) {{
            // Another match was asked for, or the search closed, while this one was being drawn.
            if (window.glidesendFind !== {id}) return;
            for (const el of document.querySelectorAll('.bubble-row.found-now')) el.classList.remove('found-now');
            const row = document.querySelector('[data-msg=\"{id}\"]');
            if (!row) {{ if (n > 0) setTimeout(() => show(n - 1), 50); return; }}
            row.classList.add('found-now');
            // To the words found in it, which are lit a moment later; without them, to the message.
            const mark = row.querySelector('.find-mark, .find-hit');
            if (!mark && n > 30) {{ setTimeout(() => show(n - 1), 50); return; }}
            (mark || row).scrollIntoView({{ block: 'center', behavior: 'smooth' }});
        }}, 30);"
    ));
}

/// Takes the mark off the message the search inside a chat showed.
fn clear_found_message() {
    let _ = document::eval(
        "window.glidesendFind = null;
        for (const el of document.querySelectorAll('.bubble-row.found-now')) el.classList.remove('found-now');",
    );
}
