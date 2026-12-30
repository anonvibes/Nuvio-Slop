//! Port of watchprogress/ContinueWatchingPreferences*, ResumePrompt*, ContinueWatchingEnrichment*,
//! AirDateUtils, CurrentDateProvider, WatchProgressClock, TrackingProviderRefreshCoordinator (interfaces).
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::{Core, StateFlow};
use crate::tracking::WatchProgressSource;
use super::watch_progress_models::*;

/// Kotlin `object ContinueWatchingPreferencesRepository`.
pub struct ContinueWatchingPreferencesRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<ContinueWatchingPreferencesUiState>,
}
impl ContinueWatchingPreferencesRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, ui_state: StateFlow::new(Default::default()) } }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn set_visible(&self, is_visible: bool) { todo!() }
    pub fn set_style(&self, style: ContinueWatchingSectionStyle) { todo!() }
    pub fn set_up_next_from_furthest_episode(&self, enabled: bool) { todo!() }
    pub fn set_use_episode_thumbnails(&self, enabled: bool) { todo!() }
    pub fn set_show_unaired_next_up(&self, enabled: bool) { todo!() }
    pub fn set_blur_next_up(&self, enabled: bool) { todo!() }
    pub fn add_dismissed_next_up_key(&self, key: &str) { todo!() }
    pub fn set_show_resume_prompt_on_launch(&self, enabled: bool) { todo!() }
    pub fn set_sort_mode(&self, mode: ContinueWatchingSortMode) { todo!() }
    pub fn set_click_action(&self, action: ContinueWatchingClickAction) { todo!() }
    pub fn remove_dismissed_next_up_keys_for_content(&self, content_id: &str) { todo!() }
}

/// Kotlin `object ResumePromptRepository`.
pub struct ResumePromptRepository { #[allow(dead_code)] core: Arc<Core> }
impl ResumePromptRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn mark_player_entered(&self, video_id: &str) { todo!() }
    pub fn mark_player_exited_normally(&self) { todo!() }
    pub async fn consume_resume_prompt(&self) -> Option<ContinueWatchingItem> { todo!() }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedNextUpItem {
    pub content_id: String,
    pub content_type: String,
    pub name: String,
    #[serde(default)] pub poster: Option<String>,
    #[serde(default)] pub backdrop: Option<String>,
    #[serde(default)] pub logo: Option<String>,
    pub video_id: String,
    #[serde(default)] pub season: Option<i32>,
    #[serde(default)] pub episode: Option<i32>,
    #[serde(default)] pub episode_title: Option<String>,
    #[serde(default)] pub episode_thumbnail: Option<String>,
    #[serde(default)] pub pause_description: Option<String>,
    #[serde(default)] pub released: Option<String>,
    #[serde(default = "yes")] pub has_aired: bool,
    pub last_watched: i64,
    pub sort_timestamp: i64,
    #[serde(default)] pub seed_season: Option<i32>,
    #[serde(default)] pub seed_episode: Option<i32>,
    #[serde(default)] pub is_release_alert: bool,
    #[serde(default)] pub is_new_season_release: bool,
}
fn yes() -> bool { true }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedInProgressItem {
    pub content_id: String,
    pub content_type: String,
    pub name: String,
    #[serde(default)] pub poster: Option<String>,
    #[serde(default)] pub backdrop: Option<String>,
    #[serde(default)] pub logo: Option<String>,
    pub video_id: String,
    #[serde(default)] pub season: Option<i32>,
    #[serde(default)] pub episode: Option<i32>,
    #[serde(default)] pub episode_title: Option<String>,
    #[serde(default)] pub episode_thumbnail: Option<String>,
    #[serde(default)] pub pause_description: Option<String>,
    pub position: i64,
    pub duration: i64,
    pub last_watched: i64,
    #[serde(default)] pub progress_percent: Option<f32>,
    #[serde(default)] pub progress_key: Option<String>,
}
impl CachedInProgressItem {
    pub fn resolved_progress_key(&self) -> String { todo!() }
}

/// Kotlin `object ContinueWatchingEnrichmentCache`.
pub struct ContinueWatchingEnrichmentCache {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub generation: StateFlow<i32>,
}
impl ContinueWatchingEnrichmentCache {
    pub fn new(core: Arc<Core>) -> Self { Self { core, generation: StateFlow::new(0) } }
    pub fn warm(&self, profile_id: i32) { todo!() }
    pub fn get_next_up_snapshot(&self, profile_id: i32, source: &WatchProgressSource) -> Vec<CachedNextUpItem> { todo!() }
    pub fn get_in_progress_snapshot(&self, profile_id: i32, source: &WatchProgressSource) -> Vec<CachedInProgressItem> { todo!() }
    pub fn get_snapshots(&self, profile_id: i32, source: &WatchProgressSource) -> (Vec<CachedNextUpItem>, Vec<CachedInProgressItem>) { todo!() }
    pub fn save_snapshots(&self, profile_id: i32, source: &WatchProgressSource, generation: i32, next_up: Vec<CachedNextUpItem>, in_progress: Vec<CachedInProgressItem>, force: bool) -> bool { todo!() }
    pub fn invalidate(&self, profile_id: i32, source: Option<&WatchProgressSource>) { todo!() }
    pub fn clear_all(&self, profile_id: i32) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn continue_watching_enrichment_storage_key(profile_id: i32, source: &WatchProgressSource) -> String { todo!() }
    pub fn legacy_storage_key(profile_id: i32) -> String { todo!() }
}

// AirDateUtils.kt
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ReleaseAlertState { pub is_release_alert: bool, pub is_new_season_release: bool }
pub fn parse_release_date_to_epoch_ms(raw: Option<&str>) -> Option<i64> { todo!() }
/// Kotlin defaults: release_epoch_ms = parse(released_iso), now_epoch_ms = WatchProgressClock.now.
pub fn calculate_release_alert_state(seed_last_updated_epoch_ms: i64, seed_season_number: Option<i32>, next_season_number: Option<i32>, released_iso: Option<&str>, release_epoch_ms: Option<i64>, now_epoch_ms: i64) -> ReleaseAlertState { todo!() }

/// Kotlin `object WatchProgressClock`.
pub struct WatchProgressClock;
impl WatchProgressClock { pub fn now_epoch_ms() -> i64 { crate::core::time::now_millis() } }

/// Kotlin `expect object CurrentDateProvider` (desktop: local date, ISO yyyy-MM-dd).
pub struct CurrentDateProvider;
impl CurrentDateProvider { pub fn today_iso_date() -> String { todo!() } }

/// TrackingProviderRefreshCoordinator.kt `coordinateTrackingProviderRefresh`.
pub async fn coordinate_tracking_provider_refresh<R, A, F>(
    provider_id: crate::tracking::TrackingProviderId,
    refresh_provider: R,
    active_provider_id: impl Fn() -> Option<crate::tracking::TrackingProviderId>,
    refresh_active_read_models: A,
) -> bool
where
    R: std::future::Future<Output = bool>,
    A: FnOnce() -> F,
    F: std::future::Future<Output = bool>,
{
    todo!()
}
