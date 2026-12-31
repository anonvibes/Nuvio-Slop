//! Kotlin features/party/PartyModels.kt

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::streams::{to_stream_clear_keys, StreamBadge, StreamBehaviorHints, StreamItem, StreamProxyHeaders};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PartySource {
    #[serde(rename = "info_hash", default, skip_serializing_if = "Option::is_none")]
    pub info_hash: Option<String>,
    #[serde(rename = "file_idx", default, skip_serializing_if = "Option::is_none")]
    pub file_idx: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    #[serde(rename = "video_size", default, skip_serializing_if = "Option::is_none")]
    pub video_size: Option<i64>,
    #[serde(rename = "binge_group", default, skip_serializing_if = "Option::is_none")]
    pub binge_group: Option<String>,
    #[serde(rename = "addon_id", default, skip_serializing_if = "Option::is_none")]
    pub addon_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartyMedia {
    #[serde(rename = "type")]
    pub r#type: String,
    #[serde(rename = "meta_id")]
    pub meta_id: String,
    #[serde(rename = "meta_type")]
    pub meta_type: String,
    #[serde(rename = "video_id", default, skip_serializing_if = "Option::is_none")]
    pub video_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub season: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub episode: Option<i32>,
    #[serde(default)]
    pub title: String,
    #[serde(rename = "episode_title", default, skip_serializing_if = "Option::is_none")]
    pub episode_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poster: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<PartySource>,
}

impl PartyMedia {
    pub fn key(&self) -> String {
        party_media_key(&self.meta_type, &self.meta_id, self.season, self.episode)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartyStream {
    #[serde(rename = "media_key")]
    pub media_key: String,
    pub url: String,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(rename = "response_headers", default)]
    pub response_headers: HashMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(rename = "addon_name", default)]
    pub addon_name: String,
    #[serde(rename = "addon_id", default)]
    pub addon_id: String,
    #[serde(rename = "addon_logo", default, skip_serializing_if = "Option::is_none")]
    pub addon_logo: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
    #[serde(rename = "video_size", default, skip_serializing_if = "Option::is_none")]
    pub video_size: Option<i64>,
    #[serde(rename = "binge_group", default, skip_serializing_if = "Option::is_none")]
    pub binge_group: Option<String>,
    #[serde(rename = "stream_type", default, skip_serializing_if = "Option::is_none")]
    pub stream_type: Option<String>,
    #[serde(default)]
    pub badges: Vec<StreamBadge>,
    #[serde(rename = "clear_keys", default, skip_serializing_if = "Option::is_none")]
    pub clear_keys: Option<String>,
}

impl PartyStream {
    pub fn to_stream_item(&self) -> StreamItem {
        StreamItem {
            name: self.name.clone(),
            title: None,
            description: self.description.clone(),
            url: Some(self.url.clone()),
            info_hash: None,
            file_idx: None,
            external_url: None,
            yt_id: None,
            sources: Vec::new(),
            source_name: None,
            addon_name: self.addon_name.clone(),
            addon_id: self.addon_id.clone(),
            addon_logo: self.addon_logo.clone(),
            stream_type: self.stream_type.clone(),
            behavior_hints: StreamBehaviorHints {
                binge_group: self.binge_group.clone(),
                not_web_ready: false,
                video_hash: None,
                video_size: self.video_size,
                filename: self.filename.clone(),
                proxy_headers: Some(StreamProxyHeaders {
                    request: Some(self.headers.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
                    response: Some(self.response_headers.iter().map(|(k, v)| (k.clone(), v.clone())).collect()),
                }),
                clear_keys: to_stream_clear_keys(self.clear_keys.clone().map(serde_json::Value::String).as_ref()),
            },
            client_resolve: None,
            debrid_cache_status: None,
            external_subtitles: Vec::new(),
            badges: self.badges.clone(),
            server_target: None,
            debrid_resolved: false,
            nzb_url: None,
            nzb_servers: Vec::new(),
            file_must_include: None,
            published_at: None,
            usenet_season: None,
            usenet_episode: None,
        }
    }
}

pub fn is_shareable_stream_url(url: &str) -> bool {
    // Kotlin: ^https?://(?!localhost|127\.|0\.0\.0\.0|\[::1])[^\s/]+ ignoring case (regex has no look-ahead).
    let lower = url.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://")) else {
        return false;
    };
    !["localhost", "127.", "0.0.0.0", "[::1]"].iter().any(|p| rest.starts_with(p))
        && rest.chars().next().is_some_and(|c| c != '/' && !matches!(c, ' ' | '\t' | '\n' | '\x0B' | '\x0C' | '\r'))
}

pub fn party_media_key(meta_type: &str, meta_id: &str, season: Option<i32>, episode: Option<i32>) -> String {
    [
        meta_type.to_lowercase(),
        meta_id.to_string(),
        season.map(|v| v.to_string()).unwrap_or_default(),
        episode.map(|v| v.to_string()).unwrap_or_default(),
    ]
    .join("|")
}

fn default_rate() -> f32 {
    1.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartyPlayback {
    pub seq: i64,
    #[serde(rename = "member_id", default, skip_serializing_if = "Option::is_none")]
    pub member_id: Option<String>,
    pub paused: bool,
    #[serde(rename = "position_ms")]
    pub position_ms: i64,
    #[serde(default = "default_rate")]
    pub rate: f32,
    pub at: i64,
    #[serde(rename = "media_key", default, skip_serializing_if = "Option::is_none")]
    pub media_key: Option<String>,
    #[serde(default)]
    pub waiting: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartyMember {
    pub id: String,
    #[serde(rename = "display_name")]
    pub display_name: String,
    #[serde(rename = "avatar_url", default, skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
    #[serde(rename = "avatar_color", default, skip_serializing_if = "Option::is_none")]
    pub avatar_color: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PartyMemberStatus {
    #[default]
    #[serde(rename = "browsing")]
    Browsing,
    #[serde(rename = "loading")]
    Loading,
    #[serde(rename = "buffering")]
    Buffering,
    #[serde(rename = "ready")]
    Ready,
    #[serde(rename = "behind")]
    Behind,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartyPresence {
    #[serde(rename = "member_id")]
    pub member_id: String,
    #[serde(default)]
    pub status: PartyMemberStatus,
    #[serde(rename = "media_key", default, skip_serializing_if = "Option::is_none")]
    pub media_key: Option<String>,
    #[serde(rename = "behind_ms", default, skip_serializing_if = "Option::is_none")]
    pub behind_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PartyError {
    NotFound,
    Full,
    Removed,
    Ended,
    RateLimited,
    SignInRequired,
    Unavailable,
    Network,
}

pub fn party_error_of(code: Option<&str>) -> Option<PartyError> {
    Some(match code? {
        "party_not_found" => PartyError::NotFound,
        "party_full" => PartyError::Full,
        "removed" | "not_member" => PartyError::Removed,
        "party_ended" => PartyError::Ended,
        "rate_limited" => PartyError::RateLimited,
        "unavailable" => PartyError::Unavailable,
        _ => PartyError::Network,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct ActiveParty {
    pub id: String,
    pub code: String,
    pub member_id: String,
    pub host_member_id: Option<String>,
    pub members: Vec<PartyMember>,
    pub presence: HashMap<String, PartyPresence>,
    pub media: PartyMedia,
    pub max_members: i32,
    pub connected: bool,
    pub host_only: bool,
    pub sharing: bool,
}

impl ActiveParty {
    pub fn is_host(&self) -> bool {
        Some(&self.member_id) == self.host_member_id.as_ref()
    }
    pub fn can_control(&self) -> bool {
        !self.host_only || self.is_host()
    }
    pub fn member(&self, id: Option<&str>) -> Option<&PartyMember> {
        self.members.iter().find(|m| Some(m.id.as_str()) == id)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartyUiState {
    pub party: Option<ActiveParty>,
    pub busy: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PartyEvent {
    MemberJoined { name: String },
    MemberLeft { name: String },
    Removed,
    Ended,
    MediaChanged { media: PartyMedia },
    ControlChanged { host_only: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PartyAction {
    Paused,
    Resumed,
    Seeked,
    Speed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PartyNotice {
    pub name: String,
    pub action: PartyAction,
    pub position_ms: i64,
    pub rate: f32,
}

fn default_max_members() -> i32 {
    3
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct PartyInfo {
    pub id: String,
    pub code: String,
    #[serde(default)]
    pub host_member_id: Option<String>,
    #[serde(default)]
    pub host_only: bool,
    pub media: PartyMedia,
    #[serde(default)]
    pub playback: Option<PartyPlayback>,
    #[serde(default = "default_max_members")]
    pub max_members: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PartySnapshot {
    pub party: Option<PartyInfo>,
    pub members: Vec<PartyMember>,
    pub member_id: Option<String>,
    pub server_time_ms: Option<i64>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct PartyChatPayload {
    pub id: i64,
    pub member_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub avatar_color: Option<String>,
    pub body: String,
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub sent_at: i64,
    #[serde(default)]
    pub mine: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PartyChatSendResult {
    pub message: Option<PartyChatPayload>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PartyChatHistory {
    pub messages: Vec<PartyChatPayload>,
    pub error: Option<String>,
}

/// Port of PartyStreamTest.
#[cfg(test)]
mod tests {
    use super::*;

    fn stream() -> PartyStream {
        serde_json::from_value(serde_json::json!({
            "media_key": "movie|tt1||",
            "url": "https://cdn.example.com/movie.mkv",
            "headers": {"Referer": "https://example.com"},
            "name": "TB HD",
            "addon_name": "Torrentio",
            "addon_id": "addon:torrentio",
            "filename": "movie.mkv",
            "video_size": 1_500_000_000_i64,
        }))
        .unwrap()
    }

    #[test]
    fn only_remote_web_links_can_be_shared() {
        assert!(is_shareable_stream_url("https://cdn.example.com/movie.mkv"));
        assert!(is_shareable_stream_url("http://192.168.1.20:8096/video"));
        for url in [
            "http://127.0.0.1:11470/stream",
            "http://localhost:8080/video",
            "http://[::1]:8080/video",
            "http://0.0.0.0/video",
            "file:///data/movie.mkv",
            "magnet:?xt=urn:btih:abc",
        ] {
            assert!(!is_shareable_stream_url(url), "{url}");
        }
    }

    #[test]
    fn a_shared_stream_keeps_card_details_and_survives_the_wire() {
        let shared = stream();
        let item = shared.to_stream_item();
        assert_eq!(item.url.as_deref(), Some("https://cdn.example.com/movie.mkv"));
        assert_eq!(item.addon_name, "Torrentio");
        assert_eq!(item.behavior_hints.video_size, Some(1_500_000_000));
        assert_eq!(item.behavior_hints.filename.as_deref(), Some("movie.mkv"));
        let wire = serde_json::to_string(&shared).unwrap();
        assert_eq!(serde_json::from_str::<PartyStream>(&wire).unwrap(), shared);
    }
}

#[cfg(test)]
#[path = "party_models_tests.rs"]
mod ported_tests;
