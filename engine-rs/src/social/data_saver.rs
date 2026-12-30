//! Kotlin features/datasaver/* (PlaybackRepository, SettingsRepository, Storage, StreamRanking,
//! ListFilter, DesktopAccess).

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::{Core, StateFlow};
use crate::library::{DataUsePreset, DownloadFilterConfig, StreamResolutionTier};
use crate::streams::StreamItem;

/// Kotlin store name used by DataSaverSettingsStorage.desktop.kt.
pub const DATA_SAVER_STORE: &str = "nuvio_data_saver_settings";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DataSaverPlaybackConfig {
    #[serde(default)]
    pub enabled: bool,
    pub target_bitrate_kbps: i32,
    pub uhd_target_kbps: i32,
    pub hd_target_kbps: i32,
    pub sd_target_kbps: i32,
    #[serde(default)]
    pub data_use: DataUsePreset,
}

impl Default for DataSaverPlaybackConfig {
    /// Kotlin defaults: DEFAULT_DATA_USE (LOW, x0.67) applied to the balanced targets.
    fn default() -> Self {
        Self {
            enabled: false,
            target_bitrate_kbps: 4_000,
            uhd_target_kbps: 16_800,
            hd_target_kbps: 2_000,
            sd_target_kbps: 1_000,
            data_use: serde_json::from_value(serde_json::json!("LOW")).unwrap_or_default(),
        }
    }
}

impl DataSaverPlaybackConfig {
    pub fn data_use_preset(&self) -> DataUsePreset { todo!() }
    pub fn with_data_use(&self, preset: DataUsePreset) -> Self { let _ = preset; todo!() }
    pub fn target_for(&self, tier: StreamResolutionTier) -> i32 { let _ = tier; todo!() }
    pub fn with_target(&self, tier: StreamResolutionTier, kbps: i32) -> Self { let _ = (tier, kbps); todo!() }
    /// Kotlin `DataSaverPlaybackConfig.listFilter(base)` (DataSaverListFilter.kt).
    pub fn list_filter(&self, base: DownloadFilterConfig) -> DownloadFilterConfig { let _ = base; todo!() }
}

pub struct DataSaverPlaybackRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<DataSaverPlaybackConfig>,
}

impl DataSaverPlaybackRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, ui_state: StateFlow::new(DataSaverPlaybackConfig::default()) } }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn snapshot(&self) -> DataSaverPlaybackConfig { todo!() }
    pub fn active_targets(&self) -> Option<DataSaverPlaybackConfig> { todo!() }
    pub fn set_enabled(&self, enabled: bool) { let _ = enabled; todo!() }
    pub fn set_target_kbps(&self, tier: StreamResolutionTier, kbps: i32) { let _ = (tier, kbps); todo!() }
    pub fn set_data_use(&self, preset: DataUsePreset) { let _ = preset; todo!() }
    pub fn reset_targets(&self) { todo!() }
}

/// Kotlin `object DataSaverSettingsRepository : FilterConfigStore(...)`: the Data Saver stream-list rules.
pub struct DataSaverSettingsRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<DownloadFilterConfig>,
}

impl DataSaverSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, ui_state: StateFlow::new(DownloadFilterConfig::default()) } }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn snapshot(&self) -> DownloadFilterConfig { todo!() }
    pub fn set_max_resolution(&self, tier: StreamResolutionTier) { let _ = tier; todo!() }
    pub fn set_source_allowed(&self, source: &str, allowed: bool) { let _ = (source, allowed); todo!() }
    pub fn set_max_size_bytes(&self, tier: StreamResolutionTier, bytes: Option<i64>) { let _ = (tier, bytes); todo!() }
    pub fn set_show_unknown_size(&self, enabled: bool) { let _ = enabled; todo!() }
    pub fn reset(&self) { todo!() }
}

/// Kotlin `DataSaverSettingsStorage` (desktop: `DesktopStorage.store(..)`).
pub struct DataSaverSettingsStorage {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl DataSaverSettingsStorage {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn load_config(&self) -> Option<String> { todo!() }
    pub fn save_config(&self, config: &str) { let _ = config; todo!() }
    pub fn load_playback_config(&self) -> Option<String> { todo!() }
    pub fn save_playback_config(&self, config: &str) { let _ = config; todo!() }
}

/// Kotlin `internal object DataSaverStreamRanking`.
pub mod data_saver_stream_ranking {
    use super::*;
    pub fn order(
        streams: Vec<StreamItem>,
        target_kbps: &dyn Fn(StreamResolutionTier) -> i32,
        runtime_seconds: Option<i64>,
        max_resolution: StreamResolutionTier,
    ) -> Vec<StreamItem> {
        let _ = (streams, target_kbps, runtime_seconds, max_resolution);
        todo!()
    }
}

/// Kotlin `object DataSaverDesktopAccess`.
pub struct DataSaverDesktopAccess {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl DataSaverDesktopAccess {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn stream_list_rules(&self) -> DownloadFilterConfig { todo!() }
    pub fn bitrate_choices(&self, tier: StreamResolutionTier) -> Vec<i32> { let _ = tier; todo!() }
}
