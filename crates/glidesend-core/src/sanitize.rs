use std::io;
use std::path::{Path, PathBuf};

fn sanitize_single_segment(segment: &str) -> Option<String> {
    let trimmed_input = segment.trim();
    if trimmed_input.is_empty() || trimmed_input == "." || trimmed_input == ".." {
        return None;
    }
    let cleaned: String = trimmed_input
        .chars()
        .map(|ch| match ch {
            '\0'..='\x1f' | '\x7f' | '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            _ => ch,
        })
        .collect();

    let trimmed = cleaned.trim_end_matches([' ', '.']);
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return None;
    }
    if is_windows_reserved(trimmed) {
        return Some(format!("_{trimmed}"));
    }
    Some(trimmed.to_string())
}

/// `CON`, `NUL`, `COM1`... (with or without an extension) cannot be created on Windows.
fn is_windows_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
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
    let parent = match rel.parent() {
        Some(p) if !p.as_os_str().is_empty() => dest_dir.join(p),
        _ => dest_dir.to_path_buf(),
    };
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

#[cfg(test)]
mod tests {
    use super::*;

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
