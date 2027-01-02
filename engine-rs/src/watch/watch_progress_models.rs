//! Watch progress and Continue Watching types. Kotlin source: watchprogress/WatchProgressModels.kt.
use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::tracking::WatchProgressSource;
use super::watching_domain::build_playback_video_id;

pub const WATCH_PROGRESS_COMPLETION_PERCENT_THRESHOLD: f32 = 90.0;
pub const WATCH_PROGRESS_SOURCE_LOCAL: &str = "local";
pub const WATCH_PROGRESS_SOURCE_SIMKL_PLAYBACK: &str = "simkl_playback";
pub const WATCH_PROGRESS_SOURCE_MDBLIST_PLAYBACK: &str = "mdblist_playback";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ContinueWatchingSectionStyle { #[default] Card, Wide, Poster }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
pub enum ContinueWatchingSortMode { #[default] DEFAULT, STREAMING_STYLE, SPLIT_UPCOMING }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[allow(non_camel_case_types, clippy::upper_case_acronyms)]
pub enum ContinueWatchingClickAction { #[default] STREAM, DETAILS, DETAILS_FOR_UPCOMING }

fn default_source() -> String { WATCH_PROGRESS_SOURCE_LOCAL.to_string() }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchProgressEntry {
    pub content_type: String,
    pub parent_meta_id: String,
    pub parent_meta_type: String,
    pub video_id: String,
    pub title: String,
    #[serde(default)] pub logo: Option<String>,
    #[serde(default)] pub poster: Option<String>,
    #[serde(default)] pub background: Option<String>,
    #[serde(default)] pub season_number: Option<i32>,
    #[serde(default)] pub episode_number: Option<i32>,
    #[serde(default)] pub episode_title: Option<String>,
    #[serde(default)] pub episode_thumbnail: Option<String>,
    pub last_position_ms: i64,
    pub duration_ms: i64,
    pub last_updated_epoch_ms: i64,
    #[serde(default)] pub provider_name: Option<String>,
    #[serde(default)] pub provider_addon_id: Option<String>,
    #[serde(default)] pub last_stream_title: Option<String>,
    #[serde(default)] pub last_stream_subtitle: Option<String>,
    #[serde(default)] pub pause_description: Option<String>,
    #[serde(default)] pub last_source_url: Option<String>,
    #[serde(default)] pub is_completed: bool,
    #[serde(default)] pub progress_percent: Option<f32>,
    #[serde(default = "default_source")] pub source: String,
    #[serde(default)] pub tracking_provider_id: Option<String>,
    #[serde(default)] pub tracking_provider_item_id: Option<String>,
    #[serde(default)] pub tracking_source_url: Option<String>,
    #[serde(default)] pub progress_key: Option<String>,
    #[serde(default)] pub excluded_next_up_seasons: BTreeSet<i32>,
}

impl WatchProgressEntry {
    pub fn normalized_progress_percent(&self) -> Option<f32> { self.progress_percent.map(|p| p.clamp(0.0, 100.0)) }
    pub fn is_effectively_completed(&self) -> bool {
        // A paused MDBList row is a spot to resume at any percentage; a real watch arrives as history.
        if self.source == WATCH_PROGRESS_SOURCE_MDBLIST_PLAYBACK {
            return self.is_completed;
        }
        self.is_completed
            || self.normalized_progress_percent().map(|p| p >= WATCH_PROGRESS_COMPLETION_PERCENT_THRESHOLD) == Some(true)
            || (self.duration_ms > 0
                && super::watching_domain::is_progress_complete(self.last_position_ms, self.duration_ms, false))
    }
    /// MDBList and Simkl rows keep only a percentage; their position is made from the runtime the
    /// provider lists, so starting there can overshoot a shorter file.
    pub fn is_percent_only_resume(&self) -> bool {
        matches!(self.tracking_provider_id.as_deref(), Some("mdblist" | "simkl"))
            && self.normalized_progress_percent().is_some_and(|p| p > 0.0)
    }
    /// The position the player may start from: none when the row only holds a percentage.
    pub fn player_resume_position_ms(&self) -> i64 {
        if self.is_percent_only_resume() { 0 } else { self.last_position_ms.max(0) }
    }
    /// The percentage to start from when a launch handed over this row's made-up position.
    pub fn percent_only_resume_fraction(&self, position_ms: i64) -> Option<f32> {
        (self.is_percent_only_resume() && position_ms > 0 && position_ms == self.last_position_ms)
            .then(|| self.progress_fraction())
    }
    pub fn progress_fraction(&self) -> f32 {
        if let Some(explicit) = self.normalized_progress_percent() {
            return (explicit / 100.0).clamp(0.0, 1.0);
        }
        if self.duration_ms > 0 {
            (self.last_position_ms as f32 / self.duration_ms as f32).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
    pub fn is_episode(&self) -> bool { self.season_number.is_some() && self.episode_number.is_some() }
    pub fn is_resumable(&self) -> bool { !self.is_effectively_completed() }
    pub fn normalized_completion(&self) -> WatchProgressEntry {
        let completed = self.is_effectively_completed();
        // Preserve the upstream position (completion is derived at the 90% threshold).
        let normalized_position = self.last_position_ms.max(0);
        let normalized_percent = match self.normalized_progress_percent() {
            Some(p) => Some(p),
            None if completed && self.duration_ms <= 0 => Some(100.0),
            None => None,
        };
        WatchProgressEntry {
            last_position_ms: normalized_position,
            is_completed: completed,
            progress_percent: normalized_percent,
            ..self.clone()
        }
    }
    pub fn to_continue_watching_item(&self) -> ContinueWatchingItem {
        let n = self.normalized_completion();
        let cloud_poster = non_blank(n.cloud_library_poster_fallback_url());
        let resolved_poster = non_blank(n.poster.clone()).or(cloud_poster);
        let resolved_background = non_blank(n.background.clone());
        let resolved_thumb = non_blank(n.episode_thumbnail.clone());
        let explicit_fraction = n
            .normalized_progress_percent()
            .filter(|p| self.duration_ms <= 0 && *p > 0.0)
            .map(|p| (p / 100.0).clamp(0.0, 1.0));
        ContinueWatchingItem {
            parent_meta_id: n.parent_meta_id.clone(),
            parent_meta_type: n.parent_meta_type.clone(),
            video_id: n.video_id.clone(),
            title: n.title.clone(),
            subtitle: build_continue_watching_episode_subtitle(n.season_number, n.episode_number, n.episode_title.as_deref()),
            image_url: resolved_thumb.clone().or_else(|| resolved_background.clone()).or_else(|| resolved_poster.clone()),
            logo: non_blank(n.logo.clone()),
            poster: resolved_poster,
            background: resolved_background,
            season_number: n.season_number,
            episode_number: n.episode_number,
            episode_title: non_blank(n.episode_title.clone()),
            episode_thumbnail: resolved_thumb,
            pause_description: non_blank(n.pause_description.clone()),
            resume_position_ms: if explicit_fraction.is_some() { 0 } else { n.last_position_ms },
            resume_progress_fraction: explicit_fraction,
            duration_ms: n.duration_ms,
            progress_fraction: n.progress_fraction(),
            ..Default::default()
        }
    }
    fn cloud_library_poster_fallback_url(&self) -> Option<String> {
        let cloud = crate::library::CLOUD_LIBRARY_CONTENT_TYPE;
        if !self.content_type.eq_ignore_ascii_case(cloud) && !self.parent_meta_type.eq_ignore_ascii_case(cloud) {
            return None;
        }
        crate::library::cloud_library_provider_poster_url(Some(&self.parent_meta_id))
            .or_else(|| crate::library::cloud_library_provider_poster_url(self.provider_addon_id.as_deref()))
    }
    pub fn to_up_next_continue_watching_item(&self, next_episode: &crate::content::MetaVideo) -> ContinueWatchingItem {
        let resolved_poster = non_blank(self.poster.clone());
        let resolved_background = non_blank(self.background.clone());
        let current_thumb = non_blank(self.episode_thumbnail.clone());
        let next_thumb = non_blank(next_episode.thumbnail.clone());
        ContinueWatchingItem {
            parent_meta_id: self.parent_meta_id.clone(),
            parent_meta_type: self.parent_meta_type.clone(),
            video_id: if !next_episode.id.trim().is_empty() {
                next_episode.id.clone()
            } else {
                build_playback_video_id(&self.parent_meta_id, next_episode.season, next_episode.episode, Some(&next_episode.id))
            },
            title: self.title.clone(),
            subtitle: build_continue_watching_episode_subtitle(next_episode.season, next_episode.episode, Some(&next_episode.title)),
            image_url: next_thumb.clone().or(current_thumb).or_else(|| resolved_background.clone()).or_else(|| resolved_poster.clone()),
            logo: non_blank(self.logo.clone()),
            poster: resolved_poster,
            background: resolved_background,
            season_number: next_episode.season,
            episode_number: next_episode.episode,
            episode_title: non_blank(Some(next_episode.title.clone())),
            episode_thumbnail: next_thumb,
            pause_description: non_blank(next_episode.overview.clone()),
            released: non_blank(next_episode.released.clone()),
            is_next_up: true,
            resume_position_ms: 0,
            duration_ms: 0,
            progress_fraction: 0.0,
            ..Default::default()
        }
    }
}

pub(crate) fn non_blank(value: Option<String>) -> Option<String> { value.filter(|v| !v.trim().is_empty()) }

#[derive(Clone, Debug, PartialEq, Default)]
pub struct WatchProgressUiState {
    pub source: WatchProgressSource,
    pub entries: Vec<WatchProgressEntry>,
    pub hidden_content_ids: BTreeSet<String>,
    pub has_loaded_remote_progress: bool,
}

impl WatchProgressUiState {
    /// Secondary compatibility lookup; multiple server rows may share a video id.
    pub fn by_video_id(&self) -> HashMap<String, WatchProgressEntry> {
        let mut groups: HashMap<String, Vec<WatchProgressEntry>> = HashMap::new();
        for e in &self.entries {
            groups.entry(e.video_id.clone()).or_default().push(e.clone());
        }
        groups
            .into_iter()
            .filter_map(|(vid, candidates)| {
                super::watch_progress_repository::resolve_progress_for_video(&candidates, &vid, None, None, None).map(|e| (vid, e))
            })
            .collect()
    }
    pub fn progress_for_video(&self, video_id: &str, parent_meta_id: Option<&str>, season_number: Option<i32>, episode_number: Option<i32>) -> Option<WatchProgressEntry> {
        super::watch_progress_repository::resolve_progress_for_video(&self.entries, video_id, parent_meta_id, season_number, episode_number)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchProgressPlaybackSession {
    pub profile_id: i32,
    pub content_type: String,
    pub parent_meta_id: String,
    pub parent_meta_type: String,
    pub video_id: String,
    pub title: String,
    #[serde(default)] pub logo: Option<String>,
    #[serde(default)] pub poster: Option<String>,
    #[serde(default)] pub background: Option<String>,
    #[serde(default)] pub season_number: Option<i32>,
    #[serde(default)] pub episode_number: Option<i32>,
    #[serde(default)] pub episode_title: Option<String>,
    #[serde(default)] pub episode_thumbnail: Option<String>,
    #[serde(default)] pub provider_name: Option<String>,
    #[serde(default)] pub provider_addon_id: Option<String>,
    #[serde(default)] pub last_stream_title: Option<String>,
    #[serde(default)] pub last_stream_subtitle: Option<String>,
    #[serde(default)] pub pause_description: Option<String>,
    #[serde(default)] pub last_source_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ContinueWatchingItem {
    pub parent_meta_id: String,
    pub parent_meta_type: String,
    pub video_id: String,
    pub title: String,
    pub subtitle: String,
    pub image_url: Option<String>,
    pub logo: Option<String>,
    pub poster: Option<String>,
    pub background: Option<String>,
    pub season_number: Option<i32>,
    pub episode_number: Option<i32>,
    pub episode_title: Option<String>,
    pub episode_thumbnail: Option<String>,
    pub pause_description: Option<String>,
    pub released: Option<String>,
    pub is_next_up: bool,
    pub resume_position_ms: i64,
    pub resume_progress_fraction: Option<f32>,
    pub duration_ms: i64,
    pub progress_fraction: f32,
    pub raw_poster_url: Option<String>,
    pub raw_background_url: Option<String>,
}

impl ContinueWatchingItem {
    /// Cloud files have no catalog entry to track, and unreleased episodes cannot be watched yet.
    pub fn can_mark_watched(&self) -> bool {
        !self.parent_meta_type.eq_ignore_ascii_case(crate::library::CLOUD_LIBRARY_CONTENT_TYPE)
            && (!self.is_next_up
                || super::watching_domain::is_released_by(self.released.as_deref(), true, super::release_date::now_epoch_ms()))
    }
    /// Same shape as the details screen builds, so tracker sync takes the same path.
    pub fn to_watched_item(&self, marked_at_epoch_ms: i64) -> crate::watch::WatchedItem {
        crate::watch::WatchedItem {
            id: self.parent_meta_id.clone(),
            r#type: self.parent_meta_type.clone(),
            name: self.episode_title.clone().filter(|t| !t.trim().is_empty()).unwrap_or_else(|| self.title.clone()),
            poster: self.episode_thumbnail.clone().or_else(|| self.background.clone()).or_else(|| self.poster.clone()),
            release_info: None,
            season: self.season_number,
            episode: self.episode_number,
            video_id: Some(self.video_id.clone()),
            tracking_provider_id: None,
            tracking_provider_item_id: None,
            tracking_source_url: None,
            marked_at_epoch_ms,
        }
    }
}

/// Also the saved and account-synced form: the field names must stay.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ContinueWatchingPreferencesUiState {
    pub is_visible: bool,
    pub style: ContinueWatchingSectionStyle,
    pub up_next_from_furthest_episode: bool,
    #[serde(rename = "use_episode_thumbnails_in_cw")] pub use_episode_thumbnails: bool,
    #[serde(rename = "show_unaired_next_up")] pub show_unaired_next_up: bool,
    #[serde(rename = "blur_continue_watching_next_up")] pub blur_next_up: bool,
    pub dismissed_next_up_keys: BTreeSet<String>,
    pub show_resume_prompt_on_launch: bool,
    #[serde(rename = "sort_mode")] pub sort_mode: ContinueWatchingSortMode,
    #[serde(rename = "click_action")] pub click_action: ContinueWatchingClickAction,
}

impl Default for ContinueWatchingPreferencesUiState {
    fn default() -> Self {
        Self {
            is_visible: true, style: ContinueWatchingSectionStyle::Card, up_next_from_furthest_episode: true,
            use_episode_thumbnails: true, show_unaired_next_up: true, blur_next_up: false,
            dismissed_next_up_keys: BTreeSet::new(), show_resume_prompt_on_launch: true,
            sort_mode: ContinueWatchingSortMode::DEFAULT, click_action: ContinueWatchingClickAction::STREAM,
        }
    }
}

pub fn build_continue_watching_episode_subtitle(season_number: Option<i32>, episode_number: Option<i32>, episode_title: Option<&str>) -> String {
    let code = super::release_date::localized_season_episode_code(season_number, episode_number);
    let title = super::release_date::localized_episode_title(episode_title, episode_number);
    [code, title].into_iter().flatten().collect::<Vec<_>>().join(" \u{2022} ")
}

#[cfg(test)]
mod percent_only_resume_tests {
    use super::*;

    #[test]
    fn only_percentage_providers_start_from_the_percentage() {
        let mut entry: WatchProgressEntry = serde_json::from_value(serde_json::json!({
            "contentType": "movie", "parentMetaId": "tt1", "parentMetaType": "movie", "videoId": "tt1",
            "title": "Film", "lastPositionMs": 60_000, "durationMs": 120_000, "lastUpdatedEpochMs": 1,
            "progressPercent": 50.0, "trackingProviderId": "simkl"
        }))
        .unwrap();
        assert_eq!(entry.player_resume_position_ms(), 0);
        assert_eq!(entry.percent_only_resume_fraction(60_000), Some(0.5));
        assert_eq!(entry.percent_only_resume_fraction(10_000), None);
        entry.tracking_provider_id = None;
        assert_eq!(entry.player_resume_position_ms(), 60_000);
        assert_eq!(entry.percent_only_resume_fraction(60_000), None);
    }
}
