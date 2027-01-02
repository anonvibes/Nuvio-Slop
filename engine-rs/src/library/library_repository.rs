//! LibraryRepository.kt.

use super::library_status::{library_status_changes, local_status_sections, status_allowed, LibraryStatusChange, STATUS_DEBOUNCE_MS};
use crate::tracking::TrackingListStatus;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;

use crate::account::AuthState;
use crate::app::App;
use crate::content::{AddonLibraryAction, ADDON_LIBRARY_RESOURCE};
use crate::core::log;
use crate::core::{Core, StateFlow};
use crate::servers::ServerItemRef;
use crate::tracking::{
    effective_library_source_mode, ensure_tracking_providers_registered, library_source_mode_provider_id, TrackingLibraryProvider,
    TrackingMembershipApplyResult, TrackingProviderId, TrackingRefreshIntent,
};

use super::library_local_state::*;
use super::library_models::*;
use super::library_sync::{consume_cursor_pages, SupabaseLibrarySyncAdapter};

pub const LOCAL_LIBRARY_LIST_KEY: &str = "local";
const PUSH_DEBOUNCE_MS: u64 = 500;
const STORE: &str = "nuvio_library";
const SERVER_UNSUPPORTED: &str = "Titles from your media server can't be added to this library. Turn on Use addon metadata for the server to save them here.";

type Provider = Arc<dyn TrackingLibraryProvider>;

pub struct LibraryRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<LibraryUiState>,
    local_state: LibraryLocalState,
    load_lock: Mutex<()>,
    nuvio_sync_mutex: tokio::sync::Mutex<()>,
    last_persisted_revision_by_profile: Mutex<HashMap<i32, i64>>,
    next_job_id: AtomicU64,
    pub sync_adapter: SupabaseLibrarySyncAdapter,
}

impl LibraryRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            sync_adapter: SupabaseLibrarySyncAdapter::new(core.clone()),
            core,
            ui_state: StateFlow::new(LibraryUiState::default()),
            local_state: LibraryLocalState::default(),
            load_lock: Mutex::new(()),
            nuvio_sync_mutex: tokio::sync::Mutex::new(()),
            last_persisted_revision_by_profile: Mutex::new(HashMap::new()),
            next_job_id: AtomicU64::new(0),
        }
    }

    fn app(&self) -> Arc<App> {
        self.core.app()
    }

    fn active_profile_id(&self) -> i32 {
        self.app().account.profile_repository.active_profile_id()
    }

    /// The observers of the Kotlin `init` block. Call once, inside the tokio runtime.
    pub fn start_observers(app: &Arc<App>) {
        spawn_status_automation(app.clone());
        let app = app.clone();
        tokio::spawn(async move {
            ensure_tracking_providers_registered(&app);

            let a = app.clone();
            let mut previous: Option<tokio::task::JoinHandle<()>> = None;
            app.tracking.tracking_provider_registry.connected_provider_ids.collect(move |_| {
                if let Some(job) = previous.take() {
                    job.abort();
                }
                let app = a.clone();
                previous = Some(tokio::spawn(async move {
                    let repo = &app.library.library_repository;
                    for provider in app.tracking.tracking_provider_registry.connected_library_providers() {
                        provider.prepare();
                    }
                    if let Some(provider) = repo.active_library_provider() {
                        repo.refresh_library_provider(&provider, "connection state change", TrackingRefreshIntent::Automatic).await;
                    }
                    repo.publish();
                }));
                async {}
            });

            let a = app.clone();
            let mut last_mode = None;
            app.tracking.tracking_settings_repository.ui_state.collect(move |settings| {
                if last_mode != Some(settings.library_source_mode) {
                    last_mode = Some(settings.library_source_mode);
                    let repo = &a.library.library_repository;
                    repo.publish();
                    if let Some(provider) = repo.active_library_provider() {
                        provider.prepare();
                        repo.refresh_library_provider_async(provider);
                    }
                }
                async {}
            });

            for provider in app.tracking.tracking_provider_registry.library_providers() {
                let a = app.clone();
                let id = provider.provider_id();
                provider.changes().collect(move |_| {
                    if a.tracking.tracking_provider_registry.is_authenticated(id) {
                        a.library.library_repository.publish();
                    }
                    async {}
                });
            }
        });
    }

    pub fn ensure_loaded(&self) {
        let app = self.app();
        ensure_tracking_providers_registered(&app);
        let registry = &app.tracking.tracking_provider_registry;
        registry.ensure_loaded();
        app.tracking.tracking_settings_repository.ensure_loaded();
        for provider in registry.library_providers() {
            provider.ensure_loaded();
        }
        loop {
            let active = self.active_profile_id();
            let snapshot = self.local_state.snapshot();
            if snapshot.has_loaded && snapshot.token.profile_id == active {
                break;
            }
            self.load_from_disk(active);
        }
        for provider in registry.connected_library_providers() {
            provider.prepare();
        }
        if let Some(provider) = self.active_library_provider() {
            self.refresh_library_provider_async(provider);
        }
    }

    pub fn on_profile_changed(&self, profile_id: i32) {
        let current = self.local_state.snapshot();
        if profile_id == current.token.profile_id && current.has_loaded {
            return;
        }
        if !self.load_from_disk(profile_id) {
            return;
        }
        let app = self.app();
        let registry = &app.tracking.tracking_provider_registry;
        for provider in registry.library_providers() {
            provider.on_profile_changed();
        }
        for provider in registry.connected_library_providers() {
            provider.prepare();
        }
        if let Some(provider) = self.active_library_provider() {
            self.refresh_library_provider_async(provider);
        }
    }

    pub fn clear_local_state(&self) {
        let transition = {
            let _load = self.load_lock.lock();
            self.local_state.reset()
        };
        PushJob::cancel(transition.detached_push_job);
        for provider in self.app().tracking.tracking_provider_registry.library_providers() {
            provider.clear_local_state();
        }
        self.ui_state.set(LibraryUiState::default());
    }

    pub fn run_account_storage_wipe(&self, wipe_storage: impl FnOnce()) {
        let _load = self.load_lock.lock();
        let transition = self.local_state.reset();
        PushJob::cancel(transition.detached_push_job);
        let mut persisted = self.last_persisted_revision_by_profile.lock();
        wipe_storage();
        persisted.clear();
    }

    fn load_from_disk(&self, profile_id: i32) -> bool {
        let mut should_publish = false;
        let loaded = {
            let _load = self.load_lock.lock();
            if self.active_profile_id() != profile_id {
                false
            } else {
                let current = self.local_state.snapshot();
                if current.has_loaded && current.token.profile_id == profile_id {
                    true
                } else {
                    let transition = self.local_state.begin_profile_load(profile_id);
                    PushJob::cancel(transition.detached_push_job);
                    should_publish = self.complete_load_from_disk(transition.snapshot.token);
                    should_publish
                }
            }
        };
        if should_publish {
            self.publish();
        }
        loaded
    }

    fn complete_load_from_disk(&self, token: LibraryProfileToken) -> bool {
        let store = self.core.storage.store(STORE);
        let key = format!("library_{}", token.profile_id);
        let payload = store.get_string(&key).unwrap_or_default();
        let stored = decode_library_payload(payload.trim()).unwrap_or_else(|_| {
            store.keep_unreadable(&key, &payload);
            StoredLibraryPayload::default()
        });
        self.local_state.complete_profile_load(token, self.active_profile_id(), stored).is_some()
    }

    pub async fn pull_from_server(&self, profile_id: i32, refresh_intent: TrackingRefreshIntent) {
        let Some(operation_token) = self.active_operation_token(profile_id) else {
            log::line("LibraryRepository", &format!("Skipping library pull for inactive profile {profile_id}"));
            return;
        };

        if let Some(provider) = self.active_library_provider() {
            self.refresh_library_provider(&provider, "explicit pull", refresh_intent).await;
            if !self.is_active_operation(operation_token) {
                return;
            }
            self.publish();
            self.push_to_server(&self.local_state.snapshot(), 0);
            return;
        }

        {
            let _guard = self.nuvio_sync_mutex.lock().await;
            if let Some(serialized) = self.active_operation_token(profile_id) {
                if let Some(pull_snapshot) = self.local_state.mark_pull_started(serialized) {
                    if let Err(error) = self.pull_locked(&pull_snapshot, serialized, profile_id).await {
                        log::line("LibraryRepository", &format!("Failed to pull library from server: {error}"));
                    }
                }
            }
        }
        // Changes made offline, or cut off by closing the app, have no other retry.
        if self.is_active_operation(operation_token) {
            self.push_to_server(&self.local_state.snapshot(), 0);
        }
    }

    async fn pull_locked(&self, pull_snapshot: &LibraryLocalSnapshot, token: LibraryProfileToken, profile_id: i32) -> anyhow::Result<()> {
        let adapter = &self.sync_adapter;
        if pull_snapshot.needs_server_snapshot() {
            let cursor_before_snapshot = adapter.get_delta_cursor(profile_id).await?;
            let server_items = adapter.pull_snapshot(profile_id, LIBRARY_SNAPSHOT_PAGE_SIZE).await?;
            let Some((snapshot, _)) = self.local_state.apply_server_items(pull_snapshot, server_items, cursor_before_snapshot) else {
                return Ok(());
            };
            self.persist(&snapshot);
            self.publish();
        }
        let initial = self.local_state.snapshot();
        if initial.token != token {
            return Ok(());
        }
        consume_cursor_pages(
            initial.delta_cursor_event_id,
            LIBRARY_DELTA_PAGE_SIZE,
            |cursor, limit| {
                let active = self.is_active_operation(token);
                async move {
                    if active {
                        adapter.pull_delta(profile_id, cursor, limit).await
                    } else {
                        Ok(Vec::new())
                    }
                }
            },
            |events: Vec<LibraryDeltaEvent>, _| {
                if !self.is_active_operation(token) {
                    return None;
                }
                self.local_state.apply_delta_events(token, &events).map(|snapshot| {
                    self.persist(&snapshot);
                    self.publish();
                    snapshot.delta_cursor_event_id
                })
            },
        )
        .await?;
        Ok(())
    }

    fn active_operation_token(&self, profile_id: i32) -> Option<LibraryProfileToken> {
        if self.active_profile_id() != profile_id || !self.load_from_disk(profile_id) {
            return None;
        }
        self.local_state.current_token_if_loaded(profile_id).filter(|_| self.active_profile_id() == profile_id)
    }

    fn is_active_operation(&self, token: LibraryProfileToken) -> bool {
        self.local_state.is_current(token) && self.active_profile_id() == token.profile_id
    }

    pub async fn toggle_saved(
        &self,
        item: LibraryItem,
        confirmed_removal_providers: BTreeSet<TrackingProviderId>,
    ) -> anyhow::Result<TrackingMembershipApplyResult> {
        let before = self.addon_event_before(&item.id, &item.r#type);
        let (id, r#type) = (item.id.clone(), item.r#type.clone());
        let result = self.toggle_saved_internal(item, confirmed_removal_providers).await?;
        self.addon_event_after(before, &id, &r#type);
        Ok(result)
    }

    async fn toggle_saved_internal(
        &self,
        item: LibraryItem,
        confirmed_removal_providers: BTreeSet<TrackingProviderId>,
    ) -> anyhow::Result<TrackingMembershipApplyResult> {
        self.ensure_loaded();
        if let Some(provider) = self.active_library_provider() {
            if ServerItemRef::is_server_id(Some(&item.id)) {
                anyhow::bail!(SERVER_UNSUPPORTED);
            }
            let membership = provider.membership(&item).await?;
            let desired = provider.toggled_default_membership(&membership);
            let target: BTreeSet<TrackingProviderId> = [provider.provider_id()].into_iter().collect();
            return self.apply_changes(item, desired, confirmed_removal_providers, target).await;
        }
        let mut saved = item;
        saved.saved_at_epoch_ms = crate::core::time::now_millis();
        saved.status = Some(self.initial_status(&saved));
        saved.status_updated_at = 0;
        let (snapshot, _) = self.local_state.toggle(saved);
        self.persist(&snapshot);
        self.publish();
        self.push_to_server(&snapshot, PUSH_DEBOUNCE_MS);
        Ok(TrackingMembershipApplyResult::default())
    }

    /// The status a title starts on when saved, from what has been watched of it.
    fn initial_status(&self, item: &LibraryItem) -> TrackingListStatus {
        let mut fresh = item.clone();
        fresh.status = None;
        fresh.status_updated_at = 0;
        self.status_changes(&[fresh]).first().map_or(TrackingListStatus::PlanToWatch, |c| c.status)
    }

    fn status_changes(&self, items: &[LibraryItem]) -> Vec<LibraryStatusChange> {
        let app = self.app();
        let progress = app.watch.watch_progress_repository.ui_state.with(|s| s.entries.clone());
        let watched = app.watch.watched_repository.ui_state.with(|s| s.items.clone());
        app.watch
            .watched_repository
            .fully_watched_series_keys
            .with(|full| library_status_changes(items, &progress, &watched, full))
    }

    /// Follows what has been watched: starts, and finishes, move a saved title between lists.
    fn apply_automatic_statuses(&self) {
        let local = self.local_state.snapshot();
        if !local.has_loaded {
            return;
        }
        let changes = self.status_changes(&local.items);
        if !changes.is_empty() {
            self.apply_status_changes(Some(local.token), &changes);
        }
    }

    fn apply_status_changes(&self, token: Option<LibraryProfileToken>, changes: &[LibraryStatusChange]) {
        let (snapshot, affected) = self.local_state.set_statuses(token, changes);
        if affected == 0 {
            return;
        }
        self.persist(&snapshot);
        self.publish();
        self.push_to_server(&snapshot, PUSH_DEBOUNCE_MS);
    }

    /// Puts a saved title on the status list the person picked.
    pub fn set_status(&self, id: &str, r#type: &str, status: TrackingListStatus) -> anyhow::Result<()> {
        self.ensure_loaded();
        anyhow::ensure!(self.active_library_provider().is_none(), "Change this list in your tracking service.");
        let key = library_item_key(id, r#type);
        let existing = self
            .local_state
            .snapshot()
            .items
            .into_iter()
            .find(|i| library_item_key(&i.id, &i.r#type) == key)
            .ok_or_else(|| anyhow::anyhow!("Save this title first."))?;
        anyhow::ensure!(status_allowed(status, r#type), "That list is for series only.");
        let change = LibraryStatusChange {
            content_id: existing.id,
            content_type: existing.r#type,
            status,
            status_updated_at: crate::core::time::now_millis().max(existing.status_updated_at + 1),
        };
        self.apply_status_changes(None, &[change]);
        Ok(())
    }

    pub fn remove(&self, id: &str) {
        self.ensure_loaded();
        let app = self.app();
        let removed_type = if app.content.addon_event_dispatcher.has_enabled_addon_for(ADDON_LIBRARY_RESOURCE) {
            self.saved_item(id).map(|i| i.r#type)
        } else {
            None
        };
        let (snapshot, affected) = self.local_state.remove_by_id(id);
        if affected > 0 {
            if let Some(r#type) = removed_type {
                app.content.addon_event_dispatcher.library(&r#type, id, AddonLibraryAction::LibraryRemove);
            }
            self.persist(&snapshot);
            self.publish();
            self.push_to_server(&snapshot, PUSH_DEBOUNCE_MS);
        }
    }

    pub fn is_saved(&self, id: &str, r#type: &str) -> bool {
        self.ensure_loaded();
        if let Some(provider) = self.active_library_provider() {
            return provider.contains(id, Some(r#type));
        }
        self.local_state.contains(id, r#type)
    }

    pub fn saved_item(&self, id: &str) -> Option<LibraryItem> {
        self.ensure_loaded();
        if let Some(provider) = self.active_library_provider() {
            return provider.find(id);
        }
        self.local_state.find_by_id(id)
    }

    /// Kotlin `withAddonLibraryEvent`, first half: Some(wasSaved) when an add-on wants library events.
    fn addon_event_before(&self, id: &str, r#type: &str) -> Option<bool> {
        self.app()
            .content
            .addon_event_dispatcher
            .has_enabled_addon_for(ADDON_LIBRARY_RESOURCE)
            .then(|| self.is_saved(id, r#type))
    }

    fn addon_event_after(&self, was_saved: Option<bool>, id: &str, r#type: &str) {
        let Some(was_saved) = was_saved else { return };
        let saved_now = self.is_saved(id, r#type);
        if was_saved != saved_now {
            let action = if saved_now { AddonLibraryAction::LibraryAdd } else { AddonLibraryAction::LibraryRemove };
            self.app().content.addon_event_dispatcher.library(r#type, id, action);
        }
    }

    async fn apply_changes(
        &self,
        item: LibraryItem,
        desired_membership: BTreeMap<String, bool>,
        confirmed_removal_providers: BTreeSet<TrackingProviderId>,
        target_provider_ids: BTreeSet<TrackingProviderId>,
    ) -> anyhow::Result<TrackingMembershipApplyResult> {
        self.ensure_loaded();
        let profile_id = self.local_state.snapshot().token.profile_id;
        let requested: Vec<(Provider, BTreeMap<String, bool>)> = self
            .app()
            .tracking
            .tracking_provider_registry
            .connected_library_providers()
            .into_iter()
            .filter(|p| target_provider_ids.contains(&p.provider_id()))
            .filter_map(|p| {
                let keys: BTreeSet<String> = p.snapshot().tabs.into_iter().map(|t| t.key).collect();
                let membership: BTreeMap<String, bool> =
                    desired_membership.iter().filter(|(k, _)| keys.contains(*k)).map(|(k, v)| (k.clone(), *v)).collect();
                (!membership.is_empty()).then_some((p, membership))
            })
            .collect();
        let server_item = ServerItemRef::is_server_id(Some(&item.id));
        if server_item && requested.iter().any(|(_, m)| m.values().any(|v| *v)) {
            anyhow::bail!(SERVER_UNSUPPORTED);
        }
        let changes = if server_item { Vec::new() } else { requested };
        let required: Vec<_> = changes
            .iter()
            .filter_map(|(p, m)| {
                p.membership_removal_confirmation(&item, m).filter(|c| !confirmed_removal_providers.contains(&c.provider_id))
            })
            .collect();
        if !required.is_empty() {
            return Ok(TrackingMembershipApplyResult { required_removal_confirmations: required });
        }
        let mut first_failure = None;
        for (provider, membership) in changes {
            let confirmed = confirmed_removal_providers.contains(&provider.provider_id());
            if let Err(error) = provider.apply_membership(profile_id, &item, &membership, confirmed).await {
                log::line("LibraryRepository", &format!("Failed to update library membership: {error}"));
                first_failure.get_or_insert(error);
            }
        }
        self.publish();
        if let Some(error) = first_failure {
            return Err(error);
        }
        Ok(TrackingMembershipApplyResult::default())
    }

    /// The signed-in, non-anonymous case Kotlin uploads in.
    fn may_push(&self) -> bool {
        self.app()
            .account
            .auth_repository
            .state
            .with(|s| matches!(s, AuthState::Authenticated { is_anonymous: false, .. }))
    }

    fn push_to_server(&self, snapshot: &LibraryLocalSnapshot, delay_ms: u64) {
        if !snapshot.has_pending_push() || !self.may_push() {
            return;
        }
        let profile_id = snapshot.token.profile_id;
        let token = snapshot.token;
        let id = self.next_job_id.fetch_add(1, Ordering::SeqCst) + 1;
        let app = self.app();
        let (start, started) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(async move {
            if started.await.is_err() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            let repo = &app.library.library_repository;
            repo.push_pending(token, profile_id).await;
            repo.local_state.clear_push_job(id);
        });
        match self.local_state.install_push_job(snapshot, PushJob { id, handle: task.abort_handle() }) {
            Ok(replaced) => {
                PushJob::cancel(replaced);
                let _ = start.send(());
            }
            Err(job) => job.handle.abort(),
        }
    }

    async fn push_pending(&self, token: LibraryProfileToken, profile_id: i32) {
        let _guard = self.nuvio_sync_mutex.lock().await;
        // A pull may have run since this was scheduled, so send what is pending now.
        let pending = self.local_state.snapshot();
        if pending.token != token || !pending.has_pending_push() || !self.may_push() {
            return;
        }
        let items_by_key: HashMap<String, &LibraryItem> =
            pending.items.iter().map(|i| (library_item_key(&i.id, &i.r#type), i)).collect();
        let upserts: Vec<LibraryItem> = pending
            .pending_upsert_keys
            .iter()
            .filter_map(|k| items_by_key.get(&library_item_key(&k.content_id, &k.content_type)).map(|i| (*i).clone()))
            .filter(|i| !ServerItemRef::is_server_id(Some(&i.id)))
            .collect();
        let deletes: Vec<LibrarySyncKey> = pending
            .pending_delete_keys
            .iter()
            .filter(|k| !ServerItemRef::is_server_id(Some(&k.content_id)))
            .cloned()
            .collect();
        let adapter = &self.sync_adapter;
        let result = async {
            adapter.push_items(profile_id, &upserts).await?;
            adapter.delete_items(profile_id, &deletes).await
        }
        .await;
        match result {
            Ok(()) => {
                if let Some(done) = self.local_state.mark_push_completed(&pending) {
                    self.persist(&done);
                }
            }
            Err(error) => log::line("LibraryRepository", &format!("Failed to push library delta: {error}")),
        }
    }

    fn publish(&self) {
        let local = self.local_state.snapshot();
        let source_mode = self.effective_source_mode();
        if let Some(provider) = self.provider_for(source_mode) {
            let s = provider.snapshot();
            let state = LibraryUiState {
                source_mode,
                items: s.items,
                sections: s.sections,
                is_loading: s.is_loading,
                error_message: s.error_message,
            };
            self.local_state.run_if_token_current(local.token, || self.ui_state.set(state));
            return;
        }

        let mut items = local.items.clone();
        items.sort_by(|a, b| b.saved_at_epoch_ms.cmp(&a.saved_at_epoch_ms));
        let sections = local_status_sections(&items);
        let state = LibraryUiState {
            source_mode: LibrarySourceMode::Local,
            items,
            sections,
            is_loading: local.is_loading,
            error_message: None,
        };
        self.local_state.run_if_current(&local, || self.ui_state.set(state));
    }

    fn persist(&self, snapshot: &LibraryLocalSnapshot) {
        let payload = encode_library_payload(snapshot);
        let mut persisted = self.last_persisted_revision_by_profile.lock();
        let profile_id = snapshot.token.profile_id;
        if snapshot.revision <= persisted.get(&profile_id).copied().unwrap_or(i64::MIN) {
            return;
        }
        self.local_state.run_if_current(snapshot, || {
            self.core.storage.store(STORE).put_string(&format!("library_{profile_id}"), Some(&payload));
            persisted.insert(profile_id, snapshot.revision);
        });
    }

    fn refresh_library_provider_async(&self, provider: Provider) {
        let app = self.app();
        tokio::spawn(async move {
            let repo = &app.library.library_repository;
            repo.refresh_library_provider(&provider, "background refresh", TrackingRefreshIntent::Automatic).await;
            repo.publish();
        });
    }

    async fn refresh_library_provider(&self, provider: &Provider, reason: &str, intent: TrackingRefreshIntent) {
        if let Err(error) = provider.refresh(intent).await {
            log::line("LibraryRepository", &format!("Failed to refresh tracking library during {reason}: {error}"));
        }
    }

    fn effective_source_mode(&self) -> LibrarySourceMode {
        let app = self.app();
        app.tracking.tracking_settings_repository.ensure_loaded();
        let requested = app.tracking.tracking_settings_repository.ui_state.with(|s| s.library_source_mode);
        let registry = &app.tracking.tracking_provider_registry;
        effective_library_source_mode(requested, |id| registry.library_provider(id).is_some() && registry.is_authenticated(id))
    }

    fn provider_for(&self, mode: LibrarySourceMode) -> Option<Provider> {
        library_source_mode_provider_id(mode).and_then(|id| self.app().tracking.tracking_provider_registry.library_provider(id))
    }

    fn active_library_provider(&self) -> Option<Provider> {
        self.provider_for(self.effective_source_mode())
    }
}

/// Waits for a quiet moment after the library or watch history changes, then updates statuses.
fn spawn_status_automation(app: Arc<App>) {
    tokio::spawn(async move {
        let mut library = app.library.library_repository.ui_state.subscribe();
        let mut progress = app.watch.watch_progress_repository.ui_state.subscribe();
        let mut watched = app.watch.watched_repository.ui_state.subscribe();
        let mut fully = app.watch.watched_repository.fully_watched_series_keys.subscribe();
        loop {
            tokio::select! {
                changed = library.changed() => if changed.is_err() { return },
                changed = progress.changed() => if changed.is_err() { return },
                changed = watched.changed() => if changed.is_err() { return },
                changed = fully.changed() => if changed.is_err() { return },
            }
            loop {
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(STATUS_DEBOUNCE_MS)) => break,
                    changed = library.changed() => if changed.is_err() { return },
                    changed = progress.changed() => if changed.is_err() { return },
                    changed = watched.changed() => if changed.is_err() { return },
                    changed = fully.changed() => if changed.is_err() { return },
                }
            }
            app.library.library_repository.apply_automatic_statuses();
        }
    });
}

pub fn to_library_display_title(value: &str) -> String {
    let title = value
        .trim()
        .split(['-', '_', ' '])
        .filter(|t| !t.trim().is_empty())
        .map(|token| {
            let lower = token.to_lowercase();
            let mut chars = lower.chars();
            chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
        })
        .collect::<Vec<String>>()
        .join(" ");
    if title.trim().is_empty() {
        "Other".to_string()
    } else {
        title
    }
}

/// Kotlin `LibraryRepositoryTest`.
#[cfg(test)]
mod repository_tests {
    use super::super::library_local_state::delta_state_tests::loaded;
    use super::*;
    use serde_json::json;

    fn item(id: &str, saved_at: i64) -> LibraryItem {
        blank_library_item(id, "movie", id, saved_at)
    }
    fn ids(items: &[LibraryItem]) -> Vec<&str> {
        items.iter().map(|i| i.id.as_str()).collect()
    }
    fn sorted_ids(items: &[LibraryItem]) -> Vec<&str> {
        let mut all = ids(items);
        all.sort_unstable();
        all
    }

    #[test]
    fn display_title_uses_exact_type_formatting() {
        assert_eq!(to_library_display_title("movie"), "Movie");
        assert_eq!(to_library_display_title("anime-series"), "Anime Series");
        assert_eq!(to_library_display_title("tv"), "Tv");
        assert_eq!(to_library_display_title(""), "Other");
    }

    #[test]
    fn meta_preview_mapping_preserves_exact_type_and_poster_shape() {
        let item = LibraryItem { banner: Some("banner".to_string()), ..blank_library_item("tt1", "anime-series", "Title", 1) };
        let preview = item.to_meta_preview();
        assert_eq!(preview.r#type, "anime-series");
        assert_eq!(preview.poster_shape, crate::home::PosterShape::Poster);
        assert_eq!(preview.banner.as_deref(), Some("banner"));
    }

    #[test]
    fn metadata_mappings_keep_imdb_ids() {
        let details = |id: &str| -> crate::content::MetaDetails {
            serde_json::from_value(json!({"id": id, "type": "series", "name": "Show"})).expect("details")
        };
        assert_eq!(meta_details_to_library_item(&details("tt7654321"), 2).imdb_id.as_deref(), Some("tt7654321"));
        assert_eq!(meta_details_to_library_item(&details("tmdb:42"), 3).imdb_id, None);
    }

    #[test]
    fn local_snapshot_remains_attached_to_its_profile_after_replacement() {
        let state = LibraryLocalState::default();
        let load = state.begin_profile_load(1).snapshot;
        assert!(!load.has_loaded);
        assert!(load.is_loading);
        let payload = |id: &str, at| StoredLibraryPayload { items: vec![item(id, at)], ..Default::default() };
        let one = state.complete_profile_load(load.token, 1, payload("profile-one", 1)).expect("one");
        assert!(one.has_loaded);
        assert!(!one.is_loading);
        let token_two = state.begin_profile_load(2).snapshot.token;
        state.complete_profile_load(token_two, 2, payload("profile-two", 2)).expect("two");
        let two = state.snapshot();
        assert_eq!(one.token.profile_id, 1);
        assert_eq!(ids(&one.items), ["profile-one"]);
        assert_eq!(two.token.profile_id, 2);
        assert_eq!(ids(&two.items), ["profile-two"]);
    }

    #[test]
    fn stale_profile_load_cannot_replace_current_profile_items() {
        let state = LibraryLocalState::default();
        let payload = |id: &str, at| StoredLibraryPayload { items: vec![item(id, at)], ..Default::default() };
        let stale = state.begin_profile_load(1).snapshot.token;
        state.complete_profile_load(stale, 1, payload("old", 1)).expect("old");
        let current = state.begin_profile_load(2).snapshot.token;
        state.complete_profile_load(current, 2, payload("current", 2)).expect("current");
        assert!(state.complete_profile_load(stale, 1, payload("stale", 3)).is_none());
        assert_eq!(state.snapshot().token.profile_id, 2);
        assert_eq!(ids(&state.snapshot().items), ["current"]);
    }

    #[test]
    fn stale_publication_revision_is_rejected_after_same_profile_mutation() {
        let state = loaded(vec![item("first", 1)]);
        let stale = state.snapshot();
        state.upsert(item("second", 2));
        let mut committed = false;
        assert!(!state.run_if_current(&stale, || committed = true));
        assert!(!committed);
        assert_eq!(sorted_ids(&state.snapshot().items), ["first", "second"]);
    }

    #[test]
    fn pull_lifecycle_does_not_invalidate_pending_local_push() {
        let state = loaded(Vec::new());
        let token = state.snapshot().token;
        let local = state.upsert(item("local", 1));
        state.mark_pull_started(token);
        // Kotlin `isCurrent(snapshot)`.
        assert!(state.run_if_current(&local, || {}));
    }

    #[test]
    fn server_pull_preserves_local_items_awaiting_push() {
        let state = loaded(vec![item("remote-old", 1)]);
        let token = state.snapshot().token;
        state.upsert(item("local-new", 2));
        let pull = state.mark_pull_started(token).expect("pull");
        let (snapshot, preserved) = state.apply_server_items(&pull, vec![item("remote-old", 1)], 0).expect("apply");
        assert!(preserved);
        assert_eq!(sorted_ids(&snapshot.items), ["local-new", "remote-old"]);
    }

    #[test]
    fn server_pull_preserves_a_local_mutation_made_while_pulling() {
        let state = loaded(vec![item("remote-old", 1)]);
        let token = state.snapshot().token;
        let pull = state.mark_pull_started(token).expect("pull");
        state.upsert(item("local-new", 2));
        let (snapshot, preserved) = state.apply_server_items(&pull, vec![item("remote-old", 1)], 0).expect("apply");
        assert!(preserved);
        assert_eq!(sorted_ids(&snapshot.items), ["local-new", "remote-old"]);
    }

    #[test]
    fn server_pull_applies_after_local_push_completes() {
        let state = loaded(vec![item("remote-old", 1)]);
        let token = state.snapshot().token;
        let local = state.upsert(item("local-new", 2));
        state.mark_push_completed(&local);
        let pull = state.mark_pull_started(token).expect("pull");
        let (snapshot, preserved) = state.apply_server_items(&pull, vec![item("remote-new", 3)], 0).expect("apply");
        assert!(!preserved);
        assert_eq!(ids(&snapshot.items), ["remote-new"]);
    }
}
