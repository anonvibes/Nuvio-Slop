//! A saved on/off choice kept in its own store, under the key `enabled`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use super::{Core, StateFlow};

const ENABLED_KEY: &str = "enabled";

pub struct BoolSetting {
    core: Arc<Core>,
    store: &'static str,
    default: bool,
    has_loaded: AtomicBool,
    pub enabled: StateFlow<bool>,
}

impl BoolSetting {
    pub fn new(core: Arc<Core>, store: &'static str, default: bool) -> Self {
        Self { core, store, default, has_loaded: AtomicBool::new(false), enabled: StateFlow::new(default) }
    }

    pub fn ensure_loaded(&self) {
        if self.has_loaded.swap(true, Ordering::SeqCst) {
            return;
        }
        let store = self.core.storage.store(self.store);
        self.enabled.set(store.get_boolean(ENABLED_KEY).unwrap_or(self.default));
    }

    pub fn is_enabled(&self) -> bool {
        self.ensure_loaded();
        self.enabled.value()
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.ensure_loaded();
        if self.enabled.value() == enabled {
            return;
        }
        self.enabled.set(enabled);
        self.core.storage.store(self.store).put_boolean(ENABLED_KEY, enabled);
    }
}
