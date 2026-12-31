//! Port of watchprogress/ContinueWatchingPreferences*, ResumePrompt*, ContinueWatchingEnrichment*,
//! AirDateUtils, CurrentDateProvider, WatchProgressClock, TrackingProviderRefreshCoordinator.
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::{storage::profile_key, Core, StateFlow};
use crate::tracking::WatchProgressSource;
use super::watch_progress_models::*;

const ALL_SOURCES: [WatchProgressSource; 3] =
    [WatchProgressSource::Simkl, WatchProgressSource::NuvioSync, WatchProgressSource::Mdblist];

// ContinueWatchingPreferencesRepository.kt
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredContinueWatchingPreferences {
    #[serde(default = "yes")] is_visible: bool,
    #[serde(default)] style: ContinueWatchingSectionStyle,
    #[serde(default = "yes")] up_next_from_furthest_episode: bool,
    #[serde(rename = "use_episode_thumbnails_in_cw", default = "yes")] use_episode_thumbnails: bool,
    #[serde(rename = "show_unaired_next_up", default = "yes")] show_unaired_next_up: bool,
    #[serde(rename = "blur_continue_watching_next_up", default)] blur_next_up: bool,
    #[serde(default)] dismissed_next_up_keys: Vec<String>,
    #[serde(default = "yes")] show_resume_prompt_on_launch: bool,
    #[serde(rename = "sort_mode", default)] sort_mode: ContinueWatchingSortMode,
    #[serde(rename = "click_action", default)] click_action: ContinueWatchingClickAction,
}

/// Kotlin `object ContinueWatchingPreferencesRepository`.
pub struct ContinueWatchingPreferencesRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<ContinueWatchingPreferencesUiState>,
    has_loaded: parking_lot::Mutex<bool>,
}
impl ContinueWatchingPreferencesRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(Default::default()), has_loaded: parking_lot::Mutex::new(false) }
    }
    fn store(&self) -> Arc<crate::core::storage::Store> { self.core.storage.store("nuvio_continue_watching_preferences") }
    fn storage_key(&self) -> String { self.core.profile_scoped_key("continue_watching_preferences") }
    pub fn ensure_loaded(&self) {
        if *self.has_loaded.lock() {
            return;
        }
        self.load_from_disk();
    }
    pub fn on_profile_changed(&self) { self.load_from_disk(); }
    pub fn clear_local_state(&self) {
        *self.has_loaded.lock() = false;
        self.ui_state.set(ContinueWatchingPreferencesUiState::default());
    }
    fn load_from_disk(&self) {
        *self.has_loaded.lock() = true;
        let payload = self.store().get_string(&self.storage_key()).unwrap_or_default().trim().to_string();
        if payload.is_empty() {
            self.ui_state.set(ContinueWatchingPreferencesUiState::default());
            return;
        }
        let stored = serde_json::from_str::<StoredContinueWatchingPreferences>(&payload).ok();
        self.ui_state.set(match stored {
            Some(s) => ContinueWatchingPreferencesUiState {
                is_visible: s.is_visible,
                style: s.style,
                up_next_from_furthest_episode: s.up_next_from_furthest_episode,
                use_episode_thumbnails: s.use_episode_thumbnails,
                show_unaired_next_up: s.show_unaired_next_up,
                blur_next_up: s.blur_next_up,
                dismissed_next_up_keys: normalize_dismissed_next_up_keys(&s.dismissed_next_up_keys),
                show_resume_prompt_on_launch: s.show_resume_prompt_on_launch,
                sort_mode: s.sort_mode,
                click_action: s.click_action,
            },
            None => ContinueWatchingPreferencesUiState::default(),
        });
    }
    pub fn set_visible(&self, is_visible: bool) { self.update(|s| s.is_visible = is_visible) }
    pub fn set_style(&self, style: ContinueWatchingSectionStyle) { self.update(|s| s.style = style) }
    pub fn set_up_next_from_furthest_episode(&self, enabled: bool) { self.update(|s| s.up_next_from_furthest_episode = enabled) }
    pub fn set_use_episode_thumbnails(&self, enabled: bool) { self.update(|s| s.use_episode_thumbnails = enabled) }
    pub fn set_show_unaired_next_up(&self, enabled: bool) { self.update(|s| s.show_unaired_next_up = enabled) }
    pub fn set_blur_next_up(&self, enabled: bool) { self.update(|s| s.blur_next_up = enabled) }
    pub fn add_dismissed_next_up_key(&self, key: &str) {
        self.ensure_loaded();
        let normalized = substring_before_pipe(key.trim());
        if normalized.trim().is_empty() {
            return;
        }
        let current = self.ui_state.value();
        if current.dismissed_next_up_keys.contains(&normalized) {
            return;
        }
        let mut keys = current.dismissed_next_up_keys.clone();
        keys.insert(normalized);
        self.ui_state.set(ContinueWatchingPreferencesUiState { dismissed_next_up_keys: keys, ..current });
        self.persist();
    }
    pub fn set_show_resume_prompt_on_launch(&self, enabled: bool) { self.update(|s| s.show_resume_prompt_on_launch = enabled) }
    pub fn set_sort_mode(&self, mode: ContinueWatchingSortMode) { self.update(|s| s.sort_mode = mode) }
    pub fn set_click_action(&self, action: ContinueWatchingClickAction) { self.update(|s| s.click_action = action) }
    pub fn remove_dismissed_next_up_keys_for_content(&self, content_id: &str) {
        let normalized = content_id.trim().to_string();
        if normalized.is_empty() {
            return;
        }
        self.update(|s| {
            s.dismissed_next_up_keys.remove(&normalized);
        })
    }
    fn update(&self, transform: impl FnOnce(&mut ContinueWatchingPreferencesUiState)) {
        self.ensure_loaded();
        let current = self.ui_state.value();
        let mut next = current.clone();
        transform(&mut next);
        if current == next {
            return;
        }
        self.ui_state.set(next);
        self.persist();
    }
    fn persist(&self) {
        let s = self.ui_state.value();
        let stored = StoredContinueWatchingPreferences {
            is_visible: s.is_visible,
            style: s.style,
            up_next_from_furthest_episode: s.up_next_from_furthest_episode,
            use_episode_thumbnails: s.use_episode_thumbnails,
            show_unaired_next_up: s.show_unaired_next_up,
            blur_next_up: s.blur_next_up,
            dismissed_next_up_keys: s.dismissed_next_up_keys.iter().cloned().collect(),
            show_resume_prompt_on_launch: s.show_resume_prompt_on_launch,
            sort_mode: s.sort_mode,
            click_action: s.click_action,
        };
        if let Ok(json) = serde_json::to_string(&stored) {
            self.store().put_string(&self.storage_key(), Some(&json));
        }
    }
}

fn substring_before_pipe(value: &str) -> String { value.split('|').next().unwrap_or("").to_string() }

fn normalize_dismissed_next_up_keys(keys: &[String]) -> BTreeSet<String> {
    keys.iter().map(|k| substring_before_pipe(k.trim())).filter(|k| !k.trim().is_empty()).collect()
}

// ResumePromptRepository.kt + ResumePromptStorage.desktop.kt
/// Kotlin `object ResumePromptRepository`.
pub struct ResumePromptRepository { core: Arc<Core> }
impl ResumePromptRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    fn store(&self) -> Arc<crate::core::storage::Store> { self.core.storage.store("nuvio_resume_prompt") }
    fn save_was_in_player(&self, value: bool) { self.store().put_boolean("was_in_player", value) }
    fn save_last_player_video_id(&self, video_id: Option<&str>) {
        self.store().put_string("last_player_video_id", video_id.filter(|v| !v.trim().is_empty()))
    }
    pub fn mark_player_entered(&self, video_id: &str) {
        self.save_was_in_player(true);
        self.save_last_player_video_id(Some(video_id));
    }
    pub fn mark_player_exited_normally(&self) {
        self.save_was_in_player(false);
        self.save_last_player_video_id(None);
    }
    pub async fn consume_resume_prompt(&self) -> Option<ContinueWatchingItem> {
        let was_in_player = self.store().get_boolean("was_in_player").unwrap_or(false);
        if !was_in_player {
            return None;
        }
        let video_id = self.store().get_string("last_player_video_id");
        self.save_was_in_player(false);
        self.save_last_player_video_id(None);
        let video_id = video_id.filter(|v| !v.trim().is_empty())?;

        let app = self.core.app();
        app.watch.watch_progress_repository.ensure_loaded();
        let entry = app.watch.watch_progress_repository.progress_for_video(&video_id, None, None, None)?;
        if entry.is_resumable() {
            return Some(entry.to_continue_watching_item());
        }
        if !entry.is_episode() {
            return None;
        }
        let meta = app.content.meta_details_repository.fetch(&entry.parent_meta_type, &entry.parent_meta_id, true).await?;
        app.content.episode_shuffle_repository.ensure_loaded();
        let settings = app.content.episode_shuffle_repository.ui_state.value().settings(&meta.id, &meta.type_);
        let next_episode = if settings.enabled {
            app.watch.watched_repository.ensure_loaded();
            let watched_keys = app.watch.watched_repository.ui_state.value().watched_keys;
            let entries = app.watch.watch_progress_repository.ui_state.value().entries;
            app.content.episode_shuffle_repository.shuffle.select(
                app.account.profile_repository.active_profile_id(),
                &meta.id,
                &meta.videos,
                settings.include_watched,
                &crate::content::watched_shuffle_episodes(&meta.id, &meta.type_, &meta.videos, &watched_keys),
                &crate::content::shuffle_episode_progress(&meta.id, &entries),
                crate::content::ShuffleSurface::Playback,
                Some((entry.season_number.unwrap_or(0), entry.episode_number.unwrap_or(0))),
                0,
            )
        } else {
            meta.next_released_episode_after(entry.season_number, entry.episode_number, &CurrentDateProvider::today_iso_date())
        };
        let next_episode = next_episode?;
        let item = entry.to_up_next_continue_watching_item(&next_episode);
        Some(if settings.enabled {
            ContinueWatchingItem { shuffle_playback: true, is_release_alert: false, is_new_season_release: false, ..item }
        } else {
            item
        })
    }
}

// ContinueWatchingEnrichmentCache.kt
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
    pub fn resolved_progress_key(&self) -> String {
        self.progress_key
            .clone()
            .filter(|k| !k.trim().is_empty())
            .unwrap_or_else(|| super::watch_progress_repository::build_watch_progress_key(&self.content_id, "", self.season, self.episode))
    }
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedEnrichmentPayload {
    #[serde(default)] next_up: Vec<CachedNextUpItem>,
    #[serde(default)] in_progress: Vec<CachedInProgressItem>,
}

const ENRICHMENT_STORAGE_KEY: &str = "cw_enrichment_cache";

#[derive(Default)]
struct EnrichmentState {
    cached_payloads: HashMap<(i32, WatchProgressSource), Option<CachedEnrichmentPayload>>,
    migrated_legacy_profile_ids: HashSet<i32>,
}

/// Kotlin `object ContinueWatchingEnrichmentCache`.
pub struct ContinueWatchingEnrichmentCache {
    core: Arc<Core>,
    pub generation: StateFlow<i32>,
    state: parking_lot::Mutex<EnrichmentState>,
}
impl ContinueWatchingEnrichmentCache {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, generation: StateFlow::new(0), state: parking_lot::Mutex::new(EnrichmentState::default()) }
    }
    // ContinueWatchingEnrichmentStorage.desktop.kt: the key is scoped again by the ACTIVE profile.
    fn storage_key(&self, key: &str) -> String { self.core.profile_scoped_key(&format!("continue_watching_enrichment_{key}")) }
    fn store(&self) -> Arc<crate::core::storage::Store> { self.core.storage.store("nuvio_continue_watching_enrichment") }
    fn load_raw(&self, key: &str) -> Option<String> { self.store().get_string(&self.storage_key(key)) }
    fn save_raw(&self, key: &str, payload: &str) { self.store().put_string(&self.storage_key(key), Some(payload)) }
    fn remove_raw(&self, key: &str) { self.store().remove(&self.storage_key(key)); }

    pub fn warm(&self, profile_id: i32) {
        for source in ALL_SOURCES.iter() {
            self.load_payload(profile_id, source);
        }
    }
    pub fn get_next_up_snapshot(&self, profile_id: i32, source: &WatchProgressSource) -> Vec<CachedNextUpItem> {
        self.load_payload(profile_id, source).map(|p| p.next_up).unwrap_or_default()
    }
    pub fn get_in_progress_snapshot(&self, profile_id: i32, source: &WatchProgressSource) -> Vec<CachedInProgressItem> {
        self.load_payload(profile_id, source).map(|p| p.in_progress).unwrap_or_default()
    }
    pub fn get_snapshots(&self, profile_id: i32, source: &WatchProgressSource) -> (Vec<CachedNextUpItem>, Vec<CachedInProgressItem>) {
        let p = self.load_payload(profile_id, source).unwrap_or_default();
        (p.next_up, p.in_progress)
    }
    pub fn save_snapshots(&self, profile_id: i32, source: &WatchProgressSource, generation: i32, next_up: Vec<CachedNextUpItem>, in_progress: Vec<CachedInProgressItem>, force: bool) -> bool {
        let mut st = self.state.lock();
        if generation != self.generation.value() {
            return false;
        }
        let payload = CachedEnrichmentPayload { next_up, in_progress };
        let scope = (profile_id, *source);
        if !force && st.cached_payloads.get(&scope) == Some(&Some(payload.clone())) {
            return true;
        }
        self.remove_legacy_payload_once(&mut st, profile_id);
        let Ok(encoded) = serde_json::to_string(&payload) else { return false };
        self.save_raw(&Self::continue_watching_enrichment_storage_key(profile_id, source), &encoded);
        st.cached_payloads.insert(scope, Some(payload));
        true
    }
    pub fn invalidate(&self, profile_id: i32, source: Option<&WatchProgressSource>) {
        let mut st = self.state.lock();
        // Kotlin takes a non-null source; None here means every source (same as clearAll without the legacy order).
        let sources: Vec<WatchProgressSource> = match source { Some(s) => vec![*s], None => ALL_SOURCES.to_vec() };
        for s in &sources {
            self.remove_raw(&Self::continue_watching_enrichment_storage_key(profile_id, s));
        }
        self.remove_legacy_payload_once(&mut st, profile_id);
        for s in &sources {
            st.cached_payloads.remove(&(profile_id, *s));
        }
        self.advance_generation();
    }
    pub fn clear_all(&self, profile_id: i32) {
        let mut st = self.state.lock();
        for s in ALL_SOURCES.iter() {
            self.remove_raw(&Self::continue_watching_enrichment_storage_key(profile_id, s));
            st.cached_payloads.remove(&(profile_id, *s));
        }
        self.remove_legacy_payload_once(&mut st, profile_id);
        self.advance_generation();
    }
    pub fn clear_local_state(&self) {
        let mut st = self.state.lock();
        st.cached_payloads.clear();
        st.migrated_legacy_profile_ids.clear();
        self.advance_generation();
    }
    pub fn on_profile_changed(&self) {
        let mut st = self.state.lock();
        st.cached_payloads.clear();
        st.migrated_legacy_profile_ids.clear();
        self.advance_generation();
    }
    fn load_payload(&self, profile_id: i32, source: &WatchProgressSource) -> Option<CachedEnrichmentPayload> {
        let mut st = self.state.lock();
        let scope = (profile_id, *source);
        if let Some(cached) = st.cached_payloads.get(&scope) {
            return cached.clone();
        }
        self.remove_legacy_payload_once(&mut st, profile_id);
        let key = Self::continue_watching_enrichment_storage_key(profile_id, source);
        let Some(raw) = self.load_raw(&key) else {
            st.cached_payloads.insert(scope, None);
            return None;
        };
        match serde_json::from_str::<CachedEnrichmentPayload>(&raw) {
            Ok(payload) => {
                st.cached_payloads.insert(scope, Some(payload.clone()));
                Some(payload)
            }
            Err(_) => {
                st.cached_payloads.insert(scope, None);
                self.remove_raw(&key);
                None
            }
        }
    }
    fn remove_legacy_payload_once(&self, st: &mut EnrichmentState, profile_id: i32) {
        if !st.migrated_legacy_profile_ids.insert(profile_id) {
            return;
        }
        self.remove_raw(&Self::legacy_storage_key(profile_id));
    }
    fn advance_generation(&self) { self.generation.modify(|g| *g += 1); }
    pub fn continue_watching_enrichment_storage_key(profile_id: i32, source: &WatchProgressSource) -> String {
        profile_key(&format!("{}_{}", ENRICHMENT_STORAGE_KEY, source.name().to_lowercase()), profile_id)
    }
    pub fn legacy_storage_key(profile_id: i32) -> String { profile_key(ENRICHMENT_STORAGE_KEY, profile_id) }
}

// AirDateUtils.kt
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ReleaseAlertState { pub is_release_alert: bool, pub is_new_season_release: bool }
const RELEASE_ALERT_WINDOW_MS: i64 = 60 * 24 * 60 * 60 * 1000;
pub fn parse_release_date_to_epoch_ms(raw: Option<&str>) -> Option<i64> { super::release_date::parse_episode_release_epoch_ms(raw) }
/// Kotlin defaults: release_epoch_ms = parse(released_iso), now_epoch_ms = WatchProgressClock.now.
pub fn calculate_release_alert_state(seed_last_updated_epoch_ms: i64, seed_season_number: Option<i32>, next_season_number: Option<i32>, released_iso: Option<&str>, release_epoch_ms: Option<i64>, now_epoch_ms: i64) -> ReleaseAlertState {
    let _ = released_iso;
    let Some(release) = release_epoch_ms else { return ReleaseAlertState::default() };
    if now_epoch_ms < release || release <= seed_last_updated_epoch_ms || now_epoch_ms - release >= RELEASE_ALERT_WINDOW_MS {
        return ReleaseAlertState::default();
    }
    let is_new_season_release = matches!((seed_season_number, next_season_number), (Some(a), Some(b)) if a != b);
    ReleaseAlertState { is_release_alert: true, is_new_season_release }
}

/// Kotlin `object WatchProgressClock`.
pub struct WatchProgressClock;
impl WatchProgressClock { pub fn now_epoch_ms() -> i64 { crate::core::time::now_millis() } }

/// Kotlin `expect object CurrentDateProvider` (desktop: LocalDate.now(), ISO yyyy-MM-dd).
pub struct CurrentDateProvider;
impl CurrentDateProvider { pub fn today_iso_date() -> String { chrono::Local::now().format("%Y-%m-%d").to_string() } }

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
    if !refresh_provider.await {
        return false;
    }
    if active_provider_id() != Some(provider_id) {
        return true;
    }
    refresh_active_read_models().await
}

/// Kotlin `ContinueWatchingEnrichmentCacheTest` and `TrackingProviderRefreshCoordinatorTest`.
#[cfg(test)]
mod cache_and_refresh_tests {
    use std::cell::{Cell, RefCell};

    use super::*;
    use crate::tracking::TrackingProviderId::{Mdblist, Simkl};

    #[test]
    fn storage_keys_are_scoped_by_profile_and_effective_source() {
        let key = |source| ContinueWatchingEnrichmentCache::continue_watching_enrichment_storage_key(2, &source);
        let simkl = key(WatchProgressSource::Simkl);
        let nuvio = key(WatchProgressSource::NuvioSync);
        assert_eq!(simkl, "cw_enrichment_cache_simkl_2");
        assert_eq!(nuvio, "cw_enrichment_cache_nuvio_sync_2");
        assert_ne!(simkl, nuvio);
        assert_eq!(ContinueWatchingEnrichmentCache::legacy_storage_key(2), "cw_enrichment_cache_2");
    }

    #[tokio::test]
    async fn successful_active_provider_refresh_republishes_read_models_in_order() {
        let events = RefCell::new(Vec::new());
        let result = coordinate_tracking_provider_refresh(
            Simkl,
            async {
                events.borrow_mut().push("provider");
                true
            },
            || {
                events.borrow_mut().push("source");
                Some(Simkl)
            },
            || async {
                events.borrow_mut().push("read-models");
                true
            },
        )
        .await;
        assert!(result);
        assert_eq!(*events.borrow(), ["provider", "source", "read-models"]);
    }

    #[tokio::test]
    async fn inactive_provider_refresh_does_not_refresh_another_source() {
        let refreshes = Cell::new(0);
        let result = coordinate_tracking_provider_refresh(Simkl, async { true }, || Some(Mdblist), || async {
            refreshes.set(refreshes.get() + 1);
            true
        })
        .await;
        assert!(result);
        assert_eq!(refreshes.get(), 0);
    }

    #[tokio::test]
    async fn failed_provider_refresh_does_not_publish_read_models() {
        let source_reads = Cell::new(0);
        let refreshes = Cell::new(0);
        let result = coordinate_tracking_provider_refresh(
            Simkl,
            async { false },
            || {
                source_reads.set(source_reads.get() + 1);
                Some(Simkl)
            },
            || async {
                refreshes.set(refreshes.get() + 1);
                true
            },
        )
        .await;
        assert!(!result);
        assert_eq!(source_reads.get(), 0);
        assert_eq!(refreshes.get(), 0);
    }

    #[tokio::test]
    async fn read_model_refresh_failure_is_surfaced() {
        let result = coordinate_tracking_provider_refresh(Simkl, async { true }, || Some(Simkl), || async { false }).await;
        assert!(!result);
    }
}
