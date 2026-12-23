//! The date a file last changed, as it travels with the file: GlideSend sends milliseconds since
//! 1970, LocalSend an ISO 8601 text ("2024-05-01T09:30:00.000Z").

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 1980-01-01: FAT drives know no earlier date, and an earlier one is a clock never set.
const EARLIEST_MS: u64 = 315_532_800_000;
/// How far ahead a date may be: another device's clock, or a local time sent as UTC.
const AHEAD: Duration = Duration::from_secs(24 * 60 * 60);

/// `ms` since 1970 as a date a file here may get; `None` for one that cannot be true.
pub(crate) fn plausible(ms: u64, now: SystemTime) -> Option<SystemTime> {
    let date = UNIX_EPOCH.checked_add(Duration::from_millis(ms))?;
    (ms >= EARLIEST_MS && date <= now + AHEAD).then_some(date)
}

/// `ms` since 1970 as ISO 8601 in UTC.
pub(crate) fn to_iso(ms: u64) -> String {
    let (secs, milli) = (ms / 1000, ms % 1000);
    let (year, month, day) = civil((secs / 86_400) as i64);
    let (hour, minute, second) = (secs / 3600 % 24, secs / 60 % 60, secs % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{milli:03}Z")
}

/// Milliseconds since 1970 of an ISO 8601 date and time; one without a zone is taken as UTC.
pub(crate) fn from_iso(text: &str) -> Option<u64> {
    let text = text.trim();
    let (date, clock) = text.split_once(['T', ' '])?;
    let mut parts = date.splitn(3, '-').map(number);
    let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
    if !(1970..=9999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let (clock, ahead_minutes) = match clock.find(['Z', 'z', '+', '-']) {
        None => (clock, 0),
        Some(at) => {
            let zone = &clock[at..];
            let minutes = if zone.eq_ignore_ascii_case("z") {
                0
            } else {
                let digits: String = zone[1..].chars().filter(|c| *c != ':').collect();
                let hours = number(digits.get(..2)?)?;
                let minutes = digits.get(2..).filter(|m| !m.is_empty()).map_or(Some(0), number)?;
                (hours * 60 + minutes) * if zone.starts_with('-') { -1 } else { 1 }
            };
            (&clock[..at], minutes)
        }
    };
    let (clock, fraction) = clock.split_once('.').unwrap_or((clock, ""));
    let mut parts = clock.splitn(3, ':').map(number);
    let (hour, minute) = (parts.next()??, parts.next()??);
    let second = parts.next().unwrap_or(Some(0))?;
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let milli = if fraction.is_empty() { 0 } else { number(format!("{fraction:0<3}").get(..3)?)? };
    let secs = days(year, month, day) * 86_400 + hour * 3600 + (minute - ahead_minutes) * 60 + second;
    u64::try_from(secs * 1000 + milli).ok()
}

/// Digits only: no sign, no space.
fn number(text: &str) -> Option<i64> {
    (!text.is_empty() && text.len() <= 4 && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

/// Days from 1970-01-01 to a date (Howard Hinnant's `days_from_civil`, for years after 0).
fn days(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let (era, of_era) = (year / 400, year % 400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// The date `days` after 1970-01-01.
fn civil(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let (era, of_era) = (days / 146_097, days % 146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let shifted = (5 * of_year + 2) / 153;
    let day = of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
    (era * 400 + year + i64::from(month <= 2), month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_dates_go_both_ways() {
        for (ms, text) in [
            (0, "1970-01-01T00:00:00.000Z"),
            (951_782_399_999, "2000-02-28T23:59:59.999Z"),
            (951_782_400_000, "2000-02-29T00:00:00.000Z"),
            (1_714_555_800_123, "2024-05-01T09:30:00.123Z"),
        ] {
            assert_eq!(to_iso(ms), text);
            assert_eq!(from_iso(text), Some(ms), "{text}");
        }
        for text in [
            "2024-05-01T09:30:00.123456Z",
            "2024-05-01T12:30:00.123+03:00",
            "2024-05-01T04:00:00.123-0530",
            "2024-05-01 09:30:00.123",
        ] {
            assert_eq!(from_iso(text), Some(1_714_555_800_123), "{text}");
        }
        assert_eq!(from_iso("2024-05-01T09:30Z"), Some(1_714_555_800_000));
        for text in [
            "",
            "yesterday",
            "2024-05-01",
            "2024-13-01T00:00:00Z",
            "2024-05-01T25:00:00Z",
            "-1-1-1T0:0Z",
            "2024-05-01T09:30:00.é",
            "2024-05-01T09:30:00+é",
        ] {
            assert_eq!(from_iso(text), None, "{text}");
        }
    }

    #[test]
    fn dates_that_cannot_be_true_are_left_out() {
        let now = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        assert!(plausible(1_714_555_800_123, now).is_some());
        assert_eq!(plausible(0, now), None);
        assert_eq!(plausible(1_900_000_000_000, now), None);
        assert_eq!(plausible(u64::MAX, now), None);
    }
}
