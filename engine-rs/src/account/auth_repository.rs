//! Port of core/auth/AuthRepository.kt, AuthStorage(.desktop).kt, AuthSessionErrors.kt.

use std::sync::Arc;

use crate::core::{Core, StateFlow};

use super::AuthState;

pub struct AuthRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub state: StateFlow<AuthState>,
    pub error: StateFlow<Option<String>>,
}

impl AuthRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, state: StateFlow::new(AuthState::Loading), error: StateFlow::new(None) }
    }
    pub fn initialize(&self) { todo!() }
    pub fn sign_in_anonymously(&self) { todo!() }
    pub async fn sign_up_with_email(&self, _email: &str, _password: &str) -> anyhow::Result<()> { todo!() }
    pub async fn sign_in_with_email(&self, _email: &str, _password: &str) -> anyhow::Result<()> { todo!() }
    pub async fn sign_out(&self) -> anyhow::Result<()> { todo!() }
    pub async fn prepare_for_server_switch(&self) -> anyhow::Result<()> { todo!() }
    pub fn reinitialize(&self) { todo!() }
    /// Kotlin takes a Throwable; here the error's message/status text.
    pub async fn sign_out_if_session_invalid(&self, _error: &anyhow::Error, _source: &str) -> bool { todo!() }
}
