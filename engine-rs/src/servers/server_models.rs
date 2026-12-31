//! Port of ServerModels.kt.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::content::MetaDetails;
use crate::home::MetaPreview;
use crate::streams::StreamSubtitle;
use crate::tracking::TrackingExternalIds;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ServerMediaKind {
    #[serde(rename = "MOVIE")]
    Movie,
    #[serde(rename = "SERIES")]
    Series,
    #[serde(rename = "COLLECTION")]
    Collection,
    #[serde(rename = "MIXED")]
    Mixed,
}

impl ServerMediaKind {
    pub fn content_type(&self) -> &'static str {
        match self {
            Self::Movie => "movie",
            Self::Series => "series",
            Self::Collection => "collection",
            Self::Mixed => "mixed",
        }
    }

    pub fn from_content_type(kind: Option<&str>) -> Option<ServerMediaKind> {
        match kind.map(|k| k.trim().to_lowercase()).as_deref() {
            Some("movie") | Some("film") => Some(Self::Movie),
            Some("series") | Some("show") | Some("tv") => Some(Self::Series),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerLibrary {
    pub id: String,
    pub name: String,
    pub kind: ServerMediaKind,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub selected: bool,
}

impl ServerLibrary {
    pub fn holds(&self, kind: ServerMediaKind) -> bool {
        self.kind == kind || (self.kind == ServerMediaKind::Mixed && kind != ServerMediaKind::Collection)
    }
}

pub(crate) fn default_true() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerConnection {
    pub id: String,
    pub provider_id: String,
    pub name: String,
    pub address: String,
    pub remote_server_id: String,
    pub remote_user_id: String,
    pub user_name: String,
    pub credential_ref: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub libraries: Vec<ServerLibrary>,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub use_catalog_metadata: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub import_watch_state: bool,
}

impl ServerConnection {
    /// Kotlin `val selectedLibraries`.
    pub fn selected_libraries_all(&self) -> Vec<ServerLibrary> {
        self.libraries.iter().filter(|l| l.selected).cloned().collect()
    }

    /// Kotlin `fun selectedLibraries(kind)`.
    pub fn selected_libraries(&self, kind: ServerMediaKind) -> Vec<ServerLibrary> {
        self.libraries.iter().filter(|l| l.selected && l.holds(kind)).cloned().collect()
    }
}

#[derive(Clone, PartialEq)]
pub struct ServerSession {
    pub connection: ServerConnection,
    pub token: String,
}

impl std::fmt::Debug for ServerSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ServerSession(connection={})", self.connection.id)
    }
}

#[derive(Clone, PartialEq)]
pub struct ServerSignIn {
    pub address: String,
    pub server_name: String,
    pub server_id: String,
    pub user_id: String,
    pub user_name: String,
    pub token: String,
}

impl std::fmt::Debug for ServerSignIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ServerSignIn(serverId={})", self.server_id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerItemRef {
    pub connection_id: String,
    pub item_id: String,
}

impl ServerItemRef {
    pub const PREFIX: &'static str = "srv1:";

    pub fn encode(&self) -> String {
        format!("{}{}:{}", Self::PREFIX, self.connection_id, self.item_id.replace('%', "%25").replace(':', "%3A"))
    }

    pub fn is_server_id(id: Option<&str>) -> bool {
        id.is_some_and(|id| id.starts_with(Self::PREFIX))
    }

    pub fn parse(id: Option<&str>) -> Option<ServerItemRef> {
        let body = id?.strip_prefix(Self::PREFIX)?;
        let separator = body.find(':')?;
        if separator == 0 || separator == body.len() - 1 {
            return None;
        }
        let item = &body[separator + 1..];
        if item.contains(':') {
            return None;
        }
        let item_id = item.replace("%3A", ":").replace("%3a", ":").replace("%25", "%");
        Some(ServerItemRef { connection_id: body[..separator].to_string(), item_id })
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerPlaybackTarget {
    pub item: ServerItemRef,
    pub media_source_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerPage<T> {
    pub items: Vec<T>,
    pub total_count: Option<i32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerTitle {
    pub preview: MetaPreview,
    pub external_ids: TrackingExternalIds,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerItemDetails {
    pub meta: MetaDetails,
    pub external_ids: TrackingExternalIds,
    pub user_states: Vec<ServerUserState>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerUserState {
    pub video_id: String,
    pub position_ms: i64,
    pub duration_ms: i64,
    pub played: bool,
    pub last_played_epoch_ms: Option<i64>,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub title: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerCandidate {
    pub target: ServerPlaybackTarget,
    pub title: String,
    pub description: Option<String>,
    pub filename: Option<String>,
    pub size_bytes: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerPlaybackRequest {
    pub target: ServerPlaybackTarget,
    pub capabilities: ServerPlayerCapabilities,
    pub audio_stream_index: Option<i32>,
    pub subtitle_stream_index: Option<i32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerPlayerCapabilities {
    pub direct_play_all: bool,
    /// Kotlin default true.
    pub allow_direct_play: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerPlayMethod {
    DirectPlay,
    DirectStream,
    Transcode,
}

impl ServerPlayMethod {
    pub fn wire_name(&self) -> &'static str {
        match self {
            Self::DirectPlay => "DirectPlay",
            Self::DirectStream => "DirectStream",
            Self::Transcode => "Transcode",
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct ServerPlaybackSession {
    pub target: ServerPlaybackTarget,
    pub media_source_id: String,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub subtitles: Vec<StreamSubtitle>,
    pub play_session_id: Option<String>,
    pub play_method: ServerPlayMethod,
    pub audio_tracks: Vec<ServerTrack>,
    pub burn_in_subtitles: Vec<ServerTrack>,
    pub transcode_reasons: Vec<String>,
}

impl std::fmt::Debug for ServerPlaybackSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ServerPlaybackSession(item={}, method={:?})", self.target.item.item_id, self.play_method)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerTrack {
    pub index: i32,
    pub label: String,
    pub language: Option<String>,
    pub selected: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerPlaybackEventType {
    Start,
    Progress,
    Pause,
    Resume,
    Stop,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ServerPlaybackEvent {
    pub kind: ServerPlaybackEventType,
    pub position_ms: i64,
    pub is_paused: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ServerFailure {
    AuthRequired,
    Forbidden,
    Unreachable,
    Unsupported,
    NotFound,
    Incomplete,
    RemotePlaybackBlocked,
    Failed,
}

impl ServerFailure {
    /// Kotlin enum `name`.
    pub fn name(&self) -> &'static str {
        match self {
            Self::AuthRequired => "AUTH_REQUIRED",
            Self::Forbidden => "FORBIDDEN",
            Self::Unreachable => "UNREACHABLE",
            Self::Unsupported => "UNSUPPORTED",
            Self::NotFound => "NOT_FOUND",
            Self::Incomplete => "INCOMPLETE",
            Self::RemotePlaybackBlocked => "REMOTE_PLAYBACK_BLOCKED",
            Self::Failed => "FAILED",
        }
    }
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct ServerException {
    pub failure: ServerFailure,
    pub message: String,
    /// Silo error code carried along (Kotlin extension `siloCode`).
    pub silo_code: Option<String>,
}

impl ServerException {
    /// Marks an answer that belongs to another server list (Kotlin's CancellationException): callers drop it.
    pub const SCOPE_CHANGED: &'static str = "Server scope changed";

    pub fn is_scope_changed(&self) -> bool {
        self.message == Self::SCOPE_CHANGED
    }

    pub fn new(failure: ServerFailure, message: Option<String>) -> Self {
        let message = message.unwrap_or_else(|| failure.name().to_string());
        Self { failure, message, silo_code: None }
    }
}

/// Port of ServerItemRefTest.
#[cfg(test)]
mod item_ref_tests {
    use super::*;

    fn item(connection: &str, id: &str) -> ServerItemRef {
        ServerItemRef { connection_id: connection.into(), item_id: id.into() }
    }

    #[test]
    fn opaque_ids_round_trip() {
        for id in ["5f1c0d2e9a8b4c3d", "12345", "a:b%c", "movie/42"] {
            let reference = item("c1a2b3", id);
            assert_eq!(ServerItemRef::parse(Some(&reference.encode())), Some(reference));
        }
        assert_ne!(item("c111", "42").encode(), item("c222", "42").encode());
    }

    #[test]
    fn non_server_ids_are_ignored() {
        for id in ["tt0111161", "tmdb:550", "srv1:", "srv1:c1:"] {
            assert_eq!(ServerItemRef::parse(Some(id)), None, "{id}");
        }
        assert!(!ServerItemRef::is_server_id(Some("tt0111161")));
        assert!(ServerItemRef::is_server_id(Some(&item("c1", "x").encode())));
    }

    #[test]
    fn encoded_ids_carry_no_external_identity() {
        assert!(!crate::tracking::tracking_media::parse_tracking_external_ids(Some(&item("c1", "12345").encode())).has_any());
        let encoded = item("c9f", "7").encode();
        let parts: Vec<&str> = encoded.split(':').collect();
        assert!(parts[parts.len() - 2].parse::<i32>().is_err());
    }
}
