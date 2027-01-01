//! SimklAnimeWatchedFallback.kt: a watched check for anime franchise-parent content IDs.
use std::collections::HashSet;
use std::sync::Arc;

use parking_lot::Mutex;

use crate::core::Core;

use super::simkl_projections::is_watched_by_anime_video_id;

/// Kotlin `object SimklAnimeWatchedFallback`; `app.tracking.simkl_anime_watched_fallback`.
pub struct SimklAnimeWatchedFallback {
    core: Arc<Core>,
    /// Unmarked video ids, hidden until the next sync state arrives.
    optimistically_removed: Mutex<HashSet<String>>,
}
impl SimklAnimeWatchedFallback {
    pub fn new(core: Arc<Core>) -> Self { Self { core, optimistically_removed: Mutex::new(HashSet::new()) } }

    pub fn is_watched(&self, video_id: &str, episode: i32) -> bool {
        if self.core.app().watch.watched_repository.active_source() != crate::tracking::WatchProgressSource::Simkl {
            return false;
        }
        if self.optimistically_removed.lock().contains(video_id) {
            return false;
        }
        self.core
            .app()
            .tracking
            .simkl_sync_repository
            .state
            .with(|s| is_watched_by_anime_video_id(&s.snapshot, video_id, episode))
    }

    pub fn mark_optimistically_removed(&self, video_id: &str) {
        self.optimistically_removed.lock().insert(video_id.to_string());
    }

    pub fn clear_optimistic_removals(&self) {
        self.optimistically_removed.lock().clear();
    }
}
