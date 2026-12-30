//! Area `home`. See engine-rs/PORTING.md before adding code here.
//! Kotlin packages: core/poster, features/catalog, features/collection, features/home, features/search,
//! and the Home/Catalog/Collections bridges. All public types are re-exported flat under their Kotlin names.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Map, Value};

use crate::account::KidsBridge;
use crate::app::App;
use crate::bridge::{Bridge, BridgeError, CallContext, MethodOptions, Params};
use crate::core::{Core, StateFlow};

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
    watched_catalog_state, CATALOG_PAGE_SIZE, CatalogPage, CatalogPaginationState, CatalogRepository, CatalogTarget, CatalogUiState,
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
/// Registers the home, catalog, discover, search history and collections methods, snapshots and observers.
pub fn register(app: &Arc<App>, bridge: &Bridge) {
    for method in HOME_METHODS {
        register_method(app, bridge, method, |app, method, params| async move {
            app.home.home_bridge.dispatch(method, &params).await
        });
    }
    for method in CATALOG_METHODS {
        register_method(app, bridge, method, |app, method, params| async move {
            app.home.catalog_bridge.dispatch(method, &params)
        });
    }
    for method in COLLECTION_METHODS {
        register_method(app, bridge, method, |app, method, params| async move {
            app.home.collections_bridge.dispatch(method, &params)
        });
    }
    // The collections topics are not part of Kotlin's initial snapshots.
    for topic in ["homeExtras", "catalog", "discover", "searchHistory"] {
        let a = app.clone();
        bridge.register_snapshot(topic, move || {
            let app = a.clone();
            async move { KidsBridge::sanitize_topic(&app, topic, topic_snapshot(&app, topic)?) }
        });
    }
    observe(app);
}

const HOME_METHODS: [&str; 7] = [
    "home.resumePrompt.consume",
    "home.extras.snapshot",
    "home.extras.refresh",
    "home.continueWatching.remove",
    "home.continueWatching.reset",
    "home.continueWatching.markWatched",
    "home.continueWatching.dismissUpNext",
];

const CATALOG_METHODS: [&str; 16] = [
    "search.clear",
    "catalog.open",
    "catalog.snapshot",
    "catalog.loadMore",
    "catalog.refresh",
    "discover.snapshot",
    "discover.refresh",
    "discover.selectType",
    "discover.selectCatalog",
    "discover.selectGenre",
    "discover.loadMore",
    "search.historySnapshot",
    "search.historyRemove",
    "search.historyUse",
    "search.historyEnabled",
    "search.historyRecord",
];

const COLLECTION_METHODS: [&str; 46] = [
    "collections.snapshot",
    "collections.export",
    "collections.validateImport",
    "collections.import",
    "collections.remove",
    "collections.move",
    "collections.editor.snapshot",
    "collections.editor.open",
    "collections.editor.setTitle",
    "collections.editor.setBackdrop",
    "collections.editor.setPinToTop",
    "collections.editor.setViewMode",
    "collections.editor.setShowAllTab",
    "collections.editor.addFolder",
    "collections.editor.editFolder",
    "collections.editor.removeFolder",
    "collections.editor.moveFolder",
    "collections.editor.cancelFolder",
    "collections.editor.saveFolder",
    "collections.editor.save",
    "collections.editor.cancel",
    "collections.editor.updateFolder",
    "collections.editor.showCatalogPicker",
    "collections.editor.hideCatalogPicker",
    "collections.editor.toggleCatalog",
    "collections.editor.removeSource",
    "collections.editor.setCatalogGenre",
    "collections.editor.showTmdbPicker",
    "collections.editor.hideTmdbPicker",
    "collections.editor.tmdb.setMode",
    "collections.editor.tmdb.setInput",
    "collections.editor.tmdb.setTitle",
    "collections.editor.tmdb.setMediaType",
    "collections.editor.tmdb.setMediaBoth",
    "collections.editor.tmdb.setSort",
    "collections.editor.tmdb.setFilters",
    "collections.editor.tmdb.searchCompanies",
    "collections.editor.tmdb.searchCollections",
    "collections.editor.tmdb.addInput",
    "collections.editor.tmdb.addSource",
    "collections.editor.tmdb.addPreset",
    "collections.folder.snapshot",
    "collections.folder.open",
    "collections.folder.selectTab",
    "collections.folder.loadMore",
    "collections.folder.refresh",
];

fn topic_snapshot(app: &App, topic: &str) -> Option<Value> {
    match topic {
        "homeExtras" => Some(app.home.home_bridge.snapshot()),
        _ => app.home.catalog_bridge.snapshot(topic).or_else(|| app.home.collections_bridge.snapshot(topic)),
    }
}

fn publish(app: &Arc<App>, topic: &str) {
    if let Some(data) = topic_snapshot(app, topic) {
        app.runtime.desktop_bridge_runtime.emit(app, topic, data);
    }
}

/// One Kotlin `dispatchFeature` method: Kids filter, the branch itself, then the topic it changes.
fn register_method<F, Fut>(app: &Arc<App>, bridge: &Bridge, method: &'static str, handler: F)
where
    F: Fn(Arc<App>, &'static str, Map<String, Value>) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<Value, BridgeError>> + Send + 'static,
{
    let app = app.clone();
    let handler = Arc::new(handler);
    bridge.register(method, MethodOptions::SERIAL, move |params: Params, _ctx: CallContext| {
        let app = app.clone();
        let handler = handler.clone();
        async move {
            KidsBridge::authorize(&app, method, &Value::Object(params.0.clone()))?;
            let result = handler(app.clone(), method, params.0).await?;
            let topic = if method.starts_with("collections.editor.") {
                "collectionEditor"
            } else if method.starts_with("collections.folder.") {
                "folderDetail"
            } else if method.starts_with("search.history") {
                "searchHistory"
            } else {
                match method.split('.').next().unwrap_or_default() {
                    "home" => "homeExtras",
                    other => other,
                }
            };
            publish(&app, topic);
            let committed = app.core.bridge.epoch();
            let safe = KidsBridge::sanitize_reply(&app, method, result);
            if committed != app.core.bridge.epoch() {
                return Err(BridgeError::stale());
            }
            Ok(safe)
        }
    });
}

/// Publishes `topic` whenever the flow changes.
fn follow<T: Clone + Send + Sync + 'static>(app: &Arc<App>, flow: &StateFlow<T>, topic: &'static str) {
    let app = app.clone();
    flow.collect(move |_| {
        let app = app.clone();
        async move { publish(&app, topic) }
    });
}

/// Home extras that also rebuild Up Next when the watch history moved on.
fn follow_history<T: Clone + Send + Sync + 'static>(app: &Arc<App>, flow: &StateFlow<T>) {
    let app = app.clone();
    flow.collect(move |_| {
        let app = app.clone();
        async move {
            app.home.home_bridge.rebuild_up_next_if_history_changed().await;
            publish(&app, "homeExtras");
        }
    });
}

fn observe(app: &Arc<App>) {
    // Kotlin `later`: these only keep other pages up to date, so they stay out of the way of the launch.
    let a = app.clone();
    tokio::spawn(async move {
        let app = a;
        app.runtime.desktop_bridge_runtime.wait_for_screens().await;
        follow_history(&app, &app.watch.watch_progress_repository.ui_state);
        follow(&app, app.home.home_bridge.updates(), "homeExtras");
        follow(&app, &app.watch.continue_watching_preferences_repository.ui_state, "homeExtras");
        follow_history(&app, &app.watch.watched_repository.ui_state);
        follow(&app, &app.home.collection_repository.collections, "collections");
        follow(&app, &app.home.collection_editor_repository.ui_state, "collectionEditor");
        follow(&app, &app.home.folder_detail_repository.ui_state, "folderDetail");
        follow(&app, &app.home.catalog_repository.ui_state, "catalog");
        follow(&app, &app.home.search_repository.discover_ui_state, "discover");
        follow(&app, &app.home.search_history_repository.ui_state, "searchHistory");
        follow(&app, &app.home.search_history_repository.enabled, "searchHistory");
    });

    // MainAppContent's catalog/collection effect (BridgeHomeCatalogLifecycle).
    let app = app.clone();
    tokio::spawn(async move {
        // Let runtime load the stored profile, add-ons and collections first.
        tokio::time::sleep(Duration::from_millis(500)).await;
        let mut addons = app.content.addon_repository.ui_state.subscribe();
        let mut collections = app.home.collection_repository.collections.subscribe();
        let mut servers = app.servers.server_repository.ui_state.subscribe();
        let mut lifecycle = bridge::BridgeHomeCatalogLifecycle::default();
        loop {
            addons.borrow_and_update();
            collections.borrow_and_update();
            servers.borrow_and_update();
            {
                // Never in the middle of a call. Read after the wait: a profile switch may have replaced
                // both repositories meanwhile.
                let _calls = app.core.bridge.lock_calls().await;
                lifecycle.update(&app).await;
                let runtime = &app.runtime.desktop_bridge_runtime;
                runtime.emit(&app, "home", crate::runtime::desktop_bridge_runtime::home_json(&app));
                runtime.emit(&app, "appearance", crate::social::appearance_bridge::snapshot(&app));
            }
            tokio::select! {
                r = addons.changed() => if r.is_err() { break },
                r = collections.changed() => if r.is_err() { break },
                r = servers.changed() => if r.is_err() { break },
            }
        }
    });
}
