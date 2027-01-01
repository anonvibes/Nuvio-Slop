//! Port of SubtitleSyncStatus.kt.

use crate::core::StateFlow;

/// State of the on-device speech recognition model used by audio subtitle sync.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SpeechModelState {
    pub supported: bool,
    pub size_mb: i32,
    pub downloaded: bool,
    pub downloading: bool,
    /// 0..1 while downloading.
    pub progress: f32,
    pub error: Option<String>,
}

/// Kotlin `object SubtitleSyncStatus` (held as `app.audiosync.subtitle_sync_status`).
pub struct SubtitleSyncStatus {
    pub speech_model: StateFlow<SpeechModelState>,
}

impl SubtitleSyncStatus {
    pub fn new() -> Self {
        Self {
            speech_model: StateFlow::new(SpeechModelState::default()),
        }
    }
}

impl Default for SubtitleSyncStatus {
    fn default() -> Self {
        Self::new()
    }
}
