//! Area `audiosync`. See engine-rs/PORTING.md before adding code here.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use parking_lot::Mutex;

use crate::app::App;
use crate::bridge::Bridge;
use crate::core::Core;

pub mod asr;
pub mod audio_sync_platform;
pub mod audio_sync_settings;
pub mod audio_sync_status;
pub mod audio_sync_tracker;
pub mod desktop_asr_model;
pub mod desktop_audio_sync_fallback;
pub mod dialogue_spot_planner;
pub mod fft;
pub mod libmpv_spot_reader;
pub mod mpv_spot_audio_sync_fallback;
pub mod playlist_cost;
pub mod desktop_speech_recognizer;
pub mod sherpa_ffi;
pub mod silero_vad;
pub mod speech_analyzer;
pub mod speech_timeline;
pub mod spot_audio_sync_engine;
pub mod subtitle_audio_aligner;
pub mod subtitle_candidate_pool;
pub mod subtitle_speech_track;
pub mod subtitle_sync_status;

#[cfg(test)]
pub(crate) mod test_random;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_asr;
#[cfg(test)]
mod tests_engine;
#[cfg(test)]
mod tests_lock;

pub use audio_sync_platform::{
    audio_sync_iso3_language, ensure_audio_sync_initialized, AUDIO_SYNC_SETTINGS_STORE,
};
pub use audio_sync_settings::{AudioSamplingMode, AudioSyncSettings};
pub use audio_sync_status::AudioSyncStatus;
pub use audio_sync_tracker::{AudioSyncTracker, SubtitleSyncModel, SubtitleSyncSegment};
pub use desktop_asr_model::DesktopAsrModel;
pub use desktop_audio_sync_fallback::{create_desktop_audio_sync_fallback, SubtitleHeadersFn};
pub use mpv_spot_audio_sync_fallback::{MpvSpotAudioSyncFallback, MpvSpotAudioSyncHost, SyncModelTimeMapping};
pub use subtitle_sync_status::{SpeechModelActions, SpeechModelState, SubtitleSyncStatus};

pub struct Service {
    core: Arc<Core>,
    pub audio_sync_settings: AudioSyncSettings,
    pub subtitle_sync_status: SubtitleSyncStatus,
    pub desktop_asr_model: DesktopAsrModel,
    initialized: AtomicBool,
}

impl Service {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            audio_sync_settings: AudioSyncSettings::new(),
            subtitle_sync_status: SubtitleSyncStatus::new(),
            desktop_asr_model: DesktopAsrModel::new(core.clone()),
            initialized: AtomicBool::new(false),
            core,
        }
    }

    /// Kotlin `ensureAudioSyncInitialized()` (desktop actual): once, loads settings from store
    /// "audio_sync_settings" and initializes the speech model.
    pub fn ensure_audio_sync_initialized(&self) {
        if self.initialized.swap(true, Ordering::SeqCst) {
            return;
        }
        let store = self.core.storage.store(AUDIO_SYNC_SETTINGS_STORE);
        let (load, save, load_string, save_string) = (store.clone(), store.clone(), store.clone(), store);
        self.audio_sync_settings.install_persistence(
            move |key| load.get_boolean(key),
            move |key, value| {
                save.put_boolean(key, value);
            },
            move |key| load_string.get_string(key),
            move |key, value| {
                save_string.put_string(key, Some(value));
            },
        );
        self.desktop_asr_model.initialize();
    }
}

/// Called once at startup, inside the tokio runtime, before the bridge accepts calls.
/// No bridge methods of its own: player_settings owns `playbackSettings.*` and reads this area's state.
pub fn register(app: &Arc<App>, _bridge: &Bridge) {
    *CURRENT_APP.lock() = Arc::downgrade(app);
}

/// For the Kotlin top-level functions that take no object (`ensureAudioSyncInitialized`,
/// `createDesktopAudioSyncFallback`): the app that registered last.
static CURRENT_APP: Mutex<Weak<App>> = Mutex::new(Weak::new());

fn current_app() -> Option<Arc<App>> {
    CURRENT_APP.lock().upgrade()
}
