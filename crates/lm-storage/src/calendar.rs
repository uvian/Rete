//! Zero-dependency civil calendar utilities for timezone-aware date range queries.
//!
//! Uses Howard Hinnant's exact civil-from-days / days-from-civil algorithms to map
//! `(year, month, day, tz_offset_minutes)` into UTC millisecond intervals without
//! requiring external date/time crates.

use crate::StorageError;

const MS_PER_DAY: i64 = 86_400_000;
const MS_PER_MINUTE: i64 = 60_000;

/// Returns `true` if `year` is a Gregorian leap year.
#[inline]
pub const fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

/// Returns the number of days in `(year, month)` where `month` is `1..=12`.
pub fn days_in_month(year: i32, month: u32) -> Result<u32, StorageError> {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Ok(31),
        4 | 6 | 9 | 11 => Ok(30),
        2 => Ok(if is_leap_year(year) { 29 } else { 28 }),
        _ => Err(StorageError::InvalidArgument("month must be in 1..=12")),
    }
}

/// Converts a Gregorian civil date `(year, month, day)` to days since Unix epoch `1970-01-01`.
pub fn days_from_civil(year: i32, month: u32, day: u32) -> Result<i64, StorageError> {
    let max_day = days_in_month(year, month)?;
    if day == 0 || day > max_day {
        return Err(StorageError::InvalidArgument("day out of range for month"));
    }
    let y = i64::from(year) - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400; // [0, 399]
    let m = i64::from(month);
    let d = i64::from(day);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    Ok(era * 146_097 + doe - 719_468)
}

/// Converts days since Unix epoch `1970-01-01` back to Gregorian `(year, month, day)`.
pub fn civil_from_days(days_since_epoch: i64) -> (i32, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = mp + if mp < 10 { 3 } else { -9 }; // [1, 12]
    let year = y + if m <= 2 { 1 } else { 0 };
    (year as i32, m as u32, d as u32)
}

/// Validates timezone offset in minutes (`-12h..=+14h`, i.e., `-720..=840`).
fn validate_tz_offset(tz_offset_minutes: i32) -> Result<i64, StorageError> {
    if !(-720..=840).contains(&tz_offset_minutes) {
        return Err(StorageError::InvalidArgument(
            "tz_offset_minutes must be within -720..=840",
        ));
    }
    Ok(i64::from(tz_offset_minutes) * MS_PER_MINUTE)
}

/// Returns the half-open UTC millisecond interval `[start_ms, end_ms)` covering the local
/// calendar day `(year, month, day)` in timezone `tz_offset_minutes` (e.g., `+480` for UTC+8).
pub fn day_range_utc_ms(
    year: i32,
    month: u32,
    day: u32,
    tz_offset_minutes: i32,
) -> Result<(i64, i64), StorageError> {
    let tz_ms = validate_tz_offset(tz_offset_minutes)?;
    let days = days_from_civil(year, month, day)?;
    let start_ms = days * MS_PER_DAY - tz_ms;
    Ok((start_ms, start_ms + MS_PER_DAY))
}

/// Returns the half-open UTC millisecond interval `[start_ms, end_ms)` covering the entire local
/// calendar month `(year, month)` in timezone `tz_offset_minutes`.
pub fn month_range_utc_ms(
    year: i32,
    month: u32,
    tz_offset_minutes: i32,
) -> Result<(i64, i64), StorageError> {
    let tz_ms = validate_tz_offset(tz_offset_minutes)?;
    let start_days = days_from_civil(year, month, 1)?;
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    let end_days = days_from_civil(next_year, next_month, 1)?;
    Ok((
        start_days * MS_PER_DAY - tz_ms,
        end_days * MS_PER_DAY - tz_ms,
    ))
}

/// Formats a UTC millisecond timestamp as `YYYY-MM-DD HH:MM:SS` in timezone `tz_offset_minutes`.
pub fn format_timestamp_local(ts_ms: i64, tz_offset_minutes: i32) -> String {
    let tz_ms = i64::from(tz_offset_minutes.clamp(-720, 840)) * MS_PER_MINUTE;
    let local_ms = ts_ms.saturating_add(tz_ms);
    let days = local_ms.div_euclid(MS_PER_DAY);
    let ms_of_day = local_ms.rem_euclid(MS_PER_DAY);
    let (year, month, day) = civil_from_days(days);
    let secs = ms_of_day / 1000;
    let hour = secs / 3600;
    let min = (secs % 3600) / 60;
    let sec = secs % 60;
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{min:02}:{sec:02}")
}

/// Formats a UTC millisecond timestamp as `YYYY-MM` (used for `RecvFiles/<YYYY-MM>/...`).
pub fn format_year_month_local(ts_ms: i64, tz_offset_minutes: i32) -> String {
    let tz_ms = i64::from(tz_offset_minutes.clamp(-720, 840)) * MS_PER_MINUTE;
    let local_ms = ts_ms.saturating_add(tz_ms);
    let days = local_ms.div_euclid(MS_PER_DAY);
    let (year, month, _) = civil_from_days(days);
    format!("{year:04}-{month:02}")
}

/// Extracts the local calendar day of month (`1..=31`) for a UTC millisecond timestamp.
pub fn day_of_month_local(ts_ms: i64, tz_offset_minutes: i32) -> u32 {
    let tz_ms = i64::from(tz_offset_minutes.clamp(-720, 840)) * MS_PER_MINUTE;
    let local_ms = ts_ms.saturating_add(tz_ms);
    let days = local_ms.div_euclid(MS_PER_DAY);
    let (_, _, day) = civil_from_days(days);
    day
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epoch_and_leap_year_roundtrip() {
        assert_eq!(days_from_civil(1970, 1, 1).unwrap(), 0);
        assert_eq!(civil_from_days(0), (1970, 1, 1));

        let d = days_from_civil(2024, 2, 29).unwrap();
        assert_eq!(civil_from_days(d), (2024, 2, 29));
        assert!(days_from_civil(2025, 2, 29).is_err());
    }

    #[test]
    fn tz_offset_day_and_month_ranges() {
        // 2026-12-18 00:00:00 UTC+8 == 2026-12-17 16:00:00 UTC
        let (start, end) = day_range_utc_ms(2026, 12, 18, 480).unwrap();
        assert_eq!(end - start, MS_PER_DAY);
        assert_eq!(format_timestamp_local(start, 480), "2026-12-18 00:00:00");
        assert_eq!(
            format_timestamp_local(end - 1000, 480),
            "2026-12-18 23:59:59"
        );
        assert_eq!(format_year_month_local(start, 480), "2026-12");
    }
}
