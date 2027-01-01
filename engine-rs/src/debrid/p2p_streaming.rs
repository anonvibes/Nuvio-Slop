//! Saved peer-to-peer settings only. Torrent playback was removed; account sync still carries these
//! values so that the owner's other devices keep theirs.

use std::sync::Arc;

use parking_lot::Mutex;

use crate::core::storage::profile_key;
use crate::core::{Core, StateFlow};

#[derive(Clone, Debug, PartialEq)]
pub struct P2pSettingsUiState {
    pub p2p_enabled: bool,
    pub enable_upload: bool,
    pub hide_torrent_stats: bool,
}
impl Default for P2pSettingsUiState {
    fn default() -> Self { Self { p2p_enabled: false, enable_upload: true, hide_torrent_stats: false } }
}

const SETTINGS_STORE: &str = "torrent_settings";

/// Kotlin `object P2pSettingsRepository` (with `P2pSettingsStorage`).
pub struct P2pSettingsRepository { core: Arc<Core>, pub ui_state: StateFlow<P2pSettingsUiState>, has_loaded: Mutex<bool> }
impl P2pSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(P2pSettingsUiState::default()), has_loaded: Mutex::new(false) }
    }

    fn key(&self, key: &str) -> String {
        profile_key(key, self.core.app().account.profile_repository.active_profile_id())
    }

    pub fn ensure_loaded(&self) {
        if !*self.has_loaded.lock() {
            self.load_from_disk();
        }
    }
    pub fn on_profile_changed(&self) { self.load_from_disk() }
    pub fn clear_local_state(&self) {
        *self.has_loaded.lock() = false;
        self.ui_state.set(P2pSettingsUiState::default());
    }

    fn load_from_disk(&self) {
        *self.has_loaded.lock() = true;
        let store = self.core.storage.store(SETTINGS_STORE);
        self.ui_state.set(P2pSettingsUiState {
            p2p_enabled: store.get_boolean(&self.key("p2p_enabled")).unwrap_or(false),
            enable_upload: store.get_boolean(&self.key("enable_upload")).unwrap_or(true),
            hide_torrent_stats: store.get_boolean(&self.key("hide_torrent_stats")).unwrap_or(false),
        });
    }

    /// Applies `change`; false when nothing changed (nothing is then saved).
    fn change(&self, change: impl FnOnce(&mut P2pSettingsUiState)) -> bool {
        self.ensure_loaded();
        let before = self.ui_state.value();
        let mut next = before.clone();
        change(&mut next);
        if next == before {
            return false;
        }
        self.ui_state.set(next);
        true
    }

    fn save_boolean(&self, key: &str, value: bool) {
        self.core.storage.store(SETTINGS_STORE).put_boolean(&self.key(key), value);
    }

    pub fn set_p2p_enabled(&self, enabled: bool) {
        if self.change(|s| s.p2p_enabled = enabled) { self.save_boolean("p2p_enabled", enabled) }
    }
    pub fn set_enable_upload(&self, enabled: bool) {
        if self.change(|s| s.enable_upload = enabled) { self.save_boolean("enable_upload", enabled) }
    }
    pub fn set_hide_torrent_stats(&self, enabled: bool) {
        if self.change(|s| s.hide_torrent_stats = enabled) { self.save_boolean("hide_torrent_stats", enabled) }
    }
}
