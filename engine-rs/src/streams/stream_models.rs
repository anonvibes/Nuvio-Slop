//! Port of StreamModels.kt (interfaces; bodies in stage 2).
use std::collections::BTreeMap;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamSubtitle {
    pub url: String,
    pub language: String,
    #[serde(default)] pub name: Option<String>,
    #[serde(default)] pub headers: Option<BTreeMap<String, String>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamItem {
    #[serde(default)] pub name: Option<String>,
    #[serde(default)] pub title: Option<String>,
    #[serde(default)] pub description: Option<String>,
    #[serde(default)] pub url: Option<String>,
    #[serde(default)] pub info_hash: Option<String>,
    #[serde(default)] pub file_idx: Option<i32>,
    #[serde(default)] pub external_url: Option<String>,
    #[serde(default)] pub yt_id: Option<String>,
    #[serde(default)] pub sources: Vec<String>,
    #[serde(default)] pub source_name: Option<String>,
    pub addon_name: String,
    pub addon_id: String,
    #[serde(default)] pub addon_logo: Option<String>,
    #[serde(default)] pub stream_type: Option<String>,
    #[serde(default)] pub behavior_hints: StreamBehaviorHints,
    #[serde(default)] pub client_resolve: Option<StreamClientResolve>,
    #[serde(default)] pub debrid_cache_status: Option<StreamDebridCacheStatus>,
    #[serde(default)] pub external_subtitles: Vec<StreamSubtitle>,
    #[serde(default)] pub badges: Vec<StreamBadge>,
    #[serde(default)] pub server_target: Option<crate::servers::ServerPlaybackTarget>,
    #[serde(default)] pub debrid_resolved: bool,
    #[serde(default)] pub nzb_url: Option<String>,
    #[serde(default)] pub nzb_servers: Vec<String>,
    #[serde(default)] pub file_must_include: Option<String>,
    #[serde(default)] pub published_at: Option<i64>,
    #[serde(default)] pub usenet_season: Option<i32>,
    #[serde(default)] pub usenet_episode: Option<i32>,
}

/// Kotlin computed properties of StreamItem.
impl StreamItem {
    pub fn stream_label(&self) -> String { todo!() }
    pub fn stream_subtitle(&self) -> Option<String> { todo!() }
    pub fn direct_playback_url(&self) -> Option<String> { todo!() }
    pub fn playable_direct_url(&self) -> Option<String> { todo!() }
    pub fn external_open_url(&self) -> Option<String> { todo!() }
    pub fn is_usenet(&self) -> bool { todo!() }
    pub fn should_open_externally(&self) -> bool { todo!() }
    pub fn you_tube_id_to_resolve(&self) -> Option<String> { todo!() }
    pub fn torrent_magnet_uri(&self) -> Option<String> { todo!() }
    pub fn torrent_scheme_uri(&self) -> Option<String> { todo!() }
    pub fn is_direct_debrid_stream(&self) -> bool { todo!() }
    pub fn is_installed_addon_stream(&self) -> bool { todo!() }
    pub fn is_torrent_stream(&self) -> bool { todo!() }
    pub fn is_cached_debrid_torrent_stream(&self) -> bool { todo!() }
    pub fn needs_local_debrid_resolve(&self) -> bool { todo!() }
    pub fn p2p_info_hash(&self) -> Option<String> { todo!() }
    pub fn p2p_file_idx(&self) -> Option<i32> { todo!() }
    pub fn p2p_trackers(&self) -> Vec<String> { todo!() }
    pub fn is_addon_debrid_candidate(&self) -> bool { todo!() }
    pub fn has_playable_source(&self) -> bool { todo!() }
    pub fn needs_server_preparation(&self) -> bool { todo!() }
    /// Kotlin `StreamItem.isSelectableForPlayback(debridEnabled)`.
    pub fn is_selectable_for_playback(&self, _debrid_enabled: bool) -> bool { todo!() }
}

pub const LABEL_BADGE_STYLE: &str = "label";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamBadge {
    pub name: String,
    #[serde(default, rename = "imageURL")] pub image_url: String,
    #[serde(default)] pub tag_color: String,
    #[serde(default)] pub tag_style: String,
    #[serde(default)] pub text_color: String,
    #[serde(default)] pub border_color: String,
}
impl StreamBadge {
    pub fn is_label_badge(&self) -> bool { todo!() }
}

pub fn normalize_stream_type(_raw: Option<&str>) -> Option<String> { todo!() }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamBehaviorHints {
    #[serde(default)] pub binge_group: Option<String>,
    #[serde(default)] pub not_web_ready: bool,
    #[serde(default)] pub video_hash: Option<String>,
    #[serde(default)] pub video_size: Option<i64>,
    #[serde(default)] pub filename: Option<String>,
    #[serde(default)] pub proxy_headers: Option<StreamProxyHeaders>,
    #[serde(default)] pub clear_keys: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StreamProxyHeaders {
    #[serde(default)] pub request: Option<BTreeMap<String, String>>,
    #[serde(default)] pub response: Option<BTreeMap<String, String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StreamDebridCacheState { CHECKING, CACHED, NOT_CACHED, UNKNOWN }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamDebridCacheStatus {
    pub provider_id: String,
    pub provider_name: String,
    pub state: StreamDebridCacheState,
    #[serde(default)] pub cached_name: Option<String>,
    #[serde(default)] pub cached_size: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamClientResolve {
    #[serde(default, rename = "type")] pub type_: Option<String>,
    #[serde(default)] pub info_hash: Option<String>,
    #[serde(default)] pub file_idx: Option<i32>,
    #[serde(default)] pub magnet_uri: Option<String>,
    #[serde(default)] pub sources: Vec<String>,
    #[serde(default)] pub torrent_name: Option<String>,
    #[serde(default)] pub filename: Option<String>,
    #[serde(default)] pub media_type: Option<String>,
    #[serde(default)] pub media_id: Option<String>,
    #[serde(default)] pub media_only_id: Option<String>,
    #[serde(default)] pub title: Option<String>,
    #[serde(default)] pub season: Option<i32>,
    #[serde(default)] pub episode: Option<i32>,
    #[serde(default)] pub service: Option<String>,
    #[serde(default)] pub service_index: Option<i32>,
    #[serde(default)] pub service_extension: Option<String>,
    #[serde(default)] pub is_cached: Option<bool>,
    #[serde(default)] pub stream: Option<StreamClientResolveStream>,
}
impl StreamClientResolve {
    pub fn is_direct_debrid_candidate(&self) -> bool { todo!() }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StreamClientResolveStream {
    #[serde(default)] pub raw: Option<StreamClientResolveRaw>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamClientResolveRaw {
    #[serde(default)] pub torrent_name: Option<String>,
    #[serde(default)] pub filename: Option<String>,
    #[serde(default)] pub size: Option<i64>,
    #[serde(default)] pub folder_size: Option<i64>,
    #[serde(default)] pub tracker: Option<String>,
    #[serde(default)] pub indexer: Option<String>,
    #[serde(default)] pub network: Option<String>,
    #[serde(default)] pub parsed: Option<StreamClientResolveParsed>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StreamClientResolveParsed {
    #[serde(default)] pub raw_title: Option<String>,
    #[serde(default)] pub parsed_title: Option<String>,
    #[serde(default)] pub year: Option<i32>,
    #[serde(default)] pub resolution: Option<String>,
    #[serde(default)] pub seasons: Vec<i32>,
    #[serde(default)] pub episodes: Vec<i32>,
    #[serde(default)] pub quality: Option<String>,
    #[serde(default)] pub hdr: Vec<String>,
    #[serde(default)] pub codec: Option<String>,
    #[serde(default)] pub audio: Vec<String>,
    #[serde(default)] pub channels: Vec<String>,
    #[serde(default)] pub languages: Vec<String>,
    #[serde(default)] pub group: Option<String>,
    #[serde(default)] pub network: Option<String>,
    #[serde(default)] pub edition: Option<String>,
    #[serde(default)] pub duration: Option<i64>,
    #[serde(default)] pub bit_depth: Option<String>,
    #[serde(default)] pub extended: Option<bool>,
    #[serde(default)] pub theatrical: Option<bool>,
    #[serde(default)] pub remastered: Option<bool>,
    #[serde(default)] pub unrated: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddonStreamGroup {
    pub addon_name: String,
    pub addon_id: String,
    pub streams: Vec<StreamItem>,
    #[serde(default)] pub is_loading: bool,
    #[serde(default)] pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StreamsEmptyStateReason { NoAddonsInstalled, NoCompatibleAddons, NoStreamsFound, StreamFetchFailed }

#[derive(Clone, Debug, PartialEq, Default)]
pub struct StreamsUiState {
    pub request_token: Option<String>,
    pub auto_play_decided: bool,
    pub groups: Vec<AddonStreamGroup>,
    pub active_addon_ids: std::collections::BTreeSet<String>,
    pub selected_filter: Option<String>,
    pub download_filter_mode: crate::library::DownloadStreamFilterMode,
    pub is_any_loading: bool,
    pub empty_state_reason: Option<StreamsEmptyStateReason>,
    pub auto_play_stream: Option<StreamItem>,
    pub auto_play_candidates: Vec<StreamItem>,
    pub is_direct_auto_play_flow: bool,
    pub show_direct_auto_play_overlay: bool,
    pub overlay_message: Option<String>,
    pub content_video_id: Option<String>,
}
impl StreamsUiState {
    pub fn filtered_groups(&self) -> Vec<AddonStreamGroup> { todo!() }
    pub fn all_streams(&self) -> Vec<StreamItem> { todo!() }
}

/// Kotlin top-level helpers other areas import.
/// Kotlin `ManagedAddon.streamAddonInstanceId(manifestId)`.
pub fn stream_addon_instance_id(_addon: &crate::content::ManagedAddon, _manifest_id: &str) -> String { todo!() }
pub fn epoch_ms() -> i64 { crate::core::time::now_millis() }
