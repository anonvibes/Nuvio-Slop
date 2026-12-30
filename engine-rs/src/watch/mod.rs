//! Area `watch`. See engine-rs/PORTING.md before adding code here.
//! Kotlin packages: features/watched, features/watching/{application,domain,sync}, features/watchprogress,
//! and desktop-bridge WatchedBridge / OfflinePlaybackSync / PlaybackResumePrompt.
#![allow(unused_variables, dead_code)]

use std::sync::Arc;

use crate::app::App;
use crate::bridge::Bridge;
use crate::core::Core;

pub mod bridge;
pub mod continue_watching;
pub mod stored_watched_payload;
pub mod sync;
pub mod watch_progress_models;
pub mod watch_progress_repository;
pub mod watch_progress_source_coordinator;
pub mod watched_models;
pub mod watched_repository;
pub mod watching_actions;
pub mod watching_domain;
pub mod release_date;

// Flat re-exports under the Kotlin names (crate::watch::TypeName).
pub use bridge::*;
pub use continue_watching::*;
pub use stored_watched_payload::*;
pub use sync::*;
pub use watch_progress_models::*;
pub use watch_progress_repository::*;
pub use watch_progress_source_coordinator::*;
pub use watched_models::{
    has_watched_all_main_season_episodes as meta_has_watched_all_main_season_episodes,
    released_main_season_episodes as meta_released_main_season_episodes, episode_playback_id,
    normalize_watched_marked_at_epoch_ms, previous_released_episodes_before, released_episodes_for_season,
    released_playable_episodes, to_episode_watched_item, to_series_watched_item, to_watched_item, watched_item_key,
    watched_item_keys, watched_item_type_aliases, WatchedItem, WatchedUiState,
};
pub use watched_repository::*;
pub use watching_actions::*;
pub use watching_domain::*;
// Kotlin watchprogress.buildPlaybackVideoId (String id); the domain one is watching_domain::build_playback_video_id.
pub use watch_progress_models::build_playback_video_id;

/// Kotlin objects of this area, as `app.watch.<object_name>`.
pub struct Service {
    core: Arc<Core>,
    pub watch_progress_repository: WatchProgressRepository,
    pub watched_repository: WatchedRepository,
    pub continue_watching_preferences_repository: ContinueWatchingPreferencesRepository,
    pub resume_prompt_repository: ResumePromptRepository,
    pub continue_watching_enrichment_cache: ContinueWatchingEnrichmentCache,
    pub watch_progress_source_coordinator: WatchProgressSourceCoordinator,
    pub watching_actions: WatchingActions,
    pub supabase_progress_sync_adapter: Arc<SupabaseProgressSyncAdapter>,
    pub supabase_watched_sync_adapter: Arc<SupabaseWatchedSyncAdapter>,
    pub watched_bridge: WatchedBridge,
    pub playback_resume_prompt: PlaybackResumePrompt,
}

impl Service {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            watch_progress_repository: WatchProgressRepository::new(core.clone()),
            watched_repository: WatchedRepository::new(core.clone()),
            continue_watching_preferences_repository: ContinueWatchingPreferencesRepository::new(core.clone()),
            resume_prompt_repository: ResumePromptRepository::new(core.clone()),
            continue_watching_enrichment_cache: ContinueWatchingEnrichmentCache::new(core.clone()),
            watch_progress_source_coordinator: WatchProgressSourceCoordinator::new(core.clone()),
            watching_actions: WatchingActions::new(core.clone()),
            supabase_progress_sync_adapter: Arc::new(SupabaseProgressSyncAdapter::new(core.clone())),
            supabase_watched_sync_adapter: Arc::new(SupabaseWatchedSyncAdapter::new(core.clone())),
            watched_bridge: WatchedBridge::new(core.clone()),
            playback_resume_prompt: PlaybackResumePrompt::default(),
            core,
        }
    }
}

/// Called once at startup, inside the tokio runtime, before the bridge accepts calls.
/// Registers `watched.snapshot`, `watched.setSort`, `watched.loadMore`, `watched.artwork` (stage 2).
pub fn register(app: &Arc<App>, bridge: &Bridge) {
    bridge::register_methods(app, bridge);
}
