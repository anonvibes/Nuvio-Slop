//! Time helpers (Kotlin `Clock.System`, `Instant`, epoch millis).

pub mod episode_release;

use chrono::{DateTime, SecondsFormat, Utc};

/// Kotlin `Clock.System.now().toEpochMilliseconds()` / `System.currentTimeMillis()`.
pub fn now_millis() -> i64 {
    #[cfg(test)]
    if let Some(now) = test_clock::get() {
        return now;
    }
    Utc::now().timestamp_millis()
}

/// A frozen clock for one test thread.
#[cfg(test)]
pub(crate) mod test_clock {
    use std::cell::Cell;
    thread_local! { static NOW: Cell<Option<i64>> = const { Cell::new(None) }; }
    pub fn get() -> Option<i64> { NOW.with(Cell::get) }
    pub fn set(now: Option<i64>) { NOW.with(|n| n.set(now)) }
    pub fn advance(millis: i64) { NOW.with(|n| n.set(n.get().map(|v| v + millis))) }
}

pub fn now_seconds() -> i64 {
    Utc::now().timestamp()
}

/// Kotlin `Clock.System.now().toString()` style: ISO-8601 UTC, e.g. `2026-12-30T10:00:00.123Z`.
pub fn now_iso() -> String {
    millis_to_iso(now_millis())
}

pub fn millis_to_iso(millis: i64) -> String {
    DateTime::<Utc>::from_timestamp_millis(millis).unwrap_or_default().to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

/// Parses an ISO-8601 instant (`Instant.parse`), with or without an offset. None when malformed.
pub fn iso_to_millis(text: &str) -> Option<i64> {
    let text = text.trim();
    DateTime::parse_from_rfc3339(text)
        .map(|t| t.timestamp_millis())
        .ok()
        .or_else(|| chrono::NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M:%S%.f").ok().map(|t| t.and_utc().timestamp_millis()))
        .or_else(|| chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d").ok().and_then(|d| d.and_hms_opt(0, 0, 0)).map(|t| t.and_utc().timestamp_millis()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_round_trip() {
        assert_eq!(millis_to_iso(0), "1970-01-01T00:00:00Z");
        assert_eq!(iso_to_millis("1970-01-01T00:00:01.500Z"), Some(1500));
        assert_eq!(iso_to_millis("1970-01-02"), Some(86_400_000));
        assert_eq!(iso_to_millis("nope"), None);
    }
}
