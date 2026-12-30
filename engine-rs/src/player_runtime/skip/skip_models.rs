//! Port of `features/player/skip/SkipModels.kt`.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq)]
pub struct SkipInterval {
    pub start_time: f64,
    pub end_time: f64,
    pub r#type: String,
    pub provider: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct NextEpisodeInfo {
    pub video_id: String,
    pub season: i32,
    pub episode: i32,
    pub title: String,
    pub thumbnail: Option<String>,
    pub overview: Option<String>,
    pub released: Option<String>,
    pub has_aired: bool,
    pub is_watched: bool,
    pub unaired_message: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NextEpisodeThresholdMode {
    #[serde(rename = "PERCENTAGE")]
    Percentage,
    #[serde(rename = "MINUTES_BEFORE_END")]
    MinutesBeforeEnd,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IntroDbSegmentsResponse {
    #[serde(default)]
    pub intro: Option<IntroDbSegment>,
    #[serde(default)]
    pub recap: Option<IntroDbSegment>,
    #[serde(default)]
    pub outro: Option<IntroDbSegment>,
    #[serde(rename = "post_credits", default)]
    pub post_credits: Option<IntroDbSegment>,
}

impl IntroDbSegmentsResponse {
    /// Kotlin `IntroDbSegmentsResponse.movieSkipIntervals()`.
    pub fn movie_skip_intervals(&self) -> Vec<SkipInterval> {
        let credits = movie_interval_or_null(self.outro.as_ref(), "movie-credits");
        let scene = movie_interval_or_null(self.post_credits.as_ref(), "post-credits");
        // End-credit skipping must stop before the post-credits scene, even if data overlaps.
        let safe_credits = match (&credits, &scene) {
            (Some(c), Some(sc)) if sc.start_time < c.end_time && sc.end_time > c.start_time => {
                let trimmed = SkipInterval { end_time: sc.start_time, ..c.clone() };
                if trimmed.end_time > trimmed.start_time { Some(trimmed) } else { None }
            }
            _ => credits,
        };
        safe_credits.into_iter().chain(scene).collect()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct IntroDbSegment {
    #[serde(rename = "start_sec", default)]
    pub start_sec: Option<f64>,
    #[serde(rename = "end_sec", default)]
    pub end_sec: Option<f64>,
    #[serde(rename = "start_ms", default)]
    pub start_ms: Option<i64>,
    #[serde(rename = "end_ms", default)]
    pub end_ms: Option<i64>,
}

/// Kotlin `IntroDbSegment?.movieIntervalOrNull(type)`.
pub fn movie_interval_or_null(segment: Option<&IntroDbSegment>, r#type: &str) -> Option<SkipInterval> {
    let segment = segment?;
    let start = segment.start_sec.or_else(|| segment.start_ms.map(|ms| ms as f64 / 1000.0))?;
    let end = segment.end_sec.or_else(|| segment.end_ms.map(|ms| ms as f64 / 1000.0))?;
    if !start.is_finite() || !end.is_finite() || start < 0.0 || end <= start {
        return None;
    }
    Some(SkipInterval { start_time: start, end_time: end, r#type: r#type.to_string(), provider: "introdb".to_string() })
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SubmitIntroRequest {
    #[serde(rename = "imdb_id")]
    pub imdb_id: String,
    pub season: i32,
    pub episode: i32,
    #[serde(rename = "start_sec")]
    pub start_sec: f64,
    #[serde(rename = "end_sec")]
    pub end_sec: f64,
    #[serde(rename = "start_ms")]
    pub start_ms: i64,
    #[serde(rename = "end_ms")]
    pub end_ms: i64,
    #[serde(rename = "segment_type")]
    pub segment_type: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AniSkipResponse {
    #[serde(default)]
    pub found: bool,
    #[serde(default)]
    pub results: Option<Vec<AniSkipResult>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AniSkipResult {
    pub interval: AniSkipInterval,
    #[serde(rename = "skipType")]
    pub skip_type: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AniSkipInterval {
    #[serde(rename = "startTime")]
    pub start_time: f64,
    #[serde(rename = "endTime")]
    pub end_time: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AnimeSkipGraphqlResponse {
    #[serde(default)]
    pub data: Option<AnimeSkipData>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AnimeSkipData {
    #[serde(rename = "findShowsByExternalId", default)]
    pub find_shows_by_external_id: Option<Vec<AnimeSkipShow>>,
    #[serde(rename = "findEpisodesByShowId", default)]
    pub find_episodes_by_show_id: Option<Vec<AnimeSkipEpisode>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimeSkipShow {
    pub id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AnimeSkipEpisode {
    #[serde(default)]
    pub number: Option<String>,
    #[serde(rename = "baseDuration", default)]
    pub base_duration: Option<f64>,
    #[serde(default)]
    pub timestamps: Option<Vec<AnimeSkipTimestamp>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimeSkipTimestamp {
    pub at: f64,
    pub r#type: AnimeSkipTimestampType,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnimeSkipTimestampType {
    pub name: String,
}
