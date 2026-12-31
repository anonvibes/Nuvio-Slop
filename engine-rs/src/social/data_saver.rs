//! Kotlin features/datasaver/* (PlaybackRepository, SettingsRepository, Storage, StreamRanking,
//! ListFilter, DesktopAccess).

use std::ops::Deref;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::storage::profile_key;
use crate::core::{Core, StateFlow};
use crate::library::{
    bitrate_choices_kbps, effective_preset, is_legacy_high, DataUsePreset, DownloadFilterConfig,
    FilterConfigStore, StreamResolutionTier, PRESET_TIERS, SETTING_TIERS,
};
use crate::streams::StreamItem;

/// Kotlin store name used by DataSaverSettingsStorage.desktop.kt.
pub const DATA_SAVER_STORE: &str = "nuvio_data_saver_settings";
const CONFIG_KEY: &str = "data_saver_config";
const PLAYBACK_KEY: &str = "data_saver_playback";

/// How far over its resolution's target a file can be and still show in the Data Saver list.
pub const DATA_SAVER_LIST_HEADROOM: f64 = 1.5;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DataSaverPlaybackConfig {
    pub enabled: bool,
    /// The 1080p target (named before there was one per resolution, kept so saved values load).
    pub target_bitrate_kbps: i32,
    pub uhd_target_kbps: i32,
    pub hd_target_kbps: i32,
    pub sd_target_kbps: i32,
    pub data_use: DataUsePreset,
}

impl Default for DataSaverPlaybackConfig {
    /// Kotlin defaults: DEFAULT_DATA_USE (LOW, x0.67) applied to the balanced targets, to 100 kbps.
    fn default() -> Self {
        Self {
            enabled: false,
            target_bitrate_kbps: 4_000,
            uhd_target_kbps: 16_800,
            hd_target_kbps: 2_000,
            sd_target_kbps: 1_000,
            data_use: Self::DEFAULT_DATA_USE,
        }
    }
}

impl DataSaverPlaybackConfig {
    pub const DEFAULT_DATA_USE: DataUsePreset = DataUsePreset::LOW;
    /// Netflix's average for 1080p.
    pub const BALANCED_TARGET_BITRATE_KBPS: i32 = 6_000;
    pub const BALANCED_UHD_TARGET_KBPS: i32 = 25_000;
    pub const BALANCED_HD_TARGET_KBPS: i32 = 3_000;
    pub const BALANCED_SD_TARGET_KBPS: i32 = 1_500;
    pub const MIN_TARGET_BITRATE_KBPS: i32 = 500;
    pub const MAX_TARGET_BITRATE_KBPS: i32 = 40_000;

    /// The Balanced target for `tier`, which every level scales from.
    pub fn balanced_target_for(tier: StreamResolutionTier) -> i32 {
        match tier {
            StreamResolutionTier::UHD_4K => Self::BALANCED_UHD_TARGET_KBPS,
            StreamResolutionTier::HD_720 => Self::BALANCED_HD_TARGET_KBPS,
            StreamResolutionTier::SD => Self::BALANCED_SD_TARGET_KBPS,
            StreamResolutionTier::FHD_1080 | StreamResolutionTier::UNKNOWN => Self::BALANCED_TARGET_BITRATE_KBPS,
        }
    }

    /// The level the current targets match; Custom when they were set per resolution.
    pub fn data_use_preset(&self) -> DataUsePreset {
        effective_preset(self.data_use, |t| self.target_for(t), Self::balanced_target_for)
    }

    /// Every resolution's target set to `preset`'s level. Custom starts from the Balanced targets,
    /// unless the targets are already Custom, which are kept.
    pub fn with_data_use(&self, preset: DataUsePreset) -> Self {
        if preset == DataUsePreset::CUSTOM {
            let mut start =
                if self.data_use_preset() == preset { self.clone() } else { self.with_data_use(DataUsePreset::BALANCED) };
            start.data_use = preset;
            return start;
        }
        let mut config = Self { data_use: preset, ..self.clone() };
        for tier in PRESET_TIERS {
            config = config.with_target(tier, preset.scale(Self::balanced_target_for(tier)));
        }
        config
    }

    pub fn target_for(&self, tier: StreamResolutionTier) -> i32 {
        match tier {
            StreamResolutionTier::UHD_4K => self.uhd_target_kbps,
            StreamResolutionTier::HD_720 => self.hd_target_kbps,
            StreamResolutionTier::SD => self.sd_target_kbps,
            StreamResolutionTier::FHD_1080 | StreamResolutionTier::UNKNOWN => self.target_bitrate_kbps,
        }
    }

    pub fn with_target(&self, tier: StreamResolutionTier, kbps: i32) -> Self {
        let mut next = self.clone();
        match tier {
            StreamResolutionTier::UHD_4K => next.uhd_target_kbps = kbps,
            StreamResolutionTier::HD_720 => next.hd_target_kbps = kbps,
            StreamResolutionTier::SD => next.sd_target_kbps = kbps,
            StreamResolutionTier::FHD_1080 | StreamResolutionTier::UNKNOWN => next.target_bitrate_kbps = kbps,
        }
        next
    }

    /// Kotlin `DataSaverPlaybackConfig.listFilter(base)` (DataSaverListFilter.kt).
    pub fn list_filter(&self, base: DownloadFilterConfig) -> DownloadFilterConfig {
        let limit = |tier| (self.target_for(tier) as f64 * DATA_SAVER_LIST_HEADROOM) as i32;
        DownloadFilterConfig {
            bitrate_limit_enabled: true,
            max_bitrate_kbps: limit(StreamResolutionTier::FHD_1080),
            bitrate_overrides_kbps: PRESET_TIERS
                .iter()
                .copied()
                .filter(|t| *t != StreamResolutionTier::FHD_1080)
                .map(|t| (t, limit(t)))
                .collect(),
            ..base
        }
    }
}

pub struct DataSaverPlaybackRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<DataSaverPlaybackConfig>,
    has_loaded: AtomicBool,
}

impl DataSaverPlaybackRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(DataSaverPlaybackConfig::default()), has_loaded: AtomicBool::new(false) }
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
        self.ui_state.set(DataSaverPlaybackConfig::default());
    }
    pub fn snapshot(&self) -> DataSaverPlaybackConfig {
        self.ensure_loaded();
        self.ui_state.value()
    }
    /// The targets auto-pick should aim for, or None while Data Saver is off.
    pub fn active_targets(&self) -> Option<DataSaverPlaybackConfig> {
        Some(self.snapshot()).filter(|c| c.enabled)
    }
    pub fn set_enabled(&self, enabled: bool) {
        let current = self.snapshot();
        if current.enabled == enabled {
            return;
        }
        self.update(DataSaverPlaybackConfig { enabled, ..current });
    }
    pub fn set_target_kbps(&self, tier: StreamResolutionTier, kbps: i32) {
        let current = self.snapshot();
        let clamped = kbps.clamp(
            DataSaverPlaybackConfig::MIN_TARGET_BITRATE_KBPS,
            DataSaverPlaybackConfig::MAX_TARGET_BITRATE_KBPS,
        );
        if current.target_for(tier) == clamped {
            return;
        }
        let mut next = current.with_target(tier, clamped);
        next.data_use = DataUsePreset::CUSTOM;
        self.update(next);
    }
    /// Sets every resolution's target to `preset`'s level, or marks them Custom to edit one by one.
    pub fn set_data_use(&self, preset: DataUsePreset) {
        let current = self.snapshot();
        let next = current.with_data_use(preset);
        if next != current {
            self.update(next);
        }
    }
    /// Back to the default targets; the switch stays as it is.
    pub fn reset_targets(&self) {
        let enabled = self.snapshot().enabled;
        self.update(DataSaverPlaybackConfig { enabled, ..Default::default() });
    }

    fn update(&self, config: DataSaverPlaybackConfig) {
        self.ui_state.set(config.clone());
        if let Ok(payload) = serde_json::to_string(&config) {
            DataSaverSettingsStorage::new(self.core.clone()).save_playback_config(&payload);
        }
    }

    fn load_from_disk(&self) {
        self.has_loaded.store(true, Ordering::SeqCst);
        let stored = DataSaverSettingsStorage::new(self.core.clone())
            .load_playback_config()
            .filter(|s| !s.trim().is_empty());
        self.ui_state.set(stored.and_then(|p| parse_playback_config(&p)).unwrap_or_default());
    }
}

fn parse_playback_config(payload: &str) -> Option<DataSaverPlaybackConfig> {
    let config: DataSaverPlaybackConfig = serde_json::from_str(payload).ok()?;
    // High went from 1.4x to 2x: targets saved at the old High move up to the new one.
    if is_legacy_high(config.data_use, |t| config.target_for(t), DataSaverPlaybackConfig::balanced_target_for) {
        Some(config.with_data_use(DataUsePreset::HIGH))
    } else {
        Some(config)
    }
}

/// Kotlin `object DataSaverSettingsRepository : FilterConfigStore(...)`: the Data Saver stream-list
/// rules. All the FilterConfigStore methods are reached through `Deref`.
pub struct DataSaverSettingsRepository {
    store: FilterConfigStore,
}

impl DataSaverSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        // Data Saver is about smaller files, so it keeps the tighter 8 GB cap the shared rules had.
        let defaults = DownloadFilterConfig {
            max_resolution: StreamResolutionTier::FHD_1080,
            max_size_bytes: 8 * 1024 * 1024 * 1024,
            ..Default::default()
        };
        let load_core = core.clone();
        let save_core = core.clone();
        let legacy_core = core;
        Self {
            store: FilterConfigStore::new(
                defaults,
                1024 * 1024 * 1024,
                Box::new(move || DataSaverSettingsStorage::new(load_core.clone()).load_config()),
                Box::new(move |config: &str| DataSaverSettingsStorage::new(save_core.clone()).save_config(config)),
                Some(Box::new(move || legacy_core.app().library.download_filter_settings_storage.load_config())),
            ),
        }
    }
}

impl Deref for DataSaverSettingsRepository {
    type Target = FilterConfigStore;
    fn deref(&self) -> &FilterConfigStore {
        &self.store
    }
}

/// Kotlin `DataSaverSettingsStorage` (desktop: `DesktopStorage.store(..)`).
pub struct DataSaverSettingsStorage {
    core: Arc<Core>,
}

impl DataSaverSettingsStorage {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    fn key(&self, base: &str) -> String {
        profile_key(base, self.core.app().account.profile_repository.active_profile_id())
    }
    pub fn load_config(&self) -> Option<String> {
        self.core.storage.store(DATA_SAVER_STORE).get_string(&self.key(CONFIG_KEY))
    }
    pub fn save_config(&self, config: &str) {
        self.core.storage.store(DATA_SAVER_STORE).put_string(&self.key(CONFIG_KEY), Some(config));
    }
    pub fn load_playback_config(&self) -> Option<String> {
        self.core.storage.store(DATA_SAVER_STORE).get_string(&self.key(PLAYBACK_KEY))
    }
    pub fn save_playback_config(&self, config: &str) {
        self.core.storage.store(DATA_SAVER_STORE).put_string(&self.key(PLAYBACK_KEY), Some(config));
    }
}

/// Kotlin `internal object DataSaverStreamRanking`.
pub mod data_saver_stream_ranking {
    use super::*;
    use crate::library::{download_quality_picker, stream_quality_classifier};

    pub fn order(
        streams: Vec<StreamItem>,
        target_kbps: &dyn Fn(StreamResolutionTier) -> i32,
        runtime_seconds: Option<i64>,
        max_resolution: StreamResolutionTier,
    ) -> Vec<StreamItem> {
        let runtime = runtime_seconds.filter(|s| *s > 0).unwrap_or(download_quality_picker::ASSUMED_RUNTIME_SECONDS);
        // (resolution rank, no size, distance from target, size, stream)
        let mut ranked: Vec<(i32, bool, f64, i64, StreamItem)> = streams
            .into_iter()
            .filter_map(|stream| {
                let tier = stream_quality_classifier::resolution_of(&stream);
                if tier == StreamResolutionTier::UNKNOWN || tier.rank() > max_resolution.rank() {
                    return None;
                }
                let size = stream_quality_classifier::size_of(&stream);
                let distance = match size {
                    Some(size) => {
                        let kbps = stream_quality_classifier::bitrate_kbps(size, runtime);
                        let codec_target =
                            target_kbps(tier) as f64 * stream_quality_classifier::codec_of(&stream).bitrate_factor();
                        (kbps - codec_target).abs()
                    }
                    None => 0.0,
                };
                Some((tier.rank(), size.is_none(), distance, size.unwrap_or(0), stream))
            })
            .collect();
        // Stable sort: equal entries keep their original order.
        ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.total_cmp(&b.2)).then(a.3.cmp(&b.3)));
        ranked.into_iter().map(|r| r.4).collect()
    }
}

/// Kotlin `object DataSaverDesktopAccess`.
pub struct DataSaverDesktopAccess {
    core: Arc<Core>,
}

impl DataSaverDesktopAccess {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    /// The rules the streams list uses in Data Saver mode.
    pub fn stream_list_rules(&self) -> DownloadFilterConfig {
        let app = self.core.app();
        app.social
            .data_saver_playback_repository
            .snapshot()
            .list_filter(app.social.data_saver_settings_repository.snapshot())
    }
    /// The resolutions the settings pages offer, highest first: 4K, 1080p, 720p.
    pub fn setting_resolutions(&self) -> &'static [StreamResolutionTier] {
        &SETTING_TIERS
    }
    /// The bitrate choices offered for `tier`, in kbps, as on mobile.
    pub fn bitrate_choices(&self, tier: StreamResolutionTier) -> Vec<i32> {
        bitrate_choices_kbps(tier)
    }
}

/// Ports of DataSaverStreamRankingTest and the playback half of DataUsePresetTest.
#[cfg(test)]
mod tests {
    use super::*;

    fn balanced() -> DataSaverPlaybackConfig {
        DataSaverPlaybackConfig { enabled: true, ..Default::default() }.with_data_use(DataUsePreset::BALANCED)
    }

    /// A stream whose file averages `mbps` over an hour.
    fn stream(title: &str, mbps: f64) -> StreamItem {
        let party: crate::social::PartyStream = serde_json::from_value(serde_json::json!({
            "media_key": "movie|tt1||",
            "url": format!("https://example.com/{title}.mkv"),
            "name": title,
            "addon_name": "Test",
            "addon_id": "test",
            "video_size": (mbps * 1_000_000.0 / 8.0 * 3_600.0) as i64,
        }))
        .unwrap();
        party.to_stream_item()
    }

    fn order(streams: &[StreamItem], max: StreamResolutionTier) -> Vec<Option<String>> {
        let targets = balanced();
        data_saver_stream_ranking::order(streams.to_vec(), &|tier| targets.target_for(tier), Some(3_600), max)
            .into_iter()
            .map(|s| s.name)
            .collect()
    }

    fn names(streams: &[&StreamItem]) -> Vec<Option<String>> {
        streams.iter().map(|s| s.name.clone()).collect()
    }

    #[test]
    fn a_level_scales_every_resolution_and_is_recognised_again() {
        let defaults = DataSaverPlaybackConfig::default();
        assert_eq!(defaults.data_use_preset(), DataUsePreset::LOW);
        assert_eq!(defaults.with_data_use(DataUsePreset::LOW), defaults);
        assert_eq!(defaults.target_for(StreamResolutionTier::FHD_1080), 4_000);
        assert_eq!(defaults.target_for(StreamResolutionTier::HD_720), 2_000);
        let edited = defaults.with_target(StreamResolutionTier::HD_720, 4_000);
        assert_eq!(edited.data_use_preset(), DataUsePreset::CUSTOM);
        assert_eq!(edited.with_data_use(DataUsePreset::CUSTOM).target_for(StreamResolutionTier::HD_720), 4_000);
        let custom = defaults.with_data_use(DataUsePreset::CUSTOM);
        assert_eq!(custom.target_for(StreamResolutionTier::FHD_1080), 6_000);
        assert_eq!(custom.target_for(StreamResolutionTier::HD_720), 3_000);
        // The 480p value has no setting, so it never makes a level Custom.
        assert_eq!(balanced().with_target(StreamResolutionTier::SD, 4_000).data_use_preset(), DataUsePreset::BALANCED);
    }

    #[test]
    fn the_list_hides_files_well_over_their_target() {
        let rules = balanced().list_filter(DownloadFilterConfig { bitrate_limit_enabled: false, ..Default::default() });
        assert!(rules.bitrate_limit_enabled);
        assert_eq!(rules.tier_bitrate_kbps(StreamResolutionTier::FHD_1080), 9_000);
        assert_eq!(rules.tier_bitrate_kbps(StreamResolutionTier::HD_720), 4_500);
    }

    #[test]
    fn picks_the_file_closest_to_the_target() {
        let max = StreamResolutionTier::FHD_1080;
        let remux = stream("Movie.1080p.BluRay.REMUX.x264", 30.0);
        let near = stream("Movie.1080p.WEB-DL.x264", 6.5);
        let small = stream("Movie.1080p.WEB-DL.x264.Small", 2.0);
        assert_eq!(order(&[remux.clone(), near.clone(), small.clone()], max), names(&[&near, &small, &remux]));
        // HEVC is held to a lower target than H.264.
        let hevc = stream("Movie.1080p.WEB-DL.x265", 3.6);
        let hevc_big = stream("Movie.1080p.WEB-DL.x265.Big", 6.0);
        assert_eq!(order(&[hevc_big.clone(), hevc.clone()], max), names(&[&hevc, &hevc_big]));
    }

    #[test]
    fn prefers_the_maximum_resolution_and_leaves_out_higher_and_untagged_files() {
        let uhd = stream("Movie.2160p.WEB-DL.x265", 6.0);
        let untagged = stream("Movie.WEB-DL.x264", 6.0);
        let sd = stream("Movie.480p.WEB-DL.x264", 2.0);
        let hd = stream("Movie.720p.WEB-DL.x264", 6.0);
        let fhd = stream("Movie.1080p.WEB-DL.x264", 12.0);
        let all = [uhd, untagged, sd.clone(), hd.clone(), fhd.clone()];
        assert_eq!(order(&all, StreamResolutionTier::FHD_1080), names(&[&fhd, &hd, &sd]));
        assert_eq!(order(&all, StreamResolutionTier::HD_720), names(&[&hd, &sd]));
    }

    #[test]
    fn files_without_a_size_come_after_sized_ones() {
        let mut unsized_stream = stream("Movie.1080p.WEB-DL", 1.0);
        unsized_stream.behavior_hints.video_size = None;
        let sized = stream("Movie.1080p.WEB-DL.x264", 20.0);
        let out = order(&[unsized_stream.clone(), sized.clone()], StreamResolutionTier::FHD_1080);
        assert_eq!(out, names(&[&sized, &unsized_stream]));
    }
}

#[cfg(test)]
#[path = "data_saver_tests.rs"]
mod ported_tests;
