//! Kotlin features/party/PartyModels.kt

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::streams::{StreamBadge, StreamItem};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PartySource {
    #[serde(rename = "info_hash", default)]
    pub info_hash: Option<String>,
    #[serde(rename = "file_idx", default)]
    pub file_idx: Option<i32>,
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(rename = "video_size", default)]
    pub video_size: Option<i64>,
    #[serde(rename = "binge_group", default)]
    pub binge_group: Option<String>,
    #[serde(rename = "addon_id", default)]
    pub addon_id: Option<String>,
    #[serde(default)]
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
    #[serde(rename = "video_id", default)]
    pub video_id: Option<String>,
    #[serde(default)]
    pub season: Option<i32>,
    #[serde(default)]
    pub episode: Option<i32>,
    #[serde(default)]
    pub title: String,
    #[serde(rename = "episode_title", default)]
    pub episode_title: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub poster: Option<String>,
    #[serde(default)]
    pub background: Option<String>,
    #[serde(default)]
    pub logo: Option<String>,
    #[serde(default)]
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
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(rename = "addon_name", default)]
    pub addon_name: String,
    #[serde(rename = "addon_id", default)]
    pub addon_id: String,
    #[serde(rename = "addon_logo", default)]
    pub addon_logo: Option<String>,
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(rename = "video_size", default)]
    pub video_size: Option<i64>,
    #[serde(rename = "binge_group", default)]
    pub binge_group: Option<String>,
    #[serde(rename = "stream_type", default)]
    pub stream_type: Option<String>,
    #[serde(default)]
    pub badges: Vec<StreamBadge>,
    #[serde(rename = "clear_keys", default)]
    pub clear_keys: Option<String>,
}

impl PartyStream {
    pub fn to_stream_item(&self) -> StreamItem {
        todo!()
    }
}

pub fn is_shareable_stream_url(url: &str) -> bool {
    let _ = url;
    todo!()
}

pub fn party_media_key(meta_type: &str, meta_id: &str, season: Option<i32>, episode: Option<i32>) -> String {
    let _ = (meta_type, meta_id, season, episode);
    todo!()
}

fn default_rate() -> f32 {
    1.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartyPlayback {
    pub seq: i64,
    #[serde(rename = "member_id", default)]
    pub member_id: Option<String>,
    pub paused: bool,
    #[serde(rename = "position_ms")]
    pub position_ms: i64,
    #[serde(default = "default_rate")]
    pub rate: f32,
    pub at: i64,
    #[serde(rename = "media_key", default)]
    pub media_key: Option<String>,
    #[serde(default)]
    pub waiting: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartyMember {
    pub id: String,
    #[serde(rename = "display_name")]
    pub display_name: String,
    #[serde(rename = "avatar_url", default)]
    pub avatar_url: Option<String>,
    #[serde(rename = "avatar_color", default)]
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
    #[serde(rename = "media_key", default)]
    pub media_key: Option<String>,
    #[serde(rename = "behind_ms", default)]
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
    let _ = code;
    todo!()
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
