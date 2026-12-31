//! Port of watchprogress/WatchProgressRepository.kt + Rules/Identity/Metadata/SourceProjection (interfaces).
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::{Core, StateFlow};
use crate::tracking::{TrackingProgressProvider, TrackingProviderId, WatchProgressSource};
use super::sync::{ProgressDeltaEvent, ProgressSyncAdapter, ProgressSyncRecord};
use super::watch_progress_models::WatchProgressEntry;

pub const CONTINUE_WATCHING_LIMIT: usize = super::watching_domain::DEFAULT_CONTINUE_WATCHING_LIMIT;

/// WatchProgressRules.kt `StoredWatchProgressPayload` (stored JSON; Kotlin encodeDefaults = true).
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredWatchProgressPayload {
    #[serde(default)] pub entries: Vec<WatchProgressEntry>,
    #[serde(default)] pub last_successful_push_epoch_ms: i64,
    #[serde(default)] pub delta_cursor_event_id: i64,
    #[serde(default)] pub delta_initialized: bool,
    #[serde(default)] pub dirty_progress_keys: BTreeSet<String>,
    #[serde(default)] pub pending_deletes: Vec<WatchProgressEntry>,
}

/// WatchProgressRules.kt `object WatchProgressCodec`.
pub struct WatchProgressCodec;
impl WatchProgressCodec {
    pub fn decode_entries(payload: &str) -> Vec<WatchProgressEntry> { Self::decode_payload(payload).entries }
    pub fn decode_payload(payload: &str) -> StoredWatchProgressPayload {
        let Ok(stored) = serde_json::from_str::<StoredWatchProgressPayload>(payload) else {
            return StoredWatchProgressPayload::default();
        };
        let migrated_raw: Vec<WatchProgressEntry> =
            stored.entries.iter().map(|e| with_resolved_progress_key(&e.normalized_completion())).collect();
        let migrated = sorted_freshest_first(newest_by_progress_key_ordered(&migrated_raw));
        let keys: BTreeSet<String> = migrated.iter().map(resolved_progress_key).collect();
        StoredWatchProgressPayload {
            dirty_progress_keys: stored.dirty_progress_keys.intersection(&keys).cloned().collect(),
            entries: migrated,
            ..stored
        }
    }
    pub fn encode_entries(entries: &[WatchProgressEntry]) -> String {
        Self::encode_payload(&StoredWatchProgressPayload { entries: entries.to_vec(), ..Default::default() })
    }
    /// Kotlin `encodePayload(entries, lastSuccessfulPushEpochMs, deltaCursorEventId, deltaInitialized, dirtyProgressKeys, pendingDeletes)`.
    pub fn encode_payload(payload: &StoredWatchProgressPayload) -> String {
        let normalized = StoredWatchProgressPayload {
            entries: sorted_freshest_first(newest_by_progress_key_ordered(&payload.entries)),
            ..payload.clone()
        };
        serde_json::to_string(&normalized).unwrap_or_else(|_| "{}".to_string())
    }
}

fn sorted_freshest_first(mut entries: Vec<WatchProgressEntry>) -> Vec<WatchProgressEntry> {
    entries.sort_by(|a, b| watch_progress_entry_freshness_cmp(b, a));
    entries
}

const WATCH_PROGRESS_SNAPSHOT_CONFLICT_TOLERANCE_MS: i64 = 1_000;

// WatchProgressRules.kt
pub fn should_store_watch_progress(position_ms: i64, duration_ms: i64) -> bool {
    super::watching_domain::should_store_progress(position_ms, duration_ms)
}
pub fn is_watch_progress_complete(position_ms: i64, duration_ms: i64, is_ended: bool) -> bool {
    super::watching_domain::is_progress_complete(position_ms, duration_ms, is_ended)
}
pub fn resume_entry_for_series(entries: &[WatchProgressEntry], meta_id: &str) -> Option<WatchProgressEntry> {
    let candidates = newest_by_progress_key_ordered(entries);
    let normalized = meta_id.trim();
    if normalized.is_empty() {
        return None;
    }
    let content_candidates: Vec<&WatchProgressEntry> =
        candidates.iter().filter(|e| e.parent_meta_id.trim() == normalized).collect();
    let seed = content_candidates.first()?;
    let has_series = content_candidates
        .iter()
        .any(|e| super::watching_domain::is_series_like_watching_content_type(Some(&e.parent_meta_type), false));
    let requested_type = if has_series { "series".to_string() } else { seed.parent_meta_type.clone() };
    let records: Vec<_> = candidates.iter().map(to_domain_progress_record).collect();
    let record = super::watching_domain::resume_progress_for_series(
        &super::watching_domain::WatchingContentRef { r#type: requested_type, id: normalized.to_string() },
        &records,
    )?;
    candidates.iter().find(|e| resolved_progress_key(e) == record.identity_key).cloned()
}
pub fn continue_watching_entries(entries: &[WatchProgressEntry], limit: usize) -> Vec<WatchProgressEntry> {
    continue_watching_entries_with(entries, limit, true)
}
/// Kotlin `continueWatchingEntries(limit, preferFurthestEpisode)`.
pub fn continue_watching_entries_with(entries: &[WatchProgressEntry], limit: usize, prefer_furthest_episode: bool) -> Vec<WatchProgressEntry> {
    let filtered: Vec<WatchProgressEntry> = entries
        .iter()
        .filter(|e| e.is_effectively_completed() || should_treat_as_in_progress_for_continue_watching(e))
        .cloned()
        .collect();
    let selection = newest_by_progress_key_ordered(&filtered);
    let records: Vec<_> = selection.iter().map(to_domain_progress_record).collect();
    let domain = super::watching_domain::continue_watching_progress_entries(&records, limit, prefer_furthest_episode);
    let identity_keys: BTreeSet<String> = domain.into_iter().map(|r| r.identity_key).collect();
    let mut out: Vec<WatchProgressEntry> = selection
        .into_iter()
        .filter(|e| identity_keys.contains(&resolved_progress_key(e)))
        .filter(should_treat_as_in_progress_for_continue_watching)
        .collect();
    out.sort_by(|a, b| b.last_updated_epoch_ms.cmp(&a.last_updated_epoch_ms));
    out
}
pub fn should_treat_as_in_progress_for_continue_watching(entry: &WatchProgressEntry) -> bool {
    let e = entry.normalized_completion();
    if e.is_effectively_completed() {
        return false;
    }
    e.last_position_ms > 0 || e.normalized_progress_percent().map(|p| p > 0.0) == Some(true)
}
pub fn should_use_as_completed_seed_for_continue_watching(entry: &WatchProgressEntry) -> bool {
    let e = entry.normalized_completion();
    if is_malformed_next_up_seed_content_id(Some(&e.parent_meta_id)) {
        return false;
    }
    e.is_effectively_completed()
}
pub fn should_replace_progress_snapshot_entry(existing: &WatchProgressEntry, candidate: &WatchProgressEntry) -> bool {
    let ne = existing.normalized_completion();
    let nc = candidate.normalized_completion();
    let existing_in_progress = should_treat_as_in_progress_for_continue_watching(&ne);
    let candidate_in_progress = should_treat_as_in_progress_for_continue_watching(&nc);
    if existing_in_progress != candidate_in_progress {
        let (in_progress, completed) = if candidate_in_progress { (&nc, &ne) } else { (&ne, &nc) };
        let current_enough =
            in_progress.last_updated_epoch_ms >= completed.last_updated_epoch_ms - WATCH_PROGRESS_SNAPSHOT_CONFLICT_TOLERANCE_MS;
        return if candidate_in_progress { current_enough } else { !current_enough };
    }
    nc.last_updated_epoch_ms > ne.last_updated_epoch_ms
}
pub fn should_cascade_completed_progress_to_watched_history(entry: &WatchProgressEntry, provider_owns_completed_history: bool) -> bool {
    !provider_owns_completed_history && entry.normalized_completion().is_completed
}
pub fn is_series_type_for_continue_watching(r#type: Option<&str>) -> bool {
    matches!(r#type, Some(t) if t.eq_ignore_ascii_case("series") || t.eq_ignore_ascii_case("tv"))
}
pub fn is_malformed_next_up_seed_content_id(content_id: Option<&str>) -> bool {
    let trimmed = content_id.map(str::trim).unwrap_or("");
    if trimmed.is_empty() {
        return true;
    }
    matches!(trimmed.to_lowercase().as_str(), "tmdb" | "imdb" | "trakt" | "tmdb:" | "imdb:" | "trakt:")
}
fn to_domain_progress_record(entry: &WatchProgressEntry) -> super::watching_domain::WatchingProgressRecord {
    let e = entry.normalized_completion();
    super::watching_domain::WatchingProgressRecord {
        content: super::watching_domain::WatchingContentRef { r#type: e.parent_meta_type.clone(), id: e.parent_meta_id.clone() },
        video_id: e.video_id.clone(),
        season_number: e.season_number,
        episode_number: e.episode_number,
        last_updated_epoch_ms: e.last_updated_epoch_ms,
        last_position_ms: e.last_position_ms,
        is_completed: e.is_effectively_completed(),
        episode_title: e.episode_title.clone(),
        episode_thumbnail: e.episode_thumbnail.clone(),
        identity_key: resolved_progress_key(&e),
    }
}

// WatchProgressIdentity.kt
/// Kotlin `buildWatchProgressKey(contentId, seasonNumber, episodeNumber)`; `video_id` is not used.
pub fn build_watch_progress_key(content_id: &str, video_id: &str, season: Option<i32>, episode: Option<i32>) -> String {
    let _ = video_id;
    match (season, episode) {
        (Some(s), Some(e)) => format!("{content_id}_s{s}e{e}"),
        _ => content_id.to_string(),
    }
}
pub fn resolved_progress_key(entry: &WatchProgressEntry) -> String {
    entry
        .progress_key
        .clone()
        .filter(|k| !k.trim().is_empty())
        .unwrap_or_else(|| build_watch_progress_key(&entry.parent_meta_id, "", entry.season_number, entry.episode_number))
}
pub fn with_resolved_progress_key(entry: &WatchProgressEntry) -> WatchProgressEntry {
    let resolved = resolved_progress_key(entry);
    if entry.progress_key.as_deref() == Some(resolved.as_str()) {
        entry.clone()
    } else {
        WatchProgressEntry { progress_key: Some(resolved), ..entry.clone() }
    }
}
pub fn record_resolved_progress_key(record: &ProgressSyncRecord) -> String {
    if !record.progress_key.trim().is_empty() {
        record.progress_key.clone()
    } else {
        build_watch_progress_key(&record.content_id, "", record.season, record.episode)
    }
}
pub fn delta_resolved_progress_key(event: &ProgressDeltaEvent) -> String {
    if !event.progress_key.trim().is_empty() {
        event.progress_key.clone()
    } else {
        build_watch_progress_key(&event.content_id, "", event.season, event.episode)
    }
}
fn cmp_f32(a: f32, b: f32) -> std::cmp::Ordering { a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal) }
pub fn watch_progress_entry_freshness_cmp(a: &WatchProgressEntry, b: &WatchProgressEntry) -> std::cmp::Ordering {
    let s = |v: &Option<String>| v.clone().unwrap_or_default();
    a.last_updated_epoch_ms
        .cmp(&b.last_updated_epoch_ms)
        .then(a.last_position_ms.cmp(&b.last_position_ms))
        .then(a.duration_ms.cmp(&b.duration_ms))
        .then(a.video_id.cmp(&b.video_id))
        .then(a.parent_meta_id.cmp(&b.parent_meta_id))
        .then(a.content_type.cmp(&b.content_type))
        .then(a.season_number.unwrap_or(i32::MIN).cmp(&b.season_number.unwrap_or(i32::MIN)))
        .then(a.episode_number.unwrap_or(i32::MIN).cmp(&b.episode_number.unwrap_or(i32::MIN)))
        .then(a.is_completed.cmp(&b.is_completed))
        .then(cmp_f32(
            a.normalized_progress_percent().unwrap_or(f32::NEG_INFINITY),
            b.normalized_progress_percent().unwrap_or(f32::NEG_INFINITY),
        ))
        .then(a.source.cmp(&b.source))
        .then(a.parent_meta_type.cmp(&b.parent_meta_type))
        .then(a.title.cmp(&b.title))
        .then(s(&a.logo).cmp(&s(&b.logo)))
        .then(s(&a.poster).cmp(&s(&b.poster)))
        .then(s(&a.background).cmp(&s(&b.background)))
        .then(s(&a.episode_title).cmp(&s(&b.episode_title)))
        .then(s(&a.episode_thumbnail).cmp(&s(&b.episode_thumbnail)))
        .then(s(&a.provider_name).cmp(&s(&b.provider_name)))
        .then(s(&a.provider_addon_id).cmp(&s(&b.provider_addon_id)))
        .then(s(&a.last_stream_title).cmp(&s(&b.last_stream_title)))
        .then(s(&a.last_stream_subtitle).cmp(&s(&b.last_stream_subtitle)))
        .then(s(&a.pause_description).cmp(&s(&b.pause_description)))
        .then(s(&a.last_source_url).cmp(&s(&b.last_source_url)))
        .then(s(&a.progress_key).cmp(&s(&b.progress_key)))
}
pub fn is_fresher_than(a: &WatchProgressEntry, b: &WatchProgressEntry) -> bool {
    watch_progress_entry_freshness_cmp(a, b) == std::cmp::Ordering::Greater
}
/// Kotlin `newestByProgressKey()` values, in first-seen key order (LinkedHashMap).
pub fn newest_by_progress_key_ordered(entries: &[WatchProgressEntry]) -> Vec<WatchProgressEntry> {
    let mut order: Vec<String> = Vec::new();
    let mut map: HashMap<String, WatchProgressEntry> = HashMap::new();
    for raw in entries {
        let entry = with_resolved_progress_key(raw);
        let key = resolved_progress_key(&entry);
        match map.get(&key) {
            None => {
                order.push(key.clone());
                map.insert(key, entry);
            }
            Some(existing) if is_fresher_than(&entry, existing) => {
                map.insert(key, entry);
            }
            _ => {}
        }
    }
    order.into_iter().filter_map(|k| map.remove(&k)).collect()
}
/// Keeps one newest row per logical progress key, independent of input order.
pub fn newest_by_progress_key(entries: &[WatchProgressEntry]) -> HashMap<String, WatchProgressEntry> {
    newest_by_progress_key_ordered(entries).into_iter().map(|e| (resolved_progress_key(&e), e)).collect()
}
fn max_fresh<'a>(items: impl Iterator<Item = &'a WatchProgressEntry>) -> Option<&'a WatchProgressEntry> {
    let mut best: Option<&WatchProgressEntry> = None;
    for item in items {
        if best.map(|b| is_fresher_than(item, b)).unwrap_or(true) {
            best = Some(item);
        }
    }
    best
}
/// Reuses an existing opaque server key when playback updates the same logical content row.
pub fn resolve_identity_for_upsert(entries: &[WatchProgressEntry], candidate: &WatchProgressEntry) -> WatchProgressEntry {
    let logical: Vec<&WatchProgressEntry> = entries
        .iter()
        .filter(|e| {
            e.parent_meta_id == candidate.parent_meta_id
                && e.season_number == candidate.season_number
                && e.episode_number == candidate.episode_number
        })
        .collect();
    let existing = max_fresh(logical.iter().copied().filter(|e| e.video_id == candidate.video_id))
        .or_else(|| max_fresh(logical.iter().copied()));
    let key = existing.map(resolved_progress_key).unwrap_or_else(|| resolved_progress_key(candidate));
    WatchProgressEntry { progress_key: Some(key), ..candidate.clone() }
}
pub fn resolve_progress_for_video(entries: &[WatchProgressEntry], video_id: &str, parent_meta_id: Option<&str>, season_number: Option<i32>, episode_number: Option<i32>) -> Option<WatchProgressEntry> {
    let candidates: Vec<&WatchProgressEntry> = entries
        .iter()
        .filter(|e| e.video_id == video_id)
        .filter(|e| parent_meta_id.map(|p| e.parent_meta_id == p).unwrap_or(true))
        .filter(|e| season_number.is_none() || e.season_number == season_number)
        .filter(|e| episode_number.is_none() || e.episode_number == episode_number)
        .collect();
    if candidates.is_empty() {
        return None;
    }
    let identities: std::collections::HashSet<(String, Option<i32>, Option<i32>)> =
        candidates.iter().map(|e| (e.parent_meta_id.clone(), e.season_number, e.episode_number)).collect();
    if identities.len() > 1 {
        return None;
    }
    max_fresh(candidates.into_iter()).cloned()
}

/// WatchProgressIdentity.kt `WatchProgressIdentityReconciliation`.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct WatchProgressIdentityReconciliation {
    pub entries: Vec<WatchProgressEntry>,
    /// Insertion-ordered (Kotlin linkedMapOf).
    pub migrated_keys: Vec<(String, String)>,
}

/// Migrates a legacy synthetic local key to the server's sole opaque key for the same logical row.
pub fn reconcile_local_progress_keys_with_snapshot(server_entries: &[ProgressSyncRecord], local_entries: &[WatchProgressEntry]) -> WatchProgressIdentityReconciliation {
    let server_keys: BTreeSet<String> = server_entries.iter().map(record_resolved_progress_key).collect();
    let mut by_identity: HashMap<(String, Option<i32>, Option<i32>), Vec<String>> = HashMap::new();
    for r in server_entries {
        let keys = by_identity.entry((r.content_id.clone(), r.season, r.episode)).or_default();
        let k = record_resolved_progress_key(r);
        if !keys.contains(&k) {
            keys.push(k);
        }
    }
    let mut migrations: Vec<(String, String)> = Vec::new();
    let reconciled = local_entries
        .iter()
        .map(|entry| {
            let local_key = resolved_progress_key(entry);
            if server_keys.contains(&local_key) {
                return entry.clone();
            }
            let synthetic = build_watch_progress_key(&entry.parent_meta_id, "", entry.season_number, entry.episode_number);
            let server_key = by_identity
                .get(&(entry.parent_meta_id.clone(), entry.season_number, entry.episode_number))
                .filter(|keys| keys.len() == 1)
                .map(|keys| keys[0].clone());
            match server_key {
                Some(sk) if local_key == synthetic && sk != local_key => {
                    if let Some(slot) = migrations.iter_mut().find(|(k, _)| *k == local_key) {
                        slot.1 = sk.clone();
                    } else {
                        migrations.push((local_key, sk.clone()));
                    }
                    WatchProgressEntry { progress_key: Some(sk), ..entry.clone() }
                }
                _ => entry.clone(),
            }
        })
        .collect();
    WatchProgressIdentityReconciliation { entries: reconciled, migrated_keys: migrations }
}

// WatchProgressSourceProjection.kt
pub fn project_watch_progress_source_entries(source: &WatchProgressSource, nuvio_entries: &[WatchProgressEntry], provider_entries: &[WatchProgressEntry]) -> Vec<WatchProgressEntry> {
    if source.provider_id().is_none() { nuvio_entries.to_vec() } else { provider_entries.to_vec() }
}

#[path = "watch_progress_metadata_projection.rs"]
mod metadata_projection;
use metadata_projection::{
    enrich_watch_progress_entry, metadata_key, needs_remote_metadata_enrichment, ProviderProgressMetadataOverlay,
    WatchProgressMetadataKey,
};

const METADATA_RESOLUTION_CONCURRENCY: usize = 4;
const METADATA_RESOLUTION_LIMIT: usize = 64;
const METADATA_FETCH_ATTEMPTS: u32 = 3;
const METADATA_ENRICHMENT_MAX_ATTEMPTS: u32 = 3;
const METADATA_ENRICHMENT_BACKOFF_MS: i64 = 10 * 60_000;
const METADATA_RETRY_BASE_DELAY_MS: u64 = 750;
const METADATA_INCOMPLETE_RETRY_LIMIT: u32 = 5;
const METADATA_INCOMPLETE_RETRY_BASE_DELAY_MS: u64 = 2_000;
const METADATA_INCOMPLETE_RETRY_MAX_DELAY_MS: u64 = 30_000;
const DELTA_PAGE_SIZE: i32 = 900;
const REMOTE_WRITE_DEDUP_WINDOW_MS: i64 = 5_000;
const STORE_NAME: &str = "nuvio_watch_progress";

fn now_ms() -> i64 {
    super::continue_watching::WatchProgressClock::now_epoch_ms()
}

fn is_server_id(id: &str) -> bool {
    crate::servers::ServerItemRef::is_server_id(Some(id))
}

/// Runs in the background; without a tokio runtime the work is dropped.
fn launch(work: impl std::future::Future<Output = ()> + Send + 'static) -> Option<tokio::task::JoinHandle<()>> {
    tokio::runtime::Handle::try_current().ok().map(|handle| handle.spawn(work))
}

/// Kotlin `MetadataResolutionRetryCoordinator`.
#[derive(Default)]
struct MetadataRetryCoordinator {
    generation: u64,
    active_generation: Option<u64>,
    active_fingerprint: Option<String>,
    last_requested_fingerprint: Option<String>,
    pending_fingerprint: Option<String>,
}

impl MetadataRetryCoordinator {
    fn reset(&mut self) {
        self.invalidate_active_resolution();
        self.last_requested_fingerprint = None;
    }
    fn invalidate_active_resolution(&mut self) {
        self.generation += 1;
        self.active_generation = None;
        self.active_fingerprint = None;
        self.pending_fingerprint = None;
    }
    fn request_for_providers(&mut self, fingerprint: &str) -> bool {
        if self.active_generation.is_some() {
            if self.active_fingerprint.as_deref() != Some(fingerprint) {
                self.pending_fingerprint = Some(fingerprint.to_string());
            }
            return false;
        }
        if self.last_requested_fingerprint.as_deref() == Some(fingerprint) {
            return false;
        }
        self.last_requested_fingerprint = Some(fingerprint.to_string());
        true
    }
    fn begin_resolution(&mut self, fingerprint: Option<String>) -> u64 {
        self.generation += 1;
        self.active_generation = Some(self.generation);
        self.active_fingerprint = fingerprint.clone();
        self.pending_fingerprint = None;
        if fingerprint.is_some() {
            self.last_requested_fingerprint = fingerprint;
        }
        self.generation
    }
    fn providers_observed_before_fetch(&mut self, generation: u64, fingerprint: &str) {
        if self.active_generation != Some(generation) {
            return;
        }
        self.active_fingerprint = Some(fingerprint.to_string());
        self.last_requested_fingerprint = Some(fingerprint.to_string());
        if self.pending_fingerprint.as_deref() == Some(fingerprint) {
            self.pending_fingerprint = None;
        }
    }
    fn finish_resolution(&mut self, generation: u64, current: Option<String>) -> bool {
        if self.active_generation != Some(generation) {
            return false;
        }
        self.active_generation = None;
        let should_retry = current.is_some()
            && current != self.active_fingerprint
            && (self.pending_fingerprint.is_some() || current != self.last_requested_fingerprint);
        self.active_fingerprint = None;
        self.pending_fingerprint = None;
        if should_retry {
            self.last_requested_fingerprint = current;
        }
        should_retry
    }
}

/// Kotlin `MetadataProviderReadiness.fingerprint`, or None when not ready.
fn provider_fingerprint(state: &crate::content::AddonsUiState) -> Option<String> {
    let mut urls: Vec<String> = crate::content::enabled_addons(&state.addons)
        .into_iter()
        .filter_map(|addon| addon.manifest)
        .filter(|manifest| manifest.resources.iter().any(|r| r.name == "meta"))
        .map(|manifest| manifest.transport_url.clone())
        .collect();
    if urls.is_empty() {
        return None;
    }
    urls.sort();
    Some(urls.join("|"))
}

#[derive(Default)]
struct Inner {
    has_loaded: bool,
    has_loaded_nuvio_remote_progress: bool,
    current_profile_id: i32,
    profile_generation: u64,
    active_source: WatchProgressSource,
    entries: BTreeMap<String, WatchProgressEntry>,
    dirty_keys: BTreeSet<String>,
    /// Removals Nuvio Sync has not confirmed, stamped with the time of removal. Server items stay here for good.
    pending_deletes: BTreeMap<String, WatchProgressEntry>,
    last_successful_push_epoch_ms: i64,
    delta_cursor_event_id: i64,
    delta_initialized: bool,
    metadata_retry: MetadataRetryCoordinator,
    metadata_job: Option<tokio::task::AbortHandle>,
    incomplete_fingerprint: Option<String>,
    incomplete_attempt: u32,
    enrichment_attempts: HashMap<String, u32>,
    enrichment_failed_at: HashMap<String, i64>,
    /// (profile, progress key) -> (entry without its timestamp, sent at).
    recent_writes: HashMap<(i32, String), (WatchProgressEntry, i64)>,
    account_jobs: Vec<tokio::task::JoinHandle<()>>,
}

impl Inner {
    fn replace_entries(&mut self, entries: &[WatchProgressEntry]) {
        self.entries = newest_by_progress_key(entries).into_iter().collect();
    }
    fn upsert_entry(&mut self, entry: &WatchProgressEntry) {
        let resolved = with_resolved_progress_key(entry);
        self.entries.insert(resolved_progress_key(&resolved), resolved);
    }
    fn remove_entry(&mut self, key: &str) -> Option<WatchProgressEntry> {
        self.dirty_keys.remove(key);
        self.entries.remove(key)
    }
    fn remove_entries_where(&mut self, matches: impl Fn(&WatchProgressEntry) -> bool) -> Vec<WatchProgressEntry> {
        let keys: Vec<String> = self.entries.iter().filter(|(_, e)| matches(e)).map(|(k, _)| k.clone()).collect();
        keys.iter().filter_map(|k| self.remove_entry(k)).collect()
    }
    fn entry_list(&self) -> Vec<WatchProgressEntry> {
        self.entries.values().cloned().collect()
    }
    fn should_send(&mut self, profile_id: i32, entry: &WatchProgressEntry, now: i64) -> bool {
        self.recent_writes.retain(|_, (_, sent)| {
            let elapsed = now - *sent;
            (0..REMOTE_WRITE_DEDUP_WINDOW_MS).contains(&elapsed)
        });
        let key = (profile_id, resolved_progress_key(entry));
        let normalized = WatchProgressEntry { last_updated_epoch_ms: 0, ..entry.clone() };
        if self.recent_writes.get(&key).map(|(e, _)| e) == Some(&normalized) {
            return false;
        }
        self.recent_writes.insert(key, (normalized, now));
        true
    }
    fn is_backed_off(&mut self, entry: &WatchProgressEntry) -> bool {
        let attempts = self.enrichment_attempts.get(&entry.video_id).copied().unwrap_or(0);
        // Old failures expire, so an add-on that has recovered is asked again.
        let age = now_ms() - self.enrichment_failed_at.get(&entry.video_id).copied().unwrap_or(0);
        if age >= METADATA_ENRICHMENT_BACKOFF_MS {
            self.enrichment_attempts.remove(&entry.video_id);
            false
        } else {
            attempts >= METADATA_ENRICHMENT_MAX_ATTEMPTS
        }
    }
    /// True for a server row this device removed afterwards. Newer playback from elsewhere cancels the removal.
    fn is_pending_delete(&mut self, key: &str, last_watched: i64) -> bool {
        let Some(removed_at) = self.pending_deletes.get(key).map(|e| e.last_updated_epoch_ms) else { return false };
        if last_watched <= removed_at {
            return true;
        }
        self.pending_deletes.remove(key);
        false
    }
}

#[derive(Default)]
struct PersistState {
    sequence: u64,
    persisted: HashMap<i32, u64>,
    pending: HashMap<i32, (u64, StoredWatchProgressPayload)>,
}

fn record_to_entry(record: &ProgressSyncRecord, cached: Option<&WatchProgressEntry>) -> WatchProgressEntry {
    WatchProgressEntry {
        content_type: record.content_type.clone(),
        parent_meta_id: record.content_id.clone(),
        parent_meta_type: cached.map(|c| c.parent_meta_type.clone()).unwrap_or_else(|| record.content_type.clone()),
        video_id: record.video_id.clone(),
        title: cached
            .map(|c| c.title.clone())
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| record.content_id.clone()),
        logo: cached.and_then(|c| c.logo.clone()),
        poster: cached.and_then(|c| c.poster.clone()),
        background: cached.and_then(|c| c.background.clone()),
        season_number: record.season,
        episode_number: record.episode,
        episode_title: cached.and_then(|c| c.episode_title.clone()),
        episode_thumbnail: cached.and_then(|c| c.episode_thumbnail.clone()),
        last_position_ms: record.position,
        duration_ms: record.duration,
        last_updated_epoch_ms: record.last_watched,
        provider_name: cached.and_then(|c| c.provider_name.clone()),
        provider_addon_id: cached.and_then(|c| c.provider_addon_id.clone()),
        last_stream_title: cached.and_then(|c| c.last_stream_title.clone()),
        last_stream_subtitle: cached.and_then(|c| c.last_stream_subtitle.clone()),
        pause_description: cached.and_then(|c| c.pause_description.clone()),
        last_source_url: cached.and_then(|c| c.last_source_url.clone()),
        is_completed: is_watch_progress_complete(record.position, record.duration, false),
        progress_percent: None,
        source: super::watch_progress_models::WATCH_PROGRESS_SOURCE_LOCAL.to_string(),
        tracking_provider_id: None,
        tracking_provider_item_id: None,
        tracking_source_url: None,
        progress_key: Some(record_resolved_progress_key(record)),
        excluded_next_up_seasons: BTreeSet::new(),
    }
}

/// The freshest server record of each progress key, filled in from the local entry of that key.
fn newest_record_entries(
    records: &[ProgressSyncRecord],
    cached: &HashMap<String, WatchProgressEntry>,
) -> BTreeMap<String, WatchProgressEntry> {
    let mut newest: BTreeMap<String, WatchProgressEntry> = BTreeMap::new();
    for record in records {
        let key = record_resolved_progress_key(record);
        let candidate = record_to_entry(record, cached.get(&key));
        if newest.get(&key).map(|existing| is_fresher_than(&candidate, existing)).unwrap_or(true) {
            newest.insert(key, candidate);
        }
    }
    newest
}

pub fn merge_watch_progress_entries_preserving_unsynced(
    server_entries: &[ProgressSyncRecord],
    local_entries: &[WatchProgressEntry],
    dirty_progress_keys: &BTreeSet<String>,
) -> BTreeMap<String, WatchProgressEntry> {
    let reconciliation = reconcile_local_progress_keys_with_snapshot(server_entries, local_entries);
    let effective_dirty: BTreeSet<String> = dirty_progress_keys
        .iter()
        .map(|key| {
            reconciliation
                .migrated_keys
                .iter()
                .find(|(old, _)| old == key)
                .map(|(_, new)| new.clone())
                .unwrap_or_else(|| key.clone())
        })
        .collect();
    let local_by_key = newest_by_progress_key(&reconciliation.entries);
    let mut merged = newest_record_entries(server_entries, &local_by_key);
    for (key, local) in &local_by_key {
        if !effective_dirty.contains(key) {
            continue;
        }
        if merged.get(key).map(|remote| is_fresher_than(local, remote)).unwrap_or(true) {
            merged.insert(key.clone(), local.clone());
        }
    }
    merged
}

/// Kotlin `applyWatchProgressDeltaEvents` + `decideWatchProgressDeltaEvent`.
fn apply_delta_events(inner: &mut Inner, events: &[ProgressDeltaEvent]) -> bool {
    let mut sorted: Vec<&ProgressDeltaEvent> = events.iter().collect();
    sorted.sort_by_key(|e| e.event_id);
    let mut latest: BTreeMap<String, &ProgressDeltaEvent> = BTreeMap::new();
    for event in sorted {
        let key = delta_resolved_progress_key(event);
        if key.trim().is_empty() {
            continue;
        }
        match event.operation.to_lowercase().as_str() {
            "delete" => {
                latest.insert(key, event);
            }
            "upsert" => {
                if !event.video_id.trim().is_empty() && !inner.is_pending_delete(&key, event.last_watched) {
                    latest.insert(key, event);
                }
            }
            _ => {}
        }
    }
    let mut changed = false;
    for (key, event) in latest {
        let current = inner.entries.get(&key).cloned();
        let dirty = inner.dirty_keys.contains(&key);
        if event.operation.eq_ignore_ascii_case("delete") {
            if current.is_some() && !dirty {
                changed |= inner.remove_entry(&key).is_some();
            }
            continue;
        }
        if event.video_id.trim().is_empty() {
            continue;
        }
        let record = ProgressSyncRecord {
            progress_key: event.progress_key.clone(),
            content_id: event.content_id.clone(),
            content_type: event.content_type.clone(),
            video_id: event.video_id.clone(),
            season: event.season,
            episode: event.episode,
            position: event.position,
            duration: event.duration,
            last_watched: event.last_watched,
        };
        let updated = record_to_entry(&record, current.as_ref());
        match &current {
            Some(c) if dirty && is_fresher_than(c, &updated) => continue,
            Some(c) if *c == updated => {}
            _ => {
                inner.upsert_entry(&updated);
                changed = true;
            }
        }
        inner.dirty_keys.remove(&key);
    }
    changed
}

/// Kotlin `object WatchProgressRepository`.
pub struct WatchProgressRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<super::watch_progress_models::WatchProgressUiState>,
    pub active_source_state: StateFlow<WatchProgressSource>,
    inner: parking_lot::Mutex<Inner>,
    persist_state: parking_lot::Mutex<PersistState>,
    nuvio_pull_mutex: tokio::sync::Mutex<()>,
    provider_metadata_overlay: ProviderProgressMetadataOverlay,
    observing: std::sync::atomic::AtomicBool,
}

impl WatchProgressRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            ui_state: StateFlow::new(Default::default()),
            active_source_state: StateFlow::new(WatchProgressSource::default()),
            inner: parking_lot::Mutex::new(Inner { current_profile_id: 1, ..Default::default() }),
            persist_state: Default::default(),
            nuvio_pull_mutex: Default::default(),
            provider_metadata_overlay: Default::default(),
            observing: Default::default(),
        }
    }

    // ---- lookups into other areas ----

    fn progress_providers(&self) -> Vec<Arc<dyn TrackingProgressProvider>> {
        self.core.app().tracking.tracking_provider_registry.progress_providers()
    }
    fn active_source(&self) -> WatchProgressSource {
        self.inner.lock().active_source
    }
    fn active_progress_provider(&self) -> Option<Arc<dyn TrackingProgressProvider>> {
        let id = self.active_source().provider_id()?;
        self.core.app().tracking.tracking_provider_registry.progress_provider(id)
    }
    fn is_progress_provider_available(&self, id: TrackingProviderId) -> bool {
        let app = self.core.app();
        let registry = &app.tracking.tracking_provider_registry;
        registry.progress_provider(id).is_some() && registry.is_authenticated(id)
    }
    fn active_profile_id(&self) -> i32 {
        self.core.app().account.profile_repository.active_profile_id()
    }
    fn sync_adapter(&self) -> Arc<super::sync::SupabaseProgressSyncAdapter> {
        self.core.app().watch.supabase_progress_sync_adapter.clone()
    }
    fn requested_effective_source(&self) -> WatchProgressSource {
        let requested = self.core.app().tracking.tracking_settings_repository.ui_state.value().watch_progress_source;
        crate::tracking::effective_watch_progress_source(requested, |id| self.is_progress_provider_available(id))
    }
    fn prepare_tracking(&self) {
        let app = self.core.app();
        crate::tracking::ensure_tracking_providers_registered(&app);
        app.tracking.tracking_provider_registry.ensure_loaded();
        app.tracking.tracking_settings_repository.ensure_loaded();
        for provider in self.progress_providers() {
            provider.ensure_loaded();
        }
    }

    /// Kotlin `init` block, started on first use.
    fn start_observers(&self) {
        use std::sync::atomic::Ordering;
        if tokio::runtime::Handle::try_current().is_err() || self.observing.swap(true, Ordering::SeqCst) {
            return;
        }
        for provider in self.progress_providers() {
            let core = self.core.clone();
            let changes = provider.changes();
            changes.collect(move |_| {
                let core = core.clone();
                let provider = provider.clone();
                async move {
                    let app = core.app();
                    let repo = &app.watch.watch_progress_repository;
                    if repo.active_source().provider_id() == Some(provider.provider_id()) {
                        repo.publish();
                        let has_loaded = repo.inner.lock().has_loaded;
                        if has_loaded && !provider.provides_complete_metadata() {
                            repo.resolve_remote_metadata();
                        }
                    }
                }
            });
        }
        let core = self.core.clone();
        self.core.app().content.addon_repository.ui_state.collect(move |state| {
            let core = core.clone();
            async move {
                core.app().watch.watch_progress_repository.retry_metadata_when_providers_ready(&state);
            }
        });
    }

    // ---- lifecycle ----

    pub fn ensure_loaded(&self) {
        self.prepare_tracking();
        self.start_observers();
        let has_loaded = self.inner.lock().has_loaded;
        if !has_loaded {
            self.update_active_source(self.requested_effective_source());
            self.load_from_disk(self.active_profile_id());
        }
    }

    pub fn on_profile_changed(&self, profile_id: i32) {
        {
            let inner = self.inner.lock();
            if profile_id == inner.current_profile_id && inner.has_loaded {
                return;
            }
        }
        self.update_active_source(self.requested_effective_source());
        self.load_from_disk(profile_id);
        for provider in self.progress_providers() {
            provider.on_profile_changed();
        }
    }

    pub fn clear_local_state(&self) {
        let jobs = std::mem::take(&mut self.inner.lock().account_jobs);
        for job in jobs {
            job.abort();
        }
        self.cancel_metadata_resolution(true);
        {
            let mut inner = self.inner.lock();
            inner.has_loaded = false;
            inner.has_loaded_nuvio_remote_progress = false;
            inner.current_profile_id = 1;
            inner.profile_generation += 1;
            inner.entries.clear();
            inner.dirty_keys.clear();
            inner.enrichment_attempts.clear();
            inner.last_successful_push_epoch_ms = 0;
            inner.delta_cursor_event_id = 0;
            inner.delta_initialized = false;
            inner.pending_deletes.clear();
            inner.recent_writes.clear();
        }
        self.update_active_source(WatchProgressSource::NuvioSync);
        self.provider_metadata_overlay.clear();
        for provider in self.progress_providers() {
            provider.clear_local_state();
        }
        self.ui_state.set(Default::default());
    }

    // ---- storage ----

    fn load_stored(&self, profile_id: i32) -> Option<String> {
        self.core.storage.store(STORE_NAME).get_string(&format!("watch_progress_{profile_id}"))
    }
    fn save_stored(&self, profile_id: i32, payload: &str) {
        self.core.storage.store(STORE_NAME).put_string(&format!("watch_progress_{profile_id}"), Some(payload));
    }
    fn read_stored_payload(&self, profile_id: i32) -> Option<StoredWatchProgressPayload> {
        let raw = self.load_stored(profile_id)?;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(WatchProgressCodec::decode_payload(trimmed))
        }
    }

    fn load_from_disk(&self, profile_id: i32) {
        self.cancel_metadata_resolution(true);
        self.provider_metadata_overlay.clear();
        // A persist still in flight has a newer snapshot than the stored file.
        let pending = self.persist_state.lock().pending.get(&profile_id).map(|(_, p)| p.clone());
        let stored = pending.or_else(|| self.read_stored_payload(profile_id));
        {
            let mut inner = self.inner.lock();
            inner.current_profile_id = profile_id;
            inner.profile_generation += 1;
            inner.has_loaded = true;
            inner.has_loaded_nuvio_remote_progress = false;
            inner.entries.clear();
            inner.dirty_keys.clear();
            inner.enrichment_attempts.clear();
            let payload = stored.unwrap_or_default();
            inner.pending_deletes =
                payload.pending_deletes.iter().map(|e| (resolved_progress_key(e), e.clone())).collect();
            inner.last_successful_push_epoch_ms = payload.last_successful_push_epoch_ms;
            inner.delta_cursor_event_id = payload.delta_cursor_event_id;
            inner.delta_initialized = payload.delta_initialized;
            inner.replace_entries(&payload.entries);
            let dirty: BTreeSet<String> =
                payload.dirty_progress_keys.into_iter().filter(|k| inner.entries.contains_key(k)).collect();
            inner.dirty_keys = dirty;
        }
        self.publish();
        self.resolve_remote_metadata();
    }

    fn persist(&self) {
        let (profile_id, payload) = {
            let inner = self.inner.lock();
            (
                inner.current_profile_id,
                StoredWatchProgressPayload {
                    entries: inner.entry_list(),
                    last_successful_push_epoch_ms: inner.last_successful_push_epoch_ms,
                    delta_cursor_event_id: inner.delta_cursor_event_id,
                    delta_initialized: inner.delta_initialized,
                    dirty_progress_keys: inner.dirty_keys.clone(),
                    pending_deletes: inner.pending_deletes.values().cloned().collect(),
                },
            )
        };
        let sequence = {
            let mut st = self.persist_state.lock();
            st.sequence += 1;
            let sequence = st.sequence;
            st.pending.insert(profile_id, (sequence, payload.clone()));
            sequence
        };
        if tokio::runtime::Handle::try_current().is_err() {
            self.write_persist(profile_id, sequence, &payload);
            return;
        }
        let core = self.core.clone();
        launch(async move {
            core.app().watch.watch_progress_repository.write_persist(profile_id, sequence, &payload);
        });
    }

    fn write_persist(&self, profile_id: i32, sequence: u64, payload: &StoredWatchProgressPayload) {
        let encoded = WatchProgressCodec::encode_payload(payload);
        let mut st = self.persist_state.lock();
        if sequence <= st.persisted.get(&profile_id).copied().unwrap_or(0) {
            return;
        }
        st.persisted.insert(profile_id, sequence);
        self.save_stored(profile_id, &encoded);
        if st.pending.get(&profile_id).map(|(s, _)| *s) == Some(sequence) {
            st.pending.remove(&profile_id);
        }
    }

    fn active_operation_generation(&self, profile_id: i32) -> Option<u64> {
        if self.active_profile_id() != profile_id {
            return None;
        }
        let needs_load = {
            let inner = self.inner.lock();
            !inner.has_loaded || inner.current_profile_id != profile_id
        };
        if needs_load {
            self.load_from_disk(profile_id);
        }
        Some(self.inner.lock().profile_generation)
    }

    fn is_active_operation(&self, profile_id: i32, generation: u64) -> bool {
        let same = {
            let inner = self.inner.lock();
            inner.current_profile_id == profile_id && inner.profile_generation == generation
        };
        same && self.active_profile_id() == profile_id
    }

    // ---- sources and refresh ----

    fn update_active_source(&self, source: WatchProgressSource) {
        self.inner.lock().active_source = source;
        self.active_source_state.set(source);
    }

    pub async fn force_snapshot_refresh_from_server(&self, profile_id: i32) {
        let source = self.active_source();
        self.refresh_for_source(source, profile_id, true).await;
    }

    pub async fn clear_local_and_force_snapshot_refresh_from_server(&self, profile_id: i32) {
        let app = self.core.app();
        app.watch.continue_watching_enrichment_cache.clear_all(profile_id);
        app.watch.watch_progress_source_coordinator.refresh_active_source(profile_id, true).await;
    }

    pub fn activate_source(&self, source: WatchProgressSource) {
        self.prepare_tracking();
        let has_loaded = self.inner.lock().has_loaded;
        if !has_loaded {
            self.load_from_disk(self.active_profile_id());
        }
        if self.active_source() == source {
            self.publish();
            return;
        }
        self.update_active_source(source);
        self.cancel_metadata_resolution(false);
        self.provider_metadata_overlay.clear();
        match self.active_progress_provider() {
            Some(provider) => provider.on_activated(),
            None => self.inner.lock().has_loaded_nuvio_remote_progress = false,
        }
        self.publish();
        if self.active_progress_provider().map(|p| p.provides_complete_metadata()) != Some(true) {
            self.resolve_remote_metadata();
        }
    }

    /// Kotlin also passes `sourceChanged`; the coordinator uses `refresh_for_source_changed`.
    pub async fn refresh_for_source(&self, source: WatchProgressSource, profile_id: i32, force: bool) -> bool {
        self.refresh_for_source_changed(source, profile_id, false, force).await
    }

    pub async fn refresh_for_source_changed(
        &self,
        source: WatchProgressSource,
        profile_id: i32,
        source_changed: bool,
        force: bool,
    ) -> bool {
        self.ensure_loaded();
        let Some(generation) = self.active_operation_generation(profile_id) else { return false };
        self.activate_source(source);
        match self.active_progress_provider() {
            Some(provider) => {
                self.refresh_provider_source(provider, profile_id, generation, source_changed, force).await
            }
            None => self.refresh_nuvio_source(profile_id, generation, force).await,
        }
    }

    async fn refresh_provider_source(
        &self,
        provider: Arc<dyn TrackingProgressProvider>,
        profile_id: i32,
        generation: u64,
        source_changed: bool,
        force: bool,
    ) -> bool {
        if !self.is_progress_provider_available(provider.provider_id()) {
            return false;
        }
        if let Err(error) = provider.refresh(force, source_changed).await {
            tracing::error!("Failed to refresh tracking watch progress: {error:#}");
            return false;
        }
        if self.is_active_operation(profile_id, generation)
            && self.active_source().provider_id() == Some(provider.provider_id())
        {
            self.publish();
        }
        let state = provider.snapshot();
        state.has_loaded_remote_progress && state.error_message.is_none()
    }

    async fn refresh_nuvio_source(&self, profile_id: i32, generation: u64, force: bool) -> bool {
        let signed_in = matches!(
            self.core.app().account.auth_repository.state.value(),
            crate::account::AuthState::Authenticated { is_anonymous: false, .. }
        );
        if !signed_in {
            // There is no upstream source for this account, so local state is authoritative.
            self.inner.lock().has_loaded_nuvio_remote_progress = true;
            self.publish();
            return true;
        }
        let _guard = self.nuvio_pull_mutex.lock().await;
        let result = if force {
            self.pull_nuvio_snapshot(profile_id, generation).await
        } else {
            self.pull_delta(profile_id, generation).await
        };
        match result {
            Ok(()) => true,
            Err(error) => {
                tracing::error!("Failed to refresh Nuvio watch progress: {error:#}");
                false
            }
        }
    }

    async fn pull_nuvio_snapshot(&self, profile_id: i32, generation: u64) -> anyhow::Result<()> {
        let cursor = match self.sync_adapter().get_delta_cursor(profile_id).await {
            Ok(cursor) => cursor,
            Err(error) => {
                tracing::warn!("Watch progress cursor unavailable during snapshot refresh: {error:#}");
                None
            }
        };
        self.pull_full(profile_id, cursor.is_none(), generation).await?;
        if !self.is_active_operation(profile_id, generation) {
            return Ok(());
        }
        if let Some(cursor) = cursor {
            {
                let mut inner = self.inner.lock();
                inner.delta_cursor_event_id = cursor;
                inner.delta_initialized = true;
            }
            self.persist();
        }
        Ok(())
    }

    async fn pull_delta(&self, profile_id: i32, generation: u64) -> anyhow::Result<()> {
        if !self.is_active_operation(profile_id, generation) {
            return Ok(());
        }
        let (initialized, mut cursor) = {
            let inner = self.inner.lock();
            (inner.delta_initialized, inner.delta_cursor_event_id)
        };
        if !initialized {
            return self.pull_nuvio_snapshot(profile_id, generation).await;
        }
        let mut changed = false;
        let mut cursor_advanced = false;
        loop {
            let events = match self.sync_adapter().pull_delta(profile_id, cursor, DELTA_PAGE_SIZE).await {
                Ok(events) => events,
                Err(error) => {
                    tracing::warn!("Watch progress delta pull unavailable, falling back to full pull: {error:#}");
                    return self.pull_full(profile_id, true, generation).await;
                }
            };
            if !self.is_active_operation(profile_id, generation) {
                return Ok(());
            }
            let Some(newest) = events.iter().map(|e| e.event_id).max() else { break };
            {
                let mut inner = self.inner.lock();
                changed |= apply_delta_events(&mut inner, &events);
                cursor_advanced |= newest > cursor;
                cursor = cursor.max(newest);
                inner.delta_cursor_event_id = cursor;
                inner.delta_initialized = true;
            }
            if (events.len() as i32) < DELTA_PAGE_SIZE {
                break;
            }
        }
        let readiness_changed = {
            let mut inner = self.inner.lock();
            inner.has_loaded = true;
            !std::mem::replace(&mut inner.has_loaded_nuvio_remote_progress, true)
        };
        if changed || readiness_changed {
            self.publish();
        }
        if changed || cursor_advanced {
            self.persist();
        }
        if changed {
            self.resolve_remote_metadata();
        }
        Ok(())
    }

    async fn pull_full(&self, profile_id: i32, reset_delta_state: bool, generation: u64) -> anyhow::Result<()> {
        let pulled = self.sync_adapter().pull(profile_id, None, None).await?;
        if !self.is_active_operation(profile_id, generation) {
            return Ok(());
        }
        {
            let mut inner = self.inner.lock();
            let mut server: Vec<ProgressSyncRecord> = Vec::new();
            for record in pulled {
                if !inner.is_pending_delete(&record_resolved_progress_key(&record), record.last_watched) {
                    server.push(record);
                }
            }
            let local = inner.entry_list();
            let reconciliation = reconcile_local_progress_keys_with_snapshot(&server, &local);
            for (old, new) in &reconciliation.migrated_keys {
                if inner.dirty_keys.remove(old) {
                    inner.dirty_keys.insert(new.clone());
                }
            }
            let dirty_before = inner.dirty_keys.clone();
            let updated: Vec<WatchProgressEntry> =
                merge_watch_progress_entries_preserving_unsynced(&server, &reconciliation.entries, &dirty_before)
                    .into_values()
                    .collect();
            inner.replace_entries(&updated);
            if !dirty_before.is_empty() {
                let local_by_key = newest_by_progress_key(&reconciliation.entries);
                let remote_by_key = newest_record_entries(&server, &local_by_key);
                for key in &dirty_before {
                    let acknowledged = remote_by_key.get(key).is_some_and(|remote| {
                        !local_by_key.get(key).is_some_and(|l| is_fresher_than(l, remote))
                    });
                    if acknowledged {
                        inner.dirty_keys.remove(key);
                    }
                }
            }
            if reset_delta_state {
                inner.delta_cursor_event_id = 0;
                inner.delta_initialized = false;
            }
            inner.has_loaded = true;
            inner.has_loaded_nuvio_remote_progress = true;
        }
        self.publish();
        self.persist();
        self.resolve_remote_metadata();
        Ok(())
    }

    // ---- metadata ----

    fn retry_metadata_when_providers_ready(&self, state: &crate::content::AddonsUiState) {
        let has_loaded = self.inner.lock().has_loaded;
        if !has_loaded || self.active_progress_provider().map(|p| p.provides_complete_metadata()) == Some(true) {
            return;
        }
        let Some(fingerprint) = provider_fingerprint(state) else { return };
        {
            let mut inner = self.inner.lock();
            if !inner.metadata_retry.request_for_providers(&fingerprint) {
                return;
            }
            inner.enrichment_attempts.clear();
        }
        self.resolve_remote_metadata();
    }

    fn cancel_metadata_resolution(&self, reset_provider_history: bool) {
        let mut inner = self.inner.lock();
        if reset_provider_history {
            inner.metadata_retry.reset();
        } else {
            inner.metadata_retry.invalidate_active_resolution();
        }
        inner.incomplete_fingerprint = None;
        inner.incomplete_attempt = 0;
        if let Some(job) = inner.metadata_job.take() {
            job.abort();
        }
    }

    fn missing_metadata_entries(&self) -> Vec<WatchProgressEntry> {
        self.current_entries().into_iter().filter(needs_remote_metadata_enrichment).collect()
    }

    fn resolve_remote_metadata(&self) {
        if tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        let missing = self.missing_metadata_entries();
        let (profile_id, generation, source, missing) = {
            let mut inner = self.inner.lock();
            let missing: Vec<WatchProgressEntry> = missing.into_iter().filter(|e| !inner.is_backed_off(e)).collect();
            (inner.current_profile_id, inner.profile_generation, inner.active_source, missing)
        };
        let mut groups: Vec<(WatchProgressMetadataKey, Vec<WatchProgressEntry>)> = Vec::new();
        for entry in continue_watching_entries(&missing, METADATA_RESOLUTION_LIMIT) {
            let key = metadata_key(&entry);
            match groups.iter_mut().find(|(k, _)| *k == key) {
                Some(group) => group.1.push(entry),
                None => groups.push((key, vec![entry])),
            }
        }
        if groups.is_empty() {
            return;
        }
        let at_start = provider_fingerprint(&self.core.app().content.addon_repository.ui_state.value());
        let resolution = {
            let mut inner = self.inner.lock();
            if let Some(job) = inner.metadata_job.take() {
                job.abort();
            }
            inner.metadata_retry.begin_resolution(at_start)
        };
        let core = self.core.clone();
        let job = launch(async move {
            run_metadata_resolution(core, groups, profile_id, generation, source, resolution).await;
        });
        self.inner.lock().metadata_job = job.map(|j| j.abort_handle());
    }

    fn is_active_metadata_target(&self, profile_id: i32, generation: u64, source: WatchProgressSource) -> bool {
        self.is_active_operation(profile_id, generation) && self.active_source() == source
    }

    fn apply_metadata(
        &self,
        source: WatchProgressSource,
        key: WatchProgressMetadataKey,
        entries: &[WatchProgressEntry],
        meta: Option<crate::content::MetaDetails>,
    ) -> usize {
        let mut inner = self.inner.lock();
        let Some(meta) = meta else {
            for entry in entries {
                *inner.enrichment_attempts.entry(entry.video_id.clone()).or_insert(0) += 1;
                inner.enrichment_failed_at.insert(entry.video_id.clone(), now_ms());
            }
            return 0;
        };
        for entry in entries {
            inner.enrichment_attempts.remove(&entry.video_id);
        }
        if source.provider_id().is_some() {
            drop(inner);
            return if self.provider_metadata_overlay.put(source, key, meta) { entries.len() } else { 0 };
        }
        let mut applied = 0;
        for entry in entries {
            let Some(current) = inner.entries.get(&resolved_progress_key(entry)).cloned() else { continue };
            let enriched = enrich_watch_progress_entry(&current, &meta);
            if enriched == current {
                continue;
            }
            inner.upsert_entry(&enriched);
            applied += 1;
        }
        applied
    }

    /// Retries with a bounded back-off while continue-watching entries still lack metadata.
    fn schedule_incomplete_metadata_retry(&self, profile_id: i32, generation: u64) {
        let has_loaded = self.inner.lock().has_loaded;
        if !has_loaded || self.active_progress_provider().map(|p| p.provides_complete_metadata()) == Some(true) {
            return;
        }
        if !self.is_active_operation(profile_id, generation) {
            return;
        }
        let still_missing: BTreeSet<String> =
            continue_watching_entries(&self.missing_metadata_entries(), METADATA_RESOLUTION_LIMIT)
                .iter()
                .map(|e| format!("{}|{}", e.parent_meta_id, e.content_type))
                .collect();
        let delay_ms = {
            let mut inner = self.inner.lock();
            if still_missing.is_empty() {
                inner.incomplete_fingerprint = None;
                inner.incomplete_attempt = 0;
                return;
            }
            let fingerprint = still_missing.into_iter().collect::<Vec<_>>().join(";");
            if inner.incomplete_fingerprint.as_deref() != Some(fingerprint.as_str()) {
                inner.incomplete_fingerprint = Some(fingerprint);
                inner.incomplete_attempt = 0;
            }
            if inner.incomplete_attempt >= METADATA_INCOMPLETE_RETRY_LIMIT {
                return;
            }
            inner.incomplete_attempt += 1;
            (METADATA_INCOMPLETE_RETRY_BASE_DELAY_MS << (inner.incomplete_attempt - 1))
                .min(METADATA_INCOMPLETE_RETRY_MAX_DELAY_MS)
        };
        let core = self.core.clone();
        launch(async move {
            tokio::time::sleep(std::time::Duration::from_millis(delay_ms)).await;
            let app = core.app();
            let repo = &app.watch.watch_progress_repository;
            if !repo.is_active_operation(profile_id, generation) {
                return;
            }
            let has_loaded = repo.inner.lock().has_loaded;
            if !has_loaded || repo.active_progress_provider().map(|p| p.provides_complete_metadata()) == Some(true) {
                return;
            }
            repo.resolve_remote_metadata();
        });
    }

    // ---- playback writes ----

    pub fn upsert_playback_progress(&self, session: &super::WatchProgressPlaybackSession, snapshot: &crate::player_runtime::PlayerPlaybackSnapshot, sync_remote: bool) {
        self.ensure_loaded();
        self.upsert(session, snapshot, sync_remote);
    }

    pub fn flush_playback_progress(&self, session: &super::WatchProgressPlaybackSession, snapshot: &crate::player_runtime::PlayerPlaybackSnapshot, sync_remote: bool) {
        self.upsert_playback_progress(session, snapshot, sync_remote);
    }

    fn upsert(&self, session: &super::WatchProgressPlaybackSession, snapshot: &crate::player_runtime::PlayerPlaybackSnapshot, sync_remote: bool) {
        let target_profile_id = session.profile_id;
        let position_ms = snapshot.position_ms.max(0);
        let duration_ms = snapshot.duration_ms.max(0);
        let is_completed = is_watch_progress_complete(position_ms, duration_ms, snapshot.is_ended);
        if !is_completed && !should_store_watch_progress(position_ms, duration_ms) {
            return;
        }
        let provider = self.active_progress_provider();
        let parent_meta_id = provider
            .as_ref()
            .map(|p| p.normalize_parent_content_id(&session.parent_meta_id, Some(&session.video_id)))
            .unwrap_or_else(|| session.parent_meta_id.clone());
        let candidate = WatchProgressEntry {
            content_type: session.content_type.clone(),
            parent_meta_id,
            parent_meta_type: session.parent_meta_type.clone(),
            video_id: session.video_id.clone(),
            title: session.title.clone(),
            logo: session.logo.clone(),
            poster: session.poster.clone(),
            background: session.background.clone(),
            season_number: session.season_number,
            episode_number: session.episode_number,
            episode_title: session.episode_title.clone(),
            episode_thumbnail: session.episode_thumbnail.clone(),
            last_position_ms: if is_completed && duration_ms > 0 { duration_ms } else { position_ms },
            duration_ms,
            last_updated_epoch_ms: now_ms(),
            provider_name: session.provider_name.clone(),
            provider_addon_id: session.provider_addon_id.clone(),
            last_stream_title: session.last_stream_title.clone(),
            last_stream_subtitle: session.last_stream_subtitle.clone(),
            pause_description: session.pause_description.clone(),
            last_source_url: session.last_source_url.clone(),
            is_completed,
            progress_percent: None,
            source: super::watch_progress_models::WATCH_PROGRESS_SOURCE_LOCAL.to_string(),
            tracking_provider_id: None,
            tracking_provider_item_id: None,
            tracking_source_url: None,
            progress_key: None,
            excluded_next_up_seasons: BTreeSet::new(),
        }
        .normalized_completion();
        let sent_at = candidate.last_updated_epoch_ms;

        let current_profile_id = self.inner.lock().current_profile_id;
        if target_profile_id != current_profile_id || self.active_profile_id() != target_profile_id {
            let stored = self.read_stored_payload(target_profile_id).map(|p| p.entries).unwrap_or_default();
            let resolved = resolve_identity_for_upsert(&stored, &candidate);
            if sync_remote && !self.inner.lock().should_send(target_profile_id, &resolved, sent_at) {
                return;
            }
            let entry = self.upsert_stored_profile_progress(target_profile_id, &resolved);
            if sync_remote {
                self.push_scrobble_to_server(entry, target_profile_id);
            }
            return;
        }

        let local = self.inner.lock().entry_list();
        let entry = resolve_identity_for_upsert(&local, &candidate);
        if sync_remote && !self.inner.lock().should_send(target_profile_id, &entry, sent_at) {
            return;
        }
        if entry.parent_meta_type.eq_ignore_ascii_case("series") {
            self.core
                .app()
                .watch
                .continue_watching_preferences_repository
                .remove_dismissed_next_up_keys_for_content(&entry.parent_meta_id);
        }
        if sync_remote && provider.is_none() && entry.is_completed && entry.duration_ms <= 0 {
            // No duration to sync (MX Player completion): record it like "Mark as watched".
            self.clear_progress(std::slice::from_ref(&entry.video_id), Some(&entry.parent_meta_id));
            self.core.app().watch.watching_actions.on_progress_entry_updated(&entry, true);
            return;
        }
        let needs_metadata = {
            let mut inner = self.inner.lock();
            inner.upsert_entry(&entry);
            let key = resolved_progress_key(&entry);
            inner.pending_deletes.remove(&key);
            inner.dirty_keys.insert(key);
            needs_remote_metadata_enrichment(&entry) && !inner.is_backed_off(&entry)
        };
        if let Some(p) = &provider {
            p.apply_optimistic_progress(&entry);
        }
        self.publish();
        self.persist();
        if needs_metadata {
            self.resolve_remote_metadata();
        }
        if sync_remote {
            self.push_scrobble_to_server(entry.clone(), target_profile_id);
        }
        let provider_owns = provider.as_ref().map(|p| p.owns_completed_history_projection()) == Some(true);
        if should_cascade_completed_progress_to_watched_history(&entry, provider_owns) {
            self.core.app().watch.watching_actions.on_progress_entry_updated(&entry, sync_remote);
        }
    }

    fn upsert_stored_profile_progress(&self, profile_id: i32, entry: &WatchProgressEntry) -> WatchProgressEntry {
        let mut stored = self.read_stored_payload(profile_id).unwrap_or_default();
        let resolved = resolve_identity_for_upsert(&stored.entries, entry);
        let key = resolved_progress_key(&resolved);
        stored.entries.retain(|e| resolved_progress_key(e) != key);
        stored.entries.push(resolved.clone());
        stored.pending_deletes.retain(|e| resolved_progress_key(e) != key);
        stored.dirty_progress_keys.insert(key);
        self.save_stored(profile_id, &WatchProgressCodec::encode_payload(&stored));
        resolved
    }

    pub fn apply_external_progress(&self, entries: Vec<WatchProgressEntry>) {
        self.ensure_loaded();
        let changed = {
            let mut inner = self.inner.lock();
            let mut changed = false;
            for candidate in &entries {
                let entry = resolve_identity_for_upsert(&inner.entry_list(), candidate);
                let newer_exists = inner
                    .entries
                    .get(&resolved_progress_key(&entry))
                    .is_some_and(|e| e.last_updated_epoch_ms >= entry.last_updated_epoch_ms);
                if newer_exists {
                    continue;
                }
                inner.upsert_entry(&entry);
                changed = true;
            }
            changed
        };
        if changed {
            self.publish();
            self.persist();
        }
    }

    // ---- removal ----

    fn remove_stored_local_entries(&self, targets: &[WatchProgressEntry]) -> Vec<WatchProgressEntry> {
        let keys: BTreeSet<String> = targets.iter().map(resolved_progress_key).collect();
        self.inner.lock().remove_entries_where(|local| {
            keys.contains(&resolved_progress_key(local))
                || targets.iter().any(|t| {
                    local.parent_meta_id == t.parent_meta_id
                        && local.season_number == t.season_number
                        && local.episode_number == t.episode_number
                })
        })
    }

    fn remove_from_provider(&self, provider: Arc<dyn TrackingProgressProvider>, entries: Vec<WatchProgressEntry>) {
        let locally_removed = self.remove_stored_local_entries(&entries);
        provider.apply_optimistic_removal(&entries);
        if !locally_removed.is_empty() {
            self.persist();
            self.push_delete_to_server(locally_removed);
        }
        self.publish();
        if !entries.is_empty() {
            launch(async move {
                if let Err(error) = provider.remove_progress(&entries).await {
                    tracing::error!("Failed to remove tracking playback progress: {error:#}");
                }
            });
        }
    }

    pub fn clear_progress(&self, video_ids: &[String], parent_meta_id: Option<&str>) {
        self.ensure_loaded();
        if video_ids.is_empty() {
            return;
        }
        let matches = |e: &WatchProgressEntry| {
            video_ids.contains(&e.video_id) && parent_meta_id.map(|p| e.parent_meta_id == p).unwrap_or(true)
        };
        if let Some(provider) = self.active_progress_provider() {
            let entries: Vec<WatchProgressEntry> = self.current_entries().into_iter().filter(|e| matches(e)).collect();
            self.remove_from_provider(provider, entries);
            return;
        }
        let removed = self.inner.lock().remove_entries_where(matches);
        if !removed.is_empty() {
            self.publish();
            self.persist();
            self.push_delete_to_server(removed);
        }
    }

    pub fn remove_progress(&self, content_id: &str, season_number: Option<i32>, episode_number: Option<i32>) {
        self.ensure_loaded();
        let content_id = content_id.trim();
        if content_id.is_empty() {
            return;
        }
        let entries: Vec<WatchProgressEntry> = self
            .current_entries()
            .into_iter()
            .filter(|e| {
                e.parent_meta_id == content_id
                    && match (season_number, episode_number) {
                        (Some(s), Some(ep)) => e.season_number == Some(s) && e.episode_number == Some(ep),
                        _ => true,
                    }
            })
            .collect();
        if entries.is_empty() {
            return;
        }
        if let Some(provider) = self.active_progress_provider() {
            self.remove_from_provider(provider, entries);
            return;
        }
        {
            let mut inner = self.inner.lock();
            for entry in &entries {
                inner.remove_entry(&resolved_progress_key(entry));
            }
        }
        self.publish();
        self.persist();
        self.push_delete_to_server(entries);
    }

    // ---- reads ----

    pub fn progress_for_video(&self, video_id: &str, parent_meta_id: Option<&str>, season_number: Option<i32>, episode_number: Option<i32>) -> Option<WatchProgressEntry> {
        self.ensure_loaded();
        resolve_progress_for_video(&self.current_entries(), video_id, parent_meta_id, season_number, episode_number)
    }

    pub fn resume_entry_for_series(&self, meta_id: &str) -> Option<WatchProgressEntry> {
        self.ensure_loaded();
        resume_entry_for_series(&self.current_entries(), meta_id)
    }

    pub fn continue_watching(&self) -> Vec<WatchProgressEntry> {
        self.ensure_loaded();
        let app = self.core.app();
        let preferences = &app.watch.continue_watching_preferences_repository;
        preferences.ensure_loaded();
        continue_watching_entries_with(
            &self.current_entries(),
            CONTINUE_WATCHING_LIMIT,
            preferences.ui_state.value().up_next_from_furthest_episode,
        )
    }

    pub fn refresh_episode_progress(&self, content_id: &str, force_refresh: bool) {
        self.ensure_loaded();
        let Some(provider) = self.active_progress_provider() else { return };
        let content_id = content_id.to_string();
        launch(async move {
            provider.refresh_episode_progress(&content_id, force_refresh).await;
        });
    }

    // ---- uploads ----

    fn push_scrobble_to_server(&self, entry: WatchProgressEntry, profile_id: i32) {
        if is_server_id(&entry.parent_meta_id) {
            return;
        }
        let generation = {
            let inner = self.inner.lock();
            (profile_id == inner.current_profile_id).then_some(inner.profile_generation)
        };
        let core = self.core.clone();
        let job = launch(async move {
            let app = core.app();
            let repo = &app.watch.watch_progress_repository;
            let entries = [entry];
            match repo.sync_adapter().push(profile_id, &entries).await {
                Ok(()) => repo.record_successful_push(profile_id, generation, &entries),
                Err(error) => tracing::error!("Failed to push watch progress scrobble: {error:#}"),
            }
        });
        self.track_account_job(job);
    }

    fn track_account_job(&self, job: Option<tokio::task::JoinHandle<()>>) {
        let mut inner = self.inner.lock();
        inner.account_jobs.retain(|j| !j.is_finished());
        inner.account_jobs.extend(job);
    }

    /// Upload partial or completed playback retained on disk while offline.
    pub async fn push_pending_to_cloud(&self, profile_id: i32, account_id: &str) {
        let app = self.core.app();
        match app.account.auth_repository.state.value() {
            crate::account::AuthState::Authenticated { user_id, is_anonymous: false, .. } if user_id == account_id => {}
            _ => return,
        }
        if !app.account.profile_repository.has_loaded_profiles_for(account_id) {
            return;
        }
        self.ensure_loaded();
        let (generation, deletes) = {
            let inner = self.inner.lock();
            let generation = (profile_id == inner.current_profile_id).then_some(inner.profile_generation);
            let deletes: Vec<WatchProgressEntry> =
                inner.pending_deletes.values().filter(|e| !is_server_id(&e.parent_meta_id)).cloned().collect();
            (generation, deletes)
        };
        if generation.is_some() && !deletes.is_empty() {
            if let Err(error) = self.sync_adapter().delete(profile_id, &deletes).await {
                tracing::error!("Failed to push watch progress deletes: {error:#}");
                return;
            }
            self.settle_pending_deletes(profile_id, &deletes);
        }
        let pending: Vec<WatchProgressEntry> = if generation.is_some() {
            let inner = self.inner.lock();
            inner.entries.iter().filter(|(k, _)| inner.dirty_keys.contains(*k)).map(|(_, e)| e.clone()).collect()
        } else {
            let Some(payload) = self.load_stored(profile_id).filter(|p| !p.trim().is_empty()) else { return };
            let stored = WatchProgressCodec::decode_payload(&payload);
            let dirty = stored.dirty_progress_keys;
            stored.entries.into_iter().filter(|e| dirty.contains(&resolved_progress_key(e))).collect()
        };
        let pending: Vec<WatchProgressEntry> =
            pending.into_iter().filter(|e| !is_server_id(&e.parent_meta_id)).collect();
        if pending.is_empty() {
            return;
        }
        if let Err(error) = self.sync_adapter().push(profile_id, &pending).await {
            tracing::error!("Failed to push pending watch progress: {error:#}");
            return;
        }
        match app.account.auth_repository.state.value() {
            crate::account::AuthState::Authenticated { user_id, .. } if user_id == account_id => {}
            _ => return,
        }
        // A profile loaded during the request is retried rather than acknowledged by an older operation.
        if profile_id == self.inner.lock().current_profile_id && generation.is_none() {
            return;
        }
        self.record_successful_push(profile_id, generation, &pending);
    }

    fn push_delete_to_server(&self, entries: Vec<WatchProgressEntry>) {
        let removed_at = now_ms();
        let profile_id = {
            let mut inner = self.inner.lock();
            for entry in &entries {
                inner.pending_deletes.insert(
                    resolved_progress_key(entry),
                    WatchProgressEntry { last_updated_epoch_ms: removed_at, ..entry.clone() },
                );
            }
            inner.current_profile_id
        };
        self.persist();
        let entries: Vec<WatchProgressEntry> =
            entries.into_iter().filter(|e| !is_server_id(&e.parent_meta_id)).collect();
        if entries.is_empty() {
            return;
        }
        let core = self.core.clone();
        let job = launch(async move {
            let app = core.app();
            let repo = &app.watch.watch_progress_repository;
            match repo.sync_adapter().delete(profile_id, &entries).await {
                Ok(()) => repo.settle_pending_deletes(profile_id, &entries),
                Err(error) => tracing::error!("Failed to push watch progress delete: {error:#}"),
            }
        });
        self.track_account_job(job);
    }

    fn settle_pending_deletes(&self, profile_id: i32, entries: &[WatchProgressEntry]) {
        {
            let mut inner = self.inner.lock();
            if profile_id != inner.current_profile_id {
                return;
            }
            for entry in entries {
                inner.pending_deletes.remove(&resolved_progress_key(entry));
            }
        }
        self.persist();
    }

    /// Lets an exit wait, within its own time limit, for uploads in flight and saves not yet on disk.
    pub async fn await_pending_writes(&self) {
        let jobs = std::mem::take(&mut self.inner.lock().account_jobs);
        for job in jobs {
            let _ = job.await;
        }
        loop {
            let done = self.persist_state.lock().pending.is_empty();
            if done {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    }

    fn record_successful_push(&self, profile_id: i32, generation: Option<u64>, entries: &[WatchProgressEntry]) {
        let latest = entries.iter().map(|e| e.last_updated_epoch_ms).max().unwrap_or(0);
        let current_profile_id = self.inner.lock().current_profile_id;
        if profile_id != current_profile_id {
            self.acknowledge_stored_profile_push(profile_id, entries, latest);
            return;
        }
        let changed = {
            let mut inner = self.inner.lock();
            if generation != Some(inner.profile_generation) {
                return;
            }
            let mut changed = false;
            for pushed in entries {
                let key = resolved_progress_key(pushed);
                let not_newer = inner
                    .entries
                    .get(&key)
                    .map(|c| c.last_updated_epoch_ms <= pushed.last_updated_epoch_ms)
                    .unwrap_or(true);
                if not_newer && inner.dirty_keys.remove(&key) {
                    changed = true;
                }
            }
            if latest > inner.last_successful_push_epoch_ms {
                inner.last_successful_push_epoch_ms = latest;
                changed = true;
            }
            changed
        };
        if changed {
            self.persist();
        }
    }

    fn acknowledge_stored_profile_push(&self, profile_id: i32, pushed: &[WatchProgressEntry], latest: i64) {
        let Some(mut stored) = self.read_stored_payload(profile_id) else { return };
        let by_key = newest_by_progress_key(&stored.entries);
        let before = stored.dirty_progress_keys.len();
        for entry in pushed {
            let key = resolved_progress_key(entry);
            if by_key.get(&key).map(|c| c.last_updated_epoch_ms <= entry.last_updated_epoch_ms).unwrap_or(true) {
                stored.dirty_progress_keys.remove(&key);
            }
        }
        if stored.dirty_progress_keys.len() == before && latest <= stored.last_successful_push_epoch_ms {
            return;
        }
        stored.last_successful_push_epoch_ms = stored.last_successful_push_epoch_ms.max(latest);
        self.save_stored(profile_id, &WatchProgressCodec::encode_payload(&stored));
    }

    // ---- projection ----

    fn publish(&self) {
        let mut entries = self.current_entries();
        entries.sort_by(|a, b| b.last_updated_epoch_ms.cmp(&a.last_updated_epoch_ms));
        let snapshot = self.active_progress_provider().map(|p| p.snapshot());
        let (source, loaded_nuvio) = {
            let inner = self.inner.lock();
            (inner.active_source, inner.has_loaded_nuvio_remote_progress)
        };
        self.ui_state.set(project_watch_progress_ui_state(source, entries, snapshot, loaded_nuvio));
    }

    fn current_entries(&self) -> Vec<WatchProgressEntry> {
        let provider_entries = self.active_progress_provider().map(|p| p.snapshot().entries).unwrap_or_default();
        let (source, local) = {
            let inner = self.inner.lock();
            (inner.active_source, inner.entry_list())
        };
        let projected = project_watch_progress_source_entries(&source, &local, &provider_entries);
        if source.provider_id().is_none() {
            projected
        } else {
            self.provider_metadata_overlay.project(source, projected)
        }
    }

    /// Other ids the tracking provider knows the same show by.
    pub fn show_id_siblings(&self) -> HashMap<String, BTreeSet<String>> {
        self.active_progress_provider()
            .map(|p| p.show_id_siblings().into_iter().map(|(k, v)| (k, v.into_iter().collect())).collect())
            .unwrap_or_default()
    }

    pub fn is_dropped_show(&self, content_id: &str) -> bool {
        self.active_progress_provider().map(|p| p.is_hidden_from_progress(content_id)) == Some(true)
    }

    pub fn active_provider_owns_completed_history_projection(&self) -> bool {
        self.active_progress_provider().map(|p| p.owns_completed_history_projection()) == Some(true)
    }

    pub async fn prepare_next_up_progress_entries(&self, entries: Vec<WatchProgressEntry>, content_id: &str) -> Vec<WatchProgressEntry> {
        match self.active_progress_provider() {
            Some(provider) => provider.prepare_next_up_progress_entries(entries, content_id).await,
            None => entries,
        }
    }
}

fn project_watch_progress_ui_state(
    source: WatchProgressSource,
    entries: Vec<WatchProgressEntry>,
    snapshot: Option<crate::tracking::TrackingProgressSnapshot>,
    has_loaded_nuvio_remote_progress: bool,
) -> super::watch_progress_models::WatchProgressUiState {
    super::watch_progress_models::WatchProgressUiState {
        source,
        entries,
        has_loaded_remote_progress: snapshot
            .as_ref()
            .map(|s| s.has_loaded_remote_progress)
            .unwrap_or(has_loaded_nuvio_remote_progress),
        hidden_content_ids: snapshot.map(|s| s.hidden_content_ids.into_iter().collect()).unwrap_or_default(),
    }
}

async fn run_metadata_resolution(
    core: Arc<Core>,
    groups: Vec<(WatchProgressMetadataKey, Vec<WatchProgressEntry>)>,
    profile_id: i32,
    generation: u64,
    source: WatchProgressSource,
    resolution: u64,
) {
    let app = core.app();
    let repo = &app.watch.watch_progress_repository;
    if repo.is_active_metadata_target(profile_id, generation, source) {
        app.content.addon_repository.initialize();
        if let Some(fingerprint) = provider_fingerprint(&app.content.addon_repository.ui_state.value()) {
            repo.inner.lock().metadata_retry.providers_observed_before_fetch(resolution, &fingerprint);
        }
        let semaphore = Arc::new(tokio::sync::Semaphore::new(METADATA_RESOLUTION_CONCURRENCY));
        let mut tasks = tokio::task::JoinSet::new();
        for (key, entries) in groups {
            let semaphore = semaphore.clone();
            let core = core.clone();
            tasks.spawn(async move {
                let _permit = semaphore.acquire_owned().await;
                let app = core.app();
                let mut meta = None;
                for attempt in 1..=METADATA_FETCH_ATTEMPTS {
                    if attempt > 1 {
                        let delay = METADATA_RETRY_BASE_DELAY_MS * (1u64 << (attempt - 2));
                        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                    }
                    meta = app.content.meta_details_repository.fetch(&key.meta_type, &key.meta_id, true).await;
                    if meta.is_some() {
                        break;
                    }
                }
                (key, entries, meta)
            });
        }
        let mut resolved = 0;
        while let Some(joined) = tasks.join_next().await {
            let Ok((key, entries, meta)) = joined else { continue };
            if !repo.is_active_metadata_target(profile_id, generation, source) {
                break;
            }
            let applied = repo.apply_metadata(source, key, &entries, meta);
            if applied == 0 {
                continue;
            }
            resolved += applied;
            repo.publish();
        }
        if source.provider_id().is_none()
            && resolved > 0
            && repo.is_active_metadata_target(profile_id, generation, source)
        {
            repo.persist();
        }
    }
    let current = provider_fingerprint(&app.content.addon_repository.ui_state.value());
    let (should_retry, has_loaded) = {
        let mut inner = repo.inner.lock();
        (inner.metadata_retry.finish_resolution(resolution, current), inner.has_loaded)
    };
    if should_retry
        && has_loaded
        && repo.active_progress_provider().map(|p| p.provides_complete_metadata()) != Some(true)
    {
        repo.inner.lock().enrichment_attempts.clear();
        repo.resolve_remote_metadata();
    } else {
        repo.schedule_incomplete_metadata_retry(profile_id, generation);
    }
}

/// Kotlin `WatchProgressRulesTest`.
#[cfg(test)]
mod rules_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cloud_items_get_the_provider_poster_and_up_next_takes_the_episode_id() {
        let cloud = WatchProgressEntry {
            content_type: "cloud".into(),
            parent_meta_id: "torbox:Torrent:29773238".into(),
            ..entry("torbox:Torrent:29773238:8", None, 1)
        };
        let item = cloud.to_continue_watching_item();
        assert_eq!(item.poster.as_deref(), Some(crate::library::TorboxCloudLibraryPosterUrl));
        assert_eq!(item.image_url.as_deref(), Some(crate::library::TorboxCloudLibraryPosterUrl));

        let next: crate::content::MetaVideo =
            serde_json::from_value(json!({"id": "kitsu:244:2", "title": "Episode 2", "season": 1, "episode": 2})).expect("video");
        assert_eq!(entry("kitsu:244:1", Some((1, 1)), 1).to_up_next_continue_watching_item(&next).video_id, "kitsu:244:2");
    }

    #[test]
    fn episode_release_dates_keep_only_full_calendar_days() {
        let parse = crate::watch::release_date::parse_episode_release_local_date;
        for raw in ["2026-05-23T12:00:00Z", " 2026-05-23 "] {
            assert_eq!(parse(Some(raw)).as_deref(), Some("2026-05-23"), "{raw}");
        }
        for raw in [Some("2026-5-23"), Some("2026-5-9"), Some("2026-05"), Some("invalid"), None] {
            assert_eq!(parse(raw), None, "{raw:?}");
        }
    }

    fn entry(video_id: &str, numbers: Option<(i32, i32)>, updated: i64) -> WatchProgressEntry {
        let kind = if numbers.is_some() { "series" } else { "movie" };
        serde_json::from_value(json!({
            "contentType": kind, "parentMetaId": video_id.split(':').next(), "parentMetaType": kind,
            "videoId": video_id, "title": "Title",
            "seasonNumber": numbers.map(|n| n.0), "episodeNumber": numbers.map(|n| n.1),
            "lastPositionMs": 120_000, "durationMs": 1_000_000, "lastUpdatedEpochMs": updated,
        }))
        .expect("entry")
    }
    fn ids(entries: &[WatchProgressEntry]) -> Vec<&str> { entries.iter().map(|e| e.video_id.as_str()).collect() }

    #[test]
    fn codec_orders_entries_and_drops_orphan_dirty_keys() {
        let payload = WatchProgressCodec::encode_entries(&[entry("movie-1", None, 100), entry("movie-2", None, 200)]);
        assert_eq!(ids(&WatchProgressCodec::decode_entries(&payload)), ["movie-2", "movie-1"]);

        let keyed = WatchProgressEntry { progress_key: Some("opaque-key".into()), ..entry("show:1:2", None, 1) };
        let payload = WatchProgressCodec::encode_payload(&StoredWatchProgressPayload {
            entries: vec![keyed],
            dirty_progress_keys: BTreeSet::from(["opaque-key".to_string(), "missing-key".to_string()]),
            ..Default::default()
        });
        assert_eq!(WatchProgressCodec::decode_payload(&payload).dirty_progress_keys, BTreeSet::from(["opaque-key".to_string()]));
        assert!(WatchProgressCodec::decode_entries("{not json").is_empty());

        let by_percent = WatchProgressEntry { last_position_ms: 0, duration_ms: 0, progress_percent: Some(100.0), ..entry("movie-complete", None, 1) };
        let decoded = WatchProgressCodec::decode_entries(&WatchProgressCodec::encode_entries(&[by_percent]));
        assert_eq!(decoded.len(), 1);
        assert!(decoded[0].is_completed);
    }

    #[test]
    fn store_and_completion_thresholds() {
        assert!(!should_store_watch_progress(999, 600_000));
        assert!(should_store_watch_progress(1_000, 600_000));
        assert!(should_store_watch_progress(1_000, 0));
        for duration in [8_000_i64, 30_000, 120_999] {
            for position in [1_000, duration * 9 / 10, duration] {
                assert!(!should_store_watch_progress(position, duration));
                assert!(!is_watch_progress_complete(position, duration, false));
                assert!(!is_watch_progress_complete(position, duration, true));
            }
        }
        assert!(should_store_watch_progress(1_000, 121_000));
        assert!(!is_watch_progress_complete(108_899, 121_000, false));
        assert!(is_watch_progress_complete(108_900, 121_000, false));
        assert!(is_watch_progress_complete(900_000, 1_000_000, false));
        assert!(!is_watch_progress_complete(899_999, 1_000_000, false));
        assert!(is_watch_progress_complete(1, 0, true));
    }

    #[test]
    fn continue_watching_is_sorted_capped_and_one_per_series() {
        let many: Vec<_> = (1..=25).map(|i| entry(&format!("video-{i}"), None, i)).collect();
        let result = continue_watching_entries(&many, CONTINUE_WATCHING_LIMIT);
        assert_eq!(result.len(), 20);
        assert_eq!(result[0].video_id, "video-25");
        assert_eq!(result[19].video_id, "video-6");

        let series = [entry("show:1:1", Some((1, 1)), 10), entry("show:1:2", Some((1, 2)), 20), entry("movie-1", None, 15)];
        assert_eq!(ids(&continue_watching_entries(&series, 20)), ["show:1:2", "movie-1"]);

        let behind = [
            entry("show:2:4", Some((2, 4)), 10),
            WatchProgressEntry { is_completed: true, ..entry("show:2:2", Some((2, 2)), 20) },
        ];
        assert_eq!(ids(&continue_watching_entries(&behind, 20)), ["show:2:4"]);

        let by_percent = WatchProgressEntry { last_position_ms: 0, duration_ms: 0, progress_percent: Some(100.0), ..entry("movie-complete", None, 20) };
        let part = WatchProgressEntry { progress_percent: Some(12.0), ..entry("movie-progress", None, 10) };
        assert_eq!(ids(&continue_watching_entries(&[by_percent, part], 20)), ["movie-progress"]);
    }

    #[test]
    fn continue_watching_keeps_every_movie_and_never_crosses_shared_video_ids() {
        let movies = [entry("movie-a", None, 10), entry("movie-b", None, 20)];
        assert_eq!(continue_watching_entries(&movies, 20).len(), 2);

        let row = |parent: &str, video_id: &str, number: i32, updated: i64, completed: bool| WatchProgressEntry {
            parent_meta_id: parent.to_string(),
            video_id: video_id.to_string(),
            progress_key: Some(format!("{parent}_s1e{number}")),
            is_completed: completed,
            ..entry(video_id, Some((1, number)), updated)
        };
        let rows = [
            row("completed-show", "shared-video", 1, 10, false),
            row("active-show", "shared-video", 1, 30, false),
            row("completed-show", "completed-show:1:2", 2, 20, true),
        ];
        let result = continue_watching_entries(&rows, 20);
        assert_eq!(result.iter().map(resolved_progress_key).collect::<Vec<_>>(), ["active-show_s1e1"]);
    }

    #[test]
    fn history_cascade_and_playback_ids() {
        let done = WatchProgressEntry { is_completed: true, ..entry("movie-complete", None, 1) };
        assert!(!should_cascade_completed_progress_to_watched_history(&done, true));
        assert!(should_cascade_completed_progress_to_watched_history(&done, false));
        assert!(!should_cascade_completed_progress_to_watched_history(&entry("movie-complete", None, 1), false));

        use super::super::watch_progress_models::build_playback_video_id;
        assert_eq!(build_playback_video_id("show", Some(1), Some(2), Some("fallback")), "show:1:2");
        assert_eq!(build_playback_video_id("movie", None, None, Some("fallback")), "fallback");
        assert_eq!(build_playback_video_id("movie", None, None, None), "movie");
    }
}

/// Kotlin `WatchProgressIdentityTest`.
#[cfg(test)]
mod identity_tests {
    use super::*;
    use serde_json::json;

    fn entry(parent: &str, video_id: &str, key: Option<&str>, updated: i64, position: i64) -> WatchProgressEntry {
        serde_json::from_value(json!({
            "contentType": "series", "parentMetaId": parent, "parentMetaType": "series", "videoId": video_id,
            "title": "Show", "seasonNumber": 1, "episodeNumber": 2,
            "lastPositionMs": position, "durationMs": 1_000, "lastUpdatedEpochMs": updated, "progressKey": key,
        }))
        .expect("entry")
    }
    fn keyed(key: &str, updated: i64, position: i64) -> WatchProgressEntry { entry("show", "show:1:2", Some(key), updated, position) }
    fn record(content_id: &str, key: &str, video_id: &str, last_watched: i64, position: i64) -> ProgressSyncRecord {
        ProgressSyncRecord {
            content_id: content_id.into(), content_type: "series".into(), video_id: video_id.into(),
            season: Some(1), episode: Some(2), position, duration: 1_000, last_watched, progress_key: key.into(),
        }
    }
    fn event(operation: &str, last_watched: i64, position: i64) -> ProgressDeltaEvent {
        ProgressDeltaEvent {
            event_id: 1, operation: operation.into(), progress_key: "opaque".into(), content_id: "show".into(),
            content_type: "series".into(), video_id: "show:1:2".into(), season: Some(1), episode: Some(2),
            position, duration: 1_000, last_watched,
        }
    }
    fn inner(current: WatchProgressEntry, dirty: bool) -> Inner {
        let mut inner = Inner::default();
        inner.upsert_entry(&current);
        if dirty { inner.dirty_keys.insert("opaque".into()); }
        inner
    }
    fn merge(server: &[ProgressSyncRecord], local: &[WatchProgressEntry], dirty: &[&str]) -> BTreeMap<String, WatchProgressEntry> {
        merge_watch_progress_entries_preserving_unsynced(server, local, &dirty.iter().map(|k| k.to_string()).collect())
    }

    #[test]
    fn provider_change_during_metadata_batch_schedules_one_follow_up() {
        let mut c = MetadataRetryCoordinator::default();
        assert!(c.request_for_providers("provider-a"));
        let first = c.begin_resolution(Some("provider-a".into()));
        assert!(!c.request_for_providers("provider-b"));
        assert!(c.finish_resolution(first, Some("provider-b".into())));
        assert!(!c.request_for_providers("provider-b"));
        let follow_up = c.begin_resolution(Some("provider-b".into()));
        assert!(!c.finish_resolution(follow_up, Some("provider-b".into())));
    }

    #[test]
    fn provider_observed_before_fetch_and_replaced_batches_schedule_nothing() {
        let mut c = MetadataRetryCoordinator::default();
        let resolution = c.begin_resolution(None);
        assert!(!c.request_for_providers("provider-a"));
        c.providers_observed_before_fetch(resolution, "provider-a");
        assert!(!c.finish_resolution(resolution, Some("provider-a".into())));
        assert!(!c.request_for_providers("provider-a"));

        let mut c = MetadataRetryCoordinator::default();
        let replaced = c.begin_resolution(Some("provider-a".into()));
        let active = c.begin_resolution(Some("provider-b".into()));
        assert!(!c.finish_resolution(replaced, Some("provider-c".into())));
        assert!(!c.finish_resolution(active, Some("provider-b".into())));
    }

    #[test]
    fn codec_keeps_opaque_keys_and_derives_legacy_ones() {
        let legacy = r#"{"entries":[{"contentType":"series","parentMetaId":"show","parentMetaType":"series","videoId":"show:1:2",
            "title":"Show","seasonNumber":1,"episodeNumber":2,"lastPositionMs":2820000,"durationMs":3000000,"lastUpdatedEpochMs":100}]}"#;
        let decoded = WatchProgressCodec::decode_entries(legacy);
        assert_eq!(decoded[0].progress_key.as_deref(), Some("show_s1e2"));
        assert_eq!(decoded[0].last_position_ms, 2_820_000);
        assert!(decoded[0].is_completed);

        let custom = "  Remote/KEY:S1E2  ";
        let decoded = WatchProgressCodec::decode_entries(&WatchProgressCodec::encode_entries(&[keyed(custom, 10, 100)]));
        assert_eq!(decoded[0].progress_key.as_deref(), Some(custom));
        assert_eq!(resolved_progress_key(&decoded[0]), custom);

        let delete = ProgressDeltaEvent { operation: "delete".into(), progress_key: "  Remote/Delete-Key  ".into(), ..Default::default() };
        assert_eq!(delta_resolved_progress_key(&delete), "  Remote/Delete-Key  ");

        let older = entry("show-a", "shared-video", Some("opaque-a"), 10, 100);
        let newer = entry("show-a", "shared-video", Some("opaque-a"), 20, 200);
        let other = entry("show-b", "shared-video", Some("opaque-b"), 15, 100);
        let decoded = WatchProgressCodec::decode_entries(&WatchProgressCodec::encode_entries(&[older, other, newer]));
        assert_eq!(decoded.len(), 2);
        assert_eq!(newest_by_progress_key(&decoded)["opaque-a"].last_position_ms, 200);
        assert!(newest_by_progress_key(&decoded).contains_key("opaque-b"));
    }

    #[test]
    fn same_key_completion_tie_is_independent_of_input_order() {
        let incomplete = keyed("opaque", 100, 900);
        let completed = WatchProgressEntry { is_completed: true, ..incomplete.clone() };
        let forward = newest_by_progress_key(&[incomplete.clone(), completed.clone()])["opaque"].clone();
        let reversed = newest_by_progress_key(&[completed, incomplete])["opaque"].clone();
        assert!(forward.is_completed);
        assert_eq!(forward, reversed);
    }

    #[test]
    fn enrichment_keeps_existing_artwork_and_placeholder_titles_still_ask() {
        let current = WatchProgressEntry {
            title: "Existing title".into(), logo: Some("existing-logo".into()), poster: Some("existing-poster".into()),
            background: None, ..entry("show", "show:1:2", None, 10, 100)
        };
        let meta: crate::content::MetaDetails = serde_json::from_value(json!({
            "id": "show", "type": "series", "name": "", "poster": "", "background": "new-background",
        }))
        .expect("meta");
        let enriched = enrich_watch_progress_entry(&current, &meta);
        assert_eq!(enriched.title, "Existing title");
        assert_eq!(enriched.logo.as_deref(), Some("existing-logo"));
        assert_eq!(enriched.poster.as_deref(), Some("existing-poster"));
        assert_eq!(enriched.background.as_deref(), Some("new-background"));

        let placeholder = WatchProgressEntry { title: "show".into(), poster: Some("poster".into()), background: Some("background".into()), ..current };
        assert!(needs_remote_metadata_enrichment(&placeholder));
        assert!(!needs_remote_metadata_enrichment(&WatchProgressEntry { title: "Resolved Show".into(), ..placeholder }));
    }

    #[test]
    fn video_lookup_rejects_ambiguous_aliases_and_resolves_them_with_context() {
        let state = crate::watch::WatchProgressUiState {
            entries: vec![entry("show-a", "shared-video", Some("opaque-a"), 10, 100), entry("show-b", "shared-video", Some("opaque-b"), 20, 100)],
            ..Default::default()
        };
        assert!(!state.by_video_id().contains_key("shared-video"));
        let found = state.progress_for_video("shared-video", Some("show-a"), None, None).expect("context");
        assert_eq!(resolved_progress_key(&found), "opaque-a");
        assert_eq!(state.by_progress_key().len(), 2);

        let one = WatchProgressEntry { episode_number: Some(1), ..entry("show", "shared-video", Some("episode-one"), 10, 100) };
        let two = WatchProgressEntry { episode_number: Some(2), progress_key: Some("episode-two".into()), last_updated_epoch_ms: 20, ..one.clone() };
        let state = crate::watch::WatchProgressUiState { entries: vec![one, two], ..Default::default() };
        assert_eq!(state.progress_for_video("shared-video", Some("show"), None, None), None);
        assert_eq!(state.progress_for_video("shared-video", Some("show"), Some(1), None), None);
        let found = state.progress_for_video("shared-video", Some("show"), Some(1), Some(2)).expect("episode");
        assert_eq!(resolved_progress_key(&found), "episode-two");
    }

    #[test]
    fn optimistic_update_reuses_the_exact_key_before_a_fresher_alias() {
        let exact = entry("show", "provider-video-a", Some("remote-exact-key"), 10, 100);
        let other = entry("show", "provider-video-b", Some("remote-other-key"), 20, 100);
        let candidate = WatchProgressEntry { progress_key: None, last_updated_epoch_ms: 30, ..exact.clone() };
        let resolved = resolve_identity_for_upsert(&[other, exact], &candidate);
        assert_eq!(resolved.progress_key.as_deref(), Some("remote-exact-key"));
    }

    #[test]
    fn snapshot_merge_follows_keys_and_unsynced_rows() {
        let merged = merge(&[record("show-a", "opaque-a", "shared-video", 10, 100), record("show-b", "opaque-b", "shared-video", 20, 100)], &[], &[]);
        assert_eq!(merged.len(), 2);
        assert!(merged.values().all(|e| e.video_id == "shared-video"));

        let older = record("show", "opaque", "older-video", 10, 100);
        let newer = record("show", "opaque", "newer-video", 20, 200);
        let forward = merge(&[older.clone(), newer.clone()], &[], &[])["opaque"].clone();
        let reversed = merge(&[newer, older], &[], &[])["opaque"].clone();
        assert_eq!(forward.video_id, "newer-video");
        assert_eq!(forward, reversed);

        let tied = merge(&[record("show", "opaque", "shared-video", 100, 100)], &[keyed("opaque", 100, 200)], &["opaque"]);
        assert_eq!(tied["opaque"].last_position_ms, 200);

        assert!(merge(&[], &[keyed("opaque", 10, 100)], &[]).is_empty());

        let migrated = merge(&[record("show", "server/opaque", "shared-video", 10, 100)], &[keyed("show_s1e2", 20, 100)], &["show_s1e2"]);
        assert_eq!(migrated.keys().collect::<Vec<_>>(), ["server/opaque"]);
        assert_eq!(migrated["server/opaque"].last_updated_epoch_ms, 20);
    }

    #[test]
    fn delta_events_respect_local_changes() {
        let mut state = inner(keyed("opaque", 100, 100), false);
        assert!(apply_delta_events(&mut state, &[event("upsert", 100, 200)]));
        assert_eq!(state.entries["opaque"].last_position_ms, 200);

        let mut state = inner(keyed("opaque", 300, 100), true);
        apply_delta_events(&mut state, &[event("delete", 0, 0)]);
        assert!(state.entries.contains_key("opaque"));

        let mut state = inner(keyed("opaque", 100, 100), false);
        assert!(apply_delta_events(&mut state, &[event("delete", 0, 0)]));
        assert!(state.entries.is_empty());

        // A newer server change may rewind a clean entry.
        let mut state = inner(keyed("opaque", 200, 800), false);
        assert!(apply_delta_events(&mut state, &[event("upsert", 100, 100)]));
        assert_eq!(state.entries["opaque"].last_position_ms, 100);
    }
}

#[cfg(test)]
mod remote_write_dedup_tests {
    //! RemoteProgressWriteDeduplicatorTest.kt
    use super::{Inner, WatchProgressEntry};

    fn entry(position_ms: i64, updated_at: i64) -> WatchProgressEntry {
        serde_json::from_value(serde_json::json!({
            "contentType": "series", "parentMetaId": "tt123", "parentMetaType": "series", "videoId": "tt123:1:1",
            "title": "Episode", "seasonNumber": 1, "episodeNumber": 1, "lastPositionMs": position_ms,
            "durationMs": 60_000, "lastUpdatedEpochMs": updated_at,
        }))
        .expect("entry")
    }

    #[test]
    fn identical_progress_is_suppressed_inside_the_window() {
        let mut inner = Inner::default();
        assert!(inner.should_send(1, &entry(30_000, 1_000), 1_000));
        assert!(!inner.should_send(1, &entry(30_000, 1_100), 1_100));
    }

    #[test]
    fn changed_progress_is_sent_inside_the_window() {
        let mut inner = Inner::default();
        assert!(inner.should_send(1, &entry(30_000, 1_000), 1_000));
        assert!(inner.should_send(1, &entry(31_000, 1_100), 1_100));
    }

    #[test]
    fn identical_progress_is_sent_after_the_window() {
        let mut inner = Inner::default();
        assert!(inner.should_send(1, &entry(30_000, 1_000), 1_000));
        assert!(inner.should_send(1, &entry(30_000, 6_000), 6_000));
    }
}

/// Kotlin `WatchProgressIdentityTest`: hidden content shows in the UI state.
#[cfg(test)]
mod hidden_content_tests {
    use super::*;
    use crate::tracking::TrackingProgressSnapshot;

    #[test]
    fn provider_hidden_content_changes_the_ui_state_without_changing_entries() {
        let entry: WatchProgressEntry = serde_json::from_value(serde_json::json!({
            "contentType": "series", "parentMetaId": "show", "parentMetaType": "series", "videoId": "show:1:2",
            "title": "Show", "seasonNumber": 1, "episodeNumber": 2, "lastPositionMs": 100, "durationMs": 1000,
            "lastUpdatedEpochMs": 10, "progressKey": "show-episode",
        }))
        .expect("entry");
        let state = |snapshot| {
            project_watch_progress_ui_state(WatchProgressSource::Simkl, vec![entry.clone()], Some(snapshot), false)
        };
        let visible = state(TrackingProgressSnapshot::default());
        let hidden = state(TrackingProgressSnapshot {
            hidden_content_ids: ["show".to_string()].into_iter().collect(),
            ..Default::default()
        });
        assert_eq!(visible.entries, hidden.entries);
        assert_ne!(visible, hidden);
    }
}
