//! AutoSyncPreferencesRepository.kt + AutoSyncPreferencesDesktop.kt
//! (store "nuvio_autosync_settings", profile-scoped keys).

use std::sync::Arc;

use parking_lot::Mutex;

use crate::core::{Core, StateFlow};

pub const PREFERRED_SUBTITLE_AUTO_SYNC_ON_START_KEY: &str = "preferred_subtitle_auto_sync_on_start";
pub const AGGRESSIVE_MODE_KEY: &str = "auto_sync_aggressive_mode";
pub const SYNC_TOLERANCE_MS_KEY: &str = "auto_sync_tolerance_ms";
pub const AUTOSYNC_STORE_NAME: &str = "nuvio_autosync_settings";
pub const DEFAULT_SYNC_TOLERANCE_MS: i32 = 300;
/// Keep the original timing when the needed correction is at most this; 0 disables it.
pub const SYNC_TOLERANCE_OPTIONS_MS: [i32; 6] = [0, 100, 200, 300, 400, 500];

#[derive(Default)]
#[allow(dead_code)]
struct PrefsState {
    loaded_profile_id: Option<i32>,
    last_startup_session_key: Option<i32>,
    last_startup_playback_key: Option<String>,
}

pub struct AutoSyncPreferencesRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub preferred_subtitle_auto_sync_on_start: StateFlow<bool>,
    /// Thorough search: stop only on a stronger match.
    pub aggressive_mode: StateFlow<bool>,
    pub sync_tolerance_ms: StateFlow<i32>,
    #[allow(dead_code)]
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
        todo!()
    }

    pub fn ensure_loaded(&self) {
        todo!()
    }

    pub fn set_preferred_subtitle_auto_sync_on_start(&self, _enabled: bool) {
        todo!()
    }

    pub fn set_aggressive_mode(&self, _enabled: bool) {
        todo!()
    }

    pub fn set_sync_tolerance_ms(&self, _tolerance_ms: i32) {
        todo!()
    }

    pub fn claim_startup_run(&self, _session_key: i32, _playback_key: &str) -> bool {
        todo!()
    }
}
