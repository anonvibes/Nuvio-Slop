//! Area `audiosync`. See engine-rs/PORTING.md before adding code here.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use crate::app::App;
use crate::bridge::Bridge;
use crate::core::Core;

pub mod audio_sync_platform;
pub mod audio_sync_settings;
pub mod audio_sync_status;
pub mod audio_sync_tracker;
pub mod desktop_asr_model;
pub mod desktop_audio_sync_fallback;
pub mod mpv_spot_audio_sync_fallback;
pub mod subtitle_sync_status;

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
    #[allow(dead_code)]
    core: Arc<Core>,
    pub audio_sync_settings: AudioSyncSettings,
    pub subtitle_sync_status: SubtitleSyncStatus,
    pub desktop_asr_model: DesktopAsrModel,
    #[allow(dead_code)]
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
        todo!()
    }
}

/// Called once at startup, inside the tokio runtime, before the bridge accepts calls.
/// No bridge methods of its own: player_settings owns `playbackSettings.*` and reads this area's state.
pub fn register(_app: &Arc<App>, _bridge: &Bridge) {}
