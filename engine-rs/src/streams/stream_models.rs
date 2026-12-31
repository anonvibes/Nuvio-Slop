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
    pub fn stream_label(&self) -> String {
        match &self.name { Some(n) if !n.trim().is_empty() => n.clone(), _ => "Stream".to_string() }
    }
    pub fn stream_subtitle(&self) -> Option<String> { self.description.clone() }
    pub fn direct_playback_url(&self) -> Option<String> {
        self.url.as_deref().map(str::trim).filter(|u| !u.is_empty()).map(str::to_string)
    }
    pub fn playable_direct_url(&self) -> Option<String> {
        self.direct_playback_url().filter(|u| !is_magnet_link(Some(u)) && !is_torrent_scheme_url(Some(u)))
    }
    pub fn external_open_url(&self) -> Option<String> {
        self.external_url.as_deref().map(str::trim)
            .filter(|u| !u.is_empty() && !is_magnet_link(Some(u)) && !is_torrent_scheme_url(Some(u)))
            .map(str::to_string)
    }
    pub fn is_usenet(&self) -> bool { !is_blank(&self.nzb_url) && is_blank(&self.url) }
    pub fn should_open_externally(&self) -> bool {
        !self.is_usenet() && is_blank(&self.url) && is_blank(&self.info_hash) && self.client_resolve.is_none()
            && self.external_open_url().is_some()
    }
    pub fn you_tube_id_to_resolve(&self) -> Option<String> {
        self.yt_id.as_deref().map(str::trim).filter(|id| {
            !id.is_empty() && is_blank(&self.url) && is_blank(&self.external_url) && is_blank(&self.info_hash)
                && self.client_resolve.is_none()
        }).map(str::to_string)
    }
    pub fn torrent_magnet_uri(&self) -> Option<String> {
        [&self.url, &self.external_url].into_iter().flatten().find(|u| is_magnet_link(Some(u.as_str()))).cloned()
    }
    pub fn torrent_scheme_uri(&self) -> Option<String> {
        [&self.url, &self.external_url].into_iter().flatten().find(|u| is_torrent_scheme_url(Some(u.as_str()))).cloned()
    }
    pub fn is_direct_debrid_stream(&self) -> bool {
        self.client_resolve.as_ref().is_some_and(StreamClientResolve::is_direct_debrid_candidate)
    }
    pub fn is_installed_addon_stream(&self) -> bool { self.addon_id.starts_with("addon:") }
    pub fn is_torrent_stream(&self) -> bool {
        !self.is_usenet() && !self.is_direct_debrid_stream() && (
            !is_blank(&self.info_hash)
                || is_magnet_link(self.url.as_deref())
                || is_magnet_link(self.external_url.as_deref())
                || is_torrent_scheme_url(self.url.as_deref())
                || is_torrent_scheme_url(self.external_url.as_deref())
        )
    }
    pub fn is_cached_debrid_torrent_stream(&self) -> bool {
        self.is_torrent_stream()
            && self.debrid_cache_status.as_ref().map(|s| s.state) == Some(StreamDebridCacheState::CACHED)
    }
    pub fn needs_local_debrid_resolve(&self) -> bool { self.is_torrent_stream() && self.playable_direct_url().is_none() }
    pub fn p2p_info_hash(&self) -> Option<String> {
        normalized_info_hash(self.info_hash.as_deref())
            .or_else(|| normalized_info_hash(self.client_resolve.as_ref().and_then(|c| c.info_hash.as_deref())))
            .or_else(|| extract_btih_info_hash(self.torrent_magnet_uri().as_deref()))
            .or_else(|| extract_torrent_scheme_info_hash(self.torrent_scheme_uri().as_deref()))
    }
    pub fn p2p_file_idx(&self) -> Option<i32> {
        self.file_idx.or_else(|| extract_torrent_scheme_file_idx(self.torrent_scheme_uri().as_deref()))
    }
    pub fn p2p_trackers(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for source in &self.sources {
            if let Some(tracker) = source.strip_prefix("tracker:") {
                let tracker = tracker.trim();
                if !tracker.is_empty() && !out.iter().any(|t| t == tracker) { out.push(tracker.to_string()); }
            }
        }
        out
    }
    pub fn is_addon_debrid_candidate(&self) -> bool {
        self.is_installed_addon_stream() && (self.needs_local_debrid_resolve() || self.is_direct_debrid_stream())
    }
    pub fn has_playable_source(&self) -> bool {
        self.url.is_some() || self.info_hash.is_some() || self.external_url.is_some() || self.client_resolve.is_some()
            || self.yt_id.is_some() || self.server_target.is_some() || self.is_usenet()
    }
    pub fn needs_server_preparation(&self) -> bool { self.server_target.is_some() && self.playable_direct_url().is_none() }
    /// Kotlin `StreamItem.isSelectableForPlayback(debridEnabled)`.
    pub fn is_selectable_for_playback(&self, debrid_enabled: bool) -> bool {
        self.playable_direct_url().is_some()
            || self.server_target.is_some()
            || self.should_open_externally()
            || self.you_tube_id_to_resolve().is_some()
            || (P2P_ENABLED && self.needs_local_debrid_resolve() && self.p2p_info_hash().is_some())
            || (debrid_enabled && self.is_addon_debrid_candidate())
    }
}

/// Kotlin AppFeaturePolicy (desktop values).
pub const P2P_ENABLED: bool = false;
pub const PLUGINS_ENABLED: bool = true;
pub const IN_APP_TRAILER_PLAYBACK: bool = true;

pub(crate) fn is_blank(value: &Option<String>) -> bool { value.as_deref().map_or(true, |v| v.trim().is_empty()) }

fn starts_with_ignore_case(value: Option<&str>, prefix: &str) -> bool {
    value.is_some_and(|v| v.trim_start().get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(prefix)))
}
fn is_magnet_link(value: Option<&str>) -> bool { starts_with_ignore_case(value, "magnet:") }
fn is_torrent_scheme_url(value: Option<&str>) -> bool { starts_with_ignore_case(value, "torrent://") }

fn is_valid_info_hash(hash: &str) -> bool {
    (hash.len() == 40 && hash.chars().all(|c| c.is_ascii_hexdigit()))
        || (hash.len() == 32 && hash.chars().all(|c| ('2'..='7').contains(&c) || c.is_ascii_alphabetic()))
}

fn extract_torrent_scheme_info_hash(value: Option<&str>) -> Option<String> {
    let raw = value?.trim_start();
    if !is_torrent_scheme_url(Some(raw)) { return None; }
    let rest = &raw["torrent://".len()..];
    let hash = rest.split('/').next().unwrap_or("").split('?').next().unwrap_or("").trim();
    is_valid_info_hash(hash).then(|| hash.to_string())
}

fn extract_torrent_scheme_file_idx(value: Option<&str>) -> Option<i32> {
    let raw = value?.trim_start();
    if !is_torrent_scheme_url(Some(raw)) { return None; }
    let path = raw["torrent://".len()..].split('?').next().unwrap_or("");
    let (_, segment) = path.split_once('/')?;
    let segment = segment.trim();
    if segment.is_empty() || !segment.chars().all(|c| c.is_ascii_digit()) { return None; }
    segment.parse().ok()
}

fn normalized_info_hash(value: Option<&str>) -> Option<String> {
    value.map(str::trim).filter(|v| !v.is_empty()).map(str::to_string)
}

fn extract_btih_info_hash(value: Option<&str>) -> Option<String> {
    let raw = value?.trim();
    if !is_magnet_link(Some(raw)) { return None; }
    let start = raw.to_ascii_lowercase().find("btih:")? + 5;
    let end = raw[start..].find('&').map_or(raw.len(), |i| start + i);
    let hash = raw[start..end].trim();
    (!hash.is_empty()).then(|| hash.to_string())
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
    pub fn is_label_badge(&self) -> bool { self.image_url.trim().is_empty() && self.tag_style == LABEL_BADGE_STYLE }
}

pub fn normalize_stream_type(raw: Option<&str>) -> Option<String> {
    raw.map(|r| r.trim().to_lowercase()).filter(|r| !r.is_empty())
}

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
    pub fn is_direct_debrid_candidate(&self) -> bool {
        self.type_.as_deref().is_some_and(|t| t.eq_ignore_ascii_case("debrid"))
            && !is_blank(&self.service)
            && self.is_cached == Some(true)
    }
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
    pub fn filtered_groups(&self) -> Vec<AddonStreamGroup> {
        match &self.selected_filter {
            None => self.groups.clone(),
            Some(filter) => self.groups.iter().filter(|g| &g.addon_id == filter).cloned().collect(),
        }
    }
    pub fn all_streams(&self) -> Vec<StreamItem> { self.filtered_groups().into_iter().flat_map(|g| g.streams).collect() }
}

/// Kotlin top-level helpers other areas import.
/// Kotlin `ManagedAddon.streamAddonInstanceId(manifestId)`.
pub fn stream_addon_instance_id(addon: &crate::content::ManagedAddon, manifest_id: &str) -> String {
    format!("addon:{manifest_id}:{}", addon.manifest_url)
}
pub fn epoch_ms() -> i64 { crate::core::time::now_millis() }

/// Kotlin `StreamModelsTest`.
#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "0123456789abcdef0123456789abcdef01234567";
    const BASE32: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

    fn stream(url: Option<&str>, external: Option<&str>) -> StreamItem {
        serde_json::from_value(serde_json::json!({
            "url": url, "externalUrl": external, "addonName": "TestAddon", "addonId": "test.addon",
        }))
        .expect("stream")
    }
    fn url(value: String) -> StreamItem { stream(Some(&value), None) }

    #[test]
    fn torrent_and_magnet_links_are_never_playable_urls() {
        for value in [
            format!("torrent://{HASH}"),
            format!("torrent://{HASH}/0"),
            format!("TORRENT://{HASH}"),
            format!("  torrent://{HASH}"),
            format!("\nmagnet:?xt=urn:btih:{HASH}"),
            "torrent://null".to_string(),
        ] {
            let item = url(value.clone());
            assert!(item.is_torrent_stream(), "{value}");
            assert_eq!(item.playable_direct_url(), None, "{value}");
        }
        assert!(stream(None, Some(&format!("torrent://{HASH}"))).is_torrent_stream());
        for plain in ["https://cdn.example.invalid/video.mp4", "https://cdn.example.invalid/torrent/download.mp4"] {
            let item = stream(Some(plain), None);
            assert!(!item.is_torrent_stream());
            assert_eq!(item.playable_direct_url().as_deref(), Some(plain));
        }
    }

    #[test]
    fn the_null_sentinel_and_upper_case_schemes_are_still_torrents() {
        assert!(url("torrent://null".into()).is_torrent_stream());
        let upper = HASH.to_uppercase();
        assert_eq!(url(format!("TORRENT://{upper}")).p2p_info_hash().as_deref(), Some(upper.as_str()));
    }

    #[test]
    fn external_links_only_open_externally() {
        let page = "https://example.invalid/watch";
        let item = stream(None, Some(page));
        assert_eq!(item.playable_direct_url(), None);
        assert_eq!(item.external_open_url().as_deref(), Some(page));
        assert!(item.should_open_externally());
        assert!(item.is_selectable_for_playback(false));
        let both = stream(Some(&format!("torrent://{HASH}")), Some(page));
        assert_eq!(both.playable_direct_url(), None);
        assert_eq!(both.external_open_url().as_deref(), Some(page));
        assert!(!both.should_open_externally());
    }

    #[test]
    fn info_hash_and_file_index_are_read_from_links() {
        assert_eq!(url(format!("torrent://{HASH}")).p2p_info_hash().as_deref(), Some(HASH));
        assert_eq!(url(format!("torrent://{BASE32}")).p2p_info_hash().as_deref(), Some(BASE32));
        assert_eq!(url(format!("torrent://{HASH}/3")).p2p_info_hash().as_deref(), Some(HASH));
        assert_eq!(url(format!("torrent://{HASH}?index=2")).p2p_info_hash().as_deref(), Some(HASH));
        assert_eq!(url(format!("magnet:?xt=urn:btih:{HASH}&dn=Test")).p2p_info_hash().as_deref(), Some(HASH));
        assert_eq!(url(format!("magnet:?xt=urn:btih:{BASE32}&dn=Test")).p2p_info_hash().as_deref(), Some(BASE32));
        let other = "fedcba9876543210fedcba9876543210fedcba98";
        let dedicated = StreamItem { info_hash: Some(other.into()), ..url(format!("torrent://{HASH}")) };
        assert_eq!(dedicated.p2p_info_hash().as_deref(), Some(other));
        assert_eq!(url("torrent://null".into()).p2p_info_hash(), None);
        assert_eq!(url("torrent://abcdef123456".into()).p2p_info_hash(), None);

        assert_eq!(url(format!("torrent://{HASH}/3")).p2p_file_idx(), Some(3));
        assert_eq!(url(format!("torrent://{HASH}/2?foo=bar")).p2p_file_idx(), Some(2));
        assert_eq!(StreamItem { file_idx: Some(7), ..url(format!("torrent://{HASH}/3")) }.p2p_file_idx(), Some(7));
        assert_eq!(url(format!("torrent://{HASH}")).p2p_file_idx(), None);
        assert_eq!(url(format!("torrent://{HASH}/name.mkv")).p2p_file_idx(), None);
    }
}
