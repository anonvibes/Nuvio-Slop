//! Port of features/auth/ServerConnectionController.kt.

use std::sync::Arc;

use crate::core::{Core, StateFlow};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ServerConnectionState { pub switching: bool, pub error: Option<String> }

pub struct ServerConnectionController {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub state: StateFlow<ServerConnectionState>,
}
impl ServerConnectionController {
    pub fn new(core: Arc<Core>) -> Self { Self { core, state: StateFlow::new(ServerConnectionState::default()) } }
}
