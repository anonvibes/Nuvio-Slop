//! Port of `features/player/skip/PlayerNextEpisodeRules.kt` (stateless).

use crate::content::MetaVideo;
use crate::core::time::episode_release::parse_episode_release_epoch_ms;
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
        if let Some(release) = parse_episode_release_epoch_ms(Some(value)) {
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
