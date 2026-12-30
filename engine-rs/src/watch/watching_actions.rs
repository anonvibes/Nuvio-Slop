//! Port of watching/application/{WatchingActions,WatchingState}.kt (interfaces).
use std::collections::BTreeSet;
use std::sync::Arc;

use crate::content::{MetaDetails, MetaVideo};
use crate::core::Core;
use super::watch_progress_models::{ContinueWatchingItem, WatchProgressEntry};

/// Kotlin `object WatchingActions`.
pub struct WatchingActions { #[allow(dead_code)] core: Arc<Core> }
impl WatchingActions {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub async fn toggle_poster_watched(&self, preview: &crate::home::MetaPreview) { todo!() }
    pub fn toggle_episode_watched(&self, meta: &MetaDetails, episode: &MetaVideo, is_currently_watched: bool) { todo!() }
    pub fn toggle_previous_episodes_watched(&self, meta: &MetaDetails, episodes: &[MetaVideo], are_currently_watched: bool) { todo!() }
    pub fn toggle_season_watched(&self, meta: &MetaDetails, episodes: &[MetaVideo], are_currently_watched: bool) { todo!() }
    /// `today_iso_date` None = Kotlin default CurrentDateProvider.todayIsoDate().
    pub fn reconcile_series_watched_state(&self, meta: &MetaDetails, today_iso_date: Option<&str>) { todo!() }
    pub fn on_progress_entry_updated(&self, entry: &WatchProgressEntry, sync_remote: bool) { todo!() }
    pub fn mark_continue_watching_watched(&self, item: &ContinueWatchingItem) { todo!() }
}

/// Kotlin `object WatchingState` (stateless).
pub struct WatchingState;
impl WatchingState {
    pub fn is_episode_watched(watched_keys: &BTreeSet<String>, meta_type: &str, meta_id: &str, episode: &MetaVideo) -> bool { todo!() }
}
