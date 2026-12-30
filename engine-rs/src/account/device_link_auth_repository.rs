//! Port of core/auth/DeviceLinkAuthRepository.kt and DeviceSessionRegistration(.desktop).kt.

use std::sync::Arc;

use crate::core::{Core, StateFlow};

#[derive(Clone, Debug, PartialEq, Default)]
pub enum DeviceLinkAuthState {
    #[default]
    Idle,
    Starting,
    AwaitingApproval { code: String, web_url: String, expires_at_millis: i64 },
    Approved,
    Expired,
    Error { message: String },
}

pub struct DeviceLinkAuthRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub state: StateFlow<DeviceLinkAuthState>,
}

impl DeviceLinkAuthRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, state: StateFlow::new(DeviceLinkAuthState::Idle) } }
    pub async fn start(&self) { todo!() }
    pub fn cancel(&self) { todo!() }
}

pub struct DeviceSessionRegistration {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl DeviceSessionRegistration {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub async fn register_current_session(&self) { todo!() }
}
