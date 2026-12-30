use std::sync::Arc;

use crate::core::{Core, StateFlow};

use super::simkl_auth_models::SimklAuthUiState;

/// Kotlin `object SimklAuthRepository : TrackingAuthProvider`; `app.tracking.simkl_auth_repository`.
pub struct SimklAuthRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<SimklAuthUiState>,
    pub is_authenticated: StateFlow<bool>,
}
impl SimklAuthRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(SimklAuthUiState::default()), is_authenticated: StateFlow::new(false) }
    }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn snapshot(&self) -> SimklAuthUiState { todo!() }
    pub fn has_required_credentials(&self) -> bool { todo!() }
    pub fn on_connect_requested(&self) -> Option<String> { todo!() }
    pub fn pending_authorization_url(&self) -> Option<String> { todo!() }
    pub fn on_cancel_authorization(&self) { todo!() }
    pub fn on_disconnect_requested(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn remove_stored_profile(&self, _profile_id: i32) { todo!() }
}
