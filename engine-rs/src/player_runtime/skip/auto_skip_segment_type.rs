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

#[cfg(test)]
mod tests {
    //! AutoSkipSegmentTypeTest.kt
    use super::*;
    use crate::player_runtime::skip::{internal_skip_action, InternalSkipAction};

    fn interval(start_time: f64, end_time: f64, r#type: &str) -> SkipInterval {
        SkipInterval { start_time, end_time, r#type: r#type.to_string(), provider: "introdb".to_string() }
    }

    #[test]
    fn maps_supported_interval_aliases() {
        use AutoSkipSegmentType as T;
        assert_eq!(T::from_skip_interval_type("opening"), Some(T::Intro));
        assert_eq!(T::from_skip_interval_type("mixed-op"), Some(T::Intro));
        assert_eq!(T::from_skip_interval_type("recap"), Some(T::Recap));
        assert_eq!(T::from_skip_interval_type("ending"), Some(T::Outro));
        assert_eq!(T::from_skip_interval_type("credits"), Some(T::Outro));
        assert_eq!(T::from_skip_interval_type("preview"), None);
    }

    #[test]
    fn the_interval_key_holds_provider_type_and_bounds() {
        assert_eq!(auto_skip_key(&interval(12.5, 96.0, "intro")), "introdb:intro:12.5:96.0");
    }

    #[test]
    fn resumed_playback_consumes_only_intervals_already_passed() {
        let intro = interval(0.0, 90.0, "intro");
        let outro = interval(1_200.0, 1_260.0, "outro");
        let completed = auto_skip_keys_completed_by(&[intro.clone(), outro], 600_000);
        assert_eq!(completed, HashSet::from([auto_skip_key(&intro)]));
        assert!(auto_skip_keys_completed_by(&[intro], 0).is_empty());
    }

    #[test]
    fn movie_credits_skip_to_the_post_credits_scene() {
        let credits = interval(900.0, 960.0, "movie-credits");
        let scene = interval(970.0, 1_000.0, "post-credits");
        let both = [credits.clone(), scene.clone()];
        assert!(should_auto_skip(&credits, &HashSet::from([AutoSkipSegmentType::MovieCredits])));
        assert!(!should_auto_skip(&credits, &HashSet::from([AutoSkipSegmentType::Outro])));
        assert_eq!(
            internal_skip_action(&credits, &both, 1_020_000),
            Some(InternalSkipAction { target_ms: 970_000, skips_to_post_credits: true })
        );
        assert_eq!(internal_skip_action(&scene, &both, 1_020_000), None);
        let every: HashSet<AutoSkipSegmentType> = AutoSkipSegmentType::ENTRIES.into_iter().collect();
        assert!(!should_auto_skip(&scene, &every));
    }

    #[test]
    fn seeking_back_into_credits_consumes_the_interval() {
        let credits = interval(900.0, 960.0, "movie-credits");
        let both = [credits.clone(), interval(970.0, 1_000.0, "post-credits")];
        assert_eq!(intervals_at_seek_positions(&both, 980_000, 930_000), vec![credits]);
        assert!(intervals_at_seek_positions(&both, 980_000, 990_000).is_empty());
    }
}
