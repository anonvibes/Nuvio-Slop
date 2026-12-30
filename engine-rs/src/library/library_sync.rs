//! library/sync: LibrarySyncPaging.kt and SupabaseLibrarySyncAdapter.kt.

use std::future::Future;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::core::Core;
use crate::home::{to_poster_shape, PosterShape};

use super::library_models::{blank_library_item, LibraryDeltaEvent, LibraryItem, LibrarySyncAdapter, LibrarySyncKey, LIBRARY_MUTATION_BATCH_SIZE};

pub async fn collect_offset_pages<T, F, Fut>(page_size: i32, mut fetch_page: F) -> anyhow::Result<Vec<T>>
where
    F: FnMut(i32, i32) -> Fut,
    Fut: Future<Output = anyhow::Result<Vec<T>>>,
{
    anyhow::ensure!(page_size > 0, "page size must be positive");
    let mut items = Vec::new();
    let mut offset = 0;
    loop {
        let page = fetch_page(page_size, offset).await?;
        let short = page.len() < page_size as usize;
        items.extend(page);
        if short {
            return Ok(items);
        }
        offset += page_size;
    }
}

/// `apply_page` returns the next cursor, or None to stop.
pub async fn consume_cursor_pages<T, F, Fut, A>(initial_cursor: i64, page_size: i32, mut fetch_page: F, mut apply_page: A) -> anyhow::Result<i64>
where
    F: FnMut(i64, i32) -> Fut,
    Fut: Future<Output = anyhow::Result<Vec<T>>>,
    A: FnMut(Vec<T>, i64) -> Option<i64>,
{
    anyhow::ensure!(page_size > 0, "page size must be positive");
    let mut cursor = initial_cursor;
    loop {
        let page = fetch_page(cursor, page_size).await?;
        if page.is_empty() {
            return Ok(cursor);
        }
        let len = page.len();
        let Some(next) = apply_page(page, cursor) else { return Ok(cursor) };
        anyhow::ensure!(next > cursor, "cursor did not advance");
        cursor = next;
        if len < page_size as usize {
            return Ok(cursor);
        }
    }
}

fn default_shape() -> String {
    "POSTER".to_string()
}

#[derive(Serialize, Deserialize)]
struct LibrarySyncItem {
    content_id: String,
    content_type: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    poster: Option<String>,
    #[serde(default = "default_shape")]
    poster_shape: String,
    #[serde(default)]
    background: Option<String>,
    #[serde(default)]
    logo: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    release_info: Option<String>,
    #[serde(default)]
    imdb_rating: Option<f32>,
    #[serde(default)]
    genres: Vec<String>,
    #[serde(default)]
    addon_base_url: Option<String>,
    #[serde(default)]
    added_at: i64,
}

#[derive(Deserialize)]
struct LibraryDeltaSyncItem {
    event_id: i64,
    operation: String,
    #[serde(flatten)]
    item: LibrarySyncItem,
}

fn to_library_item(s: LibrarySyncItem) -> LibraryItem {
    LibraryItem {
        poster: s.poster,
        banner: s.background,
        logo: s.logo,
        description: s.description,
        release_info: s.release_info,
        imdb_rating: s.imdb_rating.map(kotlin_float),
        genres: s.genres,
        poster_shape: to_poster_shape(Some(s.poster_shape.trim())),
        addon_base_url: s.addon_base_url,
        ..blank_library_item(&s.content_id, &s.content_type, &s.name, s.added_at)
    }
}

/// Kotlin `Float.toString()` for the range ratings live in: always with a decimal point.
fn kotlin_float(value: f32) -> String {
    let text = value.to_string();
    if text.contains('.') || !value.is_finite() {
        text
    } else {
        format!("{text}.0")
    }
}

fn to_sync_item(i: &LibraryItem) -> LibrarySyncItem {
    LibrarySyncItem {
        content_id: i.id.clone(),
        content_type: i.r#type.clone(),
        name: i.name.clone(),
        poster: i.poster.clone(),
        poster_shape: match i.poster_shape {
            PosterShape::Poster => "POSTER",
            PosterShape::Square => "SQUARE",
            PosterShape::Landscape => "LANDSCAPE",
        }
        .to_string(),
        background: i.banner.clone(),
        logo: i.logo.clone(),
        description: i.description.clone(),
        release_info: i.release_info.clone(),
        imdb_rating: i.imdb_rating.as_deref().and_then(|r| r.trim().parse().ok()),
        genres: i.genres.clone(),
        addon_base_url: i.addon_base_url.clone(),
        added_at: i.saved_at_epoch_ms,
    }
}

pub struct SupabaseLibrarySyncAdapter {
    core: Arc<Core>,
}

impl SupabaseLibrarySyncAdapter {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    async fn mutate<T: Serialize + Sync>(&self, function: &str, key: &str, profile_id: i32, values: &[T]) -> anyhow::Result<()> {
        for batch in values.chunks(LIBRARY_MUTATION_BATCH_SIZE as usize) {
            let mut params = Map::new();
            params.insert("p_profile_id".into(), json!(profile_id));
            params.insert(key.into(), serde_json::to_value(batch)?);
            crate::account::put_sync_origin_client_id(&self.core.app(), &mut params);
            self.core.supabase.rpc(function, Value::Object(params)).await?;
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl LibrarySyncAdapter for SupabaseLibrarySyncAdapter {
    async fn pull_snapshot(&self, profile_id: i32, page_size: i32) -> anyhow::Result<Vec<LibraryItem>> {
        let core = &self.core;
        collect_offset_pages(page_size, |limit, offset| async move {
            let params = json!({ "p_profile_id": profile_id, "p_limit": limit, "p_offset": offset });
            let value = core.supabase.rpc("sync_pull_library", params).await?;
            let page: Vec<LibrarySyncItem> = serde_json::from_value(value)?;
            Ok(page.into_iter().map(to_library_item).collect())
        })
        .await
    }

    async fn get_delta_cursor(&self, profile_id: i32) -> anyhow::Result<i64> {
        let value = self.core.supabase.rpc("sync_get_library_delta_cursor", json!({ "p_profile_id": profile_id })).await?;
        Ok(serde_json::from_value(value)?)
    }

    async fn pull_delta(&self, profile_id: i32, since_event_id: i64, limit: i32) -> anyhow::Result<Vec<LibraryDeltaEvent>> {
        let params = json!({ "p_profile_id": profile_id, "p_since_event_id": since_event_id, "p_limit": limit });
        let value = self.core.supabase.rpc("sync_pull_library_delta", params).await?;
        let page: Vec<LibraryDeltaSyncItem> = serde_json::from_value(value)?;
        Ok(page
            .into_iter()
            .map(|e| LibraryDeltaEvent { event_id: e.event_id, operation: e.operation, item: to_library_item(e.item) })
            .collect())
    }

    async fn push_items(&self, profile_id: i32, items: &[LibraryItem]) -> anyhow::Result<()> {
        let items: Vec<LibrarySyncItem> = items.iter().map(to_sync_item).collect();
        self.mutate("sync_push_library_items", "p_items", profile_id, &items).await
    }

    async fn delete_items(&self, profile_id: i32, keys: &[LibrarySyncKey]) -> anyhow::Result<()> {
        self.mutate("sync_delete_library_items", "p_keys", profile_id, keys).await
    }
}
