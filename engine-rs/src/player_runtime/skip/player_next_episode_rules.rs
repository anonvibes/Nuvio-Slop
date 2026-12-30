//! Port of `features/player/skip/PlayerNextEpisodeRules.kt` (stateless).

use once_cell::sync::Lazy;
use regex::Regex;

use crate::content::MetaVideo;
use crate::watch::{is_short_placeholder_duration, CurrentDateProvider};

use super::internal_skip_action::{internal_skip_action, POST_CREDITS_GAP_MS};
use super::skip_models::{NextEpisodeThresholdMode, SkipInterval};

pub const OUTRO_SEGMENT_TYPES: [&str; 3] = ["outro", "ed", "mixed-ed"];

pub fn resolve_next_episode(videos: &[MetaVideo], current_season: Option<i32>, current_episode: Option<i32>) -> Option<MetaVideo> {
    let (current_season, current_episode) = (current_season?, current_episode?);
    let mut sorted: Vec<&MetaVideo> = videos.iter().filter(|it| it.season.is_some() && it.episode.is_some()).collect();
    // Stable sort, like Kotlin sortedWith.
    sorted.sort_by_key(|it| (it.season.unwrap_or(i32::MAX), it.episode.unwrap_or(i32::MAX)));
    let current_index = sorted
        .iter()
        .position(|it| it.season == Some(current_season) && it.episode == Some(current_episode))?;
    sorted.get(current_index + 1).map(|v| (*v).clone())
}

pub fn should_show_next_episode_card(
    position_ms: i64,
    duration_ms: i64,
    skip_intervals: &[SkipInterval],
    threshold_mode: NextEpisodeThresholdMode,
    threshold_percent: f32,
    threshold_minutes_before_end: f32,
) -> bool {
    if duration_ms <= 0 || is_short_placeholder_duration(duration_ms) {
        return false;
    }
    let outro_segments: Vec<&SkipInterval> = skip_intervals
        .iter()
        .filter(|it| OUTRO_SEGMENT_TYPES.contains(&it.r#type.as_str()) && it.start_time * 1_000.0 < duration_ms as f64)
        .collect();

    let user_trigger_ms = user_threshold_position_ms(duration_ms, threshold_mode, threshold_percent, threshold_minutes_before_end);
    if !outro_segments.is_empty() {
        // Use the same post-credits detection as the skip button so the
        // next-episode card never appears over a post-credits scene.
        // maxByOrNull: the first of the largest wins.
        let latest_outro = outro_segments.iter().copied().fold(None::<&SkipInterval>, |best, it| match best {
            Some(b) if b.end_time >= it.end_time => Some(b),
            _ => Some(it),
        });
        let post_credits_scene = latest_outro.and_then(|o| find_following_post_credits_scene(o, skip_intervals, duration_ms));

        if let Some(scene) = post_credits_scene {
            let scene_end_ms = ((scene.end_time * 1_000.0) as i64).min(duration_ms);
            let is_heuristic = scene.provider == "heuristic";
            let scene_duration_ms = scene_end_ms - (scene.start_time * 1_000.0) as i64;
            let user_threshold_from_end_ms = duration_ms - user_trigger_ms;
            return if is_heuristic && scene_duration_ms < user_threshold_from_end_ms {
                false
            } else if is_heuristic {
                position_ms >= user_trigger_ms
            } else {
                position_ms >= scene_end_ms.max(user_trigger_ms)
            };
        }

        let max_end = outro_segments.iter().map(|it| it.end_time).fold(f64::NEG_INFINITY, f64::max);
        let latest_outro_end_ms = (max_end * 1_000.0) as i64;

        return if user_trigger_ms > latest_outro_end_ms {
            position_ms >= user_trigger_ms
        } else {
            // Outro ends close to the file end: fire at earliest outro start.
            let min_start = outro_segments.iter().map(|it| it.start_time).fold(f64::INFINITY, f64::min);
            position_ms as f64 / 1_000.0 >= min_start
        };
    }

    // Fallback to the settings threshold when no outro data exists.
    position_ms >= user_trigger_ms
}

pub fn post_credits_skip_start_ms(skip_intervals: &[SkipInterval], duration_ms: i64) -> Option<i64> {
    skip_intervals
        .iter()
        .filter(|it| {
            it.start_time.is_finite()
                && internal_skip_action(it, skip_intervals, duration_ms).map(|a| a.skips_to_post_credits).unwrap_or(false)
        })
        .map(|it| (it.start_time * 1_000.0) as i64)
        .min()
}

pub fn has_episode_aired(raw: Option<&str>) -> bool {
    let value = match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(v) => v,
        None => return true,
    };
    // A timestamp is an exact moment, as everywhere else; only a plain date is compared by calendar day.
    if value.contains('T') {
        if let Some(release) = parse_episode_release_epoch_ms(value) {
            return release <= crate::core::time::now_millis();
        }
    }
    if value.chars().count() < 10 {
        return true;
    }
    let date_str: String = value.chars().take(10).collect();
    // Parse YYYY-MM-DD
    let parts: Vec<&str> = date_str.split('-').collect();
    if parts.len() != 3 {
        return true;
    }
    let (Ok(year), Ok(month), Ok(day)) = (parts[0].parse::<i32>(), parts[1].parse::<i32>(), parts[2].parse::<i32>()) else {
        return true;
    };
    let today = CurrentDateProvider::today_iso_date();
    let today_parts: Vec<i32> = today.split('-').filter_map(|p| p.parse::<i32>().ok()).collect();
    if today_parts.len() < 3 {
        // Kotlin would throw here; the desktop date provider always gives yyyy-MM-dd.
        return true;
    }
    (year, month, day) <= (today_parts[0], today_parts[1], today_parts[2])
}

fn find_following_post_credits_scene(outro: &SkipInterval, intervals: &[SkipInterval], duration_ms: i64) -> Option<SkipInterval> {
    let explicit = intervals
        .iter()
        .filter(|it| {
            it.r#type.trim().to_lowercase() == "post-credits"
                && it.start_time.is_finite()
                && it.end_time.is_finite()
                && it.start_time >= outro.end_time
                && it.end_time > it.start_time
                && it.start_time * 1000.0 < duration_ms as f64
        })
        .fold(None::<&SkipInterval>, |best, it| match best {
            Some(b) if b.start_time <= it.start_time => Some(b),
            _ => Some(it),
        });
    if let Some(explicit) = explicit {
        return Some(explicit.clone());
    }
    let credits_end_ms = (outro.end_time * 1000.0) as i64;
    let gap_ms = duration_ms - credits_end_ms;
    if gap_ms > POST_CREDITS_GAP_MS {
        return Some(SkipInterval {
            start_time: outro.end_time,
            end_time: duration_ms as f64 / 1000.0,
            r#type: "post-credits".to_string(),
            provider: "heuristic".to_string(),
        });
    }
    None
}

fn user_threshold_position_ms(
    duration_ms: i64,
    threshold_mode: NextEpisodeThresholdMode,
    threshold_percent: f32,
    threshold_minutes_before_end: f32,
) -> i64 {
    match threshold_mode {
        NextEpisodeThresholdMode::Percentage => {
            let clamped_percent = threshold_percent.clamp(97.0, 100.0);
            (duration_ms as f64 * (clamped_percent as f64 / 100.0)).ceil() as i64
        }
        NextEpisodeThresholdMode::MinutesBeforeEnd => {
            let clamped_minutes = threshold_minutes_before_end.clamp(0.0, 3.5);
            duration_ms - (clamped_minutes * 60_000f32) as i64
        }
    }
}

// --- Private copy of core/time/EpisodeReleaseDateParser.kt `parseEpisodeReleaseEpochMs` (no Rust home yet). ---

static ISO_DATE: Lazy<Regex> = Lazy::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}$").expect("regex"));
static EMBEDDED_ISO_DATE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(^|[^\d])(\d{4}-\d{2}-\d{2})($|[^\d])").expect("regex"));
static ZONED_ISO_DATE_TIME: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(?:\.(\d{1,9}))?(Z|[+-]\d{2}:?\d{2})$").expect("regex")
});
static LOCAL_ISO_DATE_TIME: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(?:\.(\d{1,9}))?$").expect("regex"));

const MS_SECOND: i64 = 1_000;
const MS_MINUTE: i64 = 60 * MS_SECOND;
const MS_HOUR: i64 = 60 * MS_MINUTE;
const MS_DAY: i64 = 24 * MS_HOUR;

pub(crate) fn parse_episode_release_epoch_ms(raw: &str) -> Option<i64> {
    let value = raw.trim();
    if value.is_empty() {
        return None;
    }
    parse_zoned(value)
        .or_else(|| parse_local(value))
        .or_else(|| parse_iso_calendar_date(value).map(|d| iso_epoch_day_of(&d) * MS_DAY))
        .or_else(|| {
            EMBEDDED_ISO_DATE
                .captures(value)
                .and_then(|c| c.get(2))
                .and_then(|m| parse_iso_calendar_date(m.as_str()))
                .map(|d| iso_epoch_day_of(&d) * MS_DAY)
        })
}

fn parse_iso_calendar_date(value: &str) -> Option<String> {
    let date = value.trim();
    if !ISO_DATE.is_match(date) {
        return None;
    }
    let year: i32 = date[0..4].parse().ok()?;
    let month: i32 = date[5..7].parse().ok().filter(|m| (1..=12).contains(m))?;
    let day: i32 = date[8..10].parse().ok()?;
    if !(1..=days_in_month(year, month)).contains(&day) {
        return None;
    }
    Some(date.to_string())
}

struct Components {
    year: i32,
    month: i32,
    day: i32,
    hour: i32,
    minute: i32,
    second: i32,
    millisecond: i32,
}

fn components(c: &regex::Captures) -> Option<Components> {
    let g = |i: usize| c.get(i).map(|m| m.as_str()).unwrap_or("");
    let year: i32 = g(1).parse().ok()?;
    let month: i32 = g(2).parse().ok().filter(|m| (1..=12).contains(m))?;
    let day: i32 = g(3).parse().ok()?;
    let hour: i32 = g(4).parse().ok().filter(|h| (0..=23).contains(h))?;
    let minute: i32 = g(5).parse().ok().filter(|m| (0..=59).contains(m))?;
    let second: i32 = g(6).parse().ok().filter(|s| (0..=59).contains(s))?;
    if !(1..=days_in_month(year, month)).contains(&day) {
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
    Some(Components { year, month, day, hour, minute, second, millisecond })
}

fn parse_zoned(value: &str) -> Option<i64> {
    let c = ZONED_ISO_DATE_TIME.captures(value.trim())?;
    let comp = components(&c)?;
    let offset = parse_offset_ms(c.get(8)?.as_str())?;
    let utc = iso_epoch_day(comp.year, comp.month, comp.day) * MS_DAY
        + comp.hour as i64 * MS_HOUR
        + comp.minute as i64 * MS_MINUTE
        + comp.second as i64 * MS_SECOND
        + comp.millisecond as i64;
    Some(utc - offset)
}

fn parse_local(value: &str) -> Option<i64> {
    use chrono::{Local, NaiveDate, TimeZone};
    let c = LOCAL_ISO_DATE_TIME.captures(value)?;
    let comp = components(&c)?;
    let naive = NaiveDate::from_ymd_opt(comp.year, comp.month as u32, comp.day as u32)?.and_hms_milli_opt(
        comp.hour as u32,
        comp.minute as u32,
        comp.second as u32,
        comp.millisecond as u32,
    )?;
    // java.time LocalDateTime.atZone picks the earlier offset in an overlap and shifts forward in a gap.
    match Local.from_local_datetime(&naive) {
        chrono::LocalResult::Single(t) => Some(t.timestamp_millis()),
        chrono::LocalResult::Ambiguous(a, _) => Some(a.timestamp_millis()),
        chrono::LocalResult::None => Local
            .from_local_datetime(&(naive + chrono::Duration::hours(1)))
            .earliest()
            .map(|t| t.timestamp_millis()),
    }
}

fn parse_offset_ms(value: &str) -> Option<i64> {
    if value == "Z" {
        return Some(0);
    }
    let sign = if value.starts_with('-') { -1 } else { 1 };
    let digits: String = value[1..].chars().filter(|c| *c != ':').collect();
    let hours: i64 = digits.get(0..2)?.parse().ok().filter(|h| (0..=23).contains(h))?;
    let minutes: i64 = digits.get(2..)?.parse().ok().filter(|m| (0..=59).contains(m))?;
    Some(sign * (hours * MS_HOUR + minutes * MS_MINUTE))
}

fn iso_epoch_day_of(date: &str) -> i64 {
    iso_epoch_day(
        date[0..4].parse().unwrap_or(1970),
        date[5..7].parse().unwrap_or(1),
        date[8..10].parse().unwrap_or(1),
    )
}

fn iso_epoch_day(year: i32, month: i32, day: i32) -> i64 {
    let adjusted_year = year as i64 - if month <= 2 { 1 } else { 0 };
    let era = if adjusted_year >= 0 { adjusted_year / 400 } else { (adjusted_year - 399) / 400 };
    let year_of_era = adjusted_year - era * 400;
    let adjusted_month = month as i64 + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * adjusted_month + 2) / 5 + day as i64 - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn days_in_month(year: i32, month: i32) -> i32 {
    match month {
        2 => {
            if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}
