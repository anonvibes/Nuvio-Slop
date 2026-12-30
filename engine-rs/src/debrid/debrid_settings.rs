//! Port of DebridSettings.kt and DebridStreamFormatterDefaults.kt.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use super::DebridServiceCredential;

pub struct DebridStreamFormatterDefaults;
impl DebridStreamFormatterDefaults {
    pub const NAME_TEMPLATE: &'static str = ""; // TODO stage 2: copy Kotlin text
    pub const DESCRIPTION_TEMPLATE: &'static str = ""; // TODO stage 2: copy Kotlin text
}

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
    pub fn torbox_api_key(&self) -> String { todo!() }
    pub fn has_any_api_key(&self) -> bool { todo!() }
    pub fn active_resolver_credential(&self) -> Option<DebridServiceCredential> { todo!() }
    pub fn active_resolver_provider_id(&self) -> Option<String> { todo!() }
    pub fn has_resolver_provider(&self) -> bool { todo!() }
    pub fn can_resolve_playable_links(&self) -> bool { todo!() }
    pub fn has_cloud_library_provider(&self) -> bool { todo!() }
    pub fn api_key_for(&self, _provider_id: Option<&str>) -> String { todo!() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DebridStreamSortMode { DEFAULT, QUALITY_DESC, SIZE_DESC, SIZE_ASC }

#[allow(non_camel_case_types)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DebridStreamMinimumQuality { ANY, P720, P1080, P2160 }
impl DebridStreamMinimumQuality { pub fn min_resolution(&self) -> i32 { todo!() } }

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
    pub fn code(&self) -> &'static str { todo!() }
    pub fn label(&self) -> &'static str { todo!() }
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

pub fn normalize_debrid_instant_playback_preparation_limit(_value: i32) -> i32 { todo!() }
pub fn normalize_debrid_stream_max_results(_value: i32) -> i32 { todo!() }
