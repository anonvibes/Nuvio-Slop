//! Port of AudioSyncSettings.kt.

use serde::{Deserialize, Serialize};

use crate::core::StateFlow;

/// How much of the film is read ahead of playback for dialogue samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioSamplingMode {
    #[serde(rename = "OFF")]
    Off,
    #[serde(rename = "LOW")]
    Low,
    #[serde(rename = "HIGH")]
    High,
}

impl AudioSamplingMode {
    /// Kotlin `name`.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Off => "OFF",
            Self::Low => "LOW",
            Self::High => "HIGH",
        }
    }

    /// Kotlin `AudioSamplingMode.valueOf` / entries lookup by name.
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "OFF" => Some(Self::Off),
            "LOW" => Some(Self::Low),
            "HIGH" => Some(Self::High),
            _ => None,
        }
    }
}

pub const DEFAULT_SAMPLING_MODE: AudioSamplingMode = AudioSamplingMode::Low;
pub const FALLBACK_ENABLED: &str = "audio_sync_fallback_enabled";
pub const SAMPLING_MODE: &str = "audio_sync_sampling_mode";

type SaveBool = Box<dyn Fn(&str, bool) + Send + Sync>;
type SaveString = Box<dyn Fn(&str, &str) + Send + Sync>;

/// Kotlin `object AudioSyncSettings` (held as `app.audiosync.audio_sync_settings`).
pub struct AudioSyncSettings {
    pub fallback_enabled: StateFlow<bool>,
    pub sampling_mode: StateFlow<AudioSamplingMode>,
    #[allow(dead_code)]
    save: parking_lot::Mutex<Option<SaveBool>>,
    #[allow(dead_code)]
    save_string: parking_lot::Mutex<Option<SaveString>>,
}

impl AudioSyncSettings {
    pub fn new() -> Self {
        Self {
            fallback_enabled: StateFlow::new(false),
            sampling_mode: StateFlow::new(DEFAULT_SAMPLING_MODE),
            save: parking_lot::Mutex::new(None),
            save_string: parking_lot::Mutex::new(None),
        }
    }

    pub fn install_persistence(
        &self,
        _load: impl Fn(&str) -> Option<bool>,
        _save: impl Fn(&str, bool) + Send + Sync + 'static,
        _load_string: impl Fn(&str) -> Option<String>,
        _save_string: impl Fn(&str, &str) + Send + Sync + 'static,
    ) {
        todo!()
    }

    pub fn set_fallback_enabled(&self, _enabled: bool) {
        todo!()
    }

    pub fn set_sampling_mode(&self, _mode: AudioSamplingMode) {
        todo!()
    }
}

impl Default for AudioSyncSettings {
    fn default() -> Self {
        Self::new()
    }
}
