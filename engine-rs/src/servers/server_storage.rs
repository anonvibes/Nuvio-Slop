//! Port of ServerStorage.kt + ServerStorage.desktop.kt (store "server_credentials", index key "__keys").

use std::sync::Arc;

use crate::core::Core;

pub const STORE_NAME: &str = "server_credentials";
pub const INDEX_KEY: &str = "__keys";

pub struct ServerStorage {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl ServerStorage {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub fn read(&self, key: &str) -> Option<String> {
        todo!("{key}")
    }

    pub fn write(&self, key: &str, value: Option<&str>) {
        todo!("{key} {}", value.is_some())
    }

    pub fn clear(&self) {
        todo!()
    }
}
