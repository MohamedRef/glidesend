//! A chat with one device: its messages, the composer and the requests from that device.

use super::*;
use std::cell::Cell;
use std::rc::Rc;

#[component]
pub(super) fn ChatPlaceholder(app_state: Signal<AppState>) -> Element {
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
pub(super) struct Bubble {
    pub(super) id: u64,
    pub(super) sending: bool,
    pub(super) status: TransferStatus,
    pub(super) files: Vec<TransferFile>,
    pub(super) error: Option<String>,
    pub(super) pin_required: bool,
    pub(super) created: u64,
    pub(super) total: u64,
    pub(super) moved: u64,
    pub(super) speed: Option<u64>,
    pub(super) can_retry: bool,
    pub(super) skipped: usize,
    pub(super) unverified: bool,
    /// A received file that runs as a program or installs one, while the request is asked.
    pub(super) program: Option<String>,
    /// Bytes already on the receiver when this try began (see `Transfer::carried`).
    pub(super) carried: u64,
    /// Free space the receiving end reported (see `Transfer::room`).
    pub(super) room: Option<u64>,
    pub(super) dropped: usize,
    /// Files of a request that are on this device already, by id.
    pub(super) here: HashSet<String>,
    /// How many of its files were not taken because they were here.
    pub(super) already: usize,
    /// The folder picked for this request alone (its name), if any.
    pub(super) save_to: Option<String>,
    /// A received text on its way to the clipboard.
    pub(super) clip: Clip,
    /// It can be sent on to another device (see `Transfer::forwardable`).
    pub(super) can_forward: bool,
}

impl Bubble {
    pub(super) fn of(t: &Transfer, now: Instant) -> Self {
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
            here: match t.status {
                TransferStatus::Asking => t.here.keys().cloned().collect(),
                _ => HashSet::new(),
            },
            already: t.already,
            save_to: t.save_to.as_ref().map(|(p, _)| folder_name(&p.dir)),
            clip: t.clip,
            can_forward: t.can_forward(),
            can_retry: t.can_go_again(),
        }
    }
}

/// The free-space part of a request card: how the files chosen compare with the room on this
/// device, and, when they do not fit, one-tap picks of what does.
#[derive(Clone, PartialEq)]
pub(super) struct SpaceView {
    pub(super) line: String,
    /// How much of the free space the files chosen would take, in percent (at most 100).
    pub(super) fill: f64,
    pub(super) over: bool,
    pub(super) note: Option<String>,
    /// Each pick's label, the files it leaves out, and whether it is the current choice.
    pub(super) picks: Vec<(String, HashSet<String>, bool)>,
}

impl SpaceView {
    /// Shown for a request here that takes more than half the free space.
    pub(super) fn of(b: &Bubble, left_out: &HashSet<String>, is_text: bool, lang: UiLang) -> Option<Self> {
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

/// How many messages a chat draws when it opens, and how many more each time its top is reached.
/// A long chat drew all of its messages at once, with their pictures, and again for each change.
pub(super) const CHAT_PAGE: usize = 50;
/// All of a chat's messages: more than the history keeps.
const CHAT_WHOLE: usize = usize::MAX / 2;

/// The newest `shown` messages of a chat, oldest first, and when the oldest of them came if there
/// are older ones. One still going on (or asking) is never left out.
pub(super) fn chat_window(mut mine: Vec<&Transfer>, shown: usize) -> (Vec<&Transfer>, Option<u64>) {
    mine.sort_by_key(|t| t.created);
    let newest = mine.len().saturating_sub(shown);
    let start = mine.iter().position(|t| t.status.is_active()).map_or(newest, |at| at.min(newest));
    let window = mine.split_off(start);
    let since = window.first().filter(|_| start > 0).map(|t| t.created);
    (window, since)
}

#[component]
pub(super) fn ChatView(mut app_state: Signal<AppState>, peer: String) -> Element {
    let mut confirm_clear = use_signal(|| false);
    let mut menu_open = use_signal(|| false);
    // The window that gives this device a name of the user's own.
    let mut naming = use_signal(|| None::<String>);
    // Reconnect: the code shown again (this phone opened the network), or the scanner.
    let mut code_open = use_signal(|| false);
    let mut scan_open = use_signal(|| false);
    // Groups of Joined/Left lines opened here, by when their first line came.
    let mut opened_groups = use_signal(HashSet::<u64>::new);
    // Messages picked to forward or delete together: `Some` while picking, even with none yet.
    let mut picked = use_signal(|| None::<Vec<u64>>);
    let mut forward_picked = use_signal(|| false);
    let mut delete_picked = use_signal(|| false);
    // The search inside this chat: `Some` while its field is open; `found_at` is the match shown.
    let finding = use_signal(|| None::<String>);
    let found_at = use_signal(|| 0usize);
    // The chat's Media and files page (chat_files.rs), in place of the chat while open.
    let mut files_open = use_signal(|| false);
    // The message a search result opened the chat on, and the words that found it.
    let mut focused = use_signal(|| None::<(u64, String)>);
    // How many of its newest messages are drawn: more as its top is reached.
    let mut shown = use_signal(|| CHAT_PAGE);
    let st = app_state.read();
    let lang = st.lang;
    let now = Instant::now();
    let device = st.device(&peer).cloned();
    let online = st.peers.get(&peer).map(short_address);
    let mine: Vec<&Transfer> = st.transfers.iter().filter(|t| t.peer == peer).collect();
    let lines: Vec<LinkEvent> = st.link_events.iter().filter(|e| e.peer == peer).cloned().collect();
    let presence: Vec<PresenceEvent> = st.chat_presence(&peer);
    let offer = st.reconnect_offer(&peer).cloned();
    let leave_asked = st.leave_asked;
    let hosting = matches!(st.fast_mode, FastMode::On(_) | FastMode::Starting);
    let linked = st.link_with(&peer).is_some();
    let transferring = mine.iter().any(|t| t.status.is_active());
    // A browser cannot join a Fast Mode network.
    let can_link = device.as_ref().and_then(|d| d.device_type) != Some(DeviceType::Web);
    // What can be picked: the messages that are over, in whatever way.
    let pickable: Vec<u64> = mine.iter().filter(|t| !t.status.is_active()).map(|t| t.id).collect();
    // Those picked that are still here and over (one may go, or start again, meanwhile).
    let chosen: Option<Vec<u64>> =
        picked.read().as_ref().map(|ids| ids.iter().copied().filter(|id| pickable.contains(id)).collect());
    let picked_texts = chosen.as_deref().map(|ids| st.picked_texts(ids)).unwrap_or_default();
    let found: Option<Vec<u64>> = finding.read().as_ref().map(|q| st.chat_search(&peer, q));
    // What the search inside the chat lights in the texts, folded; empty when it finds nothing.
    let lit = match &found {
        Some(ids) if !ids.is_empty() => {
            crate::state::fold_for_search(finding.read().as_deref().unwrap_or_default().trim())
        }
        _ => String::new(),
    };
    let has_files =
        mine.iter().any(|t| !t.status.is_active() && t.files.iter().any(|f| f.text.is_none() && f.finished));
    let (window, older_than) = chat_window(mine, shown());
    let bubbles: Vec<Bubble> = window.into_iter().map(|t| Bubble::of(t, now)).collect();
    drop(st);
    let picking = chosen.is_some();
    let all_ids = pickable.clone();
    // The device is back: the code it scanned has done its work. Read inside the effect, so
    // it runs again when the link comes (the view is keyed by its peer).
    let link_peer = peer.clone();
    // A search result opened this chat on one of its messages: bring it into view.
    use_effect(move || {
        let focus = app_state.read().focus_message;
        if let Some(id) = focus {
            let words = {
                let mut st = app_state.write();
                st.focus_message = None;
                std::mem::take(&mut st.focus_words)
            };
            focused.set((!words.is_empty()).then_some((id, words)));
            // It is in the chat, not on its Media and files page.
            files_open.set(false);
            shown.set(CHAT_WHOLE);
            show_focused_message(id);
        }
    });
    // The search inside the chat steps to any message, so all of them are drawn for it.
    use_effect(move || {
        if finding.read().as_ref().is_some_and(|words| !words.trim().is_empty()) {
            shown.set(CHAT_WHOLE);
        }
    });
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
    let no_messages = bubbles.is_empty();
    let mut items = chat_items(bubbles, lines, presence);
    if let Some(since) = older_than {
        items.retain(|item| item.created() >= since);
    }
    let items = grouped_presence(with_days(items, crate::state::unix_now(), lang));

    let alias = app_state.read().alias_of(&peer);
    let own_name = app_state.read().own_name_of(&peer);
    let icon = device_icon(device.as_ref().and_then(|d| d.device_type));
    let model = device.as_ref().and_then(|d| d.device_model.clone());
    let subtitle = match (&online, &model) {
        (Some(addr), Some(m)) => format!("{} · {addr} · {m}", tr(lang, "common.online")),
        (Some(addr), None) => format!("{} · {addr}", tr(lang, "common.online")),
        (None, _) => tr(lang, "chat_view.not_seen_on_the_network_now").to_string(),
    };
    // Under a name of the user's own, the device's comes first: a name never hides who it is.
    let subtitle = match own_name {
        Some(own) => format!("\u{2068}{own}\u{2069} · {subtitle}"),
        None => subtitle,
    };
    // What it sends can go to a folder of its own when its certificate can prove it is this device.
    let (can_have_folder, own_folder, folder_away) = {
        let st = app_state.read();
        let secure = st.is_https() && device.as_ref().is_some_and(|d| d.protocol == ProtocolType::Https);
        let own = st.device_folders.get(&peer).map(|p| folder_name(&p.dir));
        (secure || own.is_some(), own, st.device_folders_away.contains(&peer))
    };
    let folder_hint = match &own_folder {
        None => tr(lang, "device_folder.usual").to_string(),
        Some(name) if folder_away => lang.format("device_folder.away", &[("folder", name.clone())]),
        Some(name) => lang.format("device_folder.own", &[("folder", name.clone())]),
    };
    let (folder_peer, usual_peer, name_peer) = (peer.clone(), peer.clone(), peer.clone());
    let can_clear = !pickable.is_empty();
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

    let syncs = app_state.read().syncs_clipboard(&peer);
    let sync_peer = peer.clone();
    let sync_hint = if !syncs {
        tr(lang, "chat_view.sync_clipboard_off").to_string()
    } else if cfg!(target_os = "android") {
        lang.format(
            "chat_view.sync_clipboard_on_android",
            &[("alias", app_state.read().alias_of(&peer).to_string())],
        )
    } else {
        lang.format("chat_view.sync_clipboard_on", &[("alias", app_state.read().alias_of(&peer).to_string())])
    };

    if files_open() {
        return rsx! {
            div { class: "chat chat-files",
                ChatFiles { app_state, peer: peer.clone(), open: files_open }
            }
        };
    }

    rsx! {
        div { class: if picking { "chat picking" } else { "chat" },
            if let Some(ids) = chosen.clone() {
                PickHead {
                    count: ids.len(),
                    all_picked: ids.len() == pickable.len(),
                    lang,
                    on_all: move |_| picked.set(Some(all_ids.clone())),
                    on_close: move |_| picked.set(None),
                }
            } else if let Some(found) = found.clone() {
                ChatFindBar { app_state, peer: peer.clone(), query: finding, at: found_at, found }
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
                    span { class: "chat-alias named",
                        span { class: "chat-alias-name", dir: "auto", "{alias}" }
                        if device.is_some() {
                            RenameButton { lang, on_open: move |()| naming.set(Some(name_peer.clone())) }
                        }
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
                button {
                    class: "icon-btn",
                    "data-chat-search": "",
                    title: tr(lang, "search.search_in_chat"),
                    "aria-label": tr(lang, "search.search_in_chat"),
                    onclick: move |_| open_chat_search(finding, found_at),
                    Icon { name: Ic::Search }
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
                            if has_files {
                                button {
                                    class: "menu-item",
                                    role: "menuitem",
                                    "data-chat-files": "",
                                    onclick: move |_| {
                                        menu_open.set(false);
                                        files_open.set(true);
                                    },
                                    span { class: "menu-icon",
                                        Icon { name: Ic::Image, size: 22 }
                                    }
                                    span { class: "menu-title", {tr(lang, "chat_files.media_and_files")} }
                                }
                            }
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
                            button {
                                class: "menu-item menu-toggle",
                                role: "menuitemcheckbox",
                                "aria-checked": if syncs { "true" } else { "false" },
                                "data-clip-sync": "1",
                                onclick: move |_| toggle_clip_sync(app_state, &sync_peer),
                                span { class: if syncs { "menu-icon on" } else { "menu-icon" },
                                    Icon { name: Ic::Sync, size: 22 }
                                }
                                span { class: "menu-text",
                                    span { class: "menu-title", {tr(lang, "chat_view.sync_clipboard")} }
                                    span { class: "menu-hint", "{sync_hint}" }
                                }
                                span {
                                    class: if syncs { "switch on" } else { "switch" },
                                    "aria-hidden": "true",
                                    span { class: "switch-thumb" }
                                }
                            }
                            if can_have_folder {
                                div { class: "menu-divider" }
                                button {
                                    class: "menu-item menu-toggle",
                                    role: "menuitem",
                                    "data-device-folder": "",
                                    onclick: move |_| {
                                        menu_open.set(false);
                                        let peer = folder_peer.clone();
                                        spawn(async move { pick_device_folder(app_state, peer).await });
                                    },
                                    span { class: if own_folder.is_some() { "menu-icon on" } else { "menu-icon" },
                                        Icon { name: Ic::Folder, size: 22 }
                                    }
                                    span { class: "menu-text",
                                        span { class: "menu-title", {tr(lang, "device_folder.title")} }
                                        span { class: "menu-hint", "{folder_hint}" }
                                    }
                                }
                                if own_folder.is_some() {
                                    button {
                                        class: "menu-item",
                                        role: "menuitem",
                                        "data-device-folder-usual": "",
                                        onclick: move |_| {
                                            menu_open.set(false);
                                            crate::actions::set_device_folder(app_state, &usual_peer, None);
                                        },
                                        span { class: "menu-icon",
                                            Icon { name: Ic::Close, size: 22 }
                                        }
                                        span { class: "menu-title", {tr(lang, "bubble_view.usual_folder")} }
                                    }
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
                if no_messages {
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
                            // The search inside the chat lights every message; a result that
                            // opened the chat, its own.
                            let lit = match focused.read().as_ref() {
                                Some((id, words)) if lit.is_empty() && *id == b.id => words.clone(),
                                _ => lit.clone(),
                            };
                            rsx! {
                                BubbleView { key: "{b.id}", app_state, b, lang, alias: alias.clone(), picking: on, picked, lit }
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
                // The top of what is drawn: older messages come as it scrolls into view. Its key
                // changes with them, so that it is watched afresh.
                if older_than.is_some() {
                    button {
                        key: "older-{shown}",
                        class: "more-files chat-older",
                        "data-older": "",
                        onvisible: move |ev| {
                            if ev.is_intersecting().unwrap_or(false) {
                                shown += CHAT_PAGE;
                            }
                        },
                        onclick: move |_| shown += CHAT_PAGE,
                        {tr(lang, "bubble_view.more")}
                    }
                }
            }
            if let Some(ids) = chosen.clone() {
                PickActions {
                    count: ids.len(),
                    lang,
                    // Open whenever something is picked: the sheet says what goes and why the rest
                    // cannot.
                    on_forward: move |_| forward_picked.set(true),
                    on_delete: move |_| delete_picked.set(true),
                    on_copy: (!picked_texts.is_empty()).then(|| EventHandler::new(move |_| {
                        copy_message(app_state, &picked_texts);
                        picked.set(None);
                    })),
                }
                if forward_picked() {
                    ForwardPickedDialog { app_state, picks: Picks::Messages(ids.clone()), from: peer.clone(), lang, open: forward_picked, on_done: move |()| picked.set(None) }
                }
                if delete_picked() {
                    DeletePickedDialog { app_state, picks: Picks::Messages(ids.clone()), lang, open: delete_picked, on_done: move |()| picked.set(None) }
                }
            } else {
                Composer { app_state, peer: peer.clone() }
            }
            if let Some(key) = naming() {
                RenameDeviceDialog { app_state, device_key: key, open: naming }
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
                                        let before = st.own_copies();
                                        st.clear_chat(&clear_peer);
                                        crate::actions::forget_copies(&st, before);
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

/// The bar over a chat, or its Media and files page, while things are picked there: how many, all
/// of them at once, and the cross (or Back, or Escape) that ends picking.
#[component]
pub(super) fn PickHead(
    count: usize,
    all_picked: bool,
    lang: UiLang,
    on_all: EventHandler<()>,
    on_close: EventHandler<()>,
) -> Element {
    rsx! {
        div { class: "chat-bar pick-bar chat-pick-bar",
            button {
                class: "icon-btn",
                "data-back": "2",
                "data-pick-close": "",
                title: tr(lang, "pick_bar.done"),
                onclick: move |_| on_close.call(()),
                Icon { name: Ic::Close }
            }
            div { class: "title-medium", "aria-live": "polite",
                {lang.format("pick_bar.count_selected", &[("count", count.to_string())])}
            }
            if !all_picked {
                button {
                    class: "text-btn",
                    "data-pick-all": "",
                    onclick: move |_| on_all.call(()),
                    {tr(lang, "pick_bar.select_all")}
                }
            }
        }
    }
}

/// What can be done with everything picked in a chat, near the thumb. Copy is there where texts
/// can be picked, once one is.
#[component]
pub(super) fn PickActions(
    count: usize,
    lang: UiLang,
    on_forward: EventHandler<()>,
    on_delete: EventHandler<()>,
    on_copy: Option<EventHandler<()>>,
) -> Element {
    rsx! {
        div { class: "pick-actions",
            if let Some(on_copy) = on_copy {
                button {
                    class: "pick-action",
                    "data-pick-copy": "",
                    onclick: move |_| on_copy.call(()),
                    Icon { name: Ic::Copy, size: 20 }
                    span { {tr(lang, "bubble_view.copy")} }
                }
            }
            button {
                class: "pick-action",
                "data-pick-forward": "",
                disabled: count == 0,
                onclick: move |_| on_forward.call(()),
                Icon { name: Ic::Forward, size: 20 }
                span { {lang.format("chat_pick.forward_count", &[("count", count.to_string())])} }
            }
            button {
                class: "pick-action danger",
                "data-pick-delete": "",
                disabled: count == 0,
                onclick: move |_| on_delete.call(()),
                Icon { name: Ic::Delete, size: 20 }
                span { {lang.format("chat_pick.delete_count", &[("count", count.to_string())])} }
            }
        }
    }
}

/// The tick that takes every file of a request, or leaves every one out to choose a few.
#[component]
pub(super) fn TakeAll(ids: Vec<String>, mut left_out: Signal<HashSet<String>>, lang: UiLang) -> Element {
    let out = ids.iter().filter(|id| left_out.read().contains(*id)).count();
    let (all, some) = (out == 0, out > 0 && out < ids.len());
    rsx! {
        button {
            class: "part-all",
            role: "checkbox",
            "aria-checked": if all { "true" } else if some { "mixed" } else { "false" },
            "data-take-all": "",
            onclick: move |_| left_out.set(if all { ids.iter().cloned().collect() } else { HashSet::new() }),
            span { {tr(lang, "delete_picked.all")} }
            TickBox { on: all, some }
        }
    }
}

/// What a chat shows, in order: its transfers and messages, the lines about its Fast Mode link,
/// and when the device joined and left the network.
#[derive(Clone, PartialEq)]
pub(super) enum ChatItem {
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
    pub(super) fn created(&self) -> u64 {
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
pub(super) fn with_days(items: Vec<ChatItem>, now: u64, lang: UiLang) -> Vec<ChatItem> {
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
pub(super) fn chat_items(
    bubbles: Vec<Bubble>,
    lines: Vec<LinkEvent>,
    presence: Vec<PresenceEvent>,
) -> Vec<ChatItem> {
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
pub(super) const PRESENCE_GROUP_MIN: usize = 3;

/// Gathers Joined/Left lines that come one after another, [`PRESENCE_GROUP_MIN`] or more,
/// under one line ("8 updates · 23:04 – 23:06"), so that a device going on and off the network
/// does not push the messages apart. A message, a file, a Fast Mode line or a new day ends a
/// run; fewer lines stay as they are.
pub(super) fn grouped_presence(items: Vec<ChatItem>) -> Vec<ChatItem> {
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
pub(super) fn PresenceGroup(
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
pub(super) fn PresenceLine(line: PresenceEvent, lang: UiLang, alias: String) -> Element {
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
pub(super) fn LinkLine(
    line: LinkEvent,
    lang: UiLang,
    alias: String,
    on_reconnect: Option<EventHandler<()>>,
) -> Element {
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

/// How much of a long text a message shows before "… more", in characters.
const TEXT_SHOWN: usize = 4000;

/// How many files a search found are drawn below the first ones of their message.
const FOUND_SHOWN: usize = 12;

#[component]
pub(super) fn BubbleView(
    app_state: Signal<AppState>,
    b: Bubble,
    lang: UiLang,
    alias: String,
    /// While messages are picked in the chat: whether this one is.
    picking: Option<bool>,
    picked: Signal<Option<Vec<u64>>>,
    /// The words the search inside the chat found (folded), lit in its texts; empty for none.
    lit: String,
) -> Element {
    const SHOWN: usize = 4;
    // How many of its files are drawn: a send may hold thousands.
    let mut drawn = use_signal(|| SHOWN);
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
    // Those that are here already start left out, once they are found.
    let found_here = b.here.clone();
    use_effect(use_reactive!(|found_here| {
        if !found_here.is_empty() {
            left_out.write().extend(found_here);
        }
    }));
    let id = b.id;
    let pct = if b.total > 0 { (b.moved as f64 * 100.0 / b.total as f64).clamp(0.0, 100.0) } else { 0.0 };
    let is_text = !b.files.is_empty() && b.files.iter().all(|f| f.text.is_some());
    let message: String = b.files.iter().filter_map(|f| f.text.as_deref()).collect::<Vec<_>>().join("\n");
    let hidden = b.files.len().saturating_sub(drawn());
    let mut shown: Vec<TransferFile> = b.files.iter().take(b.files.len() - hidden).cloned().collect();
    // A long text shows its beginning, unless a search looks for something in it.
    let mut whole_text = use_signal(|| false);
    let cut_text = is_text
        && lit.is_empty()
        && !whole_text()
        && b.files.iter().any(|f| f.text.as_deref().is_some_and(|t| t.chars().nth(TEXT_SHOWN).is_some()));
    let saved: Vec<PathBuf> = b.files.iter().filter_map(|f| f.saved_path.clone()).collect();
    // One file that opens in its own app: its folder gets a button of its own.
    let opens = matches!(saved.as_slice(), [only] if crate::platform::opens_itself(only));
    let saved_folder = saved.clone();
    let count = b.files.len();
    let running = b.status == TransferStatus::Running;
    let speed = b.speed.map(speed_text);
    // A request asks about the files that have not arrived: a continued transfer also shows
    // those that came on an earlier try, which are not asked about again.
    let asked = b.files.iter().filter(|f| !f.finished).count();
    let asked_total: u64 = b.files.iter().filter(|f| !f.finished).map(|f| f.size).sum();
    let choosing =
        b.status == TransferStatus::Asking && !b.sending && !is_text && (asked > 1 || !b.here.is_empty());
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
    let already = b.already;
    let here = b.here.len();
    // Nothing but files that are here is asked about, and none was brought back.
    let nothing_new = taking == 0 && here > 0 && here == asked;
    // Where an incoming request will be saved: the folder picked for it, else the usual one.
    let save_to_here = (b.status == TransferStatus::Asking && !b.sending && !is_text).then(|| {
        b.save_to.clone().unwrap_or_else(|| {
            let st = app_state.read();
            if let Some(own) = st.transfer(b.id).and_then(|t| st.own_folder_of(t)) {
                folder_name(&own.dir)
            } else if st.save_folder.is_some() {
                folder_name(&st.destination_dir)
            } else if st.saves_inside_app() {
                tr(lang, "settings_tab.inside_glidesend").to_string()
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
    // A finished transfer needs no full bar: its files carry their checks, the line its size.
    let show_bar = !is_text && (running || stopped);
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
    // Those a search found among the files not drawn come after the others, as far as they fit.
    let found_below: Vec<TransferFile> = if is_text || lit.is_empty() {
        Vec::new()
    } else {
        let drawn_ids: HashSet<&str> = match &tree {
            Some(_) => tree_top.iter().filter_map(|(row, _)| row.file_id()).collect(),
            None => shown.iter().map(|f| f.id.as_str()).collect(),
        };
        b.files
            .iter()
            .filter(|f| !drawn_ids.contains(f.id.as_str()) && crate::state::found_in(&f.name, &lit))
            .take(FOUND_SHOWN)
            .cloned()
            .collect()
    };
    let hidden = if tree.is_some() { hidden } else { hidden - found_below.len() };
    let in_tree = if tree.is_some() {
        found_below
    } else {
        shown.extend(found_below);
        Vec::new()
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
            "data-msg": "{b.id}",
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
                        div { class: "bubble-text selectable", dir: "auto",
                            for (n, (part, hit)) in crate::state::mark_matches(&if cut_text { first_chars(f.text.as_deref().unwrap_or_default(), TEXT_SHOWN) } else { f.text.clone().unwrap_or_default() }, &lit).into_iter().enumerate() {
                                if hit {
                                    mark { key: "{n}", class: "find-mark", "{part}" }
                                } else {
                                    span { key: "{n}", "{part}" }
                                }
                            }
                        }
                    }
                    if cut_text {
                        button { class: "more-files", onclick: move |_| whole_text.set(true),
                            {tr(lang, "bubble_view.more")}
                        }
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
                                lit: lit.clone(),
                            }
                        }
                        for f in in_tree {
                            FileLine {
                                key: "found:{f.id}",
                                app_state,
                                left_out: if choosing && !f.finished { Some(left_out) } else { None },
                                f,
                                running,
                                lang,
                                lit: lit.clone(),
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
                                lit: lit.clone(),
                            }
                        }
                        if hidden > 0 {
                            button { class: "more-files", onclick: move |_| drawn += ROWS_PAGE,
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
                                {wants_to_send(lang, &alias, asked, asked_total)}
                            }
                        }
                        if here > 0 {
                            div { class: "bubble-hint here-note", role: "status",
                                Icon { name: Ic::CheckCircle, size: 16 }
                                span { {lang.plural("bubble_view.here_already", here as u64, &[])} }
                            }
                        }
                        if choosing {
                            div { class: "take-row",
                                div { class: "bubble-hint",
                                    if here > 0 {
                                        {tr(lang, "bubble_view.tap_to_take_or_leave")}
                                    } else {
                                        {tr(lang, "bubble_view.tap_a_file_to_leave_it")}
                                    }
                                }
                                TakeAll { ids: all_ids.clone(), left_out, lang }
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
                                disabled: (taking == 0 && !nothing_new) || space.as_ref().is_some_and(|v| v.over),
                                onclick: move |_| {
                                    let out = left_out.read().clone();
                                    if nothing_new {
                                        crate::actions::keep_what_is_here(app_state, id);
                                    } else if out.is_empty() {
                                        answer_request_for(app_state, id, None);
                                    } else {
                                        let keep = all_ids.iter().filter(|i| !out.contains(*i)).cloned().collect();
                                        answer_request_for(app_state, id, Some(keep));
                                    }
                                },
                                Icon { name: Ic::CheckCircle, size: 18 }
                                span {
                                    if nothing_new {
                                        {tr(lang, "bubble_view.keep_what_is_here")}
                                    } else if taking < asked {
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
                            {lang.plural("bubble_view.alias_left_out_skipped_file_s", skipped as u64, &[("alias", alias.to_string()), ("skipped", skipped.to_string())])}
                        } else {
                            {lang.plural("bubble_view.you_left_out_skipped_file_s", skipped as u64, &[("skipped", skipped.to_string())])}
                        }
                    }
                }
                if already > 0 {
                    div { class: "bubble-meta", {lang.plural("bubble_view.was_here_already", already as u64, &[])} }
                }
                if dropped > 0 {
                    div { class: "bubble-meta",
                        {lang.plural("bubble_view.you_left_out_dropped_file_s", dropped as u64, &[("dropped", dropped.to_string())])}
                    }
                }
                div { class: "bubble-foot",
                    if let Some(icon) = status_icon {
                        Icon { name: icon, size: 15 }
                    }
                    span { class: "bubble-status", "{status_text}" }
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
                                Icon { name: if opens { Ic::File } else { Ic::Folder }, size: 18 }
                                span {
                                    if count == 1 {
                                        {tr(lang, "bubble_view.open")}
                                    } else {
                                        {tr(lang, "bubble_view.open_folder")}
                                    }
                                }
                            }
                            if opens {
                                button {
                                    class: "text-btn plain icon-only",
                                    title: tr(lang, "bubble_view.open_folder"),
                                    "aria-label": tr(lang, "bubble_view.open_folder"),
                                    onclick: move |_| show_folder(app_state, &saved_folder, lang),
                                    Icon { name: Ic::Folder, size: 18 }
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
                                        app_state.write().ask_pin(id);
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

/// Opens received files: one photo, video, song or document in its app, anything else (several
/// files, a program, an archive) as their folder.
pub(super) fn open_files(mut app_state: Signal<AppState>, paths: &[PathBuf], lang: UiLang) {
    let [only] = paths else {
        return show_folder(app_state, paths, lang);
    };
    let gone = tr(lang, "open_files.this_file_is_no_longer_on");
    if !crate::platform::opens_itself(only) {
        // A folder opened without the file looked for in it says nothing. Android reads its files
        // through the folder picked, so there only opening tells.
        if cfg!(not(target_os = "android")) && std::fs::symlink_metadata(only).is_err() {
            app_state.write().status_banner = Some(gone.to_string());
            return;
        }
        return show_folder(app_state, paths, lang);
    }
    let no_manager = tr(lang, "open_files.no_file_manager_can_open_the");
    let name = only.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match crate::platform::open_saved_file(only, &name, tr(lang, "open_files.open_with"), gone, no_manager) {
        Ok(true) => {}
        Ok(false) => app_state.write().status_banner = Some(gone.to_string()),
        Err(_) => show_folder(app_state, paths, lang),
    }
}

/// Whether a tap on this file of a chat opens it: one that arrived or went out whole, or one
/// still under way that was picked on this device.
pub(super) fn opens_on_tap(f: &TransferFile) -> bool {
    f.text.is_none() && (f.finished || f.saved_path.is_some() || f.origin.is_some())
}

/// Opens one file of a chat, received or sent. A received one opens where it was saved, a sent
/// one where it was picked. One shared in by another app has no such place: it is open to
/// GlideSend only while the app runs, so a copy of it opens (see opened.rs).
pub(super) fn open_file(mut app_state: Signal<AppState>, f: &TransferFile, lang: UiLang) {
    let cannot = tr(lang, "open_files.glidesend_can_no_longer_open_it");
    let (source, config_dir) = match f.place() {
        Some(place) if place.starts_with(crate::actions::KEPT_SCHEME) => {
            let gone = tr(lang, "open_files.this_file_is_no_longer_on");
            let open_with = tr(lang, "open_files.open_with");
            let opened =
                crate::platform::open_saved_file(Path::new(&place), &f.name, open_with, gone, cannot);
            if !matches!(opened, Ok(true)) {
                app_state.write().status_banner = Some(gone.to_string());
            }
            return;
        }
        Some(place) if !crate::opened::needs_copy(Path::new(&place)) => {
            return open_files(app_state, &[PathBuf::from(place)], lang);
        }
        Some(place) => {
            let source = FileSource::Path {
                path: place.into(),
                display_name: f.name.clone(),
                size: f.size,
                mime_type: String::new(),
            };
            (Some(source), app_state.peek().config_dir.clone())
        }
        None => {
            let st = app_state.peek();
            (st.held_source(&f.id), st.config_dir.clone())
        }
    };
    let Some(source) = source else {
        app_state.write().status_banner = Some(cannot.to_string());
        return;
    };
    let name = f.name.clone();
    crate::actions::spawn_detached(async move {
        let copied =
            tokio::task::spawn_blocking(move || crate::opened::copy(&config_dir, &name, &source)).await;
        match copied {
            Ok(Ok(path)) => open_files(app_state, &[path], lang),
            Ok(Err(e)) => {
                tracing::warn!("a sent file could not be copied to open it: {e}");
                app_state.write().status_banner = Some(cannot.to_string());
            }
            Err(e) => tracing::warn!("a sent file could not be opened: {e}"),
        }
    });
}

/// Shows received files in the file manager.
pub(super) fn show_folder(mut app_state: Signal<AppState>, paths: &[PathBuf], lang: UiLang) {
    let nothing_opens = tr(lang, "open_files.no_file_manager_can_open_the");
    let open_with = tr(lang, "open_files.open_with");
    if let Err(err) = open_saved_location(paths, open_with, nothing_opens) {
        app_state.write().status_banner = Some(format!("{nothing_opens}: {err}"));
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Pick {
    Media,
    Files,
    Folder,
}

/// Picks files for the chat with `peer`: they wait above its message field until Send. On
/// Android the picker answers later, as one batch that `main` hands to the chat that opened it.
pub(super) async fn pick_into_chat(mut app_state: Signal<AppState>, peer: String, what: Pick) {
    app_state.write().pick_target = Some(peer.clone());
    let files = match what {
        Pick::Media => pick_media().await,
        Pick::Files => pick_files().await,
        Pick::Folder => pick_folder().await,
    };
    if cfg!(not(target_os = "android")) {
        app_state.write().pick_target = None;
        stage_files(app_state, peer, files);
    }
}

#[component]
pub(super) fn Composer(app_state: Signal<AppState>, peer: String) -> Element {
    // The words left in this chat's field, even when the app closed ([`crate::drafts`]).
    let kept_peer = peer.clone();
    let mut draft = use_signal(move || crate::drafts::words(&kept_peer));
    // A voice message being recorded: the page's recorder, and since when it records.
    let recording = use_signal(|| None::<(document::Eval, Option<Instant>)>);
    // Shared with the task that records, which goes on when the chat closes.
    let voice = use_hook(|| Rc::new(VoiceTask::default()));
    // The field is not bound to `draft` (see `send_text`), so the kept words are put in when the
    // field appears: with its chat, and after a recording.
    let field_there = use_memo(move || recording.read().is_none());
    use_effect(move || {
        if !field_there() {
            return;
        }
        let words = draft.peek().clone();
        if !words.is_empty() {
            let words = serde_json::to_string(&words).unwrap_or_default();
            let _ = document::eval(&format!(
                "for (let n = 0; n < 50; n++) {{ const field = document.getElementById('composer-input'); \
                 if (field) {{ if (!field.value) field.value = {words}; window.__fitComposer?.(); break; }} \
                 await new Promise((r) => setTimeout(r, 40)); }}"
            ));
        }
    });
    let lang = app_state.read().lang;
    let (p_media, p_files, p_folder, p_enter, p_send, p_input) =
        (peer.clone(), peer.clone(), peer.clone(), peer.clone(), peer.clone(), peer);
    let mut send_text = move |peer: String| {
        let text = draft.read().trim().to_string();
        if send_draft(app_state, peer, &text) {
            show_newest();
            draft.set(String::new());
            // The field is not bound to `draft` (a write-back erases keys typed meanwhile), so it
            // is emptied here; it keeps its focus and keyboard.
            let _ = document::eval(
                "const field = document.getElementById('composer-input'); \
                 if (field) { field.value = ''; window.__fitComposer?.(); }",
            );
        }
    };
    let staged: Vec<QueuedFile> = app_state.read().drafts.get(&p_send).cloned().unwrap_or_default();
    let has_text = !draft.read().trim().is_empty() || !staged.is_empty();
    let strip_peer = p_send.clone();
    let phone = cfg!(any(target_os = "android", target_os = "ios")) || crate::platform::draws_phone();
    // A picture pasted into the field (Ctrl+V, Cmd+V, the field's Paste) goes to the chat as a
    // file, as one picked with Media would; text pastes as text.
    let paste_peer = p_send.clone();
    use_future(move || {
        let peer = paste_peer.clone();
        async move {
            let mut pastes = document::eval(COMPOSER_PAGE);
            while let Ok(pasted) = pastes.recv::<PastedPicture>().await {
                send_pasted(app_state, &peer, pasted).await;
            }
        }
    });
    let mut tick = use_signal(|| 0u64);
    let voice_peer = p_send.clone();
    let started = voice.clone();
    let start_voice = move |_| {
        // Also while Android asks about the microphone: a second recorder would hold it for good.
        if started.busy.replace(true) {
            return;
        }
        let (peer, task) = (voice_peer.clone(), started.clone());
        crate::actions::spawn_detached(async move {
            record_voice(app_state, peer, recording, &task).await;
            task.busy.set(false);
        });
    };
    // The clock while it records, and the stop at the longest a voice message may be.
    use_future(move || async move {
        loop {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let since = recording.peek().as_ref().and_then(|(_, since)| *since);
            if let Some(since) = since {
                tick.set(since.elapsed().as_secs());
                if since.elapsed().as_secs() >= crate::voice::LONGEST_SECS {
                    if let Some((eval, _)) = recording.peek().as_ref() {
                        let _ = eval.send("long");
                    }
                }
            }
        }
    });
    // Leaving the chat while recording lets the microphone go. What was said waits above the
    // chat's message field, to be sent or taken out there.
    use_drop(move || {
        voice.left.set(true);
        if let Some((eval, since)) = recording.peek().as_ref() {
            let said = since.is_some_and(|since| since.elapsed() >= Duration::from_secs(1));
            let _ = eval.send(if said { "stop" } else { "cancel" });
        }
    });
    let voice_now = recording.read().as_ref().map(|(_, since)| since.is_some());
    if let Some(live) = voice_now {
        let secs = tick();
        let clock = format!("{}:{:02}", secs / 60, secs % 60);
        let stop = move |order: &'static str| {
            if let Some((eval, _)) = recording.peek().as_ref() {
                let _ = eval.send(order);
            }
        };
        return rsx! {
            div { class: "composer recording", role: "status",
                button {
                    class: "composer-btn",
                    title: tr(lang, "composer.delete_the_recording"),
                    "aria-label": tr(lang, "composer.delete_the_recording"),
                    onclick: move |_| stop("cancel"),
                    Icon { name: Ic::Delete }
                }
                span { class: if live { "rec-dot live" } else { "rec-dot" }, "aria-hidden": "true" }
                span { class: "rec-clock", "{clock}" }
                if live {
                    span { class: "sr-only", {tr(lang, "composer.recording")} }
                    // The page's recorder draws the voice here.
                    canvas { id: "rec-wave", class: "rec-wave", "aria-hidden": "true" }
                } else {
                    span { class: "rec-label", {tr(lang, "composer.starting_the_microphone")} }
                }
                button {
                    class: "send-btn ready",
                    title: tr(lang, "composer.send_the_voice_message"),
                    "aria-label": tr(lang, "composer.send_the_voice_message"),
                    disabled: !live,
                    onclick: move |_| stop("stop"),
                    span { class: "flip-rtl",
                        Icon { name: Ic::Send }
                    }
                }
            }
        };
    }
    rsx! {
        if !staged.is_empty() {
            DraftStrip { app_state, peer: strip_peer, files: staged, lang }
        }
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
            textarea {
                id: "composer-input",
                class: "composer-input",
                rows: "1",
                dir: "auto",
                placeholder: tr(lang, "common.type_a_message_or_a_link"),
                "aria-label": tr(lang, "common.type_a_message_or_a_link"),
                oninput: move |ev| {
                    crate::drafts::set_words(&p_input, &ev.value());
                    draft.set(ev.value());
                },
                // Enter sends on a computer and Shift+Enter starts a line; a phone's Enter key
                // starts a line, and its Send button sends. Ctrl or Cmd with Enter always sends.
                onkeydown: move |ev| {
                    if ev.key() != Key::Enter || ev.is_composing() {
                        return;
                    }
                    let held = ev.modifiers();
                    if held.ctrl() || held.meta() || (!phone && !held.shift()) {
                        ev.prevent_default();
                        send_text(p_enter.clone());
                    }
                },
            }
            if has_text {
                button {
                    class: "send-btn ready",
                    title: tr(lang, "composer.send"),
                    onclick: move |_| send_text(p_send.clone()),
                    span { class: "flip-rtl",
                        Icon { name: Ic::Send }
                    }
                }
            } else {
                button {
                    class: "send-btn ready mic-btn",
                    title: tr(lang, "composer.record_a_voice_message"),
                    "aria-label": tr(lang, "composer.record_a_voice_message"),
                    onclick: start_voice,
                    Icon { name: Ic::Mic }
                }
            }
        }
    }
}

/// Scrolls the open chat to its newest message, for one just sent from it: the reader may have
/// gone up to older ones.
fn show_newest() {
    // Laid out from the bottom up, so 0 is the bottom, where it stays as the message comes in.
    let _ =
        document::eval("const list = document.querySelector('.chat-scroll'); if (list) list.scrollTop = 0;");
}

/// What a chat's message field and the task that records there tell each other.
#[derive(Default)]
struct VoiceTask {
    /// A recording is on, or about to be.
    busy: Cell<bool>,
    /// The chat closed: its signals are gone, and the recording waits there instead of going.
    left: Cell<bool>,
}

/// Records a voice message in the chat with `peer` and sends it once Send is pressed. While it
/// runs, `recording` holds the page's recorder (and, once the microphone is on, since when).
async fn record_voice(
    mut app_state: Signal<AppState>,
    peer: String,
    mut recording: Signal<Option<(document::Eval, Option<Instant>)>>,
    task: &VoiceTask,
) {
    let mut show = move |now: Option<(document::Eval, Option<Instant>)>| {
        // Gone with its chat.
        if let Ok(mut shown) = recording.try_write() {
            *shown = now;
        }
    };
    let lang = app_state.peek().lang;
    if !crate::platform::ask_microphone().await {
        app_state.write().status_banner =
            Some(tr(lang, "composer.glidesend_may_not_use_the_microphone").to_string());
        return;
    }
    if task.left.get() {
        return;
    }
    crate::platform::want_microphone(true);
    let mut page = document::eval(crate::voice::RECORDER);
    show(Some((page, None)));
    let mut said_wrong = None;
    let config_dir = app_state.peek().config_dir.clone();
    // On disk from the first second, so that it is not lost if the app closes meanwhile.
    let mut on_disk = None::<crate::voice::Recording>;
    while let Ok(said) = page.recv::<crate::voice::Said>().await {
        match said.event.as_str() {
            "recording" => {
                match crate::voice::Recording::start(&config_dir, &peer, &said.mime, crate::state::unix_now())
                {
                    Ok(started) => on_disk = Some(started),
                    Err(e) => {
                        let _ = page.send("cancel");
                        said_wrong = Some(format!("start: {e}"));
                        break;
                    }
                }
                show(Some((page, Some(Instant::now()))));
            }
            "part" => {
                use base64::Engine as _;
                let Some(file) = on_disk.as_mut() else { continue };
                let added = base64::engine::general_purpose::STANDARD
                    .decode(said.data.as_bytes())
                    .map_err(|e| e.to_string())
                    .and_then(|bytes| file.add(&bytes).map_err(|e| e.to_string()));
                if let Err(e) = added {
                    // No room, say: what was said until now stays for the next start.
                    let _ = page.send("cancel");
                    said_wrong = Some(format!("write: {e}"));
                    break;
                }
            }
            "done" => {
                show(None);
                crate::platform::want_microphone(false);
                let Some(file) = on_disk.take() else { break };
                let unsent = app_state.peek().own_copies();
                let dir = config_dir.clone();
                match tokio::task::spawn_blocking(move || file.finish(&dir, &unsent)).await {
                    Ok(Some(file)) => {
                        tracing::info!(
                            "voice message recorded: {} ({} bytes)",
                            file.source.mime_type(),
                            file.source.size()
                        );
                        if task.left.get() {
                            stage_files(app_state, peer.clone(), vec![file]);
                        } else if !said.reason.is_empty() {
                            // Nobody pressed Send: it waits above the message field.
                            tracing::info!("the recording ended by itself: {}", said.reason);
                            stage_files(app_state, peer.clone(), vec![file]);
                            app_state.write().status_banner =
                                Some(tr(lang, "composer.recording_stopped").to_string());
                        } else {
                            send_files(app_state, peer.clone(), vec![file]);
                            show_newest();
                        }
                    }
                    _ => said_wrong = Some("keep".to_string()),
                }
                break;
            }
            "failed" => {
                said_wrong = Some(said.reason);
                break;
            }
            _ => {
                // Cancelled. After anything else the recording stays, for the next start.
                if let Some(file) = on_disk.take() {
                    file.discard();
                }
                break;
            }
        }
    }
    show(None);
    crate::platform::want_microphone(false);
    if let Some(reason) = said_wrong {
        tracing::warn!("voice message not recorded: {reason}");
        let key = match reason.as_str() {
            "NotAllowedError" | "SecurityError" => "composer.glidesend_may_not_use_the_microphone",
            "NotFoundError" | "OverconstrainedError" => "composer.no_microphone_found",
            _ => "composer.could_not_record_the_voice_message",
        };
        app_state.write().status_banner = Some(tr(lang, key).to_string());
    }
}

/// "Lab Mac wants to send you 3 files (12 MB)".
fn wants_to_send(lang: UiLang, alias: &str, count: usize, size: u64) -> String {
    let who = lang.format(
        "notice.alias_wants_to_send_you_value2",
        &[("alias", alias.to_string()), ("value2", files_count(count, lang))],
    );
    format!("{who} ({})", format_size(size))
}

/// What waits above the message field to go with Send: a tile for each picture or file, with a
/// cross to take it out, and how many there are and their size.
#[component]
fn DraftStrip(app_state: Signal<AppState>, peer: String, files: Vec<QueuedFile>, lang: UiLang) -> Element {
    let mut shown = use_signal(|| TILES_PAGE);
    let total: u64 = files.iter().map(|f| f.source.size()).sum();
    let more = files.len().saturating_sub(shown());
    let count = files.len();
    let clear_peer = peer.clone();
    rsx! {
        div { class: "draft-strip", role: "list", "aria-label": tr(lang, "composer.to_send_with_your_message"),
            div { class: "draft-meta",
                span { "{files_count(count, lang)} · {format_size(total)}" }
                button {
                    class: "text-btn plain draft-clear",
                    "data-draft-clear": "",
                    onclick: move |_| unstage_all(app_state, &clear_peer),
                    {tr(lang, "selection_card.clear_selection")}
                }
            }
            div { class: "draft-tiles",
                for f in files.into_iter().take(shown()) {
                    DraftTile { key: "{f.id}", app_state, peer: peer.clone(), f, lang }
                }
                if more > 0 {
                    button { class: "thumb draft-more", "data-draft-more": "", onclick: move |_| shown += TILES_PAGE, "+{more}" }
                }
            }
        }
    }
}

/// How many waiting files are drawn at first, and how many more with each tap on "+N".
pub(super) const TILES_PAGE: usize = 30;

/// A waiting file on its tile: the picture itself, or the icon of what it is.
#[component]
pub(super) fn ThumbFace(app_state: Signal<AppState>, f: QueuedFile) -> Element {
    // As a finished file of the chat, so the chat's own thumbnails show it.
    let mut shown = TransferFile::from_queued(&f);
    shown.finished = true;
    shown.origin.clone_from(&f.origin);
    rsx! {
        if let Some(src) = use_thumbnail(app_state, &shown) {
            img { class: "file-thumb", src, alt: "", draggable: "false" }
        } else {
            Icon { name: icon_for_name(f.source.display_name()), size: 26 }
        }
    }
}

#[component]
fn DraftTile(app_state: Signal<AppState>, peer: String, f: QueuedFile, lang: UiLang) -> Element {
    let id = f.id.clone();
    rsx! {
        div { class: "thumb draft-tile", role: "listitem", title: "{thumb_title(&f)}",
            ThumbFace { app_state, f: f.clone() }
            button {
                class: "thumb-remove",
                title: tr(lang, "composer.remove"),
                "aria-label": tr(lang, "composer.remove"),
                onclick: move |_| unstage_file(app_state, &peer, &id),
                Icon { name: Ic::Close, size: 14 }
            }
        }
    }
}

/// A picture the message field was given by a paste, as the page reads it. A paste of copied files,
/// or with neither text nor a picture the page can read, only asks Rust to look on the clipboard
/// (`probe`).
#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct PastedPicture {
    name: String,
    mime: String,
    /// Its bytes, in base64.
    data: String,
    probe: bool,
}

/// The page's side of the message field: it grows with its lines, and pictures pasted into it go
/// to Rust. Both listen on the page, as the field itself goes and comes back when a voice
/// message is recorded.
const COMPOSER_PAGE: &str = r#"
const FIELD = 'composer-input';
window.__fitComposer = () => {
    const field = document.getElementById(FIELD);
    if (!field) return;
    field.style.height = '';
    if (field.scrollHeight > field.clientHeight) field.style.height = field.scrollHeight + 'px';
};
// Only the newest listeners: older ones answer a chat no longer open.
if (window.__offComposer) window.__offComposer();
const onInput = (e) => { if (e.target.id === FIELD) window.__fitComposer(); };
// The Enter that ends a composed word (Japanese, Chinese) is no Enter to WebKit's page only by its
// code: it comes after the composition is over, and would send the message.
const onKey = (e) => {
    if (e.target.id === FIELD && e.key === 'Enter' && e.keyCode === 229) e.stopImmediatePropagation();
};
const onPaste = async (e) => {
    if (e.target.id !== FIELD || !e.clipboardData) return;
    const files = [...e.clipboardData.items].filter((i) => i.kind === 'file')
        .map((i) => i.getAsFile()).filter(Boolean);
    const text = e.clipboardData.getData('text/plain').trim();
    const types = [...e.clipboardData.types];
    // Files copied in a file manager: their names or places may come along as the text.
    const named = files.some((f) => f.name && text.split('\n').some((l) => l.trim().endsWith(f.name)))
        || (types.includes('text/uri-list') && text.split('\n').every((l) => l.startsWith('file://') || l.startsWith('/')));
    // Words copied with a picture of themselves (cells of a sheet) paste as words.
    if (text && !named) return;
    const pictures = files.filter((f) => f.type.startsWith('image/'));
    if (!pictures.length || pictures.length < files.length) {
        // Files and folders, which Rust opens where they are; and WebKitGTK hands a page no pasted
        // picture. Rust looks on the clipboard itself.
        if (text || files.length) e.preventDefault();
        dioxus.send({ probe: true });
        return;
    }
    e.preventDefault();
    for (const file of pictures) {
        const bytes = new Uint8Array(await file.arrayBuffer());
        let text = '';
        for (let at = 0; at < bytes.length; at += 0x8000) {
            text += String.fromCharCode.apply(null, bytes.subarray(at, at + 0x8000));
        }
        dioxus.send({ name: file.name || '', mime: file.type, data: btoa(text) });
    }
};
document.addEventListener('input', onInput);
document.addEventListener('paste', onPaste);
document.addEventListener('keydown', onKey, true);
window.__offComposer = () => {
    document.removeEventListener('input', onInput);
    document.removeEventListener('paste', onPaste);
    document.removeEventListener('keydown', onKey, true);
};
window.__fitComposer();
await new Promise(() => {});
"#;

/// Puts what was pasted, a picture or copied files, above the message field of the chat with
/// `peer`, off the UI thread.
async fn send_pasted(mut app_state: Signal<AppState>, peer: &str, pasted: PastedPicture) {
    use base64::Engine as _;
    if pasted.probe {
        let files = crate::shortcut::copied_but_text(app_state).await;
        tracing::info!("{} file(s) pasted into a chat", files.len());
        stage_files(app_state, peer.to_string(), files);
        return;
    }
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(pasted.data.as_bytes()) else {
        return;
    };
    let mime = pasted.mime;
    let dir = crate::paste::folder(&app_state.peek().config_dir);
    let name = crate::paste::name_for(&pasted.name, &mime, crate::state::unix_now());
    let unsent = app_state.peek().own_copies();
    let kept =
        tokio::task::spawn_blocking(move || crate::paste::keep(&dir, &name, &mime, &bytes, &unsent)).await;
    match kept {
        Ok(Some(file)) => {
            tracing::info!("picture pasted into a chat");
            stage_files(app_state, peer.to_string(), vec![file]);
        }
        _ => {
            let lang = app_state.peek().lang;
            app_state.write().status_banner =
                Some(tr(lang, "composer.could_not_paste_the_picture").to_string());
        }
    }
}

/// How long a request is on the banner before Accept counts. The one before it may go away
/// (withdrawn, answered elsewhere) just as the finger comes down on its Accept.
const BANNER_SETTLES: std::time::Duration = std::time::Duration::from_millis(500);

/// The request on the banner, and since when.
#[derive(Clone, Copy)]
struct OnBanner {
    id: u64,
    since: Instant,
}

impl OnBanner {
    /// What the banner shows once `id` is on it at `now`.
    fn next(before: Option<Self>, id: u64, now: Instant) -> Self {
        before.filter(|shown| shown.id == id).unwrap_or(Self { id, since: now })
    }

    /// Whether Accept for request `id`, tapped at `now`, was meant for it.
    fn accepts(self, id: u64, now: Instant) -> bool {
        self.id == id && now.saturating_duration_since(self.since) >= BANNER_SETTLES
    }
}

/// A request from another device, shown over any page except its own chat.
#[component]
pub(super) fn RequestBanner(app_state: Signal<AppState>) -> Element {
    // Not a signal: it changes only as the banner is drawn, and draws nothing.
    let on_banner = use_hook(|| std::rc::Rc::new(std::cell::Cell::new(None::<OnBanner>)));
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
        on_banner.set(None);
        return rsx! {};
    };
    on_banner.set(Some(OnBanner::next(on_banner.get(), id, Instant::now())));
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
                        {wants_to_send(lang, &alias, count, total)}
                    }
                    if more > 0 {
                        span { class: "request-more", dir: "ltr", " +{more}" }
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
                            if on_banner.get().is_some_and(|shown| shown.accepts(id, Instant::now())) {
                                answer_request(app_state, id, true);
                            }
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
pub(super) fn set_device(mut app_state: Signal<AppState>, kind: Option<DeviceType>, model: Option<String>) {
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

pub(super) fn set_quick_save(mut app_state: Signal<AppState>, mode: QuickSave) {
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
pub(super) fn quick_save_hint(mode: QuickSave, any_trusted: bool, lang: UiLang) -> &'static str {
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
pub(super) fn toggle_auto_copy(mut app_state: Signal<AppState>, key: &str) {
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

/// Sends text copied here to a device and copies its texts here, or stops sending
/// ([`crate::clipsync`]).
pub(super) fn toggle_clip_sync(mut app_state: Signal<AppState>, key: &str) {
    {
        let mut st = app_state.write();
        let lang = st.lang;
        let alias = st.alias_of(key);
        let on = st.toggle_clip_sync(key);
        crate::actions::save_clip_sync(&st);
        save_auto_copy(&st);
        let key = if on { "toggle_clip_sync.now_on" } else { "toggle_clip_sync.now_off" };
        st.status_banner = Some(lang.format(key, &[("alias", alias.to_string())]));
    }
    copy_arrived_texts(app_state);
}

pub(super) fn toggle_trusted(mut app_state: Signal<AppState>, key: &str) {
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

pub(super) fn toggle_favorite(mut app_state: Signal<AppState>, key: &str) {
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

#[cfg(test)]
mod banner_tests {
    use super::*;

    /// A tap meant for the request that just left the banner does not accept the next one.
    #[test]
    fn accept_counts_once_the_request_has_been_there_a_moment() {
        let start = Instant::now();
        let at = |ms| start + std::time::Duration::from_millis(ms);
        let first = OnBanner::next(None, 1, start);
        assert!(!first.accepts(1, at(100)));
        // Drawn again, it is still the same one.
        let first = OnBanner::next(Some(first), 1, at(450));
        assert!(first.accepts(1, at(500)));

        let second = OnBanner::next(Some(first), 2, at(2000));
        assert!(!second.accepts(2, at(2300)), "the tap was for the first");
        assert!(!second.accepts(1, at(3000)));
        assert!(second.accepts(2, at(2500)));
    }
}
