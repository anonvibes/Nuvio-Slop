//! Kotlin `core/time/EpisodeReleaseDateParser.kt` and `EpisodeReleaseDatePlatform(.desktop).kt`.
//! Timestamped releases become the viewer's local calendar date; plain dates are kept as supplied.

use chrono::{Local, LocalResult, NaiveDate, NaiveDateTime, TimeZone};
use once_cell::sync::Lazy;
use regex::Regex;

static ISO_DATE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}$").unwrap());
static ZONED: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([0-9]{4})-([0-9]{2})-([0-9]{2})T([0-9]{2}):([0-9]{2}):([0-9]{2})(?:\.([0-9]{1,9}))?(Z|[+-][0-9]{2}:?[0-9]{2})$").unwrap()
});
static LOCAL: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([0-9]{4})-([0-9]{2})-([0-9]{2})T([0-9]{2}):([0-9]{2}):([0-9]{2})(?:\.([0-9]{1,9}))?$").unwrap()
});

const MILLIS_PER_SECOND: i64 = 1_000;
const MILLIS_PER_MINUTE: i64 = 60 * MILLIS_PER_SECOND;
const MILLIS_PER_HOUR: i64 = 60 * MILLIS_PER_MINUTE;
const MILLIS_PER_DAY: i64 = 24 * MILLIS_PER_HOUR;

pub fn now_epoch_ms() -> i64 {
    super::now_millis()
}

pub fn local_iso_date_at_epoch_ms(epoch_ms: i64) -> Option<String> {
    Local.timestamp_millis_opt(epoch_ms).single().map(|t| t.date_naive().format("%Y-%m-%d").to_string())
}

pub fn local_date_time_to_epoch_ms(normalized_iso_date_time: &str) -> Option<i64> {
    let wall = NaiveDateTime::parse_from_str(normalized_iso_date_time, "%Y-%m-%dT%H:%M:%S%.f").ok()?;
    match Local.from_local_datetime(&wall) {
        LocalResult::Single(t) => Some(t.timestamp_millis()),
        LocalResult::Ambiguous(first, _) => Some(first.timestamp_millis()),
        // Java moves a time inside the daylight-saving gap forward by the gap.
        LocalResult::None => Local.from_local_datetime(&(wall + chrono::Duration::hours(1))).earliest().map(|t| t.timestamp_millis()),
    }
}

fn trimmed(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|v| !v.is_empty())
}

/// The first `yyyy-MM-dd` inside `value` that has no digit on either side.
fn embedded_iso_date(value: &str) -> Option<&str> {
    let bytes = value.as_bytes();
    (0..bytes.len().saturating_sub(9)).find_map(|i| {
        let candidate = value.get(i..i + 10)?;
        let alone = (i == 0 || !bytes[i - 1].is_ascii_digit()) && !bytes.get(i + 10).is_some_and(u8::is_ascii_digit);
        (alone && ISO_DATE.is_match(candidate)).then_some(candidate)
    })
}

pub fn parse_episode_release_local_date(raw: Option<&str>) -> Option<String> {
    parse_episode_release_local_date_with(raw, local_iso_date_at_epoch_ms)
}

pub fn parse_episode_release_local_date_with(raw: Option<&str>, local_date_at: impl Fn(i64) -> Option<String>) -> Option<String> {
    let value = trimmed(raw)?;
    if let Some(date) = parse_iso_calendar_date(Some(value)) {
        return Some(date);
    }
    if let Some(epoch) = parse_zoned_iso_date_time_to_epoch_ms(value) {
        return local_date_at(epoch);
    }
    if parse_local_iso_date_time_to_epoch_ms(value).is_some() {
        return parse_iso_calendar_date(value.get(..10));
    }
    parse_iso_calendar_date(embedded_iso_date(value))
}

/// Zoned timestamps use their exact instant, date-only values midnight UTC, unzoned ones the viewer's zone.
pub fn parse_episode_release_epoch_ms(raw: Option<&str>) -> Option<i64> {
    let value = trimmed(raw)?;
    parse_zoned_iso_date_time_to_epoch_ms(value)
        .or_else(|| parse_local_iso_date_time_to_epoch_ms(value))
        .or_else(|| parse_iso_calendar_date(Some(value)).map(|d| iso_epoch_day(&d) * MILLIS_PER_DAY))
        .or_else(|| parse_iso_calendar_date(embedded_iso_date(value)).map(|d| iso_epoch_day(&d) * MILLIS_PER_DAY))
}

pub fn is_episode_release_aired(raw: Option<&str>) -> Option<bool> {
    is_episode_release_aired_at(raw, now_epoch_ms())
}

pub fn is_episode_release_aired_at(raw: Option<&str>, now_epoch_ms: i64) -> Option<bool> {
    parse_episode_release_epoch_ms(raw).map(|release| release <= now_epoch_ms)
}

pub fn days_until_episode_release(today_iso_date: &str, released_date: Option<&str>) -> Option<i32> {
    days_until_episode_release_with(today_iso_date, released_date, local_iso_date_at_epoch_ms)
}

pub fn days_until_episode_release_with(
    today_iso_date: &str,
    released_date: Option<&str>,
    local_date_at: impl Fn(i64) -> Option<String>,
) -> Option<i32> {
    let start = parse_iso_calendar_date(Some(today_iso_date.trim()))?;
    let target = parse_episode_release_local_date_with(released_date, local_date_at)?;
    Some((iso_epoch_day(&target) - iso_epoch_day(&start)) as i32)
}

pub fn parse_iso_calendar_date(value: Option<&str>) -> Option<String> {
    let date = value?.trim();
    if !ISO_DATE.is_match(date) {
        return None;
    }
    let year: i64 = date[0..4].parse().ok()?;
    let month: i64 = date[5..7].parse().ok().filter(|m| (1..=12).contains(m))?;
    let day: i64 = date[8..10].parse().ok()?;
    (1..=days_in_month(year, month)).contains(&day).then(|| date.to_string())
}

/// The instant of an ISO timestamp with `Z` or an offset.
pub fn parse_zoned_iso_date_time_to_epoch_ms(value: &str) -> Option<i64> {
    let captures = ZONED.captures(value.trim())?;
    let parts = Components::read(&captures)?;
    let offset = parse_offset_ms(captures.get(8)?.as_str())?;
    Some(parts.to_utc_epoch_ms() - offset)
}

fn parse_local_iso_date_time_to_epoch_ms(value: &str) -> Option<i64> {
    let parts = Components::read(&LOCAL.captures(value)?)?;
    local_date_time_to_epoch_ms(&parts.normalized_local_date_time())
}

struct Components {
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
    millisecond: i64,
}

impl Components {
    fn read(captures: &regex::Captures<'_>) -> Option<Self> {
        let number = |i: usize| captures.get(i)?.as_str().parse::<i64>().ok();
        let year = number(1)?;
        let month = number(2).filter(|v| (1..=12).contains(v))?;
        let day = number(3)?;
        let hour = number(4).filter(|v| (0..=23).contains(v))?;
        let minute = number(5).filter(|v| (0..=59).contains(v))?;
        let second = number(6).filter(|v| (0..=59).contains(v))?;
        if !(1..=days_in_month(year, month)).contains(&day) {
            return None;
        }
        let millisecond = captures.get(7).and_then(|m| format!("{:0<3}", m.as_str())[..3].parse().ok()).unwrap_or(0);
        Some(Self { year, month, day, hour, minute, second, millisecond })
    }

    fn to_utc_epoch_ms(&self) -> i64 {
        epoch_day(self.year, self.month, self.day) * MILLIS_PER_DAY
            + self.hour * MILLIS_PER_HOUR
            + self.minute * MILLIS_PER_MINUTE
            + self.second * MILLIS_PER_SECOND
            + self.millisecond
    }

    fn normalized_local_date_time(&self) -> String {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}",
            self.year, self.month, self.day, self.hour, self.minute, self.second, self.millisecond
        )
    }
}

fn parse_offset_ms(value: &str) -> Option<i64> {
    if value == "Z" {
        return Some(0);
    }
    let sign = if value.starts_with('-') { -1 } else { 1 };
    let digits = value[1..].replace(':', "");
    let hours: i64 = digits.get(..2)?.parse().ok().filter(|h| (0..=23).contains(h))?;
    let minutes: i64 = digits.get(2..)?.parse().ok().filter(|m| (0..=59).contains(m))?;
    Some(sign * (hours * MILLIS_PER_HOUR + minutes * MILLIS_PER_MINUTE))
}

/// Days since 1970-01-01 for a valid `yyyy-MM-dd` (0 for anything else).
pub fn iso_epoch_day(date: &str) -> i64 {
    NaiveDate::parse_from_str(date, "%Y-%m-%d")
        .ok()
        .and_then(|d| NaiveDate::from_ymd_opt(1970, 1, 1).map(|start| (d - start).num_days()))
        .unwrap_or(0)
}

fn epoch_day(year: i64, month: i64, day: i64) -> i64 {
    iso_epoch_day(&format!("{year:04}-{month:02}-{day:02}"))
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_date_rules() {
        let viewer = |_| Some("2026-07-15".to_string());
        assert_eq!(parse_episode_release_local_date_with(Some("2026-07-16T00:00:00.000Z"), viewer).as_deref(), Some("2026-07-15"));
        assert_eq!(parse_episode_release_local_date_with(Some("2026-07-16"), viewer).as_deref(), Some("2026-07-16"));
        assert_eq!(days_until_episode_release_with("2026-07-15", Some("2026-07-16T00:00:00Z"), viewer), Some(0));
        assert_eq!(parse_episode_release_local_date(Some("aired 2026-07-16.")).as_deref(), Some("2026-07-16"));
    }

    #[test]
    fn instants_and_unknown_values() {
        assert_eq!(
            parse_episode_release_epoch_ms(Some("2026-07-15T23:00:00Z")),
            parse_episode_release_epoch_ms(Some("2026-07-16T01:00:00+02:00"))
        );
        assert_eq!(parse_episode_release_local_date(Some("not-a-date")), None);
        assert_eq!(parse_episode_release_epoch_ms(None), None);
        assert_eq!(is_episode_release_aired(Some("not-a-date")), None);
        assert_eq!(parse_episode_release_epoch_ms(Some("1970-01-02")), Some(86_400_000));
    }
}
