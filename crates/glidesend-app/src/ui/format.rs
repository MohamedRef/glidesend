//! Words and numbers as people read them: sizes, speeds, times and days.

use super::*;

/// Said on a request from a device that claimed a favorite's fingerprint without proving it.
/// The first of `files` that runs as a program or installs one, by its extension.
pub(super) fn first_program(files: &[TransferFile]) -> Option<String> {
    files.iter().find(|f| runs_as_program(&f.name)).map(|f| f.name.clone())
}

/// Whether a file of this name runs as a program, a script or an installer when opened on
/// some system GlideSend runs on.
pub(super) fn runs_as_program(name: &str) -> bool {
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "exe"
            | "msi"
            | "msix"
            | "appx"
            | "bat"
            | "cmd"
            | "com"
            | "scr"
            | "pif"
            | "cpl"
            | "msc"
            | "hta"
            | "vbs"
            | "vbe"
            | "js"
            | "jse"
            | "wsf"
            | "wsh"
            | "ps1"
            | "psm1"
            | "lnk"
            | "reg"
            | "inf"
            | "jar"
            | "apk"
            | "xapk"
            | "apks"
            | "aab"
            | "pkg"
            | "mpkg"
            | "app"
            | "command"
            | "tool"
            | "scpt"
            | "workflow"
            | "terminal"
            | "sh"
            | "run"
            | "bin"
            | "appimage"
            | "deb"
            | "rpm"
    )
}

pub(super) fn program_text(name: &str, lang: UiLang) -> String {
    let name = first_chars(name, 60);
    lang.format("program_text.has_a_program_name_open_it", &[("name", name.to_string())])
}

pub(super) fn unverified_text(alias: &str, lang: UiLang) -> String {
    lang.format("unverified_text.not_verified_this_device_did_not", &[("alias", alias.to_string())])
}

pub(super) fn device_icon(device_type: Option<DeviceType>) -> Ic {
    match device_type {
        Some(DeviceType::Mobile) => Ic::Mobile,
        Some(DeviceType::Web) => Ic::Web,
        Some(DeviceType::Headless) => Ic::Terminal,
        Some(DeviceType::Server) => Ic::Server,
        Some(DeviceType::Desktop) | None => Ic::Desktop,
    }
}

/// What a waiting item shows when pointed at: a file's name, or the start of a message.
pub(super) fn thumb_title(item: &QueuedFile) -> String {
    match item.to_dto().preview {
        Some(text) => {
            let mut short: String = text.chars().take(80).collect();
            if text.chars().count() > 80 {
                short.push('…');
            }
            short
        }
        None => item.source.display_name().to_string(),
    }
}

pub(super) fn icon_for_name(name: &str) -> Ic {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "heic" | "heif" | "webp" | "bmp" | "tif" | "tiff" | "dng"
        | "raw" | "svg" | "avif" => Ic::Image,
        "mp4" | "mov" | "m4v" | "avi" | "mkv" | "webm" | "3gp" | "wmv" => Ic::Video,
        "mp3" | "m4a" | "aac" | "wav" | "flac" | "ogg" | "opus" | "amr" => Ic::Audio,
        "apk" | "apks" | "xapk" => Ic::Apk,
        "txt" | "md" => Ic::Text,
        _ => Ic::File,
    }
}

/// A size such as "150.3 MB", wrapped in Unicode left-to-right isolates (U+2066 … U+2069) so
/// Arabic text around it does not flip it to "MB 150.3".
pub(crate) fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    let plain = if b >= KB * KB * KB {
        format!("{:.2} GB", b / (KB * KB * KB))
    } else if b >= KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    };
    format!("\u{2066}{plain}\u{2069}")
}

pub(super) fn speed_text(bytes_per_sec: u64) -> String {
    format!("\u{2066}{}/s\u{2069}", format_size(bytes_per_sec))
}

/// The local date and time of `secs` (seconds since 1970): year, day of the year, day of the
/// month, month, hour, minute.
#[cfg(unix)]
pub(crate) fn local_time(secs: u64) -> Option<(i32, i32, i32, i32, i32, i32)> {
    let t: libc::time_t = secs.try_into().ok()?;
    // SAFETY: `tm` is plain data that `localtime_r` fills in; nothing else is shared.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let filled = unsafe { libc::localtime_r(&t, &mut tm) };
    (!filled.is_null()).then_some((tm.tm_year, tm.tm_yday, tm.tm_mday, tm.tm_mon + 1, tm.tm_hour, tm.tm_min))
}

/// Without the C library: the local clock from the system's time zone (see [`local_offset`]).
#[cfg(not(unix))]
pub(crate) fn local_time(secs: u64) -> Option<(i32, i32, i32, i32, i32, i32)> {
    let day = local_day(secs)?;
    let in_day = (i64::try_from(secs).ok()? + local_offset(secs)).rem_euclid(86_400);
    let yday = i32::try_from(day.number - days_from_civil(day.year, 1, 1)).ok()?;
    Some((day.year - 1900, yday, day.mday, day.month, (in_day / 3600) as i32, (in_day % 3600 / 60) as i32))
}

/// Seconds the local clock is ahead of UTC at `secs`, summer time included: Windows says it
/// for that date (SystemTimeToTzSpecificLocalTime).
#[cfg(windows)]
pub(super) fn local_offset(secs: u64) -> i64 {
    #[repr(C)]
    #[derive(Default)]
    struct SystemTime {
        year: u16,
        month: u16,
        wday: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        ms: u16,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SystemTimeToTzSpecificLocalTime(
            tz: *const std::ffi::c_void,
            utc: *const SystemTime,
            local: *mut SystemTime,
        ) -> i32;
    }
    let Ok(utc_secs) = i64::try_from(secs) else {
        return 0;
    };
    let Some(day) = civil_day(utc_secs.div_euclid(86_400)) else {
        return 0;
    };
    let in_day = utc_secs.rem_euclid(86_400);
    let utc = SystemTime {
        year: day.year as u16,
        month: day.month as u16,
        wday: day.wday as u16,
        day: day.mday as u16,
        hour: (in_day / 3600) as u16,
        minute: (in_day % 3600 / 60) as u16,
        second: (in_day % 60) as u16,
        ms: 0,
    };
    let mut local = SystemTime::default();
    // SAFETY: both are valid SYSTEMTIMEs; a null zone means the system's current one.
    if unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) } == 0 {
        return 0;
    }
    let local_secs = days_from_civil(i32::from(local.year), i32::from(local.month), i32::from(local.day))
        * 86_400
        + i64::from(local.hour) * 3600
        + i64::from(local.minute) * 60
        + i64::from(local.second);
    local_secs - utc_secs
}

#[cfg(not(any(unix, windows)))]
pub(super) fn local_offset(_secs: u64) -> i64 {
    0
}

/// When a message was sent: "14:05" today, "Yesterday 22:10", else "3/12 09:41".
pub(super) fn clock(created: u64, lang: UiLang) -> String {
    let (Some(t), Some(now)) = (local_time(created), local_time(crate::state::unix_now())) else {
        return String::new();
    };
    let hm = format!("{:02}:{:02}", t.4, t.5);
    if (t.0, t.1) == (now.0, now.1) {
        hm
    } else if t.0 == now.0 && now.1 - t.1 == 1 {
        format!("{} {hm}", tr(lang, "common.yesterday"))
    } else if t.2 > 0 {
        format!("{}/{} {hm}", t.2, t.3)
    } else {
        hm
    }
}

/// The hour and minute of `created` ("14:05"), for a chat line under its day's divider.
pub(super) fn hour_minute(created: u64) -> String {
    local_time(created).map(|t| format!("{:02}:{:02}", t.4, t.5)).unwrap_or_default()
}

/// How long ago something was: "just now", "5 minutes ago", "2 hours ago", then its day.
pub(super) fn ago(then: u64, now: u64, lang: UiLang) -> String {
    match now.saturating_sub(then) / 60 {
        0 => tr(lang, "updates.just_now").to_string(),
        minutes @ 1..=59 => lang.plural("updates.n_minutes_ago", minutes, &[]),
        minutes @ 60..=1439 => lang.plural("updates.n_hours_ago", minutes / 60, &[]),
        _ => match (local_day(then), local_day(now)) {
            (Some(day), Some(today)) => day_label(day, today, lang),
            _ => String::new(),
        },
    }
}

/// A local calendar day: a running number (consecutive days differ by one), the year, the month
/// (1 to 12), the day of the month, and the day of the week (0 is Sunday).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct LocalDay {
    pub(super) number: i64,
    pub(super) year: i32,
    pub(super) month: i32,
    pub(super) mday: i32,
    pub(super) wday: i32,
}

#[cfg(unix)]
pub(super) fn local_day(secs: u64) -> Option<LocalDay> {
    let t: libc::time_t = secs.try_into().ok()?;
    // SAFETY: `tm` is plain data that `localtime_r` fills in; nothing else is shared.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let filled = unsafe { libc::localtime_r(&t, &mut tm) };
    if filled.is_null() {
        return None;
    }
    // Seconds since 1970 on the local clock, so a day starts at local midnight. The offset is a
    // C `long`: 32 bits on 32-bit Android, 64 elsewhere.
    #[allow(clippy::useless_conversion)]
    let offset = i64::from(tm.tm_gmtoff);
    let local = i64::try_from(secs).ok()? + offset;
    Some(LocalDay {
        number: local.div_euclid(86_400),
        year: tm.tm_year + 1900,
        month: tm.tm_mon + 1,
        mday: tm.tm_mday,
        wday: tm.tm_wday,
    })
}

/// Without the C library: the local day from the system's time zone (see [`local_offset`]).
#[cfg(not(unix))]
pub(super) fn local_day(secs: u64) -> Option<LocalDay> {
    civil_day((i64::try_from(secs).ok()? + local_offset(secs)).div_euclid(86_400))
}

/// The calendar day of day `number` since 1970-01-01 (Howard Hinnant's `civil_from_days`).
#[cfg_attr(unix, allow(dead_code))]
pub(super) fn civil_day(number: i64) -> Option<LocalDay> {
    let z = number + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let mday = i32::try_from(doy - (153 * mp + 2) / 5 + 1).ok()?;
    let month = i32::try_from(if mp < 10 { mp + 3 } else { mp - 9 }).ok()?;
    let year = i32::try_from(yoe + era * 400 + i64::from(month <= 2)).ok()?;
    let wday = i32::try_from((number + 4).rem_euclid(7)).ok()?;
    Some(LocalDay { number, year, month, mday, wday })
}

/// A tick box: ticked, partly (some of a list), or off; `off` for one that cannot be ticked.
#[component]
pub(super) fn TickBox(on: bool, some: bool, #[props(default)] off: bool) -> Element {
    let class = match (on, some, off) {
        (_, _, true) => "check-box none",
        (true, _, _) => "check-box on",
        (_, true, _) => "check-box on some",
        _ => "check-box",
    };
    rsx! {
        span { class, "aria-hidden": "true",
            if on {
                Icon { name: Ic::Check, size: 16 }
            } else if some {
                span { class: "check-dash" }
            }
        }
    }
}

/// Days from 1970-01-01 to a civil date (Howard Hinnant's `days_from_civil`).
pub(super) fn days_from_civil(year: i32, month: i32, day: i32) -> i64 {
    let y = i64::from(if month <= 2 { year - 1 } else { year });
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let m = i64::from(month);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// A day divider's words: "Today", "Yesterday", a weekday within the last week, "Fri 5 Dec"
/// this year, else "5 Dec 2025".
pub(super) fn day_label(day: LocalDay, today: LocalDay, lang: UiLang) -> String {
    const DAYS: [&str; 7] = [
        "date.sunday",
        "date.monday",
        "date.tuesday",
        "date.wednesday",
        "date.thursday",
        "date.friday",
        "date.saturday",
    ];
    const SHORT_DAYS: [&str; 7] = [
        "date.sunday_short",
        "date.monday_short",
        "date.tuesday_short",
        "date.wednesday_short",
        "date.thursday_short",
        "date.friday_short",
        "date.saturday_short",
    ];
    const MONTHS: [&str; 12] = [
        "date.jan", "date.feb", "date.mar", "date.apr", "date.may", "date.jun", "date.jul", "date.aug",
        "date.sep", "date.oct", "date.nov", "date.dec",
    ];
    let weekday = usize::try_from(day.wday).unwrap_or(0) % 7;
    let month = usize::try_from(day.month - 1).unwrap_or(0) % 12;
    let month = tr(lang, MONTHS[month]).to_string();
    match today.number - day.number {
        0 => tr(lang, "day_label.today").to_string(),
        1 => tr(lang, "common.yesterday").to_string(),
        2..=6 => tr(lang, DAYS[weekday]).to_string(),
        _ if day.year == today.year => lang.format(
            "date.this_year",
            &[
                ("weekday", tr(lang, SHORT_DAYS[weekday]).to_string()),
                ("day", day.mday.to_string()),
                ("month", month),
            ],
        ),
        _ => lang.format(
            "date.other_year",
            &[("day", day.mday.to_string()), ("month", month), ("year", day.year.to_string())],
        ),
    }
}

/// At most `n` characters of `text`, with "…" when cut.
pub(super) fn first_chars(text: &str, n: usize) -> String {
    match text.char_indices().nth(n) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}
