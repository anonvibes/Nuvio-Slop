//! Port of DebridSettings.kt and DebridStreamFormatterDefaults.kt.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use super::{DebridProviderCapability, DebridProviders, DebridServiceCredential};

pub struct DebridStreamFormatterDefaults;
impl DebridStreamFormatterDefaults {
    pub const NAME_TEMPLATE: &'static str = "{stream.resolution::exists[\"{stream.resolution} \"||\"\"]}{service.shortName::exists[\"{service.shortName}\"||\"Cloud\"]} Instant";
    pub const DESCRIPTION_TEMPLATE: &'static str = "";
    pub const LEGACY_NAME_TEMPLATE: &'static str = "{stream.resolution::=2160p[\"4K \"||\"\"]}{stream.resolution::=1440p[\"QHD \"||\"\"]}{stream.resolution::=1080p[\"FHD \"||\"\"]}{stream.resolution::=720p[\"HD \"||\"\"]}{service.shortName::exists[\"{service.shortName} \"||\"Debrid \"]}{service.cached::istrue[\"Ready\"||\"Not Ready\"]}";
    pub const LEGACY_DESCRIPTION_TEMPLATE: &'static str = "{stream.title::exists[\"{stream.title::title} \"||\"\"]}{stream.year::exists[\"({stream.year})\"||\"\"]}\n{stream.quality::exists[\"{stream.quality} \"||\"\"]}{stream.visualTags::exists[\"{stream.visualTags::join(' | ')} \"||\"\"]}{stream.encode::exists[\"{stream.encode} \"||\"\"]}\n{stream.audioTags::exists[\"{stream.audioTags::join(' | ')}\"||\"\"]}{stream.audioTags::exists::and::stream.audioChannels::exists[\" | \"||\"\"]}{stream.audioChannels::exists[\"{stream.audioChannels::join(' | ')}\"||\"\"]}\n{stream.size::>0[\"{stream.size::bytes} \"||\"\"]}{stream.releaseGroup::exists[\"{stream.releaseGroup} \"||\"\"]}{stream.indexer::exists[\"{stream.indexer}\"||\"\"]}\n{service.cached::istrue[\"Ready\"||\"Not Ready\"]}{service.shortName::exists[\" ({service.shortName})\"||\"\"]}{stream.filename::exists[\"\n{stream.filename}\"||\"\"]}";
}

pub const DEBRID_PREPARE_INSTANT_PLAYBACK_DEFAULT_LIMIT: i32 = 2;
pub const DEBRID_PREPARE_INSTANT_PLAYBACK_MAX_LIMIT: i32 = 5;

#[derive(Clone, Debug, PartialEq)]
pub struct DebridSettings {
    pub enabled: bool,
    pub cloud_library_enabled: bool,
    pub provider_api_keys: BTreeMap<String, String>,
    pub preferred_resolver_provider_id: String,
    pub instant_playback_preparation_limit: i32,
    pub stream_max_results: i32,
    pub stream_sort_mode: DebridStreamSortMode,
    pub stream_minimum_quality: DebridStreamMinimumQuality,
    pub stream_dolby_vision_filter: DebridStreamFeatureFilter,
    pub stream_hdr_filter: DebridStreamFeatureFilter,
    pub stream_codec_filter: DebridStreamCodecFilter,
    pub stream_preferences: DebridStreamPreferences,
    pub stream_name_template: String,
    pub stream_description_template: String,
}

impl Default for DebridSettings {
    fn default() -> Self {
        Self {
            enabled: false, cloud_library_enabled: true, provider_api_keys: BTreeMap::new(),
            preferred_resolver_provider_id: String::new(), instant_playback_preparation_limit: 0, stream_max_results: 0,
            stream_sort_mode: DebridStreamSortMode::DEFAULT, stream_minimum_quality: DebridStreamMinimumQuality::ANY,
            stream_dolby_vision_filter: DebridStreamFeatureFilter::ANY, stream_hdr_filter: DebridStreamFeatureFilter::ANY,
            stream_codec_filter: DebridStreamCodecFilter::ANY, stream_preferences: DebridStreamPreferences::default(),
            stream_name_template: DebridStreamFormatterDefaults::NAME_TEMPLATE.to_string(),
            stream_description_template: DebridStreamFormatterDefaults::DESCRIPTION_TEMPLATE.to_string(),
        }
    }
}

impl DebridSettings {
    pub fn torbox_api_key(&self) -> String { self.api_key_for(Some(DebridProviders::TORBOX_ID)) }
    pub fn has_any_api_key(&self) -> bool { !DebridProviders::configured_services(self).is_empty() }
    pub fn active_resolver_credential(&self) -> Option<DebridServiceCredential> { DebridProviders::preferred_resolver_service(self) }
    pub fn active_resolver_provider_id(&self) -> Option<String> { self.active_resolver_credential().map(|c| c.provider.id) }
    pub fn has_resolver_provider(&self) -> bool { self.active_resolver_credential().is_some() }
    pub fn can_resolve_playable_links(&self) -> bool { self.enabled && self.has_resolver_provider() }
    pub fn has_cloud_library_provider(&self) -> bool {
        DebridProviders::configured_services(self).iter().any(|c| c.provider.supports(DebridProviderCapability::CloudLibrary))
    }
    pub fn api_key_for(&self, provider_id: Option<&str>) -> String {
        let normalized = DebridProviders::by_id(provider_id)
            .map(|p| p.id)
            .or_else(|| provider_id.map(|id| id.trim().to_lowercase()));
        normalized.and_then(|id| self.provider_api_keys.get(&id).cloned()).unwrap_or_default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DebridStreamSortMode { DEFAULT, QUALITY_DESC, SIZE_DESC, SIZE_ASC }

#[allow(non_camel_case_types)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DebridStreamMinimumQuality { ANY, P720, P1080, P2160 }
impl DebridStreamMinimumQuality {
    pub fn min_resolution(&self) -> i32 {
        match self { Self::ANY => 0, Self::P720 => 720, Self::P1080 => 1080, Self::P2160 => 2160 }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DebridStreamFeatureFilter { ANY, EXCLUDE, ONLY }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DebridStreamCodecFilter { ANY, H264, HEVC, AV1 }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DebridStreamResolution { P2160, P1440, P1080, P720, P576, P480, P360, UNKNOWN }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DebridStreamQuality { BLURAY_REMUX, BLURAY, WEB_DL, WEBRIP, HDRIP, HD_RIP, DVDRIP, HDTV, CAM, TS, TC, SCR, UNKNOWN }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DebridStreamVisualTag { HDR_DV, DV_ONLY, HDR_ONLY, HDR10_PLUS, HDR10, DV, HDR, HLG, TEN_BIT, THREE_D, IMAX, AI, SDR, H_OU, H_SBS, UNKNOWN }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DebridStreamAudioTag { ATMOS, DD_PLUS, DD, DTS_X, DTS_HD_MA, DTS_HD, DTS_ES, DTS, TRUEHD, OPUS, FLAC, AAC, UNKNOWN }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DebridStreamAudioChannel { CH_7_1, CH_6_1, CH_5_1, CH_2_0, UNKNOWN }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DebridStreamEncode { AV1, HEVC, AVC, XVID, DIVX, UNKNOWN }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DebridStreamLanguage { EN, HI, IT, ES, FR, DE, PT, PL, CS, LA, JA, KO, ZH, HU, HE, RU, UK, AR, TR, TA, TE, ML, KN, NL, SV, NO, DA, FI, EL, RO, TH, VI, ID, MULTI, UNKNOWN }
impl DebridStreamLanguage {
    pub fn code(&self) -> &'static str {
        match self {
            Self::EN => "en",
            Self::HI => "hi",
            Self::IT => "it",
            Self::ES => "es",
            Self::FR => "fr",
            Self::DE => "de",
            Self::PT => "pt",
            Self::PL => "pl",
            Self::CS => "cs",
            Self::LA => "la",
            Self::JA => "ja",
            Self::KO => "ko",
            Self::ZH => "zh",
            Self::HU => "hu",
            Self::HE => "he",
            Self::RU => "ru",
            Self::UK => "uk",
            Self::AR => "ar",
            Self::TR => "tr",
            Self::TA => "ta",
            Self::TE => "te",
            Self::ML => "ml",
            Self::KN => "kn",
            Self::NL => "nl",
            Self::SV => "sv",
            Self::NO => "no",
            Self::DA => "da",
            Self::FI => "fi",
            Self::EL => "el",
            Self::RO => "ro",
            Self::TH => "th",
            Self::VI => "vi",
            Self::ID => "id",
            Self::MULTI => "multi",
            Self::UNKNOWN => "unknown",
        }
    }
    pub fn label(&self) -> &'static str {
        match self {
            Self::EN => "English",
            Self::HI => "Hindi",
            Self::IT => "Italian",
            Self::ES => "Spanish",
            Self::FR => "French",
            Self::DE => "German",
            Self::PT => "Portuguese",
            Self::PL => "Polish",
            Self::CS => "Czech",
            Self::LA => "Latino",
            Self::JA => "Japanese",
            Self::KO => "Korean",
            Self::ZH => "Chinese",
            Self::HU => "Hungarian",
            Self::HE => "Hebrew",
            Self::RU => "Russian",
            Self::UK => "Ukrainian",
            Self::AR => "Arabic",
            Self::TR => "Turkish",
            Self::TA => "Tamil",
            Self::TE => "Telugu",
            Self::ML => "Malayalam",
            Self::KN => "Kannada",
            Self::NL => "Dutch",
            Self::SV => "Swedish",
            Self::NO => "Norwegian",
            Self::DA => "Danish",
            Self::FI => "Finnish",
            Self::EL => "Greek",
            Self::RO => "Romanian",
            Self::TH => "Thai",
            Self::VI => "Vietnamese",
            Self::ID => "Indonesian",
            Self::MULTI => "Multi",
            Self::UNKNOWN => "Unknown",
        }
    }
    /// Kotlin `entries`.
    pub const ENTRIES: [Self; 35] = [Self::EN, Self::HI, Self::IT, Self::ES, Self::FR, Self::DE, Self::PT, Self::PL, Self::CS, Self::LA, Self::JA, Self::KO, Self::ZH, Self::HU, Self::HE, Self::RU, Self::UK, Self::AR, Self::TR, Self::TA, Self::TE, Self::ML, Self::KN, Self::NL, Self::SV, Self::NO, Self::DA, Self::FI, Self::EL, Self::RO, Self::TH, Self::VI, Self::ID, Self::MULTI, Self::UNKNOWN];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DebridStreamSortKey { RESOLUTION, QUALITY, VISUAL_TAG, AUDIO_TAG, AUDIO_CHANNEL, ENCODE, SIZE, LANGUAGE, RELEASE_GROUP }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DebridStreamSortDirection { ASC, DESC }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DebridStreamSortCriterion {
    pub key: DebridStreamSortKey,
    pub direction: DebridStreamSortDirection,
}
impl Default for DebridStreamSortCriterion {
    fn default() -> Self { Self { key: DebridStreamSortKey::RESOLUTION, direction: DebridStreamSortDirection::DESC } }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DebridStreamPreferences {
    pub prefer_matching_release_titles: bool,
    pub max_results: i32,
    pub max_per_resolution: i32,
    pub max_per_quality: i32,
    pub size_min_gb: i32,
    pub size_max_gb: i32,
    pub preferred_resolutions: Vec<DebridStreamResolution>,
    pub required_resolutions: Vec<DebridStreamResolution>,
    pub excluded_resolutions: Vec<DebridStreamResolution>,
    pub preferred_qualities: Vec<DebridStreamQuality>,
    pub required_qualities: Vec<DebridStreamQuality>,
    pub excluded_qualities: Vec<DebridStreamQuality>,
    pub preferred_visual_tags: Vec<DebridStreamVisualTag>,
    pub required_visual_tags: Vec<DebridStreamVisualTag>,
    pub excluded_visual_tags: Vec<DebridStreamVisualTag>,
    pub preferred_audio_tags: Vec<DebridStreamAudioTag>,
    pub required_audio_tags: Vec<DebridStreamAudioTag>,
    pub excluded_audio_tags: Vec<DebridStreamAudioTag>,
    pub preferred_audio_channels: Vec<DebridStreamAudioChannel>,
    pub required_audio_channels: Vec<DebridStreamAudioChannel>,
    pub excluded_audio_channels: Vec<DebridStreamAudioChannel>,
    pub preferred_encodes: Vec<DebridStreamEncode>,
    pub required_encodes: Vec<DebridStreamEncode>,
    pub excluded_encodes: Vec<DebridStreamEncode>,
    pub preferred_languages: Vec<DebridStreamLanguage>,
    pub required_languages: Vec<DebridStreamLanguage>,
    pub excluded_languages: Vec<DebridStreamLanguage>,
    pub required_release_groups: Vec<String>,
    pub excluded_release_groups: Vec<String>,
    pub sort_criteria: Vec<DebridStreamSortCriterion>,
}
impl Default for DebridStreamPreferences {
    fn default() -> Self {
        use DebridStreamResolution as R; use DebridStreamQuality as Q; use DebridStreamVisualTag as V;
        use DebridStreamAudioTag as A; use DebridStreamAudioChannel as C; use DebridStreamEncode as E;
        Self {
            prefer_matching_release_titles: true, max_results: 0, max_per_resolution: 0, max_per_quality: 0, size_min_gb: 0, size_max_gb: 0,
            preferred_resolutions: vec![R::P2160, R::P1440, R::P1080, R::P720, R::P576, R::P480, R::P360, R::UNKNOWN],
            required_resolutions: vec![], excluded_resolutions: vec![],
            preferred_qualities: vec![Q::BLURAY_REMUX, Q::BLURAY, Q::WEB_DL, Q::WEBRIP, Q::HDRIP, Q::HD_RIP, Q::DVDRIP, Q::HDTV, Q::CAM, Q::TS, Q::TC, Q::SCR, Q::UNKNOWN],
            required_qualities: vec![], excluded_qualities: vec![],
            preferred_visual_tags: vec![V::HDR_DV, V::DV_ONLY, V::HDR_ONLY, V::HDR10_PLUS, V::HDR10, V::DV, V::HDR, V::HLG, V::TEN_BIT, V::IMAX, V::SDR, V::THREE_D, V::AI, V::H_OU, V::H_SBS, V::UNKNOWN],
            required_visual_tags: vec![], excluded_visual_tags: vec![],
            preferred_audio_tags: vec![A::ATMOS, A::DD_PLUS, A::DD, A::DTS_X, A::DTS_HD_MA, A::DTS_HD, A::DTS_ES, A::DTS, A::TRUEHD, A::OPUS, A::FLAC, A::AAC, A::UNKNOWN],
            required_audio_tags: vec![], excluded_audio_tags: vec![],
            preferred_audio_channels: vec![C::CH_7_1, C::CH_6_1, C::CH_5_1, C::CH_2_0, C::UNKNOWN],
            required_audio_channels: vec![], excluded_audio_channels: vec![],
            preferred_encodes: vec![E::AV1, E::HEVC, E::AVC, E::XVID, E::DIVX, E::UNKNOWN],
            required_encodes: vec![], excluded_encodes: vec![],
            preferred_languages: vec![], required_languages: vec![], excluded_languages: vec![],
            required_release_groups: vec![], excluded_release_groups: vec![], sort_criteria: vec![],
        }
    }
}

pub fn normalize_debrid_instant_playback_preparation_limit(value: i32) -> i32 { value.clamp(0, DEBRID_PREPARE_INSTANT_PLAYBACK_MAX_LIMIT) }
pub fn normalize_debrid_stream_max_results(value: i32) -> i32 { if value <= 0 { 0 } else { value.clamp(1, 100) } }

impl DebridStreamSortCriterion {
    pub fn original_order() -> Vec<Self> { Vec::new() }
    pub fn default_order() -> Vec<Self> {
        use DebridStreamSortKey as K;
        [K::RESOLUTION, K::QUALITY, K::VISUAL_TAG, K::AUDIO_TAG, K::AUDIO_CHANNEL, K::ENCODE, K::SIZE]
            .into_iter()
            .map(|key| Self { key, direction: DebridStreamSortDirection::DESC })
            .collect()
    }
}

impl DebridStreamResolution {
    pub fn label(&self) -> &'static str {
        match self {
            Self::P2160 => "2160p",
            Self::P1440 => "1440p",
            Self::P1080 => "1080p",
            Self::P720 => "720p",
            Self::P576 => "576p",
            Self::P480 => "480p",
            Self::P360 => "360p",
            Self::UNKNOWN => "Unknown",
        }
    }
}
impl DebridStreamQuality {
    pub fn label(&self) -> &'static str {
        match self {
            Self::BLURAY_REMUX => "BluRay REMUX",
            Self::BLURAY => "BluRay",
            Self::WEB_DL => "WEB-DL",
            Self::WEBRIP => "WEBRip",
            Self::HDRIP => "HDRip",
            Self::HD_RIP => "HC HD-Rip",
            Self::DVDRIP => "DVDRip",
            Self::HDTV => "HDTV",
            Self::CAM => "CAM",
            Self::TS => "TS",
            Self::TC => "TC",
            Self::SCR => "SCR",
            Self::UNKNOWN => "Unknown",
        }
    }
}
impl DebridStreamVisualTag {
    pub fn label(&self) -> &'static str {
        match self {
            Self::HDR_DV => "HDR+DV",
            Self::DV_ONLY => "DV Only",
            Self::HDR_ONLY => "HDR Only",
            Self::HDR10_PLUS => "HDR10+",
            Self::HDR10 => "HDR10",
            Self::DV => "DV",
            Self::HDR => "HDR",
            Self::HLG => "HLG",
            Self::TEN_BIT => "10bit",
            Self::THREE_D => "3D",
            Self::IMAX => "IMAX",
            Self::AI => "AI",
            Self::SDR => "SDR",
            Self::H_OU => "H-OU",
            Self::H_SBS => "H-SBS",
            Self::UNKNOWN => "Unknown",
        }
    }
}
impl DebridStreamAudioTag {
    pub fn label(&self) -> &'static str {
        match self {
            Self::ATMOS => "Atmos",
            Self::DD_PLUS => "DD+",
            Self::DD => "DD",
            Self::DTS_X => "DTS:X",
            Self::DTS_HD_MA => "DTS-HD MA",
            Self::DTS_HD => "DTS-HD",
            Self::DTS_ES => "DTS-ES",
            Self::DTS => "DTS",
            Self::TRUEHD => "TrueHD",
            Self::OPUS => "OPUS",
            Self::FLAC => "FLAC",
            Self::AAC => "AAC",
            Self::UNKNOWN => "Unknown",
        }
    }
}
impl DebridStreamAudioChannel {
    pub fn label(&self) -> &'static str {
        match self {
            Self::CH_2_0 => "2.0",
            Self::CH_5_1 => "5.1",
            Self::CH_6_1 => "6.1",
            Self::CH_7_1 => "7.1",
            Self::UNKNOWN => "Unknown",
        }
    }
}
impl DebridStreamEncode {
    pub fn label(&self) -> &'static str {
        match self {
            Self::AV1 => "AV1",
            Self::HEVC => "HEVC",
            Self::AVC => "AVC",
            Self::XVID => "XviD",
            Self::DIVX => "DivX",
            Self::UNKNOWN => "Unknown",
        }
    }
}
impl DebridStreamSortKey {
    pub fn label(&self) -> &'static str {
        match self {
            Self::RESOLUTION => "Resolution",
            Self::QUALITY => "Quality",
            Self::VISUAL_TAG => "Visual tag",
            Self::AUDIO_TAG => "Audio",
            Self::AUDIO_CHANNEL => "Audio channel",
            Self::ENCODE => "Encode",
            Self::SIZE => "Size",
            Self::LANGUAGE => "Language",
            Self::RELEASE_GROUP => "Release group",
        }
    }
}
