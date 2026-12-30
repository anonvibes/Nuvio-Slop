//! Port of ServerMatcher.kt. Kotlin's constructor lambdas (cachedMeta, fetchMeta, originalTitle, nowMs) default to the
//! metadata/content areas; the body reaches them through `core.app()`.

use std::sync::Arc;

use crate::core::Core;
use crate::tracking::TrackingExternalIds;

use super::server_models::{ServerConnection, ServerItemRef, ServerMediaKind};
use super::server_provider::ServerIndexEntry;

#[derive(Clone, Debug, PartialEq)]
pub struct MatchRequest {
    pub kind: ServerMediaKind,
    pub parent_id: String,
    pub ids: TrackingExternalIds,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub name: Option<String>,
    pub year: Option<i32>,
}

pub struct LibraryIndex {
    #[allow(dead_code)]
    entries: Vec<ServerIndexEntry>,
}

impl LibraryIndex {
    pub fn new(entries: Vec<ServerIndexEntry>) -> Self {
        Self { entries }
    }

    pub fn lookup(&self, ids: &TrackingExternalIds) -> Vec<String> {
        let _ = ids;
        todo!()
    }
}

/// Kotlin `ServerMatcher.shared` is this instance (`app.servers.server_matcher`).
pub struct ServerMatcher {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl ServerMatcher {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub fn request(&self, kind: &str, video_id: &str, season: Option<i32>, episode: Option<i32>) -> Option<MatchRequest> {
        todo!("{kind} {video_id} {season:?} {episode:?}")
    }

    pub fn supports(&self, connection: &ServerConnection, kind: ServerMediaKind) -> bool {
        todo!("{} {kind:?}", connection.id)
    }

    pub async fn match_items(&self, connection: &ServerConnection, request: &MatchRequest, force_refresh: bool) -> anyhow::Result<Vec<ServerItemRef>> {
        todo!("{} {:?} {force_refresh}", connection.id, request.kind)
    }
}
