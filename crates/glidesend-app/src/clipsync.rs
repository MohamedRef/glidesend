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
use std::time::Duration;

/// How often the clipboard is looked at.
const EVERY: Duration = Duration::from_millis(1200);

/// The longest text synced; a longer copy is left alone.
pub const MOST_BYTES: usize = 100 * 1024;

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

/// Sends text copied here to the devices clipboard sync is on with, while the app runs.
pub async fn watch(app_state: Signal<AppState>) {
    let mut watch = Watch::default();
    loop {
        tokio::time::sleep(EVERY).await;
        if app_state.peek().clip_sync.is_empty() {
            watch.forget();
            continue;
        }
        if cfg!(target_os = "android") && !crate::platform::app_on_screen() {
            continue;
        }
        let now = tokio::task::spawn_blocking(crate::platform::clipboard_text).await.ok().flatten();
        let Some(text) = watch.look(now) else {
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
        let targets = app_state.peek().clip_sync_targets();
        if !targets.is_empty() {
            tracing::info!("copied text synced to {} device(s)", targets.len());
        }
        for peer in targets {
            crate::actions::send_files(
                app_state,
                peer,
                vec![QueuedFile::new(FileSource::from_text_message(text.clone()))],
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
