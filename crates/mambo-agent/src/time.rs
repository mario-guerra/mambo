//! Standard-library-only UTC RFC 3339 timestamp formatting.
//!
//! The crate has no date/time dependency in the locked dependency set, so the
//! proleptic Gregorian conversion is implemented directly with the standard
//! civil-from-days algorithm.

use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds elapsed in one UTC day.
const SECONDS_PER_DAY: u64 = 86_400;

/// Format the current UTC instant as `YYYY-MM-DDTHH:MM:SSZ`.
///
/// A clock that reports a time before the Unix epoch is clamped to epoch zero
/// rather than panicking.
#[must_use]
pub fn utc_rfc3339_now() -> String {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    utc_rfc3339_from_unix_seconds(seconds)
}

/// Format a Unix timestamp in whole seconds as `YYYY-MM-DDTHH:MM:SSZ`.
#[must_use]
pub fn utc_rfc3339_from_unix_seconds(seconds: u64) -> String {
    let days = (seconds / SECONDS_PER_DAY) as i64;
    let second_of_day = seconds % SECONDS_PER_DAY;
    let (year, month, day) = civil_from_days(days);
    let hour = second_of_day / 3_600;
    let minute = (second_of_day % 3_600) / 60;
    let second = second_of_day % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// Convert days since 1970-01-01 into a proleptic Gregorian `(year, month, day)`.
///
/// This is Howard Hinnant's `civil_from_days` algorithm.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let shifted = days + 719_468;
    let era = if shifted >= 0 {
        shifted
    } else {
        shifted - 146_096
    } / 146_097;
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_based = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_based + 2) / 5 + 1;
    let month = if month_based < 10 {
        month_based + 3
    } else {
        month_based - 9
    };
    let year = if month <= 2 { year + 1 } else { year };
    (year, month as u32, day as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_the_unix_epoch() {
        assert_eq!(utc_rfc3339_from_unix_seconds(0), "1970-01-01T00:00:00Z");
    }

    #[test]
    fn handles_leap_year_day_rollover() {
        assert_eq!(
            utc_rfc3339_from_unix_seconds(1_709_164_799),
            "2024-02-28T23:59:59Z"
        );
        assert_eq!(
            utc_rfc3339_from_unix_seconds(1_709_164_800),
            "2024-02-29T00:00:00Z"
        );
        assert_eq!(
            utc_rfc3339_from_unix_seconds(1_709_251_199),
            "2024-02-29T23:59:59Z"
        );
        assert_eq!(
            utc_rfc3339_from_unix_seconds(1_709_251_200),
            "2024-03-01T00:00:00Z"
        );
        assert_eq!(
            utc_rfc3339_from_unix_seconds(951_782_400),
            "2000-02-29T00:00:00Z"
        );
    }

    #[test]
    fn handles_calendar_month_and_year_rollover() {
        assert_eq!(
            utc_rfc3339_from_unix_seconds(1_706_745_599),
            "2024-01-31T23:59:59Z"
        );
        assert_eq!(
            utc_rfc3339_from_unix_seconds(1_706_745_600),
            "2024-02-01T00:00:00Z"
        );
        assert_eq!(
            utc_rfc3339_from_unix_seconds(1_704_067_199),
            "2023-12-31T23:59:59Z"
        );
        assert_eq!(
            utc_rfc3339_from_unix_seconds(1_704_067_200),
            "2024-01-01T00:00:00Z"
        );
        assert_eq!(
            utc_rfc3339_from_unix_seconds(1_677_628_799),
            "2023-02-28T23:59:59Z"
        );
        assert_eq!(
            utc_rfc3339_from_unix_seconds(1_677_628_800),
            "2023-03-01T00:00:00Z"
        );
    }

    #[test]
    fn now_has_the_rfc3339_utc_shape() {
        let now = utc_rfc3339_now();
        assert_eq!(now.len(), 20, "unexpected timestamp {now:?}");
        assert_eq!(&now[4..5], "-");
        assert_eq!(&now[7..8], "-");
        assert_eq!(&now[10..11], "T");
        assert_eq!(&now[13..14], ":");
        assert_eq!(&now[16..17], ":");
        assert!(now.ends_with('Z'), "unexpected timestamp {now:?}");
        for index in [0, 1, 2, 3, 5, 6, 8, 9, 11, 12, 14, 15, 17, 18] {
            assert!(
                now.as_bytes()[index].is_ascii_digit(),
                "unexpected timestamp {now:?}"
            );
        }
    }
}
