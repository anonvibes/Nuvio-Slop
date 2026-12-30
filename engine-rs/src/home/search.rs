//! features/search: SearchModels, SearchRepository, SearchHistoryRepository, SearchHistoryStorage, DiscoverSelectionStorage.

use std::sync::Arc;

use crate::content::ManagedAddon;
use crate::core::{Core, StateFlow};
use crate::home::{CatalogTarget, HomeCatalogSection, MetaPreview};

pub const SEARCH_HISTORY_STORE: &str = "nuvio_search_history";
pub const DISCOVER_SELECTION_STORE: &str = "nuvio_discover_selection";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchEmptyStateReason {
    NoActiveAddons,
    NoSearchCatalogs,
    NoResults,
    RequestFailed,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SearchUiState {
    pub is_loading: bool,
    pub sections: Vec<HomeCatalogSection>,
    pub empty_state_reason: Option<SearchEmptyStateReason>,
    pub error_message: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiscoverEmptyStateReason {
    NoActiveAddons,
    NoDiscoverCatalogs,
    NoResults,
    RequestFailed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiscoverCatalogOption {
    pub key: String,
    pub addon_name: String,
    pub manifest_url: String,
    pub r#type: String,
    pub catalog_id: String,
    pub catalog_name: String,
    pub genre_options: Vec<String>,
    pub genre_required: bool,
    pub supports_pagination: bool,
    /// Always `CatalogTarget::Server` when set.
    pub server: Option<CatalogTarget>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiscoverUiState {
    pub type_options: Vec<String>,
    pub selected_type: Option<String>,
    pub catalog_options: Vec<DiscoverCatalogOption>,
    pub selected_catalog_key: Option<String>,
    pub selected_genre: Option<String>,
    pub items: Vec<MetaPreview>,
    pub is_loading: bool,
    pub next_skip: Option<i32>,
    pub consecutive_duplicate_pages: i32,
    pub empty_state_reason: Option<DiscoverEmptyStateReason>,
    pub error_message: Option<String>,
}

impl DiscoverUiState {
    pub fn selected_catalog(&self) -> Option<&DiscoverCatalogOption> {
        self.catalog_options.iter().find(|c| Some(&c.key) == self.selected_catalog_key.as_ref())
    }
    pub fn genre_options(&self) -> Vec<String> {
        self.selected_catalog().map(|c| c.genre_options.clone()).unwrap_or_default()
    }
    pub fn can_load_more(&self) -> bool {
        self.next_skip.is_some()
    }
}

/// Kotlin `DiscoverSelectionStorage` (store `nuvio_discover_selection`).
pub struct DiscoverSelectionStorage {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl DiscoverSelectionStorage {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    pub fn load_catalog_key(&self) -> Option<String> {
        todo!()
    }
    pub fn save_catalog_key(&self, catalog_key: &str) {
        let _ = catalog_key;
        todo!()
    }
}

/// Kotlin `SearchHistoryStorage` (store `nuvio_search_history`).
pub struct SearchHistoryStorage {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl SearchHistoryStorage {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    pub fn load_payload(&self) -> Option<String> {
        todo!()
    }
    pub fn save_payload(&self, payload: &str) {
        let _ = payload;
        todo!()
    }
    pub fn load_enabled(&self) -> Option<bool> {
        todo!()
    }
    pub fn save_enabled(&self, enabled: bool) {
        let _ = enabled;
        todo!()
    }
}

/// Kotlin `object SearchHistoryRepository`.
pub struct SearchHistoryRepository {
    pub storage: SearchHistoryStorage,
    pub ui_state: StateFlow<Vec<String>>,
    pub enabled: StateFlow<bool>,
}

impl SearchHistoryRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { storage: SearchHistoryStorage::new(core), ui_state: StateFlow::new(Vec::new()), enabled: StateFlow::new(true) }
    }
    pub fn ensure_loaded(&self) {
        todo!()
    }
    pub fn on_profile_changed(&self) {
        todo!()
    }
    pub fn set_enabled(&self, enabled: bool) {
        let _ = enabled;
        todo!()
    }
    pub fn record_search(&self, query: &str) {
        let _ = query;
        todo!()
    }
    pub fn remove_search(&self, query: &str) {
        let _ = query;
        todo!()
    }
}

/// Kotlin `object SearchRepository`.
pub struct SearchRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub discover_selection_storage: DiscoverSelectionStorage,
    pub ui_state: StateFlow<SearchUiState>,
    pub discover_ui_state: StateFlow<DiscoverUiState>,
}

impl SearchRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            discover_selection_storage: DiscoverSelectionStorage::new(core.clone()),
            core,
            ui_state: StateFlow::new(SearchUiState::default()),
            discover_ui_state: StateFlow::new(DiscoverUiState::default()),
        }
    }
    pub fn search(&self, query: &str, addons: &[ManagedAddon], force_refresh: bool) {
        let _ = (query, addons, force_refresh);
        todo!()
    }
    pub fn clear(&self) {
        todo!()
    }
    pub fn reset(&self) {
        todo!()
    }
    pub fn refresh_discover(&self, addons: &[ManagedAddon], force_refresh: bool) {
        let _ = (addons, force_refresh);
        todo!()
    }
    pub fn select_discover_type(&self, r#type: &str) {
        let _ = r#type;
        todo!()
    }
    pub fn select_discover_catalog(&self, catalog_key: &str) {
        let _ = catalog_key;
        todo!()
    }
    pub fn select_discover_genre(&self, genre: Option<&str>) {
        let _ = genre;
        todo!()
    }
    pub fn load_more_discover(&self) {
        todo!()
    }
}
