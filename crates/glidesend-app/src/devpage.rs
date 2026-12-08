//! Development aid, compiled into debug builds only. With `GLIDESEND_DEV_PAGE_DIR` set, the app
//! runs the JavaScript of `<dir>/run.js` whenever that file appears, writes what it returns
//! (as JSON) to `<dir>/result.json`, and deletes `run.js`. Scripts can then read and drive the
//! page where no DevTools protocol is available (macOS WKWebView). Release builds have none of
//! this; `scripts/dev/page.py` is the other end.
//!
//! With `GLIDESEND_DEV_FAST_MODE` set, a computer also shows the phone's Fast Mode screens and
//! [`fake_phone`] answers for `FastModeHost.kt`, so the real state machine and screens can be
//! looked at without a phone: a frequency in MHz (`5180`, `2412`) opens a network on it, and
//! `denied` refuses the permission. Joining a scanned network succeeds, with the other phone at
//! 192.0.2.1 (an address kept for documentation, where nothing answers).
//!
//! With `GLIDESEND_DEV_PHONE` set to `name|model` ("Galaxy S24 Ultra|Samsung S24 Ultra"), a
//! computer draws what an Android phone draws: that name and model on the top card, the App
//! tile and Send GlideSend, to look at the phone's screens (and take screenshots of them) without
//! a phone. What only a phone can do behind those buttons does nothing here.

use dioxus::prelude::*;
use std::path::PathBuf;
#[cfg(not(target_os = "android"))]
use std::sync::Mutex;
use std::time::Duration;

#[cfg(not(target_os = "android"))]
use crate::fastmode::{Action, FastInput, FastNetwork, HostEvent, Link};

#[cfg(not(target_os = "android"))]
fn fake_fast_mode() -> Option<String> {
    std::env::var("GLIDESEND_DEV_FAST_MODE").ok()
}

/// With `GLIDESEND_DEV_PICK_FOLDER` set, the folder picker answers with that folder at once
/// (`-` for closed without a pick), so the save-folder screens can be driven without a dialog.
#[cfg(not(target_os = "android"))]
pub fn picked_folder() -> Option<Option<PathBuf>> {
    let dir = std::env::var_os("GLIDESEND_DEV_PICK_FOLDER")?;
    Some((dir != "-").then(|| PathBuf::from(dir)))
}

/// The name and model of the phone this debug build draws (`GLIDESEND_DEV_PHONE`).
#[cfg(not(target_os = "android"))]
pub fn played_phone() -> Option<(String, String)> {
    let value = std::env::var("GLIDESEND_DEV_PHONE").ok()?;
    let (name, model) = value.split_once('|').unwrap_or((value.as_str(), value.as_str()));
    Some((name.trim().to_string(), model.trim().to_string()))
}

/// Whether this debug build shows the phone's Fast Mode screens.
#[cfg(not(target_os = "android"))]
pub fn hosts_fast_mode() -> bool {
    fake_fast_mode().is_some()
}

/// Answers a Fast Mode action as the phone would (only with `GLIDESEND_DEV_FAST_MODE`).
#[cfg(not(target_os = "android"))]
pub fn fake_phone(action: &Action) {
    static NETWORK: Mutex<Option<(String, String)>> = Mutex::new(None);
    static JOINED: Mutex<Option<String>> = Mutex::new(None);
    let Some(mode) = fake_fast_mode() else {
        return;
    };
    let event = match action {
        Action::Create { .. } if mode == "denied" => HostEvent::Denied,
        Action::Create { ssid, passphrase, .. } => {
            if let Ok(mut n) = NETWORK.lock() {
                *n = Some((ssid.clone(), passphrase.clone()));
            }
            HostEvent::Created
        }
        Action::QueryGroup { .. } => {
            let made = NETWORK.lock().ok().and_then(|n| n.clone());
            HostEvent::Group(made.map(|(ssid, passphrase)| FastNetwork {
                ssid,
                passphrase,
                mhz: mode.parse().ok(),
                clients: 0,
            }))
        }
        Action::Remove => HostEvent::Removed,
        Action::Join { .. } if mode == "denied" => HostEvent::JoinDenied,
        Action::Join { ssid, .. } => {
            if let Ok(mut j) = JOINED.lock() {
                *j = Some(ssid.clone());
            }
            HostEvent::Changed
        }
        Action::QueryLink => {
            let joined = JOINED.lock().ok().and_then(|j| j.clone());
            HostEvent::Link(joined.map(|ssid| Link {
                owner: false,
                ssid,
                host: Some(std::net::Ipv4Addr::new(192, 0, 2, 1)),
            }))
        }
        Action::Leave => {
            if let Ok(mut j) = JOINED.lock() {
                *j = None;
            }
            HostEvent::Left
        }
        Action::ScanNetwork { .. } | Action::CheckJoin { .. } | Action::FindHost { .. } => return,
    };
    crate::fastmode::send(FastInput::Host(event));
}

pub fn use_dev_page() {
    use_future(|| async {
        let Some(dir) = std::env::var_os("GLIDESEND_DEV_PAGE_DIR").map(PathBuf::from) else {
            return;
        };
        let (script, result) = (dir.join("run.js"), dir.join("result.json"));
        loop {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let Ok(js) = std::fs::read_to_string(&script) else {
                continue;
            };
            let _ = std::fs::remove_file(&script);
            let answer = match document::eval(&js).await {
                Ok(value) => serde_json::json!({ "ok": value }),
                Err(err) => serde_json::json!({ "error": err.to_string() }),
            };
            let tmp = dir.join("result.json.tmp");
            if std::fs::write(&tmp, answer.to_string()).is_ok() {
                let _ = std::fs::rename(&tmp, &result);
            }
        }
    });
}
