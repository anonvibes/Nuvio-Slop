//! Area `audiosync`. See engine-rs/PORTING.md before adding code here.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::core::Core;

pub use nuvio_subtitle_sync::asr;
pub use nuvio_subtitle_sync::audio_sync_platform;
pub mod audio_sync_settings;
pub use nuvio_subtitle_sync::audio_sync_status;
pub use nuvio_subtitle_sync::audio_sync_tracker;
pub mod desktop_asr_model;
pub mod desktop_audio_sync_fallback;
pub use nuvio_subtitle_sync::dialogue_spot_planner;
pub use nuvio_subtitle_sync::fft;
pub mod libmpv_spot_reader;
pub mod mpv_spot_audio_sync_fallback;
pub mod playlist_cost;
pub mod desktop_speech_recognizer;
pub mod sherpa_ffi;
pub use nuvio_subtitle_sync::silero_vad;
pub use nuvio_subtitle_sync::speech_analyzer;
pub use nuvio_subtitle_sync::speech_timeline;
pub use nuvio_subtitle_sync::spot_audio_sync_engine;
pub use nuvio_subtitle_sync::subtitle_audio_aligner;
pub use nuvio_subtitle_sync::subtitle_candidate_pool;
pub use nuvio_subtitle_sync::subtitle_speech_track;
pub mod subtitle_sync_status;

#[cfg(test)]
mod tests;

pub use audio_sync_platform::AUDIO_SYNC_SETTINGS_STORE;
pub use audio_sync_settings::{AudioSamplingMode, AudioSyncSettings};
pub use audio_sync_status::AudioSyncStatus;
pub use desktop_asr_model::DesktopAsrModel;
pub use desktop_audio_sync_fallback::create_desktop_audio_sync_fallback;
pub use subtitle_sync_status::{SpeechModelState, SubtitleSyncStatus};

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
