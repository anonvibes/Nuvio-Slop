use std::sync::Arc;

use crate::core::{Core, StateFlow};
use crate::tracking::tracking_reads::TrackingRefreshIntent;

use super::simkl_sync_models::SimklSyncUiState;

/// Kotlin `object SimklSyncRepository : TrackingProfileStore`; `app.tracking.simkl_sync_repository`.
pub struct SimklSyncRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub state: StateFlow<SimklSyncUiState>,
}
impl SimklSyncRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, state: StateFlow::new(SimklSyncUiState::default()) } }
    pub fn ensure_loaded(&self) { todo!() }
    pub async fn refresh(&self, _intent: TrackingRefreshIntent) -> bool { todo!() }
    pub fn invalidate_projections(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn remove_stored_profile(&self, _profile_id: i32) { todo!() }
}
