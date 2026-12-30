//! LibraryModels.kt + library/sync/LibrarySyncAdapter.kt (shared types).

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

use crate::home::{MetaPreview, PosterShape};
use crate::content::MetaDetails;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryItem {
    pub id: String,
    #[serde(rename = "type")]
    pub r#type: String,
    pub name: String,
    #[serde(default)]
    pub poster: Option<String>,
    #[serde(default)]
    pub banner: Option<String>,
    #[serde(default)]
    pub logo: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub release_info: Option<String>,
    #[serde(default)]
    pub imdb_rating: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default)]
    pub poster_shape: PosterShape,
    #[serde(default)]
    pub addon_base_url: Option<String>,
    #[serde(default)]
    pub list_keys: BTreeSet<String>,
    #[serde(default)]
    pub list_ranks: BTreeMap<String, i32>,
    #[serde(default)]
    pub imdb_id: Option<String>,
    #[serde(default)]
    pub tmdb_id: Option<i32>,
    #[serde(default)]
    pub trakt_id: Option<i32>,
    #[serde(default)]
    pub media_category: Option<String>,
    #[serde(default)]
    pub raw_poster_url: Option<String>,
    #[serde(default)]
    pub landscape_poster: Option<String>,
    #[serde(default)]
    pub tracking_provider_id: Option<String>,
    #[serde(default)]
    pub tracking_provider_item_id: Option<String>,
    #[serde(default)]
    pub tracking_source_url: Option<String>,
    pub saved_at_epoch_ms: i64,
}

impl LibraryItem {
    /// Kotlin `TrackingAttributedItem.trackingContentId`.
    pub fn tracking_content_id(&self) -> &str {
        &self.id
    }
    /// Kotlin `LibraryItem.toMetaPreview()`.
    pub fn to_meta_preview(&self) -> MetaPreview {
        todo!()
    }
    /// Kotlin `LibraryItem.toLibrarySyncKey()`.
    pub fn to_library_sync_key(&self) -> LibrarySyncKey {
        LibrarySyncKey { content_id: self.id.clone(), content_type: self.r#type.clone() }
    }
}

/// Kotlin `MetaDetails.toLibraryItem(savedAtEpochMs)`.
pub fn meta_details_to_library_item(meta: &MetaDetails, saved_at_epoch_ms: i64) -> LibraryItem {
    let _ = (meta, saved_at_epoch_ms);
    todo!()
}

/// Kotlin `MetaPreview.toLibraryItem(savedAtEpochMs)`.
pub fn meta_preview_to_library_item(meta: &MetaPreview, saved_at_epoch_ms: i64) -> LibraryItem {
    let _ = (meta, saved_at_epoch_ms);
    todo!()
}

#[derive(Clone, Debug, PartialEq)]
pub struct LibrarySection {
    pub r#type: String,
    pub display_title: String,
    pub items: Vec<LibraryItem>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LibrarySourceMode {
    #[default]
    Local,
    Simkl,
    Mdblist,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LibraryUiState {
    pub source_mode: LibrarySourceMode,
    pub items: Vec<LibraryItem>,
    pub sections: Vec<LibrarySection>,
    pub is_loaded: bool,
    pub is_loading: bool,
    pub error_message: Option<String>,
}

// ---- library/sync/LibrarySyncAdapter.kt ----

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LibrarySyncKey {
    #[serde(rename = "content_id")]
    pub content_id: String,
    #[serde(rename = "content_type")]
    pub content_type: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LibraryDeltaEvent {
    pub event_id: i64,
    pub operation: String,
    pub item: LibraryItem,
}

#[async_trait::async_trait]
pub trait LibrarySyncAdapter: Send + Sync {
    async fn pull_snapshot(&self, profile_id: i32, page_size: i32) -> anyhow::Result<Vec<LibraryItem>>;
    async fn get_delta_cursor(&self, profile_id: i32) -> anyhow::Result<i64>;
    async fn pull_delta(&self, profile_id: i32, since_event_id: i64, limit: i32) -> anyhow::Result<Vec<LibraryDeltaEvent>>;
    async fn push_items(&self, profile_id: i32, items: &[LibraryItem]) -> anyhow::Result<()>;
    async fn delete_items(&self, profile_id: i32, keys: &[LibrarySyncKey]) -> anyhow::Result<()>;
}

/// library/sync/LibrarySyncPaging.kt
pub const LIBRARY_SNAPSHOT_PAGE_SIZE: i32 = 500;
pub const LIBRARY_DELTA_PAGE_SIZE: i32 = 500;
pub const LIBRARY_MUTATION_BATCH_SIZE: i32 = 500;
