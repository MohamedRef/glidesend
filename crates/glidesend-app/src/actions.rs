//! What the app does with transfers, apart from showing them: sending (one send at a time to
//! each device, any number of devices at once), answering requests, cancelling, trying again,
//! keeping the Android transfer service and the saved history in step.

use dioxus::prelude::*;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tokio::sync::mpsc;

use crate::platform::{set_transfer_service_active, transfer_service_active};
use crate::state::{
    AppState, ClipJob, ForwardItem, Picks, TransferDirection, TransferFile, TransferStatus, UiLang,
};
use crate::ui::format_size;
use glidesend_core::{
    FileSource, GlideSendClient, GlideSendError, IncomingSessionDecision, QueuedFile, UploadProgressEvent,
};

/// Starts the Android service when a transfer needs it, or as Receive goes on (see
/// [`crate::notice::wants_service`]). Stopping is left to the notification loop in `main.rs`.
pub fn sync_transfer_service(st: &AppState) {
    follow_requests(st);
    let wanted = if cfg!(target_os = "android") {
        crate::notice::wants_service(st)
    } else {
        crate::notice::needs_transfer_service(st)
    };
    // A transfer to follow: the loops that follow transfers, which sleep for seconds while
    // there is none, look at once.
    if crate::notice::needs_transfer_service(st) {
        crate::platform::wake_transfer_followers();
    }
    if wanted && !transfer_service_active() {
        set_transfer_service_active(true);
    } else if !wanted && transfer_service_active() && !cfg!(target_os = "android") {
        set_transfer_service_active(false);
    }
}

/// Requests announced in a notification that is still out.
static ANNOUNCED: Mutex<Vec<u64>> = Mutex::new(Vec::new());

/// Android: withdraws the notifications of requests that are over, however they ended, and keeps
/// what a GlideSend opened again would interrupt up to date ([`crate::notice::holding`]).
pub fn follow_requests(st: &AppState) {
    if !cfg!(target_os = "android") {
        return;
    }
    let over = crate::notice::requests_over(st, &mut ANNOUNCED.lock().unwrap_or_else(|p| p.into_inner()));
    for request in over {
        crate::platform::withdraw_request(request);
    }
    crate::platform::note_holding(crate::notice::holding(st, Instant::now()).as_ref());
}

/// Android 10 and older: a new GlideSend may save into Download only once the person allows it,
/// and keeps received files inside itself until then ([`AppState::saves_inside_app`]). Asked as
/// Receive goes on: each time it is turned on, and once for a GlideSend that starts with it on.
/// Files received before stay where they are.
pub fn save_into_downloads(mut app_state: Signal<AppState>, turned_on: bool) {
    let dir = {
        let st = app_state.peek();
        if !cfg!(target_os = "android") || !st.saves_inside_app() {
            return;
        }
        st.config_dir.clone()
    };
    if !turned_on && crate::platform::load_pref(&dir, "storage_asked").is_some() {
        return;
    }
    crate::platform::save_pref(&dir, "storage_asked", "yes");
    spawn_detached(async move {
        let allowed = crate::platform::ask_storage().await;
        let Some(downloads) = crate::platform::public_downloads().filter(|_| allowed) else {
            let mut st = app_state.write();
            st.status_banner = Some(st.lang.t("main.files_stay_inside_glidesend").to_owned());
            return;
        };
        let server = {
            let mut st = app_state.write();
            st.default_destination = downloads.clone();
            // A folder picked while the question was open stays.
            if st.save_folder.is_some() {
                return;
            }
            st.destination_dir = downloads.clone();
            st.server_handle.clone()
        };
        tracing::info!("storage allowed: received files go to Download/GlideSend");
        if let Some(server) = server {
            server.update_folder(crate::savefolder::folder(&downloads, None)).await;
        }
    });
}

/// Saves the history in the background. Saves never run at the same time, and a slow one
/// never overwrites a newer one.
pub fn save_history(st: &AppState) {
    static LAST_SAVED: Mutex<u64> = Mutex::new(0);
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let generation = NEXT.fetch_add(1, Ordering::AcqRel);
    // With "Save to history" off nothing is kept on disk: an empty history replaces the file.
    let json = if st.keep_history { st.history_json() } else { String::new() };
    let dir = st.config_dir.clone();
    sync_known_copies(st);
    crate::keep::in_background(move || {
        let mut last = LAST_SAVED.lock().unwrap_or_else(|p| p.into_inner());
        if *last > generation {
            return;
        }
        *last = generation;
        if json.is_empty() {
            crate::keep::remove(&dir, "history.json");
        } else {
            crate::keep::save(&dir, "history.json", &json);
        }
    });
}

pub fn load_history(st: &mut AppState) {
    if let Some(json) = crate::keep::load(&st.config_dir, "history.json") {
        st.load_history(&json);
    }
    let alive_at =
        std::fs::read_to_string(st.config_dir.join(ALIVE_FILE)).ok().and_then(|s| s.trim().parse().ok());
    st.ended_unseen(alive_at);
}

/// Holds when this device was last up and seen by others: where the last run ended, for its
/// "You left" line when it quit without noting one.
const ALIVE_FILE: &str = "seen-until";

/// Notes that this device is up and seen by others now.
pub fn stamp_alive(dir: &std::path::Path) {
    let file = dir.join(ALIVE_FILE);
    let now = crate::state::unix_now().to_string();
    std::thread::spawn(move || {
        let _ = std::fs::write(file, now);
    });
}

/// Saves the favorites (a small file, written whole when the heart is tapped).
pub fn save_favorites(st: &AppState) {
    crate::keep::save(&st.config_dir, "favorites.json", &st.favorites_json());
}

pub fn load_favorites(st: &mut AppState) {
    if let Some(json) = crate::keep::load(&st.config_dir, "favorites.json") {
        st.load_favorites(&json);
    }
    if let Some(json) = crate::keep::load(&st.config_dir, "trusted.json") {
        st.load_trusted(&json);
    }
    if let Some(json) = crate::keep::load(&st.config_dir, "device-names.json") {
        st.load_device_names(&json);
    }
    if let Some(json) = crate::keep::load(&st.config_dir, "device-folders.json") {
        st.load_device_folders(&json);
    }
    if let Some(json) = crate::keep::load(&st.config_dir, "auto-copy.json") {
        st.load_auto_copy(&json);
    }
    if let Some(json) = crate::keep::load(&st.config_dir, "clipboard-sync.json") {
        st.load_clip_sync(&json);
    }
    st.load_copied_by_sync(crate::keep::load(&st.config_dir, COPIED_BY_SYNC).as_deref());
}

/// Saves the devices text copied here goes to.
pub fn save_clip_sync(st: &AppState) {
    crate::keep::save(&st.config_dir, "clipboard-sync.json", &st.clip_sync_json());
}

/// Which of those devices' texts are copied only because of it.
const COPIED_BY_SYNC: &str = "copied-by-sync.json";

/// Saves the devices whose texts are copied as they arrive, and which of them syncing added.
pub fn save_auto_copy(st: &AppState) {
    crate::keep::save(&st.config_dir, "auto-copy.json", &st.auto_copy_json());
    crate::keep::save(&st.config_dir, COPIED_BY_SYNC, &st.copied_by_sync_json());
}

/// For the devices whose texts are copied: takes their texts waiting here without asking, and
/// puts the texts that arrived on the clipboard. Reading a long text and the clipboard run off
/// the UI thread.
pub fn copy_arrived_texts(mut app_state: Signal<AppState>) {
    let waiting = app_state.peek().texts_to_take();
    for id in waiting {
        answer_request(app_state, id, true);
    }
    if !app_state.peek().has_clip_waiting() {
        return;
    }
    let jobs = app_state.write().take_clip_jobs();
    let folders = app_state.peek().save_folders();
    // One after another, in the order they came: the clipboard ends with the newest.
    static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    spawn(async move {
        let _turn = TURN.lock().await;
        for (id, job) in jobs {
            let folders = folders.clone();
            let copied =
                tokio::task::spawn_blocking(move || copy_to_clipboard(&job, &folders)).await.unwrap_or(false);
            app_state.write().clip_done(id, copied);
            post_alerts(app_state);
        }
    });
}

/// Sends out the notifications waiting, while the app is not in front. Those that come while it
/// is in front are dropped: the screen says it already.
pub fn post_alerts(app_state: Signal<AppState>) {
    use crate::notice::AlertAction;
    use crate::platform::{AnswerButtons, NoteButtons, ReplyButton};
    if app_state.peek().alerts.is_empty() {
        return;
    }
    // Nothing on screen depends on the queue.
    #[allow(deprecated)]
    let alerts = app_state.write_silent().take_alerts();
    if crate::platform::in_front() {
        return;
    }
    let (style, popup, lang) = {
        let st = app_state.peek();
        (st.note_style, st.note_popup, st.lang)
    };
    for alert in alerts {
        let buttons = match alert.action_for(style) {
            AlertAction::Answer(request) => Some(NoteButtons::Answer(AnswerButtons {
                request,
                accept: lang.t("common.accept"),
                decline: lang.t("common.decline"),
            })),
            AlertAction::Reply => Some(NoteButtons::Reply(ReplyButton {
                label: lang.t("notification.reply"),
                hint: lang.t("common.type_a_message_or_a_link"),
            })),
            AlertAction::OpenOnly => None,
        };
        let shown =
            crate::platform::notify(&alert.shown(style, lang), &alert.peer, alert.request, popup, buttons);
        if let Some(request) = alert.request.filter(|_| shown && cfg!(target_os = "android")) {
            ANNOUNCED.lock().unwrap_or_else(|p| p.into_inner()).push(request);
        }
    }
}

/// A received file to send on. One in a folder picked on Android is read through that folder,
/// since Android lets an app open it no other way.
async fn saved_source(
    path: std::path::PathBuf,
    name: String,
    folders: &[crate::savefolder::Picked],
) -> Result<FileSource, glidesend_core::GlideSendError> {
    #[cfg(target_os = "android")]
    if folders.iter().any(|f| f.tree.is_some() && path.starts_with(&f.dir)) {
        let folders = folders.to_vec();
        let opened = tokio::task::spawn_blocking(move || crate::savefolder::open_saved(&path, &folders))
            .await
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        let file = opened?;
        let size = file.metadata()?.len();
        let mime_type = mime_guess::from_path(&name).first_or_octet_stream().to_string();
        let fd = std::sync::Arc::new(std::os::fd::OwnedFd::from(file));
        return Ok(FileSource::AndroidFd { fd, display_name: name, size, mime_type });
    }
    let _ = folders;
    FileSource::from_path_with_name(path, name).await
}

/// Puts one text on the clipboard, whatever its length. A text saved as a file is read where it
/// was saved, through the folder picked on Android if it is in one.
fn copy_to_clipboard(job: &ClipJob, folders: &[crate::savefolder::Picked]) -> bool {
    use std::io::Read;
    match job {
        ClipJob::Text(text) => {
            crate::clipsync::arrived(text);
            crate::platform::copy_any_text(text)
        }
        ClipJob::File(path) => match crate::savefolder::open_saved(path, folders).and_then(|mut file| {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).map(|_| bytes)
        }) {
            Ok(bytes) => {
                let text = String::from_utf8_lossy(&bytes);
                crate::clipsync::arrived(&text);
                crate::platform::copy_any_text(&text)
            }
            Err(err) => {
                tracing::warn!("could not read the text to copy at {}: {err}", path.display());
                false
            }
        },
    }
}

/// Saves the devices received from without asking (written whole when one is changed).
pub fn save_trusted(st: &AppState) {
    crate::keep::save(&st.config_dir, "trusted.json", &st.trusted_json());
}

pub fn save_device_names(st: &AppState) {
    crate::keep::save(&st.config_dir, "device-names.json", &st.device_names_json());
}

pub fn save_device_folders(st: &AppState) {
    crate::keep::save(&st.config_dir, "device-folders.json", &st.device_folders_json());
}

/// Tells the server which files are here, so that one that comes again unasked is not kept twice.
pub fn sync_known_copies(st: &AppState) {
    if let Some(server) = &st.server_handle {
        server.update_known_copies(st.known_copies());
    }
}

/// Tells the server the folders of single devices that can be used now, and notes those that
/// cannot (a drive unplugged, access taken back): what comes goes to the usual folder meanwhile.
pub async fn sync_device_folders(mut app_state: Signal<AppState>) {
    let folders = app_state.peek().device_folders.clone();
    let tried = folders.clone();
    // A drive that is going away can take long to answer.
    let away = tokio::task::spawn_blocking(move || {
        let gone = tried.into_iter().filter(|(_, picked)| !crate::savefolder::usable(picked));
        gone.map(|(key, _)| key).collect::<HashSet<String>>()
    });
    let Ok(away) = away.await else {
        return;
    };
    // Changed meanwhile: that change tells the server itself.
    if app_state.peek().device_folders != folders {
        return;
    }
    if app_state.peek().device_folders_away != away {
        app_state.write().device_folders_away = away.clone();
    }
    if let Some(server) = &app_state.peek().server_handle {
        let there = folders.into_iter().filter(|(key, _)| !away.contains(key));
        server.update_device_folders(
            there.map(|(key, p)| (key, crate::savefolder::folder(&p.dir, p.tree.as_deref()))),
        );
    }
}

/// Saves what the device `key` sends to `picked` from its next transfer on; `None` goes back to
/// the usual folder.
pub fn set_device_folder(
    mut app_state: Signal<AppState>,
    key: &str,
    picked: Option<crate::savefolder::Picked>,
) {
    {
        let mut st = app_state.write();
        let until_now = match &picked {
            Some(picked) => st.device_folders.insert(key.to_string(), picked.clone()),
            None => st.device_folders.remove(key),
        };
        // The files saved in the folder used until now still open through it.
        for folder in until_now.iter().chain(&picked) {
            crate::savefolder::note_used(&st.config_dir, folder);
        }
        st.earlier_folders.extend(until_now);
        save_device_folders(&st);
    }
    spawn_detached(sync_device_folders(app_state));
}

/// Looks for the files of the request `session_id` on this device: one with the same name and size
/// that is not older than the sender's starts left out.
pub fn look_for_what_is_here(
    mut app_state: Signal<AppState>,
    session_id: String,
    files: Vec<glidesend_core::FileDto>,
) {
    let looked = {
        let st = app_state.peek();
        let Some(t) = st.transfers.iter().find(|t| t.session_id.as_deref() == Some(session_id.as_str()))
        else {
            return;
        };
        if t.is_message() {
            return;
        }
        let picked = st.own_folder_of(t).or(st.save_folder.as_ref());
        let usual = crate::savefolder::folder(
            picked.map_or(&st.destination_dir, |p| &p.dir),
            picked.and_then(|p| p.tree.as_deref()),
        );
        (t.id, usual, st.known_copies())
    };
    let (id, usual, known) = looked;
    spawn_detached(async move {
        let found =
            tokio::task::spawn_blocking(move || crate::savefolder::here_already(&files, &usual, known));
        let here = found.await.unwrap_or_default();
        if here.is_empty() {
            return;
        }
        if let Some(t) = app_state.write().transfer_mut(id).filter(|t| t.status == TransferStatus::Asking) {
            t.here = here;
        }
    });
}

/// Tells the server who is accepted without asking, after Quick Save or the favorites change.
pub fn sync_quick_save(app_state: Signal<AppState>) {
    let (server, everyone, favorites) = {
        let st = app_state.read();
        (st.server_handle.clone(), st.accepts_everyone(), st.quick_save_fingerprints())
    };
    if let Some(server) = server {
        // Detached: the component that asked may be gone by the time this runs (a favorite
        // removed in the Favorites dialog takes its row away), and a task of its would go too.
        spawn_detached(async move {
            server.update_auto_accept(everyone).await;
            server.update_quick_save_from(favorites).await;
        });
    }
}

/// Sends what the message `id` holds on to the device `to`, in the chat with that device (see
/// [`AppState::forwardable`]). Saved files that are no longer where they were saved are left
/// out, and the banner says how many.
pub fn forward(app_state: Signal<AppState>, id: u64, to: String) {
    forward_picks(app_state, &Picks::Messages(vec![id]), to);
}

/// Sends what is picked to the device `to`, in chat order: the files of messages
/// next to each other as one send, each text message as one of its own between them. A saved file
/// that is gone is left out, and a line says so.
pub fn forward_picks(mut app_state: Signal<AppState>, picks: &Picks, to: String) {
    let messages: Vec<Vec<ForwardItem>> = {
        let st = app_state.peek();
        st.transfers.iter().filter_map(|t| picks.of(t.id).map(|taken| t.forwardable(&taken))).collect()
    };
    if messages.iter().all(Vec::is_empty) {
        return;
    }
    let folders = app_state.peek().save_folders();
    spawn_detached(async move {
        let mut sends: Vec<Vec<QueuedFile>> = Vec::new();
        let mut files = Vec::new();
        let mut missing = 0usize;
        for items in messages {
            if !items.is_empty() && items.iter().all(|item| matches!(item, ForwardItem::Text(_))) {
                if !files.is_empty() {
                    sends.push(std::mem::take(&mut files));
                }
                let texts = items.into_iter().filter_map(|item| match item {
                    ForwardItem::Text(text) => Some(QueuedFile::new(FileSource::from_text_message(text))),
                    _ => None,
                });
                sends.push(texts.collect());
                continue;
            }
            for item in items {
                match item {
                    ForwardItem::Text(text) => {
                        files.push(QueuedFile::new(FileSource::from_text_message(text)))
                    }
                    ForwardItem::Sent(file) => files.push(file),
                    ForwardItem::Kept { origin, name } => match kept_source(&origin, name, &folders).await {
                        Ok(source) => files.push(QueuedFile::new(source).with_origin(origin)),
                        Err(_) => missing += 1,
                    },
                    ForwardItem::Saved { path, name } => match saved_source(path, name, &folders).await {
                        Ok(source) => files.push(QueuedFile::new(source)),
                        Err(_) => missing += 1,
                    },
                }
            }
        }
        if !files.is_empty() {
            sends.push(files);
        }
        if missing > 0 {
            let mut st = app_state.write();
            let lang = st.lang;
            st.status_banner = Some(if sends.is_empty() {
                lang.t("actions.files_no_longer_here").to_owned()
            } else {
                lang.plural("actions.some_files_no_longer_here", missing as u64, &[])
            });
        }
        for files in sends {
            send_files(app_state, to.clone(), files);
        }
    });
}

/// Which of `paths` are still on this device: there by path, opened through the folder they
/// were saved in (an Android document tree is read only through it), or an Android item the
/// app kept open (`content://…`, where a sent file was picked). Blocks: run it off the screen's
/// thread.
pub fn still_here(
    paths: Vec<std::path::PathBuf>,
    folders: &[crate::savefolder::Picked],
) -> HashSet<std::path::PathBuf> {
    paths
        .into_iter()
        .filter(|path| match path.to_str().filter(|p| p.starts_with(KEPT_SCHEME)) {
            Some(item) => crate::platform::kept_item_here(item),
            None => {
                std::fs::symlink_metadata(path).is_ok()
                    || crate::savefolder::open_saved(path, folders).is_ok()
            }
        })
        .collect()
}

/// How an Android item kept open to the app begins, unlike a file's path.
pub const KEPT_SCHEME: &str = "content://";

/// A sent file opened again where it was picked (`origin`, see [`TransferFile::origin`]), to
/// go once more as `name`: an Android item kept open to the app, or a path, maybe in a folder
/// picked on Android.
async fn kept_source(
    origin: &str,
    name: String,
    folders: &[crate::savefolder::Picked],
) -> Result<FileSource, glidesend_core::GlideSendError> {
    // Kept items come only from Android (Unix); elsewhere such an origin is tried as a path and
    // reported missing.
    #[cfg(unix)]
    if origin.starts_with(KEPT_SCHEME) {
        let item = origin.to_owned();
        let opened = tokio::task::spawn_blocking(move || crate::platform::open_kept_item(&item))
            .await
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        let (fd, size, mime_type) =
            opened.ok_or_else(|| std::io::Error::other("the item is no longer there"))?;
        return Ok(FileSource::AndroidFd {
            fd: std::sync::Arc::new(fd),
            display_name: name,
            size,
            mime_type,
        });
    }
    saved_source(std::path::PathBuf::from(origin), name, folders).await
}

/// Sends a text typed under a notification's Reply. Nobody looks at the chat then, so a
/// notification says when it could not be delivered ([`AppState::alert_failed_replies`]).
pub fn send_reply(mut app_state: Signal<AppState>, peer: String, text: String) {
    let message = vec![QueuedFile::new(FileSource::from_text_message(text))];
    if let Some(id) = queue_files(app_state, &peer, message) {
        app_state.write().replies.insert(id);
        start_next_send(app_state, &peer);
    }
}

/// Sends a text copied here to `peer` ([`crate::clipsync`]). An earlier copy, the message
/// `earlier`, that still waits for its turn behind other sends becomes this one: only the newest
/// is worth having. The message that carries it.
pub fn send_copy(
    mut app_state: Signal<AppState>,
    peer: &str,
    text: String,
    earlier: Option<u64>,
) -> Option<u64> {
    let file = QueuedFile::new(FileSource::from_text_message(text));
    if let Some(id) = earlier {
        let mut st = app_state.write();
        // Without a cancel flag it has not started.
        if let Some(t) =
            st.transfer_mut(id).filter(|t| t.status == TransferStatus::Queued && t.cancel.is_none())
        {
            t.files = vec![TransferFile::from_queued(&file)];
            t.sources = vec![file];
            t.created = crate::state::unix_now();
            save_history(&st);
            return Some(id);
        }
    }
    let id = queue_files(app_state, peer, vec![file])?;
    start_next_send(app_state, peer);
    Some(id)
}

/// Puts `files` in the chat with `peer` and sends them as soon as that device is free.
pub fn send_files(app_state: Signal<AppState>, peer: String, files: Vec<QueuedFile>) {
    if queue_files(app_state, &peer, files).is_some() {
        start_next_send(app_state, &peer);
    }
}

/// Puts `files` in the chat with `peer` as one message waiting for its turn.
fn queue_files(mut app_state: Signal<AppState>, peer: &str, files: Vec<QueuedFile>) -> Option<u64> {
    if files.is_empty() {
        return None;
    }
    let id = {
        let mut st = app_state.write();
        let mut files = files;
        let mut list: Vec<TransferFile> = files.iter().map(TransferFile::from_queued).collect();
        // Not kept where it was picked (shared in by another app, or Android said no): a file
        // this device received itself goes on later from its own copy.
        let unplaced = list.iter().any(|f| f.origin.is_none() && f.text.is_none());
        let copies = if unplaced { st.saved_copies() } else { Default::default() };
        for (f, q) in list.iter_mut().zip(files.iter_mut()) {
            if f.origin.is_none() && f.text.is_none() {
                f.origin = copies.find(&f.name, f.size);
                q.origin.clone_from(&f.origin);
            }
        }
        let smaller = st.smaller_photos && list.iter().any(|f| crate::smaller::shrinks(&f.name));
        let id = st.add_transfer(TransferDirection::Sending, peer.to_owned(), list, TransferStatus::Queued);
        if let Some(t) = st.transfer_mut(id) {
            t.sources = files;
            t.smaller_photos = smaller;
        }
        sync_transfer_service(&st);
        // Kept from now on, so a message still waiting is not lost when the app ends.
        save_history(&st);
        id
    };
    Some(id)
}

/// Adds pasted or picked files to the chat with `peer`, above its message field, to go when
/// Send is pressed ([`send_draft`]).
pub fn stage_files(mut app_state: Signal<AppState>, peer: String, files: Vec<QueuedFile>) {
    let mut st = app_state.write();
    st.stage(peer.clone(), files);
    crate::drafts::set_files(&peer, st.drafts.get(&peer).map(Vec::as_slice).unwrap_or_default());
}

/// Takes one file back out of the chat's draft.
pub fn unstage_file(mut app_state: Signal<AppState>, peer: &str, id: &str) {
    let mut st = app_state.write();
    let before = st.own_copies();
    st.unstage(peer, id);
    crate::drafts::set_files(peer, st.drafts.get(peer).map(Vec::as_slice).unwrap_or_default());
    forget_copies(&st, before);
}

/// Takes every file back out of the chat's draft.
pub fn unstage_all(mut app_state: Signal<AppState>, peer: &str) {
    let mut st = app_state.write();
    let before = st.own_copies();
    st.drafts.remove(peer);
    crate::drafts::set_files(peer, &[]);
    forget_copies(&st, before);
}

/// Puts back the files that waited above each chat's message field when the app last closed
/// ([`crate::drafts`]), each opened again where it was picked or pasted. One no longer there is
/// left out.
pub async fn restore_drafts(
    app_state: Signal<AppState>,
    saved: std::collections::BTreeMap<String, crate::drafts::Draft>,
) {
    let folders = app_state.peek().save_folders();
    for (peer, draft) in saved {
        if draft.files.is_empty() {
            continue;
        }
        let mut files = Vec::new();
        for kept in draft.files {
            match kept_source(&kept.origin, kept.name, &folders).await {
                Ok(source) => files.push(QueuedFile::new(source).with_origin(kept.origin)),
                Err(e) => tracing::info!("a file of a kept draft is no longer there: {e}"),
            }
        }
        stage_files(app_state, peer, files);
    }
}

/// Brings back the voice messages the app closed in the middle of ([`crate::voice::recover`]):
/// each waits above the message field of its chat, to be sent or taken out.
pub async fn recover_recordings(app_state: Signal<AppState>) {
    let (dir, unsent) = {
        let st = app_state.peek();
        (st.config_dir.clone(), st.own_copies())
    };
    let found =
        tokio::task::spawn_blocking(move || crate::voice::recover(&dir, &unsent)).await.unwrap_or_default();
    for (peer, file) in found {
        tracing::info!("a voice message cut short is back ({} bytes)", file.source.size());
        stage_files(app_state, peer, vec![file]);
    }
}

/// At start, once drafts and recordings are back: deletes the voice messages and pasted pictures
/// that nothing shows any more, left by messages that were not kept.
pub fn sweep_copies(app_state: Signal<AppState>) {
    let st = app_state.peek();
    // A history that should be there and is not may only have failed to load.
    if st.keep_history && st.transfers.is_empty() {
        return;
    }
    let folders = [crate::voice::folder(&st.config_dir), crate::paste::folder(&st.config_dir)];
    let in_use = st.own_copies();
    std::thread::spawn(move || {
        let found = folders.iter().filter_map(|dir| std::fs::read_dir(dir).ok()).flatten().flatten();
        for file in found.filter(|file| !in_use.contains(&file.path())) {
            // One made since the start is still on its way into a chat.
            let age = file.metadata().and_then(|m| m.modified()).ok().and_then(|at| at.elapsed().ok());
            if age.is_some_and(|age| age > std::time::Duration::from_secs(3600)) {
                let _ = std::fs::remove_file(file.path());
            }
        }
    });
}

/// After messages went: deletes GlideSend's own copies (voice messages, pasted pictures) among
/// `before` ([`AppState::own_copies`]) that nothing shows any more.
pub fn forget_copies(st: &AppState, before: std::collections::HashSet<std::path::PathBuf>) {
    let still = st.own_copies();
    let gone: Vec<_> = before.into_iter().filter(|path| !still.contains(path)).collect();
    if gone.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        for path in gone {
            if let Err(e) = std::fs::remove_file(&path) {
                tracing::info!("a kept copy could not be deleted: {e}");
            }
        }
    });
}

/// Sends what the chat's message field holds: its files together, then its words as their
/// caption (a message of its own, right after them, as LocalSend has no captions). False when
/// there was nothing to send.
pub fn send_draft(mut app_state: Signal<AppState>, peer: String, words: &str) -> bool {
    let files = app_state.write().drafts.remove(&peer).unwrap_or_default();
    let words = words.trim();
    if files.is_empty() && words.is_empty() {
        return false;
    }
    send_files(app_state, peer.clone(), files);
    if !words.is_empty() {
        let words = QueuedFile::new(FileSource::from_text_message(words.to_string()));
        send_files(app_state, peer.clone(), vec![words]);
    }
    crate::drafts::clear(&peer);
    true
}

fn alias_sender() -> &'static tokio::sync::watch::Sender<String> {
    static ALIAS: std::sync::OnceLock<tokio::sync::watch::Sender<String>> = std::sync::OnceLock::new();
    ALIAS.get_or_init(|| tokio::sync::watch::channel(String::new()).0)
}

/// This device's alias as it changes, for the announcements (main.rs), starting at `now`.
pub fn alias_updates(now: &str) -> tokio::sync::watch::Receiver<String> {
    let alias = alias_sender();
    if alias.borrow().is_empty() {
        alias.send_replace(now.to_string());
    }
    alias.subscribe()
}

fn receive_wanted() -> &'static tokio::sync::watch::Sender<bool> {
    static WANTED: std::sync::OnceLock<tokio::sync::watch::Sender<bool>> = std::sync::OnceLock::new();
    WANTED.get_or_init(|| tokio::sync::watch::channel(true).0)
}

/// The Receive switch for the task that runs receiving (main.rs), starting at `initial`.
pub fn receive_switch(initial: bool) -> tokio::sync::watch::Receiver<bool> {
    let wanted = receive_wanted();
    wanted.send_replace(initial);
    crate::platform::note_receiving(initial);
    wanted.subscribe()
}

/// Renames this device as others see it. Empty, or the device's own name, follows the device's
/// own name from then on.
pub fn set_alias(mut app_state: Signal<AppState>, typed: &str) {
    let typed = typed.trim();
    let (alias, kept, cfg_dir, server) = {
        let mut st = app_state.write();
        // What is kept as typed: nothing when it is the device's own name.
        let kept = if typed == st.own_name { "" } else { typed };
        let alias = if kept.is_empty() { st.own_name.clone() } else { kept.to_string() };
        st.self_info.alias = alias.clone();
        (alias, kept.to_string(), st.config_dir.clone(), st.server_handle.clone())
    };
    crate::platform::save_persisted_alias(&cfg_dir, &kept);
    alias_sender().send_replace(alias.clone());
    if let Some(server) = server {
        spawn_detached(async move { server.update_alias(alias).await });
    }
}

/// Turns receiving on or off, and remembers it. Off, other devices neither see nor reach this
/// one, and nothing keeps GlideSend running in the background on Android. It still finds the
/// devices it can send to while it is on screen.
pub fn set_receiving(mut app_state: Signal<AppState>, on: bool) {
    let dir = {
        let mut st = app_state.write();
        if st.receiving == on {
            return;
        }
        st.receiving = on;
        st.config_dir.clone()
    };
    tracing::info!("Receive turned {}", if on { "on" } else { "off" });
    crate::platform::save_pref(&dir, "receive", if on { "on" } else { "off" });
    crate::platform::note_receiving(on);
    receive_wanted().send_replace(on);
    // Turned on in front, where Android allows starting the service that keeps it receiving.
    sync_transfer_service(&app_state.peek());
    // The notification answers at once: with no transfer its loop looks only every 10 s, and a
    // tap on its "Turn off Receive" left it there for seconds (found on the phone). Woken, the
    // loop drops the button, or the whole notification when nothing else needs the service.
    crate::platform::NOTICE_WAKE.notify_one();
}

/// Runs work that must not stop when the screen that started it closes: a transfer, a scan.
/// Dioxus's `spawn` ties a task to the component it is called from and drops the task when
/// that component goes away. Manual sending's dialog closes right after it starts a send, which
/// left the send at "Waiting to accept" with nothing behind it (found on the tablet). These
/// tasks belong to the app's root instead.
pub fn spawn_detached(work: impl std::future::Future<Output = ()> + 'static) {
    dioxus::dioxus_core::spawn_forever(work);
}

/// Starts the next queued send to `peer`, if one can go now ([`AppState::next_send`]).
pub fn start_next_send(mut app_state: Signal<AppState>, peer: &str) {
    let next = {
        let mut st = app_state.write();
        let next = st.next_send(peer);
        // Marked here, before the task runs, so a second call cannot start it twice.
        next.and_then(|id| st.transfer_mut(id)).map(|t| {
            t.status = TransferStatus::Asking;
            t.id
        })
    };
    if let Some(id) = next {
        spawn_detached(run_send(app_state, id));
    }
}

/// Opens again what a send sends, after the app started again: its texts from the message, its
/// files where they were picked. The files that are gone leave the message; false, with the send
/// failed, when none is left.
async fn reopen_sources(mut app_state: Signal<AppState>, id: u64) -> bool {
    let (wanted, folders) = {
        let st = app_state.peek();
        let Some(t) = st.transfer(id).filter(|t| t.sources.is_empty()) else {
            return true;
        };
        let wanted: Vec<TransferFile> = t.files.iter().filter(|f| !f.finished).cloned().collect();
        (wanted, st.save_folders())
    };
    let mut found = Vec::new();
    let mut gone = HashSet::new();
    for f in wanted {
        let source = match (&f.text, &f.origin) {
            (Some(text), _) => Some(FileSource::from_text_message(text.clone())),
            (None, Some(origin)) => kept_source(origin, f.name.clone(), &folders).await.ok(),
            (None, None) => None,
        };
        match source {
            // The same id: a GlideSend receiver goes on with what it kept of the file.
            Some(source) => found.push(QueuedFile { id: f.id, source, sha256: None, origin: f.origin }),
            None => {
                gone.insert(f.id);
            }
        }
    }
    let mut st = app_state.write();
    let lang = st.lang;
    let smaller = st.smaller_photos;
    let Some(t) = st.transfer_mut(id) else {
        return false;
    };
    if found.is_empty() {
        t.status = TransferStatus::Failed;
        t.error = Some(text(lang, "actions.files_no_longer_here"));
        t.cancel = None;
        return false;
    }
    t.files.retain(|f| !gone.contains(&f.id));
    for q in &found {
        if let Some(f) = t.files.iter_mut().find(|f| f.id == q.id) {
            f.size = q.source.size();
        }
    }
    t.smaller_photos = smaller && found.iter().any(|q| crate::smaller::shrinks(q.source.display_name()));
    t.sources = found;
    if !gone.is_empty() {
        st.status_banner = Some(lang.plural("actions.some_files_no_longer_here", gone.len() as u64, &[]));
    }
    true
}

/// Puts the smaller copies of a send's photos in place of them, once, before it first goes
/// (Settings → Send → Smaller photos). The chat then shows their names and sizes.
async fn make_photos_smaller(mut app_state: Signal<AppState>, id: u64, cancel: &Arc<AtomicBool>) {
    let (sources, dir, in_use) = {
        let mut st = app_state.write();
        let (dir, in_use) = (st.config_dir.clone(), st.own_copies());
        let Some(t) = st.transfer_mut(id).filter(|t| t.smaller_photos) else {
            return;
        };
        (t.sources.clone(), dir, in_use)
    };
    let made = crate::smaller::shrink(sources, dir, in_use, cancel.clone()).await;
    // Cancelled part way: a Retry makes them again.
    if cancel.load(Ordering::Acquire) {
        return;
    }
    let mut st = app_state.write();
    let Some(t) = st.transfer_mut(id) else {
        return;
    };
    t.smaller_photos = false;
    for q in made {
        let Some(f) = t.files.iter_mut().find(|f| f.id == q.id) else {
            continue;
        };
        f.name = q.source.display_name().to_string();
        f.size = q.source.size();
        f.origin.clone_from(&q.origin);
        if let Some(s) = t.sources.iter_mut().find(|s| s.id == q.id) {
            *s = q;
        }
    }
}

async fn run_send(mut app_state: Signal<AppState>, id: u64) {
    // There from the start, so Cancel also stops a send whose photos are still being made
    // smaller, and another try waits until this one has ended.
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut st = app_state.write();
        let Some(t) = st.transfer_mut(id) else {
            return;
        };
        t.cancel = Some(cancel.clone());
    }
    if !reopen_sources(app_state, id).await {
        let peer = {
            let st = app_state.read();
            sync_transfer_service(&st);
            save_history(&st);
            st.transfer(id).map(|t| t.peer.clone())
        };
        if let Some(peer) = peer {
            start_next_send(app_state, &peer);
        }
        return;
    }
    make_photos_smaller(app_state, id, &cancel).await;
    if cancel.load(Ordering::Acquire) {
        let peer = {
            let mut st = app_state.write();
            let Some(t) = st.transfer_mut(id) else {
                return;
            };
            t.cancel = None;
            t.peer.clone()
        };
        start_next_send(app_state, &peer);
        return;
    }
    let prepared = {
        let mut st = app_state.write();
        let lang = st.lang;
        let (self_info, tuning, identity) =
            (st.self_info.clone(), st.tuning.clone(), st.tls_identity.clone());
        let Some(peer_key) = st.transfer(id).map(|t| t.peer.clone()) else {
            return;
        };
        let device = st.device(&peer_key).cloned();
        let Some(t) = st.transfer_mut(id) else {
            return;
        };
        match device {
            None => {
                t.status = TransferStatus::Failed;
                t.error = Some(text(lang, "actions.this_devices_address_is_unknown"));
                t.cancel = None;
                None
            }
            Some(device) => {
                t.error = None;
                // The room the receiver had last time is no longer known.
                t.room = None;
                t.pin_required = false;
                t.started = None;
                t.finished = None;
                t.broke_at = None;
                let left = t.begin_try();
                Some((self_info, tuning, identity, device, left, t.pin.clone(), peer_key))
            }
        }
    };
    let Some((self_info, tuning, identity, device, files, pin, peer_key)) = prepared else {
        {
            let mut st = app_state.write();
            st.alert_failed_replies();
            sync_transfer_service(&st);
            save_history(&st);
        }
        post_alerts(app_state);
        return;
    };
    let alias = app_state.peek().name_of(&device);
    // This try, told apart from a later one of the same transfer by its cancel flag.
    let this_try = cancel.clone();
    sync_transfer_service(&app_state.read());

    let result = match GlideSendClient::new(tuning.clone(), identity.clone()) {
        Ok(client) => {
            let (progress_tx, mut progress_rx) = mpsc::unbounded_channel();
            let send =
                client.send_files(&self_info, &device, files, pin.as_deref(), cancel, Some(progress_tx));
            tokio::pin!(send);
            let result = loop {
                tokio::select! {
                    Some(event) = progress_rx.recv() => apply_send_progress(app_state, id, event),
                    result = &mut send => break result,
                }
            };
            // What arrived is noted before the end is: Retry leaves it out.
            while let Ok(event) = progress_rx.try_recv() {
                apply_send_progress(app_state, id, event);
            }
            result
        }
        Err(err) => Err(err),
    };

    // The device did not answer: it may have gone (closed app, Receive off, other Wi-Fi).
    if matches!(&result, Err(err) if unreachable(err)) {
        spawn(still_there(app_state, peer_key.clone(), tuning, identity));
    }
    {
        let mut st = app_state.write();
        let lang = st.lang;
        let receiving = st.receiving;
        let mut wants_pin = false;
        let mut pin_taken = None;
        let mut unanswered = None;
        let mine = |t: &crate::state::Transfer| t.cancel.as_ref().is_some_and(|c| Arc::ptr_eq(c, &this_try));
        if let Some(t) = st.transfer_mut(id).filter(|t| mine(t)) {
            t.cancel = None;
            // Cancelled from the chat already, and maybe waiting for another try: the outcome no
            // longer matters.
            if matches!(t.status, TransferStatus::Asking | TransferStatus::Running) {
                let now = Instant::now();
                pin_taken = pin.as_deref().filter(|_| pin_confirmed(t.status, &result));
                if pin_over(&result) {
                    t.pin = None;
                }
                match result {
                    Ok(()) => {
                        t.status = TransferStatus::Done;
                        for f in &mut t.files {
                            f.finished = true;
                        }
                        t.finished.get_or_insert(now);
                    }
                    Err(GlideSendError::Cancelled) => t.status = TransferStatus::Cancelled,
                    Err(GlideSendError::Rejected) => t.status = TransferStatus::Declined,
                    Err(GlideSendError::NoAnswer) => {
                        let text = lang.format(
                            "actions.alias_didnt_answer_within_2_minutes",
                            &[("alias", alias.to_string())],
                        );
                        t.status = TransferStatus::Failed;
                        t.error = Some(text.clone());
                        unanswered = Some(text);
                    }
                    Err(GlideSendError::InsufficientStorage(Some(room))) => {
                        let needed: u64 = t.files.iter().filter(|f| !f.finished).map(|f| f.size).sum();
                        let (room_text, needed_text) = (format_size(room), format_size(needed));
                        t.status = TransferStatus::Failed;
                        t.room = Some(room);
                        t.error = Some(lang.format(
                            "actions.alias_has_only_room_free",
                            &[("alias", alias.to_string()), ("room", room_text), ("needed", needed_text)],
                        ));
                    }
                    Err(GlideSendError::PinRequired) => {
                        t.status = TransferStatus::Failed;
                        t.pin_required = true;
                        t.pin_wrong = pin.is_some();
                        wants_pin = true;
                    }
                    Err(err) => {
                        t.status = TransferStatus::Failed;
                        let mut error = describe_error(lang, &err);
                        // A GlideSend receiver keeps what arrived: the send goes on by itself.
                        if t.resumable && broke_on_the_way(&err) && t.auto_tries < AUTO_RESUMES {
                            t.broke_at = Some(now);
                            error.push_str(" · ");
                            // Android stops GlideSend in the background while Receive is off.
                            let text = if cfg!(target_os = "android") && !receiving {
                                "actions.goes_on_by_itself_while_glidesend_is_open"
                            } else {
                                "actions.goes_on_by_itself_when_alias_is_back"
                            };
                            error.push_str(&lang.format(text, &[("alias", alias.to_string())]));
                        }
                        t.error = Some(error);
                    }
                }
                if t.status != TransferStatus::Done {
                    t.finished = None;
                }
            }
        }
        // Its files stay open to forward, unless older sends hold too many already.
        st.hold_sent();
        if wants_pin {
            st.ask_pin(id);
        }
        if let Some(pin) = pin_taken {
            st.share_pin(&peer_key, pin);
        }
        // Nobody there: the sends waiting behind this one are not asked about one by one.
        if let Some(text) = unanswered {
            st.end_queued_sends(&peer_key, &text);
        }
        st.alert_failed_replies();
        sync_transfer_service(&st);
        save_history(&st);
    }
    post_alerts(app_state);
    start_next_send(app_state, &peer_key);
}

/// Applies what a send reports. What happens to its files is drawn at its own pace
/// ([`crate::state::Transfer::file_event_due`]), everything else at once.
fn apply_send_progress(mut app_state: Signal<AppState>, id: u64, event: UploadProgressEvent) {
    let now = Instant::now();
    if !matches!(
        event,
        UploadProgressEvent::FileStarted { .. }
            | UploadProgressEvent::FileResumed { .. }
            | UploadProgressEvent::FileProgress { .. }
            | UploadProgressEvent::FileFinished { .. }
    ) {
        if let Some(t) = app_state.write().transfer_mut(id) {
            t.apply_upload_event(event, now);
        }
        return;
    }
    let due = {
        #[allow(deprecated)]
        let mut st = app_state.write_silent();
        st.transfer_mut(id).is_some_and(|t| {
            let before = t.status;
            t.apply_upload_event(event, now);
            t.file_event_due(before, now)
        })
    };
    if due {
        drop(app_state.write());
    }
}

/// Answers a request waiting here: everything it asks about but the files that are here
/// already, or nothing.
pub fn answer_request(app_state: Signal<AppState>, id: u64, accept: bool) {
    if !accept {
        return answer_request_for(app_state, id, Some(HashSet::new()));
    }
    let wanted = app_state.peek().transfer(id).filter(|t| !t.here.is_empty()).map(|t| {
        let asked = t.files.iter().filter(|f| !f.finished && !t.here.contains_key(&f.id));
        asked.map(|f| f.id.clone()).collect::<HashSet<String>>()
    });
    match wanted {
        Some(wanted) if wanted.is_empty() => keep_what_is_here(app_state, id),
        wanted => answer_request_for(app_state, id, wanted),
    }
}

/// Answers a request whose files are all here already: none comes again, and its message shows
/// the ones that are here.
pub fn keep_what_is_here(mut app_state: Signal<AppState>, id: u64) {
    let mut st = app_state.write();
    let Some(t) = st.transfer_mut(id) else {
        return;
    };
    let Some(answer) = t.answer.take() else {
        return;
    };
    if answer.send(IncomingSessionDecision::AlreadyHere).is_err() {
        // The sender left before the answer.
        t.status = TransferStatus::Cancelled;
    } else {
        t.show_what_is_here(Instant::now());
    }
    sync_transfer_service(&st);
    save_history(&st);
}

/// Answers a request with its notification's own Accept or Decline. The notification stays when
/// the sender gives up, so a tap can come too late: another one then says so, instead of leaving
/// an Accept without any answer. A text taken this way is announced with Reply under it.
pub fn answer_from_notice(mut app_state: Signal<AppState>, id: u64, accept: bool) {
    let waited = app_state.peek().transfer(id).is_some_and(|t| t.status == TransferStatus::Asking);
    answer_request(app_state, id, accept);
    if !accept {
        return;
    }
    {
        let mut st = app_state.write();
        match st.transfer(id).map(|t| t.status) {
            Some(TransferStatus::Cancelled | TransferStatus::Failed) => st.alert_too_late(id),
            Some(TransferStatus::Done) if waited => st.alert_arrival(id),
            _ => {}
        }
    }
    copy_arrived_texts(app_state);
    post_alerts(app_state);
}

/// Answers a request: `None` takes every file, `Some(ids)` only those (none declines).
pub fn answer_request_for(mut app_state: Signal<AppState>, id: u64, only: Option<HashSet<String>>) {
    let mut st = app_state.write();
    let server = st.server_handle.clone();
    let Some(t) = st.transfer_mut(id) else {
        return;
    };
    let Some(answer) = t.answer.take() else {
        return;
    };
    // A folder picked for this request alone: the server must know it before the answer.
    if let (Some(server), Some((picked, _)), Some(session)) = (&server, &t.save_to, &t.session_id) {
        server.use_folder_for(session, crate::savefolder::folder(&picked.dir, picked.tree.as_deref()));
    }
    let decision = match only {
        None => IncomingSessionDecision::AcceptAll,
        Some(ids) => {
            // The request asks only about files that have not arrived; those that came on an
            // earlier try of a continued transfer stay in the message whatever is chosen.
            let asked: HashSet<String> =
                t.files.iter().filter(|f| !f.finished).map(|f| f.id.clone()).collect();
            let ids: HashSet<String> = ids.into_iter().filter(|id| asked.contains(id)).collect();
            if ids.is_empty() {
                IncomingSessionDecision::Reject
            } else if ids.len() == asked.len() {
                IncomingSessionDecision::AcceptAll
            } else {
                let (mut here, mut others) = (0, 0);
                t.files.retain(|f| {
                    let kept = f.finished || ids.contains(&f.id);
                    match t.here.contains_key(&f.id) {
                        _ if kept => {}
                        true => here += 1,
                        false => others += 1,
                    }
                    kept
                });
                t.already += here;
                t.skipped += others;
                IncomingSessionDecision::AcceptSelected(ids)
            }
        }
    };
    let accept = !matches!(decision, IncomingSessionDecision::Reject);
    if answer.send(decision).is_err() {
        // The sender left before the answer.
        t.status = TransferStatus::Cancelled;
    } else if accept && t.is_message() {
        // The text came with the request; the receiver answers 204 and nothing is uploaded.
        t.arrived(Instant::now());
    } else if accept {
        t.status = TransferStatus::Running;
    } else {
        t.status = TransferStatus::Declined;
    }
    let over = !t.status.is_active();
    // A message taken from a device whose texts are copied goes to the clipboard.
    st.note_text_arrived(id);
    sync_transfer_service(&st);
    if over {
        save_history(&st);
    }
}

/// Stops a transfer: a send at once, a receive on this side (the sender sees it refused).
pub fn cancel_transfer(mut app_state: Signal<AppState>, id: u64) {
    let (server, session, peer, winding_down) = {
        let mut st = app_state.write();
        let server = st.server_handle.clone();
        let Some(t) = st.transfer_mut(id) else {
            return;
        };
        if !t.status.is_active() {
            return;
        }
        if let Some(answer) = t.answer.take() {
            let _ = answer.send(IncomingSessionDecision::Reject);
        }
        if let Some(cancel) = &t.cancel {
            cancel.store(true, Ordering::Release);
        }
        // A send whose task still runs starts the next one when it has ended: until then the
        // receiver still has its session open and would turn the next one away as busy.
        let winding_down = t.cancel.is_some();
        t.status = TransferStatus::Cancelled;
        t.finished = None;
        let session = (t.direction == TransferDirection::Receiving).then(|| t.session_id.clone()).flatten();
        let peer = t.peer.clone();
        sync_transfer_service(&st);
        save_history(&st);
        (server, session, peer, winding_down)
    };
    if let (Some(server), Some(session)) = (server, session) {
        spawn_detached(async move { server.cancel_session(&session).await });
    }
    if !winding_down {
        start_next_send(app_state, &peer);
    }
}

/// How many times a broken send goes on by itself before it waits for Retry.
const AUTO_RESUMES: u32 = 6;

/// How long a receiver keeps what arrived of a broken transfer (see the server): a broken send
/// goes on by itself only within it.
const KEPT_FOR: std::time::Duration = std::time::Duration::from_secs(55 * 60);

/// Whether the receiver did not take the PIN of a send.
fn pin_refused(result: &Result<(), GlideSendError>) -> bool {
    matches!(result, Err(GlideSendError::PinRequired | GlideSendError::TooManyPinAttempts))
}

/// Whether the receiver took the PIN of a send that was `before` when it ended: files went, or
/// it answered something that comes after the PIN.
fn pin_confirmed(before: TransferStatus, result: &Result<(), GlideSendError>) -> bool {
    before == TransferStatus::Running
        || matches!(result, Ok(()) | Err(GlideSendError::Rejected | GlideSendError::NoAnswer))
}

/// Whether a send needs its PIN no more: it is done, or was refused.
fn pin_over(result: &Result<(), GlideSendError>) -> bool {
    pin_refused(result) || matches!(result, Ok(()) | Err(GlideSendError::Rejected))
}

/// Whether a send broke because the connection did (Wi-Fi lost, device asleep or gone, link
/// cut), not because the other device said no or a file here could not be read.
fn broke_on_the_way(err: &GlideSendError) -> bool {
    match err {
        GlideSendError::Stalled(_) | GlideSendError::BrokeOff => true,
        GlideSendError::Http(err) => !err.is_status() && !err.is_builder() && !err.is_redirect(),
        _ => false,
    }
}

/// How long after breaking a send waits before going on by itself, by how many times it has.
fn resume_wait(tries: u32) -> std::time::Duration {
    std::time::Duration::from_secs(match tries {
        0 => 3,
        1 => 10,
        2 => 30,
        3 => 60,
        _ => 180,
    })
}

/// The broken sends to GlideSend devices that can go on now: the device is on the network
/// again, the wait for this try is over, and the receiver still keeps what arrived.
pub fn sends_to_resume(st: &AppState, now: Instant) -> Vec<u64> {
    st.transfers
        .iter()
        .filter(|t| t.direction == TransferDirection::Sending && t.status == TransferStatus::Failed)
        .filter(|t| t.cancel.is_none() && !t.sources.is_empty() && st.peers.contains_key(&t.peer))
        .filter(|t| {
            t.broke_at.is_some_and(|at| {
                let since = now.saturating_duration_since(at);
                since >= resume_wait(t.auto_tries) && since < KEPT_FOR
            })
        })
        .map(|t| t.id)
        .collect()
}

/// Lets each broken send to a GlideSend device go on by itself from where it stopped, once
/// the device can be reached again, up to [`AUTO_RESUMES`] times; then Retry is left to the
/// user. Runs while the app does.
pub async fn resume_broken_sends(mut app_state: Signal<AppState>) {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let ids = sends_to_resume(&app_state.peek(), Instant::now());
        for id in ids {
            if let Some(t) = app_state.write().transfer_mut(id) {
                t.auto_tries += 1;
            }
            tracing::info!("a broken send goes on by itself");
            resume_send(app_state, id, None);
        }
    }
}

/// Sends a failed, refused or cancelled send again, with `pin` when the receiver wants one.
/// Tapped by the user: it may go on by itself again as often as when it was new.
pub fn send_again(mut app_state: Signal<AppState>, id: u64, pin: Option<String>) {
    if let Some(t) = app_state.write().transfer_mut(id) {
        t.auto_tries = 0;
    }
    resume_send(app_state, id, pin);
}

/// The PIN window was closed without a PIN ([`AppState::close_pin`]).
pub fn close_pin_window(mut app_state: Signal<AppState>) {
    let peer = {
        let mut st = app_state.write();
        let peer = st.pin_for.and_then(|id| st.transfer(id)).map(|t| t.peer.clone());
        st.close_pin();
        sync_transfer_service(&st);
        save_history(&st);
        peer
    };
    if let Some(peer) = peer {
        start_next_send(app_state, &peer);
    }
}

fn resume_send(mut app_state: Signal<AppState>, id: u64, pin: Option<String>) {
    let peer = {
        let mut st = app_state.write();
        let Some(peer) = st.transfer(id).map(|t| t.peer.clone()) else {
            return;
        };
        // Also when it cannot go again: others may have waited for its PIN.
        if st.queue_again(id, pin) {
            sync_transfer_service(&st);
        }
        peer
    };
    start_next_send(app_state, &peer);
}

/// Sends again only the files in `keep` (with those that already arrived): a send the receiver
/// had no room for, cut down to what fits there.
pub fn send_only(mut app_state: Signal<AppState>, id: u64, keep: HashSet<String>) {
    {
        let mut st = app_state.write();
        let Some(t) = st.transfer_mut(id) else {
            return;
        };
        if t.direction != TransferDirection::Sending || t.status.is_active() || t.cancel.is_some() {
            return;
        }
        let stays = |f: &TransferFile| f.finished || keep.contains(&f.id);
        let gone: HashSet<String> = t.files.iter().filter(|f| !stays(f)).map(|f| f.id.clone()).collect();
        if gone.len() == t.files.len() {
            return;
        }
        t.files.retain(|f| !gone.contains(&f.id));
        t.sources.retain(|q| !gone.contains(&q.id));
        t.dropped += gone.len();
        t.room = None;
    }
    send_again(app_state, id, None);
}

fn text(lang: UiLang, key: &'static str) -> String {
    lang.t(key).to_owned()
}

/// Why a send failed, in words for the chat.
/// The device did not answer at all: its app closed or stopped receiving, it left the Wi-Fi, or
/// the address is old.
fn unreachable(err: &GlideSendError) -> bool {
    matches!(err, GlideSendError::Http(err) if err.is_connect() || err.is_timeout())
}

/// How long a device asked on the spot (the refresh button, a change of network) has to answer.
const CHECK_NOW_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// Asks every device on the network at once whether it is still there, for the refresh button
/// and when this device's addresses change. One that does not answer within [`CHECK_NOW_WAIT`]
/// leaves at once: no second ask and no waiting for the regular rounds (`watch_presence`). With
/// no address on a local network (Wi-Fi off or lost) none can be reached, so all leave at once.
pub fn check_devices_now(mut app_state: Signal<AppState>) {
    spawn_detached(async move {
        let networks = tokio::task::spawn_blocking(glidesend_core::discovery::local_ipv4_networks)
            .await
            .unwrap_or_default();
        let (peers, tuning, identity) = {
            let st = app_state.peek();
            // A device in a transfer with this one is plainly there, while there is a network.
            let busy = |key: &str| st.transfers.iter().any(|t| t.peer == key && t.status.is_active());
            let peers: Vec<glidesend_core::PeerDevice> =
                st.peers.values().filter(|p| networks.is_empty() || !busy(&p.fingerprint)).cloned().collect();
            (peers, st.tuning.clone(), st.tls_identity.clone())
        };
        if peers.is_empty() {
            return;
        }
        if networks.is_empty() {
            tracing::info!("no local network: the {} device(s) on it left", peers.len());
            let mut st = app_state.write();
            // Not reached on another network either.
            st.fast_spares.clear();
            let mut left = false;
            for peer in &peers {
                left |= st.went_away(&peer.fingerprint);
            }
            if left {
                save_history(&st);
            }
            return;
        }
        let Ok(client) = GlideSendClient::new(tuning, identity) else {
            return;
        };
        let asked = Instant::now();
        let asks = peers.iter().map(|p| client.probe(p.ip, p.port, CHECK_NOW_WAIT));
        let answers = futures_util::future::join_all(asks).await;
        let mut st = app_state.write();
        let mut left = false;
        for (peer, answer) in peers.iter().zip(answers) {
            let key = &peer.fingerprint;
            match answer {
                Some(found) if found.fingerprint == *key => st.probed(found),
                other => {
                    // Another device answers at that address now: it is listed in its own right.
                    if let Some(found) = other {
                        st.probed(found);
                    }
                    if !st.heard_since(key, asked) {
                        left |= st.went_away(key);
                    }
                }
            }
        }
        if left {
            save_history(&st);
        }
    });
}

/// A send could not reach `key`: it is asked once more, and if it does not answer it leaves the
/// devices on the network at once and its chat says it left (the failed send was the first
/// miss), instead of showing it online until the next check.
async fn still_there(
    mut app_state: Signal<AppState>,
    key: String,
    tuning: glidesend_core::TransferTuningConfig,
    identity: Option<glidesend_core::TlsIdentity>,
) {
    let Some(peer) = app_state.peek().peers.get(&key).cloned() else {
        return;
    };
    let Ok(client) = GlideSendClient::new(tuning, identity) else {
        return;
    };
    let asked = Instant::now();
    match client.probe(peer.ip, peer.port, crate::PRESENCE_WAIT).await {
        Some(found) if found.fingerprint == key => app_state.write().probed(found),
        _ => {
            let mut st = app_state.write();
            if !st.heard_since(&key, asked) && st.went_away(&key) {
                save_history(&st);
            }
        }
    }
}

fn describe_error(lang: UiLang, err: &GlideSendError) -> String {
    match err {
        GlideSendError::SessionBusy => text(lang, "actions.the_other_device_is_busy_with"),
        GlideSendError::InsufficientStorage(_) => text(lang, "actions.the_receiver_does_not_have_enough"),
        GlideSendError::TooManyPinAttempts => text(lang, "actions.too_many_wrong_pins_wait_a"),
        GlideSendError::TooManyFiles => text(lang, "actions.too_many_files_for_one_send"),
        GlideSendError::Stalled(_) => text(lang, "actions.the_connection_was_lost_nothing_could"),
        // The device did not answer at all: closed app, other network, or an old address.
        err if unreachable(err) => format!(
            "{} {}",
            text(lang, "actions.couldnt_reach_the_device_make_sure"),
            text(lang, "device_list.turn_on_receive_there")
        ),
        GlideSendError::Http(_) | GlideSendError::BrokeOff => {
            text(lang, "actions.the_connection_to_the_device_broke")
        }
        GlideSendError::NotSaved(name) => {
            lang.format("actions.the_other_device_could_not_save", &[("name", name.clone())])
        }
        GlideSendError::FilesFailed { unread, not_saved } => {
            // The first by name, and how many more.
            let named = |names: &[String], key: &'static str| {
                let mut name = names.first()?.clone();
                if names.len() > 1 {
                    name.push_str(&lang.plural("notice.and_more_files", names.len() as u64 - 1, &[]));
                }
                Some(lang.format(key, &[("name", name)]))
            };
            let here = named(unread, "actions.name_could_not_be_read_here");
            let there = named(not_saved, "actions.the_other_device_could_not_save");
            here.into_iter().chain(there).collect::<Vec<_>>().join(" ")
        }
        GlideSendError::ChecksumMismatch => text(lang, "actions.a_file_was_damaged_on_the_way"),
        GlideSendError::Io(_) => text(lang, "actions.a_file_could_not_be_read_here"),
        other => {
            // Its words are English and for the log; the answer's number says enough here.
            tracing::warn!("not delivered: {other}");
            match http_code(&other.to_string()) {
                Some(code) => {
                    lang.format("actions.not_delivered_detail", &[("detail", format!("HTTP {code}"))])
                }
                None => text(lang, "actions.the_connection_to_the_device_broke"),
            }
        }
    }
}

/// The number of the HTTP answer an error's text names ("… failed with HTTP 500 Internal …").
fn http_code(text: &str) -> Option<&str> {
    let code = text.split("HTTP ").nth(1)?.get(..3)?;
    code.bytes().all(|b| b.is_ascii_digit()).then_some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_shows_the_code_the_other_device_answered() {
        assert_eq!(http_code("Peer returned HTTP 507: disk"), Some("507"));
        assert_eq!(http_code("HTTP abc"), None);
        assert_eq!(http_code("connection reset"), None);
    }

    #[test]
    fn a_broken_send_goes_on_by_itself_when_the_device_is_back() {
        use glidesend_core::model::{PeerDevice, ProtocolType, RegisterDto};
        use std::net::{IpAddr, Ipv4Addr};
        use std::time::Duration;
        let me = RegisterDto {
            alias: "me".into(),
            version: "2.1".into(),
            device_model: None,
            device_type: None,
            fingerprint: "mine".into(),
            port: 53317,
            protocol: ProtocolType::Https,
            download: false,
        };
        let mut st = AppState::new("cfg".into(), me, Vec::new(), "dl".into());
        let file = QueuedFile::new(FileSource::from_text_message("big"));
        let id = st.add_transfer(
            TransferDirection::Sending,
            "tab".into(),
            vec![TransferFile::from_queued(&file)],
            TransferStatus::Failed,
        );
        let t0 = Instant::now();
        {
            let t = st.transfer_mut(id).unwrap();
            t.sources = vec![file];
            t.broke_at = Some(t0);
        }
        let later = |secs| t0 + Duration::from_secs(secs);
        assert!(sends_to_resume(&st, later(5)).is_empty(), "the device is not on the network");
        st.found(PeerDevice {
            alias: "Tab".into(),
            version: "2.1".into(),
            device_model: None,
            device_type: None,
            fingerprint: "tab".into(),
            ip: IpAddr::V4(Ipv4Addr::new(192, 168, 1, 9)),
            port: 53317,
            protocol: ProtocolType::Https,
            download: false,
        });
        assert!(sends_to_resume(&st, later(1)).is_empty(), "waits a moment first");
        assert_eq!(sends_to_resume(&st, later(5)), vec![id]);
        st.transfer_mut(id).unwrap().auto_tries = 3;
        assert!(sends_to_resume(&st, later(30)).is_empty(), "waits longer after each try");
        assert_eq!(sends_to_resume(&st, later(61)), vec![id]);
        assert!(sends_to_resume(&st, later(60 * 60)).is_empty(), "the receiver no longer keeps it");
        st.transfer_mut(id).unwrap().broke_at = None;
        assert!(sends_to_resume(&st, later(5)).is_empty(), "declined, cancelled or not GlideSend");
    }

    #[tokio::test]
    async fn an_unreachable_device_gets_plain_words() {
        // A port that was free a moment ago: nothing answers there.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let err = reqwest::Client::new().get(format!("http://127.0.0.1:{port}/")).send().await.unwrap_err();
        let words = describe_error(UiLang::En, &GlideSendError::Http(err));
        assert!(words.starts_with("Couldn't reach the device."), "{words}");
        assert!(!words.contains("http"), "{words}");
    }

    /// A failure people can do something about says what happened, not the program's own words.
    #[test]
    fn a_file_that_fails_gets_plain_words() {
        let says = |err: GlideSendError| describe_error(UiLang::En, &err);
        assert!(says(GlideSendError::NotSaved("a.jpg".into())).contains("couldn't save a.jpg"));
        for err in [
            GlideSendError::ChecksumMismatch,
            GlideSendError::Io(std::io::Error::other("os error 5")),
            GlideSendError::NotSaved("a.jpg".into()),
        ] {
            let words = says(err);
            assert!(!words.contains("HTTP") && !words.contains("error"), "{words}");
        }
        let failed = |unread: &[&str], not_saved: &[&str]| {
            let names = |names: &[&str]| names.iter().map(|n| n.to_string()).collect();
            GlideSendError::FilesFailed { unread: names(unread), not_saved: names(not_saved) }
        };
        let words = says(failed(&["a.jpg"], &["b.jpg", "c.jpg", "d.jpg"]));
        assert!(words.starts_with("a.jpg couldn't be read on this device"), "{words}");
        assert!(words.ends_with(". The other device couldn't save b.jpg and 2 more."), "{words}");
        assert!(!broke_on_the_way(&failed(&["a.jpg"], &[])), "it would fail again by itself");
    }

    /// A PIN is kept while the send may go on, given to the other sends only once the receiver
    /// took it, and forgotten when the send is done or refused.
    #[test]
    fn a_pin_is_kept_until_the_send_is_done_or_refused() {
        use TransferStatus::{Asking, Running};
        assert!(pin_over(&Ok(())) && pin_over(&Err(GlideSendError::Rejected)));
        assert!(pin_over(&Err(GlideSendError::PinRequired)));
        assert!(!pin_over(&Err(GlideSendError::BrokeOff)));
        assert!(pin_confirmed(Running, &Err(GlideSendError::BrokeOff)));
        assert!(pin_confirmed(Asking, &Ok(())));
        assert!(!pin_confirmed(Asking, &Err(GlideSendError::PinRequired)));
        assert!(!pin_confirmed(Asking, &Err(GlideSendError::BrokeOff)), "it may never have seen it");
    }

    #[tokio::test]
    async fn work_started_by_a_closing_dialog_keeps_running() {
        use std::time::Duration;
        static DETACHED: AtomicBool = AtomicBool::new(false);
        static SCOPED: AtomicBool = AtomicBool::new(false);
        static OPEN: GlobalSignal<bool> = Signal::global(|| true);

        #[component]
        fn Dialog() -> Element {
            use_hook(|| {
                spawn_detached(async {
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    DETACHED.store(true, Ordering::SeqCst);
                });
                spawn(async {
                    tokio::time::sleep(Duration::from_millis(30)).await;
                    SCOPED.store(true, Ordering::SeqCst);
                });
            });
            rsx! { div {} }
        }
        fn app() -> Element {
            rsx! {
                if *OPEN.read() {
                    Dialog {}
                }
            }
        }

        let mut dom = VirtualDom::new(app);
        dom.rebuild_in_place();
        // The dialog closes while its work is still under way, as Manual sending's does.
        dom.in_runtime(|| *OPEN.write() = false);
        for _ in 0..10 {
            let _ = tokio::time::timeout(Duration::from_millis(20), dom.wait_for_work()).await;
            dom.render_immediate(&mut dioxus::dioxus_core::NoOpMutations);
        }
        assert!(DETACHED.load(Ordering::SeqCst), "the detached work did not finish");
        // The reason for spawn_detached: a plain spawn dies with its component.
        assert!(!SCOPED.load(Ordering::SeqCst), "a plain spawn outlived its component");
    }
}

/// What a delete took away, for the line that says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deleted {
    Message,
    Messages(usize),
    /// Files picked on a chat's Media and files page.
    Files,
    Chats(usize),
}

/// Deletes the message `id` from its chat; with `files`, also the files it received, from this
/// device (see [`crate::trash`]). A line says what went.
pub fn delete_message(mut app_state: Signal<AppState>, id: u64, files: bool) {
    let (gone, folders, lang) = {
        let mut st = app_state.write();
        // Before the message goes: a folder picked for it alone is kept on it.
        let folders = st.save_folders();
        let before = st.own_copies();
        let Some(gone) = st.delete_transfer(id) else {
            return;
        };
        forget_copies(&st, before);
        save_history(&st);
        (gone, folders, st.lang)
    };
    let list = if files { AppState::received_files([&gone]).0 } else { Vec::new() };
    discard_and_say(app_state, list, folders, Deleted::Message, lang);
}

/// Takes what is picked out of its chat, and `files` (received files the user ticked) from this
/// device (see [`crate::trash`]). A line says what went.
pub fn delete_picks(mut app_state: Signal<AppState>, picks: &Picks, files: Vec<(std::path::PathBuf, usize)>) {
    let (count, folders, lang) = {
        let mut st = app_state.write();
        // Before the messages go: a folder picked for one alone is kept on it.
        let folders = st.save_folders();
        let before = st.own_copies();
        let count = st.delete_picks(picks);
        forget_copies(&st, before);
        save_history(&st);
        (count, folders, st.lang)
    };
    if count == 0 {
        return;
    }
    let what = match picks {
        Picks::Files(_) => Deleted::Files,
        Picks::Messages(_) if count == 1 => Deleted::Message,
        Picks::Messages(_) => Deleted::Messages(count),
    };
    discard_and_say(app_state, files, folders, what, lang);
}

/// Sends `files` to the Trash in the background, then says what went. The dialog that asked
/// closes at once, so the work belongs to the app (see [`spawn_detached`]), not to it.
pub fn discard_and_say(
    mut app_state: Signal<AppState>,
    files: Vec<(std::path::PathBuf, usize)>,
    folders: Vec<crate::savefolder::Picked>,
    what: Deleted,
    lang: UiLang,
) {
    spawn_detached(async move {
        let done = if files.is_empty() {
            crate::trash::Discarded::default()
        } else {
            tokio::task::spawn_blocking(move || crate::trash::discard(&files, &folders))
                .await
                .unwrap_or_default()
        };
        app_state.write().status_banner = Some(deleted_text(what, done, lang));
    });
}

/// "Message deleted. 3 files moved to the Trash.", and what could not be deleted.
pub fn deleted_text(what: Deleted, done: crate::trash::Discarded, lang: UiLang) -> String {
    use crate::trash::{Bin, BIN};
    let files = |n: usize| lang.plural("common.n_files", n as u64, &[]);
    // A sentence that more follows ends the way the language links on ("…،" in Arabic).
    let more = done.gone > 0;
    let mut text = match (what, more) {
        (Deleted::Message, false) => lang.t("actions.message_deleted").to_owned(),
        (Deleted::Message, true) => lang.t("actions.message_deleted_then").to_owned(),
        (Deleted::Messages(n), false) => lang.plural("actions.messages_deleted", n as u64, &[]),
        (Deleted::Messages(n), true) => lang.plural("actions.messages_deleted_then", n as u64, &[]),
        (Deleted::Files, false) => lang.t("actions.removed_from_the_chat").to_owned(),
        (Deleted::Files, true) => lang.t("actions.removed_from_the_chat_then").to_owned(),
        (Deleted::Chats(1), false) => lang.t("actions.chat_deleted").to_owned(),
        (Deleted::Chats(1), true) => lang.t("actions.chat_deleted_then").to_owned(),
        (Deleted::Chats(n), false) => lang.plural("actions.chats_deleted", n as u64, &[]),
        (Deleted::Chats(n), true) => lang.plural("actions.chats_deleted_then", n as u64, &[]),
    };
    if more {
        let key = match BIN {
            Bin::Trash => "actions.files_moved_to_the_trash",
            Bin::Recycle => "actions.files_moved_to_the_recycle_bin",
            Bin::None => "actions.files_deleted_from_this_device",
        };
        text.push(' ');
        text.push_str(&lang.format(key, &[("files", files(done.gone))]));
    }
    if done.failed > 0 {
        text.push(' ');
        text.push_str(&lang.format("actions.count_could_not_be_deleted", &[("count", files(done.failed))]));
    }
    text
}

#[cfg(test)]
mod delete_tests {
    use super::{deleted_text, Deleted};
    use crate::state::UiLang;
    use crate::trash::Discarded;

    #[test]
    fn the_line_after_a_delete_says_what_went() {
        let none = Discarded::default();
        let three = Discarded { gone: 3, failed: 0 };
        let mixed = Discarded { gone: 1, failed: 2 };
        assert_eq!(deleted_text(Deleted::Message, none, UiLang::En), "Message deleted.");
        // Arabic counts: two have their own word, 3 to 10 the plural, 11 and up the singular.
        assert_eq!(deleted_text(Deleted::Chats(2), none, UiLang::Ar), "تم حذف المحادثتين.");
        assert_eq!(deleted_text(Deleted::Chats(3), none, UiLang::Ar), "تم حذف 3 محادثات.");
        assert_eq!(deleted_text(Deleted::Chats(12), none, UiLang::Ar), "تم حذف 12 محادثة.");
        assert_eq!(deleted_text(Deleted::Messages(4), none, UiLang::En), "4 messages deleted.");
        assert_eq!(deleted_text(Deleted::Messages(2), none, UiLang::Ar), "تم حذف رسالتين.");
        let en = deleted_text(Deleted::Message, three, UiLang::En);
        let ar = deleted_text(Deleted::Message, three, UiLang::Ar);
        if cfg!(target_os = "macos") {
            assert_eq!(en, "Message deleted. 3 files moved to the Trash.");
            assert_eq!(ar, "تم حذف الرسالة، ونُقل 3 ملفات إلى سلة المهملات.");
        }
        let failed = deleted_text(Deleted::Chats(1), mixed, UiLang::En);
        assert!(failed.starts_with("Chat deleted. 1 file "), "{failed}");
        assert!(failed.ends_with(" 2 files could not be deleted."), "{failed}");
    }
}
