//! The clipboard through GTK, which the window already uses. For desktops without `wl-copy`,
//! `xclip` or `xsel`, as Ubuntu comes: those are asked first, since what they copy outlives
//! GlideSend and they also read under Wayland while GlideSend is behind other windows.
//!
//! Under GNOME on Wayland those tools take the focus each time, so there [`x11_clipboard`] is
//! asked instead of them.
//!
//! GTK is used on its own thread only, and its answers come through its loop: reading waits for
//! that loop, so nothing here reads from GTK's own thread.

use std::sync::mpsc::channel;
use std::time::Duration;

use super::x11_clipboard;
use gtk::glib::MainContext;

/// How long an app that holds the copied content gets to hand it over.
const PATIENCE: Duration = Duration::from_secs(3);

fn clipboard() -> gtk::Clipboard {
    gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD)
}

/// Copies `text`; false where GTK does not run (the tests, the command line).
pub fn set_text(text: &str) -> bool {
    if gtk::is_initialized_main_thread() {
        clipboard().set_text(text);
        return true;
    }
    if !gtk::is_initialized() {
        return false;
    }
    let text = text.to_string();
    let (done, finished) = channel();
    MainContext::default().invoke(move || {
        clipboard().set_text(&text);
        let _ = done.send(());
    });
    finished.recv_timeout(PATIENCE).is_ok()
}

/// The clipboard tools to read with: none where they would take the focus.
pub fn reading_tools<T>(tools: &[T]) -> &[T] {
    if x11_clipboard::needed() {
        &[]
    } else {
        tools
    }
}

/// The copied text.
pub fn text() -> Option<String> {
    if x11_clipboard::needed() {
        if let Ok(text) = x11_clipboard::text() {
            return text;
        }
    }
    ask(|clipboard, answer| {
        clipboard.request_text(move |_, text| answer(text.map(str::to_string)));
    })
}

/// The types the copied content can be had in ("text/uri-list", "image/png").
pub fn types() -> Vec<String> {
    if x11_clipboard::needed() {
        if let Ok(types) = x11_clipboard::types() {
            return types;
        }
    }
    ask(|clipboard, answer| {
        clipboard.request_contents(&gtk::gdk::Atom::intern("TARGETS"), move |_, data| {
            answer(data.targets().map(|types| types.iter().map(|t| t.name().to_string()).collect()))
        });
    })
    .unwrap_or_default()
}

/// The copied content as `kind`, one of [`types`].
pub fn contents(kind: &str) -> Option<Vec<u8>> {
    if x11_clipboard::needed() {
        if let Ok(contents) = x11_clipboard::contents(kind) {
            return contents;
        }
    }
    let kind = kind.to_string();
    ask(move |clipboard, answer| {
        clipboard.request_contents(&gtk::gdk::Atom::intern(&kind), move |_, data| {
            answer(Some(data.data()).filter(|bytes| !bytes.is_empty()))
        });
    })
}

/// Runs `question` on GTK's thread and waits here for its answer.
fn ask<T: Send + 'static>(
    question: impl FnOnce(&gtk::Clipboard, Box<dyn FnOnce(Option<T>)>) + Send + 'static,
) -> Option<T> {
    if !gtk::is_initialized() || gtk::is_initialized_main_thread() {
        return None;
    }
    let (tx, rx) = channel();
    MainContext::default().invoke(move || {
        question(
            &clipboard(),
            Box::new(move |answer| {
                let _ = tx.send(answer);
            }),
        );
    });
    rx.recv_timeout(PATIENCE).ok().flatten()
}
