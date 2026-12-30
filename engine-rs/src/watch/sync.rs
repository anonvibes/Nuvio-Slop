//! Port of watching/sync/*.kt (interfaces). Kotlin interfaces -> async traits; the Supabase
//! implementations are plain structs held by the repositories.
use std::collections::BTreeSet;
use std::sync::Arc;

use async_trait::async_trait;

use crate::core::Core;
use super::watch_progress_models::WatchProgressEntry;
use super::watched_models::WatchedItem;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ProgressSyncRecord {
    pub content_id: String,
    pub content_type: String,
    pub video_id: String,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub position: i64,
    pub duration: i64,
    pub last_watched: i64,
    pub progress_key: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ProgressDeltaEvent {
    pub event_id: i64,
    pub operation: String,
    pub progress_key: String,
    pub content_id: String,
    pub content_type: String,
    pub video_id: String,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub position: i64,
    pub duration: i64,
    pub last_watched: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WatchedDeltaEvent {
    pub event_id: i64,
    pub operation: String,
    pub content_id: String,
    pub content_type: String,
    pub title: String,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub watched_at: i64,
}

#[async_trait]
pub trait ProgressSyncAdapter: Send + Sync {
    async fn pull(&self, profile_id: i32, since_last_watched: Option<i64>, limit: Option<i32>) -> anyhow::Result<Vec<ProgressSyncRecord>>;
    async fn get_delta_cursor(&self, _profile_id: i32) -> anyhow::Result<Option<i64>> { Ok(None) }
    async fn pull_delta(&self, _profile_id: i32, _since_event_id: i64, _limit: i32) -> anyhow::Result<Vec<ProgressDeltaEvent>> { Ok(Vec::new()) }
    async fn push(&self, profile_id: i32, entries: &[WatchProgressEntry]) -> anyhow::Result<()>;
    async fn delete(&self, profile_id: i32, entries: &[WatchProgressEntry]) -> anyhow::Result<()>;
}

#[async_trait]
pub trait WatchedSyncAdapter: Send + Sync {
    async fn pull(&self, profile_id: i32, page_size: i32) -> anyhow::Result<Vec<WatchedItem>>;
    async fn pull_fully_watched_series_keys(&self, _profile_id: i32) -> anyhow::Result<Option<BTreeSet<String>>> { Ok(None) }
    async fn pull_extra_watched_keys(&self, _profile_id: i32) -> anyhow::Result<BTreeSet<String>> { Ok(BTreeSet::new()) }
    /// Kotlin returns a Flow; Rust returns a StateFlow the caller collects.
    fn observe_extra_watched_keys(&self, _profile_id: i32) -> crate::core::StateFlow<BTreeSet<String>> { crate::core::StateFlow::new(BTreeSet::new()) }
    async fn get_delta_cursor(&self, _profile_id: i32) -> anyhow::Result<Option<i64>> { Ok(None) }
    async fn pull_delta(&self, _profile_id: i32, _since_event_id: i64, _limit: i32) -> anyhow::Result<Vec<WatchedDeltaEvent>> { Ok(Vec::new()) }
    async fn push(&self, profile_id: i32, items: &[WatchedItem]) -> anyhow::Result<()>;
    async fn delete(&self, profile_id: i32, items: &[WatchedItem]) -> anyhow::Result<()>;
}

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

#[derive(Clone, Debug, Serialize, Deserialize)]
struct WatchProgressSyncEntry {
    content_id: String,
    content_type: String,
    video_id: String,
    #[serde(default)] season: Option<i32>,
    #[serde(default)] episode: Option<i32>,
    #[serde(default)] position: i64,
    #[serde(default)] duration: i64,
    #[serde(default)] last_watched: i64,
    #[serde(default)] progress_key: String,
}

#[derive(Clone, Debug, Deserialize)]
struct WatchProgressDeltaSyncEntry {
    event_id: i64,
    operation: String,
    progress_key: String,
    #[serde(default)] content_id: String,
    #[serde(default)] content_type: String,
    #[serde(default)] video_id: String,
    #[serde(default)] season: Option<i32>,
    #[serde(default)] episode: Option<i32>,
    #[serde(default)] position: i64,
    #[serde(default)] duration: i64,
    #[serde(default)] last_watched: i64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct WatchedSyncItem {
    content_id: String,
    content_type: String,
    #[serde(default)] title: String,
    #[serde(default)] season: Option<i32>,
    #[serde(default)] episode: Option<i32>,
    #[serde(default)] watched_at: i64,
}

#[derive(Clone, Debug, Deserialize)]
struct WatchedDeltaSyncItem {
    event_id: i64,
    operation: String,
    content_id: String,
    content_type: String,
    #[serde(default)] title: String,
    #[serde(default)] season: Option<i32>,
    #[serde(default)] episode: Option<i32>,
    #[serde(default)] watched_at: i64,
}

#[derive(Clone, Debug, Serialize)]
struct WatchedDeleteKey { content_id: String, season: Option<i32>, episode: Option<i32> }

fn decode_list<T: serde::de::DeserializeOwned>(value: Value) -> anyhow::Result<Vec<T>> {
    Ok(serde_json::from_value(value)?)
}

/// Kotlin `decodeAs<Long>()`: the RPC answers a bare number.
fn decode_long(value: &Value) -> anyhow::Result<i64> {
    match value {
        Value::Number(n) => n.as_i64().ok_or_else(|| anyhow::anyhow!("not a long")),
        Value::String(s) => Ok(s.trim().parse()?),
        _ => Err(anyhow::anyhow!("unexpected delta cursor answer")),
    }
}

fn with_origin(core: &Core, mut params: Map<String, Value>) -> Value {
    crate::account::put_sync_origin_client_id(&core.app(), &mut params);
    Value::Object(params)
}

pub struct SupabaseProgressSyncAdapter { core: Arc<Core> }
impl SupabaseProgressSyncAdapter { pub fn new(core: Arc<Core>) -> Self { Self { core } } }
#[async_trait]
impl ProgressSyncAdapter for SupabaseProgressSyncAdapter {
    async fn get_delta_cursor(&self, profile_id: i32) -> anyhow::Result<Option<i64>> {
        let result = self.core.supabase.rpc("sync_get_watch_progress_delta_cursor", json!({ "p_profile_id": profile_id })).await?;
        Ok(Some(decode_long(&result)?))
    }
    async fn pull_delta(&self, profile_id: i32, since_event_id: i64, limit: i32) -> anyhow::Result<Vec<ProgressDeltaEvent>> {
        let result = self
            .core
            .supabase
            .rpc("sync_pull_watch_progress_delta", json!({ "p_profile_id": profile_id, "p_since_event_id": since_event_id, "p_limit": limit }))
            .await?;
        Ok(decode_list::<WatchProgressDeltaSyncEntry>(result)?
            .into_iter()
            .map(|e| ProgressDeltaEvent {
                event_id: e.event_id,
                operation: e.operation,
                progress_key: e.progress_key,
                content_id: e.content_id,
                content_type: e.content_type,
                video_id: e.video_id,
                season: e.season,
                episode: e.episode,
                position: e.position,
                duration: e.duration,
                last_watched: e.last_watched,
            })
            .collect())
    }
    async fn pull(&self, profile_id: i32, since_last_watched: Option<i64>, limit: Option<i32>) -> anyhow::Result<Vec<ProgressSyncRecord>> {
        let mut params = Map::new();
        params.insert("p_profile_id".into(), json!(profile_id));
        if let Some(s) = since_last_watched {
            params.insert("p_since_last_watched".into(), json!(s));
        }
        if let Some(l) = limit {
            params.insert("p_limit".into(), json!(l));
        }
        let result = self.core.supabase.rpc("sync_pull_watch_progress", Value::Object(params)).await?;
        Ok(decode_list::<WatchProgressSyncEntry>(result)?
            .into_iter()
            .map(|e| ProgressSyncRecord {
                progress_key: e.progress_key,
                content_id: e.content_id,
                content_type: e.content_type,
                video_id: e.video_id,
                season: e.season,
                episode: e.episode,
                position: e.position,
                duration: e.duration,
                last_watched: e.last_watched,
            })
            .collect())
    }
    async fn push(&self, profile_id: i32, entries: &[WatchProgressEntry]) -> anyhow::Result<()> {
        let sync_entries: Vec<WatchProgressSyncEntry> = entries
            .iter()
            .map(|e| WatchProgressSyncEntry {
                content_id: e.parent_meta_id.clone(),
                content_type: e.content_type.clone(),
                video_id: e.video_id.clone(),
                season: e.season_number,
                episode: e.episode_number,
                position: e.last_position_ms,
                duration: e.duration_ms,
                last_watched: e.last_updated_epoch_ms,
                progress_key: super::watch_progress_repository::resolved_progress_key(e),
            })
            .collect();
        let mut params = Map::new();
        params.insert("p_profile_id".into(), json!(profile_id));
        params.insert("p_entries".into(), serde_json::to_value(&sync_entries)?);
        let params = with_origin(&self.core, params);
        self.core.supabase.rpc("sync_push_watch_progress", params).await?;
        Ok(())
    }
    async fn delete(&self, profile_id: i32, entries: &[WatchProgressEntry]) -> anyhow::Result<()> {
        let keys: Vec<String> = entries.iter().map(super::watch_progress_repository::resolved_progress_key).collect();
        let mut params = Map::new();
        params.insert("p_profile_id".into(), json!(profile_id));
        params.insert("p_keys".into(), json!(keys));
        let params = with_origin(&self.core, params);
        self.core.supabase.rpc("sync_delete_watch_progress", params).await?;
        Ok(())
    }
}

pub struct SupabaseWatchedSyncAdapter { core: Arc<Core> }
impl SupabaseWatchedSyncAdapter { pub fn new(core: Arc<Core>) -> Self { Self { core } } }
#[async_trait]
impl WatchedSyncAdapter for SupabaseWatchedSyncAdapter {
    async fn get_delta_cursor(&self, profile_id: i32) -> anyhow::Result<Option<i64>> {
        let result = self.core.supabase.rpc("sync_get_watched_items_delta_cursor", json!({ "p_profile_id": profile_id })).await?;
        Ok(Some(decode_long(&result)?))
    }
    async fn pull_delta(&self, profile_id: i32, since_event_id: i64, limit: i32) -> anyhow::Result<Vec<WatchedDeltaEvent>> {
        let result = self
            .core
            .supabase
            .rpc("sync_pull_watched_items_delta", json!({ "p_profile_id": profile_id, "p_since_event_id": since_event_id, "p_limit": limit }))
            .await?;
        Ok(decode_list::<WatchedDeltaSyncItem>(result)?
            .into_iter()
            .map(|e| WatchedDeltaEvent {
                event_id: e.event_id,
                operation: e.operation,
                content_id: e.content_id,
                content_type: e.content_type,
                title: e.title,
                season: e.season,
                episode: e.episode,
                watched_at: e.watched_at,
            })
            .collect())
    }
    async fn pull(&self, profile_id: i32, page_size: i32) -> anyhow::Result<Vec<WatchedItem>> {
        let mut server_items: Vec<WatchedSyncItem> = Vec::new();
        let mut page = 1;
        loop {
            let result = self
                .core
                .supabase
                .rpc("sync_pull_watched_items", json!({ "p_profile_id": profile_id, "p_page": page, "p_page_size": page_size }))
                .await?;
            let page_items: Vec<WatchedSyncItem> = decode_list(result)?;
            let n = page_items.len();
            server_items.extend(page_items);
            if (n as i64) < page_size as i64 {
                break;
            }
            page += 1;
        }
        Ok(server_items
            .into_iter()
            .map(|s| WatchedItem {
                id: s.content_id,
                r#type: s.content_type,
                name: s.title,
                poster: None,
                release_info: None,
                season: s.season,
                episode: s.episode,
                video_id: None,
                tracking_provider_id: None,
                tracking_provider_item_id: None,
                tracking_source_url: None,
                marked_at_epoch_ms: super::watched_models::normalize_watched_marked_at_epoch_ms(s.watched_at),
            })
            .collect())
    }
    async fn push(&self, profile_id: i32, items: &[WatchedItem]) -> anyhow::Result<()> {
        let sync_items: Vec<WatchedSyncItem> = items
            .iter()
            .map(|i| WatchedSyncItem {
                content_id: i.id.clone(),
                content_type: i.r#type.clone(),
                title: i.name.clone(),
                season: i.season,
                episode: i.episode,
                watched_at: super::watched_models::normalize_watched_marked_at_epoch_ms(i.marked_at_epoch_ms),
            })
            .collect();
        let mut params = Map::new();
        params.insert("p_profile_id".into(), json!(profile_id));
        params.insert("p_items".into(), serde_json::to_value(&sync_items)?);
        let params = with_origin(&self.core, params);
        self.core.supabase.rpc("sync_push_watched_items", params).await?;
        Ok(())
    }
    async fn delete(&self, profile_id: i32, items: &[WatchedItem]) -> anyhow::Result<()> {
        let keys: Vec<WatchedDeleteKey> =
            items.iter().map(|i| WatchedDeleteKey { content_id: i.id.clone(), season: i.season, episode: i.episode }).collect();
        let mut params = Map::new();
        params.insert("p_profile_id".into(), json!(profile_id));
        params.insert("p_keys".into(), serde_json::to_value(&keys)?);
        let params = with_origin(&self.core, params);
        self.core.supabase.rpc("sync_delete_watched_items", params).await?;
        Ok(())
    }
}
