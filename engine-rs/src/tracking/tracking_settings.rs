//! Port of features/tracking/TrackingSettings.kt + TrackingSettingsStorage(.desktop).kt.
//! Store "nuvio_trakt_settings", key profile_key("trakt_settings", profile) (names predate the Trakt removal).
use std::sync::Arc;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::core::storage::profile_key;
use crate::core::{Core, StateFlow};
use crate::library::LibrarySourceMode;

use super::simkl::{SimklAnimeIdPreference, SimklRewatchMode, DEFAULT_SIMKL_ANIME_ID_PREFERENCE};
use super::tracking_provider::TrackingProviderId;
use super::tracking_reads::TrackingRefreshIntent;
use super::tracking_sources::{
    library_source_mode_from_storage, WatchProgressSource, DEFAULT_LIBRARY_SOURCE_MODE, DEFAULT_WATCH_PROGRESS_SOURCE,
};

pub const TRACKING_SETTINGS_STORE: &str = "nuvio_trakt_settings";
pub const TRACKING_SETTINGS_KEY: &str = "trakt_settings";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MoreLikeThisSourcePreference { Tmdb, Simkl }
impl MoreLikeThisSourcePreference {
    pub fn name(&self) -> &'static str { match self { Self::Tmdb => "TMDB", Self::Simkl => "SIMKL" } }
    pub fn from_storage(value: Option<&str>) -> MoreLikeThisSourcePreference {
        [Self::Tmdb, Self::Simkl].into_iter().find(|s| Some(s.name()) == value).unwrap_or(DEFAULT_MORE_LIKE_THIS_SOURCE)
    }
}
pub const DEFAULT_MORE_LIKE_THIS_SOURCE: MoreLikeThisSourcePreference = MoreLikeThisSourcePreference::Tmdb;

/// Where a playback counts as watched, as the user set it (in percent).
pub const DEFAULT_WATCHED_THRESHOLD_PERCENT: i32 = 80;
pub fn coerce_watched_threshold_percent(percent: i32) -> i32 { percent.clamp(80, 100) }

#[derive(Clone, Debug, PartialEq)]
pub struct TrackingSettingsUiState {
    pub watch_progress_source: WatchProgressSource,
    pub library_source_mode: LibrarySourceMode,
    pub more_like_this_source: MoreLikeThisSourcePreference,
    pub simkl_anime_id_preference: SimklAnimeIdPreference,
    pub rating_source: Option<TrackingProviderId>,
    pub mdblist_watched_threshold_percent: i32,
    pub simkl_watched_threshold_percent: i32,
    pub simkl_rewatch_mode: SimklRewatchMode,
}
impl Default for TrackingSettingsUiState {
    fn default() -> Self {
        Self {
            watch_progress_source: DEFAULT_WATCH_PROGRESS_SOURCE,
            library_source_mode: DEFAULT_LIBRARY_SOURCE_MODE,
            more_like_this_source: DEFAULT_MORE_LIKE_THIS_SOURCE,
            simkl_anime_id_preference: DEFAULT_SIMKL_ANIME_ID_PREFERENCE,
            rating_source: None,
            mdblist_watched_threshold_percent: DEFAULT_WATCHED_THRESHOLD_PERCENT,
            simkl_watched_threshold_percent: DEFAULT_WATCHED_THRESHOLD_PERCENT,
            simkl_rewatch_mode: SimklRewatchMode::Off,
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
    #[serde(default, rename = "mdbListWatchedThresholdPercent")] pub mdblist_watched_threshold_percent: Option<i32>,
    #[serde(default)] pub simkl_watched_threshold_percent: Option<i32>,
    #[serde(default)] pub simkl_rewatch_mode: Option<String>,
}
fn default_days_cap() -> i32 { 60 }

/// Kotlin `object TrackingSettingsRepository`; `app.tracking.tracking_settings_repository`.
pub struct TrackingSettingsRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<TrackingSettingsUiState>,
    local: Mutex<LocalSettings>,
}
impl TrackingSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(TrackingSettingsUiState::default()), local: Mutex::new(LocalSettings::default()) }
    }

    pub fn ensure_loaded(&self) {
        let mut local = self.local.lock();
        if !local.has_loaded {
            self.load_from_disk(&mut local);
        }
    }

    pub fn on_profile_changed(&self) {
        self.load_from_disk(&mut self.local.lock());
    }

    pub fn clear_local_state(&self) {
        let mut local = self.local.lock();
        *local = LocalSettings::default();
        self.ui_state.set(TrackingSettingsUiState::default());
    }

    pub fn set_watch_progress_source(&self, source: WatchProgressSource) {
        self.ensure_loaded();
        let mut local = self.local.lock();
        let current = self.ui_state.value();
        if current.watch_progress_source == source {
            return;
        }
        let next = TrackingSettingsUiState { watch_progress_source: source, ..current };
        local.retired_watch_progress_source = None;
        self.persist(&local, &next);
        self.ui_state.set(next);
    }

    pub fn set_library_source_mode(&self, mode: LibrarySourceMode) {
        self.ensure_loaded();
        let mut local = self.local.lock();
        let current = self.ui_state.value();
        if current.library_source_mode == mode {
            return;
        }
        let next = TrackingSettingsUiState { library_source_mode: mode, ..current };
        self.ui_state.set(next.clone());
        local.retired_library_source_mode = None;
        self.persist(&local, &next);
    }

    pub fn set_more_like_this_source(&self, source: MoreLikeThisSourcePreference) {
        self.ensure_loaded();
        let mut local = self.local.lock();
        let current = self.ui_state.value();
        if current.more_like_this_source == source {
            return;
        }
        let next = TrackingSettingsUiState { more_like_this_source: source, ..current };
        self.ui_state.set(next.clone());
        local.retired_more_like_this_source = None;
        self.persist(&local, &next);
    }

    pub fn set_simkl_anime_id_preference(&self, preference: SimklAnimeIdPreference) {
        self.ensure_loaded();
        {
            let local = self.local.lock();
            let current = self.ui_state.value();
            if current.simkl_anime_id_preference == preference {
                return;
            }
            let next = TrackingSettingsUiState { simkl_anime_id_preference: preference, ..current };
            self.ui_state.set(next.clone());
            self.persist(&local, &next);
        }
        self.core.app().tracking.simkl_sync_repository.invalidate_projections();
    }

    pub fn set_rating_source(&self, source: Option<TrackingProviderId>) {
        self.ensure_loaded();
        let local = self.local.lock();
        let current = self.ui_state.value();
        if current.rating_source == source {
            return;
        }
        let next = TrackingSettingsUiState { rating_source: source, ..current };
        self.ui_state.set(next.clone());
        self.persist(&local, &next);
    }

    pub fn set_mdblist_watched_threshold_percent(&self, percent: i32) {
        self.ensure_loaded();
        let local = self.local.lock();
        let current = self.ui_state.value();
        let percent = coerce_watched_threshold_percent(percent);
        if current.mdblist_watched_threshold_percent == percent {
            return;
        }
        let next = TrackingSettingsUiState { mdblist_watched_threshold_percent: percent, ..current };
        self.ui_state.set(next.clone());
        self.persist(&local, &next);
    }

    pub fn set_simkl_watched_threshold_percent(&self, percent: i32) {
        self.ensure_loaded();
        let local = self.local.lock();
        let current = self.ui_state.value();
        let percent = coerce_watched_threshold_percent(percent);
        if current.simkl_watched_threshold_percent == percent {
            return;
        }
        let next = TrackingSettingsUiState { simkl_watched_threshold_percent: percent, ..current };
        self.ui_state.set(next.clone());
        self.persist(&local, &next);
    }

    pub fn set_simkl_rewatch_mode(&self, mode: SimklRewatchMode) {
        self.ensure_loaded();
        {
            let local = self.local.lock();
            let current = self.ui_state.value();
            if current.simkl_rewatch_mode == mode {
                return;
            }
            let next = TrackingSettingsUiState { simkl_rewatch_mode: mode, ..current };
            self.ui_state.set(next.clone());
            self.persist(&local, &next);
        }
        let app = self.core.app();
        if !mode.is_enabled() {
            app.tracking.simkl_rewatch_consent.clear();
        }
        // The stored sessions show or hide their runs at once; turning it on also reads the account.
        let on = mode.is_enabled();
        if tokio::runtime::Handle::try_current().is_ok() {
            tokio::spawn(async move {
                app.tracking.simkl_sync_repository.refresh_rewatch_runs().await;
                if on {
                    app.tracking.simkl_sync_repository.refresh_async(TrackingRefreshIntent::UserInitiated);
                }
            });
        }
    }

    fn load_from_disk(&self, local: &mut LocalSettings) {
        *local = LocalSettings { has_loaded: true, ..LocalSettings::default() };
        let payload = TrackingSettingsStorage::load_payload(&self.core).unwrap_or_default();
        let stored: Option<StoredTrackingSettings> = serde_json::from_str(payload.trim()).ok();
        let Some(stored) = stored else {
            self.ui_state.set(TrackingSettingsUiState::default());
            return;
        };
        local.stored_days_cap = stored.continue_watching_days_cap;
        let retired = |v: &Option<String>| v.clone().filter(|s| s == RETIRED_SOURCE);
        local.retired_watch_progress_source = retired(&stored.watch_progress_source);
        local.retired_library_source_mode = retired(&stored.library_source_mode);
        local.retired_more_like_this_source = retired(&stored.more_like_this_source);
        self.ui_state.set(TrackingSettingsUiState {
            watch_progress_source: WatchProgressSource::from_storage(stored.watch_progress_source.as_deref()),
            library_source_mode: library_source_mode_from_storage(stored.library_source_mode.as_deref()),
            more_like_this_source: MoreLikeThisSourcePreference::from_storage(stored.more_like_this_source.as_deref()),
            simkl_anime_id_preference: SimklAnimeIdPreference::from_storage(stored.simkl_anime_id_preference.as_deref()),
            rating_source: TrackingProviderId::from_storage(stored.rating_source.as_deref()),
            mdblist_watched_threshold_percent: coerce_watched_threshold_percent(
                stored.mdblist_watched_threshold_percent.unwrap_or(DEFAULT_WATCHED_THRESHOLD_PERCENT),
            ),
            simkl_watched_threshold_percent: coerce_watched_threshold_percent(
                stored.simkl_watched_threshold_percent.unwrap_or(DEFAULT_WATCHED_THRESHOLD_PERCENT),
            ),
            simkl_rewatch_mode: SimklRewatchMode::from_storage(stored.simkl_rewatch_mode.as_deref()),
        });
    }

    fn persist(&self, local: &LocalSettings, state: &TrackingSettingsUiState) {
        let library = match state.library_source_mode {
            LibrarySourceMode::Local => "LOCAL",
            LibrarySourceMode::Simkl => "SIMKL",
            LibrarySourceMode::Mdblist => "MDBLIST",
        };
        let or_retired = |retired: &Option<String>, name: &str| Some(retired.clone().unwrap_or_else(|| name.to_string()));
        let stored = StoredTrackingSettings {
            watch_progress_source: or_retired(&local.retired_watch_progress_source, state.watch_progress_source.name()),
            continue_watching_days_cap: local.stored_days_cap,
            library_source_mode: or_retired(&local.retired_library_source_mode, library),
            more_like_this_source: or_retired(&local.retired_more_like_this_source, state.more_like_this_source.name()),
            simkl_anime_id_preference: Some(state.simkl_anime_id_preference.name().into()),
            rating_source: state.rating_source.map(|r| r.storage_id().into()),
            mdblist_watched_threshold_percent: Some(state.mdblist_watched_threshold_percent),
            simkl_watched_threshold_percent: Some(state.simkl_watched_threshold_percent),
            simkl_rewatch_mode: Some(state.simkl_rewatch_mode.name().into()),
        };
        // Kotlin's Json writes `"ratingSource":null` too (explicitNulls defaults to true).
        if let Ok(payload) = serde_json::to_string(&stored) {
            TrackingSettingsStorage::save_payload(&self.core, &payload);
        }
    }
}

const RETIRED_SOURCE: &str = "TRAKT";

/// Kotlin's private repository fields.
struct LocalSettings {
    has_loaded: bool,
    /// Not used here; written back so other apps sharing this record keep their value.
    stored_days_cap: i32,
    /// A saved Trakt choice reads as the default here, but is written back until that setting is changed.
    retired_watch_progress_source: Option<String>,
    retired_library_source_mode: Option<String>,
    retired_more_like_this_source: Option<String>,
}
impl Default for LocalSettings {
    fn default() -> Self {
        Self {
            has_loaded: false,
            stored_days_cap: default_days_cap(),
            retired_watch_progress_source: None,
            retired_library_source_mode: None,
            retired_more_like_this_source: None,
        }
    }
}

/// Kotlin `TrackingSettingsStorage` (desktop actual).
pub struct TrackingSettingsStorage;
impl TrackingSettingsStorage {
    pub fn load_payload(core: &Core) -> Option<String> {
        core.storage.store(TRACKING_SETTINGS_STORE).get_string(&Self::key(core))
    }
    pub fn save_payload(core: &Core, payload: &str) {
        core.storage.store(TRACKING_SETTINGS_STORE).put_string(&Self::key(core), Some(payload));
    }
    fn key(core: &Core) -> String {
        profile_key(TRACKING_SETTINGS_KEY, core.app().account.profile_repository.active_profile_id())
    }
}

/// Port of RetiredTrackingSourceTest.
#[cfg(test)]
mod retired_source_tests {
    use super::*;

    #[tokio::test]
    async fn a_saved_trakt_choice_reads_as_the_default_and_is_kept_until_that_setting_changes() {
        let app = crate::testing::test_app(None);
        TrackingSettingsStorage::save_payload(
            &app.core,
            r#"{"watchProgressSource":"TRAKT","librarySourceMode":"TRAKT","moreLikeThisSource":"TRAKT"}"#,
        );
        let repository = &app.tracking.tracking_settings_repository;
        repository.on_profile_changed();

        let state = repository.ui_state.value();
        assert_eq!(state.watch_progress_source.name(), "NUVIO_SYNC");
        assert!(state.library_source_mode == LibrarySourceMode::Local);
        assert!(state.more_like_this_source == MoreLikeThisSourcePreference::Tmdb);

        repository.set_more_like_this_source(MoreLikeThisSourcePreference::Simkl);

        let saved = TrackingSettingsStorage::load_payload(&app.core).unwrap_or_default();
        assert!(saved.contains(r#""watchProgressSource":"TRAKT""#), "{saved}");
        assert!(saved.contains(r#""librarySourceMode":"TRAKT""#), "{saved}");
        assert!(saved.contains(r#""moreLikeThisSource":"SIMKL""#), "{saved}");
    }
}
