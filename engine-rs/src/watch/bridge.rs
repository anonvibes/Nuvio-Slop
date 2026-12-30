//! Port of desktop-bridge WatchedBridge.kt, OfflinePlaybackSync.kt, PlaybackResumePrompt.kt (interfaces).
use std::sync::Arc;

use serde_json::Value;

use crate::app::App;
use crate::bridge::Bridge;

/// WatchedBridge.PAGE_SIZE
pub const PAGE_SIZE: i32 = 18;

/// Kotlin `object WatchedBridge`: methods `watched.snapshot`, `watched.setSort`, `watched.loadMore`, `watched.artwork`.
pub struct WatchedBridge {
    row_limits: parking_lot::Mutex<std::collections::HashMap<String, i32>>,
}
impl Default for WatchedBridge { fn default() -> Self { Self { row_limits: Default::default() } } }
impl WatchedBridge {
    pub fn snapshot(&self, app: &Arc<App>) -> Value { let _ = &self.row_limits; todo!() }
    /// Kotlin `withSavedArtwork(item: MetaPreview)`; used by home/library rows.
    pub fn with_saved_artwork(&self, item: crate::home::MetaPreview) -> crate::home::MetaPreview { todo!() }
    pub fn media_json(&self, item: &crate::home::MetaPreview) -> Value { todo!() }
}

pub fn register_methods(app: &Arc<App>, bridge: &Bridge) { let _ = (app, bridge); }

/// OfflinePlaybackSync.kt `OfflinePlaybackSyncContext`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfflinePlaybackSyncContext { pub online: bool, pub account_id: Option<String>, pub profile_ids: Vec<i32> }

/// OfflinePlaybackSync.kt `startOfflinePlaybackSync` (retry_delay_ms default 30_000).
pub fn start_offline_playback_sync(app: &Arc<App>, contexts: crate::core::StateFlow<OfflinePlaybackSyncContext>, retry_delay_ms: u64) -> tokio::task::JoinHandle<()> { todo!() }

/// PlaybackResumePrompt.kt: shutdown releases the player like Back but keeps the launch marker.
#[derive(Default)]
pub struct PlaybackResumePrompt { preserve_on_exit: std::sync::atomic::AtomicBool }
impl PlaybackResumePrompt {
    pub fn enter(&self, app: &Arc<App>, video_id: &str) { app.watch.resume_prompt_repository.mark_player_entered(video_id) }
    pub fn preserve_for_shutdown(&self) { self.preserve_on_exit.store(true, std::sync::atomic::Ordering::SeqCst) }
    pub fn exit(&self, app: &Arc<App>) { if !self.preserve_on_exit.load(std::sync::atomic::Ordering::SeqCst) { app.watch.resume_prompt_repository.mark_player_exited_normally() } }
}
