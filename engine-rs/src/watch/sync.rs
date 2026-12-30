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

pub struct SupabaseProgressSyncAdapter { #[allow(dead_code)] core: Arc<Core> }
impl SupabaseProgressSyncAdapter { pub fn new(core: Arc<Core>) -> Self { Self { core } } }
#[async_trait]
impl ProgressSyncAdapter for SupabaseProgressSyncAdapter {
    async fn pull(&self, profile_id: i32, since_last_watched: Option<i64>, limit: Option<i32>) -> anyhow::Result<Vec<ProgressSyncRecord>> { todo!() }
    async fn push(&self, profile_id: i32, entries: &[WatchProgressEntry]) -> anyhow::Result<()> { todo!() }
    async fn delete(&self, profile_id: i32, entries: &[WatchProgressEntry]) -> anyhow::Result<()> { todo!() }
}

pub struct SupabaseWatchedSyncAdapter { #[allow(dead_code)] core: Arc<Core> }
impl SupabaseWatchedSyncAdapter { pub fn new(core: Arc<Core>) -> Self { Self { core } } }
#[async_trait]
impl WatchedSyncAdapter for SupabaseWatchedSyncAdapter {
    async fn pull(&self, profile_id: i32, page_size: i32) -> anyhow::Result<Vec<WatchedItem>> { todo!() }
    async fn push(&self, profile_id: i32, items: &[WatchedItem]) -> anyhow::Result<()> { todo!() }
    async fn delete(&self, profile_id: i32, items: &[WatchedItem]) -> anyhow::Result<()> { todo!() }
}
