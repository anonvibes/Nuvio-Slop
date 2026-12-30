//! Port of `features/player/skip/AutoSkipSegmentType.kt`.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::skip_models::SkipInterval;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AutoSkipSegmentType {
    #[serde(rename = "intro")]
    Intro,
    #[serde(rename = "recap")]
    Recap,
    #[serde(rename = "outro")]
    Outro,
    #[serde(rename = "movie-credits")]
    MovieCredits,
}

impl AutoSkipSegmentType {
    pub const ENTRIES: [AutoSkipSegmentType; 4] = [Self::Intro, Self::Recap, Self::Outro, Self::MovieCredits];

    pub fn stored_value(&self) -> &'static str {
        todo!()
    }

    pub fn from_stored_value(value: &str) -> Option<AutoSkipSegmentType> {
        let _ = value;
        todo!()
    }

    pub fn from_skip_interval_type(r#type: &str) -> Option<AutoSkipSegmentType> {
        let _ = r#type;
        todo!()
    }
}

/// Kotlin `SkipInterval.autoSkipKey()`.
pub fn auto_skip_key(interval: &SkipInterval) -> String {
    let _ = interval;
    todo!()
}

/// Kotlin `List<SkipInterval>.autoSkipKeysCompletedBy(positionMs)`.
pub fn auto_skip_keys_completed_by(intervals: &[SkipInterval], position_ms: i64) -> HashSet<String> {
    let _ = (intervals, position_ms);
    todo!()
}

/// Kotlin `SkipInterval.shouldAutoSkip(selectedTypes)`.
pub fn should_auto_skip(interval: &SkipInterval, selected_types: &HashSet<AutoSkipSegmentType>) -> bool {
    let _ = (interval, selected_types);
    todo!()
}

/// Kotlin `List<SkipInterval>.intervalsAtSeekPositions(fromMs, toMs)`.
pub fn intervals_at_seek_positions(intervals: &[SkipInterval], from_ms: i64, to_ms: i64) -> Vec<SkipInterval> {
    let _ = (intervals, from_ms, to_ms);
    todo!()
}
