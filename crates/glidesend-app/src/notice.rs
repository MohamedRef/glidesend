//! What the Android transfer notification shows, worked out from the app state: who the
//! transfer is with, the file on its way, bytes moved out of the total, speed and folder.
//! The notification itself lives in `TransferForegroundService.kt`; `platform` hands it this.

use std::path::Path;
use std::time::Instant;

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
        || matches!(st.update, Some(crate::update::View::Downloading { .. }))
}

/// Whether the Android service should run: while a transfer needs it, and all the time Receive
/// is on. Android freezes an app in the background within seconds unless a service of its own
/// runs, and a frozen app takes no connections: nothing would arrive, or be announced, until
/// GlideSend is opened again.
pub fn wants_service(st: &AppState) -> bool {
    st.receiving || needs_transfer_service(st)
}

/// What the service's notification does besides showing: its buttons, Receive's off switch while
/// Receive is on and Exit, which turns Receive off and closes GlideSend altogether (an empty label
/// shows no button);
/// and the chat a tap on it opens, when every transfer under way is with one device (empty: the
/// app opens where it was).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoticeActions {
    pub turn_off: String,
    pub exit: String,
    pub chat: String,
}

pub fn notice_actions(st: &AppState) -> NoticeActions {
    let lang = st.lang;
    let mut peers = st.transfers.iter().filter(|t| t.status.is_active()).map(|t| t.peer.as_str());
    let chat = match peers.next() {
        Some(first) if peers.all(|p| p == first) => first.to_string(),
        _ => String::new(),
    };
    NoticeActions {
        chat,
        turn_off: if st.receiving { lang.t("notice.turn_off_receive").to_owned() } else { String::new() },
        exit: lang.t("notice.exit").to_owned(),
    }
}

/// What GlideSend would lose if it started again now. On Android a GlideSend swiped out of
/// Recents goes on without a screen while the service runs, and must start again to show one:
/// `WaitingScreen.kt` shows this until nothing is under way.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Holding {
    pub title: String,
    pub text: String,
    /// A request waiting for its answer, given there with `accept` and `decline`. One that does
    /// not fit can only be declined there: picking what fits needs the app. Without a request,
    /// `close` leaves that screen and `exit` ends GlideSend and the transfer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<u64>,
    pub accept: String,
    pub decline: String,
    pub close: String,
    pub exit: String,
}

pub fn holding(st: &AppState, now: Instant) -> Option<Holding> {
    if !needs_transfer_service(st) {
        return None;
    }
    let lang = st.lang;
    let mut holding = Holding {
        title: "GlideSend".into(),
        text: lang.t("common.wait_for_the_transfer_to_finish").to_owned(),
        request: None,
        accept: String::new(),
        decline: lang.t("common.decline").to_owned(),
        close: lang.t("common.close").to_owned(),
        exit: lang.t("notice.exit").to_owned(),
    };
    let asking = st
        .transfers
        .iter()
        .find(|t| t.direction == TransferDirection::Receiving && t.status == TransferStatus::Asking);
    if let Some(t) = asking {
        let alert = request_alert(&st.alias_of(&t.peer), t, lang);
        holding.request = Some(t.id);
        if matches!(alert.action, AlertAction::Answer(_)) {
            holding.accept = lang.t("common.accept").to_owned();
        }
        (holding.title, holding.text) = (alert.title, alert.body);
    } else if let Some(notice) = compose_detailed(st, now).or_else(|| compose(st, now)) {
        let what = if notice.details.is_empty() { notice.text } else { notice.details };
        holding.title = notice.title;
        holding.text = format!("{what}\n\n{}", holding.text);
    }
    Some(holding)
}

/// The requests of `announced` that nobody waits for any more, answered or not, taken off it:
/// their notifications go.
pub fn requests_over(st: &AppState, announced: &mut Vec<u64>) -> Vec<u64> {
    let (open, over) = std::mem::take(announced)
        .into_iter()
        .partition(|id| st.transfers.iter().any(|t| t.id == *id && t.status == TransferStatus::Asking));
    *announced = open;
    over
}

/// What to say of a batch picked or shared on Android of which `failed` items could not be read,
/// or of a folder of which only the first `cut_at` files were taken (0 for all).
pub fn pick_problem(failed: usize, cut_at: usize, lang: UiLang) -> Option<String> {
    let mut said = Vec::new();
    if cut_at > 0 {
        said.push(lang.format("main.only_the_first_files_of_the_folder", &[("count", cut_at.to_string())]));
    }
    if failed > 0 {
        said.push(lang.t("actions.a_file_could_not_be_read_here").to_owned());
    }
    (!said.is_empty()).then(|| said.join(" "))
}

/// The notification while the service waits for the next transfer.
pub fn ready_notice(lang: UiLang) -> TransferNotice {
    TransferNotice {
        sending: false,
        title: lang.t("notice.glidesend_is_ready_to_receive").to_owned(),
        text: lang.t("notice.receive_is_on").to_owned(),
        details: String::new(),
        permille: NO_BAR,
    }
}

/// The notification for the current state, or None when there is nothing to show, in the
/// style chosen for notifications: it stays in the shade and on the lock screen while files
/// move, so "Private" and "Minimal" hold for it as for the others.
pub fn compose(st: &AppState, now: Instant) -> Option<TransferNotice> {
    if let Some(transfer) = compose_detailed(st, now) {
        return Some(transfer.in_style(st.note_style, st.lang));
    }
    // Keep Android's foreground service alive for an explicit update, even with Receive off.
    let crate::update::View::Downloading { release, got, retry } = st.update.as_ref()? else { return None };
    let total = release.file.as_ref()?.size;
    let percent = crate::update::percent(*got, total);
    let text = if *retry > 0 {
        st.lang.t("updates.reconnecting").to_owned()
    } else {
        st.lang.format("update_dialog.downloading_percent", &[("percent", percent.to_string())])
    };
    Some(TransferNotice {
        sending: false,
        title: format!("GlideSend {}", release.version),
        text,
        details: String::new(),
        permille: (percent * 10) as i32,
    })
}

impl TransferNotice {
    /// Minimal keeps who (the title) and leaves out what: names, texts, folders. Private says
    /// only what GlideSend is doing. The bar stays: it tells nothing about who or what.
    fn in_style(mut self, style: NoteStyle, lang: UiLang) -> Self {
        let doing = if self.permille == NO_BAR {
            lang.t("notice.something_new_open_glidesend_to_see")
        } else if self.sending {
            lang.t("common.sending")
        } else {
            lang.t("common.receiving")
        };
        match style {
            NoteStyle::Detailed | NoteStyle::Compact => return self,
            NoteStyle::Minimal => {}
            NoteStyle::Private => self.title = "GlideSend".into(),
        }
        self.text = doing.to_owned();
        self.details.clear();
        self
    }
}

fn compose_detailed(st: &AppState, now: Instant) -> Option<TransferNotice> {
    let lang = st.lang;
    let tr = |key: &'static str| lang.t(key).to_owned();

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
                title: lang.format("common.message_from_alias", &[("alias", alias.to_string())]),
                text: tr("notice.open_glidesend_to_accept_or_decline"),
                details: String::new(),
                permille: NO_BAR,
            });
        }
        return Some(TransferNotice {
            sending: false,
            title: lang.format(
                "notice.alias_wants_to_send_you_value2",
                &[("alias", alias.to_string()), ("value2", files_in_lang(count, lang))],
            ),
            text: match t.room.filter(|&room| t.total_bytes() > room) {
                // Too big for the free space: the card there offers what fits.
                Some(room) => format!(
                    "{} · {}",
                    format_size(t.total_bytes()),
                    lang.format("notice.only_value_free_here_open_to", &[("value", format_size(room))])
                ),
                None => format!(
                    "{} · {}",
                    format_size(t.total_bytes()),
                    tr("notice.open_glidesend_to_accept_or_decline")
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
            TransferDirection::Sending => lang.format("notice.sending_to_p", &[("p", p.to_string())]),
            TransferDirection::Receiving => lang.format("notice.receiving_from_p", &[("p", p.to_string())]),
        }
    };

    let Some(first) = moving.first().copied() else {
        // Sends waiting for the receiver to accept, or for their turn.
        let t = active.first()?;
        let other = st.alias_of(&t.peer);
        return Some(TransferNotice {
            sending: t.direction == TransferDirection::Sending,
            title: who(t),
            text: lang.format("notice.waiting_for_other_to_accept", &[("other", other.to_string())]),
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
        name.push_str(&lang.format("notice.more_more", &[("more", more.to_string())]));
    }

    let permille = if total > 0 { (moved.saturating_mul(1000) / total) as i32 } else { 0 };
    let percent = permille / 10;
    let rate: Option<f64> = {
        let rates: Vec<f64> = moving.iter().filter_map(|t| t.speed(now)).collect();
        (!rates.is_empty()).then(|| rates.iter().sum())
    };
    let speed = rate.map(|r| format!("\u{2066}{}/s\u{2069}", format_size(r as u64)));
    let left = rate.map(|r| time_left(((total - moved) as f64 / r).ceil() as u64, lang));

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
    let count = lang.format(
        "notice.files_finished_file_count",
        &[("finished", finished.to_string()), ("file_count", file_count.to_string())],
    );

    if moving.len() > 1 {
        // Several transfers at once: one line for each.
        let heading = lang.format("notice.value_transfers_at_once", &[("value", moving.len().to_string())]);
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
        Some(
            lead.save_to
                .as_ref()
                .map(|(picked, _)| picked.dir.clone())
                .unwrap_or_else(|| st.destination_dir.clone()),
        )
    };
    let place = match (folder, sending) {
        (Some(dir), true) => lang.format("notice.from_value", &[("value", ltr(&dir))]),
        (Some(dir), false) => lang.format("notice.saving_to_value", &[("value", ltr(&dir))]),
        (None, _) => String::new(),
    };
    let who = who(lead);
    let text = format!("{who}: {name}");
    let details =
        [who, name, stats, place, count].into_iter().filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");

    Some(TransferNotice { sending, title, text, details, permille })
}

/// "12 s left", "3 min 05 s left", "1 h 04 min left".
fn time_left(secs: u64, lang: UiLang) -> String {
    let (h, m, s) = (secs / 3600, secs % 3600 / 60, secs % 60);
    match (h, m) {
        (0, 0) => lang.format("notice.s_s_left", &[("s", s.to_string())]),
        (0, _) => lang.format("notice.m_min_s_s_left", &[("m", m.to_string()), ("s", format!("{s:02}"))]),
        _ => lang.format("notice.h_h_m_min_left", &[("h", h.to_string()), ("m", format!("{m:02}"))]),
    }
}

/// The action available without opening the chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlertAction {
    Answer(u64),
    Reply,
    OpenOnly,
}

/// A notification for something that came while the app was not in front: a request waiting
/// for an answer, files or a text that arrived, a text put on the clipboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    pub title: String,
    pub body: String,
    /// The device it is about, whose chat a tap on it opens.
    pub peer: String,
    /// The request it announces: the notification goes once that is over.
    pub request: Option<u64>,
    pub action: AlertAction,
}

/// How much a notification tells, chosen in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NoteStyle {
    /// Who, what by name and size, the text itself; it opens up to several lines.
    #[default]
    Detailed,
    /// Who and what in one short line.
    Compact,
    /// Who and what kind, without names or text.
    Minimal,
    /// Only that something came: not who, not what.
    Private,
}

impl NoteStyle {
    pub const ALL: [NoteStyle; 4] =
        [NoteStyle::Detailed, NoteStyle::Compact, NoteStyle::Minimal, NoteStyle::Private];

    pub fn as_str(self) -> &'static str {
        match self {
            NoteStyle::Detailed => "detailed",
            NoteStyle::Compact => "compact",
            NoteStyle::Minimal => "minimal",
            NoteStyle::Private => "private",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|style| style.as_str() == value)
    }
}

/// A notification as it goes out, in the chosen style.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    pub title: String,
    /// Empty for none.
    pub body: String,
    /// The body may open up to several lines.
    pub expand: bool,
}

/// The longest a compact notification's line runs.
const COMPACT_CHARS: usize = 60;

impl Alert {
    pub fn action_for(&self, style: NoteStyle) -> AlertAction {
        match self.action {
            AlertAction::Reply if style == NoteStyle::Private || self.peer.is_empty() => {
                AlertAction::OpenOnly
            }
            action => action,
        }
    }

    /// This alert in `style`.
    pub fn shown(&self, style: NoteStyle, lang: UiLang) -> Shown {
        let title = self.title.clone();
        match style {
            NoteStyle::Detailed => Shown { title, body: self.body.clone(), expand: true },
            NoteStyle::Compact => {
                let line = self.body.lines().next().unwrap_or("").trim_end_matches('…');
                let mut body: String = line.chars().take(COMPACT_CHARS).collect();
                if body.chars().count() < self.body.chars().count() {
                    body.push('…');
                }
                Shown { title, body, expand: false }
            }
            NoteStyle::Minimal => Shown { title, body: String::new(), expand: false },
            NoteStyle::Private => Shown {
                title: "GlideSend".into(),
                body: lang.t("notice.something_new_open_glidesend_to_see").to_owned(),
                expand: false,
            },
        }
    }
}

/// The longest a text's first line runs in a notification.
const PREVIEW_CHARS: usize = 140;

/// The first line of a text with something on it, cut to [`PREVIEW_CHARS`].
pub fn text_preview(text: &str) -> String {
    let line = text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let mut out: String = line.chars().take(PREVIEW_CHARS).collect();
    let cut = line.chars().count() > PREVIEW_CHARS;
    let more_lines = text.trim().lines().count() > 1;
    if cut || more_lines {
        out.push('…');
    }
    out
}

/// What a text transfer says in a notification: its first line, or for a text that came as a
/// file, that it is a long text and its size.
fn text_line(t: &Transfer, lang: UiLang) -> String {
    match t.message_text() {
        Some(text) => text_preview(text),
        None => lang.format("notice.a_long_text_size", &[("size", format_size(t.total_bytes()))]),
    }
}

/// The files of a transfer by name, up to three, then how many more, and their size in all.
fn names_line(t: &Transfer, lang: UiLang) -> String {
    const NAMED: usize = 3;
    let names: Vec<&str> = t.files.iter().take(NAMED).map(|f| f.name.as_str()).collect();
    let mut line = names.join(lang.t("common.list_separator"));
    let rest = t.files.len().saturating_sub(NAMED);
    if rest > 0 {
        line.push_str(&lang.plural("notice.and_more_files", rest as u64, &[]));
    }
    format!("{line} ({})", format_size(t.total_bytes()))
}

/// A device asks to send: who, and what.
pub fn request_alert(alias: &str, t: &Transfer, lang: UiLang) -> Alert {
    let texts = t.is_message() || t.is_long_text();
    let title = match texts {
        true => lang.format("notice.alias_wants_to_send_you_a", &[("alias", alias.to_string())]),
        false => lang.format(
            "notice.alias_wants_to_send_you_value2",
            &[("alias", alias.to_string()), ("value2", files_in_lang(t.files.len(), lang))],
        ),
    };
    let body = if texts { text_line(t, lang) } else { names_line(t, lang) };
    let fits = t.room.is_none_or(|room| t.total_bytes() <= room);
    // A request that does not fit needs the file picker in the app.
    let action = if t.status == TransferStatus::Asking && fits {
        AlertAction::Answer(t.id)
    } else {
        AlertAction::OpenOnly
    };
    Alert { title, body, peer: t.peer.clone(), request: Some(t.id), action }
}

/// Accept was tapped after the sender had given up.
pub fn too_late_alert(alias: &str, t: &Transfer, lang: UiLang) -> Alert {
    Alert {
        body: lang.t("bubble_view.cancelled").to_owned(),
        // That one is over already, and would take this note away with it.
        request: None,
        action: AlertAction::OpenOnly,
        ..request_alert(alias, t, lang)
    }
}

/// A text typed under a notification's Reply did not get there; a tap opens its chat, where
/// Retry is.
pub fn failed_reply_alert(alias: &str, t: &Transfer, lang: UiLang) -> Alert {
    Alert {
        title: alias.to_owned(),
        body: lang.format("actions.not_delivered_detail", &[("detail", text_line(t, lang))]),
        peer: t.peer.clone(),
        request: None,
        action: AlertAction::OpenOnly,
    }
}

/// Files or a text are all here.
pub fn arrival_alert(alias: &str, t: &Transfer, lang: UiLang) -> Alert {
    if t.is_message() || t.is_long_text() {
        return Alert {
            title: lang.format("notice.text_from_alias", &[("alias", alias.to_string())]),
            body: text_line(t, lang),
            peer: t.peer.clone(),
            request: None,
            action: AlertAction::Reply,
        };
    }
    let count = t.files.len();
    Alert {
        title: lang.format(
            "notice.value_from_alias",
            &[("value", files_in_lang(count, lang)), ("alias", alias.to_string())],
        ),
        body: names_line(t, lang),
        peer: t.peer.clone(),
        request: None,
        action: AlertAction::Reply,
    }
}

/// A received text went to the clipboard, or could not.
pub fn copied_alert(alias: &str, t: &Transfer, copied: bool, lang: UiLang) -> Alert {
    let title = if copied {
        lang.format("notice.copied_from_alias", &[("alias", alias.to_string())])
    } else {
        lang.format("notice.couldnt_copy_the_text_from_alias", &[("alias", alias.to_string())])
    };
    Alert { title, body: text_line(t, lang), peer: t.peer.clone(), request: None, action: AlertAction::Reply }
}

/// A path kept left to right inside Arabic text.
fn ltr(path: &Path) -> String {
    format!("\u{2066}{}\u{2069}", path.display())
}

/// "1 file", "3 files", in the words of `lang`.
fn files_in_lang(count: usize, lang: UiLang) -> String {
    lang.plural("common.n_files", count as u64, &[])
}

#[cfg(test)]
mod tests {
    use super::*;
    use glidesend_core::model::PROTOCOL_VERSION;
    use glidesend_core::{PeerDevice, ProtocolType, RegisterDto};
    use std::net::{IpAddr, Ipv4Addr};
    use std::path::PathBuf;
    use std::time::Duration;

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

    #[test]
    fn insufficient_space_needs_the_app_and_only_arrivals_offer_reply() {
        let mut st = state(UiLang::En);
        let id = st.add_transfer(
            TransferDirection::Receiving,
            "mac".into(),
            vec![file("big.bin", 0, 10)],
            TransferStatus::Asking,
        );
        let t = st.transfer_mut(id).unwrap();
        t.room = Some(9);
        for style in NoteStyle::ALL {
            assert_eq!(request_alert("Mac", t, UiLang::En).action_for(style), AlertAction::OpenOnly);
        }
        t.room = Some(10);
        assert_eq!(
            request_alert("Mac", t, UiLang::En).action_for(NoteStyle::Detailed),
            AlertAction::Answer(id)
        );
        t.arrived(Instant::now());
        let mut alert = arrival_alert("Mac", t, UiLang::En);
        assert_eq!(alert.action_for(NoteStyle::Detailed), AlertAction::Reply);
        assert_eq!(alert.action_for(NoteStyle::Private), AlertAction::OpenOnly);
        alert.peer.clear();
        assert_eq!(alert.action_for(NoteStyle::Detailed), AlertAction::OpenOnly);
    }

    /// Accept tapped too late, and a typed reply that did not get there, are both said once.
    #[test]
    fn what_was_done_in_a_notification_and_failed_is_said_in_another() {
        let mut st = state(UiLang::En);
        let request = st.add_transfer(
            TransferDirection::Receiving,
            "mac".into(),
            vec![file("a.jpg", 0, MIB)],
            TransferStatus::Cancelled,
        );
        st.alert_too_late(request);
        let alerts = st.take_alerts();
        assert_eq!(alerts[0].title, "Mac wants to send you 1 file");
        assert_eq!((alerts[0].body.as_str(), alerts[0].action), ("Cancelled", AlertAction::OpenOnly));

        let reply = |text: &str| TransferFile { text: Some(text.into()), ..file("message.txt", 0, 5) };
        let send = |st: &mut AppState, text: &str| {
            let to = TransferDirection::Sending;
            let id = st.add_transfer(to, "galaxy".into(), vec![reply(text)], TransferStatus::Running);
            st.replies.insert(id);
            id
        };
        let (there, lost) = (send(&mut st, "on my way"), send(&mut st, "running late"));
        st.alert_failed_replies();
        assert!(st.take_alerts().is_empty(), "still going");
        st.transfer_mut(there).unwrap().status = TransferStatus::Done;
        st.transfer_mut(lost).unwrap().status = TransferStatus::Failed;
        st.alert_failed_replies();
        assert_eq!(
            st.take_alerts(),
            [Alert {
                title: "Galaxy".into(),
                body: "Not delivered: running late".into(),
                peer: "galaxy".into(),
                request: None,
                action: AlertAction::OpenOnly,
            }]
        );
        st.alert_failed_replies();
        assert!(st.take_alerts().is_empty(), "said once");
    }

    fn file(name: &str, moved: u64, total: u64) -> TransferFile {
        TransferFile {
            origin: None,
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
        assert_eq!(n.text, "جارٍ الإرسال إلى Galaxy: a.bin (+1 أخرى)");
        // 3 GiB at 513 KiB/s: the hours show.
        assert!(n.details.contains("متبقٍ 1 س 42 د"), "{}", n.details);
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
    fn an_update_keeps_android_alive_only_during_transfer_or_reconnect() {
        use crate::update::{Release, ReleaseFile, View};
        let mut st = state(UiLang::En);
        st.receiving = false;
        let release = Release {
            version: "1.2.3".into(),
            notes: String::new(),
            page: String::new(),
            file: Some(ReleaseFile {
                name: "test".into(),
                url: String::new(),
                asset_id: None,
                size: 10,
                sha256: None,
            }),
        };
        for retry in [0, 1] {
            st.update = Some(View::Downloading { release: release.clone(), got: 4, retry });
            assert!(wants_service(&st));
            let notice = compose(&st, Instant::now()).unwrap();
            assert_eq!(notice.permille, 400);
            assert!(notice.text.contains(if retry == 0 { "40%" } else { "Reconnecting" }));
        }
        st.update = Some(View::Paused { release, got: 4, interrupted: false });
        assert!(!wants_service(&st));
        assert!(compose(&st, Instant::now()).is_none());
    }

    #[test]
    fn the_service_runs_while_receive_is_on_or_a_transfer_needs_it() {
        let mut st = state(UiLang::En);
        st.receiving = false;
        assert!(!wants_service(&st));
        // Receive on: up with nothing going on, so the app is not frozen in the background.
        st.receiving = true;
        assert!(wants_service(&st));
        // Receive off: only while a transfer needs it.
        st.receiving = false;
        let id = st.add_transfer(
            TransferDirection::Sending,
            "mac".into(),
            vec![file("a", 0, 1)],
            TransferStatus::Running,
        );
        assert!(wants_service(&st));
        st.transfer_mut(id).unwrap().status = TransferStatus::Done;
        assert!(!wants_service(&st));
    }

    #[test]
    fn time_left_reads_naturally() {
        assert_eq!(time_left(9, UiLang::En), "9 s left");
        assert_eq!(time_left(185, UiLang::En), "3 min 05 s left");
        assert_eq!(time_left(3840, UiLang::En), "1 h 04 min left");
        assert_eq!(time_left(185, UiLang::Ar), "متبقٍ 3 د 05 ث");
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
    fn history_keeps_transfers_and_their_devices() {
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
        assert_eq!(back.transfers.len(), 2);
        let cut = &back.transfers[1];
        assert_eq!(
            (cut.direction, cut.status, cut.peer.as_str()),
            (TransferDirection::Sending, TransferStatus::Failed, "galaxy"),
            "one still on its way is kept as not delivered"
        );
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
        assert!(back.contacts.contains_key("galaxy"), "its device is kept with it");
        back.load_history("not json");
        assert_eq!(back.transfers.len(), 2);
    }

    #[test]
    fn a_text_preview_is_its_first_line_cut_short() {
        assert_eq!(text_preview("\n  hello there \n"), "hello there");
        assert_eq!(text_preview("first\nsecond"), "first…");
        let long = "x".repeat(PREVIEW_CHARS + 5);
        assert_eq!(text_preview(&long).chars().count(), PREVIEW_CHARS + 1);
        assert!(text_preview(&long).ends_with('…'));
        assert_eq!(text_preview("مرحبا"), "مرحبا");
    }

    #[test]
    fn what_arrives_is_announced_once_with_who_and_what() {
        let text = |body: &str| TransferFile { text: Some(body.into()), ..file("message.txt", 0, 5) };
        let mut st = state(UiLang::En);
        let asking = |st: &mut AppState, peer: &str, files: Vec<TransferFile>| {
            let id =
                st.add_transfer(TransferDirection::Receiving, peer.into(), files, TransferStatus::Asking);
            st.transfer_mut(id).unwrap().answer = Some(tokio::sync::oneshot::channel().0);
            id
        };

        // A request for files names them and their size; past three, how many more.
        let files: Vec<TransferFile> =
            ["a.jpg", "b.jpg", "c.jpg", "d.jpg", "e.jpg"].iter().map(|n| file(n, 0, MIB)).collect();
        let request = asking(&mut st, "mac", files);
        st.alert_request(request);
        let alerts = st.take_alerts();
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0].title, "Mac wants to send you 5 files");
        assert_eq!(alerts[0].body, format!("a.jpg, b.jpg, c.jpg and 2 more ({})", format_size(5 * MIB)));

        // A text from a device whose texts are copied is taken without asking: no request
        // notification, no arrival one while it waits for the clipboard, then "Copied from".
        assert!(st.toggle_auto_copy("galaxy"));
        let copied = asking(&mut st, "galaxy", vec![text("Meet at 6\nBring the charger")]);
        st.transfer_mut(copied).unwrap().proven = true;
        st.alert_request(copied);
        assert!(st.take_alerts().is_empty());
        // Its fingerprint claimed by a device that did not prove it: asked about, as any request.
        let claimed = asking(&mut st, "galaxy", vec![text("Pay here")]);
        st.alert_request(claimed);
        assert_eq!(st.take_alerts().len(), 1);
        st.transfer_mut(copied).unwrap().arrived(Instant::now());
        st.note_text_arrived(copied);
        st.alert_arrival(copied);
        assert!(st.take_alerts().is_empty());
        assert_eq!(st.take_clip_jobs().len(), 1);
        st.clip_done(copied, true);
        assert_eq!(
            st.take_alerts(),
            [Alert {
                title: "Copied from Galaxy".into(),
                body: "Meet at 6…".into(),
                peer: "galaxy".into(),
                request: None,
                action: AlertAction::Reply,
            }]
        );

        // A text from any other device asks, then arrives as a text.
        let plain = asking(&mut st, "mac", vec![text("hello")]);
        st.alert_request(plain);
        st.transfer_mut(plain).unwrap().arrived(Instant::now());
        st.alert_arrival(plain);
        assert_eq!(
            st.take_alerts(),
            [
                Alert {
                    title: "Mac wants to send you a text".into(),
                    body: "hello".into(),
                    peer: "mac".into(),
                    request: Some(plain),
                    // Answered from the notification too.
                    action: AlertAction::Answer(plain),
                },
                Alert {
                    title: "Text from Mac".into(),
                    body: "hello".into(),
                    peer: "mac".into(),
                    request: None,
                    action: AlertAction::Reply
                },
            ]
        );

        // Received files, in Arabic.
        st.lang = UiLang::Ar;
        let done = st.add_transfer(
            TransferDirection::Receiving,
            "mac".into(),
            vec![file("a.apk", MIB, MIB), file("b.apk", MIB, MIB)],
            TransferStatus::Done,
        );
        st.alert_arrival(done);
        let alerts = st.take_alerts();
        assert_eq!(alerts[0].title, "ملفان من \u{2068}Mac\u{2069}");
        assert_eq!(alerts[0].body, format!("a.apk، b.apk ({})", format_size(2 * MIB)));

        // A text too long for its request, which came as a file.
        st.lang = UiLang::En;
        let long = st.add_transfer(
            TransferDirection::Receiving,
            "mac".into(),
            vec![file(crate::state::LONG_TEXT_NAME, 2 * MIB, 2 * MIB)],
            TransferStatus::Done,
        );
        st.alert_arrival(long);
        assert_eq!(st.take_alerts()[0].body, format!("A long text, {}", format_size(2 * MIB)));

        // Sent transfers are not news; with notifications off nothing waits.
        let sent = st.add_transfer(
            TransferDirection::Sending,
            "mac".into(),
            vec![file("x", 1, 1)],
            TransferStatus::Done,
        );
        st.alert_arrival(sent);
        st.notifications = false;
        st.alert_arrival(done);
        st.alert_request(request);
        assert!(st.take_alerts().is_empty());
    }

    #[test]
    fn each_notification_style_tells_as_much_as_it_says() {
        let alert = Alert {
            title: "Text from Mac".into(),
            body: "The meeting moved to Thursday at six, room 4, bring the printed slides and the charger…"
                .into(),
            peer: "mac".into(),
            request: None,
            action: AlertAction::Reply,
        };
        let shown = |style| alert.shown(style, UiLang::En);

        assert_eq!(
            shown(NoteStyle::Detailed),
            Shown { title: alert.title.clone(), body: alert.body.clone(), expand: true }
        );
        // One short line, still marked as cut.
        let compact = shown(NoteStyle::Compact);
        assert_eq!(compact.title, "Text from Mac");
        assert_eq!(compact.body, "The meeting moved to Thursday at six, room 4, bring the prin…");
        assert!(!compact.expand);
        // A short body stays whole, without a mark.
        let short = Alert { body: "hello".into(), ..alert.clone() };
        assert_eq!(short.shown(NoteStyle::Compact, UiLang::En).body, "hello");
        // Who and what, nothing of the text.
        assert_eq!(
            shown(NoteStyle::Minimal),
            Shown { title: "Text from Mac".into(), body: String::new(), expand: false }
        );
        // Neither who nor what.
        let private = shown(NoteStyle::Private);
        assert_eq!(private.title, "GlideSend");
        assert!(!private.body.contains("Mac") && !private.body.contains("meeting"));
        assert!(!alert.shown(NoteStyle::Private, UiLang::Ar).body.contains("Mac"));

        for style in NoteStyle::ALL {
            assert_eq!(NoteStyle::parse(style.as_str()), Some(style));
        }
        assert_eq!(NoteStyle::parse("loud"), None);
    }

    /// Every way a request ends takes its notification back; an open one stays announced.
    #[test]
    fn a_request_that_is_over_leaves_the_notifications() {
        let mut st = state(UiLang::En);
        let mut ask = || {
            st.add_transfer(
                TransferDirection::Receiving,
                "mac".into(),
                vec![file("a", 0, 1)],
                TransferStatus::Asking,
            )
        };
        let (accepted, cancelled, open) = (ask(), ask(), ask());
        let mut announced = vec![accepted, cancelled, open, 999];
        for (id, status) in [(accepted, TransferStatus::Running), (cancelled, TransferStatus::Cancelled)] {
            st.transfer_mut(id).unwrap().status = status;
        }
        assert_eq!(requests_over(&st, &mut announced), [accepted, cancelled, 999]);
        assert_eq!(announced, [open]);
        assert!(requests_over(&st, &mut announced).is_empty());
    }

    /// Opened again without its old screen (Android), GlideSend starts afresh only once nothing
    /// is under way.
    #[test]
    fn a_new_start_waits_for_transfers_and_requests() {
        let mut st = state(UiLang::En);
        let now = Instant::now();
        st.receiving = true;
        assert_eq!(holding(&st, now), None, "ready to receive, nothing under way");

        let asked = st.add_transfer(
            TransferDirection::Receiving,
            "mac".into(),
            vec![file("a.bin", 0, MIB)],
            TransferStatus::Asking,
        );
        let held = holding(&st, now).unwrap();
        assert_eq!(
            (held.request, held.accept.as_str(), held.decline.as_str()),
            (Some(asked), "Accept", "Decline")
        );
        assert!(held.title.starts_with("Mac wants to send you"), "{}", held.title);
        assert!(serde_json::to_string(&held).unwrap().contains(&format!("\"request\":{asked}")));
        // One that does not fit is not taken from there.
        st.transfer_mut(asked).unwrap().room = Some(1);
        assert_eq!(holding(&st, now).unwrap().accept, "");

        st.transfer_mut(asked).unwrap().status = TransferStatus::Running;
        let held = holding(&st, now).unwrap();
        assert_eq!(held.request, None);
        assert!(held.text.contains("a.bin") && held.text.ends_with("Wait for the transfer to finish"));
        assert!(!serde_json::to_string(&held).unwrap().contains("request"));

        st.transfer_mut(asked).unwrap().status = TransferStatus::Done;
        assert_eq!(holding(&st, now), None);
    }

    #[test]
    fn items_that_could_not_be_read_are_not_left_out_silently() {
        assert_eq!(pick_problem(0, 0, UiLang::En), None);
        assert!(pick_problem(2, 0, UiLang::En).unwrap().starts_with("A file could not be read"));
        let cut = pick_problem(0, 10_000, UiLang::En).unwrap();
        assert!(cut.contains("first 10000 files"), "{cut}");
        assert!(pick_problem(1, 10_000, UiLang::En).unwrap().starts_with(&cut));
    }

    #[test]
    fn the_notification_offers_turning_receive_off_only_while_it_is_on() {
        let mut st = state(UiLang::En);
        st.receiving = true;
        let on = notice_actions(&st);
        assert_eq!(on.turn_off, "Turn off Receive");
        assert_eq!(on.exit, "Exit");
        st.receiving = false;
        let off = notice_actions(&st);
        assert!(off.turn_off.is_empty(), "no off switch for a Receive that is off");
        assert_eq!(off.exit, "Exit");
    }

    #[test]
    fn a_tap_on_the_notification_opens_the_chat_its_transfers_are_with() {
        let mut st = state(UiLang::En);
        let now = Instant::now();
        assert_eq!(notice_actions(&st).chat, "", "nothing under way: the app opens where it was");
        running(&mut st, TransferDirection::Receiving, "mac", vec![file("a", 1, 2)], now, 1);
        running(&mut st, TransferDirection::Sending, "mac", vec![file("b", 1, 2)], now, 1);
        assert_eq!(notice_actions(&st).chat, "mac");
        running(&mut st, TransferDirection::Receiving, "galaxy", vec![file("c", 1, 2)], now, 1);
        assert_eq!(notice_actions(&st).chat, "", "two devices: no one chat to open");
    }

    #[test]
    fn a_message_about_a_chat_opens_it_and_a_later_message_does_not() {
        let mut st = state(UiLang::En);
        st.say_about("mac", "2 files from Mac".into());
        assert_eq!(st.status_chat_now(), Some("mac"));
        st.status_banner = Some("Copied.".into());
        assert_eq!(st.status_chat_now(), None, "a later message is not about that chat");
        st.status_banner = None;
        assert_eq!(st.status_chat_now(), None);
    }

    #[test]
    fn the_notification_that_stays_keeps_to_the_chosen_style() {
        let mut st = state(UiLang::En);
        let now = Instant::now();
        let files = vec![file("Passport scan.pdf", MIB, 4 * MIB)];
        running(&mut st, TransferDirection::Receiving, "mac", files, now, 2);
        let detailed = compose(&st, now).unwrap();
        assert!(format!("{} {}", detailed.text, detailed.details).contains("Passport"));

        st.note_style = NoteStyle::Minimal;
        let minimal = compose(&st, now).unwrap();
        assert_eq!(minimal.title, detailed.title);
        assert_eq!((minimal.text.as_str(), minimal.details.as_str()), ("Receiving", ""));
        assert_eq!(minimal.permille, detailed.permille);

        st.note_style = NoteStyle::Private;
        let private = compose(&st, now).unwrap();
        assert_eq!((private.title.as_str(), private.text.as_str()), ("GlideSend", "Receiving"));
        assert!(!format!("{private:?}").contains("Passport") && !format!("{private:?}").contains("Mac"));
    }
}
