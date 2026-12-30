//! Port of `features/player/skip/PlayerNextEpisodeRules.kt` (stateless).

use crate::content::MetaVideo;

use super::skip_models::{NextEpisodeThresholdMode, SkipInterval};

pub fn resolve_next_episode(videos: &[MetaVideo], current_season: Option<i32>, current_episode: Option<i32>) -> Option<MetaVideo> {
    let _ = (videos, current_season, current_episode);
    todo!()
}

pub fn should_show_next_episode_card(
    position_ms: i64,
    duration_ms: i64,
    skip_intervals: &[SkipInterval],
    threshold_mode: NextEpisodeThresholdMode,
    threshold_percent: f32,
    threshold_minutes_before_end: f32,
) -> bool {
    let _ = (position_ms, duration_ms, skip_intervals, threshold_mode, threshold_percent, threshold_minutes_before_end);
    todo!()
}

pub fn post_credits_skip_start_ms(skip_intervals: &[SkipInterval], duration_ms: i64) -> Option<i64> {
    let _ = (skip_intervals, duration_ms);
    todo!()
}

pub fn has_episode_aired(raw: Option<&str>) -> bool {
    let _ = raw;
    todo!()
}
