//! Port of ServerStorage.kt + ServerStorage.desktop.kt (store "server_credentials", index key "__keys").

use std::sync::Arc;

use crate::core::Core;

pub const STORE_NAME: &str = "server_credentials";
pub const INDEX_KEY: &str = "__keys";

pub struct ServerStorage {
    core: Arc<Core>,
}

impl ServerStorage {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub fn read(&self, key: &str) -> Option<String> {
        self.core.storage.store(STORE_NAME).get_string(key)
    }

    pub fn write(&self, key: &str, value: Option<&str>) {
        let store = self.core.storage.store(STORE_NAME);
        let mut keys = store.get_string_set(INDEX_KEY).unwrap_or_default();
        match value {
            None => {
                store.remove(key);
                keys.retain(|k| k != key);
            }
            Some(value) => {
                store.put_string(key, Some(value));
                if !keys.iter().any(|k| k == key) {
                    keys.push(key.to_string());
                }
            }
        }
        store.put_string_set(INDEX_KEY, &keys);
    }

    /// `write` for callers that carry on when the disk refuses (Kotlin `runCatching`): false then.
    pub fn try_write(&self, key: &str, value: Option<&str>) -> bool {
        let store = self.core.storage.store(STORE_NAME);
        if !store.try_put_string(key, value) {
            return false;
        }
        let mut keys = store.get_string_set(INDEX_KEY).unwrap_or_default();
        match value {
            None => keys.retain(|k| k != key),
            Some(_) if !keys.iter().any(|k| k == key) => keys.push(key.to_string()),
            Some(_) => {}
        }
        let index = serde_json::to_string(&keys).unwrap_or_else(|_| "[]".into());
        store.try_put_string(INDEX_KEY, Some(&index))
    }

    /// Only logged when it fails (Kotlin `runCatching`).
    pub fn clear(&self) {
        let store = self.core.storage.store(STORE_NAME);
        let mut keys = store.get_string_set(INDEX_KEY).unwrap_or_default();
        keys.push(INDEX_KEY.to_string());
        crate::core::storage::quietly(|| store.remove_all(keys.iter().map(String::as_str)));
    }
}
