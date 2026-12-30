//! AutoSyncPreferencesRepository.kt + AutoSyncPreferencesDesktop.kt
//! (store "nuvio_autosync_settings", profile-scoped keys).

use std::sync::Arc;

use parking_lot::Mutex;

use crate::core::storage::{profile_key, Store};
use crate::core::{Core, StateFlow};

pub const PREFERRED_SUBTITLE_AUTO_SYNC_ON_START_KEY: &str = "preferred_subtitle_auto_sync_on_start";
pub const AGGRESSIVE_MODE_KEY: &str = "auto_sync_aggressive_mode";
pub const SYNC_TOLERANCE_MS_KEY: &str = "auto_sync_tolerance_ms";
pub const AUTOSYNC_STORE_NAME: &str = "nuvio_autosync_settings";
pub const DEFAULT_SYNC_TOLERANCE_MS: i32 = 300;
/// Keep the original timing when the needed correction is at most this; 0 disables it.
pub const SYNC_TOLERANCE_OPTIONS_MS: [i32; 6] = [0, 100, 200, 300, 400, 500];

#[derive(Default)]
struct PrefsState {
    loaded_profile_id: Option<i32>,
    last_startup_session_key: Option<i32>,
    last_startup_playback_key: Option<String>,
}

pub struct AutoSyncPreferencesRepository {
    core: Arc<Core>,
    pub preferred_subtitle_auto_sync_on_start: StateFlow<bool>,
    /// Thorough search: stop only on a stronger match.
    pub aggressive_mode: StateFlow<bool>,
    pub sync_tolerance_ms: StateFlow<i32>,
    state: Mutex<PrefsState>,
}

impl AutoSyncPreferencesRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            preferred_subtitle_auto_sync_on_start: StateFlow::new(true),
            aggressive_mode: StateFlow::new(true),
            sync_tolerance_ms: StateFlow::new(DEFAULT_SYNC_TOLERANCE_MS),
            state: Mutex::new(PrefsState::default()),
        }
    }

    pub fn sync_tolerance_options_ms(&self) -> Vec<i32> {
        SYNC_TOLERANCE_OPTIONS_MS.to_vec()
    }

    /// Kotlin `AutoSyncPreferencesDesktop.initialize`: resets so the next read reloads from the store.
    pub fn initialize(&self) {
        self.state.lock().loaded_profile_id = None;
    }

    fn active_profile_id(&self) -> i32 {
        self.core.app().account.profile_repository.active_profile_id()
    }

    fn store(&self) -> Arc<Store> {
        self.core.storage.store(AUTOSYNC_STORE_NAME)
    }

    pub fn ensure_loaded(&self) {
        let profile_id = self.active_profile_id();
        self.load_for(profile_id);
    }

    fn load_for(&self, profile_id: i32) {
        let mut state = self.state.lock();
        if state.loaded_profile_id == Some(profile_id) {
            return;
        }
        let store = self.store();
        let on_start = store.get_boolean(&profile_key(PREFERRED_SUBTITLE_AUTO_SYNC_ON_START_KEY, profile_id));
        let aggressive = store.get_boolean(&profile_key(AGGRESSIVE_MODE_KEY, profile_id));
        let tolerance = store.get_int(&profile_key(SYNC_TOLERANCE_MS_KEY, profile_id));
        self.preferred_subtitle_auto_sync_on_start.set(on_start.unwrap_or(true));
        self.aggressive_mode.set(aggressive.unwrap_or(true));
        self.sync_tolerance_ms.set(
            tolerance
                .filter(|value| SYNC_TOLERANCE_OPTIONS_MS.contains(value))
                .unwrap_or(DEFAULT_SYNC_TOLERANCE_MS),
        );
        state.loaded_profile_id = Some(profile_id);
        state.last_startup_session_key = None;
        state.last_startup_playback_key = None;
    }

    pub fn set_preferred_subtitle_auto_sync_on_start(&self, enabled: bool) {
        self.ensure_loaded();
        if self.preferred_subtitle_auto_sync_on_start.value() == enabled {
            return;
        }
        self.preferred_subtitle_auto_sync_on_start.set(enabled);
        let key = profile_key(PREFERRED_SUBTITLE_AUTO_SYNC_ON_START_KEY, self.active_profile_id());
        self.store().put_boolean(&key, enabled);
    }

    pub fn set_aggressive_mode(&self, enabled: bool) {
        self.ensure_loaded();
        if self.aggressive_mode.value() == enabled {
            return;
        }
        self.aggressive_mode.set(enabled);
        let key = profile_key(AGGRESSIVE_MODE_KEY, self.active_profile_id());
        self.store().put_boolean(&key, enabled);
    }

    pub fn set_sync_tolerance_ms(&self, tolerance_ms: i32) {
        self.ensure_loaded();
        if !SYNC_TOLERANCE_OPTIONS_MS.contains(&tolerance_ms) || self.sync_tolerance_ms.value() == tolerance_ms {
            return;
        }
        self.sync_tolerance_ms.set(tolerance_ms);
        let key = profile_key(SYNC_TOLERANCE_MS_KEY, self.active_profile_id());
        self.store().put_int(&key, tolerance_ms);
    }

    pub fn claim_startup_run(&self, session_key: i32, playback_key: &str) -> bool {
        self.ensure_loaded();
        if !self.preferred_subtitle_auto_sync_on_start.value() {
            return false;
        }
        let mut state = self.state.lock();
        if state.last_startup_session_key == Some(session_key)
            && state.last_startup_playback_key.as_deref() == Some(playback_key)
        {
            return false;
        }
        state.last_startup_session_key = Some(session_key);
        state.last_startup_playback_key = Some(playback_key.to_string());
        true
    }
}
