//! Port of ServerUserStateProjection.kt.

use std::sync::Arc;

use serde_json::json;

use crate::core::Core;
use crate::watch::{WatchProgressEntry, WatchedItem};

use super::server_models::{ServerItemDetails, ServerItemRef, ServerMediaKind, ServerUserState};

pub struct ServerUserStateProjection {
    core: Arc<Core>,
}

impl ServerUserStateProjection {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub fn apply(&self, details: &ServerItemDetails) {
        let meta = &details.meta;
        let Some(reference) = ServerItemRef::parse(Some(&meta.id)) else { return };
        let app = self.core.app();
        let repository = &app.servers.server_repository;
        let Some(connection) = repository.connection(&reference.connection_id).filter(|c| c.import_watch_state) else {
            return;
        };
        let label = repository.source_label(&connection);
        let is_series = meta.type_ == ServerMediaKind::Series.content_type();

        let entries: Vec<WatchProgressEntry> = details
            .user_states
            .iter()
            .filter(|s| !s.played && s.position_ms > 0 && s.duration_ms > 0 && s.last_played_epoch_ms.is_some())
            .filter_map(|state| {
                // Built from JSON so the fields this area never sets keep their serde defaults.
                serde_json::from_value(json!({
                    "contentType": meta.type_,
                    "parentMetaId": meta.id,
                    "parentMetaType": meta.type_,
                    "videoId": state.video_id,
                    "title": meta.name,
                    "lastPositionMs": state.position_ms,
                    "durationMs": state.duration_ms,
                    "lastUpdatedEpochMs": state.last_played_epoch_ms.unwrap_or(0),
                }))
                .ok()
                .map(|base: WatchProgressEntry| WatchProgressEntry {
                    logo: meta.logo.clone(),
                    poster: meta.poster.clone(),
                    background: meta.background.clone(),
                    season_number: state.season.filter(|_| is_series),
                    episode_number: state.episode.filter(|_| is_series),
                    episode_title: state.title.clone().filter(|_| is_series),
                    provider_name: Some(label.clone()),
                    provider_addon_id: Some(format!("server:{}", connection.id)),
                    ..base
                })
            })
            .collect();
        app.watch.watch_progress_repository.apply_external_progress(entries);

        let watched = &app.watch.watched_repository;
        let is_watched = |state: &ServerUserState| {
            watched.is_watched(
                &meta.id,
                &meta.type_,
                state.season.filter(|_| is_series),
                state.episode.filter(|_| is_series),
            )
        };
        let to_item = |state: &ServerUserState| -> Option<WatchedItem> {
            serde_json::from_value(json!({
                "id": meta.id,
                "type": meta.type_,
                "name": meta.name,
                "poster": meta.poster,
                "season": state.season.filter(|_| is_series),
                "episode": state.episode.filter(|_| is_series),
                "videoId": Some(&state.video_id).filter(|_| is_series),
                "markedAtEpochMs": state.last_played_epoch_ms.unwrap_or(0),
            }))
            .ok()
        };
        let (played, unplayed): (Vec<&ServerUserState>, Vec<&ServerUserState>) = details
            .user_states
            .iter()
            .filter(|s| !is_series || (s.season.is_some() && s.episode.is_some()))
            .partition(|s| s.played);
        watched.mark_watched_locally(played.into_iter().filter(|s| !is_watched(s)).filter_map(to_item).collect());
        watched.unmark_watched_locally(unplayed.into_iter().filter(|s| is_watched(s)).filter_map(to_item).collect());
    }
}
