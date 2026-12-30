//! downloads/DownloadFilterSettingsRepository.kt + DownloadFilterSettingsStorage(.desktop).kt + DownloadFilterDesktopAccess.kt

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::core::{storage::profile_key, Core, StateFlow};
use super::data_use_preset::{is_legacy_high, DataUsePreset};
use super::download_filter_models::{DownloadFilterConfig, StreamResolutionTier, StreamSourceType};

pub type LoadFn = Box<dyn Fn() -> Option<String> + Send + Sync>;
pub type SaveFn = Box<dyn Fn(&str) + Send + Sync>;

/// Kotlin `open class FilterConfigStore` (also reused by other areas for their own filter stores).
pub struct FilterConfigStore {
    pub defaults: DownloadFilterConfig,
    pub min_max_size_bytes: i64,
    load: LoadFn,
    save: SaveFn,
    load_legacy: Option<LoadFn>,
    has_loaded: AtomicBool,
    pub ui_state: StateFlow<DownloadFilterConfig>,
}

const MIN_TIER_BITRATE_KBPS: i32 = 500;
const MAX_TIER_BITRATE_KBPS: i32 = 60_000;

impl FilterConfigStore {
    pub fn new(defaults: DownloadFilterConfig, min_max_size_bytes: i64, load: LoadFn, save: SaveFn, load_legacy: Option<LoadFn>) -> Self {
        let ui_state = StateFlow::new(defaults.clone());
        Self { defaults, min_max_size_bytes, load, save, load_legacy, has_loaded: AtomicBool::new(false), ui_state }
    }
    pub fn ensure_loaded(&self) {
        if !self.has_loaded.load(Ordering::SeqCst) {
            self.load_from_disk();
        }
    }
    pub fn on_profile_changed(&self) {
        self.load_from_disk();
    }
    pub fn clear_local_state(&self) {
        self.has_loaded.store(false, Ordering::SeqCst);
        self.ui_state.set(self.defaults.clone());
    }
    pub fn snapshot(&self) -> DownloadFilterConfig {
        self.ensure_loaded();
        self.ui_state.value()
    }
    pub fn set_max_resolution(&self, tier: StreamResolutionTier) {
        let current = self.snapshot();
        if current.max_resolution == tier {
            return;
        }
        self.update(DownloadFilterConfig { max_resolution: tier, ..current });
    }
    pub fn set_source_allowed(&self, source: StreamSourceType, allowed: bool) {
        let mut next = self.snapshot();
        let changed = if allowed { next.allowed_sources.insert(source) } else { next.allowed_sources.remove(&source) };
        if changed {
            self.update(next);
        }
    }
    pub fn set_max_size_bytes(&self, bytes: i64) {
        let current = self.snapshot();
        let clamped = bytes.clamp(self.min_max_size_bytes, DownloadFilterConfig::MAX_MAX_SIZE_BYTES);
        if current.max_size_bytes == clamped {
            return;
        }
        self.update(DownloadFilterConfig { max_size_bytes: clamped, ..current });
    }
    pub fn set_show_unknown_size_streams(&self, enabled: bool) {
        let current = self.snapshot();
        if current.show_unknown_size_streams == enabled {
            return;
        }
        self.update(DownloadFilterConfig { show_unknown_size_streams: enabled, ..current });
    }
    pub fn set_bitrate_limit_enabled(&self, enabled: bool) {
        let current = self.snapshot();
        if current.bitrate_limit_enabled == enabled {
            return;
        }
        self.update(DownloadFilterConfig { bitrate_limit_enabled: enabled, ..current });
    }
    pub fn set_max_bitrate_kbps(&self, kbps: i32) {
        let current = self.snapshot();
        let clamped = kbps.clamp(DownloadFilterConfig::MIN_MAX_BITRATE_KBPS, DownloadFilterConfig::MAX_MAX_BITRATE_KBPS);
        if current.max_bitrate_kbps == clamped {
            return;
        }
        self.update(DownloadFilterConfig { max_bitrate_kbps: clamped, data_use: DataUsePreset::CUSTOM, ..current });
    }
    /// Sets one resolution's bitrate limit; 1080p is `set_max_bitrate_kbps`, the others scale from it until set.
    pub fn set_tier_bitrate_kbps(&self, tier: StreamResolutionTier, kbps: i32) {
        self.ensure_loaded();
        match tier {
            StreamResolutionTier::FHD_1080 | StreamResolutionTier::UNKNOWN => self.set_max_bitrate_kbps(kbps),
            _ => {
                let clamped = kbps.clamp(MIN_TIER_BITRATE_KBPS, MAX_TIER_BITRATE_KBPS);
                let mut next = self.ui_state.value();
                if next.tier_bitrate_kbps(tier) == clamped {
                    return;
                }
                next.bitrate_overrides_kbps.insert(tier, clamped);
                next.data_use = DataUsePreset::CUSTOM;
                self.update(next);
            }
        }
    }
    pub fn set_data_use(&self, preset: DataUsePreset) {
        let current = self.snapshot();
        let next = current.with_data_use(preset);
        if next != current {
            self.update(next);
        }
    }
    pub fn set_scale_bitrate_by_codec(&self, enabled: bool) {
        let current = self.snapshot();
        if current.scale_bitrate_by_codec == enabled {
            return;
        }
        self.update(DownloadFilterConfig { scale_bitrate_by_codec: enabled, ..current });
    }
    pub fn reset_to_defaults(&self) {
        if self.snapshot() != self.defaults {
            self.update(self.defaults.clone());
        }
    }

    fn update(&self, config: DownloadFilterConfig) {
        self.ui_state.set(config.clone());
        self.write(&config);
    }
    fn write(&self, config: &DownloadFilterConfig) {
        if let Ok(payload) = serde_json::to_string(config) {
            (self.save)(&payload);
        }
    }
    fn load_from_disk(&self) {
        self.has_loaded.store(true, Ordering::SeqCst);
        let Some(stored) = (self.load)().filter(|s| !s.trim().is_empty()) else {
            // First load after the split: start from the rules this set was split from.
            let legacy = self
                .load_legacy
                .as_ref()
                .and_then(|load| load())
                .filter(|s| !s.trim().is_empty())
                .and_then(|s| parse(&s));
            self.ui_state.set(legacy.clone().unwrap_or_else(|| self.defaults.clone()));
            if let Some(legacy) = legacy {
                self.write(&legacy);
            }
            return;
        };
        self.ui_state.set(parse(&stored).unwrap_or_else(|| self.defaults.clone()));
    }
}

fn parse(payload: &str) -> Option<DownloadFilterConfig> {
    let mut config: DownloadFilterConfig = serde_json::from_str(payload).ok()?;
    // 480p is no longer offered as a maximum, so a saved one moves up to 720p.
    if config.max_resolution == StreamResolutionTier::SD {
        config.max_resolution = StreamResolutionTier::HD_720;
    }
    // High went from 1.4x to 2x: limits saved at the old High move up to the new one.
    if is_legacy_high(config.data_use, |t| config.tier_bitrate_kbps(t), DownloadFilterConfig::default_tier_bitrate_kbps) {
        config = config.with_data_use(DataUsePreset::HIGH);
    }
    Some(config)
}

/// Kotlin `object DownloadFilterSettingsRepository : FilterConfigStore(DEFAULT, MIN_MAX_SIZE_BYTES, storage load/save)`.
pub type DownloadFilterSettingsRepository = FilterConfigStore;

/// Builds the `DownloadFilterSettingsRepository` instance on `DownloadFilterSettingsStorage`.
pub fn new_download_filter_settings_repository(core: Arc<Core>) -> DownloadFilterSettingsRepository {
    let load = DownloadFilterSettingsStorage::new(core.clone());
    let save = DownloadFilterSettingsStorage::new(core);
    FilterConfigStore::new(
        DownloadFilterConfig::default(),
        DownloadFilterConfig::MIN_MAX_SIZE_BYTES,
        Box::new(move || load.load_config()),
        Box::new(move |payload| save.save_config(payload)),
        None,
    )
}

/// Kotlin `object DownloadFilterSettingsStorage` (expect/actual).
pub struct DownloadFilterSettingsStorage {
    core: Arc<Core>,
}

const STORE: &str = "nuvio_download_filter_settings";
const CONFIG_KEY: &str = "download_filter_config";

impl DownloadFilterSettingsStorage {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    fn key(&self) -> String {
        profile_key(CONFIG_KEY, self.core.app().account.profile_repository.active_profile_id())
    }
    pub fn load_config(&self) -> Option<String> {
        self.core.storage.store(STORE).get_string(&self.key())
    }
    pub fn save_config(&self, payload: &str) {
        self.core.storage.store(STORE).put_string(&self.key(), Some(payload));
    }
}
