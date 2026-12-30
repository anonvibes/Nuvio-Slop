//! Port of watchprogress/WatchProgressModels.kt (interfaces; bodies in stage 2).
use std::collections::{BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

use crate::tracking::WatchProgressSource;

pub const WATCH_PROGRESS_COMPLETION_PERCENT_THRESHOLD: f32 = 90.0;
pub const WATCH_PROGRESS_SOURCE_LOCAL: &str = "local";
pub const WATCH_PROGRESS_SOURCE_SIMKL_PLAYBACK: &str = "simkl_playback";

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
    pub fn tracking_content_id(&self) -> &str { &self.parent_meta_id }
    pub fn normalized_progress_percent(&self) -> Option<f32> { todo!() }
    pub fn is_effectively_completed(&self) -> bool { todo!() }
    pub fn progress_fraction(&self) -> f32 { todo!() }
    pub fn is_episode(&self) -> bool { todo!() }
    pub fn is_resumable(&self) -> bool { todo!() }
    pub fn normalized_completion(&self) -> WatchProgressEntry { todo!() }
    pub fn to_continue_watching_item(&self) -> ContinueWatchingItem { todo!() }
    pub fn to_up_next_continue_watching_item(&self, next_episode: &crate::content::MetaVideo) -> ContinueWatchingItem { todo!() }
}

#[derive(Clone, Debug, PartialEq)]
pub struct WatchProgressUiState {
    pub source: WatchProgressSource,
    pub entries: Vec<WatchProgressEntry>,
    pub hidden_content_ids: BTreeSet<String>,
    pub has_loaded_remote_progress: bool,
}

impl Default for WatchProgressUiState {
    fn default() -> Self {
        Self { source: WatchProgressSource::default(), entries: Vec::new(), hidden_content_ids: BTreeSet::new(), has_loaded_remote_progress: false }
    }
}

impl WatchProgressUiState {
    pub fn by_progress_key(&self) -> HashMap<String, WatchProgressEntry> { todo!() }
    pub fn by_video_id(&self) -> HashMap<String, WatchProgressEntry> { todo!() }
    pub fn by_video_id_for_content(&self, parent_meta_id: &str) -> HashMap<String, WatchProgressEntry> { todo!() }
    pub fn progress_for_video(&self, video_id: &str, parent_meta_id: Option<&str>, season_number: Option<i32>, episode_number: Option<i32>) -> Option<WatchProgressEntry> { todo!() }
    pub fn continue_watching_entries(&self) -> Vec<WatchProgressEntry> { todo!() }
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
    pub next_up_seed_season_number: Option<i32>,
    pub next_up_seed_episode_number: Option<i32>,
    pub resume_position_ms: i64,
    pub resume_progress_fraction: Option<f32>,
    pub duration_ms: i64,
    pub progress_fraction: f32,
    pub is_release_alert: bool,
    pub is_new_season_release: bool,
    pub raw_poster_url: Option<String>,
    pub raw_background_url: Option<String>,
    pub shuffle_playback: bool,
    pub is_watched: bool,
}

impl ContinueWatchingItem {
    pub fn can_mark_watched(&self) -> bool { todo!() }
    pub fn to_watched_item(&self, marked_at_epoch_ms: i64) -> crate::watch::WatchedItem { todo!() }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ContinueWatchingPreferencesUiState {
    pub is_visible: bool,
    pub style: ContinueWatchingSectionStyle,
    pub up_next_from_furthest_episode: bool,
    pub use_episode_thumbnails: bool,
    pub show_unaired_next_up: bool,
    pub blur_next_up: bool,
    pub dismissed_next_up_keys: BTreeSet<String>,
    pub show_resume_prompt_on_launch: bool,
    pub sort_mode: ContinueWatchingSortMode,
    pub click_action: ContinueWatchingClickAction,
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

pub fn next_up_dismiss_key(content_id: &str, _season_number: Option<i32>, _episode_number: Option<i32>) -> String { content_id.trim().to_string() }
pub fn build_continue_watching_episode_subtitle(season_number: Option<i32>, episode_number: Option<i32>, episode_title: Option<&str>) -> String { todo!() }
pub fn build_playback_video_id(parent_meta_id: &str, season_number: Option<i32>, episode_number: Option<i32>, fallback_video_id: Option<&str>) -> String { todo!() }
