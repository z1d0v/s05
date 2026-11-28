//! Pure local-clock timestamp and compact relative-date formatting shared across
//! chat messages and conversation list rows.

const MS_PER_DAY: i64 = 86_400_000;

/// Local calendar day number (days since 1970-01-01) for `epoch_ms` at `tz_offset_secs`.
pub fn local_day_index(epoch_ms: i64, tz_offset_secs: i32) -> i64 {
    epoch_ms
        .saturating_add(i64::from(tz_offset_secs).saturating_mul(1_000))
        .div_euclid(MS_PER_DAY)
}

fn local_hhmm(epoch_ms: i64, tz_offset_secs: i32) -> (u32, u32) {
    let local_secs = epoch_ms
        .saturating_add(i64::from(tz_offset_secs).saturating_mul(1_000))
        .div_euclid(1_000);
    let sec_of_day = local_secs.rem_euclid(86_400) as u32;
    (sec_of_day / 3_600, (sec_of_day % 3_600) / 60)
}

/// Convert days since 1970-01-01 to `(year, month 1..=12, day 1..=31)` (Howard Hinnant algorithm).
fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + i64::from(m <= 2)) as i32;
    (year, m as u32, d as u32)
}

fn elapsed_calendar_months(msg_day: i64, today: i64) -> i32 {
    let (msg_y, msg_m, msg_d) = civil_from_days(msg_day);
    let (now_y, now_m, now_d) = civil_from_days(today);
    let months = now_y
        .saturating_sub(msg_y)
        .saturating_mul(12)
        .saturating_add(now_m as i32 - msg_m as i32)
        .saturating_sub(i32::from(now_d < msg_d));
    months.max(0)
}

/// Format a message or conversation timestamp relative to `now_ms` using local timezone offset:
/// - Today: `HH:MM` (24-hour local clock)
/// - Under 1 month ago: `1d`, `2d`, ...
/// - 1..=11 months ago: `1m`..`11m`
/// - 1+ years ago: `1y`, `2y`, ...
pub fn format_relative_stamp(sent_at_ms: i64, now_ms: i64, tz_offset_secs: i32) -> String {
    if sent_at_ms <= 0 {
        return String::new();
    }
    let msg_day = local_day_index(sent_at_ms, tz_offset_secs);
    let (hour, min) = local_hhmm(sent_at_ms, tz_offset_secs);
    if now_ms <= 0 {
        return format!("{hour:02}:{min:02}");
    }
    let today = local_day_index(now_ms, tz_offset_secs);
    let delta = today - msg_day;
    if delta <= 0 {
        return format!("{hour:02}:{min:02}");
    }
    let months = elapsed_calendar_months(msg_day, today);
    if months >= 12 {
        format!("{}y", months / 12)
    } else if months >= 1 {
        format!("{months}m")
    } else {
        format!("{delta}d")
    }
}

#[cfg(test)]
mod tests {
    use super::{format_relative_stamp, MS_PER_DAY};

    #[test]
    fn formats_today_clock_and_compact_days_months_years_with_tz_offset() {
        // 2026-11-28 14:35:00 UTC -> at UTC+2 is 16:35
        let now_utc = 1_795_876_500_000i64;
        assert_eq!(format_relative_stamp(now_utc, now_utc, 0), "14:35");
        assert_eq!(format_relative_stamp(now_utc, now_utc, 7_200), "16:35");
        assert_eq!(
            format_relative_stamp(now_utc - MS_PER_DAY, now_utc, 0),
            "1d"
        );
        assert_eq!(
            format_relative_stamp(now_utc - 3 * MS_PER_DAY, now_utc, 0),
            "3d"
        );
        assert_eq!(
            format_relative_stamp(now_utc - 10 * MS_PER_DAY, now_utc, 0),
            "10d"
        );
        assert_eq!(
            format_relative_stamp(now_utc - 31 * MS_PER_DAY, now_utc, 0),
            "1m"
        );
        assert_eq!(
            format_relative_stamp(now_utc - 95 * MS_PER_DAY, now_utc, 0),
            "3m"
        );
        assert_eq!(
            format_relative_stamp(now_utc - 400 * MS_PER_DAY, now_utc, 0),
            "1y"
        );
        assert_eq!(
            format_relative_stamp(now_utc - 735 * MS_PER_DAY, now_utc, 0),
            "2y"
        );
    }
}
