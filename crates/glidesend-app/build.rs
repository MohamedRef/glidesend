//! Bakes the short release notes into the app, for its "What's new" window.
//!
//! Each release has one note per language under `fastlane/metadata/android/<locale>/changelogs/`,
//! named by its version's number, MAJOR * 10000 + MINOR * 100 + PATCH. F-Droid looks for them under
//! the versionCode of each APK instead, which is that number and a digit for the processor;
//! scripts/release.sh copies them there, and the copies are left out here.
//! The release date comes from the release's heading in CHANGELOG.md ("## 0.5.23 (2026-12-08)").

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../..");
    let notes_dir = |locale: &str| root.join("fastlane/metadata/android").join(locale).join("changelogs");
    let changelog = root.join("CHANGELOG.md");

    for watched in [notes_dir("en-US"), notes_dir("ar"), changelog.clone()] {
        println!("cargo:rerun-if-changed={}", watched.display());
    }

    let english = read_notes(&notes_dir("en-US"));
    let arabic = read_notes(&notes_dir("ar"));
    let dates = release_dates(&changelog);

    let mut codes: Vec<u32> = english.keys().chain(arabic.keys()).copied().collect();
    codes.sort_unstable_by(|a, b| b.cmp(a));
    codes.dedup();

    let mut out = String::from("pub static RELEASE_NOTES: &[ReleaseNote] = &[\n");
    for code in codes {
        let en = english.get(&code).or_else(|| arabic.get(&code)).cloned().unwrap_or_default();
        let ar = arabic.get(&code).cloned().unwrap_or_else(|| en.clone());
        let version = format!("{}.{}.{}", code / 10_000, code / 100 % 100, code % 100);
        let date = dates.get(&version).cloned().unwrap_or_default();
        let _ = writeln!(
            out,
            "    ReleaseNote {{ code: {code}, version: {version:?}, date: {date:?}, en: {en:?}, ar: {ar:?} }},"
        );
    }
    out.push_str("];\n");

    let dest = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR")).join("release_notes.rs");
    std::fs::write(dest, out).expect("write release_notes.rs");
}

/// The notes of one language, by version number. Files not named `<number>.txt` are left out, and so
/// are F-Droid's copies: 109012.txt with the text of 10901.txt is 1.9.1's again, not 10.90.12's.
fn read_notes(dir: &Path) -> BTreeMap<u32, String> {
    let mut notes: BTreeMap<u32, String> = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return notes;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("txt") {
            continue;
        }
        let Some(code) = path.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if let Ok(text) = std::fs::read_to_string(&path) {
            let text = text.trim();
            if !text.is_empty() {
                notes.insert(code, text.to_string());
            }
        }
    }
    let copies: Vec<u32> = notes
        .iter()
        .filter(|(code, text)| notes.get(&(*code / 10)) == Some(*text))
        .map(|(code, _)| *code)
        .collect();
    for copy in copies {
        notes.remove(&copy);
    }
    notes
}

/// "0.5.23" -> "2026-12-08", from CHANGELOG.md's release headings.
fn release_dates(changelog: &Path) -> BTreeMap<String, String> {
    let text = std::fs::read_to_string(changelog).unwrap_or_default();
    text.lines()
        .filter_map(|line| {
            let rest = line.strip_prefix("## ")?;
            let (version, date) = rest.split_once(" (")?;
            let date = date.strip_suffix(')')?;
            Some((version.trim().to_string(), date.trim().to_string()))
        })
        .collect()
}
