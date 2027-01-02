//! LibraryLocalState.kt, LibraryStoragePayload.kt, LibrarySyncReconciler.kt.

use super::library_status::LibraryStatusChange;
use indexmap::IndexMap;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::task::AbortHandle;

use super::library_models::{LibraryDeltaEvent, LibraryItem, LibrarySyncKey};

/// Kotlin `LinkedHashMap`: a put on an existing key keeps its place.
pub type OrderedMap<V> = IndexMap<String, V>;

pub fn library_item_key(id: &str, r#type: &str) -> String {
    format!("{}:{}", r#type.trim().to_lowercase(), id.trim())
}

fn item_key(item: &LibraryItem) -> String {
    library_item_key(&item.id, &item.r#type)
}

fn sync_key_of(key: &LibrarySyncKey) -> String {
    library_item_key(&key.content_id, &key.content_type)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LibraryProfileToken {
    pub profile_id: i32,
    pub generation: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LibraryLocalSnapshot {
    pub token: LibraryProfileToken,
    pub revision: i64,
    pub has_loaded: bool,
    pub is_loading: bool,
    pub items: Vec<LibraryItem>,
    pub delta_cursor_event_id: i64,
    pub delta_initialized: bool,
    pub snapshot_version: i32,
    pub pending_upsert_keys: Vec<LibrarySyncKey>,
    pub pending_delete_keys: Vec<LibrarySyncKey>,
}

/// Raised when saved items gain a field the change feed alone would never fill in.
pub const LIBRARY_SNAPSHOT_VERSION: i32 = 1;

impl LibraryLocalSnapshot {
    pub fn needs_server_snapshot(&self) -> bool {
        !self.delta_initialized || self.snapshot_version < LIBRARY_SNAPSHOT_VERSION
    }
    pub fn has_pending_push(&self) -> bool {
        !self.pending_upsert_keys.is_empty() || !self.pending_delete_keys.is_empty()
    }
}

/// A scheduled upload: `id` stands in for Kotlin's `Job` identity.
pub struct PushJob {
    pub id: u64,
    pub handle: AbortHandle,
}

impl PushJob {
    pub fn cancel(job: Option<PushJob>) {
        if let Some(job) = job {
            job.handle.abort();
        }
    }
}

pub struct LibraryStateTransition {
    pub snapshot: LibraryLocalSnapshot,
    pub detached_push_job: Option<PushJob>,
}

struct Inner {
    has_loaded: bool,
    current_profile_id: i32,
    profile_generation: i64,
    revision: i64,
    is_loading: bool,
    items_by_id: OrderedMap<LibraryItem>,
    delta_cursor_event_id: i64,
    delta_initialized: bool,
    snapshot_version: i32,
    pending_upserts: OrderedMap<LibrarySyncKey>,
    pending_deletes: OrderedMap<LibrarySyncKey>,
    push_job: Option<PushJob>,
}

impl Inner {
    fn token(&self) -> LibraryProfileToken {
        LibraryProfileToken { profile_id: self.current_profile_id, generation: self.profile_generation }
    }
    fn snapshot(&self) -> LibraryLocalSnapshot {
        LibraryLocalSnapshot {
            token: self.token(),
            revision: self.revision,
            has_loaded: self.has_loaded,
            is_loading: self.is_loading,
            items: self.items_by_id.values().cloned().collect(),
            delta_cursor_event_id: self.delta_cursor_event_id,
            delta_initialized: self.delta_initialized,
            snapshot_version: self.snapshot_version,
            pending_upsert_keys: self.pending_upserts.values().cloned().collect(),
            pending_delete_keys: self.pending_deletes.values().cloned().collect(),
        }
    }
    fn is_current_token(&self, token: LibraryProfileToken) -> bool {
        self.token() == token
    }
    fn is_current_snapshot(&self, snapshot: &LibraryLocalSnapshot) -> bool {
        self.is_current_token(snapshot.token) && self.revision == snapshot.revision
    }
    fn clear_for_profile(&mut self, profile_id: i32, loading: bool) -> LibraryStateTransition {
        let detached_push_job = self.push_job.take();
        self.current_profile_id = profile_id;
        self.profile_generation += 1;
        self.revision += 1;
        self.has_loaded = false;
        self.is_loading = loading;
        self.items_by_id = OrderedMap::default();
        self.delta_cursor_event_id = 0;
        self.delta_initialized = false;
        self.snapshot_version = 0;
        self.pending_upserts = OrderedMap::default();
        self.pending_deletes = OrderedMap::default();
        LibraryStateTransition { snapshot: self.snapshot(), detached_push_job }
    }
    fn bump(&mut self) {
        self.revision += 1;
    }
}

/// Owns the profile-scoped local-library state behind one lock.
pub struct LibraryLocalState {
    inner: Mutex<Inner>,
}

impl Default for LibraryLocalState {
    fn default() -> Self {
        Self {
            inner: Mutex::new(Inner {
                has_loaded: false,
                current_profile_id: 1,
                profile_generation: 0,
                revision: 0,
                is_loading: false,
                items_by_id: OrderedMap::default(),
                delta_cursor_event_id: 0,
                delta_initialized: false,
                snapshot_version: 0,
                pending_upserts: OrderedMap::default(),
                pending_deletes: OrderedMap::default(),
                push_job: None,
            }),
        }
    }
}

impl LibraryLocalState {
    pub fn snapshot(&self) -> LibraryLocalSnapshot {
        self.inner.lock().snapshot()
    }
    pub fn current_token_if_loaded(&self, profile_id: i32) -> Option<LibraryProfileToken> {
        let s = self.inner.lock();
        (s.has_loaded && s.current_profile_id == profile_id).then(|| s.token())
    }
    pub fn is_current(&self, token: LibraryProfileToken) -> bool {
        self.inner.lock().is_current_token(token)
    }
    pub fn run_if_current(&self, snapshot: &LibraryLocalSnapshot, block: impl FnOnce()) -> bool {
        let s = self.inner.lock();
        let current = s.is_current_snapshot(snapshot);
        if current {
            block();
        }
        current
    }
    pub fn run_if_token_current(&self, token: LibraryProfileToken, block: impl FnOnce()) -> bool {
        let s = self.inner.lock();
        let current = s.is_current_token(token);
        if current {
            block();
        }
        current
    }
    pub fn begin_profile_load(&self, profile_id: i32) -> LibraryStateTransition {
        self.inner.lock().clear_for_profile(profile_id, true)
    }
    pub fn complete_profile_load(
        &self,
        token: LibraryProfileToken,
        active_profile_id: i32,
        payload: StoredLibraryPayload,
    ) -> Option<LibraryLocalSnapshot> {
        let mut s = self.inner.lock();
        if active_profile_id != token.profile_id || !s.is_current_token(token) {
            return None;
        }
        let mut items = OrderedMap::default();
        for item in payload.items {
            items.insert(item_key(&item), item);
        }
        let mut upserts = OrderedMap::default();
        for key in payload.pending_upsert_keys {
            upserts.insert(sync_key_of(&key), key);
        }
        upserts.retain(|k, _| items.contains_key(k));
        let mut deletes = OrderedMap::default();
        for key in payload.pending_delete_keys {
            deletes.insert(sync_key_of(&key), key);
        }
        deletes.retain(|k, _| !upserts.contains_key(k));
        for key in deletes.keys() {
            items.shift_remove(key);
        }
        s.items_by_id = items;
        s.delta_cursor_event_id = payload.delta_cursor_event_id.max(0);
        s.delta_initialized = payload.delta_initialized;
        s.snapshot_version = payload.snapshot_version;
        s.pending_upserts = upserts;
        s.pending_deletes = deletes;
        s.has_loaded = true;
        s.is_loading = false;
        s.bump();
        Some(s.snapshot())
    }
    pub fn reset(&self) -> LibraryStateTransition {
        self.inner.lock().clear_for_profile(1, false)
    }
    pub fn mark_pull_started(&self, token: LibraryProfileToken) -> Option<LibraryLocalSnapshot> {
        let s = self.inner.lock();
        s.is_current_token(token).then(|| s.snapshot())
    }
    /// Returns the new snapshot and whether pending local changes were kept.
    pub fn apply_server_items(
        &self,
        pull_snapshot: &LibraryLocalSnapshot,
        server_items: Vec<LibraryItem>,
        cursor_event_id: i64,
    ) -> Option<(LibraryLocalSnapshot, bool)> {
        let mut s = self.inner.lock();
        if !s.is_current_token(pull_snapshot.token) {
            return None;
        }
        // A server that has not filled in statuses yet is asked again next time.
        if server_items.iter().all(|item| item.status.is_some()) {
            s.snapshot_version = LIBRARY_SNAPSHOT_VERSION;
        }
        let r = reconcile_library_snapshot(server_items, &s.items_by_id, &s.pending_upserts, &s.pending_deletes);
        s.items_by_id = r.items_by_key;
        s.pending_upserts = r.pending_upserts;
        s.pending_deletes = r.pending_deletes;
        s.delta_cursor_event_id = cursor_event_id.max(0);
        s.delta_initialized = true;
        s.has_loaded = true;
        s.is_loading = false;
        s.revision += 1;
        Some((s.snapshot(), r.preserved_local_items))
    }
    pub fn apply_delta_events(&self, token: LibraryProfileToken, events: &[LibraryDeltaEvent]) -> Option<LibraryLocalSnapshot> {
        let mut s = self.inner.lock();
        if !s.is_current_token(token) {
            return None;
        }
        let r = reconcile_library_delta(events, &s.items_by_id, &s.pending_upserts, &s.pending_deletes, s.delta_cursor_event_id);
        if r.changed {
            s.items_by_id = r.items_by_key;
        }
        s.delta_cursor_event_id = r.cursor_event_id;
        s.delta_initialized = true;
        s.revision += 1;
        Some(s.snapshot())
    }
    /// Applies status changes that are newer than what is saved. Returns how many took effect.
    pub fn set_statuses(&self, token: Option<LibraryProfileToken>, changes: &[LibraryStatusChange]) -> (LibraryLocalSnapshot, usize) {
        let mut s = self.inner.lock();
        let mut count = 0;
        if token.is_none_or(|t| s.is_current_token(t)) {
            for change in changes {
                let key = library_item_key(&change.content_id, &change.content_type);
                let Some(existing) = s.items_by_id.get(&key) else { continue };
                if existing.status == Some(change.status) || change.status_updated_at <= existing.status_updated_at {
                    continue;
                }
                let updated = LibraryItem {
                    status: Some(change.status),
                    status_updated_at: change.status_updated_at,
                    ..existing.clone()
                };
                s.pending_upserts.insert(key.clone(), updated.to_library_sync_key());
                s.items_by_id.insert(key, updated);
                count += 1;
            }
        }
        if count > 0 {
            s.bump();
        }
        (s.snapshot(), count)
    }
    pub fn upsert(&self, item: LibraryItem) -> LibraryLocalSnapshot {
        let mut s = self.inner.lock();
        let key = item_key(&item);
        let item = with_local_status(item, s.items_by_id.get(&key));
        s.pending_upserts.insert(key.clone(), item.to_library_sync_key());
        s.pending_deletes.shift_remove(&key);
        s.items_by_id.insert(key, item);
        s.bump();
        s.snapshot()
    }
    /// Returns the new snapshot and whether the item is now saved.
    pub fn toggle(&self, item: LibraryItem) -> (LibraryLocalSnapshot, bool) {
        let mut s = self.inner.lock();
        let key = item_key(&item);
        let saved = match s.items_by_id.shift_remove(&key) {
            Some(removed) => {
                s.pending_upserts.shift_remove(&key);
                s.pending_deletes.insert(key, removed.to_library_sync_key());
                false
            }
            None => {
                let item = with_local_status(item, None);
                s.pending_upserts.insert(key.clone(), item.to_library_sync_key());
                s.pending_deletes.shift_remove(&key);
                s.items_by_id.insert(key, item);
                true
            }
        };
        s.bump();
        (s.snapshot(), saved)
    }
    pub fn remove_by_id(&self, id: &str) -> (LibraryLocalSnapshot, usize) {
        let mut s = self.inner.lock();
        let removed: Vec<(String, LibraryItem)> = s
            .items_by_id
            .iter()
            .filter(|(_, item)| item.id == id)
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        for (key, item) in &removed {
            s.items_by_id.shift_remove(key);
            s.pending_upserts.shift_remove(key);
            s.pending_deletes.insert(key.clone(), item.to_library_sync_key());
        }
        if !removed.is_empty() {
            s.bump();
        }
        (s.snapshot(), removed.len())
    }
    pub fn remove(&self, id: &str, r#type: &str) -> (LibraryLocalSnapshot, usize) {
        let mut s = self.inner.lock();
        let key = library_item_key(id, r#type);
        let mut count = 0;
        if let Some(removed) = s.items_by_id.shift_remove(&key) {
            count = 1;
            s.pending_upserts.shift_remove(&key);
            s.pending_deletes.insert(key, removed.to_library_sync_key());
            s.bump();
        }
        (s.snapshot(), count)
    }
    pub fn contains(&self, id: &str, r#type: &str) -> bool {
        self.inner.lock().items_by_id.contains_key(&library_item_key(id, r#type))
    }
    pub fn find_by_id(&self, id: &str) -> Option<LibraryItem> {
        self.inner.lock().items_by_id.values().find(|i| i.id == id).cloned()
    }
    /// Err gives the job back when the snapshot is stale; Ok gives the job it replaced.
    pub fn install_push_job(&self, snapshot: &LibraryLocalSnapshot, job: PushJob) -> Result<Option<PushJob>, PushJob> {
        let mut s = self.inner.lock();
        if !s.is_current_snapshot(snapshot) {
            return Err(job);
        }
        Ok(s.push_job.replace(job))
    }
    pub fn clear_push_job(&self, id: u64) {
        let mut s = self.inner.lock();
        if s.push_job.as_ref().is_some_and(|j| j.id == id) {
            s.push_job = None;
        }
    }
    pub fn mark_push_completed(&self, snapshot: &LibraryLocalSnapshot) -> Option<LibraryLocalSnapshot> {
        let mut s = self.inner.lock();
        if !s.is_current_snapshot(snapshot) {
            return None;
        }
        s.pending_upserts.clear();
        s.pending_deletes.clear();
        s.revision += 1;
        Some(s.snapshot())
    }
}

/// Keeps the saved status when the new copy has none, and stamps one otherwise.
fn with_local_status(mut item: LibraryItem, existing: Option<&LibraryItem>) -> LibraryItem {
    match existing {
        Some(existing) if item.status.is_none() => {
            item.status = existing.status;
            item.status_updated_at = existing.status_updated_at;
        }
        _ if item.status.is_none() || item.status_updated_at == 0 => {
            item.status = Some(item.effective_status());
            item.status_updated_at = item.saved_at_epoch_ms;
        }
        _ => {}
    }
    item
}

// ---- LibraryStoragePayload.kt ----

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StoredLibraryPayload {
    pub items: Vec<LibraryItem>,
    pub delta_cursor_event_id: i64,
    pub delta_initialized: bool,
    pub snapshot_version: i32,
    pub pending_upsert_keys: Vec<LibrarySyncKey>,
    pub pending_delete_keys: Vec<LibrarySyncKey>,
}

pub fn decode_library_payload(payload: &str) -> serde_json::Result<StoredLibraryPayload> {
    serde_json::from_str(payload)
}

pub fn encode_library_payload(snapshot: &LibraryLocalSnapshot) -> String {
    let mut items = snapshot.items.clone();
    items.sort_by(|a, b| b.saved_at_epoch_ms.cmp(&a.saved_at_epoch_ms));
    serde_json::to_string(&StoredLibraryPayload {
        items,
        delta_cursor_event_id: snapshot.delta_cursor_event_id,
        delta_initialized: snapshot.delta_initialized,
        snapshot_version: snapshot.snapshot_version,
        pending_upsert_keys: snapshot.pending_upsert_keys.clone(),
        pending_delete_keys: snapshot.pending_delete_keys.clone(),
    })
    .unwrap_or_default()
}

// ---- LibrarySyncReconciler.kt ----

pub struct LibrarySnapshotReconciliation {
    pub items_by_key: OrderedMap<LibraryItem>,
    pub pending_upserts: OrderedMap<LibrarySyncKey>,
    pub pending_deletes: OrderedMap<LibrarySyncKey>,
    pub preserved_local_items: bool,
}

pub struct LibraryDeltaReconciliation {
    pub items_by_key: OrderedMap<LibraryItem>,
    pub changed: bool,
    pub cursor_event_id: i64,
}

/// A server row without a status keeps the local one.
fn with_preserved_status(mut item: LibraryItem, local: Option<&LibraryItem>) -> LibraryItem {
    if let Some(local) = local.filter(|l| item.status.is_none() && l.status.is_some()) {
        item.status = local.status;
        item.status_updated_at = local.status_updated_at;
    }
    item
}

/// A change still waiting to be sent loses only to a newer status from another device.
fn with_newer_status(mut item: LibraryItem, remote: Option<&LibraryItem>) -> LibraryItem {
    if let Some(remote) = remote.filter(|r| r.status.is_some() && r.status_updated_at > item.status_updated_at) {
        item.status = remote.status;
        item.status_updated_at = remote.status_updated_at;
    }
    item
}

pub fn reconcile_library_snapshot(
    server_items: Vec<LibraryItem>,
    local_items_by_key: &OrderedMap<LibraryItem>,
    pending_upserts: &OrderedMap<LibrarySyncKey>,
    pending_deletes: &OrderedMap<LibrarySyncKey>,
) -> LibrarySnapshotReconciliation {
    let mut server = OrderedMap::default();
    for item in server_items {
        let key = item_key(&item);
        let item = with_preserved_status(item, local_items_by_key.get(&key));
        server.insert(key, item);
    }
    for key in pending_deletes.keys() {
        server.shift_remove(key);
    }
    for key in pending_upserts.keys() {
        if let Some(item) = local_items_by_key.get(key) {
            let item = with_newer_status(item.clone(), server.get(key));
            server.insert(key.clone(), item);
        }
    }
    LibrarySnapshotReconciliation {
        items_by_key: server,
        preserved_local_items: !pending_upserts.is_empty() || !pending_deletes.is_empty(),
        pending_upserts: pending_upserts.clone(),
        pending_deletes: pending_deletes.clone(),
    }
}

pub fn reconcile_library_delta(
    events: &[LibraryDeltaEvent],
    current: &OrderedMap<LibraryItem>,
    pending_upserts: &OrderedMap<LibrarySyncKey>,
    pending_deletes: &OrderedMap<LibrarySyncKey>,
    current_cursor_event_id: i64,
) -> LibraryDeltaReconciliation {
    let mut items = current.clone();
    let mut ordered: Vec<&LibraryDeltaEvent> = events.iter().collect();
    ordered.sort_by_key(|e| e.event_id);
    for event in ordered {
        let key = item_key(&event.item);
        let operation = event.operation.trim().to_lowercase();
        if pending_deletes.contains_key(&key) {
            continue;
        }
        if pending_upserts.contains_key(&key) {
            if operation == "upsert" {
                if let Some(item) = items.get(&key) {
                    let item = with_newer_status(item.clone(), Some(&event.item));
                    items.insert(key, item);
                }
            }
            continue;
        }
        match operation.as_str() {
            "upsert" => {
                let item = with_preserved_status(event.item.clone(), items.get(&key));
                items.insert(key, item);
            }
            "delete" => {
                items.shift_remove(&key);
            }
            _ => {}
        }
    }
    let changed = items != *current;
    LibraryDeltaReconciliation {
        items_by_key: items,
        changed,
        cursor_event_id: events.iter().map(|e| e.event_id).max().map_or(current_cursor_event_id, |m| m.max(current_cursor_event_id)),
    }
}

/// Kotlin `LibrarySyncReconcilerTest`.
#[cfg(test)]
mod reconciler_tests {
    use super::*;

    fn item(id: &str, saved_at: i64) -> LibraryItem {
        serde_json::from_value(serde_json::json!({"id": id, "type": "movie", "name": id, "savedAtEpochMs": saved_at}))
            .expect("item")
    }
    fn items(list: &[LibraryItem]) -> OrderedMap<LibraryItem> {
        let mut map = OrderedMap::default();
        for entry in list {
            map.insert(library_item_key(&entry.id, &entry.r#type), entry.clone());
        }
        map
    }
    fn keys(list: &[&LibraryItem]) -> OrderedMap<LibrarySyncKey> {
        let mut map = OrderedMap::default();
        for entry in list {
            let key = LibrarySyncKey { content_id: entry.id.clone(), content_type: entry.r#type.clone() };
            map.insert(library_item_key(&entry.id, &entry.r#type), key);
        }
        map
    }
    fn ids(map: &OrderedMap<LibraryItem>) -> Vec<String> {
        let mut ids: Vec<String> = map.values().map(|i| i.id.clone()).collect();
        ids.sort();
        ids
    }
    fn event(event_id: i64, operation: &str, item: &LibraryItem) -> LibraryDeltaEvent {
        LibraryDeltaEvent { event_id, operation: operation.to_string(), item: item.clone() }
    }

    #[test]
    fn an_empty_snapshot_removes_cached_items_without_queuing_uploads() {
        let none = keys(&[]);
        let result = reconcile_library_snapshot(Vec::new(), &items(&[item("local", 1)]), &none, &none);
        assert!(result.items_by_key.is_empty());
        assert!(result.pending_upserts.is_empty());
        assert!(result.pending_deletes.is_empty());
        assert!(!result.preserved_local_items);
    }

    #[test]
    fn pending_changes_win_over_the_snapshot() {
        let local = item("changed", 30);
        let deleted = item("deleted", 15);
        let server = vec![item("changed", 10), item("kept", 20), deleted.clone()];
        let result = reconcile_library_snapshot(server, &items(std::slice::from_ref(&local)), &keys(&[&local]), &keys(&[&deleted]));
        assert_eq!(ids(&result.items_by_key), ["changed", "kept"]);
        assert_eq!(result.items_by_key.get(&library_item_key("changed", "movie")).map(|i| i.saved_at_epoch_ms), Some(30));
        assert!(result.preserved_local_items);
    }

    #[test]
    fn delta_events_apply_in_order_and_skip_pending_items() {
        let existing = item("existing", 1);
        let added = item("added", 2);
        let none = keys(&[]);
        let result = reconcile_library_delta(
            &[event(6, "delete", &existing), event(7, "upsert", &added)],
            &items(std::slice::from_ref(&existing)),
            &none,
            &none,
            5,
        );
        assert_eq!(ids(&result.items_by_key), ["added"]);
        assert_eq!(result.cursor_event_id, 7);
        assert!(result.changed);

        let local = item("local", 20);
        let remote = item("deleted-locally", 30);
        let result = reconcile_library_delta(
            &[event(11, "delete", &local), event(12, "upsert", &remote)],
            &items(std::slice::from_ref(&local)),
            &keys(&[&local]),
            &keys(&[&remote]),
            10,
        );
        assert_eq!(ids(&result.items_by_key), ["local"]);
        assert_eq!(result.cursor_event_id, 12);
        assert!(!result.changed);
    }
}

/// Kotlin `LibraryDeltaStateTest`.
#[cfg(test)]
pub(super) mod delta_state_tests {
    use super::*;

    fn item(id: &str) -> LibraryItem {
        serde_json::from_value(serde_json::json!({"id": id, "type": "movie", "name": id, "savedAtEpochMs": 1}))
            .expect("item")
    }
    pub(crate) fn loaded(items: Vec<LibraryItem>) -> LibraryLocalState {
        let state = LibraryLocalState::default();
        let token = state.begin_profile_load(1).snapshot.token;
        state.complete_profile_load(token, 1, StoredLibraryPayload { items, ..Default::default() }).expect("load");
        state
    }
    fn ids(keys: &[LibrarySyncKey]) -> Vec<&str> {
        keys.iter().map(|k| k.content_id.as_str()).collect()
    }

    #[test]
    fn removing_the_final_item_records_an_explicit_delete() {
        let state = loaded(vec![item("item")]);
        let (snapshot, count) = state.remove("item", "movie");
        assert_eq!(count, 1);
        assert!(snapshot.items.is_empty());
        assert!(snapshot.pending_upsert_keys.is_empty());
        assert_eq!(ids(&snapshot.pending_delete_keys), ["item"]);
    }

    #[test]
    fn a_finished_push_clears_only_the_current_mutation_snapshot() {
        let state = loaded(Vec::new());
        let pushed = state.upsert(item("first"));
        state.upsert(item("second"));
        assert!(state.mark_push_completed(&pushed).is_none());
        let mut pending: Vec<String> = state.snapshot().pending_upsert_keys.into_iter().map(|k| k.content_id).collect();
        pending.sort();
        assert_eq!(pending, ["first", "second"]);
    }

    #[test]
    fn a_delta_deletion_clears_the_final_item() {
        let state = loaded(vec![item("item")]);
        let (bootstrap, _) = state.apply_server_items(&state.snapshot(), vec![item("item")], 20).expect("bootstrap");
        let updated = state
            .apply_delta_events(bootstrap.token, &[LibraryDeltaEvent { event_id: 21, operation: "delete".into(), item: item("item") }])
            .expect("delta");
        assert!(updated.items.is_empty());
        assert_eq!(updated.delta_cursor_event_id, 21);
        assert!(updated.delta_initialized);
    }

    #[test]
    fn the_stored_payload_keeps_cursor_and_pending_deletes_across_reload() {
        let state = loaded(vec![item("item")]);
        state.apply_server_items(&state.snapshot(), vec![item("item")], 42).expect("bootstrap");
        let (removed, _) = state.remove("item", "movie");
        let stored = decode_library_payload(&encode_library_payload(&removed)).expect("decode");
        let reloaded = LibraryLocalState::default();
        let token = reloaded.begin_profile_load(1).snapshot.token;
        let snapshot = reloaded.complete_profile_load(token, 1, stored).expect("reload");
        assert_eq!(snapshot.delta_cursor_event_id, 42);
        assert!(snapshot.delta_initialized);
        assert_eq!(ids(&snapshot.pending_delete_keys), ["item"]);
    }

    #[test]
    fn a_legacy_payload_decodes_with_delta_sync_off() {
        let stored = decode_library_payload(r#"{"items":[{"id":"legacy","type":"movie","name":"Legacy","savedAtEpochMs":1}]}"#)
            .expect("decode");
        assert_eq!(stored.items.len(), 1);
        assert_eq!(stored.items[0].id, "legacy");
        assert_eq!(stored.delta_cursor_event_id, 0);
        assert!(!stored.delta_initialized);
        assert!(stored.pending_upsert_keys.is_empty() && stored.pending_delete_keys.is_empty());
    }

    #[test]
    fn a_reloaded_pending_delete_keeps_the_item_removed() {
        let state = LibraryLocalState::default();
        let token = state.begin_profile_load(1).snapshot.token;
        let payload = StoredLibraryPayload {
            items: vec![item("item")],
            delta_initialized: true,
            pending_delete_keys: vec![LibrarySyncKey { content_id: "item".into(), content_type: "movie".into() }],
            ..Default::default()
        };
        let snapshot = state.complete_profile_load(token, 1, payload).expect("load");
        assert!(snapshot.items.is_empty());
        assert_eq!(ids(&snapshot.pending_delete_keys), ["item"]);
    }
}
