//! MdbListTracker, TrackingLibraryProvider, TrackingProgressProvider, TrackingWrites, WatchedSyncAdapter.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use async_trait::async_trait;

use super::account::MdbListAccountController;
use super::auth::{account_changed, MdbListAuthRepository, MdbListAuthStore, MdbListCancelled};
use super::http::{MdbListApiClient, MdbListApiException, MdbListHttpClient};
use super::library::{MdbListLibraryService, MdbListLibrarySorter, MdbListLibraryWriter, WATCHLIST_KEY};
use super::projection::{in_addon_numbering, MdbListEpisodeMappingService, MdbListRemapCache};
use super::sync::MdbListSyncRepository;
use super::writes::{to_mdb_list_ids, MdbListWrites};
use crate::core::{Core, StateFlow};
use crate::library::LibraryItem;
use crate::tracking::{
    build_tracking_media_reference, ChangeSignal, TrackingAuthProvider, TrackingCapability, TrackingHistoryItem,
    TrackingHistoryWriter, TrackingLibraryProvider, TrackingLibrarySnapshot, TrackingLibrarySorter, TrackingListManager,
    TrackingMediaReference, TrackingMembershipResolution, TrackingMutationResult, TrackingProfileStore,
    TrackingProgressProvider, TrackingProgressSnapshot, TrackingProviderDescriptor, TrackingProviderId,
    TrackingRatingProvider, TrackingRefreshIntent, TrackingScrobbleAction, TrackingScrobbleEvent, TrackingScrobbler,
    TrackingSeekScrobblePolicy, TrackingWatchedProvider,
};
use crate::watch::watch_progress_models::WatchProgressEntry;
use crate::watch::watched_models::WatchedItem;
use crate::watch::WatchedSyncAdapter;

/// Kotlin `object MdbListTracker`.
pub struct MdbListTracker {
    core: Arc<Core>,
    pub store: MdbListAuthStore,
    pub auth: MdbListAuthRepository,
    pub sync: MdbListSyncRepository,
    pub library: MdbListLibraryService,
    pub account: MdbListAccountController,
    pub is_authenticated: StateFlow<bool>,
    pub http: MdbListHttpClient,
    pub api: MdbListApiClient,
    pub episode_mappings: MdbListEpisodeMappingService,
    pub writes: MdbListWrites,
    /// Kotlin's private `activeProfile` flow; 0 until first read.
    pub(crate) active_profile: StateFlow<i32>,
    registered: AtomicBool,
    /// The one shared `changes` signal, made on first use.
    combined: std::sync::OnceLock<ChangeSignal>,
}

impl MdbListTracker {
    pub fn new(core: Arc<Core>) -> Self {
        let store = MdbListAuthStore::new(core.clone());
        let auth = MdbListAuthRepository::new(core.clone(), store.state.clone());
        Self {
            sync: MdbListSyncRepository::new(core.clone()),
            library: MdbListLibraryService::new(core.clone()),
            account: MdbListAccountController::new(core.clone()),
            is_authenticated: StateFlow::new(false),
            http: MdbListHttpClient::network(core.clone()),
            api: MdbListApiClient::new(core.clone()),
            episode_mappings: MdbListEpisodeMappingService::new(core.clone()),
            writes: MdbListWrites { core: core.clone() },
            active_profile: StateFlow::new(0),
            combined: Default::default(),
            registered: AtomicBool::new(false),
            store,
            auth,
            core,
        }
    }

    pub fn active_profile_id(&self) -> i32 {
        let held = self.active_profile.value();
        if held != 0 {
            return held;
        }
        let id = self.core.app().account.profile_repository.active_profile_id();
        self.active_profile.set(id);
        id
    }

    pub fn account_generation(&self) -> i64 { self.store.scope().generation }

    fn publish_authenticated(&self) {
        let authenticated = self.store.state.with(|s| s.is_authenticated);
        self.is_authenticated.set(authenticated);
    }

    pub fn ensure_loaded(&self) {
        if self.active_profile_id() != self.core.app().account.profile_repository.active_profile_id() {
            self.on_profile_changed();
        }
        self.store.scope();
        self.publish_authenticated();
    }

    pub fn on_profile_changed(&self) {
        self.account.stop_polling();
        // Profiles can use different addons, which number episodes their own way.
        self.episode_mappings.clear();
        let id = self.core.app().account.profile_repository.active_profile_id();
        self.active_profile.set(id);
        self.store.select_profile(id);
        self.publish_authenticated();
    }

    pub fn clear_local_state(&self) {
        self.account.stop_polling();
        self.store.clear_all_profiles();
        self.sync.clear_all_storage();
        self.is_authenticated.set(false);
    }

    pub fn remove_stored_profile(&self, profile_id: i32) {
        self.store.remove_profile(profile_id);
        self.sync.remove_stored(profile_id);
    }

    /// Registers the provider with the tracking registry (Kotlin `register()`) and starts the
    /// collectors Kotlin starts in its `init` blocks.
    pub fn register(&self) {
        if self.registered.swap(true, Ordering::SeqCst) {
            return;
        }
        self.active_profile_id();
        self.store.scope();
        self.publish_authenticated();
        self.sync.start();
        self.observe();
        let core = self.core.clone();
        let app = core.app();
        let registry = &app.tracking.tracking_provider_registry;
        registry.register(Arc::new(AuthAdapter { core: core.clone() }));
        let writes = Arc::new(WritesAdapter { core: core.clone() });
        registry.register_history_writer(writes.clone());
        registry.register_scrobbler(writes);
        registry.register_progress_provider(Arc::new(ProgressAdapter { core: core.clone(), entries: Default::default() }));
        registry.register_watched_provider(Arc::new(WatchedAdapter {
            core: core.clone(), items: Default::default(), keys: Default::default(),
        }));
        registry.register_library_provider(Arc::new(LibraryAdapter { core: core.clone() }));
        registry.register_rating_provider(Arc::new(RatingAdapter { core }));
    }

    /// Forwards account, sync, profile and mapping changes to `is_authenticated`, the settings
    /// and the library's change signal.
    fn observe(&self) {
        let core = self.core.clone();
        let mut auth = self.store.state.subscribe();
        let mut sync = self.sync.state.subscribe();
        let mut profile = self.active_profile.subscribe();
        tokio::spawn(async move {
            loop {
                {
                    let app = core.app();
                    let tracker = &app.metadata.mdb_list_tracker;
                    let state = auth.borrow_and_update().clone();
                    sync.borrow_and_update();
                    let active = *profile.borrow_and_update();
                    tracker.is_authenticated.set(state.scope.profile_id == active && state.is_authenticated);
                    app.metadata.mdb_list_settings_repository.republish();
                    tracker.library.bump();
                }
                let closed = tokio::select! {
                    changed = auth.changed() => changed.is_err(),
                    changed = sync.changed() => changed.is_err(),
                    changed = profile.changed() => changed.is_err(),
                };
                if closed {
                    return;
                }
            }
        });
    }

    /// Kotlin `changes`: emits for sync, account, profile and episode-mapping changes.
    fn combined_changes(&self) -> ChangeSignal {
        self.combined.get_or_init(|| self.follow_changes()).clone()
    }

    fn follow_changes(&self) -> ChangeSignal {
        let signal: ChangeSignal = StateFlow::new(0);
        let out = signal.clone();
        let mut library = self.library.changes.subscribe();
        let mut mappings = self.episode_mappings.remapped.subscribe();
        tokio::spawn(async move {
            loop {
                let closed = tokio::select! {
                    changed = library.changed() => changed.is_err(),
                    changed = mappings.changed() => changed.is_err(),
                };
                if closed {
                    return;
                }
                out.modify(|v| *v += 1);
            }
        });
        signal
    }
}

// ---- TrackingAuthProvider ----

struct AuthAdapter { core: Arc<Core> }

impl TrackingProfileStore for AuthAdapter {
    fn provider_id(&self) -> TrackingProviderId { TrackingProviderId::Mdblist }
    fn on_profile_changed(&self) { self.core.app().metadata.mdb_list_tracker.on_profile_changed() }
    fn clear_local_state(&self) { self.core.app().metadata.mdb_list_tracker.clear_local_state() }
    fn remove_stored_profile(&self, profile_id: i32) {
        self.core.app().metadata.mdb_list_tracker.remove_stored_profile(profile_id)
    }
}
impl TrackingAuthProvider for AuthAdapter {
    fn descriptor(&self) -> TrackingProviderDescriptor {
        use TrackingCapability::*;
        TrackingProviderDescriptor {
            id: TrackingProviderId::Mdblist,
            display_name: "MDBList".into(),
            capabilities: HashSet::from([
                Authentication, WatchedRead, WatchedWrite, ProgressRead, ProgressWrite, Scrobble,
                LibraryRead, LibraryWrite, Ratings,
            ]),
        }
    }
    fn account_generation(&self) -> i64 { self.core.app().metadata.mdb_list_tracker.account_generation() }
    fn is_authenticated(&self) -> StateFlow<bool> { self.core.app().metadata.mdb_list_tracker.is_authenticated.clone() }
    fn ensure_loaded(&self) { self.core.app().metadata.mdb_list_tracker.ensure_loaded() }
}

// ---- MdbListTrackingWrites.kt ----

async fn numbered(core: &Core, media: TrackingMediaReference) -> TrackingMediaReference {
    let app = core.app();
    let tracker = &app.metadata.mdb_list_tracker;
    let projection = tracker.sync.current_projection();
    tracker.episode_mappings.to_mdb_list_numbering(media, &projection).await
}

struct WritesAdapter { core: Arc<Core> }

#[async_trait]
impl TrackingHistoryWriter for WritesAdapter {
    fn provider_id(&self) -> TrackingProviderId { TrackingProviderId::Mdblist }
    // MDBList reads episode numbers in TMDB's numbering, which can differ from the addon's.
    async fn add_to_history(&self, profile_id: i32, items: &[TrackingHistoryItem]) -> anyhow::Result<TrackingMutationResult> {
        let app = self.core.app();
        let scope = app.metadata.mdb_list_tracker.sync.scope_for(profile_id)?;
        let mut mapped = Vec::with_capacity(items.len());
        for item in items {
            mapped.push(TrackingHistoryItem {
                media: numbered(&self.core, item.media.clone()).await,
                watched_at_epoch_ms: item.watched_at_epoch_ms,
            });
        }
        app.metadata.mdb_list_tracker.writes.history_add(scope, mapped).await
    }
    async fn remove_from_history(&self, profile_id: i32, items: &[TrackingMediaReference]) -> anyhow::Result<TrackingMutationResult> {
        let app = self.core.app();
        let scope = app.metadata.mdb_list_tracker.sync.scope_for(profile_id)?;
        let mut mapped = Vec::with_capacity(items.len());
        for item in items {
            mapped.push(numbered(&self.core, item.clone()).await);
        }
        app.metadata.mdb_list_tracker.writes.history_remove(scope, mapped).await
    }
}

#[async_trait]
impl TrackingScrobbler for WritesAdapter {
    fn provider_id(&self) -> TrackingProviderId { TrackingProviderId::Mdblist }
    fn seek_scrobble_policy(&self) -> TrackingSeekScrobblePolicy { TrackingSeekScrobblePolicy::StopAndRestart }
    async fn scrobble(&self, profile_id: i32, action: TrackingScrobbleAction, event: &TrackingScrobbleEvent) -> anyhow::Result<()> {
        let app = self.core.app();
        let scope = app.metadata.mdb_list_tracker.sync.scope_for(profile_id)?;
        let event = TrackingScrobbleEvent {
            media: numbered(&self.core, event.media.clone()).await,
            progress_percent: event.progress_percent,
        };
        app.metadata.mdb_list_tracker.writes.scrobble(scope, action, event).await
    }
}

// ---- MdbListUserRatings ----

struct RatingAdapter { core: Arc<Core> }

#[async_trait]
impl TrackingRatingProvider for RatingAdapter {
    fn provider_id(&self) -> TrackingProviderId { TrackingProviderId::Mdblist }
    fn supports(&self, media: &TrackingMediaReference) -> bool { to_mdb_list_ids(&media.ids).is_some() }
    fn rating(&self, media: &TrackingMediaReference) -> Option<f64> {
        self.core.app().metadata.mdb_list_tracker.writes.user_rating(media)
    }
    async fn rate(&self, profile_id: i32, media: &TrackingMediaReference, rating: Option<i32>) -> anyhow::Result<TrackingMutationResult> {
        let app = self.core.app();
        app.metadata.mdb_list_tracker.writes.rate(profile_id, media, rating).await
    }
    fn on_enabled(&self) {
        self.core.app().metadata.mdb_list_tracker.sync.refresh_async(TrackingRefreshIntent::Invalidated);
    }
}

// ---- MdbListTrackingLibraryProvider.kt ----

struct LibraryAdapter { core: Arc<Core> }

#[async_trait]
impl TrackingLibraryProvider for LibraryAdapter {
    fn provider_id(&self) -> TrackingProviderId { TrackingProviderId::Mdblist }
    fn list_sorter(&self) -> Option<Arc<dyn TrackingLibrarySorter>> {
        Some(Arc::new(MdbListLibrarySorter { core: self.core.clone() }))
    }
    fn list_manager(&self) -> Option<Arc<dyn TrackingListManager>> {
        Some(Arc::new(MdbListLibraryWriter { core: self.core.clone() }))
    }
    fn changes(&self) -> ChangeSignal { self.core.app().metadata.mdb_list_tracker.library.changes.clone() }
    fn connection_refresh_intent(&self) -> TrackingRefreshIntent { TrackingRefreshIntent::Automatic }
    fn ensure_loaded(&self) { self.core.app().metadata.mdb_list_tracker.ensure_loaded() }
    fn prepare(&self) { self.core.app().metadata.mdb_list_tracker.library.prepare() }
    async fn refresh(&self, intent: TrackingRefreshIntent) -> anyhow::Result<()> {
        let app = self.core.app();
        app.metadata.mdb_list_tracker.library.refresh(intent).await
    }
    fn snapshot(&self) -> TrackingLibrarySnapshot { self.core.app().metadata.mdb_list_tracker.library.snapshot() }
    fn contains(&self, content_id: &str, content_type: Option<&str>) -> bool {
        self.core.app().metadata.mdb_list_tracker.library.find(content_id, content_type).is_some()
    }
    fn find(&self, content_id: &str) -> Option<LibraryItem> {
        self.core.app().metadata.mdb_list_tracker.library.find(content_id, None)
    }
    async fn membership(&self, item: &LibraryItem) -> anyhow::Result<BTreeMap<String, bool>> {
        let app = self.core.app();
        app.metadata.mdb_list_tracker.library.membership_snapshot(item).await
    }
    fn toggled_default_membership(&self, current: &BTreeMap<String, bool>) -> BTreeMap<String, bool> {
        let mut out = current.clone();
        out.insert(WATCHLIST_KEY.into(), current.get(WATCHLIST_KEY) != Some(&true));
        out
    }
    async fn apply_membership(
        &self,
        profile_id: i32,
        item: &LibraryItem,
        desired_membership: &BTreeMap<String, bool>,
        _destructive_removal_confirmed: bool,
    ) -> anyhow::Result<Option<TrackingMembershipResolution>> {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        if tracker.sync.current_scope()?.profile_id != profile_id {
            return Err(MdbListCancelled("MDBList profile changed").into());
        }
        tracker.library.apply_membership_changes(item, desired_membership).await?;
        Ok(None)
    }
}

// ---- MdbListTrackingProgressProvider.kt ----

struct ProgressAdapter {
    core: Arc<Core>,
    entries: MdbListRemapCache<Vec<WatchProgressEntry>>,
}

#[async_trait]
impl TrackingProgressProvider for ProgressAdapter {
    fn provider_id(&self) -> TrackingProviderId { TrackingProviderId::Mdblist }
    fn changes(&self) -> ChangeSignal { self.core.app().metadata.mdb_list_tracker.combined_changes() }
    fn owns_completed_history_projection(&self) -> bool { true }
    fn provides_complete_metadata(&self) -> bool { false }
    fn show_id_siblings(&self) -> HashMap<String, HashSet<String>> {
        self.core.app().metadata.mdb_list_tracker.sync.current_projection().show_id_siblings.clone()
    }
    fn ensure_loaded(&self) { self.core.app().metadata.mdb_list_tracker.ensure_loaded() }
    async fn refresh(&self, force: bool, _source_changed: bool) -> anyhow::Result<()> {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        tracker.ensure_loaded();
        let intent = if force { TrackingRefreshIntent::UserInitiated } else { TrackingRefreshIntent::Automatic };
        tracker.sync.refresh(intent).await
    }
    /// Episodes of shows with a known mapping come in the addon's numbering.
    fn snapshot(&self) -> TrackingProgressSnapshot {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        let projection = tracker.sync.current_projection();
        let scope = tracker.sync.current_scope().ok();
        let state = Some(tracker.sync.state.value()).filter(|s| s.scope == scope);
        tracker.episode_mappings.prefetch(
            projection.progress.iter().filter(|e| e.season_number.is_some()).map(|e| e.parent_meta_id.clone()).collect(),
            projection.clone(),
        );
        let remapped = tracker.episode_mappings.remapped.value();
        let entries = self.entries.get(&projection, remapped.version, || {
            projection.progress.iter().chain(projection.next_up_seeds.iter()).cloned()
                .map(|entry| match remapped.get(&entry.parent_meta_id) {
                    Some(mapping) => in_addon_numbering(entry, &mapping),
                    None => entry,
                })
                .collect()
        });
        TrackingProgressSnapshot {
            entries,
            hidden_content_ids: projection.hidden_content_ids.clone(),
            has_loaded_remote_progress: state.as_ref().is_some_and(|s| s.has_loaded()),
            error_message: state.and_then(|s| s.error).map(|e| e.message().to_string()),
        }
    }
    async fn prepare_next_up_progress_entries(&self, entries: Vec<WatchProgressEntry>, content_id: &str) -> Vec<WatchProgressEntry> {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        // snapshot() already moved the entries of shows whose mapping was known.
        if tracker.episode_mappings.cached(content_id).is_some() {
            return entries;
        }
        let projection = tracker.sync.current_projection();
        let Some(mapping) = tracker.episode_mappings.resolve(content_id, &projection).await else { return entries };
        entries.into_iter()
            .map(|entry| {
                if entry.parent_meta_id == content_id && entry.tracking_provider_id.as_deref() == Some("mdblist") {
                    in_addon_numbering(entry, &mapping)
                } else {
                    entry
                }
            })
            .collect()
    }
    async fn remove_progress(&self, entries: &[WatchProgressEntry]) -> anyhow::Result<()> {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        let scope = tracker.sync.current_scope()?;
        let mut seen = HashSet::new();
        for entry in entries {
            let (season, episode) = (entry.season_number, entry.episode_number);
            if !seen.insert((entry.parent_meta_id.clone(), season, episode)) {
                continue;
            }
            // Only entries of shows with a known mapping were moved to the addon's numbering.
            let tmdb = match (season, episode) {
                (Some(s), Some(e)) => tracker.episode_mappings.cached(&entry.parent_meta_id)
                    .filter(|m| m.remaps())
                    .and_then(|m| m.to_tmdb(s, e, Some(&entry.video_id)).map(|t| (t.season, t.episode))),
                _ => None,
            };
            tracker.writes
                .clear_scrobble(scope, &entry.parent_meta_id, tmdb.map(|t| t.0).or(season), tmdb.map(|t| t.1).or(episode))
                .await?;
        }
        Ok(())
    }
    fn normalize_parent_content_id(&self, parent_content_id: &str, _video_id: Option<&str>) -> String {
        self.core.app().metadata.mdb_list_tracker.sync.current_projection()
            .canonical_content_id(parent_content_id)
            .unwrap_or_else(|| parent_content_id.to_string())
    }
    fn is_hidden_from_progress(&self, content_id: &str) -> bool {
        self.core.app().metadata.mdb_list_tracker.sync.current_projection().is_hidden(content_id, None)
    }
    async fn refresh_episode_progress(&self, content_id: &str, force_refresh: bool) {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        let intent = if force_refresh { TrackingRefreshIntent::UserInitiated } else { TrackingRefreshIntent::Automatic };
        let _ = tracker.sync.refresh(intent).await;
        // The details screen needs the mapping whenever MDBList has any of the show's episodes.
        let projection = tracker.sync.current_projection();
        if projection.show_id_siblings.contains_key(content_id) {
            tracker.episode_mappings.resolve(content_id, &projection).await;
        }
    }
}

// ---- MdbListWatchedSyncAdapter.kt ----

struct WatchedAdapter {
    core: Arc<Core>,
    items: MdbListRemapCache<Vec<WatchedItem>>,
    keys: Arc<MdbListRemapCache<BTreeSet<String>>>,
}

fn current_watched_keys(core: &Core, cache: &MdbListRemapCache<BTreeSet<String>>) -> BTreeSet<String> {
    let app = core.app();
    let tracker = &app.metadata.mdb_list_tracker;
    let projection = tracker.sync.current_projection();
    let remapped = tracker.episode_mappings.remapped.value();
    if remapped.mappings.is_empty() {
        return projection.watched_keys.clone();
    }
    cache.get(&projection, remapped.version, || projection.watched_keys(&|id| remapped.get(id)))
}

async fn references(core: &Core, items: &[WatchedItem]) -> Vec<(TrackingMediaReference, i64)> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let reference = build_tracking_media_reference(
            &item.r#type, &item.id, item.video_id.as_deref(), Some(&item.name), item.release_info.as_deref(),
            item.season, item.episode, None,
        );
        out.push((numbered(core, reference).await, item.marked_at_epoch_ms));
    }
    out
}

#[async_trait]
impl WatchedSyncAdapter for WatchedAdapter {
    // Episodes of shows with a known mapping are listed in the addon's numbering.
    async fn pull(&self, profile_id: i32, _page_size: i32) -> anyhow::Result<Vec<WatchedItem>> {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        let scope = tracker.sync.scope_for(profile_id)?;
        tracker.sync.refresh(TrackingRefreshIntent::Automatic).await?;
        if tracker.sync.current_scope()? != scope {
            return Err(account_changed());
        }
        let state = tracker.sync.state.value();
        if !state.has_loaded() && state.error.is_some() {
            return Err(MdbListApiException::code("sync_unavailable").into());
        }
        let projection = tracker.sync.current_projection();
        let remapped = tracker.episode_mappings.remapped.value();
        if remapped.mappings.is_empty() {
            return Ok(projection.watched_items.clone());
        }
        Ok(self.items.get(&projection, remapped.version, || projection.watched_items(&|id| remapped.get(id))))
    }
    async fn pull_extra_watched_keys(&self, profile_id: i32) -> anyhow::Result<BTreeSet<String>> {
        self.core.app().metadata.mdb_list_tracker.sync.scope_for(profile_id)?;
        Ok(current_watched_keys(&self.core, &self.keys))
    }
    fn observe_extra_watched_keys(&self, profile_id: i32) -> StateFlow<BTreeSet<String>> {
        let flow: StateFlow<BTreeSet<String>> = StateFlow::new(BTreeSet::new());
        let out = flow.clone();
        let core = self.core.clone();
        let cache = self.keys.clone();
        let changes = self.core.app().metadata.mdb_list_tracker.combined_changes();
        let mut changes = changes.subscribe();
        tokio::spawn(async move {
            loop {
                changes.borrow_and_update();
                let active = core.app().metadata.mdb_list_tracker.active_profile_id();
                out.set(if profile_id == active { current_watched_keys(&core, &cache) } else { BTreeSet::new() });
                if changes.changed().await.is_err() {
                    return;
                }
            }
        });
        flow
    }
    async fn push(&self, profile_id: i32, items: &[WatchedItem]) -> anyhow::Result<()> {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        let scope = tracker.sync.scope_for(profile_id)?;
        let history = references(&self.core, items).await.into_iter()
            .map(|(media, at)| TrackingHistoryItem { media, watched_at_epoch_ms: Some(at) })
            .collect();
        let result = tracker.writes.history_add(scope, history).await?;
        anyhow::ensure!(result.is_complete(), "MDBList could not match {} watched items", result.not_found_count);
        Ok(())
    }
    async fn delete(&self, profile_id: i32, items: &[WatchedItem]) -> anyhow::Result<()> {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        let scope = tracker.sync.scope_for(profile_id)?;
        let media = references(&self.core, items).await.into_iter().map(|(media, _)| media).collect();
        let result = tracker.writes.history_remove(scope, media).await?;
        anyhow::ensure!(result.is_complete(), "MDBList could not match {} watched items", result.not_found_count);
        Ok(())
    }
}

impl TrackingWatchedProvider for WatchedAdapter {
    fn provider_id(&self) -> TrackingProviderId { TrackingProviderId::Mdblist }
}
