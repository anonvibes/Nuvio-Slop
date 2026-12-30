//! Area `home`. See engine-rs/PORTING.md before adding code here.
//! Kotlin packages: core/poster, features/catalog, features/collection, features/home, features/search,
//! and the Home/Catalog/Collections bridges. All public types are re-exported flat under their Kotlin names.

use std::sync::Arc;

use crate::app::App;
use crate::bridge::Bridge;
use crate::core::Core;

pub mod bridge;
pub mod catalog;
pub mod collection;
pub mod home_catalog_settings;
pub mod home_models;
pub mod home_repository;
pub mod poster;
pub mod search;

pub use bridge::{CatalogBridge, CollectionsBridge, HomeBridge};
pub use catalog::{
    dedupe_catalog_items, fetch_catalog_page, merge_catalog_items, next_catalog_pagination_state, supports_pagination,
    watched_catalog_state, CatalogPage, CatalogPaginationState, CatalogRepository, CatalogTarget, CatalogUiState,
};
pub use collection::{
    find_collection_catalog, AvailableCatalog, Collection, CollectionCatalogSource, CollectionEditorRepository,
    CollectionEditorUiState, CollectionFolder, CollectionJsonPreserver, CollectionMobileSettingsRepository,
    CollectionMobileSettingsStorage, CollectionMobileSettingsUiState, CollectionRepository, CollectionSource,
    CollectionStorage, CollectionSyncService, FolderDetailRepository, FolderDetailUiState, FolderTab, FolderViewMode,
    ResolvedCollectionCatalog, StoredCollectionMobileSettingsPayload, StoredFolderGifOverride, SupabaseCollectionBlob,
    TmdbBuilderMode, TmdbCollectionFilters, TmdbCollectionMediaType, TmdbCollectionSearchResult, TmdbCollectionSort,
    TmdbCollectionSourceResolver, TmdbCollectionSourceType, TmdbCompanySearchResult, TmdbPresetSource,
    TmdbSourceImportMetadata, ValidationResult,
};
pub use home_catalog_settings::{
    HomeCatalogSettingsItem, HomeCatalogSettingsRepository, HomeCatalogSettingsStorage, HomeCatalogSettingsSyncService,
    HomeCatalogSettingsUiState, SupabaseHomeCatalogSettingsBlob, SyncCatalogItem, SyncHomeCatalogPayload,
};
pub use home_models::{
    build_addon_catalog_refresh_signature, build_home_catalog_definitions, filter_released_items,
    filter_released_section, should_show_home_hero_slot, should_show_initial_home_loading, to_poster_shape,
    with_hero_meta, HomeCatalogDefinition, HomeCatalogParser, HomeCatalogSection, HomeHeroMeta, HomeUiState,
    MetaPreview, ParsedCatalogResponse, PosterShape,
};
pub use home_repository::{HomeHeroMetaRepository, HomeRepository};
pub use poster::{
    continue_watching_with_custom_poster_url, continue_watching_with_custom_poster_urls,
    meta_details_with_custom_poster_urls, person_detail_with_custom_poster_urls, reapply_custom_poster_url,
    reapply_custom_poster_urls, with_custom_poster_url, with_custom_poster_urls, ContentIds, CustomPosterScreen,
    CustomPosterUrlRepository, CustomPosterUrlResolver, CustomPosterUrlStorage,
};
pub use search::{
    DiscoverCatalogOption, DiscoverEmptyStateReason, DiscoverSelectionStorage, DiscoverUiState, SearchEmptyStateReason,
    SearchHistoryRepository, SearchHistoryStorage, SearchRepository, SearchUiState,
};

/// Every Kotlin object of this area, as `app.home.<object_in_snake_case>`.
pub struct Service {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub custom_poster_url_repository: CustomPosterUrlRepository,
    pub catalog_repository: CatalogRepository,
    pub collection_repository: CollectionRepository,
    pub collection_editor_repository: CollectionEditorRepository,
    pub collection_mobile_settings_repository: CollectionMobileSettingsRepository,
    pub collection_sync_service: CollectionSyncService,
    pub folder_detail_repository: FolderDetailRepository,
    pub tmdb_collection_source_resolver: TmdbCollectionSourceResolver,
    pub home_catalog_settings_repository: HomeCatalogSettingsRepository,
    pub home_catalog_settings_sync_service: HomeCatalogSettingsSyncService,
    pub home_hero_meta_repository: HomeHeroMetaRepository,
    pub home_repository: HomeRepository,
    pub search_history_repository: SearchHistoryRepository,
    pub search_repository: SearchRepository,
    pub home_bridge: HomeBridge,
    pub catalog_bridge: CatalogBridge,
    pub collections_bridge: CollectionsBridge,
}

impl Service {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            custom_poster_url_repository: CustomPosterUrlRepository::new(core.clone()),
            catalog_repository: CatalogRepository::new(core.clone()),
            collection_repository: CollectionRepository::new(core.clone()),
            collection_editor_repository: CollectionEditorRepository::new(core.clone()),
            collection_mobile_settings_repository: CollectionMobileSettingsRepository::new(core.clone()),
            collection_sync_service: CollectionSyncService::new(core.clone()),
            folder_detail_repository: FolderDetailRepository::new(core.clone()),
            tmdb_collection_source_resolver: TmdbCollectionSourceResolver::new(core.clone()),
            home_catalog_settings_repository: HomeCatalogSettingsRepository::new(core.clone()),
            home_catalog_settings_sync_service: HomeCatalogSettingsSyncService::new(core.clone()),
            home_hero_meta_repository: HomeHeroMetaRepository::new(core.clone()),
            home_repository: HomeRepository::new(core.clone()),
            search_history_repository: SearchHistoryRepository::new(core.clone()),
            search_repository: SearchRepository::new(core.clone()),
            home_bridge: HomeBridge::new(core.clone()),
            catalog_bridge: CatalogBridge::new(core.clone()),
            collections_bridge: CollectionsBridge::new(core.clone()),
            core,
        }
    }
}

/// Called once at startup, inside the tokio runtime, before the bridge accepts calls.
/// Stage 2 registers home.*, catalog.*, collections.* methods, the snapshots and observers here.
pub fn register(_app: &Arc<App>, _bridge: &Bridge) {}
