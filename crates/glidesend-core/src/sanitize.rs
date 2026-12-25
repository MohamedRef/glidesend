use std::io;
use std::path::{Path, PathBuf};

/// A name another device chose (its alias, its model, a file's name), cleaned for showing
/// before the user decides anything about it:
/// - control characters, bidi overrides and isolates ("Invoice\u{202E}fdp.exe" reads as
///   "Invoiceexe.pdf"), and invisible characters (zero-width space, word joiner, BOM) go;
/// - a run of spaces of any kind becomes one ("Invoice.pdf" and 150 em spaces push ".exe" out
///   of sight);
/// - it is cut to `max_chars`.
///
/// The joiners some scripts and emoji need (U+200C, U+200D) and the plain direction marks stay.
pub fn shown_name(name: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(name.len().min(max_chars * 4));
    let mut space = false;
    let mut count = 0;
    for ch in name.chars() {
        let hidden = ch.is_control()
            || matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200b}' | '\u{2060}' | '\u{feff}');
        if hidden {
            continue;
        }
        if ch.is_whitespace() || ch == '\u{3164}' || ch == '\u{115f}' || ch == '\u{1160}' {
            space = true;
            continue;
        }
        if space && !out.is_empty() {
            out.push(' ');
            count += 1;
        }
        space = false;
        if count >= max_chars {
            break;
        }
        out.push(ch);
        count += 1;
    }
    out
}

/// The longest alias or model shown, in characters.
pub const ALIAS_CHARS: usize = 64;

fn sanitize_single_segment(segment: &str) -> Option<String> {
    let trimmed_input = segment.trim();
    if trimmed_input.is_empty() || trimmed_input == "." || trimmed_input == ".." {
        return None;
    }
    let cleaned: String = trimmed_input
        .chars()
        .map(|ch| match ch {
            '\0'..='\x1f' | '\x7f' | '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            // C1 controls, and the bidi controls that can make "exe.txt" read as "txt.exe".
            '\u{80}'..='\u{9f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => '_',
            // Invisible characters, and spaces other than the plain one, that can pad a name
            // until its real extension is out of sight.
            '\u{200b}' | '\u{2060}' | '\u{feff}' | '\u{3164}' | '\u{115f}' | '\u{1160}' => '_',
            c if c.is_whitespace() && c != ' ' => ' ',
            _ => ch,
        })
        .collect();

    let trimmed = cleaned.trim_end_matches([' ', '.']);
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return None;
    }
    let fitted = fit_name(trimmed);
    if is_windows_reserved(&fitted) {
        return Some(format!("_{fitted}"));
    }
    Some(fitted)
}

/// Longest name kept, in bytes. File systems take 255; this leaves room for " (12)" and for
/// the few bytes a reserved name gains.
const NAME_KEEPS: usize = 200;

/// `name` cut to [`NAME_KEEPS`] bytes, at a whole character, keeping its extension.
fn fit_name(name: &str) -> String {
    if name.len() <= NAME_KEEPS {
        return name.to_string();
    }
    let (stem, ext) = split_stem_and_ext(name);
    let ext = if ext.len() <= 16 { ext } else { "" };
    let mut cut = NAME_KEEPS - ext.len();
    while !stem.is_char_boundary(cut.min(stem.len())) {
        cut -= 1;
    }
    let stem = stem[..cut.min(stem.len())].trim_end_matches([' ', '.']);
    format!("{stem}{ext}")
}

/// `CON`, `NUL`, `COM1`... (with or without an extension) cannot be created on Windows.
/// Device names Windows keeps, with or without an extension: CON, PRN, AUX, NUL, and COM or
/// LPT followed by a digit 0–9 or a superscript ¹ ² ³.
fn is_windows_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end().to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        return true;
    }
    let Some(port) = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT")) else {
        return false;
    };
    let mut rest = port.chars();
    matches!((rest.next(), rest.next()), (Some('0'..='9' | '¹' | '²' | '³'), None))
}

/// Sanitizes a single leaf filename against path traversal (`../`, `\`, control chars)
/// while preserving Unicode (including Arabic RTL filenames), extension case, and leading dots.
pub fn sanitize_file_name(raw: &str) -> String {
    let leaf = raw.rsplit(['/', '\\']).next().unwrap_or("");
    sanitize_single_segment(leaf).unwrap_or_else(|| "received_file.bin".to_string())
}

/// Sanitizes an incoming relative file path (such as `"album/trip/a.jpg"` sent by LocalSend
/// folder transfers), dropping empty, `.` and `..` components while keeping safe subdirectories.
pub fn sanitize_relative_path(raw: &str) -> PathBuf {
    let mut rel = PathBuf::new();
    for part in raw.split(['/', '\\']) {
        if let Some(clean) = sanitize_single_segment(part) {
            rel.push(clean);
        }
    }
    if rel.as_os_str().is_empty() {
        rel.push("received_file.bin");
    }
    rel
}

/// Splits a sanitized filename into `(stem, extension_with_dot)` while preserving leading-dot
/// filenames (e.g. `.bashrc` -> `(".bashrc", "")`, `.archive.tar.gz` -> `(".archive.tar", ".gz")`).
pub fn split_stem_and_ext(safe_name: &str) -> (&str, &str) {
    let search_slice = safe_name.strip_prefix('.').unwrap_or(safe_name);

    if let Some(dot_idx_in_slice) = search_slice.rfind('.') {
        let prefix_offset = safe_name.len() - search_slice.len();
        let actual_dot_idx = prefix_offset + dot_idx_in_slice;
        if actual_dot_idx > prefix_offset {
            return (&safe_name[..actual_dot_idx], &safe_name[actual_dot_idx..]);
        }
    }
    (safe_name, "")
}

/// Resolves a destination path inside `dest_dir` preserving safe relative subfolders, creating
/// parent directories and numbering duplicates as `"name (1).ext"`.
///
/// Returns an error instead of panicking if the result would leave `dest_dir` (it cannot after
/// sanitizing, but a panic here would abort the whole app because release builds use
/// `panic = "abort"`).
pub fn resolve_non_colliding_path(dest_dir: &Path, raw_file_name: &str) -> io::Result<PathBuf> {
    let rel = sanitize_relative_path(raw_file_name);
    // A folder of the transfer whose name a file here has already goes in "name (1)" (or the
    // next free one): every file of that folder resolves to the same one, since the first
    // makes it a folder.
    let mut parent = dest_dir.to_path_buf();
    for part in rel.parent().into_iter().flat_map(Path::components) {
        let name = part.as_os_str().to_string_lossy().into_owned();
        let mut next = parent.join(&name);
        if next.exists() && !next.is_dir() {
            next = (1..=10_000u32)
                .map(|n| parent.join(format!("{name} ({n})")))
                .find(|candidate| !candidate.exists() || candidate.is_dir())
                .ok_or_else(|| io::Error::other("no free folder name"))?;
        }
        parent = next;
    }
    if !parent.starts_with(dest_dir) {
        return Err(escaped());
    }
    std::fs::create_dir_all(&parent)?;

    let safe_leaf = rel.file_name().and_then(|n| n.to_str()).unwrap_or("received_file.bin");
    let initial = parent.join(safe_leaf);
    if !initial.starts_with(dest_dir) {
        return Err(escaped());
    }
    if !initial.exists() {
        return Ok(initial);
    }

    let (stem, ext) = split_stem_and_ext(safe_leaf);
    for counter in 1..=10_000u32 {
        let candidate = parent.join(format!("{stem} ({counter}){ext}"));
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Ok(parent.join(format!("{stem} ({}){ext}", uuid::Uuid::new_v4())))
}

fn escaped() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "path escaped the destination directory")
}

/// `text` with the digits Arabic and Persian keyboards type ("١٢٣", "۱۲۳") as 0 to 9, for a PIN or
/// an address: people read both as the same number.
pub fn latin_digits(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\u{660}'..='\u{669}' => char::from(b'0' + (c as u32 - 0x660) as u8),
            '\u{6F0}'..='\u{6F9}' => char::from(b'0' + (c as u32 - 0x6F0) as u8),
            _ => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_names_are_cut_keeping_the_extension() {
        let arabic = "ملف".repeat(60); // 360 bytes
        let cut = sanitize_file_name(&format!("{arabic}.mp4"));
        assert!(cut.len() <= NAME_KEEPS && cut.ends_with(".mp4"), "{cut}");
        assert!(cut.starts_with("ملفملف"));
        let folder = sanitize_relative_path(&format!("{}/{}.txt", "d".repeat(300), "n".repeat(300)));
        assert!(folder.iter().all(|part| part.len() <= NAME_KEEPS), "{folder:?}");
        assert!(folder.to_string_lossy().ends_with(".txt"));
        assert_eq!(sanitize_file_name("short.txt"), "short.txt");
    }

    #[test]
    fn bidi_controls_cannot_disguise_a_name() {
        assert_eq!(sanitize_file_name("photo\u{202e}gpj.exe"), "photo_gpj.exe");
        assert_eq!(sanitize_file_name("a\u{2067}b\u{85}.txt"), "a_b_.txt");
        // Arabic text and its ordinary marks are kept.
        assert_eq!(sanitize_file_name("صورة\u{200f}.jpg"), "صورة\u{200f}.jpg");
    }

    #[test]
    fn blocks_path_traversal_and_preserves_arabic_and_case() {
        assert_eq!(sanitize_file_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_file_name("..\\..\\Windows\\System32\\cmd.exe"), "cmd.exe");
        assert_eq!(sanitize_file_name(".."), "received_file.bin");
        assert_eq!(sanitize_file_name("فيديو_رحلة_إسكندرية.MP4"), "فيديو_رحلة_إسكندرية.MP4");
        assert_eq!(sanitize_file_name(".bashrc"), ".bashrc");
    }

    #[test]
    fn preserves_nested_folders_safely() {
        assert_eq!(sanitize_relative_path("album/trip/a.jpg"), PathBuf::from("album/trip/a.jpg"));
        assert_eq!(sanitize_relative_path("../../escape.txt"), PathBuf::from("escape.txt"));
        assert_eq!(sanitize_relative_path("../.."), PathBuf::from("received_file.bin"));
    }

    #[test]
    fn preserves_leading_dot_and_extension_case_when_splitting() {
        assert_eq!(split_stem_and_ext(".bashrc"), (".bashrc", ""));
        assert_eq!(split_stem_and_ext("DJI_0042.MP4"), ("DJI_0042", ".MP4"));
        assert_eq!(split_stem_and_ext(".config.json"), (".config", ".json"));
    }

    #[test]
    fn renames_windows_reserved_device_names() {
        assert_eq!(sanitize_file_name("CON"), "_CON");
        assert_eq!(sanitize_file_name("nul.txt"), "_nul.txt");
        assert_eq!(sanitize_file_name("com1.log"), "_com1.log");
        assert_eq!(sanitize_file_name("console.txt"), "console.txt");
        assert_eq!(sanitize_file_name("COM10"), "COM10");
    }

    #[test]
    fn numbers_duplicates_inside_destination() {
        let dir = std::env::temp_dir().join(format!("ss_san_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let first = resolve_non_colliding_path(&dir, "a/b.txt").unwrap();
        std::fs::write(&first, b"x").unwrap();
        let second = resolve_non_colliding_path(&dir, "a/b.txt").unwrap();
        assert_eq!(first, dir.join("a/b.txt"));
        assert_eq!(second, dir.join("a/b (1).txt"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod shown_name_tests {
    use super::shown_name;

    #[test]
    fn a_name_cannot_hide_its_real_extension() {
        assert_eq!(shown_name("Invoice\u{202e}fdp.exe", 200), "Invoicefdp.exe");
        let padded = format!("Invoice.pdf{}.exe", "\u{2003}".repeat(150));
        assert_eq!(shown_name(&padded, 200), "Invoice.pdf .exe");
        assert_eq!(shown_name("Mo\u{200b}m's  phone\n", 64), "Mom's phone");
        assert_eq!(shown_name("صورة العيلة.jpg", 200), "صورة العيلة.jpg");
        assert_eq!(shown_name("👨\u{200d}👩\u{200d}👧 trip.zip", 200), "👨\u{200d}👩\u{200d}👧 trip.zip");
        assert_eq!(shown_name(&"a".repeat(100), 64).chars().count(), 64);
    }

    #[test]
    fn a_folder_whose_name_a_file_has_goes_beside_it() {
        let dest = std::env::temp_dir().join(format!("ss_clash_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::write(dest.join("Trip"), b"a file").unwrap();
        let first = super::resolve_non_colliding_path(&dest, "Trip/Day 1/a.jpg").unwrap();
        assert_eq!(first, dest.join("Trip (1)/Day 1/a.jpg"));
        std::fs::write(&first, b"a").unwrap();
        let second = super::resolve_non_colliding_path(&dest, "Trip/b.jpg").unwrap();
        assert_eq!(second, dest.join("Trip (1)/b.jpg"), "the same folder for the whole transfer");
        assert_eq!(std::fs::read(dest.join("Trip")).unwrap(), b"a file", "the file is untouched");
    }

    #[test]
    fn every_name_windows_keeps_is_renamed() {
        for name in ["COM0.txt", "lpt0", "COM¹.log", "lpt³", "nul.tar.gz", "Com9"] {
            assert!(super::sanitize_file_name(name).starts_with('_'), "{name}");
        }
        for name in ["COM10.txt", "COMPUTER.txt", "LPT", "console.log"] {
            assert!(!super::sanitize_file_name(name).starts_with('_'), "{name}");
        }
        let padded = format!("Invoice.pdf{}.exe", "\u{2003}".repeat(3));
        assert_eq!(super::sanitize_file_name(&padded), "Invoice.pdf   .exe");
        assert_eq!(super::sanitize_file_name("a\u{200b}b.txt"), "a_b.txt");
    }
}
