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
        match self {
            Self::Intro => "intro",
            Self::Recap => "recap",
            Self::Outro => "outro",
            Self::MovieCredits => "movie-credits",
        }
    }

    pub fn from_stored_value(value: &str) -> Option<AutoSkipSegmentType> {
        Self::ENTRIES.iter().copied().find(|it| it.stored_value() == value)
    }

    pub fn from_skip_interval_type(r#type: &str) -> Option<AutoSkipSegmentType> {
        match r#type.trim().to_lowercase().as_str() {
            "op" | "opening" | "mixed-op" | "intro" => Some(Self::Intro),
            "recap" => Some(Self::Recap),
            "ed" | "ending" | "mixed-ed" | "outro" | "credits" => Some(Self::Outro),
            "movie-credits" => Some(Self::MovieCredits),
            _ => None,
        }
    }
}

/// Kotlin `Double.toString()`: always one fraction digit, scientific (`1.0E7`) outside [1e-3, 1e7).
pub(crate) fn kotlin_double_string(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity".to_string() } else { "-Infinity".to_string() };
    }
    let abs = value.abs();
    if value == 0.0 || (1e-3..1e7).contains(&abs) {
        // `{:?}` gives the shortest round-trip form with a ".0" for whole numbers.
        return format!("{:?}", value);
    }
    let sci = format!("{:e}", value);
    let (mantissa, exponent) = sci.split_once('e').unwrap_or((sci.as_str(), "0"));
    let mantissa = if mantissa.contains('.') { mantissa.to_string() } else { format!("{mantissa}.0") };
    format!("{mantissa}E{exponent}")
}

/// Kotlin `SkipInterval.autoSkipKey()`.
pub fn auto_skip_key(interval: &SkipInterval) -> String {
    format!(
        "{}:{}:{}:{}",
        interval.provider,
        interval.r#type,
        kotlin_double_string(interval.start_time),
        kotlin_double_string(interval.end_time)
    )
}

/// Kotlin `List<SkipInterval>.autoSkipKeysCompletedBy(positionMs)`.
pub fn auto_skip_keys_completed_by(intervals: &[SkipInterval], position_ms: i64) -> HashSet<String> {
    if position_ms <= 0 {
        return HashSet::new();
    }
    intervals
        .iter()
        .filter(|interval| interval.end_time * 1000.0 <= position_ms as f64)
        .map(auto_skip_key)
        .collect()
}

/// Kotlin `SkipInterval.shouldAutoSkip(selectedTypes)`.
pub fn should_auto_skip(interval: &SkipInterval, selected_types: &HashSet<AutoSkipSegmentType>) -> bool {
    interval.start_time.is_finite()
        && interval.end_time.is_finite()
        && interval.start_time >= 0.0
        && interval.end_time > interval.start_time
        && AutoSkipSegmentType::from_skip_interval_type(&interval.r#type)
            .map(|t| selected_types.contains(&t))
            .unwrap_or(false)
}

/// Kotlin `List<SkipInterval>.intervalsAtSeekPositions(fromMs, toMs)`.
pub fn intervals_at_seek_positions(intervals: &[SkipInterval], from_ms: i64, to_ms: i64) -> Vec<SkipInterval> {
    intervals
        .iter()
        .filter(|interval| {
            AutoSkipSegmentType::from_skip_interval_type(&interval.r#type).is_some()
                && [from_ms, to_ms].iter().any(|&position| {
                    let seconds = position as f64 / 1000.0;
                    seconds >= interval.start_time && seconds < interval.end_time
                })
        })
        .cloned()
        .collect()
}
