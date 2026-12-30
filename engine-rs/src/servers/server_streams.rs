//! Port of ServerStreams.kt.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::core::Core;
use crate::streams::{AddonStreamGroup, StreamBehaviorHints, StreamItem};

use super::server_messages::{message, server_failure};
use super::server_models::*;

pub type StreamLoader = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = anyhow::Result<Vec<StreamItem>>> + Send>> + Send + Sync>;

#[derive(Clone)]
pub struct ServerStreamSource {
    pub addon_id: String,
    pub addon_name: String,
    pub preferred: bool,
    loader: StreamLoader,
}

/// Kotlin compares this class by identity; here data fields plus the same loader Arc.
impl PartialEq for ServerStreamSource {
    fn eq(&self, other: &Self) -> bool {
        self.addon_id == other.addon_id
            && self.addon_name == other.addon_name
            && self.preferred == other.preferred
            && Arc::ptr_eq(&self.loader, &other.loader)
    }
}

impl std::fmt::Debug for ServerStreamSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerStreamSource")
            .field("addon_id", &self.addon_id)
            .field("addon_name", &self.addon_name)
            .field("preferred", &self.preferred)
            .finish_non_exhaustive()
    }
}

impl ServerStreamSource {
    pub fn new(addon_id: String, addon_name: String, preferred: bool, loader: StreamLoader) -> Self {
        Self { addon_id, addon_name, preferred, loader }
    }

    fn group(&self, streams: Vec<StreamItem>, is_loading: bool, error: Option<String>) -> AddonStreamGroup {
        AddonStreamGroup {
            addon_name: self.addon_name.clone(),
            addon_id: self.addon_id.clone(),
            streams,
            is_loading,
            error,
        }
    }

    pub fn loading_group(&self) -> AddonStreamGroup {
        self.group(Vec::new(), true, None)
    }

    pub async fn load(&self) -> AddonStreamGroup {
        match (self.loader)().await {
            Ok(streams) => self.group(streams, false, None),
            // The server list changed under the request: nothing to report.
            Err(error) if error.downcast_ref::<ServerException>().is_some_and(ServerException::is_scope_changed) => {
                self.group(Vec::new(), false, None)
            }
            Err(error) => self.group(Vec::new(), false, Some(message(server_failure(&error)).to_string())),
        }
    }
}

pub struct ServerStreams {
    core: Arc<Core>,
}

impl ServerStreams {
    pub const GROUP_PREFIX: &'static str = "server:";

    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub fn is_native_request(video_id: &str) -> bool {
        ServerItemRef::is_server_id(Some(video_id))
    }

    pub fn is_server_source_id(addon_id: Option<&str>) -> bool {
        addon_id.is_some_and(|id| id.starts_with(Self::GROUP_PREFIX))
    }

    /// `force_refresh` defaults to false in Kotlin.
    pub fn sources(
        &self,
        kind: &str,
        video_id: &str,
        season: Option<i32>,
        episode: Option<i32>,
        force_refresh: bool,
    ) -> Vec<ServerStreamSource> {
        let app = self.core.app();
        if let Some(reference) = ServerItemRef::parse(Some(video_id)) {
            let Some(connection) = app.servers.server_repository.connection(&reference.connection_id) else {
                return Vec::new();
            };
            let core = self.core.clone();
            let loader: StreamLoader = Arc::new(move || {
                let core = core.clone();
                let reference = reference.clone();
                Box::pin(async move { core.app().servers.server_streams.candidates(&reference).await })
            });
            return vec![self.source(&connection, true, loader)];
        }
        let connections = app.servers.server_repository.enabled_connections();
        if connections.is_empty() {
            return Vec::new();
        }
        let matcher = &app.servers.server_matcher;
        let Some(request) = matcher.request(kind, video_id, season, episode) else { return Vec::new() };
        connections
            .into_iter()
            .filter(|c| matcher.supports(c, request.kind))
            .map(|connection| {
                let core = self.core.clone();
                let request = request.clone();
                let target = connection.clone();
                let loader: StreamLoader = Arc::new(move || {
                    let core = core.clone();
                    let request = request.clone();
                    let connection = target.clone();
                    Box::pin(async move {
                        let app = core.app();
                        let matches =
                            app.servers.server_matcher.match_items(&connection, &request, force_refresh).await?;
                        let mut streams = Vec::new();
                        for reference in matches {
                            streams.extend(app.servers.server_streams.candidates(&reference).await?);
                        }
                        Ok(streams)
                    })
                });
                self.source(&connection, connection.use_catalog_metadata, loader)
            })
            .collect()
    }

    fn source(&self, connection: &ServerConnection, preferred: bool, loader: StreamLoader) -> ServerStreamSource {
        ServerStreamSource::new(
            group_id(&connection.id),
            self.core.app().servers.server_repository.source_label(connection),
            preferred,
            loader,
        )
    }

    pub async fn candidates(&self, r: &ServerItemRef) -> anyhow::Result<Vec<StreamItem>> {
        let app = self.core.app();
        let repository = &app.servers.server_repository;
        let connection = repository
            .connection(&r.connection_id)
            .ok_or_else(|| ServerException::new(ServerFailure::NotFound, None))?;
        let label = repository.source_label(&connection);
        let item_id = r.item_id.clone();
        let candidates = repository
            .call(&r.connection_id, move |provider, session| {
                let item_id = item_id.clone();
                async move { provider.candidates(&session, &item_id).await }
            })
            .await?;
        let mut streams = Vec::new();
        for candidate in candidates {
            let base: StreamItem = serde_json::from_value(
                serde_json::json!({ "addonName": label, "addonId": group_id(&connection.id) }),
            )?;
            streams.push(StreamItem {
                name: Some(candidate.title),
                description: candidate.description,
                source_name: Some(label.clone()),
                behavior_hints: StreamBehaviorHints {
                    filename: candidate.filename,
                    video_size: candidate.size_bytes,
                    ..Default::default()
                },
                server_target: Some(candidate.target),
                ..base
            });
        }
        Ok(streams)
    }
}

fn group_id(connection_id: &str) -> String {
    format!("{}{connection_id}", ServerStreams::GROUP_PREFIX)
}
