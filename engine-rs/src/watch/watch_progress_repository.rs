//! Port of watchprogress/WatchProgressRepository.kt + Rules/Identity/Metadata/SourceProjection (interfaces).
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::{Core, StateFlow};
use crate::tracking::WatchProgressSource;
use super::sync::{ProgressDeltaEvent, ProgressSyncRecord};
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
    pub fn decode_entries(payload: &str) -> Vec<WatchProgressEntry> { todo!() }
    pub fn decode_payload(payload: &str) -> StoredWatchProgressPayload { todo!() }
    pub fn encode_entries(entries: &[WatchProgressEntry]) -> String { todo!() }
    pub fn encode_payload(payload: &StoredWatchProgressPayload) -> String { todo!() }
}

// WatchProgressRules.kt
pub fn should_store_watch_progress(position_ms: i64, duration_ms: i64) -> bool { todo!() }
pub fn is_watch_progress_complete(position_ms: i64, duration_ms: i64, is_ended: bool) -> bool { todo!() }
pub fn resume_entry_for_series(entries: &[WatchProgressEntry], meta_id: &str) -> Option<WatchProgressEntry> { todo!() }
pub fn continue_watching_entries(entries: &[WatchProgressEntry], limit: usize) -> Vec<WatchProgressEntry> { todo!() }
pub fn should_treat_as_in_progress_for_continue_watching(entry: &WatchProgressEntry) -> bool { todo!() }
pub fn should_use_as_completed_seed_for_continue_watching(entry: &WatchProgressEntry) -> bool { todo!() }
pub fn is_series_type_for_continue_watching(r#type: Option<&str>) -> bool { todo!() }
pub fn is_malformed_next_up_seed_content_id(content_id: Option<&str>) -> bool { todo!() }

// WatchProgressIdentity.kt
pub fn build_watch_progress_key(content_id: &str, video_id: &str, season: Option<i32>, episode: Option<i32>) -> String { todo!() }
pub fn resolved_progress_key(entry: &WatchProgressEntry) -> String { todo!() }
pub fn with_resolved_progress_key(entry: &WatchProgressEntry) -> WatchProgressEntry { todo!() }
pub fn record_resolved_progress_key(record: &ProgressSyncRecord) -> String { todo!() }
pub fn delta_resolved_progress_key(event: &ProgressDeltaEvent) -> String { todo!() }
pub fn watch_progress_entry_freshness_cmp(a: &WatchProgressEntry, b: &WatchProgressEntry) -> std::cmp::Ordering { todo!() }
pub fn newest_by_progress_key(entries: &[WatchProgressEntry]) -> HashMap<String, WatchProgressEntry> { todo!() }
pub fn resolve_progress_for_video(entries: &[WatchProgressEntry], video_id: &str, parent_meta_id: Option<&str>, season_number: Option<i32>, episode_number: Option<i32>) -> Option<WatchProgressEntry> { todo!() }

// WatchProgressSourceProjection.kt
pub fn project_watch_progress_source_entries(source: &WatchProgressSource, nuvio_entries: &[WatchProgressEntry], provider_entries: &[WatchProgressEntry]) -> Vec<WatchProgressEntry> { todo!() }

/// Kotlin `object WatchProgressRepository`.
pub struct WatchProgressRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<super::watch_progress_models::WatchProgressUiState>,
    pub active_source_state: StateFlow<WatchProgressSource>,
}

impl WatchProgressRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(Default::default()), active_source_state: StateFlow::new(WatchProgressSource::default()) }
    }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self, profile_id: i32) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub async fn force_snapshot_refresh_from_server(&self, profile_id: i32) { todo!() }
    pub async fn clear_local_and_force_snapshot_refresh_from_server(&self, profile_id: i32) { todo!() }
    pub fn activate_source(&self, source: WatchProgressSource) { todo!() }
    pub async fn refresh_for_source(&self, source: WatchProgressSource, profile_id: i32, force: bool) -> bool { todo!() }
    pub fn upsert_playback_progress(&self, session: &super::WatchProgressPlaybackSession, snapshot: &crate::player_runtime::PlayerPlaybackSnapshot, sync_remote: bool) { todo!() }
    pub fn flush_playback_progress(&self, session: &super::WatchProgressPlaybackSession, snapshot: &crate::player_runtime::PlayerPlaybackSnapshot, sync_remote: bool) { todo!() }
    pub fn apply_external_progress(&self, entries: Vec<WatchProgressEntry>) { todo!() }
    pub fn clear_progress(&self, video_ids: &[String], parent_meta_id: Option<&str>) { todo!() }
    pub fn remove_progress(&self, content_id: &str, season_number: Option<i32>, episode_number: Option<i32>) { todo!() }
    pub fn progress_for_video(&self, video_id: &str, parent_meta_id: Option<&str>, season_number: Option<i32>, episode_number: Option<i32>) -> Option<WatchProgressEntry> { todo!() }
    pub fn resume_entry_for_series(&self, meta_id: &str) -> Option<WatchProgressEntry> { todo!() }
    pub fn continue_watching(&self) -> Vec<WatchProgressEntry> { todo!() }
    pub fn refresh_episode_progress(&self, content_id: &str, force_refresh: bool) { todo!() }
    pub async fn push_pending_to_cloud(&self, profile_id: i32, account_id: &str) { todo!() }
    pub async fn await_pending_writes(&self) { todo!() }
    pub fn show_id_siblings(&self) -> HashMap<String, BTreeSet<String>> { todo!() }
    pub fn is_dropped_show(&self, content_id: &str) -> bool { todo!() }
    pub fn active_provider_owns_completed_history_projection(&self) -> bool { todo!() }
    pub async fn prepare_next_up_progress_entries(&self, entries: Vec<WatchProgressEntry>, content_id: &str) -> Vec<WatchProgressEntry> { todo!() }
}
