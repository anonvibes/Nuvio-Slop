//! SimklApplicationAdapters.kt: watched-item sync and the continue-watching progress source.
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::Mutex;

use crate::app::App;
use crate::core::{Core, StateFlow};
use crate::tracking::tracking_media::TrackingMediaReference;
use crate::tracking::tracking_provider::TrackingProviderId;
use crate::tracking::tracking_reads::*;
use crate::tracking::tracking_writes::*;
use crate::watch::{WatchProgressEntry, WatchedItem, WatchedSyncAdapter};

use super::simkl_anime_id_preference::SimklAnimeIdPreference;
use super::simkl_api_client::{SimklApiRequest, SimklHttpMethod};
use super::simkl_diagnostics::{log_projection, SimklRefreshOrigin};
use super::simkl_mutation_repository::SimklMutationPort;
use super::simkl_playback_reconciliation::SimklHiddenContentIndex;
use super::simkl_projections::*;
use super::simkl_sync_models::*;
use super::simkl_sync_models::SimklSyncUiState;

const SIMKL_PLAYBACK_PROGRESS_KEY_PREFIX: &str = "simkl-playback:";

fn extra_watched_keys(snapshot: &SimklSyncSnapshot, preference: SimklAnimeIdPreference) -> BTreeSet<String> {
    let mut keys = anime_alternate_watched_keys(snapshot, preference);
    keys.extend(movie_alternate_watched_keys(snapshot, preference));
    keys
}

pub struct SimklWatchedSyncAdapter {
    core: Arc<Core>,
    extra_keys: StateFlow<BTreeSet<String>>,
}

impl SimklWatchedSyncAdapter {
    pub fn new(core: Arc<Core>) -> Self { Self { core, extra_keys: StateFlow::new(BTreeSet::new()) } }

    pub fn start_observing(&self, app: &App) {
        let core = self.core.clone();
        let extra_keys = self.extra_keys.clone();
        app.tracking.simkl_sync_repository.state.collect(move |state: SimklSyncUiState| {
            let app = core.app();
            app.tracking.simkl_anime_watched_fallback.clear_optimistic_removals();
            let preference = app.tracking.simkl_sync_repository.anime_id_preference();
            extra_keys.set(extra_watched_keys(&state.snapshot, preference));
            async {}
        });
    }

    async fn refresh_for_watched_items(&self) {
        self.core
            .app()
            .tracking
            .simkl_sync_repository
            .refresh_from(TrackingRefreshIntent::Automatic, SimklRefreshOrigin::WatchedItems)
            .await;
    }

    fn is_active_profile(&self, profile_id: i32) -> bool {
        self.core.app().account.profile_repository.active_profile_id() == profile_id
    }
}

/// A mark without episode coordinates describes a whole series: Simkl would mark every episode
/// watched. Only films may travel without them.
fn is_whole_series_mark(item: &WatchedItem) -> bool {
    item.season.is_none()
        && item.episode.is_none()
        && !["movie", "film"].contains(&item.r#type.trim().to_lowercase().as_str())
}

pub fn simkl_history_push_items(items: &[WatchedItem]) -> Vec<WatchedItem> {
    items.iter().filter(|i| !is_whole_series_mark(i)).cloned().collect()
}

/// Episodes and films. A removal without an episode number would otherwise wipe a whole show.
pub fn simkl_history_removal_items(items: &[WatchedItem]) -> Vec<WatchedItem> {
    simkl_history_push_items(items).into_iter().filter(|i| i.season.is_none() == i.episode.is_none()).collect()
}

fn watched_reference(
    snapshot: &SimklSyncSnapshot,
    item: &WatchedItem,
    preference: SimklAnimeIdPreference,
) -> TrackingMediaReference {
    media_reference(
        snapshot,
        &item.id,
        &item.r#type,
        MediaReferenceFields {
            title: Some(&item.name),
            release_info: item.release_info.as_deref(),
            season: item.season,
            episode: item.episode,
            episode_title: None,
            video_id: item.video_id.as_deref(),
            poster_url: item.poster.as_deref(),
        },
        preference,
    )
}

fn check_complete(result: &TrackingMutationResult) -> anyhow::Result<()> {
    anyhow::ensure!(
        result.is_complete(),
        "Simkl could not match {} of {} watched items",
        result.not_found_count,
        result.attempted_count
    );
    Ok(())
}

#[async_trait]
impl WatchedSyncAdapter for SimklWatchedSyncAdapter {
    async fn pull(&self, profile_id: i32, _page_size: i32) -> anyhow::Result<Vec<WatchedItem>> {
        if !self.is_active_profile(profile_id) {
            return Ok(Vec::new());
        }
        self.refresh_for_watched_items().await;
        let repository = &self.core.app().tracking.simkl_sync_repository;
        let preference = repository.anime_id_preference();
        let snapshot = repository.state.value().snapshot;
        let projection = to_simkl_watched_projection(&snapshot, preference);
        log_projection("items-pull", &snapshot, &projection);
        Ok(projection.items)
    }

    // Simkl "completed" is every episode, Nuvio's is every available one: let local checks decide.
    async fn pull_fully_watched_series_keys(&self, _profile_id: i32) -> anyhow::Result<Option<BTreeSet<String>>> {
        Ok(None)
    }

    async fn pull_extra_watched_keys(&self, profile_id: i32) -> anyhow::Result<BTreeSet<String>> {
        if !self.is_active_profile(profile_id) {
            return Ok(BTreeSet::new());
        }
        self.refresh_for_watched_items().await;
        let repository = &self.core.app().tracking.simkl_sync_repository;
        let preference = repository.anime_id_preference();
        Ok(repository.state.with(|s| extra_watched_keys(&s.snapshot, preference)))
    }

    fn observe_extra_watched_keys(&self, _profile_id: i32) -> StateFlow<BTreeSet<String>> {
        self.extra_keys.clone()
    }

    async fn push(&self, profile_id: i32, items: &[WatchedItem]) -> anyhow::Result<()> {
        if !self.is_active_profile(profile_id) || items.is_empty() {
            return Ok(());
        }
        let pushable = simkl_history_push_items(items);
        if pushable.is_empty() {
            crate::core::log::line("SimklWatched", &format!("Skipped {} Simkl history items: nothing but whole-series marks", items.len()));
            return Ok(());
        }
        let repository = &self.core.app().tracking.simkl_sync_repository;
        repository.ensure_loaded();
        let preference = repository.anime_id_preference();
        let history: Vec<TrackingHistoryItem> = repository.state.with(|s| {
            pushable
                .iter()
                .map(|item| TrackingHistoryItem {
                    media: watched_reference(&s.snapshot, item, preference),
                    watched_at_epoch_ms: Some(item.marked_at_epoch_ms),
                })
                .collect()
        });
        let port = SimklMutationPort::new(self.core.clone());
        check_complete(&TrackingHistoryWriter::add_to_history(&port, profile_id, &history).await?)
    }

    async fn delete(&self, profile_id: i32, items: &[WatchedItem]) -> anyhow::Result<()> {
        if !self.is_active_profile(profile_id) || items.is_empty() {
            return Ok(());
        }
        let removable = simkl_history_removal_items(items);
        if removable.is_empty() {
            return Ok(());
        }
        let app = self.core.app();
        for video_id in removable.iter().filter_map(|i| i.video_id.as_deref()) {
            app.tracking.simkl_anime_watched_fallback.mark_optimistically_removed(video_id);
        }
        let repository = &app.tracking.simkl_sync_repository;
        repository.ensure_loaded();
        let preference = repository.anime_id_preference();
        let media: Vec<_> = repository.state.with(|s| {
            removable
                .iter()
                .map(|item| {
                    let reference = watched_reference(&s.snapshot, item, preference);
                    resolve_anime_episode_for_simkl(&enrich_media_reference(&s.snapshot, &reference))
                })
                .collect()
        });
        let port = SimklMutationPort::new(self.core.clone());
        check_complete(&TrackingHistoryWriter::remove_from_history(&port, profile_id, &media).await?)
    }
}

impl TrackingWatchedProvider for SimklWatchedSyncAdapter {
    fn provider_id(&self) -> TrackingProviderId { TrackingProviderId::Simkl }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SimklProgressUiState {
    pub entries: Vec<WatchProgressEntry>,
    pub is_loading: bool,
    pub has_loaded_remote_progress: bool,
    pub error_message: Option<String>,
    pub hidden_content_ids: HashSet<String>,
}

pub struct SimklProgressRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<SimklProgressUiState>,
    pub changes: ChangeSignal,
    /// Serializes publication and holds the last projection.
    projection_cache: Mutex<Option<(SimklSyncSnapshot, i64, Vec<WatchProgressEntry>)>>,
}

impl SimklProgressRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            ui_state: StateFlow::new(SimklProgressUiState::default()),
            changes: StateFlow::new(0),
            projection_cache: Mutex::new(None),
        }
    }

    pub fn start_observing(&self) {
        let core = self.core.clone();
        self.core.app().tracking.simkl_sync_repository.state.collect(move |_| {
            core.app().tracking.simkl_progress_repository.publish();
            async {}
        });
    }

    pub fn ensure_loaded(&self) {
        let app = self.core.app();
        app.tracking.simkl_auth_repository.ensure_loaded();
        app.tracking.simkl_sync_repository.ensure_loaded();
        self.publish();
    }

    pub async fn refresh(&self, intent: TrackingRefreshIntent) {
        self.core.app().tracking.simkl_sync_repository.refresh_from(intent, SimklRefreshOrigin::Progress).await;
        self.publish();
    }

    pub async fn remove_progress(&self, entries: &[WatchProgressEntry]) {
        let mut session_ids: Vec<i64> = Vec::new();
        for entry in entries {
            let id = entry
                .progress_key
                .as_deref()
                .and_then(|k| k.strip_prefix(SIMKL_PLAYBACK_PROGRESS_KEY_PREFIX))
                .and_then(|k| k.parse::<i64>().ok())
                .filter(|id| *id > 0);
            if let Some(id) = id.filter(|id| !session_ids.contains(id)) {
                session_ids.push(id);
            }
        }
        if session_ids.is_empty() {
            return;
        }
        let app = self.core.app();
        let mut removed = HashSet::new();
        for session_id in session_ids {
            let request = SimklApiRequest::new(SimklHttpMethod::Delete, format!("/sync/playback/{session_id}"));
            match app.tracking.simkl_api.execute(request).await {
                Ok(_) => {
                    removed.insert(session_id);
                }
                Err(error) => {
                    crate::core::log::line("SimklProgress", &format!("Failed to remove Simkl playback: {error}"));
                }
            }
        }
        app.tracking.simkl_sync_repository.commit_playback_removal(&removed).await;
    }

    fn publish(&self) {
        let app = self.core.app();
        let mut cache = self.projection_cache.lock();
        let repository = &app.tracking.simkl_sync_repository;
        let preference = repository.anime_id_preference();
        let state = repository.state.value();
        let entries = match cache.as_ref() {
            Some((snapshot, version, entries)) if *version == state.projection_version && *snapshot == state.snapshot => {
                entries.clone()
            }
            _ => {
                let entries = to_simkl_progress_entries(&state.snapshot, preference);
                *cache = Some((state.snapshot.clone(), state.projection_version, entries.clone()));
                entries
            }
        };
        let next = SimklProgressUiState {
            entries,
            is_loading: state.is_loading,
            has_loaded_remote_progress: state.has_loaded && state.error_message.is_none(),
            hidden_content_ids: SimklHiddenContentIndex::build(&state.snapshot, preference).canonical_content_ids,
            error_message: state.error_message,
        };
        if self.ui_state.with(|current| *current != next) {
            self.ui_state.force_set(next);
            self.changes.modify(|v| *v += 1);
        }
    }
}

pub struct SimklTrackingProgressProvider {
    core: Arc<Core>,
}

impl SimklTrackingProgressProvider {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
}

#[async_trait]
impl TrackingProgressProvider for SimklTrackingProgressProvider {
    fn provider_id(&self) -> TrackingProviderId { TrackingProviderId::Simkl }
    fn changes(&self) -> ChangeSignal { self.core.app().tracking.simkl_progress_repository.changes.clone() }

    fn show_id_siblings(&self) -> HashMap<String, HashSet<String>> {
        let repository = &self.core.app().tracking.simkl_sync_repository;
        let preference = repository.anime_id_preference();
        repository.state.with(|s| to_simkl_show_id_siblings(&s.snapshot, preference))
    }

    fn provides_complete_metadata(&self) -> bool { false }

    fn ensure_loaded(&self) { self.core.app().tracking.simkl_progress_repository.ensure_loaded(); }

    fn on_profile_changed(&self) { self.core.app().tracking.simkl_progress_repository.ensure_loaded(); }

    async fn refresh(&self, _force: bool, _source_changed: bool) -> anyhow::Result<()> {
        self.core.app().tracking.simkl_progress_repository.refresh(TrackingRefreshIntent::Automatic).await;
        Ok(())
    }

    fn snapshot(&self) -> TrackingProgressSnapshot {
        let state = self.core.app().tracking.simkl_progress_repository.ui_state.value();
        TrackingProgressSnapshot {
            entries: state.entries,
            hidden_content_ids: state.hidden_content_ids,
            has_loaded_remote_progress: state.has_loaded_remote_progress,
            error_message: state.error_message,
        }
    }

    async fn remove_progress(&self, entries: &[WatchProgressEntry]) -> anyhow::Result<()> {
        self.core.app().tracking.simkl_progress_repository.remove_progress(entries).await;
        Ok(())
    }

    fn is_hidden_from_progress(&self, content_id: &str) -> bool {
        self.core.app().tracking.simkl_sync_repository.hidden_content_index().contains(content_id)
    }

    fn normalize_parent_content_id(&self, parent_content_id: &str, _video_id: Option<&str>) -> String {
        let repository = &self.core.app().tracking.simkl_sync_repository;
        let preference = repository.anime_id_preference();
        repository
            .state
            .with(|s| resolve_canonical_content_id(&s.snapshot, parent_content_id, preference))
            .unwrap_or_else(|| parent_content_id.to_string())
    }
}

/// Kotlin `SimklHistoryPushGuardTest`: nothing but a film leaves without episode coordinates.
#[cfg(test)]
mod history_push_guard_tests {
    use super::*;

    fn mark(kind: &str, season: Option<i32>, episode: Option<i32>) -> WatchedItem {
        serde_json::from_value(serde_json::json!({
            "id": "tt2861424", "type": kind, "name": "Rick and Morty", "season": season, "episode": episode,
            "markedAtEpochMs": 1_700_000_000_000_i64,
        }))
        .expect("mark")
    }

    #[test]
    fn a_series_without_an_episode_is_never_pushed_or_removed() {
        for kind in ["series", "show", "tv", "anime", "documentary-series"] {
            assert!(simkl_history_push_items(&[mark(kind, None, None)]).is_empty(), "{kind}");
        }
        assert!(simkl_history_removal_items(&[mark("series", None, None), mark("series", Some(1), None)]).is_empty());
    }

    #[test]
    fn films_and_episodes_travel() {
        for kind in ["movie", "film", "Movie"] {
            assert_eq!(simkl_history_push_items(&[mark(kind, None, None)]).len(), 1, "{kind}");
        }
        assert_eq!(simkl_history_removal_items(&[mark("movie", None, None)]).len(), 1);
        assert_eq!(simkl_history_removal_items(&[mark("series", Some(1), Some(1))]).len(), 1);
        let pushed = simkl_history_push_items(&[
            mark("series", None, None),
            mark("series", Some(1), Some(1)),
            mark("series", Some(9), Some(10)),
            mark("movie", None, None),
        ]);
        let numbers: Vec<_> = pushed.iter().map(|i| (i.season, i.episode)).collect();
        assert_eq!(numbers, [(Some(1), Some(1)), (Some(9), Some(10)), (None, None)]);
    }
}
