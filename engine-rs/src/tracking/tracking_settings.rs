//! Port of features/tracking/TrackingSettings.kt + TrackingSettingsStorage(.desktop).kt (interfaces only).
//! Store "nuvio_trakt_settings", key profile_key("trakt_settings", profile) (names predate the Trakt removal).
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::{Core, StateFlow};
use crate::library::LibrarySourceMode;

use super::simkl::{SimklAnimeIdPreference, DEFAULT_SIMKL_ANIME_ID_PREFERENCE};
use super::tracking_provider::TrackingProviderId;
use super::tracking_sources::{WatchProgressSource, DEFAULT_LIBRARY_SOURCE_MODE, DEFAULT_WATCH_PROGRESS_SOURCE};

pub const TRACKING_SETTINGS_STORE: &str = "nuvio_trakt_settings";
pub const TRACKING_SETTINGS_KEY: &str = "trakt_settings";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MoreLikeThisSourcePreference { Tmdb, Simkl }
impl MoreLikeThisSourcePreference {
    pub fn name(&self) -> &'static str { match self { Self::Tmdb => "TMDB", Self::Simkl => "SIMKL" } }
    pub fn from_storage(_value: Option<&str>) -> MoreLikeThisSourcePreference { todo!() }
}
pub const DEFAULT_MORE_LIKE_THIS_SOURCE: MoreLikeThisSourcePreference = MoreLikeThisSourcePreference::Tmdb;

#[derive(Clone, Debug, PartialEq)]
pub struct TrackingSettingsUiState {
    pub watch_progress_source: WatchProgressSource,
    pub library_source_mode: LibrarySourceMode,
    pub more_like_this_source: MoreLikeThisSourcePreference,
    pub simkl_anime_id_preference: SimklAnimeIdPreference,
    pub rating_source: Option<TrackingProviderId>,
}
impl Default for TrackingSettingsUiState {
    fn default() -> Self {
        Self {
            watch_progress_source: DEFAULT_WATCH_PROGRESS_SOURCE,
            library_source_mode: DEFAULT_LIBRARY_SOURCE_MODE,
            more_like_this_source: DEFAULT_MORE_LIKE_THIS_SOURCE,
            simkl_anime_id_preference: DEFAULT_SIMKL_ANIME_ID_PREFERENCE,
            rating_source: None,
        }
    }
}

/// On-disk payload (Kotlin private `StoredTrackingSettings`), byte-compatible JSON.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredTrackingSettings {
    #[serde(default)] pub watch_progress_source: Option<String>,
    #[serde(default = "default_days_cap")] pub continue_watching_days_cap: i32,
    #[serde(default)] pub library_source_mode: Option<String>,
    #[serde(default)] pub more_like_this_source: Option<String>,
    #[serde(default)] pub simkl_anime_id_preference: Option<String>,
    #[serde(default)] pub rating_source: Option<String>,
}
fn default_days_cap() -> i32 { 60 }

/// Kotlin `object TrackingSettingsRepository`; `app.tracking.tracking_settings_repository`.
pub struct TrackingSettingsRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<TrackingSettingsUiState>,
}
impl TrackingSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, ui_state: StateFlow::new(TrackingSettingsUiState::default()) } }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    /// Kotlin default `profileId = ProfileRepository.activeProfileId` -> pass None.
    pub fn set_watch_progress_source(&self, _source: WatchProgressSource, _profile_id: Option<i32>) { todo!() }
    pub fn set_library_source_mode(&self, _mode: LibrarySourceMode) { todo!() }
    pub fn set_more_like_this_source(&self, _source: MoreLikeThisSourcePreference) { todo!() }
    pub fn set_simkl_anime_id_preference(&self, _preference: SimklAnimeIdPreference) { todo!() }
    pub fn set_rating_source(&self, _source: Option<TrackingProviderId>) { todo!() }
}

/// Kotlin `TrackingSettingsStorage` (desktop actual).
pub struct TrackingSettingsStorage;
impl TrackingSettingsStorage {
    pub fn load_payload(_core: &Core) -> Option<String> { todo!() }
    pub fn save_payload(_core: &Core, _payload: &str) { todo!() }
}
