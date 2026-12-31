//! Port of watched/WatchedRepository.kt, WatchedItemsStore.kt, WatchedStorage(.desktop).kt.
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use parking_lot::{Mutex, MutexGuard};

use crate::account::AuthState;
use crate::content::{AddonLibraryAction, MetaDetails, MetaVideo, ADDON_LIBRARY_RESOURCE};
use crate::core::{Core, StateFlow};
use crate::servers::ServerWatched;
use crate::tracking::{
    effective_watch_progress_source, ensure_tracking_providers_registered, TrackingProviderId, WatchProgressSource,
};
use super::stored_watched_payload::{
    compact_extra_watched_keys, compact_provider_watched_items, expand_extra_watched_keys, expand_provider_watched_items,
    StoredProviderWatchedPayload, StoredWatchedPayload,
};
use super::sync::{WatchedDeltaEvent, WatchedSyncAdapter};
use super::watched_models::{
    has_watched_all_main_season_episodes, normalize_watched_marked_at_epoch_ms, to_series_watched_item, watched_item_key,
    watched_item_keys, WatchedItem, WatchedUiState,
};
use super::watching_actions::WatchingState;
use super::watching_domain::is_series_like_watching_content_type;

const WATCHED_ITEMS_PAGE_SIZE: i32 = 900;
const WATCHED_ITEMS_DELTA_PAGE_SIZE: i32 = 900;
const MAX_RESTORABLE_WATCHED_PAYLOAD_CHARS: usize = 4 * 1024 * 1024;
const WATCHED_STORE: &str = "nuvio_watched";

fn key_of(item: &WatchedItem) -> String {
    watched_item_key(&item.r#type, &item.id, item.season, item.episode)
}

/// Kotlin linked map: replacing a key keeps its place.
#[derive(Clone, Default)]
struct OrderedItems {
    map: HashMap<String, (u64, WatchedItem)>,
    next: u64,
}

impl OrderedItems {
    fn insert(&mut self, key: String, item: WatchedItem) {
        match self.map.get_mut(&key) {
            Some(slot) => slot.1 = item,
            None => {
                self.next += 1;
                self.map.insert(key, (self.next, item));
            }
        }
    }
    fn from_items(items: impl IntoIterator<Item = WatchedItem>) -> Self {
        let mut out = Self::default();
        for item in items {
            out.insert(key_of(&item), item);
        }
        out
    }
    fn get(&self, key: &str) -> Option<&WatchedItem> { self.map.get(key).map(|s| &s.1) }
    fn contains_key(&self, key: &str) -> bool { self.map.contains_key(key) }
    fn remove(&mut self, key: &str) -> Option<WatchedItem> { self.map.remove(key).map(|s| s.1) }
    fn entries(&self) -> Vec<(&String, &WatchedItem)> {
        let mut all: Vec<(&String, &(u64, WatchedItem))> = self.map.iter().collect();
        all.sort_by_key(|(_, slot)| slot.0);
        all.into_iter().map(|(k, slot)| (k, &slot.1)).collect()
    }
    fn values(&self) -> Vec<WatchedItem> { self.entries().into_iter().map(|(_, v)| v.clone()).collect() }
}

fn merge_watched_snapshot(
    server_items: &[WatchedItem],
    local_items: &[WatchedItem],
    dirty_keys: &BTreeSet<String>,
    acknowledge_dirty_by_presence: bool,
) -> (OrderedItems, BTreeSet<String>) {
    let mut remote = OrderedItems::from_items(server_items.iter().map(WatchedItem::normalized_marked_at));
    let local = OrderedItems::from_items(local_items.iter().map(WatchedItem::normalized_marked_at));
    let mut remaining: BTreeSet<String> = dirty_keys.iter().filter(|k| local.contains_key(k)).cloned().collect();
    for key in remaining.clone() {
        let Some(local_item) = local.get(&key) else { continue };
        match remote.get(&key).map(|r| r.marked_at_epoch_ms) {
            None => remote.insert(key.clone(), local_item.clone()),
            Some(remote_at) if acknowledge_dirty_by_presence || remote_at >= local_item.marked_at_epoch_ms => {
                remaining.remove(&key);
            }
            Some(_) => remote.insert(key.clone(), local_item.clone()),
        }
    }
    (remote, remaining)
}

fn acknowledge_successful_watched_push(
    current_items: &OrderedItems,
    dirty_keys: &BTreeSet<String>,
    pushed_items: &[WatchedItem],
) -> BTreeSet<String> {
    let mut remaining = dirty_keys.clone();
    // Server titles are never uploaded to Nuvio Sync, so they stay unsent and a full pull keeps them.
    for pushed in pushed_items.iter().filter(|i| !ServerWatched::is_server_item(i)) {
        let pushed = pushed.normalized_marked_at();
        let key = key_of(&pushed);
        let current = current_items.get(&key).map(|c| c.normalized_marked_at());
        if current.map_or(true, |c| c.marked_at_epoch_ms <= pushed.marked_at_epoch_ms) {
            remaining.remove(&key);
        }
    }
    remaining
}

#[derive(Clone, Copy)]
struct RefreshOperation {
    profile_id: i32,
    profile_generation: i64,
    source: WatchProgressSource,
    source_generation: i64,
}

#[derive(Default)]
struct State {
    has_loaded: bool,
    current_profile_id: i32,
    profile_generation: i64,
    active_source: WatchProgressSource,
    source_generation: i64,
    nuvio_items: OrderedItems,
    provider_items: HashMap<TrackingProviderId, OrderedItems>,
    dirty_nuvio_keys: BTreeSet<String>,
    dirty_provider_keys: HashMap<TrackingProviderId, BTreeSet<String>>,
    nuvio_fully_watched: BTreeSet<String>,
    provider_fully_watched: HashMap<TrackingProviderId, BTreeSet<String>>,
    expanded_sibling_keys: BTreeSet<String>,
    provider_extra_keys: HashMap<TrackingProviderId, BTreeSet<String>>,
    nuvio_has_loaded: bool,
    loaded_providers: HashSet<TrackingProviderId>,
    nuvio_has_loaded_remote: bool,
    providers_loaded_from_remote: HashSet<TrackingProviderId>,
    last_successful_push_epoch_ms: i64,
    delta_cursor_event_id: i64,
    delta_initialized: bool,
    /// Unmarks Nuvio Sync has not confirmed, stamped with the time of removal. Server items stay here for good.
    pending_deletes: BTreeMap<String, WatchedItem>,
    extra_keys_observer: Option<tokio::task::JoinHandle<()>>,
    /// Kotlin `accountScope`: everything started for the signed-in account.
    account_jobs: Vec<tokio::task::AbortHandle>,
}

impl State {
    fn reset_item_state(&mut self) {
        self.nuvio_items = OrderedItems::default();
        self.provider_items.clear();
        self.dirty_nuvio_keys.clear();
        self.dirty_provider_keys.clear();
        self.nuvio_fully_watched.clear();
        self.provider_fully_watched.clear();
        self.expanded_sibling_keys.clear();
        self.provider_extra_keys.clear();
        self.nuvio_has_loaded = false;
        self.loaded_providers.clear();
        self.nuvio_has_loaded_remote = false;
        self.providers_loaded_from_remote.clear();
    }

    fn fully_watched_for(&self, source: WatchProgressSource) -> BTreeSet<String> {
        match source.provider_id() {
            Some(id) => self.provider_fully_watched.get(&id).cloned().unwrap_or_default(),
            None => self.nuvio_fully_watched.clone(),
        }
    }

    fn set_fully_watched_for(&mut self, source: WatchProgressSource, keys: BTreeSet<String>) {
        match source.provider_id() {
            Some(id) => {
                self.provider_fully_watched.insert(id, keys);
            }
            None => self.nuvio_fully_watched = keys,
        }
    }

    fn track_job(&mut self, job: tokio::task::AbortHandle) {
        self.account_jobs.retain(|j| !j.is_finished());
        self.account_jobs.push(job);
    }

    fn is_active(&self, op: &RefreshOperation, active_profile_id: i32) -> bool {
        self.current_profile_id == op.profile_id
            && self.profile_generation == op.profile_generation
            && active_profile_id == op.profile_id
            && self.active_source == op.source
            && self.source_generation == op.source_generation
    }

    /// True for a server row this device unmarked afterwards. A newer mark from elsewhere cancels the unmark.
    fn is_pending_delete(&mut self, key: &str, marked_at_epoch_ms: i64) -> bool {
        let Some(removed_at) = self.pending_deletes.get(key).map(|r| r.marked_at_epoch_ms) else { return false };
        if normalize_watched_marked_at_epoch_ms(marked_at_epoch_ms) <= removed_at {
            return true;
        }
        self.pending_deletes.remove(key);
        false
    }

    fn apply_delta_events(&mut self, events: &[WatchedDeltaEvent]) {
        for event in events {
            let key = watched_item_key(&event.content_type, &event.content_id, event.season, event.episode);
            match event.operation.to_lowercase().as_str() {
                "upsert" => {
                    if self.is_pending_delete(&key, event.watched_at) {
                        continue;
                    }
                    let remote = WatchedItem {
                        id: event.content_id.clone(),
                        r#type: event.content_type.clone(),
                        name: event.title.clone(),
                        poster: None,
                        release_info: None,
                        season: event.season,
                        episode: event.episode,
                        video_id: None,
                        tracking_provider_id: None,
                        tracking_provider_item_id: None,
                        tracking_source_url: None,
                        marked_at_epoch_ms: normalize_watched_marked_at_epoch_ms(event.watched_at),
                    };
                    let local_at = self.nuvio_items.get(&key).map(|l| l.normalized_marked_at().marked_at_epoch_ms);
                    if self.dirty_nuvio_keys.contains(&key) && local_at.is_some_and(|at| remote.marked_at_epoch_ms < at) {
                        continue;
                    }
                    self.dirty_nuvio_keys.remove(&key);
                    self.nuvio_items.insert(key, remote);
                }
                "delete" => {
                    let matching = if self.nuvio_items.contains_key(&key) {
                        Some(key)
                    } else {
                        // Stable delete key: same title and episode under a compatible type.
                        self.nuvio_items
                            .entries()
                            .into_iter()
                            .find(|(_, item)| {
                                item.id == event.content_id
                                    && delete_types_compatible(&event.content_type, &item.r#type)
                                    && item.season == event.season
                                    && item.episode == event.episode
                            })
                            .map(|(k, _)| k.clone())
                    };
                    if let Some(matching) = matching {
                        if !self.dirty_nuvio_keys.contains(&matching) {
                            self.nuvio_items.remove(&matching);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn extra_watched_keys_changed(previous: Option<&BTreeSet<String>>, current: &BTreeSet<String>) -> bool {
    previous.map_or(!current.is_empty(), |previous| previous != current)
}

fn delete_types_compatible(remote_type: &str, local_type: &str) -> bool {
    remote_type.to_lowercase() == local_type.to_lowercase()
        || (is_series_like_watching_content_type(Some(remote_type), false)
            && is_series_like_watching_content_type(Some(local_type), false))
}

/// Kotlin `object WatchedRepository`.
pub struct WatchedRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<WatchedUiState>,
    pub fully_watched_series_keys: StateFlow<BTreeSet<String>>,
    inner: Mutex<State>,
}

impl WatchedRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            ui_state: StateFlow::new(WatchedUiState::default()),
            fully_watched_series_keys: StateFlow::new(BTreeSet::new()),
            inner: Mutex::new(State { current_profile_id: 1, ..State::default() }),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> { self.inner.lock() }

    fn active_profile_id(&self) -> i32 { self.core.app().account.profile_repository.active_profile_id() }

    fn connected_provider_ids(&self) -> Vec<TrackingProviderId> {
        let app = self.core.app();
        let providers = app.tracking.tracking_provider_registry.connected_watched_providers();
        providers.iter().map(|p| p.provider_id()).collect()
    }

    fn requested_effective_source(&self) -> WatchProgressSource {
        let app = self.core.app();
        let requested = app.tracking.tracking_settings_repository.ui_state.with(|s| s.watch_progress_source);
        let connected = self.connected_provider_ids();
        effective_watch_progress_source(requested, |id| connected.contains(&id))
    }

    fn ensure_tracking_loaded(&self) {
        let app = self.core.app();
        app.tracking.tracking_provider_registry.ensure_loaded();
        app.tracking.tracking_settings_repository.ensure_loaded();
    }

    pub fn ensure_loaded(&self) {
        ensure_tracking_providers_registered(&self.core.app());
        self.ensure_tracking_loaded();
        let has_loaded = self.state().has_loaded;
        if !has_loaded {
            self.load_from_disk(self.active_profile_id());
            self.activate_effective_source(self.requested_effective_source());
        }
        self.start_extra_keys_observer_if_needed();
    }

    pub fn on_profile_changed(&self, profile_id: i32) {
        {
            let s = self.state();
            if profile_id == s.current_profile_id && s.has_loaded {
                return;
            }
        }
        self.load_from_disk(profile_id);
    }

    pub fn clear_local_state(&self) {
        let mut s = self.state();
        for job in s.account_jobs.drain(..) {
            job.abort();
        }
        s.extra_keys_observer = None;
        s.has_loaded = false;
        s.current_profile_id = 1;
        s.profile_generation += 1;
        s.active_source = WatchProgressSource::NuvioSync;
        s.source_generation += 1;
        s.reset_item_state();
        s.last_successful_push_epoch_ms = 0;
        s.delta_cursor_event_id = 0;
        s.delta_initialized = false;
        s.pending_deletes.clear();
        self.fully_watched_series_keys.set(BTreeSet::new());
        self.ui_state.set(WatchedUiState::default());
    }

    fn read_stored_payload(&self, profile_id: i32) -> Option<StoredWatchedPayload> {
        let store = self.core.storage.store(WATCHED_STORE);
        let key = format!("watched_{profile_id}");
        let raw = store.get_string(&key).unwrap_or_default();
        let payload = raw.trim();
        if payload.is_empty() {
            return None;
        }
        if payload.chars().count() > MAX_RESTORABLE_WATCHED_PAYLOAD_CHARS {
            store.put_string(&key, Some(""));
            return Some(StoredWatchedPayload::default());
        }
        Some(serde_json::from_str::<StoredWatchedPayload>(payload).unwrap_or_default())
    }

    fn load_from_disk(&self, profile_id: i32) {
        let mut s = self.state();
        s.current_profile_id = profile_id;
        s.profile_generation += 1;
        s.active_source = WatchProgressSource::NuvioSync;
        s.source_generation += 1;
        s.has_loaded = true;
        s.reset_item_state();
        s.nuvio_has_loaded = true;
        s.pending_deletes.clear();

        match self.read_stored_payload(profile_id) {
            Some(stored) => {
                s.pending_deletes = stored.pending_deletes.into_iter().map(|i| (key_of(&i), i)).collect();
                s.last_successful_push_epoch_ms = stored.last_successful_push_epoch_ms;
                s.delta_cursor_event_id = stored.delta_cursor_event_id;
                s.delta_initialized = stored.delta_initialized;
                let restored = OrderedItems::from_items(stored.items.iter().map(WatchedItem::normalized_marked_at));
                s.dirty_nuvio_keys =
                    stored.dirty_watched_keys.into_iter().filter(|k| restored.contains_key(k)).collect();
                s.nuvio_items = restored;
                for (storage_id, payload) in stored.provider_payloads {
                    let Some(id) = TrackingProviderId::from_storage(Some(storage_id.as_str())) else { continue };
                    let mut all = payload.items.clone();
                    all.extend(expand_provider_watched_items(&payload.item_groups));
                    let items = OrderedItems::from_items(all.iter().map(WatchedItem::normalized_marked_at));
                    let dirty: BTreeSet<String> =
                        payload.dirty_watched_keys.iter().filter(|k| items.contains_key(k)).cloned().collect();
                    s.provider_items.insert(id, items);
                    s.dirty_provider_keys.insert(id, dirty);
                    s.provider_fully_watched.insert(id, payload.fully_watched_series_keys);
                    let mut extra = payload.extra_watched_keys;
                    extra.extend(expand_extra_watched_keys(&payload.extra_watched_key_groups));
                    s.provider_extra_keys.insert(id, extra);
                    s.loaded_providers.insert(id);
                }
                s.nuvio_fully_watched = stored.fully_watched_series_keys;
                s.expanded_sibling_keys = stored.expanded_sibling_keys;
            }
            None => {
                s.last_successful_push_epoch_ms = 0;
                s.delta_cursor_event_id = 0;
                s.delta_initialized = false;
            }
        }
        self.publish(&s);
    }

    pub fn activate_source(&self, source: WatchProgressSource) -> WatchProgressSource {
        let has_loaded = self.state().has_loaded;
        if !has_loaded {
            self.load_from_disk(self.active_profile_id());
        }
        self.activate_effective_source(source)
    }

    fn activate_effective_source(&self, source: WatchProgressSource) -> WatchProgressSource {
        {
            let mut s = self.state();
            if s.active_source == source {
                return source;
            }
            let previous = s.active_source;
            s.active_source = source;
            s.source_generation += 1;
            if let Some(job) = s.extra_keys_observer.take() {
                job.abort();
            }
            crate::core::log::line(
                "WatchedRepository",
                &format!("Watched source activated previous={} current={}", previous.name(), source.name()),
            );
            self.publish(&s);
        }
        self.start_extra_keys_observer_if_needed();
        source
    }

    fn new_refresh_operation(&self, profile_id: i32) -> Option<RefreshOperation> {
        if self.active_profile_id() != profile_id {
            return None;
        }
        let s = self.state();
        if !s.has_loaded || s.current_profile_id != profile_id {
            return None;
        }
        Some(RefreshOperation {
            profile_id,
            profile_generation: s.profile_generation,
            source: s.active_source,
            source_generation: s.source_generation,
        })
    }

    fn is_active_operation(&self, op: &RefreshOperation) -> bool {
        let active = self.active_profile_id();
        self.state().is_active(op, active)
    }

    pub async fn force_snapshot_refresh_from_server(&self, profile_id: i32) {
        self.ensure_tracking_loaded();
        let source = self.requested_effective_source();
        self.refresh_for_source(source, profile_id, true).await;
    }

    pub async fn refresh_for_source(&self, source: WatchProgressSource, profile_id: i32, force: bool) -> bool {
        self.ensure_tracking_loaded();
        if self.active_profile_id() != profile_id {
            return false;
        }
        let needs_load = {
            let s = self.state();
            !s.has_loaded || s.current_profile_id != profile_id
        };
        if needs_load {
            self.load_from_disk(profile_id);
        }
        let effective = self.activate_effective_source(source);
        let Some(op) = self.new_refresh_operation(profile_id) else { return false };
        let app = self.core.app();
        if effective.provider_id().is_none() {
            let signed_in = matches!(
                app.account.auth_repository.state.value(),
                AuthState::Authenticated { is_anonymous: false, .. }
            );
            if !signed_in {
                // Local watched state is authoritative when this account has no Nuvio upstream.
                let mut s = self.state();
                s.nuvio_has_loaded = true;
                s.nuvio_has_loaded_remote = true;
                self.publish(&s);
                return true;
            }
        }
        let result = match effective.provider_id() {
            Some(id) => {
                let Some(provider) = app.tracking.tracking_provider_registry.watched_provider(id) else {
                    crate::core::log::line("WatchedRepository", &format!("Watched provider missing provider={}", id.storage_id()));
                    return false;
                };
                self.pull_snapshot_from_adapter(&*provider, op, true).await
            }
            None if force => self.refresh_nuvio_snapshot(op).await,
            None => self.pull_delta_from_server(op).await,
        };
        result.unwrap_or_else(|error| {
            crate::core::log::line(
                "WatchedRepository",
                &format!("Failed to refresh watched items from {}: {error}", effective.name()),
            );
            false
        })
    }

    async fn refresh_nuvio_snapshot(&self, op: RefreshOperation) -> anyhow::Result<bool> {
        let app = self.core.app();
        let adapter = app.watch.supabase_watched_sync_adapter.clone();
        let cursor_before = adapter.get_delta_cursor(op.profile_id).await.ok().flatten();
        if !self.is_active_operation(&op) {
            return Ok(false);
        }
        let applied = self.pull_snapshot_from_adapter(&*adapter, op, cursor_before.is_none()).await?;
        if !applied || !self.is_active_operation(&op) {
            return Ok(false);
        }
        if let Some(cursor) = cursor_before {
            let mut s = self.state();
            s.delta_cursor_event_id = cursor;
            s.delta_initialized = true;
            self.persist(&s);
        }
        Ok(true)
    }

    async fn pull_snapshot_from_adapter<A: WatchedSyncAdapter + ?Sized>(
        &self,
        adapter: &A,
        op: RefreshOperation,
        reset_delta_state: bool,
    ) -> anyhow::Result<bool> {
        let server_items = adapter.pull(op.profile_id, WATCHED_ITEMS_PAGE_SIZE).await?;
        let fully_watched = adapter.pull_fully_watched_series_keys(op.profile_id).await?;
        let extra_keys = adapter.pull_extra_watched_keys(op.profile_id).await?;
        let source = op.source;
        let active = self.active_profile_id();
        let mut s = self.state();
        if !s.is_active(&op, active) {
            return Ok(false);
        }
        let remote: Vec<WatchedItem> = if source.provider_id().is_some() {
            server_items
        } else {
            server_items.into_iter().filter(|i| !s.is_pending_delete(&key_of(i), i.marked_at_epoch_ms)).collect()
        };
        match source.provider_id() {
            Some(id) => {
                let local = s.provider_items.get(&id).map(OrderedItems::values).unwrap_or_default();
                let dirty = s.dirty_provider_keys.entry(id).or_default().clone();
                let (items, dirty) = merge_watched_snapshot(&remote, &local, &dirty, true);
                s.provider_items.insert(id, items);
                s.dirty_provider_keys.insert(id, dirty);
            }
            None => {
                let local = s.nuvio_items.values();
                let (items, dirty) = merge_watched_snapshot(&remote, &local, &s.dirty_nuvio_keys, false);
                s.nuvio_items = items;
                s.dirty_nuvio_keys = dirty;
            }
        }
        if let Some(keys) = fully_watched {
            s.set_fully_watched_for(source, keys);
        }
        match source.provider_id() {
            Some(id) => {
                s.provider_extra_keys.insert(id, extra_keys);
                s.loaded_providers.insert(id);
                s.providers_loaded_from_remote.insert(id);
            }
            None => {
                s.nuvio_has_loaded = true;
                s.nuvio_has_loaded_remote = true;
                if reset_delta_state {
                    s.delta_cursor_event_id = 0;
                    s.delta_initialized = false;
                }
            }
        }
        self.publish(&s);
        self.persist(&s);
        Ok(true)
    }

    async fn pull_delta_from_server(&self, op: RefreshOperation) -> anyhow::Result<bool> {
        if !self.is_active_operation(&op) {
            return Ok(false);
        }
        let (initialized, mut cursor) = {
            let s = self.state();
            (s.delta_initialized, s.delta_cursor_event_id)
        };
        if !initialized {
            return self.refresh_nuvio_snapshot(op).await;
        }
        let app = self.core.app();
        let adapter = app.watch.supabase_watched_sync_adapter.clone();
        let mut changed = false;
        loop {
            let events = adapter.pull_delta(op.profile_id, cursor, WATCHED_ITEMS_DELTA_PAGE_SIZE).await?;
            let active = self.active_profile_id();
            let mut s = self.state();
            if !s.is_active(&op, active) {
                return Ok(false);
            }
            let Some(last) = events.iter().map(|e| e.event_id).max() else { break };
            s.apply_delta_events(&events);
            cursor = cursor.max(last);
            s.delta_cursor_event_id = cursor;
            s.delta_initialized = true;
            changed = true;
            if events.len() < WATCHED_ITEMS_DELTA_PAGE_SIZE as usize {
                break;
            }
        }
        let active = self.active_profile_id();
        let mut s = self.state();
        if !s.is_active(&op, active) {
            return Ok(false);
        }
        s.nuvio_has_loaded = true;
        let readiness_changed = !s.nuvio_has_loaded_remote;
        s.nuvio_has_loaded_remote = true;
        if changed || readiness_changed {
            self.publish(&s);
        }
        if changed {
            self.persist(&s);
        }
        Ok(true)
    }

    pub fn toggle_watched(&self, item: WatchedItem) {
        self.ensure_loaded();
        if self.is_watched(&item.id, &item.r#type, item.season, item.episode) {
            self.unmark_watched(item);
        } else {
            self.mark_watched(item);
        }
    }

    pub fn mark_watched(&self, item: WatchedItem) {
        self.mark_watched_all(vec![item]);
    }

    /// Kotlin overload `markWatched(items: Collection<WatchedItem>)`.
    pub fn mark_watched_all(&self, items: Vec<WatchedItem>) {
        let app = self.core.app();
        let series_ids: BTreeSet<String> = items.iter().filter(|i| i.is_episode()).map(|i| i.id.clone()).collect();
        for id in &series_ids {
            app.watch.continue_watching_preferences_repository.remove_dismissed_next_up_keys_for_content(id);
        }
        let changed: Vec<WatchedItem> =
            if app.content.addon_event_dispatcher.has_enabled_addon_for(ADDON_LIBRARY_RESOURCE) {
                items.iter().filter(|i| !self.is_watched(&i.id, &i.r#type, i.season, i.episode)).cloned().collect()
            } else {
                Vec::new()
            };
        self.mark_internal(items, true, true, false);
        self.emit_addon_watched_events(changed, AddonLibraryAction::Watched);
    }

    pub fn mark_watched_from_playback_completion(&self, item: WatchedItem, sync_remote: bool) {
        self.mark_internal(vec![item], false, sync_remote, false);
    }

    pub fn mark_watched_locally(&self, items: Vec<WatchedItem>) {
        self.mark_internal(items, false, false, true);
    }

    pub fn unmark_watched_locally(&self, items: Vec<WatchedItem>) {
        self.unmark_internal(items, false);
    }

    /// `mirror` = Kotlin `WatchedTrackerHistorySync.Mirror`.
    fn mark_internal(&self, items: Vec<WatchedItem>, mirror: bool, sync_remote: bool, keep_dates: bool) {
        self.ensure_loaded();
        if items.is_empty() {
            return;
        }
        let marked_at = crate::core::time::now_millis();
        let timestamped: Vec<WatchedItem> = items
            .into_iter()
            .map(|mut item| {
                if !(keep_dates && item.marked_at_epoch_ms > 0) {
                    item.marked_at_epoch_ms = marked_at;
                }
                item
            })
            .collect();
        let source = {
            let mut guard = self.state();
            let s = &mut *guard;
            let source = s.active_source;
            let (target, dirty) = match source.provider_id() {
                Some(id) => (s.provider_items.entry(id).or_default(), s.dirty_provider_keys.entry(id).or_default()),
                None => (&mut s.nuvio_items, &mut s.dirty_nuvio_keys),
            };
            for item in &timestamped {
                let key = key_of(item);
                target.insert(key.clone(), item.clone());
                dirty.insert(key);
            }
            if source.provider_id().is_none() {
                for item in &timestamped {
                    s.pending_deletes.remove(&key_of(item));
                }
            }
            self.publish(s);
            self.persist(s);
            source
        };
        if sync_remote {
            self.push_marks_to_server(timestamped, mirror, source);
        }
    }

    pub fn unmark_watched(&self, item: WatchedItem) {
        self.unmark_watched_all(vec![item]);
    }

    /// Kotlin overload `unmarkWatched(items: Collection<WatchedItem>)`.
    pub fn unmark_watched_all(&self, items: Vec<WatchedItem>) {
        let app = self.core.app();
        let changed: Vec<WatchedItem> =
            if app.content.addon_event_dispatcher.has_enabled_addon_for(ADDON_LIBRARY_RESOURCE) {
                items.iter().filter(|i| self.is_watched(&i.id, &i.r#type, i.season, i.episode)).cloned().collect()
            } else {
                Vec::new()
            };
        self.unmark_internal(items, true);
        self.emit_addon_watched_events(changed, AddonLibraryAction::Unwatched);
    }

    fn emit_addon_watched_events(&self, items: Vec<WatchedItem>, action: AddonLibraryAction) {
        let mut groups: Vec<((String, String), Vec<WatchedItem>)> = Vec::new();
        for item in items {
            let key = (item.r#type.clone(), item.id.clone());
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some((_, group)) => group.push(item),
                None => groups.push((key, vec![item])),
            }
        }
        let app = self.core.app();
        for ((r#type, id), group) in groups {
            if group.iter().any(|i| !i.is_episode()) {
                app.content.addon_event_dispatcher.library(&r#type, &id, action);
            } else {
                let video_ids: Vec<String> = group
                    .iter()
                    .map(|i| {
                        i.video_id.clone().filter(|v| !v.trim().is_empty()).unwrap_or_else(|| {
                            super::watch_progress_models::build_playback_video_id(&i.id, i.season, i.episode, None)
                        })
                    })
                    .collect();
                app.content.addon_event_dispatcher.library_videos(&r#type, &id, action, &video_ids);
            }
        }
    }

    fn unmark_internal(&self, items: Vec<WatchedItem>, sync_remote: bool) {
        self.ensure_loaded();
        if items.is_empty() {
            return;
        }
        let (source, removed) = {
            let mut guard = self.state();
            let s = &mut *guard;
            let source = s.active_source;
            let (target, dirty) = match source.provider_id() {
                Some(id) => (s.provider_items.entry(id).or_default(), s.dirty_provider_keys.entry(id).or_default()),
                None => (&mut s.nuvio_items, &mut s.dirty_nuvio_keys),
            };
            let mut extra_changed = false;
            let mut removed: Vec<WatchedItem> = Vec::new();
            for item in &items {
                let keys = watched_item_keys(&item.r#type, &item.id, item.season, item.episode);
                let matching = keys.iter().find(|k| target.contains_key(k)).cloned();
                if let Some(extra) = source.provider_id().and_then(|id| s.provider_extra_keys.get_mut(&id)) {
                    for key in &keys {
                        extra_changed |= extra.remove(key);
                    }
                }
                if let Some(matching) = matching {
                    if let Some(mut stored) = target.remove(&matching) {
                        if stored.video_id.is_none() {
                            stored.video_id = item.video_id.clone();
                        }
                        removed.push(stored);
                        dirty.remove(&matching);
                    }
                }
            }
            if !removed.is_empty() || (source.provider_id().is_some() && extra_changed) {
                self.publish(s);
                self.persist(s);
            }
            (source, removed)
        };
        if sync_remote {
            if !removed.is_empty() {
                self.push_delete_to_server(removed, source);
            } else if source.provider_id().is_some() {
                self.push_delete_to_server(items, source);
            }
        }
    }

    pub fn is_watched(&self, id: &str, r#type: &str, season: Option<i32>, episode: Option<i32>) -> bool {
        self.ensure_loaded();
        let keys = watched_item_keys(r#type, id, season, episode);
        let s = self.state();
        match s.active_source.provider_id() {
            Some(provider) => {
                s.provider_items.get(&provider).is_some_and(|items| keys.iter().any(|k| items.contains_key(k)))
                    || s.provider_extra_keys.get(&provider).is_some_and(|extra| keys.iter().any(|k| extra.contains(k)))
            }
            None => keys.iter().any(|k| s.nuvio_items.contains_key(k)),
        }
    }

    pub fn is_fully_watched_series(&self, id: &str, r#type: &str) -> bool {
        let keys = watched_item_keys(r#type, id, None, None);
        self.fully_watched_series_keys.with(|all| keys.iter().any(|k| all.contains(k)))
    }

    pub fn reconcile_series_watched_state(&self, meta: &MetaDetails, today_iso_date: &str, is_episode_completed: &(dyn Fn(&MetaVideo) -> bool + Send + Sync)) {
        if !is_series_like_watching_content_type(Some(&meta.type_), false) {
            return;
        }
        self.ensure_loaded();
        let should_mark = self.reconcile_fully_watched_series_state(meta, today_iso_date, None, is_episode_completed);
        let series_item = to_series_watched_item(meta, 0);
        let has_marker = self.is_watched(&meta.id, &meta.type_, None, None);
        if should_mark {
            if !has_marker {
                self.mark_internal(vec![series_item], true, true, false);
            }
        } else if has_marker {
            self.unmark_internal(vec![series_item], true);
        }
    }

    /// `is_episode_watched` None = Kotlin default (WatchingState.isEpisodeWatched on current keys).
    pub fn reconcile_fully_watched_series_state(&self, meta: &MetaDetails, today_iso_date: &str, is_episode_watched: Option<&(dyn Fn(&MetaVideo) -> bool + Send + Sync)>, is_episode_completed: &(dyn Fn(&MetaVideo) -> bool + Send + Sync)) -> bool {
        if !is_series_like_watching_content_type(Some(&meta.type_), false) {
            return false;
        }
        self.ensure_loaded();
        let app = self.core.app();
        let should_mark = has_watched_all_main_season_episodes(meta, today_iso_date, &|episode: &MetaVideo| {
            let watched = match is_episode_watched {
                Some(check) => check(episode),
                None => {
                    let keys = self.ui_state.with(|s| s.watched_keys.clone());
                    WatchingState::is_episode_watched_in(&app, &keys, &meta.type_, &meta.id, episode)
                }
            };
            watched || is_episode_completed(episode)
        });
        let mut states = HashMap::new();
        states.insert(watched_item_key(&meta.type_, &meta.id, None, None), should_mark);
        self.update_fully_watched_series_states(states);
        should_mark
    }

    pub fn update_fully_watched_series(&self, id: &str, r#type: &str, is_fully_watched: bool) {
        if !is_series_like_watching_content_type(Some(r#type), false) {
            return;
        }
        let mut states = HashMap::new();
        states.insert(watched_item_key(r#type, id, None, None), is_fully_watched);
        self.update_fully_watched_series_states(states);
    }

    pub fn update_fully_watched_series_states(&self, states: HashMap<String, bool>) {
        if states.is_empty() {
            return;
        }
        self.ensure_loaded();
        let mut s = self.state();
        let source = s.active_source;
        let current = s.fully_watched_for(source);
        let mut updated = current.clone();
        for (key, fully) in states {
            if fully {
                updated.insert(key);
            } else {
                updated.remove(&key);
            }
        }
        if updated == current {
            return;
        }
        s.set_fully_watched_for(source, updated);
        self.publish(&s);
        self.persist(&s);
    }

    pub fn set_expanded_fully_watched_series_keys(&self, keys: BTreeSet<String>) {
        let mut s = self.state();
        if s.expanded_sibling_keys == keys {
            return;
        }
        s.expanded_sibling_keys = keys;
        self.publish(&s);
        self.persist(&s);
    }

    pub fn current_expanded_sibling_keys(&self) -> BTreeSet<String> {
        self.state().expanded_sibling_keys.clone()
    }

    /// Base fully-watched keys of the active source, without sibling expansion.
    pub fn base_fully_watched_series_keys(&self) -> BTreeSet<String> {
        let s = self.state();
        let source = s.active_source;
        s.fully_watched_for(source)
    }

    fn push_marks_to_server(&self, items: Vec<WatchedItem>, mirror: bool, source: WatchProgressSource) {
        let (profile_id, generation) = {
            let s = self.state();
            (s.current_profile_id, s.profile_generation)
        };
        let app = self.core.app();
        if mirror {
            app.servers.server_watched.mirror(&items, true);
        }
        let task = tokio::spawn(async move {
            let repo = &app.watch.watched_repository;
            match repo.push_to_targets(profile_id, &items, mirror, source).await {
                Ok(succeeded) => {
                    if source.provider_id().is_none() && succeeded {
                        repo.record_successful_push(profile_id, generation, &items);
                    }
                }
                Err(e) => crate::core::log::line("WatchedRepository", &format!("Failed to push watched items: {e}")),
            }
        });
        self.state().track_job(task.abort_handle());
    }

    /// Retry the persisted Nuvio outbox without changing the active profile.
    pub async fn push_pending_to_cloud(&self, profile_id: i32, account_id: &str) {
        if let Err(e) = self.try_push_pending(profile_id, account_id).await {
            crate::core::log::line("WatchedRepository", &format!("Failed to push pending watched items: {e}"));
        }
    }

    async fn try_push_pending(&self, profile_id: i32, account_id: &str) -> anyhow::Result<()> {
        let app = self.core.app();
        match app.account.auth_repository.state.value() {
            AuthState::Authenticated { user_id, is_anonymous: false, .. } if user_id == account_id => {}
            _ => return Ok(()),
        }
        if !app.account.profile_repository.has_loaded_profiles_for(account_id) {
            return Ok(());
        }
        self.ensure_loaded();
        let (generation, deletes) = {
            let s = self.state();
            let generation = (profile_id == s.current_profile_id).then_some(s.profile_generation);
            let deletes: Vec<WatchedItem> = if generation.is_some() {
                s.pending_deletes.values().filter(|i| !ServerWatched::is_server_item(i)).cloned().collect()
            } else {
                Vec::new()
            };
            (generation, deletes)
        };
        let adapter = app.watch.supabase_watched_sync_adapter.clone();
        if !deletes.is_empty() {
            adapter.delete(profile_id, &deletes).await?;
            self.settle_pending_deletes(profile_id, &deletes);
        }
        let mut pending: Vec<WatchedItem> = if generation.is_some() {
            let s = self.state();
            let mut dirty_items = Vec::new();
            for (key, item) in s.nuvio_items.entries() {
                if s.dirty_nuvio_keys.contains(key) {
                    dirty_items.push(item.clone());
                }
            }
            dirty_items
        } else {
            let Some(stored) = self.stored_nuvio_payload(profile_id)? else { return Ok(()) };
            let dirty = stored.dirty_watched_keys;
            stored.items.into_iter().filter(|i| dirty.contains(&key_of(i))).collect()
        };
        pending.retain(|i| !ServerWatched::is_server_item(i));
        if pending.is_empty() {
            return Ok(());
        }
        adapter.push(profile_id, &pending).await?;
        match app.account.auth_repository.state.value() {
            AuthState::Authenticated { user_id, .. } if user_id == account_id => {}
            _ => return Ok(()),
        }
        let current = self.state().current_profile_id;
        if profile_id == current {
            if let Some(generation) = generation {
                self.record_successful_push(profile_id, generation, &pending);
            }
        } else {
            // Reload after the request so newer local changes remain queued.
            let Some(mut stored) = self.stored_nuvio_payload(profile_id)? else { return Ok(()) };
            let current_items = OrderedItems::from_items(stored.items.iter().cloned());
            stored.dirty_watched_keys =
                acknowledge_successful_watched_push(&current_items, &stored.dirty_watched_keys, &pending);
            let latest = pending.iter().map(|i| i.marked_at_epoch_ms).max().unwrap_or(0);
            stored.last_successful_push_epoch_ms = stored.last_successful_push_epoch_ms.max(latest);
            self.save_payload(profile_id, &stored);
        }
        Ok(())
    }

    fn stored_nuvio_payload(&self, profile_id: i32) -> anyhow::Result<Option<StoredWatchedPayload>> {
        let raw = self.core.storage.store(WATCHED_STORE).get_string(&format!("watched_{profile_id}"));
        let Some(payload) = raw.filter(|p| !p.trim().is_empty()) else { return Ok(None) };
        if payload.chars().count() > MAX_RESTORABLE_WATCHED_PAYLOAD_CHARS {
            return Ok(None);
        }
        Ok(Some(serde_json::from_str::<StoredWatchedPayload>(&payload)?))
    }

    fn save_payload(&self, profile_id: i32, payload: &StoredWatchedPayload) {
        match serde_json::to_string(payload) {
            Ok(json) => self.core.storage.store(WATCHED_STORE).put_string(&format!("watched_{profile_id}"), Some(json.as_str())),
            Err(e) => crate::core::log::line("WatchedRepository", &format!("Could not save watched items: {e}")),
        }
    }

    fn push_delete_to_server(&self, items: Vec<WatchedItem>, source: WatchProgressSource) {
        let profile_id = {
            let mut s = self.state();
            if source.provider_id().is_none() {
                let removed_at = crate::core::time::now_millis();
                for item in &items {
                    s.pending_deletes.insert(key_of(item), WatchedItem { marked_at_epoch_ms: removed_at, ..item.clone() });
                }
                self.persist(&s);
            }
            s.current_profile_id
        };
        let app = self.core.app();
        app.servers.server_watched.mirror(&items, false);
        let task = tokio::spawn(async move {
            let repo = &app.watch.watched_repository;
            if let Err(e) = repo.delete_from_targets(profile_id, &items, source).await {
                crate::core::log::line("WatchedRepository", &format!("Failed to push watched item delete: {e}"));
            }
        });
        self.state().track_job(task.abort_handle());
    }

    fn settle_pending_deletes(&self, profile_id: i32, items: &[WatchedItem]) {
        let mut s = self.state();
        if profile_id != s.current_profile_id {
            return;
        }
        for item in items {
            s.pending_deletes.remove(&key_of(item));
        }
        self.persist(&s);
    }

    fn publish(&self, s: &State) {
        let source = s.active_source;
        let stored = match source.provider_id() {
            Some(id) => s.provider_items.get(&id).map(OrderedItems::values).unwrap_or_default(),
            None => s.nuvio_items.values(),
        };
        let mut items: Vec<WatchedItem> = stored.iter().map(WatchedItem::normalized_marked_at).collect();
        items.sort_by(|a, b| b.marked_at_epoch_ms.cmp(&a.marked_at_epoch_ms));
        let mut watched_keys: BTreeSet<String> = items.iter().map(key_of).collect();
        // Merge extra watched keys from providers (e.g. Simkl anime alternate IDs)
        if let Some(extra) = source.provider_id().and_then(|id| s.provider_extra_keys.get(&id)) {
            watched_keys.extend(extra.iter().cloned());
        }
        let is_loaded = match source.provider_id() {
            Some(id) => s.loaded_providers.contains(&id),
            None => s.nuvio_has_loaded,
        };
        let has_loaded_remote_items = match source.provider_id() {
            Some(id) => s.providers_loaded_from_remote.contains(&id),
            None => s.nuvio_has_loaded_remote,
        };
        let mut fully = s.fully_watched_for(source);
        fully.extend(s.expanded_sibling_keys.iter().cloned());
        self.fully_watched_series_keys.set(fully);
        self.ui_state.set(WatchedUiState { items, watched_keys, is_loaded, has_loaded_remote_items });
    }

    /// Re-pulls items when the provider's extra watched keys (e.g. Simkl anime alternate IDs) change.
    fn start_extra_keys_observer_if_needed(&self) {
        let provider_id = {
            let s = self.state();
            if s.extra_keys_observer.is_some() {
                return;
            }
            match s.active_source.provider_id() {
                Some(id) => id,
                None => return,
            }
        };
        let app = self.core.app();
        let Some(adapter) = app
            .tracking
            .tracking_provider_registry
            .connected_watched_providers()
            .into_iter()
            .find(|p| p.provider_id() == provider_id)
        else {
            return;
        };
        let mut s = self.state();
        if s.extra_keys_observer.is_some() {
            return;
        }
        let task = tokio::spawn(async move {
            let repo = &app.watch.watched_repository;
            let start_profile_id = repo.state().current_profile_id;
            let flow = adapter.observe_extra_watched_keys(start_profile_id);
            let mut rx = flow.subscribe();
            loop {
                let extra_keys = rx.borrow_and_update().clone();
                let (changed, profile_id) = {
                    let s = repo.state();
                    let changed = extra_watched_keys_changed(s.provider_extra_keys.get(&provider_id), &extra_keys);
                    (changed, s.current_profile_id)
                };
                if changed {
                    match adapter.pull(profile_id, WATCHED_ITEMS_PAGE_SIZE).await {
                        Ok(fresh) => {
                            let mut s = repo.state();
                            s.provider_extra_keys.insert(provider_id, extra_keys);
                            let local = s.provider_items.get(&provider_id).map(OrderedItems::values).unwrap_or_default();
                            let dirty = s.dirty_provider_keys.entry(provider_id).or_default().clone();
                            let (items, dirty) = merge_watched_snapshot(&fresh, &local, &dirty, true);
                            s.provider_items.insert(provider_id, items);
                            s.dirty_provider_keys.insert(provider_id, dirty);
                            s.loaded_providers.insert(provider_id);
                            s.providers_loaded_from_remote.insert(provider_id);
                            repo.publish(&s);
                            repo.persist(&s);
                        }
                        Err(e) => crate::core::log::line(
                            "WatchedRepository",
                            &format!("Failed to refresh watched items from {}: {e}", provider_id.storage_id()),
                        ),
                    }
                }
                if rx.changed().await.is_err() {
                    return;
                }
            }
        });
        s.track_job(task.abort_handle());
        s.extra_keys_observer = Some(task);
    }

    fn persist(&self, s: &State) {
        let mut provider_ids: HashSet<TrackingProviderId> = s.provider_items.keys().copied().collect();
        provider_ids.extend(s.dirty_provider_keys.keys().copied());
        provider_ids.extend(s.provider_fully_watched.keys().copied());
        provider_ids.extend(s.provider_extra_keys.keys().copied());
        provider_ids.extend(s.loaded_providers.iter().copied());
        let mut items: Vec<WatchedItem> = s.nuvio_items.values().iter().map(WatchedItem::normalized_marked_at).collect();
        items.sort_by(|a, b| b.marked_at_epoch_ms.cmp(&a.marked_at_epoch_ms));
        let provider_payloads = provider_ids
            .into_iter()
            .map(|id| {
                let items: Vec<WatchedItem> = s
                    .provider_items
                    .get(&id)
                    .map(OrderedItems::values)
                    .unwrap_or_default()
                    .iter()
                    .map(WatchedItem::normalized_marked_at)
                    .collect();
                let extra: Vec<String> =
                    s.provider_extra_keys.get(&id).map(|k| k.iter().cloned().collect()).unwrap_or_default();
                let payload = StoredProviderWatchedPayload {
                    item_groups: compact_provider_watched_items(&items),
                    fully_watched_series_keys: s.provider_fully_watched.get(&id).cloned().unwrap_or_default(),
                    extra_watched_key_groups: compact_extra_watched_keys(&extra),
                    dirty_watched_keys: s.dirty_provider_keys.get(&id).cloned().unwrap_or_default(),
                    ..Default::default()
                };
                (id.storage_id().to_string(), payload)
            })
            .collect();
        let payload = StoredWatchedPayload {
            items,
            fully_watched_series_keys: s.nuvio_fully_watched.clone(),
            expanded_sibling_keys: s.expanded_sibling_keys.clone(),
            last_successful_push_epoch_ms: s.last_successful_push_epoch_ms,
            delta_cursor_event_id: s.delta_cursor_event_id,
            delta_initialized: s.delta_initialized,
            dirty_watched_keys: s.dirty_nuvio_keys.clone(),
            pending_deletes: s.pending_deletes.values().cloned().collect(),
            provider_payloads,
        };
        self.save_payload(s.current_profile_id, &payload);
    }

    fn record_successful_push(&self, profile_id: i32, generation: i64, items: &[WatchedItem]) {
        let mut s = self.state();
        if profile_id != s.current_profile_id || generation != s.profile_generation {
            return;
        }
        let Some(latest) = items.iter().map(|i| normalize_watched_marked_at_epoch_ms(i.marked_at_epoch_ms)).max() else {
            return;
        };
        let acknowledged = acknowledge_successful_watched_push(&s.nuvio_items, &s.dirty_nuvio_keys, items);
        let last = s.last_successful_push_epoch_ms.max(latest);
        if acknowledged == s.dirty_nuvio_keys && last == s.last_successful_push_epoch_ms {
            return;
        }
        s.dirty_nuvio_keys = acknowledged;
        s.last_successful_push_epoch_ms = last;
        self.persist(&s);
    }

    /// Returns Kotlin `WatchedPushOutcome.nuvioSyncSucceeded`.
    async fn push_to_targets(&self, profile_id: i32, items: &[WatchedItem], mirror: bool, source: WatchProgressSource) -> anyhow::Result<bool> {
        let (server_items, items): (Vec<WatchedItem>, Vec<WatchedItem>) =
            items.iter().cloned().partition(ServerWatched::is_server_item);
        let app = self.core.app();
        if mirror {
            app.servers.server_watched.apply(&server_items, true).await?;
        }
        if items.is_empty() {
            return Ok(true);
        }
        let mut succeeded = false;
        if source.provider_id().is_none() {
            match app.watch.supabase_watched_sync_adapter.push(profile_id, &items).await {
                Ok(()) => succeeded = true,
                Err(e) => crate::core::log::line("WatchedRepository", &format!("Failed to push watched items to Nuvio Sync: {e}")),
            }
        }
        if mirror {
            for provider in app.tracking.tracking_provider_registry.connected_watched_providers() {
                if let Err(e) = provider.push(profile_id, &items).await {
                    crate::core::log::line(
                        "WatchedRepository",
                        &format!("Failed to push watched items to {}: {e}", provider.provider_id().storage_id()),
                    );
                }
            }
        }
        Ok(succeeded)
    }

    async fn delete_from_targets(&self, profile_id: i32, items: &[WatchedItem], source: WatchProgressSource) -> anyhow::Result<()> {
        let (server_items, items): (Vec<WatchedItem>, Vec<WatchedItem>) =
            items.iter().cloned().partition(ServerWatched::is_server_item);
        let app = self.core.app();
        app.servers.server_watched.apply(&server_items, false).await?;
        if items.is_empty() {
            return Ok(());
        }
        if source.provider_id().is_none() {
            match app.watch.supabase_watched_sync_adapter.delete(profile_id, &items).await {
                Ok(()) => self.settle_pending_deletes(profile_id, &items),
                Err(e) => crate::core::log::line("WatchedRepository", &format!("Failed to delete watched items from Nuvio Sync: {e}")),
            }
        }
        for provider in app.tracking.tracking_provider_registry.connected_watched_providers() {
            if let Err(e) = provider.delete(profile_id, &items).await {
                crate::core::log::line(
                    "WatchedRepository",
                    &format!("Failed to delete watched items from {}: {e}", provider.provider_id().storage_id()),
                );
            }
        }
        Ok(())
    }
}

/// Kotlin `WatchedRepositoryTest` (the provider-selection helpers are inlined in this port).
#[cfg(test)]
mod merge_tests {
    use super::*;
    use serde_json::json;

    fn item(id: &str, marked_at: i64) -> WatchedItem {
        serde_json::from_value(json!({"id": id, "type": "movie", "name": id, "markedAtEpochMs": marked_at})).expect("item")
    }
    fn keys(items: &[&WatchedItem]) -> BTreeSet<String> {
        items.iter().map(|i| key_of(i)).collect()
    }

    #[test]
    fn item_keys_are_type_aware_trimmed_and_carry_the_episode() {
        assert_eq!(watched_item_key("movie", "tt1", None, None), "movie:tt1:-1:-1");
        assert_eq!(watched_item_key(" series ", " abc ", None, None), "series:abc:-1:-1");
        assert_eq!(watched_item_key("series", "show", Some(2), Some(5)), "series:show:2:5");
    }

    #[test]
    fn oversized_stored_payload_limit_is_four_mebibytes() {
        assert_eq!(MAX_RESTORABLE_WATCHED_PAYLOAD_CHARS, 4 * 1024 * 1024);
    }

    #[test]
    fn snapshot_drops_clean_local_rows_and_keeps_pending_ones() {
        let local = item("pending", 1_000);
        let (merged, dirty) = merge_watched_snapshot(&[], std::slice::from_ref(&local), &BTreeSet::new(), false);
        assert!(merged.values().is_empty());
        assert!(dirty.is_empty());

        let (merged, dirty) = merge_watched_snapshot(&[], std::slice::from_ref(&local), &keys(&[&local]), false);
        assert_eq!(merged.values(), vec![local.clone()]);
        assert_eq!(dirty, keys(&[&local]));
    }

    #[test]
    fn snapshot_acknowledges_only_equal_or_newer_remote_rows() {
        let acknowledged = item("acknowledged", 1_000);
        let pending = item("still-pending", 2_000);
        let remote = WatchedItem { name: "server copy".into(), ..acknowledged.clone() };
        let (merged, dirty) = merge_watched_snapshot(
            std::slice::from_ref(&remote),
            &[acknowledged.clone(), pending.clone()],
            &keys(&[&acknowledged, &pending]),
            false,
        );
        assert_eq!(merged.get(&key_of(&acknowledged)), Some(&remote));
        assert_eq!(merged.get(&key_of(&pending)), Some(&pending));
        assert_eq!(dirty, keys(&[&pending]));
    }

    #[test]
    fn provider_snapshot_acknowledges_a_pending_mark_by_presence() {
        let local = item("pending", 1_999);
        let remote = WatchedItem { marked_at_epoch_ms: 1_000, ..local.clone() };
        let (merged, dirty) =
            merge_watched_snapshot(std::slice::from_ref(&remote), std::slice::from_ref(&local), &keys(&[&local]), true);
        assert_eq!(merged.values(), vec![remote.normalized_marked_at()]);
        assert!(dirty.is_empty());
    }

    #[test]
    fn a_push_acknowledges_only_what_it_sent_and_never_server_titles() {
        let pushed = item("pushed", 1_000);
        let pending = item("pending", 2_000);
        let current = OrderedItems::from_items([pushed.clone(), pending.clone()]);
        let remaining =
            acknowledge_successful_watched_push(&current, &keys(&[&pushed, &pending]), std::slice::from_ref(&pushed));
        assert_eq!(remaining, keys(&[&pending]));

        let server = item("srv1:private", 1_000);
        let current = OrderedItems::from_items([server.clone()]);
        let remaining = acknowledge_successful_watched_push(&current, &keys(&[&server]), std::slice::from_ref(&server));
        assert_eq!(remaining, keys(&[&server]));
    }

    #[test]
    fn a_series_is_fully_watched_without_specials_or_unavailable_episodes() {
        let meta: MetaDetails = serde_json::from_value(json!({"id": "show", "type": "series", "name": "Show", "videos": [
            {"id": "special", "title": "Special", "season": 0, "episode": 1, "released": "2026-03-01"},
            {"id": "s1e1", "title": "Episode 1", "season": 1, "episode": 1, "released": "2026-03-08"},
            {"id": "s3e1", "title": "Episode 1", "season": 3, "episode": 1, "available": false},
        ]}))
        .expect("meta");
        let released = crate::watch::meta_released_main_season_episodes(&meta, "2026-07-05");
        assert_eq!(released.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), ["s1e1"]);
        assert!(crate::watch::meta_has_watched_all_main_season_episodes(&meta, "2026-07-05", &|v| v.id == "s1e1"));
    }
}

/// Kotlin `WatchedRepositoryTest`: the cases about provider sources, pushes and source switches.
#[cfg(test)]
mod source_tests {
    use super::*;
    use crate::testing::{test_app, FakeServer, Recorded};
    use async_trait::async_trait;
    use serde_json::{json, Value};

    fn item(id: &str, marked_at: i64) -> WatchedItem {
        serde_json::from_value(json!({"id": id, "type": "movie", "name": id, "markedAtEpochMs": marked_at})).expect("item")
    }
    fn set(keys: &[&str]) -> BTreeSet<String> {
        keys.iter().map(|k| k.to_string()).collect()
    }
    fn ids(items: &[WatchedItem]) -> Vec<String> {
        items.iter().map(|i| i.id.clone()).collect()
    }

    struct Adapter(Option<Vec<WatchedItem>>);

    #[async_trait]
    impl WatchedSyncAdapter for Adapter {
        async fn pull(&self, _profile_id: i32, _page_size: i32) -> anyhow::Result<Vec<WatchedItem>> {
            self.0.clone().ok_or_else(|| anyhow::anyhow!("rate limited"))
        }
        async fn push(&self, _profile_id: i32, _items: &[WatchedItem]) -> anyhow::Result<()> { Ok(()) }
        async fn delete(&self, _profile_id: i32, _items: &[WatchedItem]) -> anyhow::Result<()> { Ok(()) }
    }

    #[test]
    fn provider_extra_keys_trigger_a_refresh_only_when_they_differ() {
        assert!(!extra_watched_keys_changed(None, &set(&[])));
        assert!(extra_watched_keys_changed(None, &set(&["series:tt1:-1:-1"])));
        assert!(extra_watched_keys_changed(Some(&set(&["series:tt1:-1:-1"])), &set(&["series:tt2:-1:-1"])));
    }

    #[test]
    fn a_result_from_before_a_source_switch_is_rejected() {
        let operation = RefreshOperation {
            profile_id: 1,
            profile_generation: 0,
            source: WatchProgressSource::Simkl,
            source_generation: 4,
        };
        let mut state =
            State { current_profile_id: 1, active_source: WatchProgressSource::Simkl, source_generation: 4, ..State::default() };
        assert!(state.is_active(&operation, 1));
        state.active_source = WatchProgressSource::NuvioSync;
        state.source_generation = 5;
        assert!(!state.is_active(&operation, 1));
        // Switched away and back again.
        state.active_source = WatchProgressSource::Simkl;
        state.source_generation = 6;
        assert!(!state.is_active(&operation, 1));
    }

    #[tokio::test]
    async fn an_oversized_stored_payload_is_not_restored() {
        let app = test_app(None);
        let repo = &app.watch.watched_repository;
        let store = app.core.storage.store(WATCHED_STORE);
        let oversized = "x".repeat(MAX_RESTORABLE_WATCHED_PAYLOAD_CHARS + 1);
        store.put_string("watched_1", Some(&oversized));
        assert!(repo.read_stored_payload(1).expect("reset payload").items.is_empty());
        assert_eq!(store.get_string("watched_1").unwrap_or_default(), "");
    }

    #[tokio::test]
    async fn a_provider_snapshot_never_replaces_the_nuvio_one() {
        let app = test_app(Some("http://127.0.0.1:1"));
        let repo = &app.watch.watched_repository;
        let profile = repo.active_profile_id();
        repo.load_from_disk(profile);
        repo.state().nuvio_items = OrderedItems::from_items([item("nuvio", 1_000)]);
        repo.activate_effective_source(WatchProgressSource::Simkl);
        repo.state()
            .provider_items
            .insert(TrackingProviderId::Simkl, OrderedItems::from_items([item("old-simkl", 2_000)]));

        let op = repo.new_refresh_operation(profile).expect("operation");
        let adapter = Adapter(Some(vec![item("new-simkl", 3_000)]));
        assert!(repo.pull_snapshot_from_adapter(&adapter, op, true).await.expect("pull"));
        assert_eq!(ids(&repo.ui_state.value().items), ["new-simkl"]);
        assert_eq!(ids(&repo.state().nuvio_items.values()), ["nuvio"]);

        repo.activate_effective_source(WatchProgressSource::NuvioSync);
        assert_eq!(ids(&repo.ui_state.value().items), ["nuvio"]);
        repo.state()
            .provider_items
            .insert(TrackingProviderId::Mdblist, OrderedItems::from_items([item("mdblist", 4_000)]));
        repo.activate_effective_source(WatchProgressSource::Mdblist);
        assert_eq!(ids(&repo.ui_state.value().items), ["mdblist"]);
    }

    #[tokio::test]
    async fn a_failed_provider_pull_leaves_the_state_alone() {
        let app = test_app(Some("http://127.0.0.1:1"));
        let repo = &app.watch.watched_repository;
        let profile = repo.active_profile_id();
        repo.load_from_disk(profile);
        repo.activate_effective_source(WatchProgressSource::Simkl);
        repo.state()
            .provider_items
            .insert(TrackingProviderId::Simkl, OrderedItems::from_items([item("kept", 2_000)]));

        let op = repo.new_refresh_operation(profile).expect("operation");
        assert!(repo.pull_snapshot_from_adapter(&Adapter(None), op, true).await.is_err());
        let kept = repo.state().provider_items.get(&TrackingProviderId::Simkl).map(OrderedItems::values);
        assert_eq!(ids(&kept.unwrap_or_default()), ["kept"]);
    }

    #[tokio::test]
    async fn only_a_successful_nuvio_push_counts_as_acknowledged() {
        let online = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let answering = online.clone();
        let server = FakeServer::start(move |_: &Recorded| {
            if answering.load(std::sync::atomic::Ordering::SeqCst) {
                (200, json!([]))
            } else {
                (500, Value::Null)
            }
        })
        .await;
        let app = test_app(Some(&server.url));
        app.account.auth_repository.state.set(AuthState::Authenticated {
            user_id: "watched-push-user".to_string(),
            email: None,
            is_anonymous: false,
            session_pending: false,
        });
        let repo = &app.watch.watched_repository;
        let items = [item("tt1", 1_000)];
        let nuvio = WatchProgressSource::NuvioSync;

        assert!(!repo.push_to_targets(1, &items, false, nuvio).await.expect("push"));
        online.store(true, std::sync::atomic::Ordering::SeqCst);
        assert!(repo.push_to_targets(1, &items, false, nuvio).await.expect("push"));
        // A tracker push waits for the provider's snapshot instead.
        assert!(!repo.push_to_targets(1, &items, false, WatchProgressSource::Simkl).await.expect("push"));
    }
}
