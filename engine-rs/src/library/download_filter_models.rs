//! downloads/DownloadFilterModels.kt + DownloadQualityPicker.kt + DownloadFilterSettingsPage.kt (non-UI parts).

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use once_cell::sync::Lazy;
use regex::Regex;

use crate::content::{parse_runtime_minutes, MetaDetails};
use crate::streams::{AddonStreamGroup, StreamItem};
use super::data_use_preset::{effective_preset, DataUsePreset, PRESET_TIERS};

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
    /// The level the current limits match; Custom when they were set per resolution.
    pub fn data_use_preset(&self) -> DataUsePreset {
        effective_preset(self.data_use, |t| self.tier_bitrate_kbps(t), Self::default_tier_bitrate_kbps)
    }
    pub fn with_data_use(&self, preset: DataUsePreset) -> DownloadFilterConfig {
        if preset == DataUsePreset::CUSTOM {
            let mut start = if self.data_use_preset() == preset { self.clone() } else { self.with_data_use(DataUsePreset::BALANCED) };
            start.data_use = preset;
            return start;
        }
        DownloadFilterConfig {
            data_use: preset,
            max_bitrate_kbps: preset.scale(Self::default_tier_bitrate_kbps(StreamResolutionTier::FHD_1080)),
            bitrate_overrides_kbps: PRESET_TIERS
                .iter()
                .filter(|t| **t != StreamResolutionTier::FHD_1080)
                .map(|t| (*t, preset.scale(Self::default_tier_bitrate_kbps(*t))))
                .collect(),
            ..self.clone()
        }
    }
    /// The H.264 bitrate limit for `tier`, before the HEVC / AV1 allowance.
    pub fn tier_bitrate_kbps(&self, tier: StreamResolutionTier) -> i32 {
        match tier {
            StreamResolutionTier::FHD_1080 | StreamResolutionTier::UNKNOWN => self.max_bitrate_kbps,
            _ => self
                .bitrate_overrides_kbps
                .get(&tier)
                .copied()
                .unwrap_or_else(|| (self.max_bitrate_kbps as f64 * Self::resolution_bitrate_factor(tier)) as i32),
        }
    }
    /// Kotlin default `runtimeSeconds = null`.
    pub fn allows(&self, stream: &StreamItem, runtime_seconds: Option<i64>) -> bool {
        let resolution = stream_quality_classifier::resolution_of(stream);
        if resolution != StreamResolutionTier::UNKNOWN && resolution.rank() > self.max_resolution.rank() {
            return false;
        }
        let source = stream_quality_classifier::source_type_of(stream);
        if source != StreamSourceType::UNKNOWN && !self.allowed_sources.contains(&source) {
            return false;
        }
        let size = stream_quality_classifier::size_of(stream);
        match size {
            None => {
                if !self.show_unknown_size_streams {
                    return false;
                }
            }
            Some(size) => {
                if size > self.max_size_bytes {
                    return false;
                }
            }
        }
        if let (true, Some(size), Some(runtime)) = (self.bitrate_limit_enabled, size, runtime_seconds) {
            if runtime > 0
                && stream_quality_classifier::bitrate_kbps(size, runtime)
                    > self.bitrate_ceiling_kbps(resolution, stream_quality_classifier::codec_of(stream))
            {
                return false;
            }
        }
        true
    }
    pub fn bitrate_ceiling_kbps(&self, resolution: StreamResolutionTier, codec: StreamCodec) -> f64 {
        let codec_factor = if self.scale_bitrate_by_codec { codec.bitrate_factor() } else { 1.0 };
        self.tier_bitrate_kbps(resolution) as f64 * codec_factor
    }
    pub fn default_tier_bitrate_kbps(tier: StreamResolutionTier) -> i32 {
        (Self::DEFAULT_MAX_BITRATE_KBPS as f64 * Self::resolution_bitrate_factor(tier)) as i32
    }
    pub fn resolution_bitrate_factor(tier: StreamResolutionTier) -> f64 {
        match tier {
            StreamResolutionTier::SD => 0.35,
            StreamResolutionTier::HD_720 => 0.4,
            StreamResolutionTier::FHD_1080 => 1.0,
            StreamResolutionTier::UHD_4K => 4.5,
            StreamResolutionTier::UNKNOWN => 1.0,
        }
    }
    pub fn resolution_size_factor(tier: StreamResolutionTier) -> f64 {
        match tier {
            StreamResolutionTier::UHD_4K => 2.5,
            _ => 1.0,
        }
    }
}

/// Kotlin `object DownloadRuntimeResolver`.
pub mod download_runtime_resolver {
    use super::*;
    pub fn runtime_seconds(meta: Option<&MetaDetails>, video_id: Option<&str>) -> Option<i64> {
        let meta = meta?;
        let episode_minutes = video_id.and_then(|id| meta.videos.iter().find(|v| v.id == id)).and_then(|v| v.runtime);
        let minutes = episode_minutes
            .filter(|m| *m > 0)
            .or_else(|| parse_runtime_minutes(meta.runtime.as_deref()).filter(|m| *m > 0))?;
        Some(minutes as i64 * 60)
    }
}
pub use download_runtime_resolver as DownloadRuntimeResolver;

/// Kotlin `object StreamQualityClassifier`.
pub mod stream_quality_classifier {
    use super::*;

    pub fn resolution_of(stream: &StreamItem) -> StreamResolutionTier { resolution_of_text(&haystack(stream)) }
    pub fn source_type_of(stream: &StreamItem) -> StreamSourceType { source_type_of_text(&haystack(stream)) }

    /// Detected file size in bytes, or None if no addon reported one.
    pub fn size_of(stream: &StreamItem) -> Option<i64> {
        let raw = stream.client_resolve.as_ref().and_then(|r| r.stream.as_ref()).and_then(|s| s.raw.as_ref());
        stream
            .behavior_hints
            .video_size
            .or_else(|| raw.and_then(|r| r.size))
            .or_else(|| raw.and_then(|r| r.folder_size))
            .or_else(|| stream.debrid_cache_status.as_ref().and_then(|d| d.cached_size))
            .or_else(|| size_in_text(&haystack(stream)))
            .filter(|s| *s > 0)
    }

    /// "💾 24.3 GB" first, then the first plain size; binary units, as add-ons print them.
    pub fn size_in_text(text: &str) -> Option<i64> {
        static MARKED: Lazy<Regex> = Lazy::new(|| re(r"(?i)💾\s*(\d+(?:[.,]\d+)?)\s*(tib|tb|gib|gb|mib|mb)(?-u:\b)"));
        static PLAIN: Lazy<Regex> =
            Lazy::new(|| re(r"(?i)(?:^|[^0-9A-Za-z_.])(\d+(?:[.,]\d+)?)\s*(tib|tb|gib|gb|mib|mb)(?-u:\b)"));
        let found = MARKED.captures(text).or_else(|| PLAIN.captures(text))?;
        let amount: f64 = found[1].replace(',', ".").parse().ok()?;
        let unit = match found[2].to_lowercase().as_str() {
            "tib" | "tb" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
            "gib" | "gb" => 1024.0 * 1024.0 * 1024.0,
            _ => 1024.0 * 1024.0,
        };
        Some((amount * unit) as i64).filter(|s| *s > 0)
    }

    pub fn codec_of(stream: &StreamItem) -> StreamCodec { codec_of_text(&haystack(stream)) }

    /// Average bitrate in kbps for a file of `size_bytes` lasting `runtime_seconds`.
    pub fn bitrate_kbps(size_bytes: i64, runtime_seconds: i64) -> f64 {
        size_bytes as f64 * 8.0 / runtime_seconds as f64 / 1000.0
    }

    pub fn is_hdr(stream: &StreamItem) -> bool { is_hdr_text(&haystack(stream)) }

    pub fn is_hdr_text(text: &str) -> bool {
        static HDR: Lazy<Regex> = Lazy::new(|| re(r"((?-u:\b)hdr10\+?|(?-u:\b)hdr(?-u:\b)|(?-u:\b)hlg(?-u:\b)|dolby[ .-]?vision|(?-u:\b)dv(?-u:\b))"));
        HDR.is_match(text)
    }

    pub fn codec_of_text(text: &str) -> StreamCodec {
        static HEVC: Lazy<Regex> = Lazy::new(|| re(r"(?-u:\b)(x265|h\.?265|hevc)(?-u:\b)"));
        static AV1: Lazy<Regex> = Lazy::new(|| re(r"(?-u:\b)av1(?-u:\b)"));
        static AVC: Lazy<Regex> = Lazy::new(|| re(r"(?-u:\b)(x264|h\.?264|avc)(?-u:\b)"));
        if HEVC.is_match(text) {
            StreamCodec::HEVC
        } else if AV1.is_match(text) {
            StreamCodec::AV1
        } else if AVC.is_match(text) {
            StreamCodec::AVC
        } else {
            StreamCodec::UNKNOWN
        }
    }

    /// The tagged line count of a standard-definition stream, or None.
    pub fn sd_height_of(stream: &StreamItem) -> Option<i32> { sd_height_of_text(&haystack(stream)) }

    pub fn sd_height_of_text(text: &str) -> Option<i32> {
        static SD: Lazy<Regex> = Lazy::new(|| re(r"(576|540|480|360|240)p"));
        SD.captures(text).and_then(|c| c[1].parse().ok())
    }

    // Pixel counts come before words: "1080p UHD BluRay" is a 1080p file.
    pub fn resolution_of_text(text: &str) -> StreamResolutionTier {
        use StreamResolutionTier::*;
        static RULES: Lazy<Vec<(Regex, StreamResolutionTier)>> = Lazy::new(|| {
            vec![
                (re(r"(2160p|(?-u:\b)4320p)"), UHD_4K),
                (re(r"(1080p|1080i)"), FHD_1080),
                (re(r"720p"), HD_720),
                (re(r"(576p|540p|480p|360p|240p)"), SD),
                (re(r"(?-u:\b)(4k|uhd|8k)(?-u:\b)"), UHD_4K),
                (re(r"(?-u:\b)fhd(?-u:\b)"), FHD_1080),
                (re(r"(?-u:\b)hd(?-u:\b)"), HD_720),
                (re(r"((?-u:\b)sd(?-u:\b)|dvdrip|dvdscr)"), SD),
            ]
        });
        RULES.iter().find(|(r, _)| r.is_match(text)).map_or(UNKNOWN, |(_, t)| *t)
    }

    pub fn source_type_of_text(text: &str) -> StreamSourceType {
        use StreamSourceType::*;
        static RULES: Lazy<Vec<(Regex, StreamSourceType)>> = Lazy::new(|| {
            vec![
                (re(r"remux"), REMUX),
                (re(r"(blu-?ray|bluray|(?-u:\b)(bdrip|brrip|bd25|bd50|bdmv)(?-u:\b))"), BLURAY),
                (re(r"(web-?dl|web\.dl|(?-u:\b)(webdl|hdrip)(?-u:\b))"), WEBDL),
                (re(r"(web-?rip|(?-u:\b)(webrip|web)(?-u:\b))"), WEBRIP),
                (re(r"(hdtv|(?-u:\b)(pdtv|dvbrip)(?-u:\b))"), HDTV),
                (re(r"(dvdrip|dvdscr|(?-u:\b)(dvd|xvid)(?-u:\b))"), DVD),
                (re(r"((?-u:\b)cam(?-u:\b)|hdcam|camrip|(?-u:\b)ts(?-u:\b)|telesync|(?-u:\b)tc(?-u:\b)|telecine)"), CAM),
            ]
        });
        RULES.iter().find(|(r, _)| r.is_match(text)).map_or(UNKNOWN, |(_, t)| *t)
    }

    fn re(pattern: &str) -> Regex { Regex::new(pattern).expect("fixed pattern") }

    /// StreamBadgeMatcher.badgeMatchCandidates joined and lowercased.
    fn haystack(stream: &StreamItem) -> String {
        let resolve = stream.client_resolve.as_ref();
        let raw = resolve.and_then(|r| r.stream.as_ref()).and_then(|s| s.raw.as_ref());
        let parsed = raw.and_then(|r| r.parsed.as_ref());
        let values: [Option<String>; 21] = [
            raw.and_then(|r| r.filename.clone()),
            resolve.and_then(|r| r.filename.clone()),
            stream.behavior_hints.filename.clone(),
            stream.debrid_cache_status.as_ref().and_then(|d| d.cached_name.clone()),
            raw.and_then(|r| r.torrent_name.clone()),
            resolve.and_then(|r| r.torrent_name.clone()),
            stream.name.clone(),
            stream.title.clone(),
            stream.description.clone(),
            parsed.and_then(|p| p.raw_title.clone()),
            parsed.and_then(|p| p.parsed_title.clone()),
            parsed.and_then(|p| p.resolution.clone()),
            parsed.and_then(|p| p.quality.clone()),
            parsed.and_then(|p| p.codec.clone()),
            parsed.and_then(|p| p.edition.clone()),
            parsed.map(|p| p.audio.join(" ")),
            parsed.map(|p| p.channels.join(" ")),
            parsed.map(|p| p.hdr.join(" ")),
            parsed.and_then(|p| p.group.clone()),
            stream.source_name.clone(),
            Some(stream.addon_name.clone()),
        ];
        let mut candidates: Vec<String> = Vec::new();
        for value in values.into_iter().flatten() {
            let value = value.split_whitespace().collect::<Vec<_>>().join(" ");
            if !value.is_empty() && !candidates.contains(&value) {
                candidates.push(value);
            }
        }
        if candidates.len() > 1 {
            let all = candidates.join(" ");
            candidates.push(all);
        }
        candidates.join(" ").to_lowercase()
    }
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
        let mut hidden = 0;
        let groups = groups
            .iter()
            .map(|group| {
                let mut kept = group.clone();
                kept.streams.retain(|stream| {
                    let keep = config.allows(stream, runtime_seconds);
                    if !keep {
                        hidden += 1;
                    }
                    keep
                });
                kept
            })
            .collect();
        DownloadFilterResult { groups, hidden_count: hidden }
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
    use super::stream_quality_classifier as classify;

    /// Preference order of tagged SD line counts for the 480p option; None is a file tagged only "SD" / "DVDRip".
    const SD_HEIGHT_PREFERENCE: [Option<i32>; 6] = [Some(480), Some(360), Some(240), None, Some(540), Some(576)];
    pub const ASSUMED_RUNTIME_SECONDS: i64 = 100 * 60;
    /// Below this average bitrate (HEVC; scaled for other codecs) a "4K" file is treated as fake or starved.
    pub const MIN_4K_HEVC_KBPS: f64 = 8_000.0;
    pub const MIN_4K_SHARE_OF_MEDIAN: f64 = 0.5;
    pub const MIN_4K_PEERS: usize = 3;

    struct Candidate {
        option: QualityDownloadOption,
        has_size: bool,
        score: f64,
    }

    /// Kotlin default `isDownloadable = { true }`.
    pub fn pick(
        streams: &[StreamItem],
        config: &DownloadFilterConfig,
        runtime_seconds: Option<i64>,
        is_downloadable: &dyn Fn(&StreamItem) -> bool,
    ) -> Vec<QualityDownloadOption> {
        let runtime = runtime_seconds.filter(|r| *r > 0).unwrap_or(ASSUMED_RUNTIME_SECONDS);
        let downloadable: Vec<&StreamItem> = streams.iter().filter(|s| is_downloadable(s)).collect();
        let mut options: Vec<QualityDownloadOption> =
            PRESET_TIERS.iter().filter_map(|t| pick_for_tier(&downloadable, *t, config, runtime)).collect();
        // A real 4K file is never smaller than the 1080p one offered beside it.
        let fhd_size = options.iter().find(|o| o.tier == StreamResolutionTier::FHD_1080).and_then(|o| o.size_bytes);
        options.retain(|o| {
            !(o.tier == StreamResolutionTier::UHD_4K && matches!((fhd_size, o.size_bytes), (Some(f), Some(s)) if s < f))
        });
        without_surplus_sd(options)
    }

    fn without_surplus_sd(mut options: Vec<QualityDownloadOption>) -> Vec<QualityDownloadOption> {
        let Some(sd_size) = options.iter().find(|o| o.tier == StreamResolutionTier::SD).map(|o| o.size_bytes) else {
            return options;
        };
        let higher: Vec<&QualityDownloadOption> = options.iter().filter(|o| o.tier != StreamResolutionTier::SD).collect();
        let fhd_is_top = higher.first().map(|o| o.tier) == Some(StreamResolutionTier::FHD_1080);
        let smallest_higher = higher.iter().filter_map(|o| o.size_bytes).min();
        let not_smaller = matches!((sd_size, smallest_higher), (Some(s), Some(h)) if s >= h);
        if !fhd_is_top || not_smaller {
            options.retain(|o| o.tier != StreamResolutionTier::SD);
        }
        options
    }

    fn pick4k(streams: &[&StreamItem], tier_config: &DownloadFilterConfig, runtime: i64) -> Option<QualityDownloadOption> {
        let size_only = DownloadFilterConfig { bitrate_limit_enabled: false, ..tier_config.clone() };
        let sized: Vec<Candidate> = streams
            .iter()
            .filter(|s| classify::size_of(s).is_some() && size_only.allows(s, Some(runtime)))
            .map(|s| candidate(s, StreamResolutionTier::UHD_4K, tier_config, runtime))
            .collect();
        let mut sizes: Vec<i64> = sized.iter().filter_map(|c| c.option.size_bytes).collect();
        sizes.sort_unstable();
        let median = (sizes.len() >= MIN_4K_PEERS).then(|| {
            let n = sizes.len();
            if n % 2 == 1 { sizes[n / 2] as f64 } else { (sizes[n / 2 - 1] + sizes[n / 2]) as f64 / 2.0 }
        });
        first_min(
            sized
                .into_iter()
                // The floor scales with the file's codec; an untagged 4K file is assumed HEVC.
                .filter(|c| {
                    c.option.bitrate_kbps.unwrap_or(0) as f64
                        >= MIN_4K_HEVC_KBPS * four_k_codec(c.option.codec).bitrate_factor() / StreamCodec::HEVC.bitrate_factor()
                })
                .filter(|c| median.map_or(true, |m| c.option.size_bytes.unwrap_or(0) as f64 >= m * MIN_4K_SHARE_OF_MEDIAN)),
        )
        .map(|c| c.option)
    }

    /// Kotlin minByOrNull: the first of equals.
    fn first_min(items: impl Iterator<Item = Candidate>) -> Option<Candidate> {
        items.reduce(|best, next| if next.score < best.score { next } else { best })
    }

    fn tier_config(config: &DownloadFilterConfig, tier: StreamResolutionTier) -> DownloadFilterConfig {
        use StreamSourceType::*;
        DownloadFilterConfig {
            max_resolution: tier,
            allowed_sources: [REMUX, BLURAY, WEBDL, WEBRIP, HDTV, DVD, UNKNOWN].into_iter().collect(),
            max_size_bytes: ((config.max_size_bytes as f64 * DownloadFilterConfig::resolution_size_factor(tier)) as i64)
                .max(config.max_size_bytes),
            bitrate_limit_enabled: true,
            ..config.clone()
        }
    }

    fn pick_for_tier(
        streams: &[&StreamItem],
        tier: StreamResolutionTier,
        config: &DownloadFilterConfig,
        runtime: i64,
    ) -> Option<QualityDownloadOption> {
        let tier_config = tier_config(config, tier);
        let of_tier: Vec<&StreamItem> = streams.iter().copied().filter(|s| classify::resolution_of(s) == tier).collect();
        if tier == StreamResolutionTier::UHD_4K {
            return pick4k(&of_tier, &tier_config, runtime);
        }
        // 480p tries each SD line count in preference order.
        let groups: Vec<Vec<&StreamItem>> = if tier != StreamResolutionTier::SD {
            vec![of_tier]
        } else {
            SD_HEIGHT_PREFERENCE
                .iter()
                .filter_map(|height| {
                    let group: Vec<&StreamItem> = of_tier.iter().copied().filter(|s| classify::sd_height_of(s) == *height).collect();
                    (!group.is_empty()).then_some(group)
                })
                .collect()
        };
        groups
            .iter()
            .find_map(|g| pick_within_budget(g, tier, &tier_config, runtime))
            .or_else(|| groups.iter().find_map(|g| pick_over_budget(g, tier, &tier_config, runtime)))
    }

    fn pick_within_budget(
        streams: &[&StreamItem],
        tier: StreamResolutionTier,
        tier_config: &DownloadFilterConfig,
        runtime: i64,
    ) -> Option<QualityDownloadOption> {
        streams
            .iter()
            .filter(|s| tier_config.allows(s, Some(runtime)))
            .map(|s| candidate(s, tier, tier_config, runtime))
            // Kotlin maxWithOrNull: the first of equals.
            .reduce(|best, next| {
                if next.has_size.cmp(&best.has_size).then(next.score.total_cmp(&best.score)).is_gt() { next } else { best }
            })
            .map(|c| c.option)
    }

    fn pick_over_budget(
        streams: &[&StreamItem],
        tier: StreamResolutionTier,
        tier_config: &DownloadFilterConfig,
        runtime: i64,
    ) -> Option<QualityDownloadOption> {
        let size_only = DownloadFilterConfig { bitrate_limit_enabled: false, ..tier_config.clone() };
        first_min(
            streams
                .iter()
                .filter(|s| classify::size_of(s).is_some() && size_only.allows(s, Some(runtime)))
                .map(|s| candidate(s, tier, tier_config, runtime)),
        )
        .map(|c| QualityDownloadOption { over_budget: true, ..c.option })
    }

    fn four_k_codec(codec: StreamCodec) -> StreamCodec {
        if codec == StreamCodec::UNKNOWN { StreamCodec::HEVC } else { codec }
    }

    fn candidate(stream: &StreamItem, tier: StreamResolutionTier, config: &DownloadFilterConfig, runtime: i64) -> Candidate {
        let size = classify::size_of(stream);
        let codec = classify::codec_of(stream);
        let bitrate = size.map(|s| classify::bitrate_kbps(s, runtime));
        let codec_factor = if config.scale_bitrate_by_codec { codec.bitrate_factor() } else { 1.0 };
        Candidate {
            option: QualityDownloadOption {
                tier,
                stream: stream.clone(),
                size_bytes: size,
                bitrate_kbps: bitrate.map(|b| b as i32),
                codec,
                source: classify::source_type_of(stream),
                hdr: classify::is_hdr(stream),
                over_budget: false,
            },
            has_size: size.is_some(),
            // Dividing by the codec factor credits efficient codecs with the quality they deliver.
            score: bitrate.unwrap_or(0.0) / codec_factor,
        }
    }
}
pub use download_quality_picker as DownloadQualityPicker;

/// DownloadFilterSettingsPage.kt `bitrateChoicesKbps`.
pub fn bitrate_choices_kbps(tier: StreamResolutionTier) -> Vec<i32> {
    let mut choices: Vec<i32> = match tier {
        StreamResolutionTier::UHD_4K => (8..=40).step_by(2).map(|v| v * 1_000).chain([25_000, 27_000]).collect(),
        StreamResolutionTier::HD_720 => (2..=16).map(|v| v * 500).collect(),
        _ => (1..=20).map(|v| v * 1_000).collect(),
    };
    choices.sort_unstable();
    choices.dedup();
    choices
}

/// DownloadFilterDesktopAccess.kt (with ReleaseTypeBands.kt): the resolutions the Data use card previews.
pub const PREVIEW_RESOLUTIONS: [StreamResolutionTier; 2] = [StreamResolutionTier::FHD_1080, StreamResolutionTier::UHD_4K];

/// Where each release type (compact, streaming, Blu-ray encode, remux) typically ends at `tier`, in kbps.
pub fn release_bands_kbps(tier: StreamResolutionTier) -> [i32; 4] {
    if tier == StreamResolutionTier::UHD_4K { [10_000, 30_000, 50_000, 90_000] } else { [4_000, 10_000, 20_000, 40_000] }
}

/// Kotlin `DataUsePresetHighTest` and `StreamTextSizeTest`.
#[cfg(test)]
mod preset_and_size_tests {
    use super::*;
    use crate::library::is_legacy_high;

    #[test]
    fn high_doubles_balanced_and_old_high_limits_are_recognised() {
        let defaults = DownloadFilterConfig::default();
        let high = defaults.with_data_use(DataUsePreset::HIGH);
        assert_eq!(high.tier_bitrate_kbps(StreamResolutionTier::FHD_1080), 12_000);
        assert_eq!(high.tier_bitrate_kbps(StreamResolutionTier::UHD_4K), 54_000);
        assert_eq!(high.data_use_preset(), DataUsePreset::HIGH);

        let old_high = DownloadFilterConfig {
            data_use: DataUsePreset::HIGH,
            max_bitrate_kbps: 8_400,
            bitrate_overrides_kbps: BTreeMap::from([
                (StreamResolutionTier::UHD_4K, 37_800),
                (StreamResolutionTier::HD_720, 3_400),
                (StreamResolutionTier::SD, 2_900),
            ]),
            ..defaults.clone()
        };
        let legacy = |config: &DownloadFilterConfig| {
            is_legacy_high(config.data_use, |t| config.tier_bitrate_kbps(t), DownloadFilterConfig::default_tier_bitrate_kbps)
        };
        assert!(legacy(&old_high));
        assert_eq!(old_high.with_data_use(DataUsePreset::HIGH).tier_bitrate_kbps(StreamResolutionTier::FHD_1080), 12_000);
        assert!(!legacy(&high));
        assert!(!legacy(&DownloadFilterConfig { data_use: DataUsePreset::CUSTOM, max_bitrate_kbps: 8_400, ..defaults }));
    }

    #[test]
    fn sizes_written_into_stream_text_are_read() {
        const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
        let size = stream_quality_classifier::size_in_text;
        assert_eq!(size("Film 2160p\n\u{1F464} 4 \u{1F4BE} 24.3 GB"), Some((24.3 * GIB) as i64));
        assert_eq!(size("rip 1.5 gb extra \u{1F4BE} 700 MB"), Some(700 * 1024 * 1024));
        assert_eq!(size("WEB-DL HEVC 1,66 GB group"), Some((1.66 * GIB) as i64));
        assert_eq!(size("DD+ 5.1 Atmos 15 mbps"), None);
        assert_eq!(size("Film 2025 1080p"), None);
    }
}

/// Kotlin `DownloadFilterBitrateTest` and `DownloadQualityPickerTest`.
#[cfg(test)]
mod bitrate_and_picker_tests {
    use super::*;
    use super::download_quality_picker::pick;
    use super::stream_quality_classifier as classify;
    use super::StreamResolutionTier::{FHD_1080, HD_720, SD, UHD_4K};
    use serde_json::json;

    const GB: i64 = 1_000_000_000;
    const MINUTES_90: i64 = 90 * 60;

    fn config() -> DownloadFilterConfig { DownloadFilterConfig::default() }
    fn stream(title: &str, size: i64) -> StreamItem { sized(title, Some(size)) }
    fn sized(title: &str, size: Option<i64>) -> StreamItem {
        serde_json::from_value(json!({"name": title, "url": "https://example.invalid/a.mkv", "addonName": "Test",
            "addonId": "test", "behaviorHints": {"videoSize": size}}))
        .expect("stream")
    }
    fn allows(title: &str, size: i64, runtime: i64) -> bool { config().allows(&stream(title, size), Some(runtime)) }
    fn picked(streams: &[StreamItem], config: &DownloadFilterConfig, runtime: Option<i64>) -> Vec<QualityDownloadOption> {
        pick(streams, config, runtime, &|_| true)
    }
    fn offer(streams: &[StreamItem]) -> Vec<QualityDownloadOption> { picked(streams, &config(), Some(MINUTES_90)) }
    fn tiers(options: &[QualityDownloadOption]) -> Vec<StreamResolutionTier> { options.iter().map(|o| o.tier).collect() }
    fn only(options: Vec<QualityDownloadOption>) -> QualityDownloadOption {
        assert_eq!(options.len(), 1);
        options.into_iter().next().expect("option")
    }
    fn name(option: &QualityDownloadOption) -> &str { option.stream.name.as_deref().unwrap_or("") }

    #[test]
    fn bitrate_limits_follow_length_codec_and_resolution() {
        let huge = stream("Movie.2023.1080p.WEB-DL.H264-GRP", 7_900_000_000);
        let no_limit = DownloadFilterConfig { bitrate_limit_enabled: false, ..config() };
        assert!(no_limit.allows(&huge, Some(MINUTES_90)));
        assert!(!config().allows(&huge, Some(MINUTES_90)));
        assert!(config().allows(&huge, None));
        assert!(config().allows(&huge, Some(0)));
        assert!(!allows("Movie.1080p.WEB-DL.x264", 17 * GB, 0));

        assert!(allows("Movie.1080p.WEB-DL.x264", 3 * GB, MINUTES_90));
        assert!(allows("Epic.1080p.WEB-DL.x264", 6_500_000_000, 3 * 3600));
        assert!(!allows("Short.1080p.WEB-DL.x264", 6_500_000_000, MINUTES_90));

        assert!(!allows("Movie.1080p.WEB-DL.x265.HEVC", 3 * GB, MINUTES_90));
        let unscaled = DownloadFilterConfig { scale_bitrate_by_codec: false, ..config() };
        assert!(unscaled.allows(&stream("Movie.1080p.WEB-DL.x265.HEVC", 3 * GB), Some(MINUTES_90)));

        assert!(allows("Movie.720p.WEB-DL.x264", 1_500_000_000, MINUTES_90));
        assert!(!allows("Movie.720p.WEB-DL.x264", 2 * GB, MINUTES_90));
        assert!((config().bitrate_ceiling_kbps(UHD_4K, StreamCodec::HEVC) - 16_200.0).abs() < 0.001);
        assert!((classify::bitrate_kbps(5_400_000_000, MINUTES_90) - 8_000.0).abs() < 0.001);
    }

    #[test]
    fn per_resolution_limits_scale_until_set() {
        assert_eq!(config().tier_bitrate_kbps(FHD_1080), 6_000);
        assert_eq!(config().tier_bitrate_kbps(HD_720), 2_400);
        assert_eq!(config().tier_bitrate_kbps(UHD_4K), 27_000);
        let custom = DownloadFilterConfig { bitrate_overrides_kbps: BTreeMap::from([(HD_720, 4_000)]), ..config() };
        assert_eq!(custom.tier_bitrate_kbps(HD_720), 4_000);
        assert_eq!(custom.tier_bitrate_kbps(UHD_4K), 27_000);
        let hd = stream("Movie.720p.WEB-DL.x264", 1_575_000_000);
        assert!(!config().allows(&hd, Some(3_600)));
        assert!(custom.allows(&hd, Some(3_600)));
    }

    #[test]
    fn filtering_counts_hidden_streams() {
        let group: AddonStreamGroup = serde_json::from_value(json!({"addonName": "Test", "addonId": "test", "streams": [
            stream("Movie.1080p.WEB-DL.x264", 3 * GB), stream("Movie.1080p.WEB-DL.x264.Bloated", 7_900_000_000),
        ]}))
        .expect("group");
        let result = download_stream_filter::apply(&[group], &config(), Some(MINUTES_90));
        assert_eq!(result.groups[0].streams.len(), 1);
        assert_eq!(result.hidden_count, 1);
    }

    #[test]
    fn text_is_read_for_codec_hdr_and_sd_height() {
        for (text, codec) in [
            ("movie.1080p.web-dl.x265-grp", StreamCodec::HEVC), ("movie 1080p h.265", StreamCodec::HEVC),
            ("movie 1080p hevc", StreamCodec::HEVC), ("movie 1080p av1 opus", StreamCodec::AV1),
            ("movie 1080p x264", StreamCodec::AVC), ("movie 1080p h264", StreamCodec::AVC),
            ("movie 1080p web-dl", StreamCodec::UNKNOWN),
        ] {
            assert_eq!(classify::codec_of_text(text), codec, "{text}");
        }
        for format in ["hdr", "hdr10", "hdr10+", "dolby vision", "dolby.vision", "dv", "hlg"] {
            assert!(classify::is_hdr_text(&format!("movie 2160p {format}")), "{format}");
        }
        for text in ["movie 2160p web-dl x265", "movie 1080p hdrip", "movie 1080p dvd"] {
            assert!(!classify::is_hdr_text(text), "{text}");
        }
        for (text, height) in [("movie 480p web-dl", Some(480)), ("movie 576p", Some(576)), ("movie 360p", Some(360)),
            ("movie dvdrip", None), ("movie 2160p", None)] {
            assert_eq!(classify::sd_height_of_text(text), height, "{text}");
        }
    }

    #[test]
    fn the_runtime_comes_from_the_episode_then_the_title() {
        let meta: MetaDetails = serde_json::from_value(json!({"id": "tt1", "type": "series", "name": "Show", "runtime": "45 min",
            "videos": [{"id": "tt1:1:1", "title": "One", "runtime": 52}, {"id": "tt1:1:2", "title": "Two"}]}))
        .expect("meta");
        let runtime = download_runtime_resolver::runtime_seconds;
        assert_eq!(runtime(Some(&meta), Some("tt1:1:1")), Some(52 * 60));
        assert_eq!(runtime(Some(&meta), Some("tt1:1:2")), Some(45 * 60));
        assert_eq!(runtime(Some(&meta), None), Some(45 * 60));
        assert_eq!(runtime(None, None), None);
        assert_eq!(runtime(Some(&MetaDetails { runtime: None, ..meta.clone() }), Some("tt1:1:2")), None);
    }

    #[test]
    fn tiers_are_offered_highest_first_and_bloated_streams_skipped() {
        let fhd = stream("Movie.1080p.WEB-DL.x264", 3 * GB);
        let hd = stream("Movie.720p.WEB-DL.x264", 1_500_000_000);
        let uhd = stream("Movie.2160p.WEB-DL.x265", 6 * GB);
        assert_eq!(tiers(&offer(&[fhd.clone(), hd.clone()])), [FHD_1080, HD_720]);
        assert_eq!(tiers(&offer(&[hd, uhd, fhd])), [UHD_4K, FHD_1080, HD_720]);
        let options = offer(&[stream("Movie.1080p.WEB-DL.x264.Bloated", 7_900_000_000), stream("Movie.1080p.WEB-DL.x264.Lean", 3 * GB)]);
        assert_eq!(name(&only(options)), "Movie.1080p.WEB-DL.x264.Lean");
        assert!(offer(&[stream("Movie.1080p.BluRay.Remux.x264", 25 * GB)]).is_empty());
        assert_eq!(offer(&[stream("Old.Movie.720p.BluRay.x264", 700_000_000)]).len(), 1);
        let options = offer(&[stream("Movie.1080p.WEB-DL.x264", 3 * GB), stream("Movie.1080p.WEB-DL.x265", 2_200_000_000)]);
        assert_eq!(name(&only(options)), "Movie.1080p.WEB-DL.x265");
        assert_eq!(offer(&[stream("Movie.1080p.BluRay.x264", 3 * GB)]).len(), 1);
        assert!(offer(&[stream("Movie.1080p.HDCAM.x264", GB)]).is_empty());
        assert!(pick(&[stream("Movie.1080p.WEB-DL.x264", 3 * GB)], &config(), Some(MINUTES_90), &|_| false).is_empty());
    }

    #[test]
    fn four_k_keeps_the_size_cap_and_drops_implausible_files() {
        let big = only(offer(&[stream("Movie.2160p.ATVP.WEB-DL.DV.x265", 18 * GB)]));
        assert!(!big.over_budget);
        assert!(offer(&[stream("Movie.2160p.BluRay.Remux.x265", 45 * GB)]).is_empty());

        let mut copies: Vec<StreamItem> =
            (0..10).map(|i| stream(&format!("Show.S01E01.2160p.ATVP.WEB-DL.DV.x265.{i}"), 11 * GB + i * 50_000_000)).collect();
        copies.push(stream("Show.S01E01.2160p.WEB-DL.x265.Tiny", 2_400_000_000));
        assert_eq!(name(&only(picked(&copies, &config(), Some(58 * 60)))), "Show.S01E01.2160p.ATVP.WEB-DL.DV.x265.0");

        let fake = stream("Lucky.S01E01.2160p.WEB-DL.x265.Small", 1_600_000_000);
        let lean = stream("Lucky.S01E01.2160p.ATVP.WEB-DL.DV.x265.A", 9_550_000_000);
        let larger = stream("Lucky.S01E01.2160p.ATVP.WEB-DL.DV.x265.B", 9_880_000_000);
        let runtime = Some(47 * 60 + 30);
        let option = only(picked(&[fake.clone(), larger, lean], &config(), runtime));
        assert_eq!(name(&option), "Lucky.S01E01.2160p.ATVP.WEB-DL.DV.x265.A");
        assert!(picked(&[fake], &config(), runtime).is_empty());

        assert_eq!(offer(&[stream("Movie.2160p.WEB-DL.x265", 6 * GB)]).len(), 1);
        assert!(offer(&[stream("Movie.2160p.WEB-DL.x264", 6 * GB)]).is_empty());
        assert_eq!(offer(&[stream("Movie.2160p.WEB-DL", 6 * GB)]).len(), 1);
        let roomy = DownloadFilterConfig { max_bitrate_kbps: 10_000, ..config() };
        let options = picked(&[stream("Movie.2160p.WEB-DL.x265", 6 * GB), stream("Movie.1080p.BluRay.x264", 6_500_000_000)],
            &roomy, Some(MINUTES_90));
        assert_eq!(tiers(&options), [FHD_1080]);
    }

    #[test]
    fn options_report_size_bitrate_codec_and_over_budget() {
        let smaller = stream("Movie.1080p.WEB-DL.x264.A", 6_500_000_000);
        let option = only(offer(&[stream("Movie.1080p.WEB-DL.x264.B", 7_500_000_000), smaller]));
        assert_eq!(name(&option), "Movie.1080p.WEB-DL.x264.A");
        assert!(option.over_budget);

        assert!(offer(&[sized("Movie.1080p.WEB-DL.x264", None)]).is_empty());
        let allow_unknown = DownloadFilterConfig { show_unknown_size_streams: true, ..config() };
        assert_eq!(picked(&[sized("Movie.1080p.WEB-DL.x264", None)], &allow_unknown, Some(MINUTES_90)).len(), 1);
        let assumed = only(picked(&[stream("Movie.1080p.WEB-DL.x264", 3 * GB)], &config(), None));
        assert_eq!(assumed.bitrate_kbps, Some(4_000));

        let option = only(offer(&[stream("Movie.1080p.WEB-DL.x265", 2_400_000_000)]));
        assert_eq!(option.size_bytes, Some(2_400_000_000));
        assert_eq!(option.bitrate_kbps, Some(3_555));
        assert_eq!(option.codec, StreamCodec::HEVC);
        assert_eq!(option.source, StreamSourceType::WEBDL);
        assert!(only(offer(&[stream("Movie.2160p.WEB-DL.HDR10.x265", 6 * GB)])).hdr);
        assert!(!only(offer(&[stream("Movie.1080p.HDRip.x264", 3 * GB)])).hdr);

        assert!(only(offer(&[stream("Movie.1080p.WEB-DL.x265", 2_700_000_000)])).over_budget);
        let unscaled = DownloadFilterConfig { scale_bitrate_by_codec: false, ..config() };
        let option = only(picked(&[stream("Movie.1080p.WEB-DL.x265", 2_700_000_000)], &unscaled, Some(MINUTES_90)));
        assert_eq!(option.bitrate_kbps, Some(4_000));
    }

    #[test]
    fn a_480p_option_appears_only_under_1080p_and_only_when_smaller() {
        let uhd = stream("Movie.2160p.WEB-DL.x265", 6 * GB);
        let fhd = stream("Movie.1080p.WEB-DL.x264", 3 * GB);
        let hd = stream("Movie.720p.WEB-DL.x264", 1_500_000_000);
        let sd = stream("Movie.480p.WEB-DL.x264", 700_000_000);
        assert_eq!(tiers(&offer(&[fhd.clone(), hd.clone(), sd.clone()])), [FHD_1080, HD_720, SD]);
        assert_eq!(tiers(&offer(&[uhd.clone(), fhd.clone(), hd.clone(), sd.clone()])), [UHD_4K, FHD_1080, HD_720]);
        assert_eq!(tiers(&offer(&[hd.clone(), sd.clone()])), [HD_720]);
        assert!(offer(std::slice::from_ref(&sd)).is_empty());
        let roomy = DownloadFilterConfig { max_bitrate_kbps: 10_000, ..config() };
        let options = picked(&[uhd, stream("Movie.1080p.BluRay.x264", 6_500_000_000), sd.clone()], &roomy, Some(MINUTES_90));
        assert_eq!(tiers(&options), [FHD_1080, SD]);
        let bloated = stream("Movie.480p.WEB-DL.x264", 2 * GB);
        assert_eq!(tiers(&offer(&[fhd.clone(), hd, bloated.clone()])), [FHD_1080, HD_720]);

        let last = |streams: &[StreamItem]| offer(streams).pop().expect("option");
        let sd576 = stream("Movie.576p.WEB-DL.x264", 1_100_000_000);
        let sd360 = stream("Movie.360p.WEB-DL.x264", 400_000_000);
        let untagged = stream("Movie.DVDRip.x264", 800_000_000);
        assert_eq!(name(&last(&[fhd.clone(), sd576.clone(), sd360.clone(), untagged.clone(), sd.clone()])), "Movie.480p.WEB-DL.x264");
        assert_eq!(name(&last(&[fhd.clone(), sd576.clone(), untagged.clone(), sd360.clone()])), "Movie.360p.WEB-DL.x264");
        assert_eq!(name(&last(&[fhd.clone(), sd576.clone(), untagged])), "Movie.DVDRip.x264");
        assert_eq!(name(&last(&[fhd.clone(), sd576])), "Movie.576p.WEB-DL.x264");

        let lean360 = stream("Movie.360p.WEB-DL.x264", 500_000_000);
        let option = last(&[fhd.clone(), bloated.clone(), lean360]);
        assert_eq!(name(&option), "Movie.360p.WEB-DL.x264");
        assert!(!option.over_budget);
        assert!(last(&[fhd, bloated]).over_budget);
    }
}
