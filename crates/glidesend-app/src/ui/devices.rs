//! The Devices page: the list of devices, picking several, a device's details and favorites.

use super::*;

#[component]
pub(super) fn DevicesPage(app_state: Signal<AppState>) -> Element {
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
pub(super) struct RowStatus {
    pub(super) icon: Ic,
    pub(super) text: String,
    pub(super) tone: &'static str,
}

/// One device in the list, with the latest of its chat.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct DeviceRow {
    pub(super) key: String,
    pub(super) alias: String,
    /// The device's own name, when the user gave it another one.
    pub(super) own_name: Option<String>,
    pub(super) icon: Ic,
    pub(super) online: bool,
    pub(super) address: Option<String>,
    /// The latest message, or what is happening now.
    pub(super) line: String,
    pub(super) time: Option<u64>,
    /// Something is moving or waiting, with its progress (0–100) once bytes move.
    pub(super) busy: bool,
    /// What accessibility services read instead of `line` while it changes with a transfer's
    /// progress: the percent in steps of ten (see [`spoken_percent`]).
    pub(super) spoken: Option<String>,
    pub(super) progress: Option<f64>,
    /// A request from this device waits for an answer.
    pub(super) asking: bool,
    /// What is under way with it, as a label at the top of its row: waiting for an answer,
    /// receiving, sending or waiting its turn.
    pub(super) status: Option<RowStatus>,
    /// While bytes move: how much of how much ("12.4 MB / 64.0 MB").
    pub(super) sizes: Option<String>,
    pub(super) favorite: bool,
    /// Pinned to the top: its place among the pinned (0 first).
    pub(super) pinned: Option<usize>,
    /// Shown while the device is on the network: its model and how it is reached.
    pub(super) model: Option<String>,
    pub(super) https: Option<bool>,
    /// Its Fast Mode link ended and nothing links them now: the row offers to connect again,
    /// the way the link was made (`true`: this device showed the code).
    pub(super) reconnect: Option<bool>,
    /// Linked through Fast Mode now: the row offers to end the link.
    pub(super) linked: bool,
}

/// Which devices the list shows: the chips above it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ListFilter {
    All,
    Online,
    Favorites,
}

impl ListFilter {
    pub(super) fn shows(self, row: &DeviceRow) -> bool {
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
pub(super) static LIST_FILTER: GlobalSignal<ListFilter> = Signal::global(|| ListFilter::Online);

/// The first seconds after the app opens, while devices are still being found: an empty Online
/// list says it is looking, not that none is there.
pub(super) static FIRST_LOOK: GlobalSignal<bool> = Signal::global(|| true);

pub(super) const FIRST_LOOK_FOR: Duration = Duration::from_secs(4);

/// How long a press lasts before it picks the device instead of opening it.
pub(super) const LONG_PRESS_MS: u64 = 450;

/// Picks or unpicks `key` (a device, or a message); picking ends with the last one unpicked.
pub(super) fn toggle_pick<K: Clone + PartialEq + 'static>(mut picked: Signal<Option<Vec<K>>>, key: &K) {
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
pub(super) fn start_pick<K: Clone + PartialEq + 'static>(mut picked: Signal<Option<Vec<K>>>, key: &K) {
    let mut keys = picked.peek().clone().unwrap_or_default();
    if !keys.contains(key) {
        keys.push(key.clone());
    }
    picked.set(Some(keys));
}

/// A transfer's percent for accessibility services, in steps of ten. Every change of what they
/// read is an event to them; whole percents changed several times a second and kept them from
/// ever seeing the screen settle.
pub(super) fn spoken_percent(pct: f64) -> u32 {
    ((pct.clamp(0.0, 100.0) / 10.0).floor() * 10.0) as u32
}

/// How long the list offers Reconnect after a Fast Mode link drops; the chat offers it as long as
/// nothing links the two.
pub(super) const RECONNECT_IN_LIST_SECS: u64 = 3 * 60;

/// The devices, with what is going on first, then the pinned chats, then those on the network,
/// then the rest; within each, the latest chat first. `wall` is the time now in seconds since
/// 1970.
pub(super) fn device_rows(st: &AppState, now: Instant, wall: u64) -> Vec<DeviceRow> {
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
                text: lang.format("common.waiting_for_alias_to_accept", &[("alias", st.name_of(dev))]),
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
            alias: st.name_of(dev),
            own_name: st.own_name_of(key),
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
pub(super) fn summary(t: &Transfer, lang: UiLang) -> String {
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

pub(super) fn short_address(peer: &PeerDevice) -> String {
    match peer.ip {
        IpAddr::V4(v4) if peer.port == DEFAULT_PORT => format!("\u{2066}#{}\u{2069}", v4.octets()[3]),
        ip => format!("{ip}:{}", peer.port),
    }
}

#[component]
pub(super) fn DeviceList(mut app_state: Signal<AppState>) -> Element {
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
    // The search over the chats, while its field is open (search.rs).
    let mut search = use_signal(|| None::<String>);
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
    let nobody = rows.is_empty() && shown != ListFilter::Favorites && search.read().is_none();
    let visible_keys: Vec<String> = rows.iter().map(|r| r.key.clone()).collect();
    // Only what is on screen is acted on: a picked device may have left the list since.
    let picking: Option<Vec<String>> =
        picked().map(|keys| keys.into_iter().filter(|k| visible_keys.contains(k)).collect());

    // Receiving off is the user's choice, not a failure: the server's error only counts while on.
    let server_error = server_error.filter(|_| receiving);
    let running = receiving && server_error.is_none();
    let mut suffixes: Vec<String> =
        ips.iter().filter_map(|ip| ip.rsplit('.').next()).map(|o| format!("\u{2066}#{o}\u{2069}")).collect();
    suffixes.dedup();
    let id_line =
        if server_error.is_none() { suffixes.join(" ") } else { tr(lang, "device_list.offline").to_string() };

    rsx! {
        div { class: if search().is_some() { "tab list-view device-list searching" } else { "tab list-view device-list" },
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
                            span { class: "me-alias-text", bdi { "{alias}" } }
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
                        span { class: "selectable", bdi { "{alias}" } }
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
                        // Not on a wide window (CSS): the explanation below opens from here.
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
                    if !receiving {
                        ReceiveOffNotice { app_state }
                    } else {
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
                        "aria-haspopup": "menu",
                        "aria-expanded": if send_menu_open() { "true" } else { "false" },
                        onclick: move |_| send_menu_open.set(!send_menu_open()),
                        Icon { name: Ic::Settings }
                    }
                    if send_menu_open() {
                        div { class: "menu-scrim", "data-back": "2", onclick: move |_| send_menu_open.set(false) }
                        div { class: "menu", role: "menu",
                            for (mode, key) in [
                                (Some(SendMode::Single), "device_list.single_recipient"),
                                (Some(SendMode::Multiple), "device_list.multiple_recipients"),
                                (None, "selection_card.share_via_link"),
                            ] {
                                button {
                                    key: "{key}",
                                    class: "menu-item",
                                    role: "menuitemradio",
                                    "aria-checked": if (mode.is_none() && web_share) || (!web_share && mode == Some(send_mode)) { "true" } else { "false" },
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
                            // The way in for who does not know to hold a row down.
                            if !visible_keys.is_empty() {
                                div { class: "menu-divider" }
                                button {
                                    class: "menu-item",
                                    role: "menuitem",
                                    "data-pick-devices": "",
                                    onclick: move |_| {
                                        send_menu_open.set(false);
                                        picked.set(Some(Vec::new()));
                                    },
                                    span { class: "menu-check",
                                        Icon { name: Ic::SelectAll, size: 18 }
                                    }
                                    span { {tr(lang, "chat_pick.select")} }
                                }
                            }
                        }
                    }
                }
            }
            }

            if search().is_some() {
                SearchBar { app_state, query: search }
            } else {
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
                button {
                    class: "filter-chip search-chip",
                    "data-search": "",
                    title: tr(lang, "search.search_chats"),
                    "aria-label": tr(lang, "search.search_chats"),
                    onclick: move |_| {
                        picked.set(None);
                        search.set(Some(String::new()));
                        focus_field("chat-search");
                    },
                    Icon { name: Ic::Search, size: 18 }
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

            if let Some(query) = search().filter(|q| q.trim().chars().count() >= 2) {
                SearchResults { app_state, query }
            } else if rows.is_empty()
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
                        span { class: "device-row-line",
                            {tr(lang, "device_list.open_glidesend_on_the_other_device")}
                            " "
                            {tr(lang, "device_list.turn_on_receive_there")}
                        }
                    }
                }
            } else {
                div { class: "device-rows",
                    for row in rows {
                        DeviceRowView { key: "{row.key}", app_state, selected: open.as_deref() == Some(row.key.as_str()), row, info_for, fast_open, scan_open, picked }
                    }
                }
            }

            // A new install starts with Receive off: with nobody listed, that is likely why.
            // A link card says so itself.
            if nobody && !receiving && !receive_link && !web_share {
                ReceiveOffNotice { app_state }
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
pub(super) fn PickBar(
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
    let none = keys.is_empty();
    let all_favorite = !none && keys.iter().all(|k| st.is_favorite(k));
    let all_pinned = !none && keys.iter().all(|k| st.pinned.contains(k));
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
                    "data-pick-all": "",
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
                disabled: none,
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
                disabled: none,
                title: if all_pinned { tr(lang, "pick_bar.unpin") } else { tr(lang, "pick_bar.pin_to_the_top") },
                onclick: move |_| pin_picked(app_state, picked, &pin_keys),
                Icon { name: Ic::Pin }
            }
            button {
                class: "icon-btn",
                "data-pick-delete": "",
                disabled: none,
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
                            {lang.plural("pick_bar.delete_count_chats", count as u64, &[])}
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
pub(super) fn send_to_picked(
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
            change_selection(app_state, Vec::clear);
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
        let mut note = lang.plural(
            "send_to_picked.sending_to_value_devices",
            online.len() as u64,
            &[("value", online.len().to_string())],
        );
        if left_out > 0 {
            note.push_str(&lang.plural(
                "send_to_picked.left_out_off_the_network_were",
                left_out as u64,
                &[("left_out", left_out.to_string())],
            ));
        }
        app_state.write().status_banner = Some(note);
    });
}

/// Adds the picked devices to the favorites, or takes them off when all are.
pub(super) fn favorite_picked(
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
pub(super) fn pin_picked(
    mut app_state: Signal<AppState>,
    mut picked: Signal<Option<Vec<String>>>,
    keys: &[String],
) {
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
pub(super) fn delete_picked(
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
        let before = st.own_copies();
        st.delete_chats(keys);
        for key in keys {
            crate::drafts::clear(key);
        }
        crate::actions::forget_copies(&st, before);
        crate::actions::save_history(&st);
        save_auto_copy(&st);
        crate::actions::save_clip_sync(&st);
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
pub(super) fn received_in(st: &AppState, keys: &[String]) -> (Vec<(PathBuf, usize)>, u64) {
    AppState::received_files(st.transfers.iter().filter(|t| keys.contains(&t.peer) && !t.status.is_active()))
}

#[component]
pub(super) fn DeviceRowView(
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
                    span { class: "device-row-title", bdi { "{row.alias}" } }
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
                if let Some(own) = row.own_name.clone() {
                    span { class: "device-row-line device-row-own", dir: "auto", "{own}" }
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
pub(super) fn tap_device(mut app_state: Signal<AppState>, key: String) {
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
pub(super) fn choose_send_mode(mut app_state: Signal<AppState>, mode: Option<SendMode>) {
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

/// The pencil beside another device's name.
#[component]
pub(super) fn RenameButton(lang: UiLang, on_open: EventHandler<()>) -> Element {
    rsx! {
        button {
            class: "name-edit",
            "data-rename-device": "",
            title: tr(lang, "rename_device.title"),
            "aria-label": tr(lang, "rename_device.title"),
            onclick: move |ev| {
                ev.stop_propagation();
                on_open.call(());
            },
            Icon { name: Ic::Edit, size: 18 }
        }
    }
}

/// The user's own name for another device. Only this device shows it.
#[component]
pub(super) fn RenameDeviceDialog(
    mut app_state: Signal<AppState>,
    device_key: String,
    mut open: Signal<Option<String>>,
) -> Element {
    let lang = app_state.read().lang;
    let shown = app_state.read().alias_of(&device_key);
    let own = app_state.read().own_name_of(&device_key).unwrap_or_else(|| shown.clone());
    let mut typed = use_signal(|| shown.clone());
    let save = use_callback(move |()| {
        let mut st = app_state.write();
        st.name_device(&device_key, &typed.peek());
        crate::actions::save_device_names(&st);
        drop(st);
        open.set(None);
    });
    rsx! {
        div { class: "scrim", "data-back": "2", onclick: move |_| open.set(None),
            div { class: "dialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "dialog-title", {tr(lang, "rename_device.title")} }
                input {
                    class: "filled-field",
                    dir: "auto",
                    maxlength: "64",
                    placeholder: "{own}",
                    "aria-label": tr(lang, "rename_device.title"),
                    initial_value: shown,
                    onmounted: move |ev| async move {
                        let _ = ev.set_focus(true).await;
                    },
                    oninput: move |ev| typed.set(ev.value()),
                    onkeydown: move |ev| {
                        if ev.key() == Key::Enter {
                            save(());
                        }
                    },
                }
                div { class: "muted", {lang.format("rename_device.only_here", &[("name", own.clone())])} }
                div { class: "dialog-actions",
                    button { class: "text-btn", onclick: move |_| open.set(None), {tr(lang, "common.cancel")} }
                    button { class: "text-btn", "data-save-name": "", onclick: move |_| save(()), {tr(lang, "rename_device.save")} }
                }
            }
        }
    }
}

/// What is known about a device: LocalSend's device info, plus the heart.
#[component]
pub(super) fn DeviceInfoDialog(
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
    let alias = st.alias_of(&key);
    let own_name = st.own_name_of(&key);
    drop(st);
    let mut naming = use_signal(|| None::<String>);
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
    if let Some(key) = naming() {
        return rsx! {
            RenameDeviceDialog { app_state, device_key: key, open: naming }
        };
    }
    rsx! {
        div { class: "scrim", "data-back": "2", onclick: move |_| open.set(None),
            div { class: "dialog", onclick: move |ev| ev.stop_propagation(),
                div { class: "dialog-title named",
                    bdi { "{alias}" }
                    RenameButton { lang, on_open: move |()| naming.set(Some(key.clone())) }
                }
                div { class: "info-grid device-info",
                    if let Some(own) = own_name {
                        span { {tr(lang, "rename_device.own_name")} }
                        span { class: "selectable", dir: "auto", "{own}" }
                    }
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

/// The devices marked with the heart, like LocalSend's favorites list: tap one to open its
/// chat (and send what was chosen first), or take it off the list.
#[component]
pub(super) fn FavoritesDialog(mut app_state: Signal<AppState>, mut open: Signal<bool>) -> Element {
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
    list.sort_by(|a, b| {
        b.1.cmp(&a.1).then(st.name_of(&a.0).to_lowercase().cmp(&st.name_of(&b.0).to_lowercase()))
    });
    drop(st);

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
pub(super) fn FavoriteRow(
    app_state: Signal<AppState>,
    mut open: Signal<bool>,
    device: PeerDevice,
    online: bool,
) -> Element {
    let lang = app_state.read().lang;
    let key = device.fingerprint.clone();
    let name = app_state.read().name_of(&device);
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
                    span { class: "app-row-title", dir: "auto", "{name}" }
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
