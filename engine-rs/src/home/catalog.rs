//! features/catalog: CatalogTarget.kt, CatalogData.kt, CatalogModels.kt, CatalogRepository.kt, WatchedCatalogState.kt.

use std::sync::Arc;

use crate::content::{AddonCatalog, ManagedAddon};
use crate::core::{Core, StateFlow};
use crate::home::MetaPreview;
use crate::library::LibraryWatchedSortOption;

/// Kotlin `sealed interface CatalogTarget`.
#[derive(Clone, Debug, PartialEq)]
pub enum CatalogTarget {
    Addon {
        manifest_url: String,
        content_type: String,
        catalog_id: String,
        genre: Option<String>,
        supports_pagination: bool,
    },
    /// A Watched-tab row opened full screen: content_type is "movie" or "series".
    Watched { content_type: String, sort_option: LibraryWatchedSortOption },
    Server { connection_id: String, library_id: Option<String>, content_type: String, collection_id: Option<String> },
}

impl CatalogTarget {
    pub fn content_type(&self) -> &str {
        match self {
            CatalogTarget::Addon { content_type, .. }
            | CatalogTarget::Watched { content_type, .. }
            | CatalogTarget::Server { content_type, .. } => content_type,
        }
    }
    pub fn supports_pagination(&self) -> bool {
        match self {
            CatalogTarget::Addon { supports_pagination, .. } => *supports_pagination,
            CatalogTarget::Watched { .. } => false,
            CatalogTarget::Server { .. } => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct CatalogPage {
    pub items: Vec<MetaPreview>,
    pub raw_item_count: i32,
    pub next_skip: Option<i32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct CatalogPaginationState {
    pub next_skip: Option<i32>,
    pub consecutive_duplicate_pages: i32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CatalogUiState {
    pub items: Vec<MetaPreview>,
    pub is_loading: bool,
    pub next_skip: Option<i32>,
    pub consecutive_duplicate_pages: i32,
    pub error_message: Option<String>,
}

impl CatalogUiState {
    pub fn can_load_more(&self) -> bool {
        self.next_skip.is_some()
    }
}

/// Kotlin top-level `suspend fun fetchCatalogPage(...)` (needs the HTTP client, so it takes the core).
#[allow(clippy::too_many_arguments)]
pub async fn fetch_catalog_page(
    core: &Arc<Core>,
    manifest_url: &str,
    r#type: &str,
    catalog_id: &str,
    genre: Option<&str>,
    search: Option<&str>,
    skip: Option<i32>,
    max_items: Option<i32>,
    force_refresh: bool,
) -> anyhow::Result<CatalogPage> {
    let _ = (core, manifest_url, r#type, catalog_id, genre, search, skip, max_items, force_refresh);
    todo!()
}

/// Kotlin `AddonCatalog.supportsPagination()`.
pub fn supports_pagination(catalog: &AddonCatalog) -> bool {
    let _ = catalog;
    todo!()
}

pub fn next_catalog_pagination_state(
    supports_pagination: bool,
    requested_skip: i32,
    page: &CatalogPage,
    loaded_new_items: bool,
    consecutive_duplicate_pages: i32,
) -> CatalogPaginationState {
    let _ = (supports_pagination, requested_skip, page, loaded_new_items, consecutive_duplicate_pages);
    todo!()
}

pub fn merge_catalog_items(existing: &[MetaPreview], incoming: &[MetaPreview]) -> Vec<MetaPreview> {
    let _ = (existing, incoming);
    todo!()
}

pub fn dedupe_catalog_items(items: &[MetaPreview]) -> Vec<MetaPreview> {
    let _ = items;
    todo!()
}

/// Kotlin `object CatalogRepository`.
pub struct CatalogRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<CatalogUiState>,
}

impl CatalogRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(CatalogUiState::default()) }
    }
    pub fn load(&self, target: CatalogTarget, force: bool) {
        let _ = (target, force);
        todo!()
    }
    pub fn load_more(&self) {
        todo!()
    }
    pub fn clear(&self) {
        todo!()
    }
}

#[allow(dead_code)]
fn _addon_type_used(_: &ManagedAddon) {}

// WatchedCatalogState.kt

/// Kotlin `watchedCatalogState(target, watched, progress, library)`; `target` must be `CatalogTarget::Watched`.
pub fn watched_catalog_state(
    target: &CatalogTarget,
    watched: &crate::watch::WatchedUiState,
    progress: &crate::watch::WatchProgressUiState,
    library: &crate::library::LibraryUiState,
) -> CatalogUiState {
    let _ = (target, watched, progress, library);
    todo!()
}
