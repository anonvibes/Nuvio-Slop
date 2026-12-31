//! Kotlin controller/audio (ControllerSoundSettings + desktop storage). Ported from NuvioDeck, GPLv3.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::core::{Core, StateFlow};

pub const CONTROLLER_SOUND_STORE: &str = "nuvio_controller_sound";
const ENABLED_KEY: &str = "enabled";

pub struct ControllerSoundSettings {
    core: Arc<Core>,
    pub enabled: StateFlow<bool>,
    has_loaded: AtomicBool,
}

impl ControllerSoundSettings {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, enabled: StateFlow::new(true), has_loaded: AtomicBool::new(false) }
    }

    pub fn is_supported(&self) -> bool {
        true
    }

    pub fn ensure_loaded(&self) {
        if self.has_loaded.swap(true, Ordering::SeqCst) {
            return;
        }
        let store = self.core.storage.store(CONTROLLER_SOUND_STORE);
        self.enabled.set(store.get_boolean(ENABLED_KEY).unwrap_or(true));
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
        self.core.storage.store(CONTROLLER_SOUND_STORE).put_boolean(ENABLED_KEY, enabled);
    }
}

#[cfg(test)]
#[path = "controller_sound_tests.rs"]
mod ported_tests;
