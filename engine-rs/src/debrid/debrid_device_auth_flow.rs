//! Port of desktop-bridge DebridDeviceAuthFlow.kt.
use std::sync::Arc;

use crate::core::Core;
use super::DebridDeviceAuthorization;

pub struct DebridDeviceAuthFlow { #[allow(dead_code)] core: Arc<Core> }
impl DebridDeviceAuthFlow {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn reset(&self) { todo!() }
    pub fn cancel(&self, _provider_id: &str) { todo!() }
    pub fn next_poll(&self, _provider_id: &str) -> Option<i64> { todo!() }
    pub async fn start(&self, _provider_id: &str, _restart: bool) -> anyhow::Result<DebridDeviceAuthorization> { todo!() }
    pub async fn poll(&self, _provider_id: &str) -> anyhow::Result<String> { todo!() }
}
