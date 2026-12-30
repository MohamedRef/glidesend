//! What waits to be sent: the selection card, texts, apps and GlideSend itself.

use super::*;

/// Files chosen before a device: shared from another app, or for a link share.
#[component]
pub(super) fn SelectionCard(mut app_state: Signal<AppState>) -> Element {
    let mut editing = use_signal(|| false);
    let mut shown = use_signal(|| TILES_PAGE);
    let st = app_state.read();
    let lang = st.lang;
    let queue = st.queue.clone();
    let web_share = st.web_share_active;
    let scheme = st.self_info.protocol.as_scheme();
    let port = st.self_info.port;
    let ips = st.local_ips.clone();
    let pin_set = st.receive_pin.is_some();
    let receiving = st.receiving;
    drop(st);
    let total: u64 = queue.iter().map(|q| q.source.size()).sum();
    let count = queue.len();
    let more = count.saturating_sub(shown());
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
                    "{files_count(count, lang)} · {format_size(total)}"
                }
                div { class: "thumb-strip",
                    for item in queue.iter().take(shown()) {
                        if editing() {
                            button {
                                key: "{item.id}",
                                class: "thumb removable",
                                title: "{thumb_title(item)}",
                                onclick: {
                                    let id = item.id.clone();
                                    move |_| remove_from_selection(app_state, &id)
                                },
                                ThumbFace { app_state, f: item.clone() }
                                span { class: "thumb-remove",
                                    Icon { name: Ic::Close, size: 14 }
                                }
                            }
                        } else {
                            span { key: "{item.id}", class: "thumb", title: "{thumb_title(item)}",
                                ThumbFace { app_state, f: item.clone() }
                            }
                        }
                    }
                    if more > 0 {
                        button { class: "thumb draft-more", onclick: move |_| shown += TILES_PAGE, "+{more}" }
                    }
                }
            }
            if web_share && !receiving {
                ReceiveOffNotice { app_state }
            } else if web_share {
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

/// Adds what was copied to the files waiting for a device: files, a picture or text.
pub(super) fn paste_into_selection(mut app_state: Signal<AppState>) {
    crate::actions::spawn_detached(async move {
        let files = crate::shortcut::copied_items(app_state).await;
        if files.is_empty() {
            let mut st = app_state.write();
            let lang = st.lang;
            st.status_banner = Some(tr(lang, "send_shortcut.nothing_copied").to_string());
        } else {
            add_to_selection(app_state, files);
        }
    });
}

/// Copies a message and says so.
pub(super) fn copy_message(mut app_state: Signal<AppState>, text: &str) {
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
pub(super) fn TextDialog(app_state: Signal<AppState>, mut open: Signal<bool>) -> Element {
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
                    "aria-label": tr(lang, "common.type_a_message_or_a_link"),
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
                            spawn(async move {
                                if let Some(text) = crate::platform::clipboard_text_later().await {
                                    draft.set(text);
                                    pastes += 1;
                                }
                            });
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
pub(super) fn AppsDialog(app_state: Signal<AppState>, mut open: Signal<bool>) -> Element {
    let apps = use_resource(|| async { installed_apps().await });
    let mut query = use_signal(String::new);
    let mut chosen = use_signal(Vec::<String>::new);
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
    // All takes the apps on screen: what the search leaves out stays as it is.
    let shown_ids: Vec<String> = shown.iter().map(|a| a.package.clone()).collect();
    let on = shown_ids.iter().filter(|id| chosen.read().contains(id)).count();
    let (all, some) = (on > 0 && on == shown_ids.len(), on > 0 && on < shown_ids.len());
    let picked_bytes: u64 =
        loaded.iter().flatten().filter(|a| chosen.read().contains(&a.package)).map(|a| a.size).sum();
    rsx! {
        div { class: "scrim", "data-back": "2", onclick: move |_| open.set(false),
            div { class: "dialog apps-dialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "dialog-title", {tr(lang, "apps_dialog.apps")} }
                input {
                    class: "filled-field",
                    placeholder: tr(lang, "apps_dialog.search"),
                    "aria-label": tr(lang, "apps_dialog.search"),
                    oninput: move |ev| query.set(ev.value()),
                }
                if !shown_ids.is_empty() {
                    div { class: "part-section",
                        if picked > 0 {
                            span { dir: "ltr", "{format_size(picked_bytes)}" }
                        }
                        button {
                            class: "part-all",
                            role: "checkbox",
                            "aria-checked": if all { "true" } else if some { "mixed" } else { "false" },
                            "data-apps-all": "",
                            onclick: move |_| {
                                let mut list = chosen.write();
                                list.retain(|id| !shown_ids.contains(id));
                                if !all {
                                    list.extend(shown_ids.iter().cloned());
                                }
                            },
                            span { {tr(lang, "delete_picked.all")} }
                            TickBox { on: all, some }
                        }
                    }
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
pub(super) fn ShareAppDialog(app_state: Signal<AppState>, mut open: Signal<bool>) -> Element {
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
pub(super) fn AppRow(app: InstalledApp, mut chosen: Signal<Vec<String>>) -> Element {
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
                span { class: "app-row-title", dir: "auto", "{app.label}" }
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
pub(super) const TEXT_AS_MESSAGE_MAX: usize = 4096;

/// The one way the files waiting for a device change: the link share follows them.
pub(crate) fn change_selection(mut app_state: Signal<AppState>, change: impl FnOnce(&mut Vec<QueuedFile>)) {
    change(&mut app_state.write().queue);
    if app_state.peek().web_share_active {
        update_link(app_state);
    }
}

/// Gives the link's server the files it shares now. Detached: dialogs (Apps, Send GlideSend)
/// add files and close at once, and a task tied to them would be dropped before the server
/// heard of the files.
fn update_link(app_state: Signal<AppState>) {
    let Some(server) = app_state.peek().server_handle.clone() else {
        return;
    };
    crate::actions::spawn_detached(async move {
        let files = app_state.peek().link_files();
        server.set_web_share_files(files).await;
    });
}

pub(super) fn add_to_selection(mut app_state: Signal<AppState>, files: Vec<QueuedFile>) {
    // On Android the picker answers later; its files land here because no chat opened it.
    app_state.write().pick_target = None;
    change_selection(app_state, |queue| queue.extend(files));
}

/// Takes one item out of the files waiting for a device (and out of the link share).
pub(super) fn remove_from_selection(app_state: Signal<AppState>, id: &str) {
    change_selection(app_state, |queue| queue.retain(|q| q.id != id));
}

pub(super) fn set_receive_link(mut app_state: Signal<AppState>, on: bool) {
    // Browsers reach this device's server, which runs only while receiving.
    if on {
        crate::actions::set_receiving(app_state, true);
    }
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

pub(super) fn clear_selection(app_state: Signal<AppState>) {
    change_selection(app_state, Vec::clear);
}

pub(super) fn toggle_web_share(mut app_state: Signal<AppState>) {
    let on = !app_state.peek().web_share_active;
    // Browsers download from this device's server, which runs only while receiving.
    if on {
        crate::actions::set_receiving(app_state, true);
    }
    app_state.write().web_share_active = on;
    update_link(app_state);
}

/// Receive is off, so nobody finds this device, and in place of a link: no browser reaches it.
#[component]
pub(super) fn ReceiveOffNotice(app_state: Signal<AppState>) -> Element {
    let lang = app_state.read().lang;
    rsx! {
        div { class: "notice receive-off",
            Icon { name: Ic::Info, size: 20 }
            span { {tr(lang, "device_list.receive_is_off_so_others_cannot")} }
            button {
                class: "text-btn",
                onclick: move |_| crate::actions::set_receiving(app_state, true),
                {tr(lang, "device_list.turn_on_receive")}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dioxus::dioxus_core::NoOpMutations;
    use glidesend_core::{GlideSendServer, RegisterDto, ServerConfig, TransferTuningConfig};

    /// A device whose server runs, receiving.
    fn served() -> AppState {
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let me = RegisterDto {
            alias: "me".into(),
            version: "2.1".into(),
            device_model: None,
            device_type: None,
            fingerprint: "mine".into(),
            port,
            protocol: ProtocolType::Http,
            download: false,
        };
        let dir = std::env::temp_dir();
        let mut st = AppState::new(dir.clone(), me.clone(), Vec::new(), dir.clone());
        let (events, _) = tokio::sync::mpsc::unbounded_channel();
        let cfg = ServerConfig {
            bind_addr: ([127, 0, 0, 1], port).into(),
            destination_dir: dir,
            documents: None,
            self_info: me,
            pin: None,
            auto_accept: false,
            tuning: TransferTuningConfig::default(),
            tls_identity: None,
            session_idle_timeout: Duration::from_secs(60),
        };
        let server = GlideSendServer::new(cfg, events);
        st.server_handle = Some(server.clone());
        st.receiving = true;
        tokio::spawn(async move { server.serve().await });
        st
    }

    /// A link to a device that does not receive opens nothing.
    #[tokio::test]
    async fn a_link_turned_on_turns_receive_on() {
        thread_local! {
            static STATE: std::cell::Cell<Option<Signal<AppState>>> = const { std::cell::Cell::new(None) };
        }
        fn app() -> Element {
            let state = use_signal(|| {
                let mut st = served();
                st.config_dir = std::env::temp_dir().join(format!("ss_link_{}", uuid::Uuid::new_v4()));
                std::fs::create_dir_all(&st.config_dir).unwrap();
                st
            });
            STATE.set(Some(state));
            rsx! {}
        }
        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        let mut state = STATE.get().unwrap();
        for turn_on in [|st| set_receive_link(st, true), toggle_web_share as fn(Signal<AppState>)] {
            dom.in_scope(ScopeId::ROOT, || {
                state.write().receiving = false;
                turn_on(state);
                assert!(state.peek().receiving);
            });
        }
        let dir = dom.in_runtime(|| state.peek().config_dir.clone());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Files from Android's picker, another app or Open With reach the queue as a batch, not
    /// through this page: the link must share them all the same.
    #[tokio::test]
    async fn the_link_shares_every_file_that_joins_or_leaves_the_queue() {
        thread_local! {
            static STATE: std::cell::Cell<Option<Signal<AppState>>> = const { std::cell::Cell::new(None) };
        }
        fn app() -> Element {
            let state = use_signal(served);
            STATE.set(Some(state));
            rsx! {}
        }
        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        let state = STATE.get().unwrap();
        let port = dom.in_runtime(|| state.peek().self_info.port);
        let text = |t: &str| QueuedFile::new(FileSource::from_text_message(t));
        let (one, two) = (text("one"), text("two"));
        let first = one.id.clone();

        // Each step, and how many files the link must have after it.
        type Step = Box<dyn FnOnce(Signal<AppState>)>;
        let steps: [(Step, usize); 6] = [
            (Box::new(toggle_web_share), 0),
            (Box::new(move |st| change_selection(st, |queue| queue.push(one))), 1),
            (Box::new(move |st| add_to_selection(st, vec![two])), 2),
            (Box::new(move |st| remove_from_selection(st, &first)), 1),
            (Box::new(toggle_web_share), 0),
            (Box::new(toggle_web_share), 1),
        ];
        for (n, (step, expected)) in steps.into_iter().enumerate() {
            dom.in_scope(ScopeId::ROOT, || step(state));
            for _ in 0..5 {
                let _ = tokio::time::timeout(Duration::from_millis(20), dom.wait_for_work()).await;
                dom.render_immediate(&mut NoOpMutations);
            }
            assert_eq!(files_on_link(port).await, expected, "step {n}");
        }
    }

    /// Fast Mode's network closes after a while without files moving. A browser's download makes
    /// no transfer in a chat, and counts all the same.
    #[tokio::test]
    async fn a_browser_download_counts_as_files_moving() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let st = served();
        let port = st.self_info.port;
        // From a drive, as people share them: it goes in chunks. Bytes in memory go in one, which
        // Windows takes whole, and nothing is left to send.
        let path = std::env::temp_dir().join(format!("ss_big_{}.bin", uuid::Uuid::new_v4()));
        std::fs::File::create(&path).unwrap().set_len(64 << 20).unwrap();
        let big = FileSource::from_path(path.clone()).await.unwrap();
        let file = QueuedFile::new(big);
        let id = file.id.clone();
        st.server_handle.as_ref().unwrap().set_web_share_files(vec![file]).await;
        tokio::time::sleep(Duration::from_millis(250)).await;
        let list: serde_json::Value = serde_json::from_str(&list_on_link(port).await).unwrap();
        assert!(!st.files_moving());

        let mut browser = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let session = list["sessionId"].as_str().unwrap();
        let get = format!(
            "GET /api/localsend/v2/download?sessionId={session}&fileId={id} HTTP/1.1\r\nHost: x\r\n\r\n"
        );
        browser.write_all(get.as_bytes()).await.unwrap();
        browser.read_exact(&mut [0u8; 1000]).await.unwrap();
        assert!(st.files_moving(), "a browser downloads");
        drop(browser);
        for _ in 0..100 {
            if !st.files_moving() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(!st.files_moving(), "the download ended but still counts");
        let _ = std::fs::remove_file(path);
    }

    /// How many files a browser opening the link would list.
    async fn files_on_link(port: u16) -> usize {
        list_on_link(port).await.matches("\"fileName\"").count()
    }

    /// What `/prepare-download` answers, without its head.
    async fn list_on_link(port: u16) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut to = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let ask = "POST /api/localsend/v2/prepare-download HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n";
        to.write_all(ask.as_bytes()).await.unwrap();
        let mut answer = String::new();
        to.read_to_string(&mut answer).await.unwrap();
        answer.split_once("\r\n\r\n").map(|(_, body)| body.to_string()).unwrap_or_default()
    }

    /// Only `change_selection` may touch the queue while the link can be on: a second way in
    /// would leave the link behind.
    #[test]
    fn picked_batches_go_through_the_one_way_in() {
        let main = include_str!("../main.rs");
        assert!(main.contains("change_selection(app_state, |queue| queue.extend(batch.files))"));
        assert!(!main.contains(".queue.extend"));
    }
}
