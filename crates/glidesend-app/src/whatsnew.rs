//! "What's new": the short notes of each release, baked in by `build.rs`, and when to show them.
//!
//! The first start after an update shows the notes of every release since the version that ran
//! before on this device, newest first (several, when updates were skipped). Settings shows all
//! of them at any time.

use std::path::Path;

use crate::platform::{load_pref, save_pref};
use crate::state::UiLang;

/// One release's note, in English and Arabic, from `fastlane/metadata/android/*/changelogs/`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReleaseNote {
    /// MAJOR * 10000 + MINOR * 100 + PATCH. Android's versionCode adds a digit for the processor.
    pub code: u32,
    pub version: &'static str,
    /// "2026-12-08", or empty when CHANGELOG.md has no heading for it.
    pub date: &'static str,
    pub en: &'static str,
    pub ar: &'static str,
}

include!(concat!(env!("OUT_DIR"), "/release_notes.rs"));

impl ReleaseNote {
    /// Its changes, one a line, without the bullet each line starts with.
    pub fn changes(&self, lang: UiLang) -> Vec<&'static str> {
        let text = match lang {
            UiLang::Ar => self.ar,
            _ => lang.t(self.en),
        };
        text.lines()
            .map(|line| line.trim().trim_start_matches(['•', '-', '*']).trim())
            .filter(|line| !line.is_empty())
            .collect()
    }

    /// Its date as (year, month, day).
    pub fn ymd(&self) -> Option<(i32, i32, i32)> {
        let mut parts = self.date.splitn(3, '-').map(|p| p.parse::<i32>().ok());
        Some((parts.next()??, parts.next()??, parts.next()??))
    }
}

/// The version this build is.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// The setting that holds the last version whose notes were seen here (or that had none to show).
const SEEN_KEY: &str = "seen_version";

/// "0.5.23" -> 523, as the release script numbers versions.
pub fn version_code(version: &str) -> Option<u32> {
    let mut parts = version.trim().split('.').map(|p| p.parse::<u32>().ok());
    let (major, minor, patch) = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() || minor > 99 || patch > 99 {
        return None;
    }
    Some(major * 10_000 + minor * 100 + patch)
}

fn version_name(code: u32) -> String {
    format!("{}.{}.{}", code / 10_000, code / 100 % 100, code % 100)
}

/// What the "What's new" window shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhatsNew {
    /// The version that ran before, when known: the window then reads "0.5.21 → 0.5.23".
    pub from: Option<String>,
    pub to: String,
    /// Newest first.
    pub notes: Vec<ReleaseNote>,
    /// Shown by itself after an update (closing it marks the notes seen), not opened from Settings.
    pub after_update: bool,
}

/// The notes of the releases after `after` up to `upto`, newest first.
fn notes_between(notes: &[ReleaseNote], after: u32, upto: u32) -> Vec<ReleaseNote> {
    notes.iter().filter(|n| n.code > after && n.code <= upto).copied().collect()
}

/// Whether to show anything at start, from the version seen last (`seen`), whether this device
/// has run GlideSend before (an install from before the seen version was kept), and this one.
fn after_update(notes: &[ReleaseNote], seen: Option<u32>, ran_before: bool, now: u32) -> Option<WhatsNew> {
    let (from, after) = match seen {
        Some(prev) if prev < now => (Some(version_name(prev)), prev),
        // The same version, or an older one put back: nothing new.
        Some(_) => return None,
        // An update from a version that kept no note of itself: this release's note alone.
        None if ran_before => (None, now.saturating_sub(1)),
        // A new install: everything is new, and nothing needs telling.
        None => return None,
    };
    let shown = notes_between(notes, after, now);
    (!shown.is_empty()).then(|| WhatsNew { from, to: version_name(now), notes: shown, after_update: true })
}

/// Decides at start whether to show what is new. Call it before this run writes anything to
/// `config_dir`: an install from before 0.5.23 is told apart from a new one by its saved key.
/// When there is nothing to show, this version counts as seen at once.
pub fn at_start(config_dir: &Path) -> Option<WhatsNew> {
    let now = version_code(APP_VERSION)?;
    let seen = load_pref(config_dir, SEEN_KEY).and_then(|v| version_code(&v));
    let ran_before = config_dir.join("cert.der").exists();
    let shown = after_update(RELEASE_NOTES, seen, ran_before, now);
    if shown.is_none() && seen.is_none_or(|s| s < now) {
        mark_seen(config_dir);
    }
    shown
}

/// The notes of this version have been seen here.
pub fn mark_seen(config_dir: &Path) {
    save_pref(config_dir, SEEN_KEY, APP_VERSION);
}

/// Every release's note up to this one, for Settings.
pub fn history() -> WhatsNew {
    let now = version_code(APP_VERSION).unwrap_or(u32::MAX);
    WhatsNew {
        from: None,
        to: APP_VERSION.to_string(),
        notes: notes_between(RELEASE_NOTES, 0, now),
        after_update: false,
    }
}

/// Where GlideSend's code and releases are.
pub const REPO: &str = "https://github.com/MohamedRef/glidesend";

/// Versions before 1.0.0 that have a tag (and a release page) on GitHub; from 1.0.0 on, each has.
const OLD_TAGS: [u32; 8] = [555, 549, 542, 536, 533, 529, 525, 521];

fn tagged(code: u32) -> bool {
    code >= 10_000 || OLD_TAGS.contains(&code)
}

/// A release's pages on GitHub: its release page, its code, and what changed in the code since
/// the tagged release before it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseLinks {
    pub release: String,
    pub source: String,
    pub changes: Option<String>,
}

/// The links of `note`, when it has a tag; `notes` are all the releases, newest first.
pub fn links(note: &ReleaseNote, notes: &[ReleaseNote]) -> Option<ReleaseLinks> {
    if !tagged(note.code) {
        return None;
    }
    let tag = format!("v{}", version_name(note.code));
    let before = notes.iter().filter(|n| n.code < note.code && tagged(n.code)).map(|n| n.code).max();
    Some(ReleaseLinks {
        release: format!("{REPO}/releases/tag/{tag}"),
        source: format!("{REPO}/tree/{tag}"),
        changes: before.map(|b| format!("{REPO}/compare/v{}...{tag}", version_name(b))),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(code: u32) -> ReleaseNote {
        ReleaseNote { code, version: "", date: "2026-12-08", en: "• One\n• Two", ar: "• واحد" }
    }

    fn notes() -> Vec<ReleaseNote> {
        [523, 522, 521, 520, 518].into_iter().map(note).collect()
    }

    fn codes(shown: &WhatsNew) -> Vec<u32> {
        shown.notes.iter().map(|n| n.code).collect()
    }

    #[test]
    fn versions_number_as_the_release_script_numbers_them() {
        assert_eq!(version_code("0.5.23"), Some(523));
        assert_eq!(version_code("1.0.0"), Some(10_000));
        assert_eq!(version_code("2.13.7"), Some(21_307));
        assert_eq!(version_code("0.5"), None);
        assert_eq!(version_code("0.5.100"), None);
        assert_eq!(version_code("0.5.2.1"), None);
        assert_eq!(version_name(10_203), "1.2.3");
    }

    #[test]
    fn an_update_shows_every_release_since_the_version_that_ran_before() {
        let shown = after_update(&notes(), Some(520), true, 523).expect("shown");
        assert_eq!(codes(&shown), vec![523, 522, 521]);
        assert_eq!(shown.from.as_deref(), Some("0.5.20"));
        assert_eq!(shown.to, "0.5.23");
        assert!(shown.after_update);
        // Releases without a note are passed over.
        let shown = after_update(&notes(), Some(517), true, 520).expect("shown");
        assert_eq!(codes(&shown), vec![520, 518]);
    }

    #[test]
    fn the_same_version_a_new_install_or_an_older_version_show_nothing() {
        assert_eq!(after_update(&notes(), Some(523), true, 523), None);
        assert_eq!(after_update(&notes(), Some(523), true, 522), None);
        assert_eq!(after_update(&notes(), None, false, 523), None);
        // An update to a release with no note of its own.
        assert_eq!(after_update(&notes(), Some(518), true, 519), None);
    }

    #[test]
    fn an_install_from_before_notes_were_kept_gets_this_release_alone() {
        let shown = after_update(&notes(), None, true, 523).expect("shown");
        assert_eq!(codes(&shown), vec![523]);
        assert_eq!(shown.from, None);
    }

    #[test]
    fn a_note_lists_its_changes_without_their_bullets() {
        let n = note(523);
        assert_eq!(n.changes(UiLang::En), vec!["One", "Two"]);
        assert_eq!(n.changes(UiLang::Ar), vec!["واحد"]);
        assert_eq!(n.ymd(), Some((2026, 12, 8)));
    }

    #[test]
    fn the_baked_in_notes_cover_this_version_in_both_languages_newest_first() {
        let now = version_code(APP_VERSION).expect("version");
        // The next release's note is written before the release script moves the version on.
        assert!(RELEASE_NOTES.iter().any(|n| n.code == now), "no note for {APP_VERSION}");
        assert!(RELEASE_NOTES.windows(2).all(|w| w[0].code > w[1].code));
        // F-Droid's copies of a note, one for each processor, are not releases of their own.
        assert!(RELEASE_NOTES.iter().all(|n| n.code / 10 != now), "a copy for F-Droid is listed");
        for n in RELEASE_NOTES {
            assert!(!n.changes(UiLang::En).is_empty() && !n.changes(UiLang::Ar).is_empty(), "{}", n.version);
            assert!(n.ymd().is_some(), "no date in CHANGELOG.md for {}", n.version);
            for text in [n.en, n.ar] {
                assert!(text.chars().count() <= 500, "{} runs past F-Droid's 500 characters", n.version);
                assert!(!text.to_lowercase().contains("localsend"), "{} names another app", n.version);
            }
        }
    }

    #[test]
    fn at_start_remembers_what_was_seen() {
        let dir = std::env::temp_dir().join(format!("glidesend-whatsnew-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        // A new install: nothing shown, and this version is noted.
        assert_eq!(at_start(&dir), None);
        assert_eq!(load_pref(&dir, SEEN_KEY).as_deref(), Some(APP_VERSION));
        assert_eq!(at_start(&dir), None);
        // An install from before this was kept (its key is there): this release is shown until
        // it is marked seen.
        std::fs::remove_file(dir.join(format!("pref-{SEEN_KEY}.txt"))).expect("rm");
        std::fs::write(dir.join("cert.der"), b"x").expect("cert");
        let shown = at_start(&dir).expect("shown");
        assert_eq!(shown.notes.first().map(|n| n.version), Some(APP_VERSION));
        assert!(at_start(&dir).is_some());
        mark_seen(&dir);
        assert_eq!(at_start(&dir), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn links_name_the_tag_and_the_tagged_release_before() {
        let all: Vec<ReleaseNote> = [10301, 10300, 556, 555, 554].into_iter().map(note).collect();
        let newest = links(&all[0], &all).unwrap();
        assert_eq!(newest.release, format!("{REPO}/releases/tag/v1.3.1"));
        assert_eq!(newest.source, format!("{REPO}/tree/v1.3.1"));
        assert_eq!(newest.changes.as_deref(), Some(&*format!("{REPO}/compare/v1.3.0...v1.3.1")));
        // 0.5.56 has no tag; 1.3.0 compares with 0.5.55, the tagged one before it.
        assert!(links(&all[2], &all).is_none());
        assert_eq!(
            links(&all[1], &all).unwrap().changes.as_deref(),
            Some(&*format!("{REPO}/compare/v0.5.55...v1.3.0"))
        );
        assert_eq!(links(&all[3], &all).unwrap().changes, None);
    }
}
