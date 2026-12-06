//! Minimal UTC timestamp helpers (no `chrono`, no `time`).
//!
//! Format: `YYYY-MM-DDTHH:MM:SS.mmmZ` ??the same shape `Date#toISOString()`
//! produces, so existing `log.txt` / `applied.json` files stay readable.

use std::time::{SystemTime, UNIX_EPOCH};

/// Milliseconds since the Unix epoch.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Current time rendered as an ISO-8601 UTC string with millisecond precision.
pub fn now_iso8601() -> String {
    iso8601_from_ms(now_ms())
}

/// Render epoch milliseconds as `YYYY-MM-DDTHH:MM:SS.mmmZ`.
pub fn iso8601_from_ms(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    let millis = ms % 1000;
    let days = secs.div_euclid(86_400);
    let secs_of_day = secs.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        y,
        m,
        d,
        secs_of_day / 3600,
        (secs_of_day % 3600) / 60,
        secs_of_day % 60,
        millis
    )
}

/// Parse an ISO-8601 UTC timestamp back into epoch milliseconds.
/// Accepts `YYYY-MM-DDTHH:MM:SS[.mmm]Z` and returns `None` on anything else.
pub fn parse_iso8601(s: &str) -> Option<u64> {
    let s = s.trim();
    let body = s.strip_suffix('Z')?;
    let (date, time) = body.split_once('T')?;
    let mut dparts = date.split('-');
    let y: i64 = dparts.next()?.parse().ok()?;
    let mo: i64 = dparts.next()?.parse().ok()?;
    let d: i64 = dparts.next()?.parse().ok()?;
    if dparts.next().is_some() {
        return None;
    }

    let (hms, frac) = match time.split_once('.') {
        Some((h, f)) => (h, f),
        None => (time, "0"),
    };
    let mut tparts = hms.split(':');
    let h: i64 = tparts.next()?.parse().ok()?;
    let mi: i64 = tparts.next()?.parse().ok()?;
    let se: i64 = tparts.next()?.parse().ok()?;
    if tparts.next().is_some() {
        return None;
    }

    // Pad/truncate the fractional part to exactly milliseconds.
    let mut ms: i64 = 0;
    for i in 0..3 {
        ms = ms * 10 + frac.as_bytes().get(i).and_then(|b| (*b as char).to_digit(10))? as i64;
    }

    let days = days_from_civil(y, mo, d);
    let total = days * 86_400 + h * 3600 + mi * 60 + se;
    if total < 0 {
        return None;
    }
    Some(total as u64 * 1000 + ms as u64)
}

/// Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant's
/// `days_from_civil`).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400; // [0, 399]
    let mp = (m + 9) % 12; // March = 0
    let doy = (153 * mp + 2) / 5 + d - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    era * 146_097 + doe - 719_468
}

/// Inverse of [`days_from_civil`] (Howard Hinnant's `civil_from_days`).
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    (if m <= 2 { y + 1 } else { y }, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        for ms in [0u64, 1_000, 1_700_000_000_000, 1_795_000_000_123] {
            let s = iso8601_from_ms(ms);
            assert_eq!(parse_iso8601(&s), Some(ms), "iso: {s}");
        }
    }

    #[test]
    fn epoch_format() {
        assert_eq!(iso8601_from_ms(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso8601_from_ms(1_700_000_000_000), "2023-11-14T22:13:20.000Z");
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(parse_iso8601("not a date"), None);
        assert_eq!(parse_iso8601("2026-12-06 08:00:00Z"), None);
    }
}
