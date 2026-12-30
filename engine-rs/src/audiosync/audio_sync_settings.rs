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
    save: parking_lot::Mutex<Option<SaveBool>>,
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
        load: impl Fn(&str) -> Option<bool>,
        save: impl Fn(&str, bool) + Send + Sync + 'static,
        load_string: impl Fn(&str) -> Option<String>,
        save_string: impl Fn(&str, &str) + Send + Sync + 'static,
    ) {
        *self.save.lock() = Some(Box::new(save));
        *self.save_string.lock() = Some(Box::new(save_string));
        self.fallback_enabled.set(load(FALLBACK_ENABLED).unwrap_or(false));
        self.sampling_mode.set(
            load_string(SAMPLING_MODE)
                .and_then(|stored| AudioSamplingMode::from_name(&stored))
                .unwrap_or(DEFAULT_SAMPLING_MODE),
        );
    }

    pub fn set_fallback_enabled(&self, enabled: bool) {
        self.fallback_enabled.set(enabled);
        if let Some(save) = self.save.lock().as_ref() {
            save(FALLBACK_ENABLED, enabled);
        }
    }

    pub fn set_sampling_mode(&self, mode: AudioSamplingMode) {
        self.sampling_mode.set(mode);
        if let Some(save) = self.save_string.lock().as_ref() {
            save(SAMPLING_MODE, mode.name());
        }
    }
}

impl Default for AudioSyncSettings {
    fn default() -> Self {
        Self::new()
    }
}
