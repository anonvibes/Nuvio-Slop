//! SimklSyncRemote.kt and SimklSyncEngine.kt.
use std::sync::Arc;

use async_trait::async_trait;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::core::Core;

use super::simkl_api_client::{SimklApiRequest, SimklHttpMethod};
use super::simkl_playback_merge::merge_fetched_playback;
use super::simkl_anime_id_preference::SimklAnimeIdPreference;
use super::simkl_playback_reconciliation::reconcile_watched_playback;
use super::simkl_scrobble_reconciliation::matches_target;
use super::simkl_sync_models::*;

pub enum SimklAllItemsRequest {
    Bootstrap(SimklMediaType),
    Changes(String),
    CurrentIds,
}

#[async_trait]
pub trait SimklSyncRemote: Send + Sync {
    async fn fetch_activities(&self) -> anyhow::Result<SimklActivities>;
    async fn fetch_all_items(&self, request: SimklAllItemsRequest) -> anyhow::Result<SimklAllItemsResponse>;
    async fn fetch_playback(&self) -> anyhow::Result<Vec<SimklPlaybackSession>>;
}

/// Kotlin `SimklApiSyncRemote`.
pub struct SimklApiSyncRemote(pub Arc<Core>);

impl SimklApiSyncRemote {
    async fn get(&self, path: String, query: Vec<(String, String)>) -> anyhow::Result<String> {
        let mut request = SimklApiRequest::new(SimklHttpMethod::Get, path);
        request.query = query;
        Ok(self.0.app().tracking.simkl_api.execute(request).await?.body)
    }
}

fn decode<T: DeserializeOwned>(body: &str) -> anyhow::Result<T> {
    Ok(serde_json::from_str(body)?)
}

pub fn decode_all_items(body: &str) -> anyhow::Result<SimklAllItemsResponse> {
    Ok(match serde_json::from_str::<Value>(body)? {
        Value::Null => SimklAllItemsResponse::default(),
        Value::Array(list) if list.is_empty() => SimklAllItemsResponse::default(),
        element => serde_json::from_value(element)?,
    })
}

#[async_trait]
impl SimklSyncRemote for SimklApiSyncRemote {
    async fn fetch_activities(&self) -> anyhow::Result<SimklActivities> {
        decode(&self.get("/sync/activities".into(), Vec::new()).await?)
    }

    async fn fetch_all_items(&self, request: SimklAllItemsRequest) -> anyhow::Result<SimklAllItemsResponse> {
        let path = match &request {
            SimklAllItemsRequest::Bootstrap(media_type) => format!("/sync/all-items/{}", media_type.api_value()),
            _ => "/sync/all-items".to_string(),
        };
        let mut query: Vec<(String, String)> = Vec::new();
        let mut add = |k: &str, v: &str| query.push((k.to_string(), v.to_string()));
        if let SimklAllItemsRequest::Changes(date_from) = &request {
            add("date_from", date_from);
        }
        if let SimklAllItemsRequest::CurrentIds = request {
            add("extended", "simkl_ids_only");
        } else {
            add("extended", "full_anime_seasons");
            add("episode_watched_at", "yes");
            add("episode_tvdb_id", "yes");
            add("include_all_episodes", "yes");
            add("language", "en");
        }
        decode_all_items(&self.get(path, query).await?)
    }

    async fn fetch_playback(&self) -> anyhow::Result<Vec<SimklPlaybackSession>> {
        decode(&self.get("/sync/playback".into(), Vec::new()).await?)
    }
}

pub struct SimklSyncEngine<'a> {
    pub remote: &'a dyn SimklSyncRemote,
    pub now_epoch_ms: &'a (dyn Fn() -> i64 + Send + Sync),
    /// The anime ID choice the playback rows are compared by.
    pub preference: SimklAnimeIdPreference,
}

impl SimklSyncEngine<'_> {
    pub async fn synchronize(&self, current: &SimklSyncSnapshot) -> anyhow::Result<SimklSyncSnapshot> {
        if !current.is_initialized {
            return self.initial_sync().await;
        }
        let activities = self.remote.fetch_activities().await?;
        if activities.all == current.watermark {
            return Ok(SimklSyncSnapshot {
                activities: Some(activities),
                last_checked_at_epoch_ms: Some((self.now_epoch_ms)()),
                ..current.clone()
            });
        }
        let Some(watermark) = current.watermark.clone() else { return self.initial_sync().await };

        let previous = current.activities.as_ref();
        let mut entries = current.entries.clone();
        if has_all_items_activity_changed(previous, &activities) {
            let delta = self.remote.fetch_all_items(SimklAllItemsRequest::Changes(watermark)).await?;
            entries = merge_delta(&entries, &delta);
        }
        if changed(previous, &activities, |d| &d.removed_from_list) {
            let authoritative = self.remote.fetch_all_items(SimklAllItemsRequest::CurrentIds).await?;
            entries = reconcile_removed_entries(&entries, &authoritative);
        }
        let playback = if changed(previous, &activities, |d| &d.playback) {
            merge_fetched_playback(self.remote.fetch_playback().await?, &current.playback)
        } else {
            current.playback.clone()
        };
        let now = (self.now_epoch_ms)();
        Ok(reconcile_watched_playback(self.preference, SimklSyncSnapshot {
            watermark: activities.all.clone(),
            activities: Some(activities),
            entries,
            playback,
            last_synced_at_epoch_ms: Some(now),
            last_checked_at_epoch_ms: Some(now),
            ..current.clone()
        }))
    }

    async fn initial_sync(&self) -> anyhow::Result<SimklSyncSnapshot> {
        let mut entries = Vec::new();
        for media_type in SimklMediaType::ENTRIES {
            entries.extend(self.remote.fetch_all_items(SimklAllItemsRequest::Bootstrap(media_type)).await?.entries_for(media_type));
        }
        let playback = self.remote.fetch_playback().await?;
        let activities = self.remote.fetch_activities().await?;
        let now = (self.now_epoch_ms)();
        let mut seen = std::collections::HashSet::new();
        entries.retain(|e| seen.insert(e.stable_key()));
        Ok(reconcile_watched_playback(self.preference, SimklSyncSnapshot {
            is_initialized: true,
            watermark: activities.all.clone(),
            activities: Some(activities),
            entries,
            playback,
            last_synced_at_epoch_ms: Some(now),
            last_checked_at_epoch_ms: Some(now),
        }))
    }
}

pub fn merge_delta(current: &[SimklLibraryEntry], delta: &SimklAllItemsResponse) -> Vec<SimklLibraryEntry> {
    let mut merged: Vec<(String, SimklLibraryEntry)> = Vec::new();
    let put = |merged: &mut Vec<(String, SimklLibraryEntry)>, key: String, entry: SimklLibraryEntry| {
        match merged.iter_mut().find(|(k, _)| *k == key) {
            Some(held) => held.1 = entry,
            None => merged.push((key, entry)),
        }
    };
    for entry in current {
        if let Some(key) = entry.stable_key() {
            put(&mut merged, key, entry.clone());
        }
    }
    for media_type in delta.present_types() {
        for entry in delta.entries_for(media_type) {
            let Some(key) = entry.stable_key() else { continue };
            // A mark made here has no Simkl id until the server sends the title back with one.
            if let Some(media) = entry.media().filter(|m| simkl_id_value(&m.ids).is_some()) {
                merged.retain(|(_, held)| {
                    !(held.media().and_then(|m| simkl_id_value(&m.ids)).is_none()
                        && (held.media_type == SimklMediaType::Movies) == (entry.media_type == SimklMediaType::Movies)
                        && held.media().is_some_and(|m| matches_target(m, media)))
                });
            }
            put(&mut merged, key, entry);
        }
    }
    sorted(merged.into_iter().map(|(_, e)| e).collect())
}

pub fn reconcile_removed_entries(current: &[SimklLibraryEntry], authoritative: &SimklAllItemsResponse) -> Vec<SimklLibraryEntry> {
    let allowed: std::collections::HashSet<String> = SimklMediaType::ENTRIES
        .into_iter()
        .flat_map(|t| authoritative.entries_for(t))
        .filter_map(|e| e.stable_key())
        .collect();
    sorted(current.iter().filter(|e| e.stable_key().is_some_and(|k| allowed.contains(&k))).cloned().collect())
}

fn sorted(mut entries: Vec<SimklLibraryEntry>) -> Vec<SimklLibraryEntry> {
    entries.sort_by_cached_key(|e| {
        (e.media_type, e.media().and_then(|m| m.title.clone()).unwrap_or_default().to_lowercase(), e.stable_key().unwrap_or_default())
    });
    entries
}

fn has_all_items_activity_changed(previous: Option<&SimklActivities>, current: &SimklActivities) -> bool {
    let Some(previous) = previous else { return true };
    SimklMediaType::ENTRIES.into_iter().any(|t| {
        let (a, b) = (current.domain(t), previous.domain(t));
        a.rated_at != b.rated_at
            || a.plantowatch != b.plantowatch
            || a.watching != b.watching
            || a.completed != b.completed
            || a.hold != b.hold
            || a.dropped != b.dropped
    })
}

fn changed(previous: Option<&SimklActivities>, current: &SimklActivities, field: fn(&SimklActivityDomain) -> &Option<String>) -> bool {
    let Some(previous) = previous else { return true };
    SimklMediaType::ENTRIES.into_iter().any(|t| field(previous.domain(t)) != field(current.domain(t)))
}
