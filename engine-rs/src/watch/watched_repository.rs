//! Port of watched/WatchedRepository.kt, WatchedItemsStore.kt, WatchedStorage(.desktop).kt (interfaces).
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use crate::content::{MetaDetails, MetaVideo};
use crate::core::{Core, StateFlow};
use crate::tracking::WatchProgressSource;
use super::watched_models::{WatchedItem, WatchedUiState};

/// Kotlin `object WatchedRepository`.
pub struct WatchedRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<WatchedUiState>,
    pub fully_watched_series_keys: StateFlow<BTreeSet<String>>,
}

impl WatchedRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(WatchedUiState::default()), fully_watched_series_keys: StateFlow::new(BTreeSet::new()) }
    }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self, profile_id: i32) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn activate_source(&self, source: WatchProgressSource) -> WatchProgressSource { todo!() }
    pub async fn force_snapshot_refresh_from_server(&self, profile_id: i32) { todo!() }
    pub async fn refresh_for_source(&self, source: WatchProgressSource, profile_id: i32, force: bool) -> bool { todo!() }
    pub fn toggle_watched(&self, item: WatchedItem) { todo!() }
    pub fn mark_watched(&self, item: WatchedItem) { todo!() }
    /// Kotlin overload `markWatched(items: Collection<WatchedItem>)`.
    pub fn mark_watched_all(&self, items: Vec<WatchedItem>) { todo!() }
    pub fn mark_watched_from_playback_completion(&self, item: WatchedItem, sync_remote: bool) { todo!() }
    pub fn mark_watched_locally(&self, items: Vec<WatchedItem>) { todo!() }
    pub fn unmark_watched_locally(&self, items: Vec<WatchedItem>) { todo!() }
    pub fn unmark_watched(&self, item: WatchedItem) { todo!() }
    /// Kotlin overload `unmarkWatched(items: Collection<WatchedItem>)`.
    pub fn unmark_watched_all(&self, items: Vec<WatchedItem>) { todo!() }
    pub fn is_watched(&self, id: &str, r#type: &str, season: Option<i32>, episode: Option<i32>) -> bool { todo!() }
    pub fn is_fully_watched_series(&self, id: &str, r#type: &str) -> bool { todo!() }
    pub fn reconcile_series_watched_state(&self, meta: &MetaDetails, today_iso_date: &str, is_episode_completed: &(dyn Fn(&MetaVideo) -> bool + Send + Sync)) { todo!() }
    /// `is_episode_watched` None = Kotlin default (WatchingState.isEpisodeWatched on current keys).
    pub fn reconcile_fully_watched_series_state(&self, meta: &MetaDetails, today_iso_date: &str, is_episode_watched: Option<&(dyn Fn(&MetaVideo) -> bool + Send + Sync)>, is_episode_completed: &(dyn Fn(&MetaVideo) -> bool + Send + Sync)) -> bool { todo!() }
    pub fn update_fully_watched_series(&self, id: &str, r#type: &str, is_fully_watched: bool) { todo!() }
    pub fn update_fully_watched_series_states(&self, states: HashMap<String, bool>) { todo!() }
    pub fn set_expanded_fully_watched_series_keys(&self, keys: BTreeSet<String>) { todo!() }
    pub fn current_expanded_sibling_keys(&self) -> BTreeSet<String> { todo!() }
    pub fn base_fully_watched_series_keys(&self) -> BTreeSet<String> { todo!() }
    pub async fn push_pending_to_cloud(&self, profile_id: i32, account_id: &str) { todo!() }
}
