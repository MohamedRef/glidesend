//! Settings, What's new, battery help, updates, the crash note and the log.

use super::*;
use crate::state::{fold_for_search, SettingsPage};

/// What the search in Settings looks for, folded as chats' search does ([`fold_for_search`]). Inside it, an entry that does not
/// hold those words in its name or its line hides, and so does a card left with none.
#[derive(Clone, PartialEq)]
pub(super) struct SettingsFilter(pub String);

/// Whether an entry named by `words` shows under the search in Settings, if any.
fn matches_filter(words: &[&str]) -> bool {
    match try_consume_context::<SettingsFilter>() {
        Some(SettingsFilter(query)) if !query.is_empty() => {
            words.iter().any(|w| fold_for_search(w).contains(&query))
        }
        _ => true,
    }
}

/// A page's name in Settings.
pub(super) fn page_title(page: SettingsPage, lang: UiLang) -> &'static str {
    match page {
        SettingsPage::Appearance => tr(lang, "settings_tab.appearance"),
        SettingsPage::Notifications => tr(lang, "settings_tab.notifications"),
        SettingsPage::Receive => tr(lang, "settings_tab.receive"),
        SettingsPage::Send => tr(lang, "settings_tab.send"),
        SettingsPage::Device => tr(lang, "settings_tab.this_device"),
        SettingsPage::Updates => tr(lang, "settings_tab.updates"),
        SettingsPage::Advanced => tr(lang, "settings_tab.advanced"),
        SettingsPage::About => tr(lang, "settings_tab.about"),
    }
}

fn page_icon(page: SettingsPage) -> Ic {
    match page {
        SettingsPage::Appearance => Ic::Palette,
        SettingsPage::Notifications => Ic::Bell,
        SettingsPage::Receive => Ic::Download,
        SettingsPage::Send => Ic::Send,
        SettingsPage::Device if cfg!(any(target_os = "android", target_os = "ios")) => Ic::Mobile,
        SettingsPage::Device => Ic::Desktop,
        SettingsPage::Updates => Ic::Update,
        SettingsPage::Advanced => Ic::Tune,
        SettingsPage::About => Ic::Info,
    }
}

/// The line under a page's name in the list: what is on it.
fn page_about(page: SettingsPage, lang: UiLang) -> &'static str {
    match page {
        SettingsPage::Appearance => tr(lang, "settings_tab.appearance_about"),
        SettingsPage::Notifications if crate::background::AVAILABLE => {
            tr(lang, "settings_tab.notifications_about_computer")
        }
        SettingsPage::Notifications => tr(lang, "settings_tab.notifications_about"),
        SettingsPage::Receive => tr(lang, "settings_tab.receive_about"),
        SettingsPage::Send => tr(lang, "settings_tab.send_about"),
        SettingsPage::Device => tr(lang, "settings_tab.this_device_about"),
        SettingsPage::Updates if crate::update::offered() => tr(lang, "settings_tab.updates_about"),
        SettingsPage::Updates => tr(lang, "updates.what_changed_in_each_version"),
        SettingsPage::Advanced => tr(lang, "settings_tab.advanced_about"),
        SettingsPage::About => "",
    }
}

/// Whether an update waits for the person: found, coming down or ready to install.
pub(super) fn update_waiting(view: Option<&crate::update::View>) -> bool {
    use crate::update::View;
    matches!(
        view,
        Some(View::Available(_) | View::Ready { .. } | View::Downloading { .. } | View::Paused { .. })
    )
}

/// The pages this copy shows: Updates only where GlideSend updates itself (not from a store).
fn shown_pages() -> Vec<SettingsPage> {
    SettingsPage::ALL
        .into_iter()
        .filter(|p| *p != SettingsPage::Updates || crate::update::offered())
        .collect()
}

/// Settings: a search field and the list of pages; a page opens on its own (beside the list in a
/// wide window). While the search holds words, every page's matching entries show together.
#[component]
pub(super) fn SettingsTab(mut app_state: Signal<AppState>) -> Element {
    let mut query = use_signal(String::new);
    let (lang, open) = {
        let st = app_state.read();
        (st.lang, st.settings_page)
    };
    let pages = shown_pages();
    let shown = open.filter(|p| pages.contains(p)).unwrap_or(SettingsPage::Appearance);
    let words = fold_for_search(query.read().trim());
    let searching = !words.is_empty();
    let open_now = open.is_some() && !searching;

    rsx! {
        div { class: "tab list-view settings", "data-open": if open_now { "1" } else { "0" },
            div { class: "settings-nav",
                div { class: "title-large settings-title", {tr(lang, "common.settings")} }
                div { class: "settings-search",
                    Icon { name: Ic::Search, size: 20 }
                    input {
                        r#type: "search",
                        "data-settings-search": "1",
                        placeholder: tr(lang, "settings_tab.search_settings"),
                        "aria-label": tr(lang, "settings_tab.search_settings"),
                        value: "{query}",
                        oninput: move |ev| query.set(ev.value()),
                    }
                    if !query.read().is_empty() {
                        button {
                            class: "icon-btn settings-search-clear",
                            title: tr(lang, "search.close_search"),
                            "aria-label": tr(lang, "search.close_search"),
                            "data-back": "1",
                            onclick: move |_| query.set(String::new()),
                            Icon { name: Ic::Close, size: 20 }
                        }
                    }
                }
                if !searching {
                    nav { class: "card settings-pages",
                        for page in pages.clone() {
                            SettingsPageRow { key: "{page.as_str()}", app_state, page, current: page == shown }
                        }
                    }
                }
            }
            if searching {
                div { class: "settings-results", role: "region", "aria-label": tr(lang, "settings_tab.search_settings"),
                    for page in pages {
                        {
                            let title = page_title(page, lang);
                            // A page named by the words shows whole, also by the line under its name.
                            let named = [title, page_about(page, lang)]
                                .iter()
                                .any(|text| fold_for_search(text).contains(&words));
                            let filter = if named { String::new() } else { words.clone() };
                            rsx! {
                                div { key: "{page.as_str()}-{filter}", class: "settings-group",
                                    button { class: "settings-group-title",
                                        onclick: move |_| {
                                            query.set(String::new());
                                            app_state.write().settings_page = Some(page);
                                        },
                                        Icon { name: page_icon(page), size: 18 }
                                        span { "{title}" }
                                    }
                                    FilteredPage { app_state, page, filter }
                                }
                            }
                        }
                    }
                    div { class: "settings-empty muted", role: "status", {tr(lang, "search.nothing_found")} }
                }
            } else {
                div { class: "settings-page", key: "{shown.as_str()}", "data-page": shown.as_str(),
                    div { class: "settings-page-head",
                        button {
                            class: "icon-btn settings-back",
                            "data-back": if open_now { "1" } else { "" },
                            title: tr(lang, "chat_view.back"),
                            "aria-label": tr(lang, "chat_view.back"),
                            onclick: move |_| app_state.write().settings_page = None,
                            span { class: "flip-rtl", Icon { name: Ic::Back } }
                        }
                        div { class: "title-large", {page_title(shown, lang)} }
                    }
                    SettingsPageBody { app_state, page: shown }
                }
            }
        }
    }
}

/// One page in the list of Settings: its icon, name and what is on it.
#[component]
fn SettingsPageRow(mut app_state: Signal<AppState>, page: SettingsPage, current: bool) -> Element {
    let (lang, waiting) = {
        let st = app_state.read();
        (st.lang, page == SettingsPage::Updates && update_waiting(st.update.as_ref()))
    };
    let about = match page {
        SettingsPage::About => format!("GlideSend {APP_VERSION}"),
        SettingsPage::Device => app_state.read().self_info.alias.clone(),
        SettingsPage::Updates if waiting => tr(lang, "settings_tab.a_new_version_is_waiting").to_string(),
        _ => page_about(page, lang).to_string(),
    };
    rsx! {
        button {
            class: if current { "settings-page-row current" } else { "settings-page-row" },
            "data-settings-page": page.as_str(),
            "aria-current": if current { "page" } else { "false" },
            onclick: move |_| app_state.write().settings_page = Some(page),
            span { class: "settings-page-icon",
                Icon { name: page_icon(page), size: 22 }
                if waiting {
                    span { class: "update-dot" }
                }
            }
            span { class: "settings-page-text",
                span { class: "settings-page-name", {page_title(page, lang)} }
                span { class: "body-small muted", "{about}" }
            }
            span { class: "settings-page-go flip-rtl", Icon { name: Ic::ChevronForward, size: 20 } }
        }
    }
}

/// A page under the search: only its entries that hold `filter` (all of them when it is empty).
#[component]
fn FilteredPage(app_state: Signal<AppState>, page: SettingsPage, filter: String) -> Element {
    use_context_provider(|| SettingsFilter(filter.clone()));
    rsx! {
        SettingsPageBody { app_state, page }
    }
}

#[component]
fn SettingsPageBody(app_state: Signal<AppState>, page: SettingsPage) -> Element {
    match page {
        SettingsPage::Appearance => rsx! { AppearancePage { app_state } },
        SettingsPage::Notifications => rsx! { NotificationsPage { app_state } },
        SettingsPage::Receive => rsx! { ReceivePage { app_state } },
        SettingsPage::Send => rsx! { SendPage { app_state } },
        SettingsPage::Device => rsx! { DevicePage { app_state } },
        SettingsPage::Updates => rsx! {
            if crate::update::offered() {
                Searchable {
                    words: vec![
                        tr(app_state.read().lang, "settings_tab.updates").to_string(),
                        tr(app_state.read().lang, "updates.automatic").to_string(),
                        tr(app_state.read().lang, "settings_tab.check_now").to_string(),
                    ],
                    UpdatePanel { app_state }
                }
            }
            Searchable {
                words: vec![
                    tr(app_state.read().lang, "updates.version_history").to_string(),
                    tr(app_state.read().lang, "common.whats_new").to_string(),
                    "GitHub".to_string(),
                ],
                VersionHistory { app_state }
            }
        },
        SettingsPage::Advanced => rsx! { AdvancedPage { app_state } },
        SettingsPage::About => rsx! { AboutPage { app_state } },
    }
}

/// Shows its children only when `words` match the search in Settings (see [`SettingsFilter`]).
#[component]
pub(super) fn Searchable(words: Vec<String>, children: Element) -> Element {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    if !matches_filter(&words) {
        return rsx! {};
    }
    rsx! {
        div { class: "settings-hit", {children} }
    }
}

/// Every release on a timeline, newest first: its version, when it came out, its changes, and
/// links to its release page, its code and what changed in the code on GitHub. The newest is
/// open; the others open on a tap.
#[component]
fn VersionHistory(app_state: Signal<AppState>) -> Element {
    let mut toggled = use_signal(HashSet::<u32>::new);
    let mut all = use_signal(|| false);
    let lang = app_state.read().lang;
    let today = local_day(crate::state::unix_now());
    let notes = crate::whatsnew::history().notes;
    let count = notes.len();
    const FIRST: usize = 8;
    let shown = if all() { count } else { count.min(FIRST) };
    let flipped = toggled.read().clone();
    rsx! {
        div { class: "card settings-section version-history", "data-version-history": "1",
            div { class: "title-medium settings-section-title", {tr(lang, "updates.version_history")} }
            ol { class: "timeline",
                for (i , note) in notes.iter().take(shown).enumerate() {
                    {
                        let code = note.code;
                        let open = (i == 0) != flipped.contains(&code);
                        let installed = note.version == APP_VERSION;
                        let changes = note.changes(lang);
                        let date = note
                            .ymd()
                            .and_then(|(y, m, d)| {
                                let secs = u64::try_from(days_from_civil(y, m, d)).ok()? * 86_400 + 43_200;
                                Some(day_label(local_day(secs)?, today?, lang))
                            })
                            .unwrap_or_default();
                        let links = crate::whatsnew::links(note, &notes);
                        rsx! {
                            li { key: "{code}", class: if open { "timeline-item open" } else { "timeline-item" },
                                span { class: if installed { "timeline-node current" } else { "timeline-node" } }
                                button {
                                    class: "timeline-head",
                                    "aria-expanded": if open { "true" } else { "false" },
                                    onclick: move |_| {
                                        let mut set = toggled.write();
                                        if !set.remove(&code) {
                                            set.insert(code);
                                        }
                                    },
                                    span { class: "timeline-title",
                                        span { class: "timeline-version", dir: "ltr", "{note.version}" }
                                        if installed {
                                            span { class: "timeline-badge", {tr(lang, "updates.installed")} }
                                        }
                                    }
                                    if !date.is_empty() {
                                        span { class: "body-small muted", "{date}" }
                                    }
                                }
                                if open {
                                    ul { class: "timeline-changes",
                                        for change in changes {
                                            li { "{change}" }
                                        }
                                    }
                                    if let Some(links) = links {
                                        div { class: "timeline-links",
                                            button { class: "link-chip", "data-release-page": "{note.version}",
                                                onclick: { let url = links.release.clone(); move |_| { crate::platform::open_link(&url); } },
                                                Icon { name: Ic::Link, size: 16 }
                                                {tr(lang, "updates.release_page")}
                                            }
                                            button { class: "link-chip", "data-source": "{note.version}",
                                                onclick: { let url = links.source.clone(); move |_| { crate::platform::open_link(&url); } },
                                                Icon { name: Ic::Terminal, size: 16 }
                                                {tr(lang, "updates.source_code")}
                                            }
                                            if let Some(changes) = links.changes {
                                                button { class: "link-chip", "data-code-changes": "{note.version}",
                                                    onclick: { let url = changes.clone(); move |_| { crate::platform::open_link(&url); } },
                                                    Icon { name: Ic::Sync, size: 16 }
                                                    {tr(lang, "updates.code_changes")}
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if count > FIRST {
                button { class: "text-btn timeline-more", onclick: move |_| all.toggle(),
                    if all() {
                        {tr(lang, "updates.show_fewer")}
                    } else {
                        {lang.format("updates.show_all_n", &[("count", count.to_string())])}
                    }
                }
            }
            button { class: "text-btn timeline-all", onclick: { let url = crate::whatsnew::REPO.to_string() + "/releases"; move |_| { crate::platform::open_link(&url); } },
                {tr(lang, "updates.all_releases_on_github")}
            }
        }
    }
}

#[component]
fn AppearancePage(mut app_state: Signal<AppState>) -> Element {
    let st = app_state.read();
    let lang = st.lang;
    let lang_choice = st.lang_choice;
    let theme = st.theme;
    let accent = st.accent;
    drop(st);
    rsx! {
            SettingsSection {
                SettingsEntry { label: tr(lang, "settings_tab.brightness"),
                    choices: vec![tr(lang, "settings_tab.light"), tr(lang, "settings_tab.dark")],
                    select {
                        class: "dropdown",
                        "aria-label": tr(lang, "settings_tab.brightness"),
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
                    choices: UiAccent::ALL.iter().map(|a| accent_label(lang, *a)).collect(),
                    description: if cfg!(target_os = "android") {
                        Some(tr(lang, "settings_tab.color_icon_note"))
                    } else if cfg!(target_os = "macos") {
                        Some(tr(lang, "settings_tab.color_dock_note"))
                    } else {
                        None
                    },
                    select {
                        class: "dropdown",
                        "aria-label": tr(lang, "settings_tab.color"),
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
                        "aria-label": tr(lang, "settings_tab.language"),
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
            }
        }
}

#[component]
fn NotificationsPage(mut app_state: Signal<AppState>) -> Element {
    // Computers: keep running with the window closed, and start at login (background.rs).
    let mut keep_running = use_signal(|| crate::background::keep_running(&app_state.peek().config_dir));
    let mut start_at_login = use_signal(|| crate::background::start_at_login(&app_state.peek().config_dir));
    let st = app_state.read();
    let lang = st.lang;
    let notifications = st.notifications;
    let note_style = st.note_style;
    let note_popup = st.note_popup;
    drop(st);
    rsx! {
            SettingsSection {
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
                        choices: NoteStyle::ALL.iter().map(|s| note_style_name(*s, lang)).collect(),
                        description: note_style_hint(note_style, lang),
                        select {
                            class: "dropdown",
                            "data-note-style": "",
                            "aria-label": tr(lang, "settings_tab.notification_style"),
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
            if crate::background::AVAILABLE {
                SettingsSection { title: tr(lang, "settings_tab.in_the_background"),
                    BooleanEntry {
                        label: tr(lang, "settings_tab.keep_running_in_the_background"),
                        description: tr(lang, "settings_tab.receives_with_the_window_closed"),
                        value: keep_running(),
                        on_change: move |v: bool| {
                            let dir = app_state.peek().config_dir.clone();
                            // Keep both switches on if the system refuses to remove the login entry.
                            if !v && start_at_login() {
                                if !crate::background::set_start_at_login(&dir, false) {
                                    app_state.write().status_banner =
                                        Some(tr(lang, "settings_tab.could_not_change_start_at_login").to_string());
                                    return;
                                }
                                start_at_login.set(false);
                            }
                            crate::background::set_keep_running(&dir, v);
                            keep_running.set(v);
                        },
                    }
                    BooleanEntry {
                        label: tr(lang, "settings_tab.start_when_you_log_in"),
                        description: tr(lang, "settings_tab.opens_in_the_background_ready"),
                        value: start_at_login(),
                        on_change: move |v: bool| {
                            let dir = app_state.peek().config_dir.clone();
                            if crate::background::set_start_at_login(&dir, v) {
                                start_at_login.set(v);
                                if v {
                                    keep_running.set(true);
                                }
                            } else {
                                app_state.write().status_banner =
                                    Some(tr(lang, "settings_tab.could_not_change_start_at_login").to_string());
                            }
                        },
                    }
                }
            }
        }
}

#[component]
fn ReceivePage(mut app_state: Signal<AppState>) -> Element {
    let initial_pin = app_state.read().receive_pin.clone().unwrap_or_default();
    let mut pin_draft = use_signal(move || initial_pin);
    let st = app_state.read();
    let lang = st.lang;
    let quick_save = st.quick_save;
    let any_trusted = !st.trusted.is_empty();
    let save_to_gallery = st.save_to_gallery;
    let sort_by_type = st.sort_by_type;
    let receive_link = st.receive_link;
    let keep_history = st.keep_history;
    let dest = st.destination_dir.clone();
    let picked_folder = st.save_folder.is_some();
    let inside_app = st.saves_inside_app();
    let away = st
        .save_folder_away
        .as_ref()
        .map(|picked| crate::savefolder::away_text(picked, &st.default_destination, lang));
    drop(st);

    let dest_name = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| dest.display().to_string());
    let dest_full = dest.display().to_string();
    let dest_label = if picked_folder {
        dest_name
    } else if inside_app {
        tr(lang, "settings_tab.inside_glidesend").to_string()
    } else {
        tr(lang, "common.downloads").to_string()
    };
    rsx! {
            SettingsSection {
                SettingsEntry {
                    label: tr(lang, "common.quick_save"),
                    description: quick_save_hint(quick_save, any_trusted, lang),
                    select {
                        class: "dropdown",
                        "aria-label": tr(lang, "common.quick_save"),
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
                SettingsEntry {
                    label: "PIN",
                    description: tr(lang, "settings_tab.empty_no_pin"),
                    input {
                        class: "filled-field center",
                        "aria-label": "PIN",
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
                BooleanEntry {
                    label: tr(lang, "common.receive_via_link"),
                    description: tr(lang, "settings_tab.receive_via_link_about"),
                    value: receive_link,
                    on_change: move |v: bool| set_receive_link(app_state, v),
                }
                BooleanEntry {
                    label: tr(lang, "settings_tab.save_to_history"),
                    description: tr(lang, "settings_tab.save_to_history_about"),
                    value: keep_history,
                    on_change: move |v: bool| {
                        let mut st = app_state.write();
                        st.keep_history = v;
                        save_pref(&st.config_dir, "keep_history", if v { "on" } else { "off" });
                        save_history(&st);
                        crate::drafts::set_keep(v);
                    },
                }
            }
            SettingsSection { title: tr(lang, "settings_tab.where_files_go"),
                Searchable { words: vec![tr(lang, "settings_tab.save_to").to_string(), dest_full.clone()],
                    div { class: "settings-entry",
                        div { class: "settings-entry-text",
                            div { {tr(lang, "settings_tab.save_to")} }
                            div { class: "body-small muted save-to-path", dir: "ltr", "{dest_full}" }
                            if let Some(away) = &away {
                                div { class: "body-small save-to-away", role: "status", "{away}" }
                            }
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
                            if picked_folder || away.is_some() {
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
                if crate::platform::CAN_SORT_BY_TYPE {
                    BooleanEntry {
                        label: tr(lang, "settings_tab.sort_received_files_by_type"),
                        description: if picked_folder {
                            tr(lang, "settings_tab.files_stay_in_the_folder_you_picked")
                        } else {
                            tr(lang, "settings_tab.photos_videos_music_and_documents_go")
                        },
                        disabled: picked_folder,
                        value: sort_by_type && !picked_folder,
                        on_change: move |v: bool| {
                            let dir = {
                                let mut s = app_state.write();
                                s.sort_by_type = v;
                                s.config_dir.clone()
                            };
                            save_pref(&dir, "sort_by_type", if v { "on" } else { "off" });
                        },
                    }
                }
            }
        }
}

#[component]
fn SendPage(mut app_state: Signal<AppState>) -> Element {
    let st = app_state.read();
    let lang = st.lang;
    let checksum_on = st.is_checksum_enabled();
    let parallel = st.tuning.parallel_files;
    let smaller_photos = st.smaller_photos;
    let shortcut_peer = st.shortcut_peer.clone().unwrap_or_default();
    // The devices the send shortcut can send to: those here now and those met before.
    let mut shortcut_devices: Vec<(String, String)> =
        st.peers.keys().chain(st.contacts.keys()).map(|key| (key.clone(), st.alias_of(key))).collect();
    shortcut_devices.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()).then(a.0.cmp(&b.0)));
    shortcut_devices.dedup_by(|a, b| a.0 == b.0);
    if !shortcut_peer.is_empty() && !shortcut_devices.iter().any(|(k, _)| *k == shortcut_peer) {
        shortcut_devices.push((shortcut_peer.clone(), st.alias_of(&shortcut_peer)));
    }
    drop(st);
    let shortcut_about =
        lang.format("settings_tab.send_shortcut_about", &[("key", crate::shortcut::label())]);
    rsx! {
            SettingsSection {
                if crate::shortcut::available() {
                    Searchable { words: vec![tr(lang, "settings_tab.send_shortcut").to_string(), shortcut_about.clone()],
                        div { class: "settings-entry",
                            div { class: "settings-entry-text",
                                div { {tr(lang, "settings_tab.send_shortcut")} }
                                div { class: "body-small muted",
                                    "{shortcut_about}"
                                }
                            }
                            div { class: "settings-entry-control",
                            select {
                                class: "dropdown",
                                "aria-label": tr(lang, "settings_tab.send_shortcut"),
    value: "{shortcut_peer}",
                                onchange: move |ev| {
                                    let picked = ev.value();
                                    let mut st = app_state.write();
                                    st.shortcut_peer = (!picked.is_empty()).then(|| picked.clone());
                                    save_pref(&st.config_dir, "shortcut_peer", &picked);
                                },
                                option { value: "", selected: shortcut_peer.is_empty(), {tr(lang, "settings_tab.off")} }
                                for (key , alias) in shortcut_devices {
                                    option { value: "{key}", selected: key == shortcut_peer, "{alias}" }
                                }
                            }
                            }
                        }
                    }
                }
                BooleanEntry {
                    label: tr(lang, "settings_tab.smaller_photos"),
                    description: tr(lang, "settings_tab.smaller_photos_about"),
                    value: smaller_photos,
                    on_change: move |v: bool| {
                        let dir = {
                            let mut s = app_state.write();
                            s.smaller_photos = v;
                            s.config_dir.clone()
                        };
                        save_pref(&dir, "smaller_photos", if v { "on" } else { "off" });
                    },
                }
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
                        "aria-label": tr(lang, "settings_tab.parallel_uploads"),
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
        }
}

#[component]
fn DevicePage(mut app_state: Signal<AppState>) -> Element {
    // The field holds a typed name; the device's own name shows as its placeholder.
    let (initial_alias, own_name) = {
        let st = app_state.read();
        let typed =
            if st.self_info.alias != st.own_name { st.self_info.alias.clone() } else { String::new() };
        (typed, st.own_name.clone())
    };
    let mut alias_draft = use_signal(move || initial_alias);
    let st = app_state.read();
    let lang = st.lang;
    let device_type = st.self_info.device_type;
    let device_model_now = st.self_info.device_model.clone().unwrap_or_default();
    let https = st.is_https();
    let port = st.self_info.port;
    drop(st);
    rsx! {
            SettingsSection {
                SettingsEntry { label: tr(lang, "settings_tab.alias"),
                    // Empty goes back to the device's own name, shown as the placeholder.
                    input {
                        class: "filled-field center",
                        dir: "auto",
    "aria-label": tr(lang, "settings_tab.alias"),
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
                        "aria-label": tr(lang, "settings_tab.device_type"),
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
                        dir: "auto",
    "aria-label": tr(lang, "settings_tab.device_model"),
    initial_value: "{device_model_now}",
                        onchange: move |ev| set_device(app_state, None, Some(ev.value())),
                    }
                }
                SettingsEntry { label: tr(lang, "settings_tab.port"),
                    div { class: "value-box", "{port}" }
                }
                BooleanEntry { label: tr(lang, "settings_tab.encryption"), value: https, disabled: true, on_change: move |_| {} }
            }
        }
}

#[component]
fn AdvancedPage(mut app_state: Signal<AppState>) -> Element {
    let st = app_state.read();
    let lang = st.lang;
    let developer = st.developer;
    drop(st);
    rsx! {
        SettingsSection {
            SettingsEntry {
                label: tr(lang, "common.log"),
                description: tr(lang, "settings_tab.everything_glidesend_did_to_find_what"),
                button {
                    class: "text-btn",
                    "data-diag": "1",
    "aria-label": named_show(lang, "common.log"),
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
    "aria-label": named_show(lang, "common.battery_log"),
                            onclick: move |_| app_state.write().battery_open = true,
                            {tr(lang, "settings_tab.show")}
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn AboutPage(mut app_state: Signal<AppState>) -> Element {
    let lang = app_state.read().lang;
    rsx! {
        SettingsSection {
            AboutEntry { app_state }
            SettingsEntry { label: "GitHub", description: Some("github.com/MohamedRef/glidesend"),
                button {
                    class: "text-btn",
                    "aria-label": format!("GitHub: {}", tr(lang, "settings_tab.show")),
                    onclick: move |_| {
                        crate::platform::open_link(crate::whatsnew::REPO);
                    },
                    {tr(lang, "settings_tab.show")}
                }
            }
            SettingsEntry { label: tr(lang, "common.whats_new"),
                button {
                    class: "text-btn",
                    "data-whats-new": "1",
    "aria-label": named_show(lang, "common.whats_new"),
                    onclick: move |_| app_state.write().whats_new = Some(crate::whatsnew::history()),
                    {tr(lang, "settings_tab.show")}
                }
            }
            SettingsEntry { label: tr(lang, "settings_tab.walkthrough"),
                button {
                    class: "text-btn",
                    "aria-label": named_show(lang, "settings_tab.walkthrough"),
                    onclick: move |_| {
                        let mut st = app_state.write();
                        st.tab = ActiveTab::Devices;
                        st.open_chat = None;
                        st.tour = Some(0);
                    },
                    {tr(lang, "settings_tab.show")}
                }
            }
        }
    }
}

#[component]
pub(super) fn SettingsSection(#[props(default)] title: Option<&'static str>, children: Element) -> Element {
    rsx! {
        div { class: "card settings-section",
            if let Some(title) = title {
                div { class: "title-medium settings-section-title", "{title}" }
            }
            {children}
        }
    }
}

/// A color's name in Settings › General › Color.
pub(super) fn accent_label(lang: UiLang, accent: UiAccent) -> &'static str {
    match accent {
        UiAccent::Indigo => tr(lang, "settings_tab.indigo"),
        UiAccent::Teal => tr(lang, "settings_tab.teal"),
        UiAccent::Coral => tr(lang, "settings_tab.coral"),
    }
}

/// Settings › About, the app's version. Held down (or right-clicked), it opens the log, so that
/// it can be found quickly when something went wrong.
#[component]
pub(super) fn AboutEntry(mut app_state: Signal<AppState>) -> Element {
    let lang = app_state.read().lang;
    let mut press = use_signal(|| 0u64);
    if !matches_filter(&[tr(lang, "settings_tab.about"), "GlideSend", APP_VERSION]) {
        return rsx! {};
    }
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
pub(super) fn SettingsEntry(
    label: &'static str,
    description: Option<&'static str>,
    /// What can be chosen in it, for the search.
    #[props(default)]
    choices: Vec<&'static str>,
    children: Element,
) -> Element {
    let mut words = choices;
    words.extend([label, description.unwrap_or_default()]);
    if !matches_filter(&words) {
        return rsx! {};
    }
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

/// What a screen reader says for a row's Show button: several rows have one, so it names its row.
fn named_show(lang: UiLang, row: &'static str) -> String {
    format!("{}: {}", tr(lang, row), tr(lang, "settings_tab.show"))
}

#[component]
pub(super) fn BooleanEntry(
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
pub(super) fn note_style_name(style: NoteStyle, lang: UiLang) -> &'static str {
    match style {
        NoteStyle::Detailed => tr(lang, "note_style_name.detailed"),
        NoteStyle::Compact => tr(lang, "note_style_name.compact"),
        NoteStyle::Minimal => tr(lang, "note_style_name.minimal"),
        NoteStyle::Private => tr(lang, "note_style_name.private"),
    }
}

/// What a notification in `style` tells, under its name in Settings.
pub(super) fn note_style_hint(style: NoteStyle, lang: UiLang) -> &'static str {
    match style {
        NoteStyle::Detailed => tr(lang, "note_style_hint.who_sent_it_file_names_and"),
        NoteStyle::Compact => tr(lang, "note_style_hint.who_sent_it_and_one_short"),
        NoteStyle::Minimal => tr(lang, "note_style_hint.who_sent_what_without_names_or"),
        NoteStyle::Private => tr(lang, "note_style_hint.only_that_something_came_not_who"),
    }
}

/// The last part of a folder's path, to name it in a line.
pub(super) fn folder_name(dir: &std::path::Path) -> String {
    dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| dir.display().to_string())
}

/// "Save to" on a request: the folder picker, then this request alone goes to the folder picked,
/// and its free space is the one that counts.
pub(super) async fn pick_request_folder(app_state: Signal<AppState>, id: u64) {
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

/// "Folder for its files" in a chat's menu: the folder picker, then what the device sends goes
/// to the folder picked.
pub(super) async fn pick_device_folder(mut app_state: Signal<AppState>, key: String) {
    use crate::savefolder::Pick;
    match crate::savefolder::pick().await {
        Pick::Folder(picked) => {
            let tried = picked.clone();
            let takes = tokio::task::spawn_blocking(move || crate::savefolder::takes_files(&tried)).await;
            if takes.unwrap_or(true) {
                crate::actions::set_device_folder(app_state, &key, Some(picked));
            } else {
                let mut st = app_state.write();
                let said = crate::savefolder::away_text(&picked, &st.destination_dir, st.lang);
                st.status_banner = Some(said);
            }
        }
        Pick::Nothing => {}
        Pick::Unsupported => unsupported_folder(app_state),
    }
}

/// Takes request `id` into `picked` with `room` free there; `None` goes back to the usual folder.
pub(super) fn set_request_folder(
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
            t.save_to = Some((picked.clone(), usual_room));
            crate::savefolder::note_used(&st.config_dir, &picked);
        }
        None => t.room = usual_room,
    }
}

pub(super) fn unsupported_folder(mut app_state: Signal<AppState>) {
    let lang = app_state.read().lang;
    app_state.write().status_banner =
        Some(tr(lang, "unsupported_folder.pick_a_folder_on_this_devices").to_string());
}

/// Settings → Save to: the system folder picker, then received files go to the folder picked.
pub(super) async fn change_save_folder(mut app_state: Signal<AppState>) {
    use crate::savefolder::Pick;
    match crate::savefolder::pick().await {
        Pick::Folder(picked) => {
            let tried = picked.clone();
            let takes = tokio::task::spawn_blocking(move || crate::savefolder::takes_files(&tried)).await;
            if takes.unwrap_or(true) {
                set_save_folder(app_state, Some(picked));
            } else {
                let mut st = app_state.write();
                let said = crate::savefolder::away_text(&picked, &st.destination_dir, st.lang);
                st.status_banner = Some(said);
            }
        }
        Pick::Nothing => {}
        Pick::Unsupported => unsupported_folder(app_state),
    }
}

/// Saves received files to `picked` (the default folder for `None`) from the next transfer on;
/// transfers under way finish where they started.
pub(super) fn set_save_folder(mut app_state: Signal<AppState>, picked: Option<crate::savefolder::Picked>) {
    let (server, folder) = {
        let mut st = app_state.write();
        st.destination_dir =
            picked.as_ref().map_or_else(|| st.default_destination.clone(), |p| p.dir.clone());
        crate::savefolder::store(&st.config_dir, picked.as_ref());
        // The files saved in the folder used until now still open through it.
        let until_now = st.save_folder.clone();
        for folder in until_now.iter().chain(&picked) {
            crate::savefolder::note_used(&st.config_dir, folder);
        }
        st.earlier_folders.extend(until_now);
        let tree = picked.as_ref().and_then(|p| p.tree.as_deref());
        let folder = crate::savefolder::folder(&st.destination_dir, tree);
        st.save_folder = picked;
        st.save_folder_away = None;
        (st.server_handle.clone(), folder)
    };
    if let Some(server) = server {
        crate::actions::spawn_detached(async move { server.update_folder(folder).await });
    }
    // Back to Downloads, which Android 10 and older may not have allowed yet.
    crate::actions::save_into_downloads(app_state, true);
}

/// Moves to the default folder when the picked one is gone (its drive was unplugged), and back
/// once it is there again. The pick itself stays.
pub async fn follow_save_folder(mut app_state: Signal<AppState>) {
    let (picked, away) = {
        let st = app_state.peek();
        match (&st.save_folder, &st.save_folder_away) {
            (Some(picked), _) => (picked.clone(), false),
            (None, Some(picked)) => (picked.clone(), true),
            (None, None) => return,
        }
    };
    let tried = picked.clone();
    // A drive that is going away can take long to answer.
    let Ok(there) = tokio::task::spawn_blocking(move || crate::savefolder::usable(&tried)).await else {
        return;
    };
    if there != away {
        return;
    }
    let (server, folder) = {
        let mut st = app_state.write();
        // Changed in Settings meanwhile.
        if st.save_folder.as_ref().or(st.save_folder_away.as_ref()) != Some(&picked) {
            return;
        }
        if there {
            tracing::info!("the picked save folder is back");
            st.destination_dir = picked.dir.clone();
            st.save_folder_away = None;
            st.save_folder = Some(picked);
        } else {
            tracing::warn!("the picked save folder is gone: files go to the default one");
            let said = crate::savefolder::away_text(&picked, &st.default_destination, st.lang);
            st.status_banner = Some(said);
            st.destination_dir = st.default_destination.clone();
            st.save_folder = None;
            st.save_folder_away = Some(picked);
        }
        let tree = st.save_folder.as_ref().and_then(|p| p.tree.clone());
        (st.server_handle.clone(), crate::savefolder::folder(&st.destination_dir, tree.as_deref()))
    };
    if let Some(server) = server {
        server.update_folder(folder).await;
    }
}

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

/// "What's new": the notes of the releases since the version that ran before (after an update),
/// or of every release (from Settings), on a timeline, newest first. The newest is open; a tap on
/// a release opens or folds it.
#[component]
pub(super) fn WhatsNewDialog(mut app_state: Signal<AppState>) -> Element {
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
pub(super) fn BatteryDialog(mut app_state: Signal<AppState>) -> Element {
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

/// Root-scoped, so a tab switch never cancels a check. No background service or wake lock.
pub(crate) async fn scheduled_updates(mut app_state: Signal<AppState>) {
    use crate::update::{self, SCHEDULE_CHANGED};
    let offered = update::offered();
    if !offered {
        return;
    }
    let dir = app_state.peek().config_dir.clone();
    let asked = crate::load_pref(&dir, update::ASKED_PERMISSION).and_then(|at| at.parse::<u64>().ok());
    if let Some(asked) = asked {
        save_pref(&dir, update::ASKED_PERMISSION, "");
        if update::now().saturating_sub(asked) < 15 * 60 {
            {
                let mut st = app_state.write();
                st.tab = ActiveTab::Settings;
                st.settings_page = Some(SettingsPage::Updates);
            }
            check_for_update(app_state, true);
        }
    }
    let initial = app_state.peek().update_schedule;
    if initial == update::Schedule::EachLaunch {
        check_for_update(app_state, true);
    }
    loop {
        let schedule = app_state.peek().update_schedule;
        let last = app_state.peek().update_checked;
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

pub(super) fn check_for_update(mut app_state: Signal<AppState>, automatic: bool) {
    use crate::update::{self, View};
    if !update::offered() || !update::can_check(app_state.peek().update.as_ref()) {
        return;
    }
    let dir = app_state.peek().config_dir.clone();
    let previous = {
        let mut st = app_state.write();
        st.update_unanswered = false;
        st.update.replace(View::Checking)
    };
    crate::actions::spawn_detached(async move {
        let mut unanswered = false;
        let answer = update::check().await;
        // Only an answer counts as a check: one that failed (no network yet after waking up) is
        // due again within the hour, not a day or a week later.
        if answer.is_ok() {
            let now = update::now();
            save_pref(&dir, update::LAST_CHECK, &now.to_string());
            app_state.write().update_checked = Some(now);
        }
        let view = match answer {
            Ok(None) => Some(View::UpToDate),
            Ok(Some(release)) => {
                let cached = if let Some(file) = &release.file {
                    update::transfer::cached(&dir.join(update::UPDATES_DIR), file).await
                } else {
                    None
                };
                Some(match cached {
                    Some(result) => update::after_download(release, Ok(result)),
                    None => View::Available(release),
                })
            }
            Err(_) if automatic => previous,
            Err(_) if update::holds_update(previous.as_ref()) => {
                unanswered = true;
                previous
            }
            Err(failure) => Some(View::Failed(failure)),
        };
        let mut st = app_state.write();
        st.update_unanswered = unanswered;
        st.update = view;
    });
}

/// Whether this copy can put `release` in place by itself; else its page is offered.
pub(super) fn can_update_to(release: &crate::update::Release) -> bool {
    release.file.as_ref().is_some_and(|f| f.sha256.is_some())
        && crate::update::this_install() != crate::update::Install::Unknown
}

/// Downloads `release`, or the newer one that came out since it was found: never an old version
/// that would need another update right away.
/// The root owns the transfer, including retries, even while the settings page is gone.
pub(super) fn start_update(mut app_state: Signal<AppState>, release: crate::update::Release) {
    use crate::update::{self, View};
    if !update::offered() || !can_update_to(&release) {
        return;
    }
    let (control, stopped) = tokio::sync::oneshot::channel();
    let dir = {
        let mut st = app_state.write();
        let got = match st.update.as_ref() {
            Some(View::Available(r)) if r == &release => 0,
            Some(View::Paused { release: r, got, .. }) if r == &release => *got,
            _ => return,
        };
        st.update_unanswered = false;
        st.update_control = Some(control);
        st.update = Some(View::Downloading { release: release.clone(), got, retry: 0 });
        crate::actions::sync_transfer_service(&st);
        st.config_dir.join(update::UPDATES_DIR)
    };
    crate::actions::spawn_detached(async move {
        let offered = release;
        let release = update::newest(offered.clone()).await;
        let Some(file) = release.file.clone() else { return };
        if release != offered {
            if let Some(old) = offered.file.as_ref().filter(|old| old.sha256 != file.sha256) {
                let _ = update::transfer::discard(&dir, old);
            }
            app_state.write().update = Some(View::Downloading { release: release.clone(), got: 0, retry: 0 });
        }
        let mut shown = None;
        let mut last = Instant::now();
        let result = update::transfer::download(&file, &dir, stopped, |got, retry| {
            let status = (update::percent(got, file.size), retry);
            if shown != Some(status) || last.elapsed() >= Duration::from_millis(400) {
                shown = Some(status);
                last = Instant::now();
                if let Some(View::Downloading { got: bytes, retry: attempt, .. }) =
                    app_state.write().update.as_mut()
                {
                    *bytes = got;
                    *attempt = retry;
                }
            }
        })
        .await;
        let mut st = app_state.write();
        st.update_control = None;
        st.update = Some(update::after_download(release, result));
        crate::actions::sync_transfer_service(&st);
    });
}

fn control_update(mut app_state: Signal<AppState>, action: crate::update::transfer::Control) {
    use crate::update::{self, transfer::Control, View};
    let mut st = app_state.write();
    if let Some(control) = st.update_control.take() {
        let _ = control.send(action);
    } else if let Some(View::Paused { release, .. }) = &st.update {
        if action == Control::Cancel {
            let Some(file) = &release.file else { return };
            st.update =
                Some(match update::transfer::discard(&st.config_dir.join(update::UPDATES_DIR), file) {
                    Ok(()) => View::Available(release.clone()),
                    Err(err) => View::Failed(err),
                });
        }
    }
}

/// Only an explicit Install action may restart the app or open the system installer.
pub(super) fn install_update(
    mut app_state: Signal<AppState>,
    release: crate::update::Release,
    path: PathBuf,
) {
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
                crate::drafts::flush();
                glidesend_core::leftovers::finish(Duration::from_secs(2));
                crate::keep::settle(Duration::from_secs(3));
                std::process::exit(0);
            }
            Ok(Done::Handed) => View::Handed(release),
            Ok(Done::NeedsPermission) => {
                // Android closes GlideSend as the permission is given: the next start comes back
                // to this page (scheduled_updates).
                let dir = app_state.peek().config_dir.clone();
                save_pref(&dir, crate::update::ASKED_PERMISSION, &crate::update::now().to_string());
                View::Ready { release, file: path, needs_permission: true }
            }
            Err(failure) => View::Failed(failure),
        };
        app_state.write().update = Some(view);
    });
}

/// Linux, after the system's installer: quits, and the program now installed opens.
fn restart_after_installer(mut app_state: Signal<AppState>) {
    match crate::update::reopen() {
        Ok(_) => {
            tracing::info!("update: quitting for the installed GlideSend");
            crate::drafts::flush();
            crate::keep::settle(Duration::from_secs(3));
            std::process::exit(0);
        }
        Err(failure) => app_state.write().update = Some(crate::update::View::Failed(failure)),
    }
}

pub(super) fn schedule_label(schedule: crate::update::Schedule, lang: UiLang) -> String {
    use crate::update::Schedule::*;
    match schedule {
        Off => tr(lang, "settings_tab.off").to_owned(),
        EachLaunch => tr(lang, "updates.on_launch").to_owned(),
        Daily => tr(lang, "updates.daily").to_owned(),
        Weekly => tr(lang, "updates.weekly").to_owned(),
        FourHours | SixHours | TwelveHours => {
            lang.plural("updates.every_n_hours", schedule.hours().unwrap_or_default(), &[])
        }
    }
}

/// A persistent, nonmodal update section on every supported direct installation.
#[component]
pub(super) fn UpdatePanel(mut app_state: Signal<AppState>) -> Element {
    use crate::update::{self, transfer::Control, Failure, View};
    let (lang, schedule, view, unanswered, moving) = {
        let st = app_state.read();
        let moving = st.transfers.iter().any(|t| t.status.is_active());
        (st.lang, st.update_schedule, st.update.clone(), st.update_unanswered, moving)
    };
    // "2 hours ago" moves on while the page stays open.
    let mut minute = use_signal(update::now);
    use_future(move || async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            minute.set(update::now());
        }
    });
    let last_check = app_state
        .read()
        .update_checked
        .filter(|_| matches!(view, None | Some(View::UpToDate | View::Available(_) | View::Failed(_))))
        .map(|at| ago(at, update::now().max(minute()), lang))
        .filter(|when| !when.is_empty());
    // An update found earlier may not be the newest any more.
    let again = update::holds_update(view.as_ref());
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
            View::Paused { interrupted: true, .. } => tr(lang, "updates.disconnected").to_string(),
            View::Paused { .. } => tr(lang, "updates.paused").to_string(),
            View::Downloading { retry, .. } if *retry > 0 => tr(lang, "updates.reconnecting").to_string(),
            View::Downloading { release, got, .. } => {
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
        Some(View::Downloading { release, got, .. } | View::Paused { release, got, .. }) => release
            .file
            .as_ref()
            .map(|f| (update::percent(*got, f.size), format_size(*got), format_size(f.size))),
        _ => None,
    };
    let notes = match &view {
        Some(
            View::Available(r)
            | View::Downloading { release: r, .. }
            | View::Paused { release: r, .. }
            | View::Ready { release: r, .. },
        ) if !r.notes.is_empty() => Some(r.notes.clone()),
        _ => None,
    };
    let style = if cfg!(target_os = "android") { "update-card android-update" } else { "update-card" };
    let transferring = progress.is_some();
    // The system's installer replaces the program while this one goes on running.
    let after_installer = cfg!(target_os = "linux") && matches!(view, Some(View::Handed(_)));
    let compact =
        matches!(view, Some(View::Paused { interrupted: false, .. } | View::Downloading { retry: 0, .. }));
    rsx! {
        section { class: "card settings-section {style}", "data-update-panel": "1",
            div { class: "update-heading",
                div { class: "title-medium", {tr(lang, "settings_tab.updates")} }
                span { class: "update-version", dir: "ltr", "GlideSend {APP_VERSION}" }
            }
            div { class: if transferring { "update-body update-transfer" } else { "update-body" },
                div { class: "update-detail",
                    if !compact && !text.is_empty() {
                        div { class: "update-status", role: "status", "{text}" }
                    }
                    if let Some(when) = last_check {
                        div { class: "body-small muted", "data-last-check": "1",
                            {lang.format("updates.last_check", &[("when", when)])}
                        }
                    }
                    if moving && matches!(view, Some(View::Ready { .. })) {
                        div { class: "update-status update-warning", role: "status",
                            {tr(lang, "updates.installing_stops_the_files_moving_now")}
                        }
                    }
                    if after_installer {
                        div { class: "update-status", {tr(lang, "updates.once_it_is_installed_restart")} }
                    }
                    if let Some((percent, got, total)) = progress {
                        div { class: "update-amount", dir: "ltr",
                            span { "{got} / {total}" }
                            span { class: "update-percent", "{percent}%" }
                        }
                        div { class: "progress-bar", role: "progressbar", "aria-label": tr(lang, "settings_tab.updates"),
                            "aria-valuetext": "{text} · {got} / {total}", "aria-valuenow": "{percent}", "aria-valuemin": "0", "aria-valuemax": "100",
                            span { class: "progress-bar-fill", style: "width: {percent}%;" }
                        }
                    }
                }
                div { class: "update-actions",
                    if after_installer {
                        button { class: "text-btn", "data-update-restart": "1",
                            onclick: move |_| restart_after_installer(app_state),
                            {tr(lang, "updates.restart_glidesend")}
                        }
                    }
                    match view {
                        None | Some(View::UpToDate | View::Handed(_)) => rsx! {
                            button { class: "update-primary", "data-update": "1", onclick: check, {tr(lang, "settings_tab.check_now")} }
                        },
                        Some(View::Available(release)) if can_update_to(&release) => {
                            let size = format_size(release.file.as_ref().map_or(0, |f| f.size));
                            rsx! {
                                button { class: "update-primary update-download", "data-update-now": "1",
                                    title: tr(lang, "updates.download"), "aria-label": tr(lang, "updates.download"),
                                    onclick: move |_| start_update(app_state, release.clone()),
                                    Icon { name: Ic::Download } "{size}"
                                }
                            }
                        },
                        Some(View::Available(_)) => rsx! {
                            button { class: "text-btn", onclick: open_page, {tr(lang, "update_dialog.download_page")} }
                        },
                        Some(View::Failed(_)) => rsx! {
                            button { class: "text-btn", onclick: open_page, {tr(lang, "update_dialog.download_page")} }
                            button { class: "update-primary", "data-update": "1", onclick: check, {tr(lang, "settings_tab.check_now")} }
                        },
                        Some(View::Downloading { .. } | View::Paused { .. }) => rsx! {
                            if let Some(View::Paused { release, .. }) = view {
                                button { class: "icon-btn update-toggle", "data-update-resume": "1",
                                    title: tr(lang, "updates.resume"), "aria-label": tr(lang, "updates.resume"),
                                    onclick: move |_| start_update(app_state, release.clone()),
                                    Icon { name: Ic::Play }
                                }
                            } else {
                                button { class: "icon-btn update-toggle", "data-update-pause": "1",
                                    title: tr(lang, "updates.pause"), "aria-label": tr(lang, "updates.pause"),
                                    onclick: move |_| control_update(app_state, Control::Pause),
                                    Icon { name: Ic::Pause }
                                }
                            }
                            button { class: "icon-btn update-cancel", "data-update-cancel": "1",
                                title: tr(lang, "common.cancel"), "aria-label": tr(lang, "common.cancel"),
                                onclick: move |_| control_update(app_state, Control::Cancel),
                                Icon { name: Ic::Close }
                            }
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
            if again {
                div { class: "update-again",
                    if unanswered {
                        div { class: "update-status", role: "status",
                            {tr(lang, "update_dialog.github_could_not_be_reached")}
                        }
                    }
                    button { class: "text-btn", "data-update": "1", onclick: check, {tr(lang, "settings_tab.check_now")} }
                }
            }
            if let Some(notes) = notes {
                details { class: "update-changes",
                    summary { {tr(lang, "common.whats_new")} }
                    super::release_notes::ReleaseNotes { markdown: notes }
                }
            }
            label { class: "update-schedule",
                span { {tr(lang, "updates.automatic")} }
                select { class: "dropdown", "data-update-schedule": "1", "aria-label": tr(lang, "updates.automatic"), value: schedule.key(),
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
pub(super) fn CrashDialog(mut app_state: Signal<AppState>) -> Element {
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
pub(super) fn DiagDialog(mut app_state: Signal<AppState>) -> Element {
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
