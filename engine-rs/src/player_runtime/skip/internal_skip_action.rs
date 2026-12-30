//! Port of `features/player/skip/InternalSkipAction.kt`.

use crate::watch::is_short_placeholder_duration;

use super::player_next_episode_rules::OUTRO_SEGMENT_TYPES;
use super::skip_models::SkipInterval;

pub const POST_CREDITS_GAP_MS: i64 = 5_000;

#[derive(Clone, Debug, PartialEq)]
pub struct InternalSkipAction {
    pub target_ms: i64,
    pub skips_to_post_credits: bool,
}

/// Kotlin `SkipInterval.internalSkipAction(intervals, durationMs)` (Kotlin default `durationMs = 0`).
pub fn internal_skip_action(interval: &SkipInterval, intervals: &[SkipInterval], duration_ms: i64) -> Option<InternalSkipAction> {
    if is_short_placeholder_duration(duration_ms) {
        return None;
    }
    let normalized_type = interval.r#type.trim().to_lowercase();
    if normalized_type == "post-credits" {
        return None;
    }
    let is_movie_credits = normalized_type == "movie-credits";
    // Episode providers may use Double.MAX_VALUE as an open-ended segment sentinel.
    if is_movie_credits && !has_valid_seek_times(interval) {
        return None;
    }
    // Repository intervals (including post-credits) remain intact for external players.
    let can_have_post_credits = is_movie_credits || OUTRO_SEGMENT_TYPES.contains(&normalized_type.as_str());
    let scene = if can_have_post_credits {
        intervals
            .iter()
            .filter(|it| {
                it.r#type.trim().to_lowercase() == "post-credits"
                    && has_valid_seek_times(it)
                    && it.start_time >= interval.end_time
                    && (duration_ms <= 0 || it.start_time < duration_ms as f64 / 1000.0)
            })
            .fold(None::<&SkipInterval>, |best, it| match best {
                Some(b) if b.start_time <= it.start_time => Some(b),
                _ => Some(it),
            })
    } else {
        None
    };
    let has_post_credits_tail = can_have_post_credits
        && has_valid_seek_times(interval)
        && duration_ms > 0
        && duration_ms - (interval.end_time * 1000.0) as i64 > POST_CREDITS_GAP_MS;
    Some(InternalSkipAction {
        target_ms: (scene.map(|s| s.start_time).unwrap_or(interval.end_time) * 1000.0) as i64,
        skips_to_post_credits: scene.is_some() || has_post_credits_tail,
    })
}

fn has_valid_seek_times(interval: &SkipInterval) -> bool {
    interval.start_time.is_finite()
        && interval.end_time.is_finite()
        && interval.start_time >= 0.0
        && interval.end_time > interval.start_time
        && interval.end_time * 1000.0 < i64::MAX as f64
}
