//! Port of ServerUserStateProjection.kt.

use std::sync::Arc;

use crate::core::Core;

use super::server_models::ServerItemDetails;

pub struct ServerUserStateProjection {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl ServerUserStateProjection {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub fn apply(&self, details: &ServerItemDetails) {
        let _ = details;
        todo!()
    }
}
