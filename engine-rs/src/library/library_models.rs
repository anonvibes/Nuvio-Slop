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
        MetaPreview {
            poster: self.poster.clone(),
            banner: self.banner.clone(),
            logo: self.logo.clone(),
            poster_shape: self.poster_shape,
            description: self.description.clone(),
            release_info: self.release_info.clone(),
            imdb_rating: self.imdb_rating.clone(),
            genres: self.genres.clone(),
            raw_poster_url: self.raw_poster_url.clone(),
            landscape_poster: self.landscape_poster.clone(),
            ..blank_meta_preview(&self.id, &self.r#type, &self.name)
        }
    }
    /// Kotlin `LibraryItem.toLibrarySyncKey()`.
    pub fn to_library_sync_key(&self) -> LibrarySyncKey {
        LibrarySyncKey { content_id: self.id.clone(), content_type: self.r#type.clone() }
    }
}

/// Kotlin `MetaDetails.toLibraryItem(savedAtEpochMs)`.
/// Kotlin `MetaDetails.toLibraryItem(savedAtEpochMs)`.
pub fn to_library_item(meta: &MetaDetails, saved_at_epoch_ms: i64) -> LibraryItem {
    meta_details_to_library_item(meta, saved_at_epoch_ms)
}

pub fn meta_details_to_library_item(meta: &MetaDetails, saved_at_epoch_ms: i64) -> LibraryItem {
    LibraryItem {
        poster: meta.poster.clone(),
        banner: meta.background.clone(),
        logo: meta.logo.clone(),
        description: meta.description.clone(),
        release_info: meta.release_info.clone(),
        imdb_rating: meta.imdb_rating.clone(),
        genres: meta.genres.clone(),
        poster_shape: PosterShape::Poster,
        imdb_id: meta.id.starts_with("tt").then(|| meta.id.clone()),
        ..blank_library_item(&meta.id, &meta.type_, &meta.name, saved_at_epoch_ms)
    }
}

/// Kotlin `MetaPreview.toLibraryItem(savedAtEpochMs)`.
pub fn meta_preview_to_library_item(meta: &MetaPreview, saved_at_epoch_ms: i64) -> LibraryItem {
    LibraryItem {
        poster: meta.poster.clone(),
        banner: meta.banner.clone(),
        logo: meta.logo.clone(),
        description: meta.description.clone(),
        release_info: meta.release_info.clone(),
        imdb_rating: meta.imdb_rating.clone(),
        genres: meta.genres.clone(),
        poster_shape: meta.poster_shape,
        imdb_id: meta.id.starts_with("tt").then(|| meta.id.clone()),
        ..blank_library_item(&meta.id, &meta.r#type, &meta.name, saved_at_epoch_ms)
    }
}

/// A MetaPreview with every Kotlin default.
pub(crate) fn blank_meta_preview(id: &str, r#type: &str, name: &str) -> MetaPreview {
    MetaPreview {
        id: id.to_string(),
        r#type: r#type.to_string(),
        name: name.to_string(),
        poster: None,
        banner: None,
        logo: None,
        poster_shape: PosterShape::Poster,
        description: None,
        release_info: None,
        raw_release_date: None,
        popularity: None,
        vote_count: None,
        imdb_rating: None,
        genres: Vec::new(),
        raw_poster_url: None,
        landscape_poster: None,
        raw_landscape_poster_url: None,
        runtime: None,
        status: None,
        age_rating: None,
        language: None,
        external_ratings: Vec::new(),
    }
}

/// A LibraryItem with every Kotlin default.
pub(crate) fn blank_library_item(id: &str, r#type: &str, name: &str, saved_at_epoch_ms: i64) -> LibraryItem {
    LibraryItem {
        id: id.to_string(),
        r#type: r#type.to_string(),
        name: name.to_string(),
        poster: None,
        banner: None,
        logo: None,
        description: None,
        release_info: None,
        imdb_rating: None,
        genres: Vec::new(),
        poster_shape: PosterShape::Poster,
        addon_base_url: None,
        list_keys: BTreeSet::new(),
        list_ranks: BTreeMap::new(),
        imdb_id: None,
        tmdb_id: None,
        trakt_id: None,
        media_category: None,
        raw_poster_url: None,
        landscape_poster: None,
        tracking_provider_id: None,
        tracking_provider_item_id: None,
        tracking_source_url: None,
        saved_at_epoch_ms,
    }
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
