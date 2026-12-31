//! The clipboard over X11, for GNOME under Wayland. GNOME lets a Wayland app read or set the
//! clipboard only while its window has the focus, so `wl-paste` and `wl-copy` take the focus
//! for a moment each time, which clipboard sync would do every second while somebody types.
//! GNOME shares the clipboard with XWayland both ways, and an X11 app needs no window for it.
//!
//! x11rb rather than GTK's own X11 side: that one ends the whole app when XWayland goes away.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use x11rb::connection::{Connection, RequestConnection};
use x11rb::errors::ReplyError;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, Property, SelectionNotifyEvent,
    SelectionRequestEvent, WindowClass, SELECTION_NOTIFY_EVENT,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

/// How long the app that holds the copied content gets for each part of it.
const PATIENCE: Duration = Duration::from_secs(3);

/// How often an answer is looked for meanwhile.
const LOOK: Duration = Duration::from_millis(4);

/// Content larger than this is left alone.
const MOST_BYTES: usize = 128 * 1024 * 1024;

x11rb::atom_manager! {
    /// The names this needs, as the X server numbers them.
    Atoms: AtomsCookie {
        CLIPBOARD,
        TARGETS,
        INCR,
        UTF8_STRING,
        TEXT_UTF8: b"text/plain;charset=utf-8",
        GLIDESEND_CLIPBOARD,
    }
}

type Failed = Box<dyn std::error::Error + Send + Sync>;

/// A connection to the X server with a window of its own, never shown: answers go to it.
struct Seat {
    conn: RustConnection,
    window: u32,
    atoms: Atoms,
}

/// The connection that reads, kept from one look to the next.
static READER: Mutex<Option<Seat>> = Mutex::new(None);

/// Whether this is GNOME under Wayland.
pub fn needed() -> bool {
    let set = |name| std::env::var_os(name).is_some_and(|v| !v.is_empty());
    set("WAYLAND_DISPLAY")
        && set("DISPLAY")
        && std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|desktops| gnome(&desktops))
}

/// Whether `desktops` ("ubuntu:GNOME") names GNOME.
fn gnome(desktops: &str) -> bool {
    desktops.split(':').any(|name| name.eq_ignore_ascii_case("gnome"))
}

/// The copied text; `Ok(None)` where there is none, an error where the X server cannot be asked.
pub fn text() -> Result<Option<String>, Failed> {
    reading(|seat| {
        for kind in [seat.atoms.UTF8_STRING, seat.atoms.TEXT_UTF8] {
            if let Some(bytes) = seat.read(kind)? {
                return Ok(String::from_utf8(bytes).ok());
            }
        }
        Ok(None)
    })
}

/// The types the copied content can be had in ("text/uri-list", "image/png"); none when nothing
/// is copied.
pub fn types() -> Result<Vec<String>, Failed> {
    reading(|seat| {
        let list = seat.read(seat.atoms.TARGETS)?.unwrap_or_default();
        let mut names = Vec::new();
        for atom in list.chunks_exact(4) {
            let atom = Atom::from_ne_bytes([atom[0], atom[1], atom[2], atom[3]]);
            let name = seat.conn.get_atom_name(atom)?.reply()?.name;
            names.push(String::from_utf8_lossy(&name).into_owned());
        }
        Ok(names)
    })
}

/// The copied content as `kind`, one of [`types`].
pub fn contents(kind: &str) -> Result<Option<Vec<u8>>, Failed> {
    reading(|seat| {
        let kind = seat.conn.intern_atom(false, kind.as_bytes())?.reply()?.atom;
        Ok(seat.read(kind)?.filter(|bytes| !bytes.is_empty()))
    })
}

/// Copies `text`, and hands it out until something else is copied. GNOME keeps it after that,
/// also when GlideSend is closed.
pub fn set_text(text: &str) -> bool {
    let owned = || -> Result<Option<Seat>, Failed> {
        let seat = Seat::new()?;
        // What does not fit in one answer is left to the other ways.
        if text.len() + 1024 > seat.conn.maximum_request_bytes() {
            return Ok(None);
        }
        seat.conn.set_selection_owner(seat.window, seat.atoms.CLIPBOARD, x11rb::CURRENT_TIME)?.check()?;
        let owner = seat.conn.get_selection_owner(seat.atoms.CLIPBOARD)?.reply()?.owner;
        Ok((owner == seat.window).then_some(seat))
    };
    let Ok(Some(seat)) = owned() else {
        return false;
    };
    let text = text.to_string();
    std::thread::Builder::new()
        .name("clipboard".into())
        .spawn(move || {
            if let Err(e) = seat.hand_out(&text) {
                tracing::debug!("the X11 clipboard went away: {e}");
            }
        })
        .is_ok()
}

/// Asks over the kept connection; one that broke is opened anew the next time.
fn reading<T>(ask: impl FnOnce(&Seat) -> Result<T, Failed>) -> Result<T, Failed> {
    let mut reader = READER.lock().unwrap_or_else(|p| p.into_inner());
    let seat = match reader.take() {
        // XWayland may have ended since: found out before the question, which is asked once.
        Some(seat) if seat.alive() => seat,
        _ => Seat::new()?,
    };
    let answer = ask(&seat)?;
    *reader = Some(seat);
    Ok(answer)
}

impl Seat {
    fn new() -> Result<Self, Failed> {
        let (conn, screen) = x11rb::connect(None)?;
        let root = conn.setup().roots.get(screen).ok_or("no X11 screen")?.root;
        let atoms = Atoms::new(&conn)?.reply()?;
        let window = conn.generate_id()?;
        let changes = CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        conn.create_window(0, window, root, 0, 0, 1, 1, 0, WindowClass::INPUT_ONLY, 0, &changes)?.check()?;
        Ok(Self { conn, window, atoms })
    }

    fn alive(&self) -> bool {
        self.conn.get_input_focus().is_ok_and(|asked| asked.reply().is_ok())
    }

    /// The clipboard as `kind`; `None` where nothing is copied or not as that.
    fn read(&self, kind: Atom) -> Result<Option<Vec<u8>>, Failed> {
        let place = self.atoms.GLIDESEND_CLIPBOARD;
        // What a question given up on may still have left.
        while self.conn.poll_for_event()?.is_some() {}
        self.conn.delete_property(self.window, place)?;
        self.conn.convert_selection(self.window, self.atoms.CLIPBOARD, kind, place, x11rb::CURRENT_TIME)?;
        let property = self.wait(|event| match event {
            Event::SelectionNotify(e) if e.requestor == self.window && e.target == kind => Some(e.property),
            _ => None,
        })?;
        if property == x11rb::NONE {
            return Ok(None);
        }
        let (type_, first) = self.take(place)?;
        if type_ != self.atoms.INCR {
            return Ok(Some(first));
        }
        // Larger content comes in parts, each after the one before was taken; an empty one ends it.
        let mut whole = Vec::new();
        loop {
            self.wait(|event| match event {
                Event::PropertyNotify(e) if e.atom == place && e.state == Property::NEW_VALUE => Some(()),
                _ => None,
            })?;
            let (_, part) = self.take(place)?;
            if part.is_empty() {
                return Ok(Some(whole));
            }
            whole.extend(part);
            if whole.len() > MOST_BYTES {
                return Err("too much on the clipboard".into());
            }
        }
    }

    /// The answer left in `place`, which asks for the next part by being taken.
    fn take(&self, place: Atom) -> Result<(Atom, Vec<u8>), ReplyError> {
        let longest = (MOST_BYTES / 4) as u32;
        let left = self.conn.get_property(true, self.window, place, AtomEnum::ANY, 0, longest)?.reply()?;
        Ok((left.type_, left.value))
    }

    fn wait<T>(&self, wanted: impl Fn(&Event) -> Option<T>) -> Result<T, Failed> {
        self.conn.flush()?;
        let until = Instant::now() + PATIENCE;
        loop {
            while let Some(event) = self.conn.poll_for_event()? {
                if let Some(found) = wanted(&event) {
                    return Ok(found);
                }
            }
            if Instant::now() >= until {
                return Err("no answer from the app that holds the clipboard".into());
            }
            std::thread::sleep(LOOK);
        }
    }

    /// Answers those who paste, until something else is copied.
    fn hand_out(&self, text: &str) -> Result<(), Failed> {
        self.conn.flush()?;
        loop {
            match self.conn.wait_for_event()? {
                Event::SelectionClear(e) if e.selection == self.atoms.CLIPBOARD => return Ok(()),
                // One who asked and is gone meanwhile is no reason to stop.
                Event::SelectionRequest(e) => match self.answer(&e, text) {
                    Ok(()) | Err(ReplyError::X11Error(_)) => {}
                    Err(e) => return Err(e.into()),
                },
                _ => {}
            }
        }
    }

    fn answer(&self, asked: &SelectionRequestEvent, text: &str) -> Result<(), ReplyError> {
        let texts = [self.atoms.UTF8_STRING, self.atoms.TEXT_UTF8];
        // Old apps name no place for the answer: it goes where they asked for the type.
        let place = if asked.property == x11rb::NONE { asked.target } else { asked.property };
        let known = if asked.target == self.atoms.TARGETS {
            let targets = [self.atoms.TARGETS, texts[0], texts[1]];
            self.conn
                .change_property32(PropMode::REPLACE, asked.requestor, place, AtomEnum::ATOM, &targets)?
                .check()?;
            true
        } else if texts.contains(&asked.target) {
            self.conn
                .change_property8(PropMode::REPLACE, asked.requestor, place, asked.target, text.as_bytes())?
                .check()?;
            true
        } else {
            false
        };
        let done = SelectionNotifyEvent {
            response_type: SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: asked.time,
            requestor: asked.requestor,
            selection: asked.selection,
            target: asked.target,
            property: if known { place } else { x11rb::NONE },
        };
        self.conn.send_event(false, asked.requestor, EventMask::NO_EVENT, done)?.check()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gnome_is_known_by_its_name() {
        assert!(gnome("GNOME"));
        assert!(gnome("ubuntu:GNOME"));
        assert!(!gnome("KDE"));
        assert!(!gnome("sway:wlroots"));
        assert!(!gnome(""));
    }

    /// Needs an X server, as `xvfb-run` or a desktop gives: without one there is nothing to try.
    #[test]
    fn a_text_goes_through_the_x_server_and_back() {
        if x11rb::connect(None).is_err() {
            return;
        }
        for text in ["صباح الخير\nhello".to_string(), "long ".repeat(100_000)] {
            assert!(set_text(&text));
            assert_eq!(super::text().unwrap().as_deref(), Some(text.as_str()));
            assert!(types().unwrap().iter().any(|t| t == "UTF8_STRING"));
            assert_eq!(contents("image/png").unwrap(), None);
        }
    }
}
