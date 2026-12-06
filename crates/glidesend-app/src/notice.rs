//! What the Android transfer notification shows, worked out from the app state: who the
//! transfer is with, the file on its way, bytes moved out of the total, speed and folder.
//! The notification itself lives in `TransferForegroundService.kt`; `platform` hands it this.

use std::path::Path;
use std::time::{Duration, Instant};

use glidesend_core::FileSource;

use crate::state::{AppState, Transfer, TransferDirection, TransferFile, TransferStatus, UiLang};
use crate::ui::format_size;

/// `permille` value for a bar that moves without a known end (waiting for the other side).
pub const MOVING_BAR: i32 = -1;
/// `permille` value for no bar at all.
pub const NO_BAR: i32 = -2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferNotice {
    pub sending: bool,
    pub title: String,
    /// The one line shown while the notification is collapsed.
    pub text: String,
    /// The lines shown once it is expanded.
    pub details: String,
    /// 0–1000, or [`MOVING_BAR`] / [`NO_BAR`].
    pub permille: i32,
}

/// True while something needs the transfer service: a request waiting for an answer, or a
/// transfer that has not finished (a send waiting for the receiver or for its turn counts).
pub fn needs_transfer_service(st: &AppState) -> bool {
    st.transfers.iter().any(|t| t.status.is_active())
}

/// How long the service stays up after the last transfer ends. Android freezes an app in the
/// background within seconds of its service stopping, and a frozen app takes no connections:
/// without this, a sender's next transfer fails while GlideSend is in the background.
pub const STAY_READY: Duration = Duration::from_secs(60);

/// Whether the service should still run at `now`. `idle_since` keeps when nothing last needed
/// it; the service stops once that is [`STAY_READY`] ago.
pub fn keep_service(needed: bool, idle_since: &mut Option<Instant>, now: Instant) -> bool {
    if needed {
        *idle_since = None;
        return true;
    }
    let since = *idle_since.get_or_insert(now);
    now.saturating_duration_since(since) < STAY_READY
}

/// The notification while the service waits for the next transfer.
pub fn ready_notice(lang: UiLang) -> TransferNotice {
    let ar = lang == UiLang::Ar;
    TransferNotice {
        sending: false,
        title: if ar {
            "GlideSend جاهز للاستقبال".into()
        } else {
            "GlideSend is ready to receive".into()
        },
        text: if ar { "خامل: 1 د".into() } else { "Idle: 1 min".into() },
        details: String::new(),
        permille: NO_BAR,
    }
}

/// The notification for the current state, or None when there is nothing to show.
pub fn compose(st: &AppState, now: Instant) -> Option<TransferNotice> {
    let ar = st.lang == UiLang::Ar;
    let tr = |a: &str, e: &str| if ar { a.to_string() } else { e.to_string() };

    // A request waiting for the user comes first: it needs an answer.
    let asked = st
        .transfers
        .iter()
        .find(|t| t.direction == TransferDirection::Receiving && t.status == TransferStatus::Asking);
    if let Some(t) = asked {
        let alias = st.alias_of(&t.peer);
        let count = t.files.len();
        if t.is_message() {
            return Some(TransferNotice {
                sending: false,
                title: if ar { format!("رسالة من {alias}") } else { format!("Message from {alias}") },
                text: tr("افتح GlideSend عشان تقبل أو ترفض", "Open GlideSend to accept or decline"),
                details: String::new(),
                permille: NO_BAR,
            });
        }
        return Some(TransferNotice {
            sending: false,
            title: if ar {
                format!("{alias} عايز يبعتلك {}", files_ar(count))
            } else {
                format!("{alias} wants to send you {}", files_en(count))
            },
            text: match t.room.filter(|&room| t.total_bytes() > room) {
                // Too big for the free space: the card there offers what fits.
                Some(room) => format!(
                    "{} · {}",
                    format_size(t.total_bytes()),
                    if ar {
                        format!("مش هيكفي، الفاضي {}. افتح واختار اللي يكفي", format_size(room))
                    } else {
                        format!("Only {} free here. Open to pick what fits", format_size(room))
                    }
                ),
                None => format!(
                    "{} · {}",
                    format_size(t.total_bytes()),
                    tr("افتح GlideSend عشان تقبل أو ترفض", "Open GlideSend to accept or decline")
                ),
            },
            details: String::new(),
            permille: NO_BAR,
        });
    }

    let active: Vec<&Transfer> = st.transfers.iter().filter(|t| t.status.is_active()).collect();
    let moving: Vec<&Transfer> = active
        .iter()
        .copied()
        .filter(|t| t.status == TransferStatus::Running && !t.files.is_empty())
        .collect();
    let who = |t: &Transfer| {
        let p = st.alias_of(&t.peer);
        match t.direction {
            TransferDirection::Sending => tr(&format!("بيبعت لـ {p}"), &format!("Sending to {p}")),
            TransferDirection::Receiving => tr(&format!("بيستلم من {p}"), &format!("Receiving from {p}")),
        }
    };

    let Some(first) = moving.first().copied() else {
        // Sends waiting for the receiver to accept, or for their turn.
        let t = active.first()?;
        let other = st.alias_of(&t.peer);
        return Some(TransferNotice {
            sending: t.direction == TransferDirection::Sending,
            title: who(t),
            text: tr(&format!("مستني {other} يقبل"), &format!("Waiting for {other} to accept")),
            details: String::new(),
            permille: MOVING_BAR,
        });
    };

    let total: u64 = moving.iter().map(|t| t.total_bytes()).sum();
    let moved: u64 = moving.iter().map(|t| t.moved_bytes()).sum();
    let file_count: usize = moving.iter().map(|t| t.files.len()).sum();
    let finished: usize = moving.iter().map(|t| t.finished_files()).sum();
    if finished == file_count {
        return None;
    }

    // The file on its way: one with bytes moving, else the next to start. Files sent at the
    // same time are counted after its name.
    let lead = moving.iter().copied().find(|t| t.files.iter().any(|f| !f.finished)).unwrap_or(first);
    let on_way: Vec<&TransferFile> = lead.files.iter().filter(|f| !f.finished && f.transferred > 0).collect();
    let current = on_way.first().copied().or_else(|| lead.files.iter().find(|f| !f.finished))?;
    let mut name = current.name.clone();
    if on_way.len() > 1 {
        let more = on_way.len() - 1;
        name.push_str(&if ar { format!(" (+{more} كمان)") } else { format!(" (+{more} more)") });
    }

    let permille = if total > 0 { (moved.saturating_mul(1000) / total) as i32 } else { 0 };
    let percent = permille / 10;
    let rate: Option<f64> = {
        let rates: Vec<f64> = moving.iter().filter_map(|t| t.speed(now)).collect();
        (!rates.is_empty()).then(|| rates.iter().sum())
    };
    let speed = rate.map(|r| format!("\u{2066}{}/s\u{2069}", format_size(r as u64)));
    let left = rate.map(|r| time_left(((total - moved) as f64 / r).ceil() as u64, ar));

    // The title carries the numbers: collapsed, some phones (Samsung) show only the title and
    // the bar.
    let mut title = format!("{percent}% · {} / {}", format_size(moved), format_size(total));
    if let Some(speed) = &speed {
        title.push_str(&format!(" · {speed}"));
    }
    let mut stats = format!("{percent}%");
    if let Some(left) = &left {
        stats.push_str(&format!(" · {left}"));
    }
    let count = if ar {
        format!("الملفات: {finished} / {file_count}")
    } else {
        format!("Files: {finished} / {file_count}")
    };

    if moving.len() > 1 {
        // Several transfers at once: one line for each.
        let heading = tr(
            &format!("{} عمليات نقل مع بعض", moving.len()),
            &format!("{} transfers at once", moving.len()),
        );
        let mut lines = vec![heading.clone(), stats];
        for t in &moving {
            let arrow = if t.direction == TransferDirection::Sending { "↑" } else { "↓" };
            let pct = if t.total_bytes() > 0 { t.moved_bytes() * 100 / t.total_bytes() } else { 100 };
            lines.push(format!("{arrow} {} · {pct}%", st.alias_of(&t.peer)));
        }
        lines.push(count);
        return Some(TransferNotice {
            sending: lead.direction == TransferDirection::Sending,
            title,
            text: format!("{heading}: {name}"),
            details: lines.join("\n"),
            permille,
        });
    }

    let sending = lead.direction == TransferDirection::Sending;
    let folder = if sending {
        lead.sources.iter().find(|q| q.id == current.id).and_then(|q| match &q.source {
            FileSource::Path { path, .. } => path.parent().map(Path::to_path_buf),
            _ => None,
        })
    } else {
        // A folder picked for this request alone, else the usual one.
        Some(lead.save_to.as_ref().map(|(picked, _)| picked.dir.clone()).unwrap_or_else(|| st.destination_dir.clone()))
    };
    let place = match (folder, sending) {
        (Some(dir), true) => tr(&format!("من: {}", ltr(&dir)), &format!("From: {}", ltr(&dir))),
        (Some(dir), false) => tr(&format!("بيتحفظ في: {}", ltr(&dir)), &format!("Saving to: {}", ltr(&dir))),
        (None, _) => String::new(),
    };
    let who = who(lead);
    let text = format!("{who}: {name}");
    let details =
        [who, name, stats, place, count].into_iter().filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");

    Some(TransferNotice { sending, title, text, details, permille })
}

/// "12 s left", "3 min 05 s left", "1 h 04 min left".
fn time_left(secs: u64, ar: bool) -> String {
    let (h, m, s) = (secs / 3600, secs % 3600 / 60, secs % 60);
    match (h, m, ar) {
        (0, 0, true) => format!("فاضل {s} ث"),
        (0, 0, false) => format!("{s} s left"),
        (0, _, true) => format!("فاضل {m} د {s:02} ث"),
        (0, _, false) => format!("{m} min {s:02} s left"),
        (_, _, true) => format!("فاضل {h} س {m:02} د"),
        (_, _, false) => format!("{h} h {m:02} min left"),
    }
}

/// A path kept left to right inside Arabic text.
fn ltr(path: &Path) -> String {
    format!("\u{2066}{}\u{2069}", path.display())
}

fn files_ar(count: usize) -> String {
    match count {
        1 => "ملف واحد".to_string(),
        2 => "ملفين".to_string(),
        3..=10 => format!("{count} ملفات"),
        _ => format!("{count} ملف"),
    }
}

fn files_en(count: usize) -> String {
    if count == 1 {
        "1 file".to_string()
    } else {
        format!("{count} files")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr};
    use std::path::PathBuf;
    use std::time::Duration;
    use glidesend_core::model::PROTOCOL_VERSION;
    use glidesend_core::{PeerDevice, ProtocolType, RegisterDto};

    const MIB: u64 = 1024 * 1024;

    fn state(lang: UiLang) -> AppState {
        let me = RegisterDto {
            alias: "me".into(),
            version: PROTOCOL_VERSION.into(),
            device_model: None,
            device_type: None,
            fingerprint: "fp".into(),
            port: 53317,
            protocol: ProtocolType::Https,
            download: false,
        };
        let mut st = AppState::new(
            PathBuf::from("/cfg"),
            me,
            Vec::new(),
            PathBuf::from("/storage/emulated/0/Download/GlideSend"),
        );
        st.lang = lang;
        for alias in ["Mac", "Galaxy"] {
            st.remember(PeerDevice {
                alias: alias.into(),
                version: PROTOCOL_VERSION.into(),
                device_model: None,
                device_type: None,
                fingerprint: alias.to_lowercase(),
                ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
                port: 53317,
                protocol: ProtocolType::Https,
                download: false,
            });
        }
        st
    }

    fn file(name: &str, moved: u64, total: u64) -> TransferFile {
        TransferFile {
            id: name.into(),
            name: name.into(),
            size: total,
            transferred: moved,
            finished: moved == total,
            saved_path: None,
            text: None,
        }
    }

    /// A transfer with `peer` whose bytes started moving `secs` seconds before `now`.
    fn running(
        st: &mut AppState,
        direction: TransferDirection,
        peer: &str,
        files: Vec<TransferFile>,
        now: Instant,
        secs: u64,
    ) -> u64 {
        let id = st.add_transfer(direction, peer.into(), files, TransferStatus::Running);
        st.transfer_mut(id).unwrap().started = Some(now - Duration::from_secs(secs));
        id
    }

    #[test]
    fn receiving_shows_file_amounts_speed_and_folder() {
        let mut st = state(UiLang::En);
        let now = Instant::now();
        let files = vec![file("a.mp4", 64 * MIB, 64 * MIB), file("b.mp4", 32 * MIB, 192 * MIB)];
        running(&mut st, TransferDirection::Receiving, "mac", files, now, 4);
        let n = compose(&st, now).unwrap();
        assert!(!n.sending);
        // 96 of 256 MiB: 37.5 %, at 24 MiB/s, so 160 MiB take 7 s more.
        assert_eq!(n.permille, 375);
        assert_eq!(
            n.title,
            "37% · \u{2066}96.0 MB\u{2069} / \u{2066}256.0 MB\u{2069} · \u{2066}\u{2066}24.0 MB\u{2069}/s\u{2069}"
        );
        assert_eq!(n.text, "Receiving from Mac: b.mp4");
        assert_eq!(
            n.details.lines().collect::<Vec<_>>(),
            [
                "Receiving from Mac",
                "b.mp4",
                "37% · 7 s left",
                "Saving to: \u{2066}/storage/emulated/0/Download/GlideSend\u{2069}",
                "Files: 1 / 2",
            ]
        );
    }

    #[test]
    fn arabic_sizes_pick_their_unit_and_parallel_files_are_counted() {
        let mut st = state(UiLang::Ar);
        let now = Instant::now();
        let files = vec![file("a.bin", 512 * 1024, 3 * 1024 * MIB), file("b.bin", 1024, 2048)];
        running(&mut st, TransferDirection::Sending, "galaxy", files, now, 1);
        let n = compose(&st, now).unwrap();
        assert!(n.sending);
        assert!(
            n.title.starts_with("0% · \u{2066}513.0 KB\u{2069} / \u{2066}3.00 GB\u{2069} · "),
            "{}",
            n.title
        );
        assert_eq!(n.text, "بيبعت لـ Galaxy: a.bin (+1 كمان)");
        // 3 GiB at 513 KiB/s: the hours show.
        assert!(n.details.contains("فاضل 1 س 42 د"), "{}", n.details);
        // Files picked on Android have no folder line.
        assert!(!n.details.contains("من:"), "{}", n.details);
    }

    #[test]
    fn a_send_and_a_receive_at_once_share_one_notification() {
        let mut st = state(UiLang::En);
        let now = Instant::now();
        // 30 of 100 MiB up in 3 s, 20 of 50 MiB down in 2 s: 50 of 150 MiB at 20 MiB/s.
        running(
            &mut st,
            TransferDirection::Sending,
            "mac",
            vec![file("up.bin", 30 * MIB, 100 * MIB)],
            now,
            3,
        );
        running(
            &mut st,
            TransferDirection::Receiving,
            "galaxy",
            vec![file("down.bin", 20 * MIB, 50 * MIB)],
            now,
            2,
        );
        // A send queued behind the first one to the Mac is not counted yet.
        st.add_transfer(
            TransferDirection::Sending,
            "mac".into(),
            vec![file("later.bin", 0, MIB)],
            TransferStatus::Queued,
        );
        let n = compose(&st, now).unwrap();
        assert_eq!(n.permille, 333);
        assert!(n.title.contains("\u{2066}20.0 MB\u{2069}/s"), "{}", n.title);
        assert_eq!(n.text, "2 transfers at once: up.bin");
        assert_eq!(
            n.details.lines().collect::<Vec<_>>(),
            ["2 transfers at once", "33% · 5 s left", "↑ Mac · 30%", "↓ Galaxy · 40%", "Files: 0 / 2"]
        );
        assert!(needs_transfer_service(&st));
    }

    #[test]
    fn service_stays_up_a_while_after_the_last_transfer() {
        let start = Instant::now();
        let mut idle = None;
        assert!(keep_service(true, &mut idle, start));
        assert_eq!(idle, None);
        // The last transfer ended: still up until STAY_READY has passed.
        assert!(keep_service(false, &mut idle, start));
        assert!(keep_service(false, &mut idle, start + STAY_READY - Duration::from_secs(1)));
        assert!(!keep_service(false, &mut idle, start + STAY_READY));
        // A new transfer in between starts the wait again.
        let mut idle = None;
        assert!(keep_service(false, &mut idle, start));
        assert!(keep_service(true, &mut idle, start + Duration::from_secs(50)));
        assert!(keep_service(false, &mut idle, start + Duration::from_secs(70)));
        assert!(keep_service(false, &mut idle, start + Duration::from_secs(129)));
        assert!(!keep_service(false, &mut idle, start + Duration::from_secs(130)));
    }

    #[test]
    fn time_left_reads_naturally() {
        assert_eq!(time_left(9, false), "9 s left");
        assert_eq!(time_left(185, false), "3 min 05 s left");
        assert_eq!(time_left(3840, false), "1 h 04 min left");
        assert_eq!(time_left(185, true), "فاضل 3 د 05 ث");
    }

    #[test]
    fn waiting_states_and_the_end() {
        let mut st = state(UiLang::En);
        let now = Instant::now();
        assert_eq!(compose(&st, now), None);
        assert!(!needs_transfer_service(&st));

        let send = st.add_transfer(
            TransferDirection::Sending,
            "mac".into(),
            vec![file("a", 0, 10)],
            TransferStatus::Asking,
        );
        let n = compose(&st, now).unwrap();
        assert_eq!((n.text.as_str(), n.permille), ("Waiting for Mac to accept", MOVING_BAR));
        assert!(needs_transfer_service(&st));

        let t = st.transfer_mut(send).unwrap();
        t.status = TransferStatus::Running;
        t.files[0].transferred = 10;
        t.files[0].finished = true;
        assert_eq!(compose(&st, now), None, "a finished transfer shows nothing");
        st.transfer_mut(send).unwrap().status = TransferStatus::Done;
        assert!(!needs_transfer_service(&st));

        let asked = st.add_transfer(
            TransferDirection::Receiving,
            "mac".into(),
            vec![file("f", 0, 5 * MIB)],
            TransferStatus::Asking,
        );
        let n = compose(&st, now).unwrap();
        assert_eq!(n.title, "Mac wants to send you 1 file");
        assert_eq!(n.permille, NO_BAR);
        assert!(needs_transfer_service(&st));
        st.transfer_mut(asked).unwrap().status = TransferStatus::Declined;
        assert!(!needs_transfer_service(&st));
    }

    #[test]
    fn the_time_a_transfer_took_stops_when_it_ends() {
        let mut st = state(UiLang::En);
        let start = Instant::now();
        let id =
            st.add_transfer(TransferDirection::Receiving, "mac".into(), Vec::new(), TransferStatus::Running);
        let t = st.transfer_mut(id).unwrap();
        assert_eq!(t.elapsed(start), None);
        t.started = Some(start);
        t.finished = Some(start + Duration::from_secs(4));
        assert_eq!(t.elapsed(Instant::now() + Duration::from_secs(60)), Some(Duration::from_secs(4)));
        t.finished = None;
        assert_eq!(
            t.elapsed(start + Duration::from_secs(9)),
            Some(Duration::from_secs(9)),
            "a running one counts to now"
        );
    }

    #[test]
    fn history_keeps_finished_transfers_and_their_devices() {
        let mut st = state(UiLang::En);
        let mut done = file("a.jpg", 10, 10);
        done.saved_path = Some(PathBuf::from("/d/a.jpg"));
        let id = st.add_transfer(
            TransferDirection::Receiving,
            "mac".into(),
            vec![done.clone()],
            TransferStatus::Done,
        );
        st.add_transfer(
            TransferDirection::Sending,
            "galaxy".into(),
            vec![file("b", 0, 9)],
            TransferStatus::Running,
        );
        let json = st.history_json();

        let mut back = state(UiLang::En);
        back.contacts.clear();
        back.load_history(&json);
        assert_eq!(back.transfers.len(), 1, "only finished transfers are kept");
        let t = &back.transfers[0];
        assert_eq!(
            (t.direction, t.status, t.peer.as_str()),
            (TransferDirection::Receiving, TransferStatus::Done, "mac")
        );
        // The byte count is saved too (since 0.5.6), so a transfer that stopped shows how far
        // it got; a finished file counts whole either way.
        assert_eq!(t.files, vec![done]);
        assert_eq!(t.moved_bytes(), 10);
        assert_eq!(t.created, st.transfer(id).unwrap().created);
        assert_eq!(back.alias_of("mac"), "Mac");
        assert!(!back.contacts.contains_key("galaxy"), "a device with nothing finished is not kept");
        back.load_history("not json");
        assert_eq!(back.transfers.len(), 1);
    }
}
