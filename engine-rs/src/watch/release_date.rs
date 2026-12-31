//! Private copy of core/time/EpisodeReleaseDateParser.kt (+ desktop EpisodeReleaseDatePlatform) and the
//! English text of core/i18n localized*Label, which the watch logic needs. The foundation `core::time` has
//! no equivalent, and only the watch area may be edited here.
use chrono::{Local, NaiveDateTime, TimeZone};
use once_cell::sync::Lazy;
use regex::Regex;

static ISO_DATE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}$").unwrap());
static EMBEDDED_ISO_DATE_CANDIDATE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\d{4}-\d{2}-\d{2}").unwrap());
static ZONED_ISO_DATE_TIME: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(?:\.(\d{1,9}))?(Z|[+-]\d{2}:?\d{2})$").unwrap()
});
static LOCAL_ISO_DATE_TIME: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(?:\.(\d{1,9}))?$").unwrap());

const MILLIS_PER_SECOND: i64 = 1_000;
const MILLIS_PER_MINUTE: i64 = 60 * MILLIS_PER_SECOND;
const MILLIS_PER_HOUR: i64 = 60 * MILLIS_PER_MINUTE;
const MILLIS_PER_DAY: i64 = 24 * MILLIS_PER_HOUR;

/// EpisodeReleaseDatePlatform.nowEpochMs (desktop).
pub fn now_epoch_ms() -> i64 {
    crate::core::time::now_millis()
}

/// EpisodeReleaseDatePlatform.localIsoDateAtEpochMs (desktop: system zone).
pub fn local_iso_date_at_epoch_ms(epoch_ms: i64) -> Option<String> {
    Local.timestamp_millis_opt(epoch_ms).single().map(|d| d.format("%Y-%m-%d").to_string())
}

/// EpisodeReleaseDatePlatform.localDateTimeToEpochMs (desktop: system zone).
fn local_date_time_to_epoch_ms(value: &str) -> Option<i64> {
    let naive = NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%.3f").ok()?;
    Local.from_local_datetime(&naive).earliest().map(|d| d.timestamp_millis())
}

/// `(?<!\d)\d{4}-\d{2}-\d{2}(?!\d)` (Rust regex has no look-around).
fn find_embedded_iso_date(value: &str) -> Option<&str> {
    let bytes = value.as_bytes();
    let mut start = 0;
    while start < value.len() {
        let m = EMBEDDED_ISO_DATE_CANDIDATE.find_at(value, start)?;
        let before_ok = m.start() == 0 || !bytes[m.start() - 1].is_ascii_digit();
        let after_ok = m.end() >= bytes.len() || !bytes[m.end()].is_ascii_digit();
        if before_ok && after_ok {
            return Some(m.as_str());
        }
        start = m.start() + 1;
    }
    None
}

pub fn parse_episode_release_local_date(raw: Option<&str>) -> Option<String> {
    release_local_date(raw, &local_iso_date_at_epoch_ms)
}

/// `local_date_at` is the viewer's zone, a parameter so tests can fix it.
fn release_local_date(raw: Option<&str>, local_date_at: &dyn Fn(i64) -> Option<String>) -> Option<String> {
    let value = raw.map(str::trim).filter(|v| !v.is_empty())?;
    if let Some(d) = parse_iso_calendar_date(Some(value)) {
        return Some(d);
    }
    if let Some(epoch_ms) = parse_zoned_iso_date_time_to_epoch_ms(value) {
        return local_date_at(epoch_ms);
    }
    if parse_local_iso_date_time_to_epoch_ms(value).is_some() {
        return parse_iso_calendar_date(Some(&value[..10.min(value.len())]));
    }
    find_embedded_iso_date(value).and_then(|d| parse_iso_calendar_date(Some(d)))
}

pub fn parse_episode_release_epoch_ms(raw: Option<&str>) -> Option<i64> {
    let value = raw.map(str::trim).filter(|v| !v.is_empty())?;
    parse_zoned_iso_date_time_to_epoch_ms(value)
        .or_else(|| parse_local_iso_date_time_to_epoch_ms(value))
        .or_else(|| parse_iso_calendar_date(Some(value)).map(|d| iso_epoch_day(&d) * MILLIS_PER_DAY))
        .or_else(|| {
            find_embedded_iso_date(value)
                .and_then(|d| parse_iso_calendar_date(Some(d)))
                .map(|d| iso_epoch_day(&d) * MILLIS_PER_DAY)
        })
}

pub fn is_episode_release_aired(raw: Option<&str>, now_epoch_ms: i64) -> Option<bool> {
    parse_episode_release_epoch_ms(raw).map(|release| release <= now_epoch_ms)
}

pub fn days_until_episode_release(today_iso_date: &str, released_date: Option<&str>) -> Option<i32> {
    days_until_release(today_iso_date, released_date, &local_iso_date_at_epoch_ms)
}

fn days_until_release(
    today_iso_date: &str,
    released_date: Option<&str>,
    local_date_at: &dyn Fn(i64) -> Option<String>,
) -> Option<i32> {
    let start = parse_iso_calendar_date(Some(today_iso_date.trim()))?;
    let target = release_local_date(released_date, local_date_at)?;
    Some((iso_epoch_day(&target) - iso_epoch_day(&start)) as i32)
}

pub fn parse_iso_calendar_date(value: Option<&str>) -> Option<String> {
    let date = value.map(str::trim).filter(|d| ISO_DATE.is_match(d))?;
    let year: i32 = date[0..4].parse().ok()?;
    let month: u32 = date[5..7].parse().ok().filter(|m| (1..=12).contains(m))?;
    let day: u32 = date[8..10].parse().ok()?;
    if day < 1 || day > days_in_month(year, month) {
        return None;
    }
    Some(date.to_string())
}

struct DateTimeComponents { year: i32, month: u32, day: u32, hour: i64, minute: i64, second: i64, millisecond: i64 }

impl DateTimeComponents {
    fn to_utc_epoch_ms(&self) -> i64 {
        iso_epoch_day_ymd(self.year, self.month, self.day) * MILLIS_PER_DAY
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

fn components(caps: &regex::Captures) -> Option<DateTimeComponents> {
    let g = |i: usize| caps.get(i).map(|m| m.as_str()).unwrap_or("");
    let year: i32 = g(1).parse().ok()?;
    let month: u32 = g(2).parse().ok().filter(|m| (1..=12).contains(m))?;
    let day: u32 = g(3).parse().ok()?;
    let hour: i64 = g(4).parse().ok().filter(|h| (0..=23).contains(h))?;
    let minute: i64 = g(5).parse().ok().filter(|m| (0..=59).contains(m))?;
    let second: i64 = g(6).parse().ok().filter(|s| (0..=59).contains(s))?;
    if day < 1 || day > days_in_month(year, month) {
        return None;
    }
    let frac = g(7);
    let millisecond = if frac.is_empty() {
        0
    } else {
        let mut padded = frac.to_string();
        while padded.len() < 3 {
            padded.push('0');
        }
        padded[..3].parse().unwrap_or(0)
    };
    Some(DateTimeComponents { year, month, day, hour, minute, second, millisecond })
}

fn parse_offset_ms(value: &str) -> Option<i64> {
    if value == "Z" {
        return Some(0);
    }
    let sign = if value.starts_with('-') { -1 } else { 1 };
    let digits: String = value[1..].replace(':', "");
    let hours: i64 = digits.get(0..2)?.parse().ok().filter(|h| (0..=23).contains(h))?;
    let minutes: i64 = digits.get(2..)?.parse().ok().filter(|m| (0..=59).contains(m))?;
    Some(sign * (hours * MILLIS_PER_HOUR + minutes * MILLIS_PER_MINUTE))
}

pub fn parse_zoned_iso_date_time_to_epoch_ms(value: &str) -> Option<i64> {
    let caps = ZONED_ISO_DATE_TIME.captures(value.trim())?;
    let c = components(&caps)?;
    let offset = parse_offset_ms(caps.get(8)?.as_str())?;
    Some(c.to_utc_epoch_ms() - offset)
}

fn parse_local_iso_date_time_to_epoch_ms(value: &str) -> Option<i64> {
    let caps = LOCAL_ISO_DATE_TIME.captures(value)?;
    let c = components(&caps)?;
    local_date_time_to_epoch_ms(&c.normalized_local_date_time())
}

/// Kotlin `isoEpochDay(date)`: throws on a malformed date; here a malformed date gives 0.
pub fn iso_epoch_day(date: &str) -> i64 {
    let year = date.get(0..4).and_then(|s| s.parse().ok()).unwrap_or(1970);
    let month = date.get(5..7).and_then(|s| s.parse().ok()).unwrap_or(1);
    let day = date.get(8..10).and_then(|s| s.parse().ok()).unwrap_or(1);
    iso_epoch_day_ymd(year, month, day)
}

fn iso_epoch_day_ymd(year: i32, month: u32, day: u32) -> i64 {
    let month = month as i64;
    let adjusted_year = year as i64 - if month <= 2 { 1 } else { 0 };
    let era = if adjusted_year >= 0 { adjusted_year / 400 } else { (adjusted_year - 399) / 400 };
    let year_of_era = adjusted_year - era * 400;
    let adjusted_month = month + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * adjusted_month + 2) / 5 + day as i64 - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        2 => {
            if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) { 29 } else { 28 }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

// core/i18n/LocalizedUiText.kt (English strings).
pub fn localized_season_episode_code(season_number: Option<i32>, episode_number: Option<i32>) -> Option<String> {
    match (season_number, episode_number) {
        (Some(s), Some(e)) => Some(format!("S{s} E{e}")),
        (_, Some(e)) => Some(format!("E{e}")),
        _ => None,
    }
}

pub fn localized_play_label(season_number: Option<i32>, episode_number: Option<i32>) -> String {
    match localized_season_episode_code(season_number, episode_number) {
        Some(code) => format!("Play {code}"),
        None => "Play".to_string(),
    }
}

pub fn localized_resume_label(season_number: Option<i32>, episode_number: Option<i32>) -> String {
    match localized_season_episode_code(season_number, episode_number) {
        Some(code) => format!("Resume {code}"),
        None => "Resume".to_string(),
    }
}

pub fn localized_up_next_label(season_number: Option<i32>, episode_number: Option<i32>) -> String {
    match (season_number, episode_number) {
        (Some(s), Some(e)) => format!("Next Up \u{2022} S{s} E{e}"),
        _ => "Next Up".to_string(),
    }
}

static GENERIC_EPISODE_TITLE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)^Episode\s+(\d+)$").unwrap());

/// LocalizedUiText.kt `localizedEpisodeTitle` (English).
pub fn localized_episode_title(episode_title: Option<&str>, episode_number: Option<i32>) -> Option<String> {
    let title = episode_title.map(str::trim).filter(|t| !t.is_empty())?;
    let Some(caps) = GENERIC_EPISODE_TITLE.captures(title) else { return Some(title.to_string()) };
    let n = caps.get(1).and_then(|m| m.as_str().parse::<i32>().ok()).or(episode_number);
    match n {
        Some(n) => Some(format!("Episode {n}")),
        None => Some(title.to_string()),
    }
}

/// Kotlin `EpisodeReleaseDateParserTest`.
#[cfg(test)]
mod parser_tests {
    use super::*;

    fn a_day_behind(_epoch_ms: i64) -> Option<String> {
        Some("2026-07-15".to_string())
    }

    #[test]
    fn zoned_timestamps_use_the_viewers_local_date() {
        let date = release_local_date(Some("2026-07-16T00:00:00.000Z"), &a_day_behind);
        assert_eq!(date.as_deref(), Some("2026-07-15"));
    }

    #[test]
    fn a_plain_date_is_not_converted() {
        let date = release_local_date(Some("2026-07-16"), &|_| Some("should-not-be-used".to_string()));
        assert_eq!(date.as_deref(), Some("2026-07-16"));
    }

    #[test]
    fn an_offset_timestamp_is_the_same_instant() {
        let utc = parse_episode_release_epoch_ms(Some("2026-07-15T23:00:00Z"));
        assert!(utc.is_some());
        assert_eq!(utc, parse_episode_release_epoch_ms(Some("2026-07-16T01:00:00+02:00")));
    }

    #[test]
    fn invalid_and_missing_values_stay_unknown() {
        assert_eq!(parse_episode_release_local_date(Some("not-a-date")), None);
        assert_eq!(parse_episode_release_epoch_ms(None), None);
        assert_eq!(is_episode_release_aired(Some("not-a-date"), now_epoch_ms()), None);
    }

    #[test]
    fn the_countdown_uses_the_viewers_local_date() {
        assert_eq!(days_until_release("2026-07-15", Some("2026-07-16T00:00:00Z"), &a_day_behind), Some(0));
    }
}
