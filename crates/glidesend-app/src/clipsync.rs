//! Clipboard sync, off for every device until turned on in its chat's menu: text copied on this
//! device goes to that device as a message while it is on the network, and the device's texts
//! come to this clipboard as they arrive (Copy texts automatically, turned on with it).
//!
//! On a computer the clipboard is looked at every [`EVERY`] while sync is on with any device.
//! Android lets an app read the clipboard only while it is on screen, so there text copied in
//! another app goes when GlideSend is opened again, even after Android closed it. Only text is synced, up to [`MOST_BYTES`].
//! A text that came from another device is never sent back, and neither is one a password manager
//! marked as secret ([`crate::platform::clipboard_is_secret`]).

use crate::state::{AppState, TransferStatus};
use dioxus::prelude::*;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How often the clipboard is looked at.
const EVERY: Duration = Duration::from_millis(1200);

/// The longest text synced; a longer copy is left alone.
pub const MOST_BYTES: usize = 100 * 1024;

/// How long a copy waits for a device that is not on the network yet: after GlideSend opens, or
/// the Wi-Fi comes back, devices take some seconds to be found.
const WAITS: Duration = Duration::from_secs(120);

/// How many texts that arrived are remembered until they are seen on the clipboard, so that none
/// is sent back.
const REMEMBERED: usize = 8;

/// How often a copy is sent again to a device that could not be reached, while it still waits.
const TRIES: u32 = 5;

/// Whether a copy made while GlideSend was closed goes when it opens again. Android closes apps
/// behind others as it likes, and a copy is often made just then; a computer's GlideSend runs all
/// the time, and what was copied before it started is left alone.
const AFTER_CLOSING: bool = cfg!(target_os = "android");

/// Where the mark of the text last seen on the clipboard is kept between runs.
const SEEN_FILE: &str = "clipboard-seen.json";

/// Sync is on with some device: what is seen on the clipboard is noted for the next start.
static ON: AtomicBool = AtomicBool::new(false);

static ARRIVED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Notes a text that came from another device on its way to the clipboard: it is not sent on.
pub fn arrived(text: &str) {
    let mut list = ARRIVED.lock().unwrap_or_else(|p| p.into_inner());
    list.push(plain(text));
    let extra = list.len().saturating_sub(REMEMBERED);
    list.drain(..extra);
    // GlideSend may be closed before the clipboard is looked at again.
    note_seen(text);
}

/// A text as it is compared: some clipboards change the line ends and the spaces around it.
fn plain(text: &str) -> String {
    text.trim().replace("\r\n", "\n")
}

/// Whether the text now on the clipboard is one that arrived. That holds once, with those that
/// arrived before it: the same words copied here later are a copy like any other.
fn came_from_another_device(text: &str) -> bool {
    let mut list = ARRIVED.lock().unwrap_or_else(|p| p.into_inner());
    if list.is_empty() {
        return false;
    }
    let text = plain(text);
    let Some(at) = list.iter().rposition(|t| *t == text) else {
        return false;
    };
    list.drain(..=at);
    true
}

/// What tells one text from another between runs, without keeping the text.
fn mark(text: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(plain(text).as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn save_seen(dir: &std::path::Path, mark: &str) {
    crate::keep::save(dir, SEEN_FILE, &serde_json::json!(mark).to_string());
}

/// The mark [`note_seen`] left in the app's earlier run.
fn seen_before(dir: &std::path::Path) -> Option<String> {
    serde_json::from_str(&crate::keep::load(dir, SEEN_FILE)?).ok()
}

fn note_seen(text: &str) {
    if AFTER_CLOSING && ON.load(Ordering::Acquire) {
        save_seen(&crate::platform::resolve_private_config_dir(), &mark(text));
    }
}

/// What the clipboard held when last looked at, and what to do with what it holds now.
#[derive(Default)]
pub struct Watch {
    /// Whether the clipboard was looked at since sync was turned on.
    looked: bool,
    last: Option<String>,
    /// The mark of the text last seen in the app's earlier run, if sync was on then.
    before: Option<String>,
}

impl Watch {
    /// Goes on from an earlier run of the app, which last saw the text with the mark `before`.
    fn after(before: Option<String>) -> Self {
        Self { before: before.filter(|mark| !mark.is_empty()), ..Self::default() }
    }

    /// The clipboard holds `now`: the text to send, if it is a new copy made here. The first look
    /// only notes what is there, so turning sync on sends nothing copied before; after an earlier
    /// run with sync on, a text other than the one it last saw was copied meanwhile.
    pub fn look(&mut self, now: Option<String>) -> Option<String> {
        if !self.looked {
            // Android may not show the clipboard yet as the app opens: that was no look.
            if now.is_none() && self.before.is_some() {
                return None;
            }
            self.looked = true;
            let before = self.before.take();
            let meanwhile = now.as_deref().zip(before).is_some_and(|(now, before)| mark(now) != before);
            if !meanwhile {
                self.last = now;
                return None;
            }
        }
        let now = now?;
        let arrived = came_from_another_device(&now);
        if self.last.as_deref() == Some(now.as_str()) {
            return None;
        }
        self.last = Some(now.clone());
        if arrived || now.trim().is_empty() || now.len() > MOST_BYTES {
            return None;
        }
        Some(now)
    }

    /// Sync was turned off with every device: the next look starts afresh.
    pub fn forget(&mut self) {
        *self = Self::default();
    }
}

/// How the message that carries a copy to a device is doing.
#[derive(Clone, Copy, PartialEq)]
enum Went {
    /// There, or not to be sent again: the device or the person said no.
    Over,
    UnderWay,
    /// The device could not be reached.
    Broke,
}

fn went(st: &AppState, id: u64) -> Went {
    match st.transfer(id) {
        Some(t) if t.status.is_active() => Went::UnderWay,
        Some(t) if t.status == TransferStatus::Failed && !t.pin_required => Went::Broke,
        _ => Went::Over,
    }
}

/// A copy on its way to the devices clipboard sync is on with, until each has got it.
struct Waiting {
    text: String,
    /// The devices sync was on with when it was copied, less those that have it.
    peers: Vec<String>,
    /// The message that carries it to a device, and how often it was sent.
    sent: HashMap<String, (u64, u32)>,
    since: Instant,
}

impl Waiting {
    fn new(text: String, peers: Vec<String>) -> Self {
        Self { text, peers, sent: HashMap::new(), since: Instant::now() }
    }

    /// The devices among `online` it goes to now, each with the message to send again if it went
    /// there before and broke. Those that have it leave the list.
    fn due(&mut self, online: &[String], went: impl Fn(u64) -> Went) -> Vec<(String, Option<u64>)> {
        let sent = &self.sent;
        self.peers.retain(|p| match sent.get(p) {
            Some(&(id, tries)) => match went(id) {
                Went::Over => false,
                Went::UnderWay => true,
                Went::Broke => tries < TRIES,
            },
            None => true,
        });
        self.peers
            .iter()
            .filter(|p| online.contains(p))
            .filter_map(|p| match sent.get(p) {
                None => Some((p.clone(), None)),
                Some(&(id, _)) => (went(id) == Went::Broke).then(|| (p.clone(), Some(id))),
            })
            .collect()
    }

    /// Whether it still waits for a device: not once it is old, or the clipboard holds something
    /// else, which an older text must not replace on the other device.
    fn goes_on(&self, clipboard: Option<&str>, now: Instant) -> bool {
        !self.peers.is_empty()
            && clipboard == Some(self.text.as_str())
            && now.saturating_duration_since(self.since) < WAITS
    }
}

/// Sends text copied here to the devices clipboard sync is on with, while the app runs.
pub async fn watch(app_state: Signal<AppState>) {
    let config_dir = app_state.peek().config_dir.clone();
    let mut watch = Watch::after(AFTER_CLOSING.then(|| seen_before(&config_dir)).flatten());
    let mut waiting: Option<Waiting> = None;
    // The message that carried the last copy to each device: while it still waits for its turn
    // there, a newer copy takes its place.
    let mut carried: HashMap<String, u64> = HashMap::new();
    let mut first = true;
    loop {
        tokio::time::sleep(EVERY).await;
        if app_state.peek().clip_sync.is_empty() {
            if (ON.swap(false, Ordering::AcqRel) || first) && AFTER_CLOSING {
                save_seen(&config_dir, "");
            }
            first = false;
            watch.forget();
            waiting = None;
            continue;
        }
        first = false;
        ON.store(true, Ordering::Release);
        if cfg!(target_os = "android") && !crate::platform::app_on_screen() {
            continue;
        }
        let now = tokio::task::spawn_blocking(crate::platform::clipboard_text).await.ok().flatten();
        if waiting.as_ref().is_some_and(|w| !w.goes_on(now.as_deref(), Instant::now())) {
            waiting = None;
        }
        let looked = watch.looked;
        let Some(text) = watch.look(now) else {
            // The first look, as sync was turned on: what is there now is not sent at the next
            // start either.
            if let (false, Some(seen)) = (looked, watch.last.clone()) {
                tokio::task::spawn_blocking(move || {
                    if !crate::platform::clipboard_is_secret() {
                        note_seen(&seen);
                    }
                });
            }
            if let Some(waiting) = &mut waiting {
                send_due(app_state, waiting, &mut carried);
            }
            continue;
        };
        // Read again after the mark, so that the mark and the text are of the same copy.
        let copied = text.clone();
        let open = tokio::task::spawn_blocking(move || {
            let open = !crate::platform::clipboard_is_secret()
                && !crate::platform::clipboard_holds_files()
                && crate::platform::clipboard_text().as_deref() == Some(copied.as_str());
            if open {
                note_seen(&copied);
            }
            open
        });
        if !open.await.unwrap_or(false) {
            tracing::info!("copied text not synced: marked as secret, copied files, or gone again");
            continue;
        }
        let peers = app_state.peek().clip_sync.iter().cloned().collect();
        send_due(app_state, waiting.insert(Waiting::new(text, peers)), &mut carried);
    }
}

/// Sends a copy to those of its devices that are on the network now and do not have it.
fn send_due(app_state: Signal<AppState>, waiting: &mut Waiting, carried: &mut HashMap<String, u64>) {
    let due = {
        let st = app_state.peek();
        waiting.due(&st.clip_sync_targets(), |id| went(&st, id))
    };
    if !due.is_empty() {
        tracing::info!("copied text synced to {} device(s)", due.len());
    }
    for (peer, again) in due {
        let id = match again {
            Some(id) => {
                crate::actions::send_again(app_state, id, None);
                Some(id)
            }
            None => {
                crate::actions::send_copy(app_state, &peer, waiting.text.clone(), carried.get(&peer).copied())
            }
        };
        if let Some(id) = id {
            waiting.sent.entry(peer.clone()).or_insert((id, 0)).1 += 1;
            carried.insert(peer, id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Copied while a device was not found yet: it goes there once it is, once, and not after
    /// something else was copied.
    #[test]
    fn a_copy_waits_for_a_device_that_is_not_there_yet() {
        let start = Instant::now();
        let mut w = Waiting::new("code".into(), vec!["mac".into(), "phone".into()]);
        let (mac, phone) = (["mac".to_string()], ["phone".to_string(), "stranger".to_string()]);
        let none = |_| unreachable!("nothing was sent yet");
        assert!(w.due(&[], none).is_empty());
        assert!(w.goes_on(Some("code"), start));
        assert_eq!(w.due(&phone, none), [("phone".to_string(), None)]);
        w.sent.insert("phone".into(), (7, 1));
        assert!(w.due(&phone, |_| Went::UnderWay).is_empty(), "each device once");
        // It was not there after all: the same message goes again.
        assert_eq!(w.due(&phone, |_| Went::Broke), [("phone".to_string(), Some(7))]);
        assert!(w.due(&phone, |_| Went::Over).is_empty());
        assert_eq!(w.peers, ["mac"], "the phone has it");
        assert!(w.goes_on(Some("code"), start), "the Mac is still missing");
        assert!(!w.goes_on(Some("newer"), start));
        assert!(!w.goes_on(None, start));
        assert!(!w.goes_on(Some("code"), w.since + WAITS));
        w.sent.insert("mac".into(), (8, TRIES));
        assert!(w.due(&mac, |_| Went::Broke).is_empty(), "not for ever");
        assert!(!w.goes_on(Some("code"), start), "no one is left");
    }

    #[test]
    fn a_copy_made_while_the_app_was_closed_goes_when_it_opens() {
        let mut w = Watch::after(Some(mark("seen last time")));
        assert_eq!(w.look(None), None, "the clipboard cannot be read yet");
        assert_eq!(w.look(Some("copied meanwhile".into())).as_deref(), Some("copied meanwhile"));
        assert_eq!(w.look(Some("copied meanwhile".into())), None);

        let mut w = Watch::after(Some(mark("seen last time")));
        assert_eq!(w.look(Some("seen last time".into())), None);
        // Sync was off then, or this is the first time: only notes.
        let mut w = Watch::after(Some(String::new()));
        assert_eq!(w.look(Some("old".into())), None);
    }

    #[test]
    fn only_new_copies_made_here_are_sent() {
        let mut w = Watch::default();
        assert_eq!(w.look(Some("there before".into())), None, "the first look only notes");
        assert_eq!(w.look(Some("there before".into())), None);
        assert_eq!(w.look(None), None, "an empty clipboard changes nothing");
        assert_eq!(w.look(Some("hello".into())).as_deref(), Some("hello"));
        assert_eq!(w.look(Some("hello".into())), None, "sent once");

        arrived("from the phone");
        assert_eq!(w.look(Some("from the phone".into())), None, "never sent back");
        assert_eq!(w.look(Some("other".into())).as_deref(), Some("other"));
        assert_eq!(w.look(Some("from the phone".into())).as_deref(), Some("from the phone"), "copied here");
        // Two came at once and only the second was seen on the clipboard.
        arrived("first\nline");
        arrived("second\nline");
        assert_eq!(w.look(Some("second\r\nline".into())), None);
        assert_eq!(w.look(Some("first\nline".into())).as_deref(), Some("first\nline"));
        assert_eq!(w.look(Some("x".repeat(MOST_BYTES + 1))), None, "too long");
        assert_eq!(w.look(Some("   ".into())), None);
        assert_eq!(w.look(Some("hello".into())).as_deref(), Some("hello"), "copied again later");

        w.forget();
        assert_eq!(w.look(Some("new".into())), None, "turned on again: only notes");

        let mut empty_at_first = Watch::default();
        assert_eq!(empty_at_first.look(None), None);
        assert_eq!(empty_at_first.look(Some("first copy".into())).as_deref(), Some("first copy"));
    }
}
