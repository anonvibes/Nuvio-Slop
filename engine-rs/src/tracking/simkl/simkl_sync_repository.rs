//! SimklSyncRepository.kt.
use std::collections::HashSet;
use std::sync::Arc;

use parking_lot::Mutex;

use crate::core::time::now_millis;
use crate::core::{Core, StateFlow};
use crate::tracking::tracking_media::TrackingMediaReference;
use crate::tracking::tracking_provider::{TrackingProfileStore, TrackingProviderId};
use crate::tracking::tracking_reads::TrackingRefreshIntent;
use crate::tracking::tracking_refresh_gate::TrackingRefreshGate;

use super::simkl_anime_id_preference::SimklAnimeIdPreference;
use super::simkl_diagnostics::log_snapshot;
use super::simkl_mutation_receipt::SimklMutationReceipt;
use super::simkl_mutation_reconciliation::apply_mutation_receipt;
use super::simkl_platform::{should_run_simkl_refresh, SimklSyncStorage};
use super::simkl_playback_reconciliation::SimklHiddenContentIndex;
use super::simkl_auth_models::SimklConnectionMode;
use super::simkl_ratings::with_rating;
use super::simkl_rewatch_runs::{derive_simkl_rewatch_runs, merge_rewatch_sessions};
use super::simkl_scrobble_reconciliation::apply_scrobble_result;
use super::simkl_scrobble_result::SimklScrobbleResult;
use super::simkl_sync_engine::{SimklApiSyncRemote, SimklRewatchReadSettings, SimklSyncEngine};
use super::simkl_sync_models::{SimklLibraryEntry, SimklSyncSnapshot, SimklSyncUiState};

#[derive(Default)]
struct Inner {
    has_loaded: bool,
    profile_generation: i64,
}

/// Kotlin `object SimklSyncRepository : TrackingProfileStore`; `app.tracking.simkl_sync_repository`.
pub struct SimklSyncRepository {
    core: Arc<Core>,
    pub state: StateFlow<SimklSyncUiState>,
    inner: Mutex<Inner>,
    refresh_gate: TrackingRefreshGate,
    snapshot_mutex: tokio::sync::Mutex<()>,
    hidden_index: Mutex<Option<Arc<SimklHiddenContentIndex>>>,
}

impl SimklSyncRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            state: StateFlow::new(SimklSyncUiState::default()),
            inner: Mutex::new(Inner::default()),
            refresh_gate: TrackingRefreshGate::new(),
            snapshot_mutex: tokio::sync::Mutex::new(()),
            hidden_index: Mutex::new(None),
        }
    }

    pub(crate) fn anime_id_preference(&self) -> SimklAnimeIdPreference {
        self.core.app().tracking.tracking_settings_repository.ui_state.with(|s| s.simkl_anime_id_preference)
    }

    pub fn ensure_loaded(&self) {
        let mut inner = self.inner.lock();
        if inner.has_loaded {
            return;
        }
        inner.has_loaded = true;
        let snapshot = SimklSyncStorage::load_payload(&self.core)
            .filter(|p| !p.trim().is_empty())
            .and_then(|payload| {
                serde_json::from_str::<SimklSyncSnapshot>(payload.trim())
                    .map_err(|_| crate::core::log::line("SimklSync", "Failed to parse Simkl sync snapshot"))
                    .ok()
            })
            .unwrap_or_default();
        self.state.set(SimklSyncUiState { snapshot: snapshot.clone(), has_loaded: true, ..Default::default() });
        drop(inner);
        log_snapshot("cache-load", &snapshot, self.anime_id_preference());
    }

    pub fn refresh_async(&self, intent: TrackingRefreshIntent) {
        let app = self.core.app();
        let task: futures::future::BoxFuture<'static, ()> = Box::pin(async move {
            app.tracking.simkl_sync_repository.refresh(intent).await;
        });
        tokio::spawn(task);
    }

    fn generation(&self) -> i64 { self.inner.lock().profile_generation }

    fn active_profile_id(&self) -> i32 { self.core.app().account.profile_repository.active_profile_id() }

    fn is_authenticated(&self) -> bool { self.core.app().tracking.simkl_auth_repository.is_authenticated.value() }

    pub async fn refresh(&self, intent: TrackingRefreshIntent) -> bool {
        self.ensure_loaded();
        let requested_generation = self.generation();
        let requested_profile = self.active_profile_id();
        self.refresh_gate
            .run_if_needed(
                requested_generation,
                || {
                    let (last_checked, has_error) =
                        self.state.with(|s| (s.snapshot.last_checked_at_epoch_ms, s.error_message.is_some()));
                    requested_generation == self.generation()
                        && self.is_authenticated()
                        && should_run_simkl_refresh(intent, last_checked, now_millis(), has_error)
                },
                || self.refresh_snapshot(requested_generation, intent == TrackingRefreshIntent::UserInitiated),
            )
            .await;
        requested_generation == self.generation()
            && requested_profile == self.active_profile_id()
            && self.is_authenticated()
            && self.state.with(|s| s.has_loaded && s.error_message.is_none())
    }

    fn is_stale(&self, generation: i64, profile_id: i32) -> bool {
        generation != self.generation() || profile_id != self.active_profile_id()
    }

    async fn refresh_snapshot(&self, generation: i64, force_rewatch_read: bool) {
        let _guard = self.snapshot_mutex.lock().await;
        let profile_id = self.active_profile_id();
        let previous = self.state.value();
        self.state.set(SimklSyncUiState { is_loading: true, error_message: None, ..previous.clone() });

        let remote = SimklApiSyncRemote(self.core.clone());
        // Both are read through a load: their defaults would read as "rewatches off".
        let app = self.core.app();
        app.tracking.tracking_settings_repository.ensure_loaded();
        let mode = app.tracking.tracking_settings_repository.ui_state.with(|s| s.simkl_rewatch_mode);
        let auth = app.tracking.simkl_auth_repository.snapshot();
        let unread = mode.is_enabled() && auth.mode == SimklConnectionMode::Connected && auth.account_type.is_none();
        let account_type = if unread {
            app.tracking.simkl_auth_repository.ensure_plan_loaded().await
        } else {
            auth.account_type
        };
        let engine = SimklSyncEngine {
            remote: &remote,
            now_epoch_ms: &now_millis,
            preference: self.anime_id_preference(),
            rewatch: SimklRewatchReadSettings { mode, account_type, force: force_rewatch_read },
        };
        let result = match engine.synchronize(&previous.snapshot).await {
            Ok(result) => result,
            Err(error) => {
                let message = error.to_string();
                crate::core::log::line("SimklSync", &format!("Simkl sync failed: {message}"));
                if !self.is_stale(generation, profile_id) {
                    self.state.set(SimklSyncUiState {
                        is_loading: false,
                        has_loaded: true,
                        error_message: Some(message),
                        ..previous
                    });
                }
                return;
            }
        };
        if self.is_stale(generation, profile_id) {
            return;
        }
        let watermark = result.activities.as_ref().and_then(|a| a.settings.all.clone());
        self.core.app().tracking.simkl_auth_repository.synchronize_user_settings(watermark.as_deref()).await;
        if self.is_stale(generation, profile_id) {
            return;
        }
        self.save(&result);
        self.state.set(SimklSyncUiState { snapshot: result.clone(), has_loaded: true, ..Default::default() });
        log_snapshot("network-commit", &result, self.anime_id_preference());
    }

    /// Takes a sessions read made outside a sync (the read-back after a write).
    pub async fn adopt_rewatch_sessions(&self, read: &[SimklLibraryEntry]) {
        self.derive_runs("rewatch-read", |stored| merge_rewatch_sessions(read, stored)).await;
    }

    /// Shows or hides the stored runs after the rewatch mode changed, without reading the account.
    pub async fn refresh_rewatch_runs(&self) {
        self.derive_runs("rewatch-mode", |stored| stored.to_vec()).await;
    }

    async fn derive_runs(&self, stage: &str, sessions: impl FnOnce(&[SimklLibraryEntry]) -> Vec<SimklLibraryEntry>) {
        self.ensure_loaded();
        let generation = self.generation();
        let app = self.core.app();
        let settings = &app.tracking.tracking_settings_repository;
        settings.ensure_loaded();
        let preference = self.anime_id_preference();
        self.commit_snapshot(stage, generation, |current| {
            let sessions = sessions(&current.rewatch_sessions);
            let offer = settings.ui_state.with(|s| s.simkl_rewatch_mode.is_enabled());
            SimklSyncSnapshot {
                rewatch_runs: derive_simkl_rewatch_runs(&sessions, offer, preference),
                rewatch_sessions: sessions,
                ..current.clone()
            }
        })
        .await;
    }

    fn save(&self, snapshot: &SimklSyncSnapshot) {
        if let Ok(payload) = serde_json::to_string(snapshot) {
            SimklSyncStorage::save_payload(&self.core, &payload);
        }
    }

    pub async fn commit_playback_removal(&self, session_ids: &HashSet<i64>) {
        if session_ids.is_empty() {
            return;
        }
        self.ensure_loaded();
        let _guard = self.snapshot_mutex.lock().await;
        let current = self.state.value();
        let mut updated = current.snapshot.clone();
        updated.playback.retain(|s| !s.id.is_some_and(|id| session_ids.contains(&id)));
        if updated.playback.len() == current.snapshot.playback.len() {
            return;
        }
        self.save(&updated);
        self.state.set(SimklSyncUiState { snapshot: updated.clone(), ..current });
        log_snapshot("playback-removal", &updated, self.anime_id_preference());
    }

    /// Taken before a write is sent, so a reply that arrives after a profile switch is dropped.
    pub fn write_generation(&self) -> i64 {
        self.ensure_loaded();
        self.generation()
    }

    pub async fn commit_scrobble(&self, result: &SimklScrobbleResult, generation: i64) {
        let preference = self.anime_id_preference();
        self.commit_snapshot("scrobble-commit", generation, |s| apply_scrobble_result(s, result, now_millis(), preference)).await;
    }

    pub async fn commit_mutation(&self, receipt: &SimklMutationReceipt, generation: i64) {
        let preference = self.anime_id_preference();
        self.commit_snapshot("mutation-commit", generation, |s| apply_mutation_receipt(s, receipt, now_millis(), preference)).await;
    }

    async fn commit_snapshot(&self, stage: &str, generation: i64, transform: impl FnOnce(&SimklSyncSnapshot) -> SimklSyncSnapshot) {
        let profile_id = self.active_profile_id();
        let _guard = self.snapshot_mutex.lock().await;
        if self.is_stale(generation, profile_id) {
            return;
        }
        let current = self.state.value();
        let snapshot = transform(&current.snapshot);
        if snapshot == current.snapshot {
            return;
        }
        self.save(&snapshot);
        if !self.is_stale(generation, profile_id) {
            self.state.set(SimklSyncUiState { snapshot: snapshot.clone(), ..current });
            log_snapshot(stage, &snapshot, self.anime_id_preference());
        }
    }

    pub async fn commit_rating(&self, media: &TrackingMediaReference, rating: Option<i32>, generation: i64) {
        let profile_id = self.active_profile_id();
        let rated_at = super::simkl_mutation_repository::epoch_ms_to_utc_iso(now_millis());
        let preference = self.anime_id_preference();
        let committed = {
            let _guard = self.snapshot_mutex.lock().await;
            if self.is_stale(generation, profile_id) {
                true
            } else {
                let current = self.state.value();
                match with_rating(&current.snapshot, media, rating, rated_at, preference) {
                    Some(snapshot) => {
                        self.save(&snapshot);
                        self.state.set(SimklSyncUiState { snapshot, ..current });
                        true
                    }
                    None => false,
                }
            }
        };
        if !committed {
            self.refresh_async(TrackingRefreshIntent::Invalidated);
        }
    }

    pub fn on_profile_changed(&self) {
        {
            let mut inner = self.inner.lock();
            inner.profile_generation += 1;
            inner.has_loaded = false;
            self.state.set(SimklSyncUiState::default());
        }
        self.core.app().tracking.simkl_rewatch_consent.clear();
        self.ensure_loaded();
    }

    pub fn clear_local_state(&self) {
        let mut inner = self.inner.lock();
        inner.profile_generation += 1;
        inner.has_loaded = false;
        self.state.set(SimklSyncUiState::default());
        SimklSyncStorage::save_payload(&self.core, "");
    }

    /// Makes downstream collectors recompute their projections without re-fetching, for settings
    /// that change projection output (the anime ID preference).
    pub fn invalidate_projections(&self) {
        self.state.modify(|s| s.projection_version += 1);
    }

    pub fn remove_stored_profile(&self, profile_id: i32) {
        SimklSyncStorage::remove_profile(&self.core, profile_id);
    }

    /// Cached like Kotlin's: rebuilt when the entries or the anime ID preference change.
    pub(crate) fn hidden_content_index(&self) -> Arc<SimklHiddenContentIndex> {
        let preference = self.anime_id_preference();
        let mut cache = self.hidden_index.lock();
        self.state.with(|state| {
            if let Some(index) = cache.as_ref().filter(|i| i.is_current(&state.snapshot, preference)) {
                return index.clone();
            }
            let index = Arc::new(SimklHiddenContentIndex::build(&state.snapshot, preference));
            *cache = Some(index.clone());
            index
        })
    }
}

/// The registry's view of `SimklSyncRepository`.
pub struct SimklProfileStorePort {
    core: Arc<Core>,
}
impl SimklProfileStorePort {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
}
impl TrackingProfileStore for SimklProfileStorePort {
    fn provider_id(&self) -> TrackingProviderId { TrackingProviderId::Simkl }
    fn on_profile_changed(&self) { self.core.app().tracking.simkl_sync_repository.on_profile_changed() }
    fn clear_local_state(&self) { self.core.app().tracking.simkl_sync_repository.clear_local_state() }
    fn remove_stored_profile(&self, profile_id: i32) {
        self.core.app().tracking.simkl_sync_repository.remove_stored_profile(profile_id)
    }
}
