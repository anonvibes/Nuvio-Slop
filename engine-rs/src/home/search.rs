//! features/search: SearchModels, SearchRepository, SearchHistoryRepository, SearchHistoryStorage, DiscoverSelectionStorage.

use std::sync::Arc;
use std::time::Duration;

use futures::future::{BoxFuture, FutureExt};
use futures::stream::{FuturesUnordered, StreamExt};
use parking_lot::Mutex;
use tokio::task::JoinHandle;

use crate::account::for_kids_catalogs;
use crate::app::App;
use crate::content::{enabled_addons, first_enabled_manifest_error, has_pending_enabled_manifests, AddonCatalog, ManagedAddon};
use crate::core::storage::profile_key;
use crate::core::time::now_millis;
use crate::core::{Core, StateFlow};
use crate::home::home_models::media_type_label;
use crate::home::{
    fetch_catalog_page, filter_released_items, merge_catalog_items, next_catalog_pagination_state, supports_pagination,
    with_custom_poster_urls, CatalogPage, CatalogTarget, CustomPosterScreen, HomeCatalogSection, MetaPreview, CATALOG_PAGE_SIZE,
};
use crate::servers::{server_message, ServerMediaKind, SERVER_CATALOG_PAGE_SIZE};
use crate::watch::CurrentDateProvider;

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
    core: Arc<Core>,
}

fn active_key(core: &Arc<Core>, name: &str) -> String {
    profile_key(name, core.app().account.profile_repository.active_profile_id())
}

impl DiscoverSelectionStorage {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    pub fn load_catalog_key(&self) -> Option<String> {
        self.core.storage.store(DISCOVER_SELECTION_STORE).get_string(&active_key(&self.core, "discover_catalog_key"))
    }
    pub fn save_catalog_key(&self, catalog_key: &str) {
        self.core
            .storage
            .store(DISCOVER_SELECTION_STORE)
            .put_string(&active_key(&self.core, "discover_catalog_key"), Some(catalog_key));
    }
}

/// Kotlin `SearchHistoryStorage` (store `nuvio_search_history`).
pub struct SearchHistoryStorage {
    core: Arc<Core>,
}

impl SearchHistoryStorage {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }
    pub fn load_payload(&self) -> Option<String> {
        self.core.storage.store(SEARCH_HISTORY_STORE).get_string(&active_key(&self.core, "search_history"))
    }
    pub fn save_payload(&self, payload: &str) {
        self.core.storage.store(SEARCH_HISTORY_STORE).put_string(&active_key(&self.core, "search_history"), Some(payload));
    }
    pub fn load_enabled(&self) -> Option<bool> {
        self.core.storage.store(SEARCH_HISTORY_STORE).get_boolean(&active_key(&self.core, "recent_searches_enabled"))
    }
    pub fn save_enabled(&self, enabled: bool) {
        self.core
            .storage
            .store(SEARCH_HISTORY_STORE)
            .put_boolean(&active_key(&self.core, "recent_searches_enabled"), enabled);
    }
}

const MAX_RECENT_SEARCHES: usize = 10;

#[derive(Default)]
struct History {
    has_loaded: bool,
    recent: Vec<String>,
}

/// Kotlin `object SearchHistoryRepository`.
pub struct SearchHistoryRepository {
    history: Mutex<History>,
    pub storage: SearchHistoryStorage,
    pub ui_state: StateFlow<Vec<String>>,
    pub enabled: StateFlow<bool>,
}

impl SearchHistoryRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            history: Mutex::default(),
            storage: SearchHistoryStorage::new(core),
            ui_state: StateFlow::new(Vec::new()),
            enabled: StateFlow::new(true),
        }
    }
    fn locked(&self) -> parking_lot::MutexGuard<'_, History> {
        let mut history = self.history.lock();
        if !history.has_loaded {
            self.load_from_disk(&mut history);
        }
        history
    }
    pub fn ensure_loaded(&self) {
        drop(self.locked());
    }
    pub fn on_profile_changed(&self) {
        let mut history = self.history.lock();
        self.load_from_disk(&mut history);
    }
    pub fn set_enabled(&self, enabled: bool) {
        let history = self.locked();
        if self.enabled.value() == enabled {
            return;
        }
        self.enabled.set(enabled);
        self.storage.save_enabled(enabled);
        self.publish(&history);
    }
    pub fn record_search(&self, query: &str) {
        let mut history = self.locked();
        if !self.enabled.value() {
            return;
        }
        let query = query.trim();
        if query.encode_utf16().count() < 2 {
            return;
        }
        let updated = apply_search_history_entry(&history.recent, query, MAX_RECENT_SEARCHES);
        if updated == history.recent {
            return;
        }
        history.recent = updated;
        self.publish(&history);
        self.persist(&history);
    }
    pub fn remove_search(&self, query: &str) {
        let mut history = self.locked();
        let before = history.recent.len();
        history.recent.retain(|q| q != query);
        if history.recent.len() == before {
            return;
        }
        self.publish(&history);
        self.persist(&history);
    }
    fn load_from_disk(&self, history: &mut History) {
        history.has_loaded = true;
        self.enabled.set(self.storage.load_enabled().unwrap_or(true));
        let payload = self.storage.load_payload().unwrap_or_default();
        let stored: Vec<String> = serde_json::from_str(payload.trim()).unwrap_or_default();
        let mut recent: Vec<String> = Vec::new();
        for query in stored.iter().map(|q| q.trim()).filter(|q| q.encode_utf16().count() >= 2) {
            if recent.len() < MAX_RECENT_SEARCHES && !recent.iter().any(|q| q == query) {
                recent.push(query.to_string());
            }
        }
        history.recent = recent;
        self.publish(history);
    }
    fn publish(&self, history: &History) {
        self.ui_state.set(if self.enabled.value() { history.recent.clone() } else { Vec::new() });
    }
    fn persist(&self, history: &History) {
        if let Ok(payload) = serde_json::to_string(&history.recent) {
            self.storage.save_payload(&payload);
        }
    }
}

/// Kotlin `canReuseRequestState`: the state on screen already answers this request.
fn can_reuse_request_state(force_refresh: bool, key: &str, cached_key: Option<&str>) -> bool {
    !force_refresh && cached_key == Some(key)
}

pub(crate) fn apply_search_history_entry(current: &[String], query: &str, limit: usize) -> Vec<String> {
    let mut out = vec![query.to_string()];
    for existing in current {
        if existing != query && out.len() < limit {
            out.push(existing.clone());
        }
    }
    out
}

pub(crate) fn resolve_discover_catalog<'a>(
    sources: &'a [DiscoverCatalogOption],
    preferred: Option<&str>,
    current: Option<&str>,
) -> Option<&'a DiscoverCatalogOption> {
    let by_key = |key: Option<&str>| key.and_then(|key| sources.iter().find(|s| s.key == key));
    by_key(preferred).or_else(|| by_key(current)).or_else(|| sources.first())
}

fn supports_search(catalog: &AddonCatalog) -> bool {
    catalog.extra.iter().any(|p| p.name == "search") && !catalog.extra.iter().any(|p| p.is_required && p.name != "search")
}

fn supports_discover(catalog: &AddonCatalog) -> bool {
    if catalog.extra.iter().any(|p| p.name == "search" && p.is_required) {
        return false;
    }
    !catalog.extra.iter().any(|p| match p.name.as_str() {
        "genre" => p.is_required && p.options.is_empty(),
        "skip" | "search" => false,
        _ => p.is_required,
    })
}

fn resolve_genre_selection(option: &DiscoverCatalogOption, requested: Option<&str>) -> Option<String> {
    if option.genre_options.is_empty() {
        return None;
    }
    match requested {
        Some(genre) if option.genre_options.iter().any(|g| g == genre) => Some(genre.to_string()),
        _ if option.genre_required => option.genre_options.first().cloned(),
        _ => None,
    }
}

fn discover_sources(addons: &[ManagedAddon]) -> Vec<DiscoverCatalogOption> {
    let mut out = Vec::new();
    for addon in addons {
        let Some(manifest) = &addon.manifest else { continue };
        for catalog in manifest.catalogs.iter().filter(|c| supports_discover(c)) {
            let genre = catalog.extra.iter().find(|p| p.name == "genre");
            out.push(DiscoverCatalogOption {
                key: format!("{}:{}:{}", manifest.id, catalog.type_, catalog.id),
                addon_name: addon.display_title(),
                manifest_url: addon.manifest_url.clone(),
                r#type: catalog.type_.clone(),
                catalog_id: catalog.id.clone(),
                catalog_name: catalog.name.clone(),
                genre_options: genre.map(|g| g.options.clone()).unwrap_or_default(),
                genre_required: genre.is_some_and(|g| g.is_required),
                supports_pagination: supports_pagination(catalog),
                server: None,
            });
        }
    }
    out
}

struct SearchRequest {
    addon: ManagedAddon,
    catalog_id: String,
    catalog_name: String,
    r#type: String,
    supports_pagination: bool,
}

fn search_requests(addons: &[ManagedAddon]) -> Vec<SearchRequest> {
    let mut out = Vec::new();
    for addon in addons {
        let Some(manifest) = &addon.manifest else { continue };
        for catalog in manifest.catalogs.iter().filter(|c| supports_search(c)) {
            out.push(SearchRequest {
                addon: addon.clone(),
                catalog_id: catalog.id.clone(),
                catalog_name: catalog.name.clone(),
                r#type: catalog.type_.clone(),
                supports_pagination: supports_pagination(catalog),
            });
        }
    }
    out
}

fn unreleased_filtered(app: &App, mut page: CatalogPage) -> CatalogPage {
    if app.home.home_catalog_settings_repository.snapshot().hide_unreleased_content {
        page.items = filter_released_items(&page.items, &CurrentDateProvider::today_iso_date(), now_millis());
    }
    page
}

fn error_text(error: anyhow::Error) -> String {
    server_message(&error).unwrap_or_else(|| error.to_string())
}

impl SearchRequest {
    async fn section(self, app: &Arc<App>, query: &str, force_refresh: bool) -> Result<HomeCatalogSection, String> {
        let manifest = self.addon.manifest.as_ref().ok_or_else(|| "No manifest".to_string())?;
        let url = manifest.transport_url.clone();
        let page = fetch_catalog_page(&app.core, &url, &self.r#type, &self.catalog_id, None, Some(query), None, None, force_refresh)
            .await
            .map_err(error_text)?;
        let page = unreleased_filtered(app, page);
        let pattern = app.home.custom_poster_url_repository.pattern_for_screen(CustomPosterScreen::Search);
        let addon_name = self.addon.display_title();
        Ok(HomeCatalogSection {
            key: format!("{}:search:{}:{}:{}", manifest.id, self.r#type, self.catalog_id, query.to_lowercase()),
            title: format!("{} \u{2022} {}", self.catalog_name, media_type_label(&self.r#type)),
            subtitle: addon_name.clone(),
            addon_name,
            items: with_custom_poster_urls(&page.items, &pattern),
            available_item_count: page.raw_item_count,
            has_more: self.supports_pagination && page.next_skip.is_some(),
            target: CatalogTarget::Addon {
                manifest_url: url,
                content_type: self.r#type,
                catalog_id: self.catalog_id,
                genre: None,
                supports_pagination: self.supports_pagination,
            },
        })
    }
}

#[derive(Clone, PartialEq)]
struct DiscoverRequestKey {
    sources: Vec<DiscoverCatalogOption>,
    hide_unreleased_content: bool,
    has_pending_addon_manifests: bool,
}

#[derive(Default)]
struct SearchJobs {
    active: Option<JoinHandle<()>>,
    discover: Option<JoinHandle<()>>,
    last_request_key: Option<String>,
    discover_sources: Vec<DiscoverCatalogOption>,
    last_discover_key: Option<DiscoverRequestKey>,
}

fn abort(job: &mut Option<JoinHandle<()>>) {
    if let Some(job) = job.take() {
        job.abort();
    }
}

/// Kotlin `object SearchRepository`.
pub struct SearchRepository {
    core: Arc<Core>,
    jobs: Mutex<SearchJobs>,
    pub discover_selection_storage: DiscoverSelectionStorage,
    pub ui_state: StateFlow<SearchUiState>,
    pub discover_ui_state: StateFlow<DiscoverUiState>,
}

impl SearchRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            discover_selection_storage: DiscoverSelectionStorage::new(core.clone()),
            core,
            jobs: Mutex::default(),
            ui_state: StateFlow::new(SearchUiState::default()),
            discover_ui_state: StateFlow::new(DiscoverUiState::default()),
        }
    }

    fn kids_addons(&self, addons: &[ManagedAddon]) -> Vec<ManagedAddon> {
        let profile = self.core.app().account.profile_repository.state.value().active_profile;
        for_kids_catalogs(&enabled_addons(addons), profile.as_ref())
    }

    pub fn search(&self, query: &str, addons: &[ManagedAddon], force_refresh: bool) {
        let query = query.trim().to_string();
        if query.is_empty() {
            self.clear();
            return;
        }
        let app = self.core.app();
        let enabled = self.kids_addons(addons);
        let pending = has_pending_enabled_manifests(&enabled);
        let manifest_error = first_enabled_manifest_error(&enabled);
        let active: Vec<ManagedAddon> = enabled.into_iter().filter(|a| a.manifest.is_some()).collect();
        let server_searches = app.servers.server_catalog.search_targets();
        let mut jobs = self.jobs.lock();
        let requests = search_requests(&active);
        let no_addons = active.is_empty() && server_searches.is_empty();
        if no_addons || (requests.is_empty() && server_searches.is_empty()) {
            abort(&mut jobs.active);
            jobs.last_request_key = None;
            let reason = if pending {
                None
            } else if !no_addons {
                Some(SearchEmptyStateReason::NoSearchCatalogs)
            } else if manifest_error.is_some() {
                Some(SearchEmptyStateReason::RequestFailed)
            } else {
                Some(SearchEmptyStateReason::NoActiveAddons)
            };
            self.ui_state.set(SearchUiState {
                is_loading: pending,
                empty_state_reason: reason,
                error_message: manifest_error.filter(|_| no_addons),
                ..Default::default()
            });
            return;
        }

        let hide = app.home.home_catalog_settings_repository.snapshot().hide_unreleased_content;
        let mut key = format!("{}|{hide}|{pending}|", query.to_lowercase());
        key.push_str(
            &requests
                .iter()
                .map(|r| format!("{}:{}:{}", r.addon.manifest_url, r.r#type, r.catalog_id))
                .collect::<Vec<_>>()
                .join("|"),
        );
        for target in &server_searches {
            let libraries: Vec<String> =
                target.connection.selected_libraries(target.kind).iter().map(|l| l.id.clone()).collect();
            key.push_str(&format!("|server:{}:{}:{}", target.connection.id, target.kind.content_type(), libraries.join(",")));
        }
        if can_reuse_request_state(force_refresh, &key, jobs.last_request_key.as_deref()) {
            return;
        }
        jobs.last_request_key = Some(key.clone());

        abort(&mut jobs.active);
        self.ui_state.set(SearchUiState { is_loading: true, ..Default::default() });

        jobs.active = Some(tokio::spawn(async move {
            let mut loaders: FuturesUnordered<BoxFuture<'_, (usize, Result<HomeCatalogSection, String>)>> = FuturesUnordered::new();
            let total = requests.len() + server_searches.len();
            let offset = requests.len();
            for (index, request) in requests.into_iter().enumerate() {
                let (app, query) = (&app, &query);
                loaders.push(async move { (index, request.section(app, query, force_refresh).await) }.boxed());
            }
            for (index, target) in server_searches.iter().enumerate() {
                let (app, query) = (&app, &query);
                loaders.push(
                    async move {
                        let result = app.servers.server_catalog.search_section(target, query).await;
                        // Empty text: the server list changed under the request, which is not a failure.
                        let result = result.map_err(|e| if e.is_scope_changed() { String::new() } else { error_text(e.into()) });
                        (offset + index, result)
                    }
                    .boxed(),
                );
            }
            let repository = &app.home.search_repository;
            let mut results: Vec<Option<Result<HomeCatalogSection, String>>> = (0..total).map(|_| None).collect();
            let ordered = |results: &[Option<Result<HomeCatalogSection, String>>]| -> Vec<HomeCatalogSection> {
                results.iter().filter_map(|r| r.as_ref()?.as_ref().ok()).filter(|s| !s.items.is_empty()).cloned().collect()
            };
            while let Some((index, result)) = loaders.next().await {
                results[index] = Some(result);
                let sections = ordered(&results);
                if !sections.is_empty() {
                    let jobs = repository.jobs.lock();
                    if jobs.last_request_key.as_ref() != Some(&key) {
                        return;
                    }
                    repository.ui_state.set(SearchUiState { is_loading: true, sections, ..Default::default() });
                }
            }
            let sections = ordered(&results);
            let first_failure = results.iter().filter_map(|r| r.as_ref()?.as_ref().err()).find(|e| !e.is_empty()).cloned();
            // With nothing to show, a catalog that failed matters more than the ones that had no match.
            let failed = sections.is_empty() && first_failure.is_some();
            let mut jobs = repository.jobs.lock();
            if jobs.last_request_key.as_ref() != Some(&key) {
                return;
            }
            // A failed search is not a result to reuse: Retry must ask again.
            if failed {
                jobs.last_request_key = None;
            }
            let reason = if !sections.is_empty() || pending {
                None
            } else if failed {
                Some(SearchEmptyStateReason::RequestFailed)
            } else {
                Some(SearchEmptyStateReason::NoResults)
            };
            repository.ui_state.set(SearchUiState {
                is_loading: sections.is_empty() && pending,
                sections,
                empty_state_reason: reason,
                error_message: first_failure.filter(|_| failed),
            });
        }));
    }

    pub fn clear(&self) {
        let mut jobs = self.jobs.lock();
        abort(&mut jobs.active);
        jobs.last_request_key = None;
        self.ui_state.set(SearchUiState::default());
    }

    pub fn reset(&self) {
        let mut jobs = self.jobs.lock();
        abort(&mut jobs.active);
        abort(&mut jobs.discover);
        jobs.last_request_key = None;
        jobs.discover_sources = Vec::new();
        jobs.last_discover_key = None;
        self.ui_state.set(SearchUiState::default());
        self.discover_ui_state.set(DiscoverUiState::default());
    }

    pub fn refresh_discover(&self, addons: &[ManagedAddon], force_refresh: bool) {
        let app = self.core.app();
        let enabled = self.kids_addons(addons);
        let pending = has_pending_enabled_manifests(&enabled);
        let manifest_error = first_enabled_manifest_error(&enabled);
        let active: Vec<ManagedAddon> = enabled.into_iter().filter(|a| a.manifest.is_some()).collect();
        let libraries = app.servers.server_catalog.title_libraries();
        let mut jobs = self.jobs.lock();
        if active.is_empty() && libraries.is_empty() {
            abort(&mut jobs.discover);
            jobs.discover_sources = Vec::new();
            jobs.last_discover_key = None;
            let reason = if pending {
                None
            } else if manifest_error.is_some() {
                Some(DiscoverEmptyStateReason::RequestFailed)
            } else {
                Some(DiscoverEmptyStateReason::NoActiveAddons)
            };
            self.discover_ui_state.set(DiscoverUiState {
                is_loading: pending,
                empty_state_reason: reason,
                error_message: manifest_error,
                ..Default::default()
            });
            return;
        }

        let mut sources = discover_sources(&active);
        for library in libraries.iter().filter(|l| l.library.kind != ServerMediaKind::Mixed) {
            let content_type = library.library.kind.content_type().to_string();
            sources.push(DiscoverCatalogOption {
                key: format!("server:{}:{}", library.connection.id, library.library.id),
                addon_name: app.servers.server_repository.source_label(&library.connection),
                manifest_url: String::new(),
                r#type: content_type.clone(),
                catalog_id: library.library.id.clone(),
                catalog_name: library.title(),
                genre_options: Vec::new(),
                genre_required: false,
                supports_pagination: true,
                server: Some(CatalogTarget::Server {
                    connection_id: library.connection.id.clone(),
                    library_id: Some(library.library.id.clone()),
                    content_type,
                    collection_id: None,
                }),
            });
        }
        let current = self.discover_ui_state.value();
        let request_key = DiscoverRequestKey {
            sources: sources.clone(),
            hide_unreleased_content: app.home.home_catalog_settings_repository.snapshot().hide_unreleased_content,
            has_pending_addon_manifests: pending,
        };
        if !force_refresh && jobs.last_discover_key.as_ref() == Some(&request_key) {
            return;
        }

        jobs.discover_sources = sources.clone();
        jobs.last_discover_key = Some(request_key);
        let preferred = self
            .discover_selection_storage
            .load_catalog_key()
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty());
        let Some(selected) =
            resolve_discover_catalog(&sources, preferred.as_deref(), current.selected_catalog_key.as_deref()).cloned()
        else {
            abort(&mut jobs.discover);
            self.discover_ui_state.set(DiscoverUiState {
                is_loading: pending,
                empty_state_reason: (!pending).then_some(DiscoverEmptyStateReason::NoDiscoverCatalogs),
                ..Default::default()
            });
            return;
        };
        let mut type_options: Vec<String> = Vec::new();
        for source in &sources {
            if !type_options.contains(&source.r#type) {
                type_options.push(source.r#type.clone());
            }
        }
        self.discover_ui_state.set(DiscoverUiState {
            type_options,
            selected_type: Some(selected.r#type.clone()),
            catalog_options: sources.iter().filter(|s| s.r#type == selected.r#type).cloned().collect(),
            selected_catalog_key: Some(selected.key.clone()),
            selected_genre: resolve_genre_selection(&selected, current.selected_genre.as_deref()),
            ..Default::default()
        });
        self.load_discover_feed(&mut jobs, true, force_refresh);
    }

    pub fn select_discover_type(&self, r#type: &str) {
        let mut jobs = self.jobs.lock();
        let current = self.discover_ui_state.value();
        if current.selected_type.as_deref() == Some(r#type) {
            return;
        }
        let options: Vec<DiscoverCatalogOption> = jobs.discover_sources.iter().filter(|s| s.r#type == r#type).cloned().collect();
        let Some(selected) = options.first().cloned() else {
            self.discover_ui_state.set(DiscoverUiState {
                selected_type: Some(r#type.to_string()),
                catalog_options: Vec::new(),
                selected_catalog_key: None,
                selected_genre: None,
                items: Vec::new(),
                is_loading: false,
                next_skip: None,
                empty_state_reason: Some(DiscoverEmptyStateReason::NoDiscoverCatalogs),
                error_message: None,
                ..current
            });
            return;
        };
        self.discover_ui_state.set(DiscoverUiState {
            selected_type: Some(r#type.to_string()),
            catalog_options: options,
            selected_catalog_key: Some(selected.key.clone()),
            selected_genre: resolve_genre_selection(&selected, None),
            ..current
        });
        self.discover_selection_storage.save_catalog_key(&selected.key);
        self.load_discover_feed(&mut jobs, true, false);
    }

    pub fn select_discover_catalog(&self, catalog_key: &str) {
        let mut jobs = self.jobs.lock();
        let current = self.discover_ui_state.value();
        if current.selected_catalog_key.as_deref() == Some(catalog_key) {
            return;
        }
        let Some(selected) = current.catalog_options.iter().find(|c| c.key == catalog_key).cloned() else { return };
        self.discover_ui_state.set(DiscoverUiState {
            selected_catalog_key: Some(selected.key.clone()),
            selected_genre: resolve_genre_selection(&selected, None),
            ..current
        });
        self.discover_selection_storage.save_catalog_key(&selected.key);
        self.load_discover_feed(&mut jobs, true, false);
    }

    pub fn select_discover_genre(&self, genre: Option<&str>) {
        let mut jobs = self.jobs.lock();
        let current = self.discover_ui_state.value();
        let Some(selected) = current.selected_catalog() else { return };
        let genre = resolve_genre_selection(selected, genre);
        if current.selected_genre == genre {
            return;
        }
        self.discover_ui_state.set(DiscoverUiState { selected_genre: genre, ..current });
        self.load_discover_feed(&mut jobs, true, false);
    }

    pub fn load_more_discover(&self) {
        let mut jobs = self.jobs.lock();
        if self.discover_ui_state.with(|s| s.is_loading || s.next_skip.is_none()) {
            return;
        }
        self.load_discover_feed(&mut jobs, false, false);
    }

    fn load_discover_feed(&self, jobs: &mut SearchJobs, reset: bool, force_refresh: bool) {
        abort(&mut jobs.discover);
        let current = self.discover_ui_state.value();
        let Some(selected) = current.selected_catalog().cloned() else { return };
        let requested_skip = if reset {
            0
        } else {
            match current.next_skip {
                Some(skip) => skip,
                None => return,
            }
        };
        self.discover_ui_state.set(DiscoverUiState {
            is_loading: true,
            items: if reset { Vec::new() } else { current.items.clone() },
            next_skip: if reset { None } else { current.next_skip },
            consecutive_duplicate_pages: if reset { 0 } else { current.consecutive_duplicate_pages },
            empty_state_reason: None,
            error_message: None,
            ..current.clone()
        });

        let app = self.core.app();
        let selected_genre = current.selected_genre.clone();
        jobs.discover = Some(tokio::spawn(async move {
            let result: Result<CatalogPage, String> = match &selected.server {
                Some(server) => app
                    .servers
                    .server_catalog
                    .page(server, requested_skip, SERVER_CATALOG_PAGE_SIZE)
                    .await
                    .map_err(|e| error_text(e.into())),
                None => {
                    // Retry transient catalog failures twice with a short backoff before showing the error state.
                    let mut delays = [500u64, 1_000].into_iter();
                    loop {
                        let page = fetch_catalog_page(
                            &app.core,
                            &selected.manifest_url,
                            &selected.r#type,
                            &selected.catalog_id,
                            selected_genre.as_deref(),
                            None,
                            Some(requested_skip).filter(|s| *s > 0),
                            None,
                            force_refresh,
                        )
                        .await;
                        match (page, delays.next()) {
                            (Ok(page), _) => break Ok(page),
                            (Err(_), Some(delay)) => tokio::time::sleep(Duration::from_millis(delay)).await,
                            (Err(error), None) => break Err(error_text(error)),
                        }
                    }
                }
            };
            let result = result.map(|page| unreleased_filtered(&app, page));
            let repository = &app.home.search_repository;
            let mut jobs = repository.jobs.lock();
            let latest = repository.discover_ui_state.value();
            if latest.selected_catalog_key.as_ref() != Some(&selected.key) || latest.selected_genre != selected_genre {
                return;
            }
            match result {
                Ok(page) => {
                    let merged = if reset { page.items.clone() } else { merge_catalog_items(&latest.items, &page.items) };
                    let pattern = app.home.custom_poster_url_repository.pattern_for_screen(CustomPosterScreen::Search);
                    let merged = with_custom_poster_urls(&merged, &pattern);
                    let paginates = selected.supports_pagination || page.raw_item_count >= CATALOG_PAGE_SIZE;
                    let loaded_new = reset || merged.len() > latest.items.len();
                    let pagination = next_catalog_pagination_state(
                        paginates,
                        requested_skip,
                        &page,
                        loaded_new,
                        if reset { 0 } else { latest.consecutive_duplicate_pages },
                    );
                    repository.discover_ui_state.set(DiscoverUiState {
                        empty_state_reason: merged.is_empty().then_some(DiscoverEmptyStateReason::NoResults),
                        items: merged,
                        is_loading: false,
                        next_skip: pagination.next_skip,
                        consecutive_duplicate_pages: pagination.consecutive_duplicate_pages,
                        error_message: None,
                        ..latest
                    });
                }
                Err(message) => {
                    crate::core::log::line("SearchRepository", &format!("Discover request failed catalogId={}", selected.catalog_id));
                    // Not a result to reuse: opening Discover again must ask again.
                    jobs.last_discover_key = None;
                    repository.discover_ui_state.set(DiscoverUiState {
                        items: if reset { Vec::new() } else { latest.items.clone() },
                        is_loading: false,
                        next_skip: None,
                        empty_state_reason: Some(DiscoverEmptyStateReason::RequestFailed),
                        error_message: Some(message),
                        ..latest
                    });
                }
            }
        }));
    }
}

/// Port of SearchRequestStateTest (which saved Discover catalog comes back).
#[cfg(test)]
mod tests {
    use super::*;

    fn catalog(key: &str) -> DiscoverCatalogOption {
        DiscoverCatalogOption {
            key: key.into(),
            addon_name: "Addon".into(),
            manifest_url: "https://addon.example/manifest.json".into(),
            r#type: "movie".into(),
            catalog_id: key.into(),
            catalog_name: key.into(),
            genre_options: Vec::new(),
            genre_required: false,
            supports_pagination: false,
            server: None,
        }
    }

    #[test]
    fn the_preferred_discover_catalog_wins_then_the_current_one() {
        let sources = [catalog("first"), catalog("current"), catalog("preferred")];
        let key = |preferred, current| resolve_discover_catalog(&sources, preferred, current).map(|c| c.key.as_str());
        assert_eq!(key(Some("preferred"), Some("current")), Some("preferred"));
        assert_eq!(key(Some("unavailable"), Some("current")), Some("current"));
        assert_eq!(key(None, None), Some("first"));
    }
}

#[cfg(test)]
#[path = "search_tests.rs"]
mod ported_tests;
