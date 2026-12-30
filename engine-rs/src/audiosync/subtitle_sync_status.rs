//! Port of SubtitleSyncStatus.kt.

use std::sync::Arc;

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

pub trait SpeechModelActions: Send + Sync {
    fn download(&self);
    /// Stops a running download and removes what it fetched.
    fn cancel(&self) {}
    fn delete(&self);
}

/// Kotlin `object SubtitleSyncStatus` (held as `app.audiosync.subtitle_sync_status`).
pub struct SubtitleSyncStatus {
    pub speech_model: StateFlow<SpeechModelState>,
    pub model_actions: parking_lot::RwLock<Option<Arc<dyn SpeechModelActions>>>,
}

impl SubtitleSyncStatus {
    pub fn new() -> Self {
        Self {
            speech_model: StateFlow::new(SpeechModelState::default()),
            model_actions: parking_lot::RwLock::new(None),
        }
    }

    pub fn publish_speech_model(&self, state: SpeechModelState) {
        self.speech_model.set(state);
    }

    /// Kotlin `var modelActions` getter.
    pub fn model_actions(&self) -> Option<Arc<dyn SpeechModelActions>> {
        self.model_actions.read().clone()
    }

    /// Kotlin `var modelActions` setter.
    pub fn set_model_actions(&self, actions: Option<Arc<dyn SpeechModelActions>>) {
        *self.model_actions.write() = actions;
    }
}

impl Default for SubtitleSyncStatus {
    fn default() -> Self {
        Self::new()
    }
}
