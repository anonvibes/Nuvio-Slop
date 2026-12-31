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

/// Kotlin `LibrarySyncPagingTest`.
#[cfg(test)]
mod paging_tests {
    use super::*;
    use crate::testing::{test_app, FakeServer};

    async fn snapshot_pages(count: i32) -> (Vec<i32>, Vec<i32>) {
        let source: Vec<i32> = (1..=count).collect();
        let mut offsets = Vec::new();
        let result = collect_offset_pages(super::super::library_models::LIBRARY_SNAPSHOT_PAGE_SIZE, |limit, offset| {
            offsets.push(offset);
            let page: Vec<i32> = source.iter().skip(offset as usize).take(limit as usize).copied().collect();
            async move { Ok(page) }
        })
        .await
        .expect("pages");
        (result, offsets)
    }

    async fn delta_pages(count: i64) -> (i64, Vec<i64>) {
        let events: Vec<i64> = (1..=count).collect();
        let mut cursors = Vec::new();
        let cursor = consume_cursor_pages(
            0,
            super::super::library_models::LIBRARY_DELTA_PAGE_SIZE,
            |current, limit| {
                cursors.push(current);
                let page: Vec<i64> = events.iter().filter(|e| **e > current).take(limit as usize).copied().collect();
                async move { Ok(page) }
            },
            |page: Vec<i64>, _| page.last().copied(),
        )
        .await
        .expect("pages");
        (cursor, cursors)
    }

    #[tokio::test]
    async fn snapshot_paging_collects_more_than_two_full_pages() {
        let (result, offsets) = snapshot_pages(1_201).await;
        assert_eq!(result, (1..=1_201).collect::<Vec<i32>>());
        assert_eq!(offsets, [0, 500, 1_000]);
    }

    #[tokio::test]
    async fn snapshot_paging_terminates_after_an_exact_page_multiple() {
        let (result, offsets) = snapshot_pages(1_000).await;
        assert_eq!(result, (1..=1_000).collect::<Vec<i32>>());
        assert_eq!(offsets, [0, 500, 1_000]);
    }

    #[tokio::test]
    async fn delta_paging_consumes_every_page_and_advances_the_cursor() {
        let (cursor, cursors) = delta_pages(1_201).await;
        assert_eq!(cursor, 1_201);
        assert_eq!(cursors, [0, 500, 1_000]);
    }

    #[tokio::test]
    async fn delta_paging_terminates_after_an_exact_page_multiple() {
        let (cursor, cursors) = delta_pages(1_000).await;
        assert_eq!(cursor, 1_000);
        assert_eq!(cursors, [0, 500, 1_000]);
    }

    #[tokio::test]
    async fn mutation_batching_preserves_long_upsert_and_delete_sets() {
        let server = FakeServer::start(|_| (200, serde_json::Value::Null)).await;
        let app = test_app(Some(&server.url));
        let adapter = SupabaseLibrarySyncAdapter::new(app.core.clone());
        let upserts: Vec<LibraryItem> = (1..=1_201).map(|i| blank_library_item(&i.to_string(), "movie", "n", 1)).collect();
        let deletes: Vec<LibrarySyncKey> =
            (1..=1_001).map(|i| LibrarySyncKey { content_id: i.to_string(), content_type: "movie".to_string() }).collect();
        adapter.push_items(1, &upserts).await.expect("push");
        adapter.delete_items(1, &deletes).await.expect("delete");

        let sent = |function: &str, key: &str| -> Vec<Vec<String>> {
            server
                .requests()
                .iter()
                .filter(|r| r.path == format!("/rest/v1/rpc/{function}"))
                .map(|r| {
                    let body = r.json();
                    body[key].as_array().expect("batch").iter().map(|v| v["content_id"].as_str().expect("id").to_string()).collect()
                })
                .collect()
        };
        for (batches, sizes, total) in [
            (sent("sync_push_library_items", "p_items"), [500, 500, 201], 1_201),
            (sent("sync_delete_library_items", "p_keys"), [500, 500, 1], 1_001),
        ] {
            assert_eq!(batches.iter().map(Vec::len).collect::<Vec<_>>(), sizes);
            assert_eq!(batches.concat(), (1..=total).map(|i: i32| i.to_string()).collect::<Vec<_>>());
        }
    }
}

/// Kotlin `SupabaseLibrarySyncAdapterTest`.
#[cfg(test)]
mod adapter_tests {
    use super::super::library_local_state::{decode_library_payload, encode_library_payload, LibraryLocalState, StoredLibraryPayload};
    use super::*;

    const LOGO: &str = "https://example.com/logo.png";

    fn sync_item(value: Value) -> LibraryItem {
        to_library_item(serde_json::from_value(value).expect("sync item"))
    }
    fn delta_item(value: Value) -> LibraryDeltaSyncItem {
        serde_json::from_value(value).expect("delta item")
    }
    fn loaded(items: Vec<LibraryItem>) -> LibraryLocalState {
        let state = LibraryLocalState::default();
        let token = state.begin_profile_load(1).snapshot.token;
        state.complete_profile_load(token, 1, StoredLibraryPayload { items, ..Default::default() }).expect("load");
        state
    }

    #[test]
    fn library_push_includes_the_saved_logo() {
        let item = LibraryItem { logo: Some(LOGO.to_string()), ..blank_library_item("tt123", "movie", "Title", 1) };
        let payload = serde_json::to_value(to_sync_item(&item)).expect("json");
        assert_eq!(payload["logo"], json!(LOGO));
        assert_eq!(sync_item(payload), item);
    }

    #[test]
    fn snapshot_logo_survives_local_storage_and_reload() {
        let remote = sync_item(json!({"content_id": "tt123", "content_type": "movie", "logo": LOGO}));
        let state = loaded(Vec::new());
        let (synced, _) = state.apply_server_items(&state.snapshot(), vec![remote.clone()], 1).expect("apply");
        let stored = decode_library_payload(&encode_library_payload(&synced));
        let reloaded = loaded(stored.items);
        let items = reloaded.snapshot().items;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].to_meta_preview().logo, remote.logo);
        assert_eq!(remote.logo.as_deref(), Some(LOGO));
    }

    #[test]
    fn delta_logo_survives_local_storage_and_reload() {
        let logo = "https://example.com/new-logo.png";
        let event = delta_item(
            json!({"event_id": 2, "operation": "upsert", "content_id": "tt123", "content_type": "movie", "logo": logo}),
        );
        let state = loaded(Vec::new());
        let synced = state
            .apply_delta_events(
                state.snapshot().token,
                &[LibraryDeltaEvent { event_id: event.event_id, operation: event.operation, item: to_library_item(event.item) }],
            )
            .expect("delta");
        let stored = decode_library_payload(&encode_library_payload(&synced));
        assert_eq!(stored.delta_cursor_event_id, 2);
        let reloaded = loaded(stored.items);
        let items = reloaded.snapshot().items;
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].to_meta_preview().logo.as_deref(), Some(logo));
    }

    #[test]
    fn older_snapshot_and_delta_payloads_without_logos_still_decode() {
        let snapshot = sync_item(json!({"content_id": "tt123", "content_type": "movie"}));
        let delta = delta_item(json!({"event_id": 1, "operation": "upsert", "content_id": "tt123", "content_type": "movie"}));
        assert_eq!(snapshot.logo, None);
        assert_eq!(to_library_item(delta.item).logo, None);
    }

    #[test]
    fn nullable_server_logos_retain_the_title_fallback() {
        let preview =
            sync_item(json!({"content_id": "tt123", "content_type": "movie", "name": "Title", "logo": null})).to_meta_preview();
        assert_eq!(preview.logo, None);
        assert_eq!(preview.name, "Title");
    }
}
