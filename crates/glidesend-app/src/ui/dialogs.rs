//! Forward and delete: the dialogs that act on messages and picked items.

use super::*;

/// A stretch of time, short: "45 s", "12 min", "3 h 05 min".
pub(super) fn span_text(secs: u64, lang: UiLang) -> String {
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
pub(super) fn CheckRow(mut on: Signal<bool>, text: String, sub: String) -> Element {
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
pub(super) fn discard_words(files: Option<&str>, count: usize, bytes: u64, lang: UiLang) -> (String, String) {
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
pub(super) fn DeleteMessageDialog(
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
pub(super) fn ForwardDialog(
    app_state: Signal<AppState>,
    id: u64,
    lang: UiLang,
    mut open: Signal<bool>,
) -> Element {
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
pub(super) struct TargetRow {
    pub(super) key: String,
    pub(super) alias: String,
    pub(super) kind: Option<DeviceType>,
    /// Came online while the sheet was open: it fades in.
    pub(super) joined: bool,
    /// Went offline while the sheet was open: it fades out, then leaves the list.
    pub(super) leaving: bool,
}

/// How long a device that went offline takes to fade out of a Forward sheet (`target-out` in
/// main.css) before it leaves the list.
pub(super) const TARGET_FADE_MS: u64 = 460;

/// A Forward sheet's rows from the devices online `now`, after the rows `before`. One that
/// came is marked joined (as is one that left and came back); one that left stays where it was,
/// marked leaving, until its fade ends.
pub(super) fn next_target_rows(
    before: &[TargetRow],
    now: Vec<(String, String, Option<DeviceType>)>,
) -> Vec<TargetRow> {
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
pub(super) fn TargetList(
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
pub(super) fn ScanButton(app_state: Signal<AppState>, lang: UiLang) -> Element {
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
pub(super) struct PartLine {
    pub(super) icon: Ic,
    pub(super) name: String,
    /// It goes (Forward), or can be deleted (Delete).
    pub(super) ok: bool,
    /// ✓ or ⚠ before the state, once it is known.
    pub(super) mark: Option<Ic>,
    pub(super) state: String,
}

/// The folder a received file's transfer saved into, named short ("Download › GlideSend").
pub(super) fn saved_place(path: &Path, depth: usize, home: Option<&Path>) -> Option<String> {
    path.ancestors().nth(depth + 1).map(|dir| short_place(dir, home))
}

/// What forwarding does with `part`: `here` holds the saved files still on this device (`None`
/// while that is being looked at).
pub(super) fn forward_line(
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
pub(super) fn use_still_here(
    app_state: Signal<AppState>,
    parts: &[PickedPart],
) -> Signal<Option<HashSet<PathBuf>>> {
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

/// How many rows of a long list are drawn at first, and how many more each time its end is
/// reached: what is picked may hold thousands of files.
pub(super) const ROWS_PAGE: usize = 100;

/// The end of what is drawn of a long list: more comes as it scrolls into view. Give it a key
/// that changes with `shown`, so that it is watched afresh.
#[component]
pub(super) fn MoreRows(mut shown: Signal<usize>, page: usize, lang: UiLang) -> Element {
    rsx! {
        button {
            class: "more-files",
            "data-more-files": "",
            onvisible: move |ev| {
                if ev.is_intersecting().unwrap_or(false) {
                    shown += page;
                }
            },
            onclick: move |_| shown += page,
            {tr(lang, "bubble_view.more")}
        }
    }
}

/// "3 files · 12 MB": what of the picked files a sheet acts on.
fn picked_summary(parts: &[PickedPart], lang: UiLang) -> String {
    files_summary(parts.len(), parts.iter().map(|p| p.size).sum(), lang)
}

/// Forwards the messages or files picked in a chat: each file and text with what becomes of it (on this
/// device, or gone and left out), then the devices to send what goes to.
#[component]
pub(super) fn ForwardPickedDialog(
    app_state: Signal<AppState>,
    picks: Picks,
    from: String,
    lang: UiLang,
    mut open: Signal<bool>,
    /// It was done: picking ends.
    on_done: EventHandler<()>,
) -> Element {
    // What the messages held when the sheet opened.
    let parts = use_hook(|| app_state.peek().picked_parts(&picks));
    let here = use_still_here(app_state, &parts);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let lines: Vec<PartLine> =
        parts.iter().map(|p| forward_line(p, here.read().as_ref(), home.as_deref(), lang)).collect();
    let shown = use_signal(|| ROWS_PAGE);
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
                    if matches!(picks, Picks::Files(_)) {
                        span { class: "dialog-title", {tr(lang, "forward_dialog.forward_to")} }
                        span { class: "file-size", {picked_summary(&parts, lang)} }
                    } else {
                        span { class: "dialog-title", {lang.plural("forward_picked.title", picks.len() as u64, &[])} }
                    }
                    if let Some(note) = note {
                        span { class: "body-small muted", "{note}" }
                    }
                }
                div { class: "part-list",
                    for (n, line) in lines.into_iter().take(shown()).enumerate() {
                        PartRow { key: "{n}", line }
                    }
                    if total > shown() {
                        MoreRows { key: "more-{shown}", shown, page: ROWS_PAGE, lang }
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
                        crate::actions::forward_picks(app_state, &picks, key.clone());
                        on_done.call(());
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
pub(super) fn PartRow(line: PartLine) -> Element {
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
pub(super) fn PartText(line: PartLine) -> Element {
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

/// Asks before deleting the messages or files picked in a chat. The files they received are listed, each
/// with its own tick to delete it from this device too, and All; none is ticked until the user
/// ticks it. A file already gone says so. Files sent are never touched: they are the originals.
#[component]
pub(super) fn DeletePickedDialog(
    app_state: Signal<AppState>,
    picks: Picks,
    lang: UiLang,
    mut open: Signal<bool>,
    /// It was done: picking ends.
    on_done: EventHandler<()>,
) -> Element {
    let parts = use_hook(|| app_state.peek().picked_parts(&picks));
    let here = use_still_here(app_state, &parts);
    let mut ticked = use_signal(HashSet::<PathBuf>::new);
    let shown = use_signal(|| ROWS_PAGE);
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
    let saved_count = saved.len();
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
                    if matches!(picks, Picks::Files(_)) {
                        span { class: "dialog-title", {tr(lang, "common.delete")} }
                        span { class: "file-size", {picked_summary(&parts, lang)} }
                    } else {
                        span { class: "dialog-title", {lang.plural("delete_picked.title", picks.len() as u64, &[])} }
                    }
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
                        for (path, _, _, line, gone) in saved.into_iter().take(shown()) {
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
                        if saved_count > shown() {
                            MoreRows { key: "more-{shown}", shown, page: ROWS_PAGE, lang }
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
                            crate::actions::delete_picks(app_state, &picks, chosen.clone());
                            on_done.call(());
                        },
                        {tr(lang, "common.delete")}
                    }
                }
            }
        }
    }
}
