//! Clipboard sync, off for every device until turned on in its chat's menu: text copied on this
//! device goes to that device as a message while it is on the network, and the device's texts
//! come to this clipboard as they arrive (Copy texts automatically, turned on with it).
//!
//! On a computer the clipboard is looked at every [`EVERY`] while sync is on with any device.
//! Android lets an app read the clipboard only while it is on screen, so there text copied in
//! another app goes when GlideSend is opened again. Only text is synced, up to [`MOST_BYTES`].
//! A text that came from another device is never sent back, and neither is one a password manager
//! marked as secret ([`crate::platform::clipboard_is_secret`]).

use crate::state::AppState;
use dioxus::prelude::*;
use glidesend_core::model::{FileSource, QueuedFile};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How often the clipboard is looked at.
const EVERY: Duration = Duration::from_millis(1200);

/// The longest text synced; a longer copy is left alone.
pub const MOST_BYTES: usize = 100 * 1024;

/// How long a copy waits for a device that is not on the network yet: after GlideSend opens, or
/// the Wi-Fi comes back, devices take some seconds to be found.
const WAITS: Duration = Duration::from_secs(120);

/// How many texts that arrived are remembered, so that none is sent back.
const REMEMBERED: usize = 8;

static ARRIVED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Notes a text that came from another device on its way to the clipboard: it is not sent on.
pub fn arrived(text: &str) {
    let mut list = ARRIVED.lock().unwrap_or_else(|p| p.into_inner());
    list.retain(|t| t != text);
    list.push(text.to_string());
    let extra = list.len().saturating_sub(REMEMBERED);
    list.drain(..extra);
}

fn came_from_another_device(text: &str) -> bool {
    ARRIVED.lock().unwrap_or_else(|p| p.into_inner()).iter().any(|t| t == text || t.trim() == text.trim())
}

/// What the clipboard held when last looked at, and what to do with what it holds now.
#[derive(Default)]
pub struct Watch {
    /// Whether the clipboard was looked at since sync was turned on.
    looked: bool,
    last: Option<String>,
}

impl Watch {
    /// The clipboard holds `now`: the text to send, if it is a new copy made here. The first look
    /// only notes what is there, so turning sync on sends nothing copied before.
    pub fn look(&mut self, now: Option<String>) -> Option<String> {
        if !self.looked {
            self.looked = true;
            self.last = now;
            return None;
        }
        let now = now?;
        if self.last.as_deref() == Some(now.as_str()) {
            return None;
        }
        self.last = Some(now.clone());
        if now.trim().is_empty() || now.len() > MOST_BYTES || came_from_another_device(&now) {
            return None;
        }
        Some(now)
    }

    /// Sync was turned off with every device: the next look starts afresh.
    pub fn forget(&mut self) {
        self.looked = false;
        self.last = None;
    }
}

/// A copy on its way to the devices clipboard sync is on with, until each has got it.
struct Waiting {
    text: String,
    /// The devices sync was on with when it was copied, less those it went to.
    peers: Vec<String>,
    since: Instant,
}

impl Waiting {
    /// The devices among `online` it goes to now, taken off the list.
    fn ready(&mut self, online: &[String]) -> Vec<String> {
        let (ready, rest) = std::mem::take(&mut self.peers).into_iter().partition(|p| online.contains(p));
        self.peers = rest;
        ready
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
    let mut watch = Watch::default();
    let mut waiting: Option<Waiting> = None;
    loop {
        tokio::time::sleep(EVERY).await;
        if app_state.peek().clip_sync.is_empty() {
            watch.forget();
            waiting = None;
            continue;
        }
        if cfg!(target_os = "android") && !crate::platform::app_on_screen() {
            continue;
        }
        let now = tokio::task::spawn_blocking(crate::platform::clipboard_text).await.ok().flatten();
        if waiting.as_ref().is_some_and(|w| !w.goes_on(now.as_deref(), Instant::now())) {
            waiting = None;
        }
        let Some(text) = watch.look(now) else {
            if let Some(waiting) = &mut waiting {
                send_ready(app_state, waiting);
            }
            continue;
        };
        // Read again after the mark, so that the mark and the text are of the same copy.
        let copied = text.clone();
        let open = tokio::task::spawn_blocking(move || {
            !crate::platform::clipboard_is_secret()
                && crate::platform::clipboard_text().as_deref() == Some(copied.as_str())
        });
        if !open.await.unwrap_or(false) {
            tracing::info!("copied text not synced: marked as secret, or gone again");
            continue;
        }
        let peers = app_state.peek().clip_sync.iter().cloned().collect();
        send_ready(app_state, waiting.insert(Waiting { text, peers, since: Instant::now() }));
    }
}

/// Sends a copy to those of its devices that are on the network now.
fn send_ready(app_state: Signal<AppState>, waiting: &mut Waiting) {
    let targets = waiting.ready(&app_state.peek().clip_sync_targets());
    if !targets.is_empty() {
        tracing::info!("copied text synced to {} device(s)", targets.len());
    }
    for peer in targets {
        crate::actions::send_files(
            app_state,
            peer,
            vec![QueuedFile::new(FileSource::from_text_message(waiting.text.clone()))],
        );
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
        let mut w = Waiting { text: "code".into(), peers: vec!["mac".into(), "phone".into()], since: start };
        assert!(w.ready(&[]).is_empty());
        assert!(w.goes_on(Some("code"), start));
        assert_eq!(w.ready(&["phone".into(), "stranger".into()]), ["phone"]);
        assert!(w.ready(&["phone".into()]).is_empty(), "each device once");
        assert!(w.goes_on(Some("code"), start), "the Mac is still missing");
        assert!(!w.goes_on(Some("newer"), start));
        assert!(!w.goes_on(None, start));
        assert!(!w.goes_on(Some("code"), start + WAITS));
        assert_eq!(w.ready(&["mac".into()]), ["mac"]);
        assert!(!w.goes_on(Some("code"), start), "all have it");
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
