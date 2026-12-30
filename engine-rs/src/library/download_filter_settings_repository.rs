//! downloads/DownloadFilterSettingsRepository.kt + DownloadFilterSettingsStorage(.desktop).kt + DownloadFilterDesktopAccess.kt

use std::sync::Arc;

use crate::core::{Core, StateFlow};
use super::data_use_preset::DataUsePreset;
use super::download_filter_models::{DownloadFilterConfig, StreamResolutionTier, StreamSourceType};

pub type LoadFn = Box<dyn Fn() -> Option<String> + Send + Sync>;
pub type SaveFn = Box<dyn Fn(&str) + Send + Sync>;

/// Kotlin `open class FilterConfigStore` (also reused by other areas for their own filter stores).
pub struct FilterConfigStore {
    pub defaults: DownloadFilterConfig,
    pub min_max_size_bytes: i64,
    #[allow(dead_code)]
    load: LoadFn,
    #[allow(dead_code)]
    save: SaveFn,
    #[allow(dead_code)]
    load_legacy: Option<LoadFn>,
    pub ui_state: StateFlow<DownloadFilterConfig>,
}

impl FilterConfigStore {
    pub fn new(defaults: DownloadFilterConfig, min_max_size_bytes: i64, load: LoadFn, save: SaveFn, load_legacy: Option<LoadFn>) -> Self {
        let ui_state = StateFlow::new(defaults.clone());
        Self { defaults, min_max_size_bytes, load, save, load_legacy, ui_state }
    }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn snapshot(&self) -> DownloadFilterConfig { todo!() }
    pub fn set_max_resolution(&self, tier: StreamResolutionTier) { let _ = tier; todo!() }
    pub fn set_source_allowed(&self, source: StreamSourceType, allowed: bool) { let _ = (source, allowed); todo!() }
    pub fn set_max_size_bytes(&self, bytes: i64) { let _ = bytes; todo!() }
    pub fn set_show_unknown_size_streams(&self, enabled: bool) { let _ = enabled; todo!() }
    pub fn set_bitrate_limit_enabled(&self, enabled: bool) { let _ = enabled; todo!() }
    pub fn set_max_bitrate_kbps(&self, kbps: i32) { let _ = kbps; todo!() }
    pub fn set_tier_bitrate_kbps(&self, tier: StreamResolutionTier, kbps: i32) { let _ = (tier, kbps); todo!() }
    pub fn set_data_use(&self, preset: DataUsePreset) { let _ = preset; todo!() }
    pub fn set_scale_bitrate_by_codec(&self, enabled: bool) { let _ = enabled; todo!() }
    pub fn reset_to_defaults(&self) { todo!() }
}

/// Kotlin `object DownloadFilterSettingsRepository : FilterConfigStore(DEFAULT, MIN_MAX_SIZE_BYTES, storage load/save)`.
pub type DownloadFilterSettingsRepository = FilterConfigStore;

/// Builds the `DownloadFilterSettingsRepository` instance on `DownloadFilterSettingsStorage` (store/keys from the Kotlin).
pub fn new_download_filter_settings_repository(core: Arc<Core>) -> DownloadFilterSettingsRepository {
    // Stage 2: load/save go through DownloadFilterSettingsStorage. Must not panic: called from Service::new.
    let _ = core;
    FilterConfigStore::new(
        DownloadFilterConfig::default(),
        DownloadFilterConfig::MIN_MAX_SIZE_BYTES,
        Box::new(|| None),
        Box::new(|_| {}),
        None,
    )
}

/// Kotlin `object DownloadFilterSettingsStorage` (expect/actual).
pub struct DownloadFilterSettingsStorage {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl DownloadFilterSettingsStorage {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn load_config(&self) -> Option<String> { todo!() }
    pub fn save_config(&self, payload: &str) { let _ = payload; todo!() }
}
