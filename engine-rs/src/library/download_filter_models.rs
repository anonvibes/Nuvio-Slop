//! downloads/DownloadFilterModels.kt + DownloadQualityPicker.kt + DownloadFilterSettingsPage.kt (non-UI parts).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::content::MetaDetails;
use crate::streams::{AddonStreamGroup, StreamItem};
use super::data_use_preset::DataUsePreset;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DownloadStreamFilterMode {
    #[default]
    BEST_QUALITY,
    DATA_SAVER,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum StreamResolutionTier {
    SD,
    HD_720,
    FHD_1080,
    UHD_4K,
    UNKNOWN,
}

impl StreamResolutionTier {
    pub fn rank(self) -> i32 {
        match self {
            StreamResolutionTier::SD => 1,
            StreamResolutionTier::HD_720 => 2,
            StreamResolutionTier::FHD_1080 => 3,
            StreamResolutionTier::UHD_4K => 4,
            StreamResolutionTier::UNKNOWN => 0,
        }
    }
    /// Kotlin `entries`, in declaration order.
    pub const ENTRIES: [StreamResolutionTier; 5] = [
        StreamResolutionTier::SD,
        StreamResolutionTier::HD_720,
        StreamResolutionTier::FHD_1080,
        StreamResolutionTier::UHD_4K,
        StreamResolutionTier::UNKNOWN,
    ];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum StreamSourceType {
    REMUX,
    BLURAY,
    WEBDL,
    WEBRIP,
    HDTV,
    DVD,
    CAM,
    UNKNOWN,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StreamCodec {
    AVC,
    HEVC,
    AV1,
    UNKNOWN,
}

impl StreamCodec {
    pub fn bitrate_factor(self) -> f64 {
        match self {
            StreamCodec::AVC => 1.0,
            StreamCodec::HEVC => 0.6,
            StreamCodec::AV1 => 0.5,
            StreamCodec::UNKNOWN => 1.0,
        }
    }
}

fn default_max_resolution() -> StreamResolutionTier { StreamResolutionTier::FHD_1080 }
fn default_allowed_sources() -> BTreeSet<StreamSourceType> { DownloadFilterConfig::default_allowed_sources() }
fn default_max_size_bytes() -> i64 { DownloadFilterConfig::DEFAULT_MAX_SIZE_BYTES }
fn default_true() -> bool { true }
fn default_max_bitrate_kbps() -> i32 { DownloadFilterConfig::DEFAULT_MAX_BITRATE_KBPS }

/// Serialized with `encodeDefaults = true` (FilterConfigStore's Json), so every field is written.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadFilterConfig {
    #[serde(default = "default_max_resolution")]
    pub max_resolution: StreamResolutionTier,
    #[serde(default = "default_allowed_sources")]
    pub allowed_sources: BTreeSet<StreamSourceType>,
    #[serde(default = "default_max_size_bytes")]
    pub max_size_bytes: i64,
    #[serde(default)]
    pub show_unknown_size_streams: bool,
    #[serde(default = "default_true")]
    pub bitrate_limit_enabled: bool,
    #[serde(default = "default_max_bitrate_kbps")]
    pub max_bitrate_kbps: i32,
    #[serde(default = "default_true")]
    pub scale_bitrate_by_codec: bool,
    #[serde(default)]
    pub bitrate_overrides_kbps: BTreeMap<StreamResolutionTier, i32>,
    #[serde(default)]
    pub data_use: DataUsePreset,
}

impl Default for DownloadFilterConfig {
    fn default() -> Self {
        Self {
            max_resolution: default_max_resolution(),
            allowed_sources: default_allowed_sources(),
            max_size_bytes: Self::DEFAULT_MAX_SIZE_BYTES,
            show_unknown_size_streams: false,
            bitrate_limit_enabled: true,
            max_bitrate_kbps: Self::DEFAULT_MAX_BITRATE_KBPS,
            scale_bitrate_by_codec: true,
            bitrate_overrides_kbps: BTreeMap::new(),
            data_use: DataUsePreset::BALANCED,
        }
    }
}

impl DownloadFilterConfig {
    pub const MIN_MAX_SIZE_BYTES: i64 = 3 * 1024 * 1024 * 1024;
    pub const MAX_MAX_SIZE_BYTES: i64 = 20 * 1024 * 1024 * 1024;
    pub const DEFAULT_MAX_SIZE_BYTES: i64 = 15 * 1024 * 1024 * 1024;
    pub const DEFAULT_MAX_BITRATE_KBPS: i32 = 6_000;
    pub const MIN_MAX_BITRATE_KBPS: i32 = 1_000;
    pub const MAX_MAX_BITRATE_KBPS: i32 = 20_000;

    /// Kotlin `DEFAULT_ALLOWED_SOURCES`.
    pub fn default_allowed_sources() -> BTreeSet<StreamSourceType> {
        [StreamSourceType::WEBDL, StreamSourceType::WEBRIP].into_iter().collect()
    }
    pub fn data_use_preset(&self) -> DataUsePreset { todo!() }
    pub fn with_data_use(&self, preset: DataUsePreset) -> DownloadFilterConfig { let _ = preset; todo!() }
    pub fn tier_bitrate_kbps(&self, tier: StreamResolutionTier) -> i32 { let _ = tier; todo!() }
    /// Kotlin default `runtimeSeconds = null`.
    pub fn allows(&self, stream: &StreamItem, runtime_seconds: Option<i64>) -> bool { let _ = (stream, runtime_seconds); todo!() }
    pub fn bitrate_ceiling_kbps(&self, resolution: StreamResolutionTier, codec: StreamCodec) -> f64 { let _ = (resolution, codec); todo!() }
    pub fn default_tier_bitrate_kbps(tier: StreamResolutionTier) -> i32 { let _ = tier; todo!() }
    pub fn resolution_bitrate_factor(tier: StreamResolutionTier) -> f64 { let _ = tier; todo!() }
    pub fn resolution_size_factor(tier: StreamResolutionTier) -> f64 { let _ = tier; todo!() }
}

/// Kotlin `object DownloadRuntimeResolver`.
pub mod download_runtime_resolver {
    use super::*;
    pub fn runtime_seconds(meta: Option<&MetaDetails>, video_id: Option<&str>) -> Option<i64> { let _ = (meta, video_id); todo!() }
}
pub use download_runtime_resolver as DownloadRuntimeResolver;

/// Kotlin `object StreamQualityClassifier`.
pub mod stream_quality_classifier {
    use super::*;
    pub fn resolution_of(stream: &StreamItem) -> StreamResolutionTier { let _ = stream; todo!() }
    pub fn source_type_of(stream: &StreamItem) -> StreamSourceType { let _ = stream; todo!() }
    pub fn size_of(stream: &StreamItem) -> Option<i64> { let _ = stream; todo!() }
    pub fn codec_of(stream: &StreamItem) -> StreamCodec { let _ = stream; todo!() }
    pub fn bitrate_kbps(size_bytes: i64, runtime_seconds: i64) -> f64 { let _ = (size_bytes, runtime_seconds); todo!() }
    pub fn is_hdr(stream: &StreamItem) -> bool { let _ = stream; todo!() }
    pub fn sd_height_of(stream: &StreamItem) -> Option<i32> { let _ = stream; todo!() }
}
pub use stream_quality_classifier as StreamQualityClassifier;

#[derive(Clone, Debug, PartialEq)]
pub struct DownloadFilterResult {
    pub groups: Vec<AddonStreamGroup>,
    pub hidden_count: i32,
}

/// Kotlin `object DownloadStreamFilter`.
pub mod download_stream_filter {
    use super::*;
    /// Kotlin default `runtimeSeconds = null`.
    pub fn apply(groups: &[AddonStreamGroup], config: &DownloadFilterConfig, runtime_seconds: Option<i64>) -> DownloadFilterResult {
        let _ = (groups, config, runtime_seconds);
        todo!()
    }
}
pub use download_stream_filter as DownloadStreamFilter;

// ---- DownloadQualityPicker.kt ----

#[derive(Clone, Debug, PartialEq)]
pub struct QualityDownloadOption {
    pub tier: StreamResolutionTier,
    pub stream: StreamItem,
    pub size_bytes: Option<i64>,
    pub bitrate_kbps: Option<i32>,
    pub codec: StreamCodec,
    pub source: StreamSourceType,
    pub hdr: bool,
    pub over_budget: bool,
}

/// Kotlin `object DownloadQualityPicker`.
pub mod download_quality_picker {
    use super::*;
    pub const ASSUMED_RUNTIME_SECONDS: i64 = 100 * 60;
    /// Kotlin default `isDownloadable = { true }`.
    pub fn pick(
        streams: &[StreamItem],
        config: &DownloadFilterConfig,
        runtime_seconds: Option<i64>,
        is_downloadable: &dyn Fn(&StreamItem) -> bool,
    ) -> Vec<QualityDownloadOption> {
        let _ = (streams, config, runtime_seconds, is_downloadable);
        todo!()
    }
}
pub use download_quality_picker as DownloadQualityPicker;

/// DownloadFilterSettingsPage.kt `bitrateChoicesKbps`.
pub fn bitrate_choices_kbps(tier: StreamResolutionTier) -> Vec<i32> { let _ = tier; todo!() }
