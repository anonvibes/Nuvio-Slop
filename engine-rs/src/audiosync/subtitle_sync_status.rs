//! Port of SubtitleSyncStatus.kt.

use serde::{Deserialize, Serialize};

use crate::core::StateFlow;

/// State of the on-device speech recognition model used by audio subtitle sync.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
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

    pub fn publish_speech_model(&self, state: SpeechModelState) {
        self.speech_model.set(state);
    }
}

impl Default for SubtitleSyncStatus {
    fn default() -> Self {
        Self::new()
    }
}
