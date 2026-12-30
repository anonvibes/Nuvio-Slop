//! Port of watchprogress/WatchProgressSourceCoordinator.kt (interfaces).
use std::sync::Arc;

use crate::core::{Core, StateFlow};
use crate::tracking::{TrackingProviderId, WatchProgressSource};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct WatchProgressSourceTransitionState {
    pub profile_id: Option<i32>,
    /// Kotlin default DEFAULT_WATCH_PROGRESS_SOURCE.
    pub requested_source: WatchProgressSource,
    /// Kotlin default NUVIO_SYNC.
    pub effective_source: WatchProgressSource,
    pub is_refreshing: bool,
    pub last_refresh_succeeded: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WatchProgressSourceTransitionResult {
    pub requested_source: WatchProgressSource,
    pub effective_source: WatchProgressSource,
    pub progress_refreshed: bool,
    pub watched_history_refreshed: bool,
}
impl WatchProgressSourceTransitionResult {
    pub fn succeeded(&self) -> bool { self.progress_refreshed && self.watched_history_refreshed }
}

/// Kotlin `object WatchProgressSourceCoordinator`.
pub struct WatchProgressSourceCoordinator {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<WatchProgressSourceTransitionState>,
}
impl WatchProgressSourceCoordinator {
    pub fn new(core: Arc<Core>) -> Self { Self { core, ui_state: StateFlow::new(Default::default()) } }
    pub fn ensure_started(&self) { todo!() }
    pub async fn select_source(&self, profile_id: i32, source: WatchProgressSource) -> WatchProgressSourceTransitionResult { todo!() }
    pub async fn refresh_active_source(&self, profile_id: i32, force: bool) -> WatchProgressSourceTransitionResult { todo!() }
    pub async fn refresh_provider_and_active_source<F, Fut>(&self, profile_id: i32, provider_id: TrackingProviderId, refresh_provider: F) -> bool
    where F: FnOnce() -> Fut + Send, Fut: std::future::Future<Output = bool> + Send { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn pause_automatic_transitions(&self) { todo!() }
    pub fn resume_automatic_transitions(&self) { todo!() }
}
