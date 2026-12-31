//! features/catalog: CatalogTarget.kt, CatalogData.kt, CatalogModels.kt, CatalogRepository.kt, WatchedCatalogState.kt.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, LazyLock};

use futures::future::{BoxFuture, FutureExt, Shared};
use parking_lot::Mutex;
use tokio::task::JoinHandle;

use crate::content::{build_addon_resource_url, encode_addon_path_segment, fetch_addon_response_text, AddonCatalog};
use crate::core::http::HttpError;
use crate::core::time::now_millis;
use crate::core::{Core, StateFlow};
use crate::home::{filter_released_items, with_custom_poster_urls, CustomPosterScreen, HomeCatalogParser, MetaPreview};
use crate::library::{build_library_watched_rows, LibraryWatchedSortOption};
use crate::servers::{server_message, SERVER_CATALOG_PAGE_SIZE};
use crate::watch::CurrentDateProvider;

pub const CATALOG_PAGE_SIZE: i32 = 100;
const DUPLICATE_CATALOG_PAGE_ADVANCE_LIMIT: i32 = 3;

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
    let url = build_catalog_url(manifest_url, r#type, catalog_id, genre, search, skip);
    let payload = deduplicated_http_get_text(core, &url, force_refresh).await?;
    let parsed = HomeCatalogParser::parse_catalog_response(&payload, max_items)?;
    let next_skip = (parsed.raw_item_count > 0).then(|| skip.unwrap_or(0).saturating_add(parsed.raw_item_count));
    Ok(CatalogPage { items: parsed.items, raw_item_count: parsed.raw_item_count, next_skip })
}

pub(crate) fn build_catalog_url(manifest_url: &str, r#type: &str, catalog_id: &str, genre: Option<&str>, search: Option<&str>, skip: Option<i32>) -> String {
    let mut parts = Vec::new();
    if let Some(search) = search.filter(|v| !v.trim().is_empty()) {
        parts.push(format!("search={}", encode_addon_path_segment(search)));
    }
    if let Some(genre) = genre.filter(|v| !v.trim().is_empty()) {
        parts.push(format!("genre={}", encode_addon_path_segment(genre)));
    }
    if let Some(skip) = skip.filter(|v| *v > 0) {
        parts.push(format!("skip={skip}"));
    }
    let extra = parts.join("&");
    build_addon_resource_url(manifest_url, "catalog", r#type, catalog_id, Some(extra.as_str()).filter(|e| !e.is_empty()))
}

type SharedFetch = Shared<BoxFuture<'static, Result<Arc<str>, FetchError>>>;

/// The error of a shared fetch: every waiter gets the same message and, for HTTP errors, status.
#[derive(Clone, Debug)]
pub struct FetchError {
    pub message: String,
    /// HTTP status, when the server answered.
    pub status: Option<u16>,
    /// Network failure (Kotlin IOException).
    pub network: bool,
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for FetchError {}

/// Identical catalog requests running at the same time share one answer.
async fn deduplicated_http_get_text(core: &Arc<Core>, url: &str, force_refresh: bool) -> Result<Arc<str>, FetchError> {
    static IN_FLIGHT: LazyLock<Mutex<HashMap<(usize, String, bool), SharedFetch>>> = LazyLock::new(Default::default);
    let key = (Arc::as_ptr(core) as usize, url.to_string(), force_refresh);
    let shared = IN_FLIGHT
        .lock()
        .entry(key.clone())
        .or_insert_with(|| {
            let core = core.clone();
            let key = key.clone();
            // Spawned so a cancelled caller does not stop the request the others are waiting for.
            let task = tokio::spawn(async move {
                let result = fetch_addon_response_text(&core, &key.1, key.2).await.map(Arc::<str>::from).map_err(to_fetch_error);
                IN_FLIGHT.lock().remove(&key);
                result
            });
            async move {
                task.await.unwrap_or_else(|_| Err(FetchError { message: "Request cancelled".into(), status: None, network: false }))
            }
            .boxed()
            .shared()
        })
        .clone();
    shared.await
}

fn to_fetch_error(error: anyhow::Error) -> FetchError {
    if let Some(answered) = error.downcast_ref::<crate::content::HttpStatusException>() {
        return FetchError { message: error.to_string(), status: Some(answered.status), network: false };
    }
    let (status, network) = match error.downcast_ref::<HttpError>() {
        Some(HttpError::Status { status, .. }) => (Some(*status), false),
        Some(HttpError::Network(_)) => (None, true),
        Some(HttpError::Decode(_)) => (None, false),
        None => (None, error.downcast_ref::<std::io::Error>().is_some() || error.downcast_ref::<reqwest::Error>().is_some()),
    };
    FetchError { message: error.to_string(), status, network }
}

/// Kotlin `AddonCatalog.supportsPagination()`.
pub fn supports_pagination(catalog: &AddonCatalog) -> bool {
    catalog.extra.iter().any(|p| p.name.trim().eq_ignore_ascii_case("skip"))
        || catalog.extra_required.iter().any(|n| n.trim().eq_ignore_ascii_case("skip"))
}

pub fn next_catalog_pagination_state(
    supports_pagination: bool,
    requested_skip: i32,
    page: &CatalogPage,
    loaded_new_items: bool,
    consecutive_duplicate_pages: i32,
) -> CatalogPaginationState {
    let done = |pages| CatalogPaginationState { next_skip: None, consecutive_duplicate_pages: pages };
    let Some(next_skip) = page.next_skip.filter(|_| supports_pagination && page.raw_item_count > 0) else { return done(0) };
    if loaded_new_items {
        return CatalogPaginationState { next_skip: Some(next_skip), consecutive_duplicate_pages: 0 };
    }
    let duplicates = consecutive_duplicate_pages + 1;
    let advanced = if next_skip > requested_skip { next_skip } else { requested_skip.saturating_add(page.raw_item_count.max(1)) };
    if duplicates < DUPLICATE_CATALOG_PAGE_ADVANCE_LIMIT && advanced > requested_skip {
        CatalogPaginationState { next_skip: Some(advanced), consecutive_duplicate_pages: duplicates }
    } else {
        done(duplicates)
    }
}

pub fn merge_catalog_items(existing: &[MetaPreview], incoming: &[MetaPreview]) -> Vec<MetaPreview> {
    let mut out = existing.to_vec();
    let mut seen: HashSet<String> = existing.iter().map(MetaPreview::stable_key).collect();
    out.extend(incoming.iter().filter(|i| seen.insert(i.stable_key())).cloned());
    out
}

pub fn dedupe_catalog_items(items: &[MetaPreview]) -> Vec<MetaPreview> {
    merge_catalog_items(&[], items)
}

#[derive(Clone, PartialEq)]
struct CatalogRequest {
    target: CatalogTarget,
    hide_unreleased_content: bool,
}

#[derive(Default)]
struct CatalogJobs {
    active_job: Option<JoinHandle<()>>,
    active_request: Option<CatalogRequest>,
}

impl CatalogJobs {
    fn cancel(&mut self) {
        if let Some(job) = self.active_job.take() {
            job.abort();
        }
    }
}

/// Kotlin `object CatalogRepository`.
pub struct CatalogRepository {
    core: Arc<Core>,
    jobs: Mutex<CatalogJobs>,
    pub ui_state: StateFlow<CatalogUiState>,
}

impl CatalogRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, jobs: Mutex::default(), ui_state: StateFlow::new(CatalogUiState::default()) }
    }

    pub fn load(&self, target: CatalogTarget, force: bool) {
        let app = self.core.app();
        let request = CatalogRequest {
            target,
            hide_unreleased_content: app.home.home_catalog_settings_repository.snapshot().hide_unreleased_content,
        };
        let mut jobs = self.jobs.lock();
        if !force
            && jobs.active_request.as_ref() == Some(&request)
            && self.ui_state.with(|s| !s.items.is_empty() || s.is_loading)
        {
            return;
        }
        jobs.active_request = Some(request.clone());
        if matches!(request.target, CatalogTarget::Watched { .. }) {
            self.observe_watched(&mut jobs, request);
        } else {
            self.fetch_page(&mut jobs, request, true, force);
        }
    }

    pub fn load_more(&self) {
        let mut jobs = self.jobs.lock();
        let Some(request) = jobs.active_request.clone() else { return };
        if self.ui_state.with(|s| s.is_loading || s.next_skip.is_none()) {
            return;
        }
        self.fetch_page(&mut jobs, request, false, false);
    }

    pub fn clear(&self) {
        let mut jobs = self.jobs.lock();
        jobs.cancel();
        jobs.active_request = None;
        self.ui_state.set(CatalogUiState::default());
    }

    fn observe_watched(&self, jobs: &mut CatalogJobs, request: CatalogRequest) {
        jobs.cancel();
        self.ui_state.set(CatalogUiState { is_loading: true, ..Default::default() });
        let app = self.core.app();
        jobs.active_job = Some(tokio::spawn(async move {
            app.watch.watched_repository.ensure_loaded();
            app.watch.watch_progress_repository.ensure_loaded();
            app.library.library_repository.ensure_loaded();
            let mut watched = app.watch.watched_repository.ui_state.subscribe();
            let mut progress = app.watch.watch_progress_repository.ui_state.subscribe();
            let mut library = app.library.library_repository.ui_state.subscribe();
            let mut last: Option<CatalogUiState> = None;
            loop {
                let state = {
                    let w = watched.borrow_and_update().clone();
                    let p = progress.borrow_and_update().clone();
                    let l = library.borrow_and_update().clone();
                    watched_catalog_state(&request.target, &w, &p, &l)
                };
                if last.as_ref() != Some(&state) {
                    last = Some(state.clone());
                    let repository = &app.home.catalog_repository;
                    let jobs = repository.jobs.lock();
                    if jobs.active_request.as_ref() == Some(&request) {
                        let pattern = app.home.custom_poster_url_repository.pattern_for_screen(CustomPosterScreen::Library);
                        let items = with_custom_poster_urls(&state.items, &pattern);
                        repository.ui_state.set(CatalogUiState { items, ..state });
                    }
                }
                let changed = tokio::select! {
                    r = watched.changed() => r,
                    r = progress.changed() => r,
                    r = library.changed() => r,
                };
                if changed.is_err() {
                    return;
                }
            }
        }));
    }

    fn fetch_page(&self, jobs: &mut CatalogJobs, request: CatalogRequest, reset: bool, force_refresh: bool) {
        jobs.cancel();
        let current = self.ui_state.value();
        let requested_skip = if reset { 0 } else { match current.next_skip { Some(skip) => skip, None => return } };
        self.ui_state.set(CatalogUiState {
            items: if reset { Vec::new() } else { current.items.clone() },
            is_loading: true,
            next_skip: if reset { None } else { current.next_skip },
            error_message: None,
            ..current.clone()
        });
        let app = self.core.app();
        jobs.active_job = Some(tokio::spawn(async move {
            let result: Result<CatalogPage, String> = match &request.target {
                CatalogTarget::Addon { manifest_url, content_type, catalog_id, genre, .. } => fetch_catalog_page(
                    &app.core,
                    manifest_url,
                    content_type,
                    catalog_id,
                    genre.as_deref(),
                    None,
                    Some(requested_skip).filter(|s| *s > 0),
                    None,
                    force_refresh,
                )
                .await
                .map_err(|e| e.to_string()),
                CatalogTarget::Server { .. } => app
                    .servers
                    .server_catalog
                    .page(&request.target, requested_skip, SERVER_CATALOG_PAGE_SIZE)
                    .await
                    .map_err(server_page_error),
                CatalogTarget::Watched { .. } => Err("Unable to load catalog items.".to_string()),
            };
            let repository = &app.home.catalog_repository;
            let jobs = repository.jobs.lock();
            if jobs.active_request.as_ref() != Some(&request) {
                return;
            }
            match result {
                Ok(mut page) => {
                    if request.hide_unreleased_content {
                        page.items = filter_released_items(&page.items, &CurrentDateProvider::today_iso_date(), now_millis());
                    }
                    let merged = if reset {
                        dedupe_catalog_items(&page.items)
                    } else {
                        repository.ui_state.with(|s| merge_catalog_items(&s.items, &page.items))
                    };
                    let paginates = request.target.supports_pagination() || page.raw_item_count >= CATALOG_PAGE_SIZE;
                    let loaded_new = reset || merged.len() > current.items.len();
                    let pagination = next_catalog_pagination_state(
                        paginates,
                        requested_skip,
                        &page,
                        loaded_new,
                        if reset { 0 } else { current.consecutive_duplicate_pages },
                    );
                    let pattern = app.home.custom_poster_url_repository.pattern_for_screen(CustomPosterScreen::Home);
                    repository.ui_state.set(CatalogUiState {
                        items: with_custom_poster_urls(&merged, &pattern),
                        is_loading: false,
                        next_skip: pagination.next_skip,
                        consecutive_duplicate_pages: pagination.consecutive_duplicate_pages,
                        error_message: None,
                    });
                }
                Err(message) => repository.ui_state.set(CatalogUiState {
                    items: if reset { Vec::new() } else { current.items.clone() },
                    is_loading: false,
                    next_skip: None,
                    error_message: Some(message),
                    ..current.clone()
                }),
            }
            drop(jobs);
        }));
    }
}

/// Kotlin `error.serverMessage() ?: error.message` for a server catalog page. Unlike the Home rows and the
/// search, this page also says so when the server list changed under it.
fn server_page_error(error: crate::servers::ServerException) -> String {
    if error.is_scope_changed() {
        return error.message;
    }
    let error = anyhow::Error::from(error);
    server_message(&error).unwrap_or_else(|| error.to_string())
}

// WatchedCatalogState.kt

/// Kotlin `watchedCatalogState(target, watched, progress, library)`; `target` must be `CatalogTarget::Watched`.
pub fn watched_catalog_state(
    target: &CatalogTarget,
    watched: &crate::watch::WatchedUiState,
    progress: &crate::watch::WatchProgressUiState,
    library: &crate::library::LibraryUiState,
) -> CatalogUiState {
    let CatalogTarget::Watched { content_type, sort_option } = target else { return CatalogUiState::default() };
    let library_items: Vec<_> = library.sections.iter().flat_map(|s| s.items.iter().cloned()).collect();
    let rows = build_library_watched_rows(&watched.items, &progress.entries, &library_items, *sort_option);
    let entries = if content_type == "movie" { rows.movies } else { rows.series };
    let items: Vec<MetaPreview> = entries.iter().map(|e| e.to_meta_preview()).collect();
    CatalogUiState { items: dedupe_catalog_items(&items), is_loading: !watched.is_loaded, ..Default::default() }
}

/// Port of CatalogPaginationStateTest.
#[cfg(test)]
mod tests {
    use super::*;

    fn page(raw_item_count: i32, next_skip: Option<i32>) -> CatalogPage {
        CatalogPage { items: Vec::new(), raw_item_count, next_skip }
    }

    #[test]
    fn a_catalog_page_says_that_the_server_list_changed() {
        use crate::servers::{ServerException, ServerFailure};
        let changed = ServerException::new(ServerFailure::Failed, Some(ServerException::SCOPE_CHANGED.to_string()));
        assert_eq!(server_page_error(changed), "Server scope changed");
    }

    #[test]
    fn pagination_advances_and_stops_after_repeated_duplicate_pages() {
        let state = next_catalog_pagination_state(true, 11, &page(17, Some(28)), true, 0);
        assert_eq!((state.next_skip, state.consecutive_duplicate_pages), (Some(28), 0));
        let state = next_catalog_pagination_state(true, 45, &page(18, Some(63)), false, 0);
        assert_eq!((state.next_skip, state.consecutive_duplicate_pages), (Some(63), 1));
        let state = next_catalog_pagination_state(true, 81, &page(18, Some(99)), false, 2);
        assert_eq!((state.next_skip, state.consecutive_duplicate_pages), (None, 3));
    }

    #[test]
    fn pagination_support_reads_both_forms_of_the_skip_extra() {
        let mut catalog: AddonCatalog =
            serde_json::from_value(serde_json::json!({"type": "movie", "id": "popular", "name": "Popular"})).unwrap();
        assert!(!supports_pagination(&catalog));
        catalog.extra = vec![serde_json::from_value(serde_json::json!({"name": "Skip"})).unwrap()];
        assert!(supports_pagination(&catalog));
        catalog.extra = Vec::new();
        catalog.extra_required = vec![" skip ".into()];
        assert!(supports_pagination(&catalog));
    }
}

#[cfg(test)]
#[path = "catalog_tests.rs"]
mod ported_tests;
