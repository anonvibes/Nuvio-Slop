//! MdbListSyncEngine, MdbListSyncRemote, MdbListSyncRepository, MdbListSyncState,
//! MdbListSyncStorage(.desktop), MdbListWriteReconciliation.
use std::collections::{BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use super::auth::{account_changed, is_cancelled, MdbListAuthError, MdbListAuthException, MdbListAuthScope};
use super::http::{query, retry_at_of, MdbListApiException};
use super::projection::MdbListProgressProjection;
use super::values::*;
use crate::account::MAX_PROFILES;
use crate::core::storage::profile_key;
use crate::core::time::now_millis;
use crate::core::{Core, StateFlow};
use crate::tracking::{TrackingProviderId, TrackingRefreshGate, TrackingRefreshIntent};

pub const AUTOMATIC_INTERVAL_MS: i64 = 15 * 60 * 1000;
pub const ERROR_RETRY_MS: i64 = 60_000;
const JOURNAL_RETENTION_MS: i64 = 30 * 24 * 60 * 60 * 1000;
const SYNC_STORE: &str = "nuvio_mdblist_sync";
const PAYLOAD_KEY: &str = "mdblist_sync_snapshot";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MdbListSyncError { Unavailable, InvalidResponse, RateLimit, AuthorizationRevoked }

impl MdbListSyncError {
    /// The English strings behind Kotlin `messageResource()`.
    pub fn message(self) -> &'static str {
        match self {
            Self::RateLimit => "MDBList\u{2019}s request limit has been reached. Syncing will resume after the limit resets.",
            Self::AuthorizationRevoked => "Your MDBList connection has expired or been revoked. Connect again to resume syncing.",
            Self::InvalidResponse => "MDBList returned an incomplete response. Please try again.",
            Self::Unavailable => "Could not sync with MDBList. Please try again.",
        }
    }
}

pub fn to_sync_error(error: &anyhow::Error) -> MdbListSyncError {
    if error.is::<MdbListAuthException>() {
        MdbListSyncError::AuthorizationRevoked
    } else if error.is::<MdbListDecodingException>() {
        MdbListSyncError::InvalidResponse
    } else if error.downcast_ref::<MdbListApiException>().is_some_and(|e| e.status == Some(429)) {
        MdbListSyncError::RateLimit
    } else {
        MdbListSyncError::Unavailable
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct MdbListSyncState {
    pub scope: Option<MdbListAuthScope>,
    pub snapshot: Option<Arc<MdbListSyncSnapshot>>,
    pub is_loading: bool,
    pub error: Option<MdbListSyncError>,
    pub retry_at_epoch_ms: Option<i64>,
    pub attempted_at_epoch_ms: Option<i64>,
}
impl MdbListSyncState {
    pub fn has_loaded(&self) -> bool { self.snapshot.as_ref().is_some_and(|s| s.is_initialized) }
}

// ---- MdbListSyncRemote.kt ----

#[async_trait]
pub trait MdbListSyncRemote: Send + Sync {
    async fn activities(&self) -> anyhow::Result<MdbListActivities>;
    async fn watched(&self) -> anyhow::Result<Vec<MdbListWatchedRecord>>;
    async fn journal(&self, since: &str) -> anyhow::Result<MdbListPage<MdbListJournalRecord>>;
    async fn playback(&self) -> anyhow::Result<Vec<MdbListPlayback>>;
    async fn dropped(&self) -> anyhow::Result<Vec<MdbListDroppedRecord>>;
    async fn ratings(&self) -> anyhow::Result<Vec<MdbListRatingRecord>>;
}

pub struct MdbListHttpSyncRemote {
    pub core: Arc<Core>,
    pub scope: MdbListAuthScope,
}

impl MdbListHttpSyncRemote {
    async fn pages<T: Send>(
        &self,
        path: &str,
        initial: &[(&str, &str)],
        decode: impl Fn(&str) -> Decoded<MdbListPage<T>> + Send,
    ) -> anyhow::Result<MdbListPage<T>> {
        let app = self.core.app();
        let api = &app.metadata.mdb_list_tracker.api;
        let mut results = Vec::new();
        let mut visited: HashSet<Vec<(String, String)>> = HashSet::new();
        let base = query(initial);
        let with = |base: &[(String, String)], extra: Option<(&str, String)>| {
            let mut out = base.to_vec();
            out.push(("limit".into(), "1000".into()));
            out.extend(extra.map(|(k, v)| (k.to_string(), v)));
            out
        };
        let mut current = with(&base, None);
        let mut server_time: Option<String> = None;
        let accepted: &[u16] = if path == "/sync/journal" { &[409] } else { &[] };
        for _ in 0..1000 {
            if !visited.insert(current.clone()) {
                return Err(MdbListDecodingException.into());
            }
            let response = api.get_accepting(path, &current, self.scope, accepted).await?;
            let mut page = decode(&response.body)?;
            if page.requires_full_sync {
                page.items.clear();
                return Ok(page);
            }
            if response.status == 409 {
                return Err(MdbListApiException::new(Some(response.status), response.error_code(), None).into());
            }
            results.append(&mut page.items);
            server_time = server_time.or(page.server_time);
            current = if let Some(cursor) = page.next_cursor {
                let without_since: Vec<_> = base.iter().filter(|(k, _)| k != "since").cloned().collect();
                with(&without_since, Some(("cursor", cursor)))
            } else if let Some(offset) = page.next_offset {
                if path == "/sync/journal" {
                    return Err(MdbListDecodingException.into());
                }
                with(&base, Some(("offset", offset.to_string())))
            } else {
                let mut out = MdbListPage::of(results);
                out.server_time = server_time;
                return Ok(out);
            };
        }
        Err(MdbListDecodingException.into())
    }
}

#[async_trait]
impl MdbListSyncRemote for MdbListHttpSyncRemote {
    async fn activities(&self) -> anyhow::Result<MdbListActivities> {
        let app = self.core.app();
        let response = app.metadata.mdb_list_tracker.api.get("/sync/last_activities", &[], self.scope).await?;
        Ok(decode_activities(&response.body)?)
    }
    async fn watched(&self) -> anyhow::Result<Vec<MdbListWatchedRecord>> {
        Ok(self.pages("/sync/watched", &[("append_to_response", "poster")], decode_watched).await?.items)
    }
    async fn journal(&self, since: &str) -> anyhow::Result<MdbListPage<MdbListJournalRecord>> {
        self.pages("/sync/journal", &[("since", since)], decode_journal).await
    }
    async fn playback(&self) -> anyhow::Result<Vec<MdbListPlayback>> {
        let app = self.core.app();
        let response = app.metadata.mdb_list_tracker.api.get("/sync/playback", &[], self.scope).await?;
        Ok(decode_playback(&response.body)?)
    }
    async fn dropped(&self) -> anyhow::Result<Vec<MdbListDroppedRecord>> {
        let mut shows = self.pages("/sync/dropped", &[], |b| decode_dropped(b, false)).await?.items;
        shows.extend(self.pages("/sync/seasons/dropped", &[], |b| decode_dropped(b, true)).await?.items);
        Ok(shows)
    }
    async fn ratings(&self) -> anyhow::Result<Vec<MdbListRatingRecord>> {
        Ok(self.pages("/sync/ratings", &[], decode_user_ratings).await?.items)
    }
}

// ---- MdbListSyncEngine.kt ----

pub async fn synchronize(
    remote: &dyn MdbListSyncRemote,
    previous: &MdbListSyncSnapshot,
    include_ratings: bool,
) -> anyhow::Result<MdbListSyncSnapshot> {
    let activities = remote.activities().await?;
    let previous_activities = previous.activities.as_ref().filter(|_| previous.is_initialized);
    let full = previous_activities.is_none();
    let expired = match &previous.watermark {
        None => true,
        Some(watermark) => {
            !(0..JOURNAL_RETENTION_MS).contains(&(timestamp_ms(&activities.server_time)? - timestamp_ms(watermark)?))
        }
    };
    let invalid = |bucket| previous.invalidated_buckets.contains(&bucket);
    let changed = |check: fn(&MdbListActivities, &MdbListActivities) -> bool| {
        previous_activities.is_some_and(|p| check(&activities, p))
    };
    let mut watched_replaced = true;
    let watched = if full || expired || invalid(MdbListSyncBucket::Watched) {
        remote.watched().await?
    } else if changed(MdbListActivities::watched_changed) {
        let journal = remote.journal(previous.watermark.as_deref().unwrap_or_default()).await?;
        if journal.requires_full_sync { remote.watched().await? } else { apply_journal(previous, journal.items)? }
    } else {
        watched_replaced = false;
        previous.watched.clone()
    };
    let mut playback_replaced = true;
    let playback = if full || expired || invalid(MdbListSyncBucket::Playback) || changed(MdbListActivities::playback_changed) {
        remote.playback().await?
    } else {
        playback_replaced = false;
        previous.playback.clone()
    };
    let dropped = if full || expired || invalid(MdbListSyncBucket::Dropped) || changed(MdbListActivities::dropped_changed) {
        remote.dropped().await?
    } else {
        previous.dropped.clone()
    };
    let mut ratings_failed = false;
    let ratings = if !include_ratings {
        None
    } else if previous.ratings.is_none() || full || expired || invalid(MdbListSyncBucket::Ratings)
        || changed(MdbListActivities::ratings_changed)
    {
        match remote.ratings().await {
            Ok(ratings) => Some(ratings),
            Err(error) if is_cancelled(&error) => return Err(error),
            Err(_) => {
                ratings_failed = true;
                previous.ratings.clone()
            }
        }
    } else {
        previous.ratings.clone()
    };
    let watermark = Some(activities.server_time.clone());
    let next = MdbListSyncSnapshot {
        watched,
        playback,
        dropped,
        ratings,
        activities: Some(activities),
        watermark,
        checked_at_epoch_ms: Some(now_millis()),
        is_initialized: true,
        // The activity times are saved either way, so only this mark asks for the ratings again.
        invalidated_buckets: if ratings_failed { BTreeSet::from([MdbListSyncBucket::Ratings]) } else { BTreeSet::new() },
        ..previous.clone()
    };
    Ok(if watched_replaced || playback_replaced { next.normalize_media() } else { next })
}

pub(crate) fn apply_journal(
    snapshot: &MdbListSyncSnapshot,
    mut journal: Vec<MdbListJournalRecord>,
) -> Decoded<Vec<MdbListWatchedRecord>> {
    let mut index = MdbListMediaIndex::new(snapshot);
    journal.iter().for_each(|j| { index.add(j.r#type, MdbListMedia::of(j.ids.clone())); });
    let mut order: Vec<String> = Vec::new();
    let mut records: HashMap<String, MdbListWatchedRecord> = HashMap::new();
    for record in &snapshot.watched {
        let key = MdbListWatchedRecord { media: index.resolve(record.r#type, &record.media.ids), ..record.clone() }.key();
        if records.insert(key.clone(), record.clone()).is_none() {
            order.push(key);
        }
    }
    let mut timed = Vec::with_capacity(journal.len());
    for change in journal.drain(..) {
        timed.push((timestamp_ms(&change.action_at)?, change));
    }
    timed.sort_by_key(|(at, _)| *at);
    for (_, change) in timed {
        let record = MdbListWatchedRecord {
            r#type: change.r#type,
            media: index.resolve(change.r#type, &change.ids),
            watched_at: change.watched_at.unwrap_or(change.action_at),
            season: change.season,
            episode: change.episode,
            episode_title: None,
            episode_tmdb_id: change.episode_tmdb_id,
            episode_tvdb_id: change.episode_tvdb_id,
        };
        let key = record.key();
        if change.removed {
            if records.remove(&key).is_some() {
                order.retain(|k| *k != key);
            }
        } else {
            let previous = records.get(&key);
            let merged = MdbListWatchedRecord {
                episode_title: previous.and_then(|p| p.episode_title.clone()),
                episode_tmdb_id: record.episode_tmdb_id.or_else(|| previous.and_then(|p| p.episode_tmdb_id)),
                episode_tvdb_id: record.episode_tvdb_id.or_else(|| previous.and_then(|p| p.episode_tvdb_id)),
                ..record
            };
            if records.insert(key.clone(), merged).is_none() {
                order.push(key);
            }
        }
    }
    Ok(order.into_iter().filter_map(|k| records.remove(&k)).collect())
}

// ---- MdbListSyncRepository.kt ----

struct ClearLoading(StateFlow<MdbListSyncState>);
impl Drop for ClearLoading {
    fn drop(&mut self) {
        if self.0.with(|s| s.is_loading) {
            self.0.modify(|s| s.is_loading = false);
        }
    }
}

#[derive(Clone)]
struct ProgressState {
    scope: Option<MdbListAuthScope>,
    projection: Arc<MdbListProgressProjection>,
}

pub struct MdbListSyncRepository {
    core: Arc<Core>,
    pub state: StateFlow<MdbListSyncState>,
    progress: Mutex<Option<ProgressState>>,
    mutex: tokio::sync::Mutex<()>,
    gate: TrackingRefreshGate,
}

impl MdbListSyncRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            state: StateFlow::new(MdbListSyncState::default()),
            progress: Mutex::new(None),
            mutex: Default::default(),
            gate: TrackingRefreshGate::new(),
        }
    }

    /// Kotlin's `init` collector: reload whenever the profile, the authorization or the account changes.
    pub(crate) fn start(&self) {
        let core = self.core.clone();
        tokio::spawn(async move {
            let app = core.app();
            let tracker = &app.metadata.mdb_list_tracker;
            let mut profile = tracker.active_profile.subscribe();
            let mut auth = tracker.store.state.subscribe();
            drop(app);
            let mut last = None;
            loop {
                let profile_id = *profile.borrow_and_update();
                let key = {
                    let state = auth.borrow_and_update();
                    (profile_id, state.scope, state.user.as_ref().and_then(|u| u.id))
                };
                if last != Some(key) {
                    last = Some(key);
                    let app = core.app();
                    let tracker = &app.metadata.mdb_list_tracker;
                    let sync = &tracker.sync;
                    if !sync.matches_current(sync.state.with(|s| s.scope)) {
                        sync.clear_published();
                    }
                    if let Err(error) = sync.ensure_loaded().await {
                        let scope = tracker.store.scope();
                        if !is_cancelled(&error) && sync.matches_current(Some(scope)) {
                            sync.state.set(MdbListSyncState { scope: Some(scope), error: Some(to_sync_error(&error)), ..Default::default() });
                        }
                    }
                }
                tokio::select! {
                    changed = profile.changed() => if changed.is_err() { return },
                    changed = auth.changed() => if changed.is_err() { return },
                }
            }
        });
    }

    pub fn current_scope(&self) -> anyhow::Result<MdbListAuthScope> {
        let app = self.core.app();
        let scope = app.metadata.mdb_list_tracker.store.scope();
        self.check_scope(scope, true)?;
        Ok(scope)
    }
    /// Kotlin `scopeFor(profileId)`.
    pub fn scope_for(&self, profile_id: i32) -> anyhow::Result<MdbListAuthScope> {
        let scope = self.current_scope()?;
        if scope.profile_id != profile_id {
            return Err(super::auth::MdbListCancelled("MDBList profile changed").into());
        }
        Ok(scope)
    }
    pub fn current_snapshot(&self) -> Option<Arc<MdbListSyncSnapshot>> {
        let (scope, snapshot) = self.state.with(|s| (s.scope, s.snapshot.clone()));
        if self.matches_current(scope) { snapshot } else { None }
    }
    pub(crate) fn current_projection(&self) -> Arc<MdbListProgressProjection> {
        let held = self.progress.lock().clone();
        let app = self.core.app();
        held.filter(|p| self.matches_current(p.scope) && app.metadata.mdb_list_tracker.store.state.with(|s| s.is_authenticated))
            .map(|p| p.projection)
            .unwrap_or_else(MdbListProgressProjection::empty)
    }

    pub async fn ensure_loaded(&self) -> anyhow::Result<()> {
        let _lock = self.mutex.lock().await;
        self.load_current().map(|_| ())
    }

    pub fn refresh_async(&self, intent: TrackingRefreshIntent) {
        let core = self.core.clone();
        tokio::spawn(async move {
            let app = core.app();
            let _ = app.metadata.mdb_list_tracker.sync.refresh(intent).await;
        });
    }

    pub async fn refresh(&self, intent: TrackingRefreshIntent) -> anyhow::Result<()> {
        let app = self.core.app();
        let app = &app;
        let tracker = &app.metadata.mdb_list_tracker;
        let scope = tracker.store.scope();
        self.gate
            .run_if_needed(
                scope.generation,
                || tracker.store.state.with(|s| s.is_authenticated) && self.matches_current(Some(scope)) && self.should_refresh(intent),
                || async move {
                    let _lock = self.mutex.lock().await;
                    if self.check_scope(scope, true).is_err() {
                        return;
                    }
                    let attempted_at = now_millis();
                    let outcome: anyhow::Result<()> = async {
                        if tracker.store.state.with(|s| s.user.as_ref().and_then(|u| u.id)).is_none() {
                            tracker.api.refresh_user(scope).await?;
                        }
                        let Some(snapshot) = self.load_current()? else { return Ok(()) };
                        self.state.modify(|s| {
                            s.is_loading = true;
                            s.error = None;
                            s.attempted_at_epoch_ms = Some(attempted_at);
                        });
                        let ratings_enabled = app.tracking.tracking_settings_repository.ui_state.with(|s| s.rating_source)
                            == Some(TrackingProviderId::Mdblist);
                        // A dropped refresh must not leave the loading state behind.
                        let _loading = ClearLoading(self.state.clone());
                        let remote = MdbListHttpSyncRemote { core: self.core.clone(), scope };
                        #[cfg(test)]
                        let remote = super::test_support::sync_remote(remote);
                        #[cfg(not(test))]
                        let remote = &remote;
                        #[cfg(test)]
                        let remote = remote.as_ref();
                        let result = synchronize(remote, &snapshot, ratings_enabled).await?;
                        self.commit(scope, result)?;
                        self.state.modify(|s| s.attempted_at_epoch_ms = Some(attempted_at));
                        Ok(())
                    }
                    .await;
                    if let Err(error) = outcome {
                        if self.matches_current(Some(scope)) {
                            if is_cancelled(&error) {
                                self.state.modify(|s| s.is_loading = false);
                            } else {
                                self.state.modify(|s| {
                                    s.scope = Some(scope);
                                    s.is_loading = false;
                                    s.error = Some(to_sync_error(&error));
                                    s.retry_at_epoch_ms = retry_at_of(&error);
                                    s.attempted_at_epoch_ms = Some(attempted_at);
                                });
                            }
                        }
                    }
                },
            )
            .await;
        Ok(())
    }

    pub(crate) async fn mutate<T, F, Fut>(&self, scope: MdbListAuthScope, block: F) -> anyhow::Result<T>
    where
        F: FnOnce(Arc<MdbListSyncSnapshot>) -> Fut,
        Fut: Future<Output = anyhow::Result<(MdbListSyncSnapshot, T)>>,
    {
        let _lock = self.mutex.lock().await;
        self.check_scope(scope, true)?;
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        if tracker.store.state.with(|s| s.user.as_ref().and_then(|u| u.id)).is_none() {
            tracker.api.refresh_user(scope).await?;
        }
        let previous = self.load_current()?.ok_or(MdbListAuthException(MdbListAuthError::AuthorizationRevoked))?;
        let (next, result) = block(previous.clone()).await?;
        if next != *previous {
            self.commit(scope, next)?;
        }
        self.check_scope(scope, true)?;
        Ok(result)
    }

    pub(crate) async fn invalidate(&self, scope: MdbListAuthScope, buckets: &[MdbListSyncBucket]) -> anyhow::Result<()> {
        self.mutate(scope, |previous| async move {
            let mut next = (*previous).clone();
            next.invalidated_buckets.extend(buckets.iter().copied());
            Ok((next, ()))
        })
        .await
    }

    /// MdbListWriteReconciliation `write`: a failed or abandoned write marks its buckets for a reload.
    pub(crate) async fn write<T, F, Fut>(&self, scope: MdbListAuthScope, buckets: &[MdbListSyncBucket], block: F) -> anyhow::Result<T>
    where
        F: FnOnce(Arc<MdbListSyncSnapshot>) -> Fut,
        Fut: Future<Output = anyhow::Result<(MdbListSyncSnapshot, T)>>,
    {
        struct Abandoned {
            core: Arc<Core>,
            scope: MdbListAuthScope,
            buckets: Vec<MdbListSyncBucket>,
            armed: bool,
        }
        impl Drop for Abandoned {
            fn drop(&mut self) {
                if !self.armed {
                    return;
                }
                let (core, scope, buckets) = (self.core.clone(), self.scope, std::mem::take(&mut self.buckets));
                if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                    runtime.spawn(async move {
                        let app = core.app();
                        let _ = app.metadata.mdb_list_tracker.sync.invalidate(scope, &buckets).await;
                    });
                }
            }
        }
        let mut guard = Abandoned { core: self.core.clone(), scope, buckets: buckets.to_vec(), armed: true };
        let result = self.mutate(scope, block).await;
        guard.armed = false;
        if let Err(error) = &result {
            if self.invalidate(scope, buckets).await.is_ok() && !is_cancelled(error) {
                self.refresh_async(TrackingRefreshIntent::Invalidated);
            }
        }
        result
    }

    fn load_current(&self) -> anyhow::Result<Option<Arc<MdbListSyncSnapshot>>> {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        let scope = tracker.store.scope();
        self.check_scope(scope, false)?;
        let auth = tracker.store.state.value();
        if !auth.is_authenticated {
            self.clear_published();
            self.core.storage.store(SYNC_STORE).remove(&profile_key(PAYLOAD_KEY, scope.profile_id));
            return Ok(None);
        }
        let Some(account_id) = auth.user.as_ref().and_then(|u| u.id) else { return Ok(None) };
        let held = self.state.with(|s| {
            s.snapshot.clone().filter(|snapshot| s.scope == Some(scope) && snapshot.account_id == account_id)
        });
        if held.is_some() {
            return Ok(held);
        }
        let snapshot = self.core.storage.store(SYNC_STORE).get_string(&profile_key(PAYLOAD_KEY, scope.profile_id))
            .and_then(|payload| serde_json::from_str::<MdbListSyncSnapshot>(&payload).ok())
            .filter(|s| s.account_id == account_id)
            .unwrap_or_else(|| MdbListSyncSnapshot::new(account_id));
        self.check_scope(scope, true)?;
        let (usable, projection) = if snapshot.is_projectable() {
            let projection = Arc::new(MdbListProgressProjection::new(&snapshot));
            (snapshot, projection)
        } else {
            (MdbListSyncSnapshot::new(account_id), MdbListProgressProjection::empty())
        };
        let usable = Arc::new(usable);
        *self.progress.lock() = Some(ProgressState { scope: Some(scope), projection });
        self.state.set(MdbListSyncState { scope: Some(scope), snapshot: Some(usable.clone()), ..Default::default() });
        Ok(Some(usable))
    }

    fn commit(&self, scope: MdbListAuthScope, snapshot: MdbListSyncSnapshot) -> anyhow::Result<()> {
        self.check_scope(scope, true)?;
        let previous = self.state.with(|s| s.snapshot.clone());
        let held = self.progress.lock().as_ref().map(|p| p.projection.clone());
        let projection = match (previous, held) {
            (Some(p), Some(held)) if p.watched == snapshot.watched && p.playback == snapshot.playback && p.dropped == snapshot.dropped => held,
            _ => {
                if !snapshot.is_projectable() {
                    return Err(MdbListDecodingException.into());
                }
                Arc::new(MdbListProgressProjection::new(&snapshot))
            }
        };
        let payload = serde_json::to_string(&snapshot)?;
        self.core.storage.store(SYNC_STORE).put_string(&profile_key(PAYLOAD_KEY, scope.profile_id), Some(&payload));
        self.check_scope(scope, true)?;
        *self.progress.lock() = Some(ProgressState { scope: Some(scope), projection });
        self.state.set(MdbListSyncState { scope: Some(scope), snapshot: Some(Arc::new(snapshot)), ..Default::default() });
        Ok(())
    }

    fn should_refresh(&self, intent: TrackingRefreshIntent) -> bool {
        let current = self.state.value();
        if !self.matches_current(current.scope) {
            return true;
        }
        let now = now_millis();
        if current.retry_at_epoch_ms.is_some_and(|at| at > now) {
            return false;
        }
        if intent != TrackingRefreshIntent::Automatic {
            return true;
        }
        if current.error.is_some() {
            return current.attempted_at_epoch_ms.is_none_or(|at| !(0..ERROR_RETRY_MS).contains(&(now - at)));
        }
        if current.snapshot.as_ref().is_some_and(|s| !s.invalidated_buckets.is_empty()) {
            return true;
        }
        current.snapshot.as_ref().and_then(|s| s.checked_at_epoch_ms).is_none_or(|at| !(0..AUTOMATIC_INTERVAL_MS).contains(&(now - at)))
    }

    fn check_scope(&self, scope: MdbListAuthScope, require_authorization: bool) -> anyhow::Result<()> {
        if !self.matches_current(Some(scope)) {
            return Err(account_changed());
        }
        let app = self.core.app();
        if require_authorization && !app.metadata.mdb_list_tracker.store.state.with(|s| s.is_authenticated) {
            return Err(MdbListAuthException(MdbListAuthError::AuthorizationRevoked).into());
        }
        Ok(())
    }
    fn matches_current(&self, scope: Option<MdbListAuthScope>) -> bool {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        scope.is_some_and(|s| s.profile_id == tracker.active_profile_id() && tracker.store.is_current(s))
    }
    fn clear_published(&self) {
        *self.progress.lock() = None;
        self.state.set(MdbListSyncState::default());
    }

    /// Kotlin `PlatformMdbListSyncStorage.clearAll` / `remove`.
    pub(crate) fn clear_all_storage(&self) {
        let keys: Vec<String> = (1..=MAX_PROFILES).map(|id| profile_key(PAYLOAD_KEY, id)).collect();
        self.core.storage.store(SYNC_STORE).remove_all(keys.iter().map(String::as_str));
    }
    pub(crate) fn remove_stored(&self, profile_id: i32) {
        self.core.storage.store(SYNC_STORE).remove(&profile_key(PAYLOAD_KEY, profile_id));
    }
}
