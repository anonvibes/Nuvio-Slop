//! HomeRepository.kt, HomeHeroMetaRepository.kt (+ HomeCatalogLoading/FetchRetry helpers, internal).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::stream::{FuturesUnordered, StreamExt};
use parking_lot::Mutex;
use tokio::sync::{mpsc, Semaphore};
use tokio::task::JoinHandle;

use crate::account::for_kids_catalogs;
use crate::app::App;
use crate::content::{enabled_addons, ManagedAddon, MetaDetails, MetaExternalRating};
use crate::core::time::now_millis;
use crate::core::{Core, StateFlow};
use crate::home::home_catalog_settings::HomeCatalogSettingsSnapshot;
use crate::home::home_models::all_home_catalog_definitions;
use crate::home::{
    fetch_catalog_page, filter_released_items, find_collection_catalog, merge_catalog_items, reapply_custom_poster_urls,
    with_custom_poster_urls, CatalogPage, CatalogTarget, Collection, CollectionSource, CustomPosterScreen,
    HomeCatalogDefinition, HomeCatalogSection, HomeHeroMeta, HomeUiState, MetaPreview,
};
use crate::metadata::MdbListSettings;
use crate::watch::CurrentDateProvider;

const HOME_HERO_ITEM_LIMIT: usize = 8;
const HOME_COLLECTION_HERO_SOURCE_LIMIT: usize = 6;
const HOME_COLLECTION_HERO_SOURCE_ITEM_LIMIT: usize = 8;
const HOME_CATALOG_FETCH_TOTAL: usize = 16;
// Below the server's own limit per host, which leaves room for a title or stream lookup.
const HOME_CATALOG_FETCH_PER_SERVER: usize = 4;
pub(crate) const HOME_CATALOG_CACHE_TTL_MS: i64 = 20 * 60 * 1000;
const HOME_CATALOG_PREVIEW_FETCH_LIMIT: i32 = 18;
const DESKTOP_HOME_CATALOG_PREVIEW_FETCH_LIMIT: usize = 64;
const DESKTOP_HOME_CATALOG_PREVIEW_MAX_PAGES: usize = 4;

pub(crate) fn is_home_catalog_cache_fresh(fetched_at: Option<i64>, now: i64) -> bool {
    fetched_at.is_some_and(|at| now >= at && now - at < HOME_CATALOG_CACHE_TTL_MS)
}

fn server_of_url(manifest_url: &str) -> String {
    let rest = manifest_url.split_once("://").map_or(manifest_url, |(_, rest)| rest);
    rest.split('/').next().unwrap_or_default().to_lowercase()
}

// HomeFetchRetry.kt

const HOME_FETCH_RETRY_DELAYS_MS: [u64; 2] = [500, 1_000];
const HOME_FETCH_RETRY_WINDOW: Duration = Duration::from_secs(10);
/// A server that failed more often than this with no success in between is not retried.
const HOME_FETCH_FAILURES_IN_A_ROW: u32 = 5;

/// The retries of one Home load. Nothing is retried while there is no internet.
#[derive(Default)]
struct HomeFetchRetry {
    /// For the network status; None outside a real load.
    core: Option<Arc<Core>>,
    failures_in_a_row: Mutex<HashMap<String, u32>>,
}

impl HomeFetchRetry {
    async fn retry_quick_failures<T, F: Future<Output = anyhow::Result<T>>>(
        &self,
        manifest_url: &str,
        block: impl Fn() -> F,
    ) -> anyhow::Result<T> {
        let server = server_of_url(manifest_url);
        let mut retries = 0;
        loop {
            let started = Instant::now();
            match block().await {
                Ok(result) => {
                    self.failures_in_a_row.lock().remove(&server);
                    return Ok(result);
                }
                Err(error) => {
                    if !may_pass(&error) {
                        return Err(error);
                    }
                    let failures = {
                        let mut map = self.failures_in_a_row.lock();
                        let count = map.entry(server.clone()).or_insert(0);
                        *count += 1;
                        *count
                    };
                    if retries == HOME_FETCH_RETRY_DELAYS_MS.len()
                        || failures > HOME_FETCH_FAILURES_IN_A_ROW
                        || started.elapsed() > HOME_FETCH_RETRY_WINDOW
                        || self.core.as_ref().is_some_and(|core| {
                            core.network_status.ui_state.value().condition
                                == crate::core::network::status::NetworkCondition::NoInternet
                        })
                    {
                        return Err(error);
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(HOME_FETCH_RETRY_DELAYS_MS[retries])).await;
            retries += 1;
        }
    }
}

/// A network error, a timeout (408) or a server error.
fn may_pass(error: &anyhow::Error) -> bool {
    match error.downcast_ref::<crate::home::catalog::FetchError>() {
        Some(e) => match e.status {
            Some(status) => status == 408 || (500..=599).contains(&status),
            None => e.network,
        },
        None => false,
    }
}

// HomeCatalogLoading.kt

/// Paint each usable page before requesting the rest of a desktop shelf.
pub(crate) async fn load_home_catalog_preview<F: Future<Output = anyhow::Result<CatalogPage>>>(
    supports_pagination: bool,
    item_limit: usize,
    max_pages: usize,
    mut fetch: impl FnMut(Option<i32>, i32) -> F,
    mut on_preview: impl FnMut(CatalogPage),
) -> anyhow::Result<CatalogPage> {
    let mut items: Vec<MetaPreview> = Vec::new();
    let mut raw_item_count = 0;
    let mut next_skip = None;
    let mut pages = 0;
    loop {
        let page = fetch(next_skip, item_limit.saturating_sub(items.len()) as i32).await?;
        items = merge_catalog_items(&items, &page.items);
        items.truncate(item_limit);
        raw_item_count += page.raw_item_count;
        next_skip = page.next_skip;
        pages += 1;
        let preview = CatalogPage { items: items.clone(), raw_item_count, next_skip };
        if !supports_pagination || next_skip.is_none() || items.len() >= item_limit || pages >= max_pages {
            return Ok(preview);
        }
        on_preview(preview);
    }
}

struct HomeCatalogUpdate {
    request: HomeCatalogDefinition,
    result: Result<HomeCatalogSection, String>,
    complete: bool,
}

#[derive(Default)]
struct Data {
    active_job: Option<JoinHandle<()>>,
    active_request_key: Option<String>,
    current_request_key: Option<String>,
    current_definitions: Vec<HomeCatalogDefinition>,
    cached_sections: HashMap<String, HomeCatalogSection>,
    cached_section_timestamps: HashMap<String, i64>,
    cached_collection_hero_items: Vec<MetaPreview>,
    collection_hero_job: Option<JoinHandle<()>>,
    collection_hero_request_key: Option<String>,
    last_published_catalog_hero_empty: bool,
    started: bool,
    last_error_message: Option<String>,
    // The request whose catalog hero is on screen. While that request keeps loading,
    // its hero is kept as is so later catalog pages do not reshuffle the banner.
    published_hero_request_key: Option<String>,
    published_hero_settings: Option<(Option<String>, HashSet<String>)>,
}

impl Data {
    fn hero_empty(&self) -> bool {
        // Kotlin starts this flag as true.
        !self.started || self.last_published_catalog_hero_empty
    }
}

/// Kotlin `object HomeRepository`.
pub struct HomeRepository {
    core: Arc<Core>,
    data: Mutex<Data>,
    pub ui_state: StateFlow<HomeUiState>,
}

impl HomeRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, data: Mutex::default(), ui_state: StateFlow::new(HomeUiState::default()) }
    }

    fn kids_addons(app: &App, addons: &[ManagedAddon]) -> Vec<ManagedAddon> {
        let profile = app.account.profile_repository.state.value().active_profile;
        for_kids_catalogs(&enabled_addons(addons), profile.as_ref())
    }

    pub fn refresh(&self, addons: &[ManagedAddon], force: bool) {
        let app = self.core.app();
        let active_addons = Self::kids_addons(&app, addons);
        let requests = all_home_catalog_definitions(&app, &active_addons);
        let settings = app.home.home_catalog_settings_repository.snapshot();
        let mut data = self.data.lock();
        // A profile switch rebuilds the addon list before its manifests resolve. An empty definition
        // list then only means "not known yet", so keep the section cache.
        let pending = requests.is_empty() && active_addons.iter().any(|a| a.manifest.is_none());
        data.current_definitions = requests.clone();
        if !pending {
            let keys: HashSet<String> = requests.iter().map(HomeCatalogDefinition::cache_key).collect();
            data.cached_sections.retain(|k, _| keys.contains(k));
            data.cached_section_timestamps.retain(|k, _| keys.contains(k));
        }
        // Sorted: the server's addon list can come back in another order.
        let mut cache_keys: Vec<String> = requests.iter().map(HomeCatalogDefinition::cache_key).collect();
        cache_keys.sort();
        let request_key = cache_keys.join("|");
        data.current_request_key = Some(request_key.clone());

        if !force && data.active_request_key.as_ref() == Some(&request_key) && self.ui_state.with(|s| s.is_loading) {
            return;
        }

        let now = now_millis();
        let to_fetch: Vec<HomeCatalogDefinition> = requests
            .iter()
            .filter(|r| force || !is_home_catalog_cache_fresh(data.cached_section_timestamps.get(&r.cache_key()).copied(), now))
            .cloned()
            .collect();

        crate::core::log::line(
            "HomeRepository",
            &format!("refresh() definitions={} reused={} fetch={} pending={pending}", requests.len(), data.cached_sections.len(), to_fetch.len()),
        );

        // No requests at all also means nothing to fetch; only then are the hero sources refreshed.
        if to_fetch.is_empty() {
            if let Some(job) = data.active_job.take() {
                job.abort();
            }
            data.active_request_key = None;
            data.last_error_message = None;
            self.publish(&app, &mut data, false, Some(&request_key), true, false);
            self.ensure_collection_hero_fallback(&app, &mut data, &active_addons, force, requests.is_empty(), Some(&request_key));
            return;
        }

        data.active_request_key = Some(request_key.clone());
        let retry = Arc::new(HomeFetchRetry { core: Some(self.core.clone()), ..Default::default() });
        if let Some(job) = data.active_job.take() {
            job.abort();
        }
        // Publish any definition-matching cached sections before refreshing expired or missing catalogs.
        self.publish(&app, &mut data, true, Some(&request_key), false, false);
        data.active_job = Some(tokio::spawn(load_rows(app.clone(), retry, to_fetch, settings, active_addons, request_key, force)));
    }

    pub fn apply_current_settings(&self) {
        let app = self.core.app();
        let addons = Self::kids_addons(&app, &app.content.addon_repository.ui_state.value().addons);
        let mut data = self.data.lock();
        let key = data.current_request_key.clone();
        let loading = self.ui_state.with(|s| s.is_loading);
        self.publish(&app, &mut data, loading, key.as_deref(), !loading, false);
        self.ensure_collection_hero_fallback(&app, &mut data, &addons, false, false, key.as_deref());
    }

    /// Kotlin default `preserveCatalogCache = false`.
    pub fn clear(&self, preserve_catalog_cache: bool) {
        let mut data = self.data.lock();
        let mut old = std::mem::take(&mut *data);
        if let Some(job) = old.active_job.take() {
            job.abort();
        }
        if let Some(job) = old.collection_hero_job.take() {
            job.abort();
        }
        if preserve_catalog_cache {
            data.cached_sections = old.cached_sections;
            data.cached_section_timestamps = old.cached_section_timestamps;
        }
        self.ui_state.set(HomeUiState::default());
    }

    fn publish(
        &self,
        app: &App,
        data: &mut Data,
        is_loading: bool,
        request_key: Option<&str>,
        hero_sources_resolved: bool,
        keep_published_hero: bool,
    ) {
        let snapshot = app.home.home_catalog_settings_repository.snapshot();
        let preferences = &snapshot.preferences;
        let today = snapshot.hide_unreleased_content.then(CurrentDateProvider::today_iso_date);
        let pattern = app.home.custom_poster_url_repository.pattern_for_screen(CustomPosterScreen::Home);
        let now = now_millis();
        let decorate = |section: &HomeCatalogSection| {
            let mut section = section.clone();
            section.items = reapply_custom_poster_urls(&section.items, &pattern);
            if let Some(today) = &today {
                section.items = filter_released_items(&section.items, today, now);
            }
            section
        };
        let order = |d: &HomeCatalogDefinition| preferences.get(&d.key).map_or(i32::MAX, |p| p.order);
        let mut definitions: Vec<&HomeCatalogDefinition> = data.current_definitions.iter().collect();
        definitions.sort_by_key(|d| order(d));
        let sections: Vec<HomeCatalogSection> = definitions
            .iter()
            .filter_map(|definition| {
                let preference = preferences.get(&definition.key);
                if preference.is_some_and(|p| !p.enabled) {
                    return None;
                }
                let mut section = decorate(data.cached_sections.get(&definition.cache_key())?);
                if section.items.is_empty() {
                    return None;
                }
                let custom = preference.map(|p| p.custom_title.clone()).unwrap_or_default();
                section.title =
                    if custom.trim().is_empty() { definition.title_for(snapshot.show_catalog_type) } else { custom };
                // The addon name is not part of the cache key, so a rename shows up here.
                section.subtitle = definition.addon_name.clone();
                section.addon_name = definition.addon_name.clone();
                Some(section)
            })
            .collect();
        let error_message = if sections.is_empty() { data.last_error_message.clone() } else { None };

        if snapshot.hero_enabled && !hero_sources_resolved {
            let hero_items = self.ui_state.with(|s| s.hero_items.clone());
            self.ui_state.set(HomeUiState { is_loading, hero_items, sections, error_message });
            return;
        }

        let hero_source = |d: &&HomeCatalogDefinition| preferences.get(&d.key).is_none_or(|p| p.hero_source_enabled);
        // What the banner is built from; a change here must not be hidden by the kept banner.
        let hero_settings = (
            today.clone(),
            data.current_definitions.iter().filter(hero_source).map(|d| d.key.clone()).collect::<HashSet<_>>(),
        );
        let current_hero = self.ui_state.with(|s| s.hero_items.clone());
        let keep = keep_published_hero
            && snapshot.hero_enabled
            && !current_hero.is_empty()
            && request_key.is_some()
            && request_key == data.published_hero_request_key.as_deref()
            && data.published_hero_settings.as_ref() == Some(&hero_settings);
        let catalog_hero = if keep {
            current_hero
        } else if snapshot.hero_enabled {
            let mut random = KotlinRandom::new(string_hash(request_key.unwrap_or("")).wrapping_abs().wrapping_add(1));
            if request_key.is_none() {
                random = KotlinRandom::new(1);
            }
            let mut seen = HashSet::new();
            let mut items: Vec<MetaPreview> = data
                .current_definitions
                .iter()
                .filter(hero_source)
                .filter_map(|d| data.cached_sections.get(&d.cache_key()))
                .flat_map(|s| decorate(s).items)
                .filter(|i| seen.insert(i.stable_key()))
                .collect();
            random.shuffle(&mut items);
            items.truncate(HOME_HERO_ITEM_LIMIT);
            items
        } else {
            Vec::new()
        };
        data.started = true;
        data.last_published_catalog_hero_empty = snapshot.hero_enabled && catalog_hero.is_empty();
        data.published_hero_request_key = request_key.filter(|_| !catalog_hero.is_empty()).map(str::to_string);
        data.published_hero_settings = Some(hero_settings);
        let hero_items = if !snapshot.hero_enabled {
            Vec::new()
        } else if catalog_hero.is_empty() {
            data.cached_collection_hero_items.clone()
        } else {
            catalog_hero
        };
        self.ui_state.set(HomeUiState { is_loading, hero_items, sections, error_message });
    }

    fn ensure_collection_hero_fallback(
        &self,
        app: &Arc<App>,
        data: &mut Data,
        addons: &[ManagedAddon],
        force_refresh: bool,
        refresh_sources: bool,
        request_key: Option<&str>,
    ) {
        if !data.hero_empty() {
            return;
        }
        let snapshot = app.home.home_catalog_settings_repository.snapshot();
        if !snapshot.hero_enabled {
            return;
        }
        let collections = enabled_collections_for_hero(app, &snapshot);
        if collections.is_empty() {
            data.cached_collection_hero_items = Vec::new();
            data.collection_hero_request_key = None;
            return;
        }
        let next_key = collection_hero_request_key(&collections, addons, &snapshot, request_key);
        if !refresh_sources && data.collection_hero_request_key.as_ref() == Some(&next_key) {
            return;
        }
        if let Some(job) = data.collection_hero_job.take() {
            job.abort();
        }
        data.collection_hero_request_key = Some(next_key.clone());
        data.cached_collection_hero_items = Vec::new();
        let loading = self.ui_state.with(|s| s.is_loading);
        self.publish(app, data, loading, request_key, !loading, false);

        let app = app.clone();
        let addons = addons.to_vec();
        let request_key = request_key.map(str::to_string);
        data.collection_hero_job = Some(tokio::spawn(async move {
            let sources: Vec<CollectionSource> = collections
                .iter()
                .flat_map(|c| &c.folders)
                .flat_map(|f| f.resolved_sources())
                .filter(|s| !s.is_unsupported())
                .take(HOME_COLLECTION_HERO_SOURCE_LIMIT)
                .collect();
            let results = futures::future::join_all(
                sources.iter().map(|source| collection_hero_items(&app, source, &addons, force_refresh)),
            )
            .await;
            let mut random = KotlinRandom::new(string_hash(&next_key).wrapping_abs().wrapping_add(7));
            let mut seen = HashSet::new();
            let mut items: Vec<MetaPreview> =
                round_robin(&results).into_iter().filter(|i| seen.insert(i.stable_key())).collect();
            random.shuffle(&mut items);
            items.truncate(HOME_HERO_ITEM_LIMIT);
            let repository = &app.home.home_repository;
            let mut data = repository.data.lock();
            if data.collection_hero_request_key.as_ref() != Some(&next_key) {
                return;
            }
            data.cached_collection_hero_items = items;
            let loading = repository.ui_state.with(|s| s.is_loading);
            repository.publish(&app, &mut data, loading, request_key.as_deref(), !loading, false);
        }));
    }
}

/// Kotlin `forEachHomeCatalogUpdateByServer`: at most `total_limit` requests at once and
/// `per_server` of one server. Every request is queued at once, in order; dropping this future drops them all.
pub(crate) async fn for_each_update_by_server<R, U, F: Future<Output = ()>>(
    requests: Vec<R>,
    total_limit: usize,
    per_server: usize,
    server_of: impl Fn(&R) -> String,
    fetch: impl Fn(R, mpsc::UnboundedSender<U>) -> F,
    mut on_update: impl FnMut(U),
) {
    let total = Arc::new(Semaphore::new(total_limit));
    let mut servers: HashMap<String, Arc<Semaphore>> = HashMap::new();
    let (sender, mut updates) = mpsc::unbounded_channel::<U>();
    let mut workers = FuturesUnordered::new();
    for request in requests {
        let server = servers.entry(server_of(&request)).or_insert_with(|| Arc::new(Semaphore::new(per_server))).clone();
        let (total, work) = (total.clone(), fetch(request, sender.clone()));
        workers.push(async move {
            // The server's slot first: a row waiting for its server must not occupy a shared one.
            let Ok(_server) = server.acquire_owned().await else { return };
            let Ok(_slot) = total.acquire_owned().await else { return };
            work.await;
        });
    }
    drop(sender);

    loop {
        let update = tokio::select! {
            biased;
            update = updates.recv() => update,
            Some(()) = workers.next() => continue,
        };
        let Some(update) = update else { break };
        on_update(update);
    }
    // A fetch that let go of its sender early still has to run to the end.
    while workers.next().await.is_some() {}
}

async fn load_rows(
    app: Arc<App>,
    retry: Arc<HomeFetchRetry>,
    to_fetch: Vec<HomeCatalogDefinition>,
    settings: HomeCatalogSettingsSnapshot,
    active_addons: Vec<ManagedAddon>,
    request_key: String,
    force: bool,
) {
    let requests = prioritize_definitions(to_fetch, &settings);
    let mut loaded = app.home.home_repository.data.lock().cached_sections.clone();
    let hero_keys: HashSet<String> = requests
        .iter()
        .filter(|d| settings.hero_enabled && settings.preferences.get(&d.key).is_none_or(|p| p.hero_source_enabled))
        .map(HomeCatalogDefinition::cache_key)
        .collect();
    let mut attempted: HashSet<String> = HashSet::new();
    let mut previewed: HashSet<String> = HashSet::new();
    let mut first_error: Option<String> = None;

    for_each_update_by_server(
        requests,
        HOME_CATALOG_FETCH_TOTAL,
        HOME_CATALOG_FETCH_PER_SERVER,
        |request: &HomeCatalogDefinition| {
            request.server_connection_id.clone().unwrap_or_else(|| server_of_url(&request.manifest_url))
        },
        |request: HomeCatalogDefinition, sender: mpsc::UnboundedSender<HomeCatalogUpdate>| {
            let (app, retry) = (app.clone(), retry.clone());
            async move {
                let result = to_section(&app, &retry, &request, force, |preview| {
                    let _ = sender.send(HomeCatalogUpdate { request: request.clone(), result: Ok(preview), complete: false });
                })
                .await
                .map_err(|e| e.to_string());
                let _ = sender.send(HomeCatalogUpdate { request: request.clone(), result, complete: true });
            }
        },
        |HomeCatalogUpdate { request, result, complete }| {
            let repository = &app.home.home_repository;
            let mut data = repository.data.lock();
            if data.active_request_key.as_ref() != Some(&request_key) {
                return;
            }
            let cache_key = request.cache_key();
            let mut has_items = false;
            match result {
                Ok(section) => {
                    has_items = !section.items.is_empty();
                    loaded.insert(cache_key.clone(), section);
                    // Only a completed preview is fresh. A cancelled/failed continuation keeps its
                    // first page visible but retryable.
                    if complete {
                        data.cached_section_timestamps.insert(cache_key.clone(), now_millis());
                    } else {
                        data.cached_section_timestamps.remove(&cache_key);
                    }
                }
                // The server list changed under the request (Kotlin cancels): the reload that follows reports.
                Err(message) if message == crate::servers::ServerException::SCOPE_CHANGED => {}
                Err(message) => {
                    first_error.get_or_insert(message);
                }
            }
            // A hero source counts as resolved once its full fetch finished or its first page has items.
            if complete {
                attempted.insert(cache_key.clone());
            }
            if has_items {
                previewed.insert(cache_key);
            }
            let resolved = hero_keys.iter().all(|k| attempted.contains(k) || previewed.contains(k));
            data.cached_sections = loaded.clone();
            data.last_error_message = first_error.clone();
            repository.publish(&app, &mut data, true, Some(&request_key), resolved, true);
        },
    )
    .await;

    let repository = &app.home.home_repository;
    let mut data = repository.data.lock();
    if data.active_request_key.as_ref() != Some(&request_key) {
        return;
    }
    data.cached_sections = loaded;
    data.last_error_message = first_error;
    data.active_request_key = None;
    repository.publish(&app, &mut data, false, Some(&request_key), true, true);
    repository.ensure_collection_hero_fallback(&app, &mut data, &active_addons, force, true, Some(&request_key));
}

async fn to_section(
    app: &Arc<App>,
    retry: &HomeFetchRetry,
    definition: &HomeCatalogDefinition,
    force_refresh: bool,
    mut on_preview: impl FnMut(HomeCatalogSection),
) -> anyhow::Result<HomeCatalogSection> {
    let section = |target: CatalogTarget, items: Vec<MetaPreview>, count: i32, has_more: bool| HomeCatalogSection {
        key: definition.key.clone(),
        title: definition.default_title.clone(),
        subtitle: definition.addon_name.clone(),
        addon_name: definition.addon_name.clone(),
        target,
        items,
        available_item_count: count,
        has_more,
    };
    if let Some(connection_id) = &definition.server_connection_id {
        let target = CatalogTarget::Server {
            connection_id: connection_id.clone(),
            library_id: Some(definition.catalog_id.clone()),
            content_type: definition.r#type.clone(),
            collection_id: None,
        };
        let page = app.servers.server_catalog.page(&target, 0, HOME_CATALOG_PREVIEW_FETCH_LIMIT).await?;
        return Ok(section(target, page.items, page.raw_item_count, page.next_skip.is_some()));
    }
    let pattern = app.home.custom_poster_url_repository.pattern_for_screen(CustomPosterScreen::Home);
    let build = |page: CatalogPage| {
        let items = if pattern.trim().is_empty() { page.items } else { with_custom_poster_urls(&page.items, &pattern) };
        section(
            CatalogTarget::Addon {
                manifest_url: definition.manifest_url.clone(),
                content_type: definition.r#type.clone(),
                catalog_id: definition.catalog_id.clone(),
                genre: definition.genre.clone(),
                supports_pagination: definition.supports_pagination,
            },
            items,
            page.raw_item_count,
            definition.supports_pagination && page.next_skip.is_some(),
        )
    };
    let page = load_home_catalog_preview(
        definition.supports_pagination,
        DESKTOP_HOME_CATALOG_PREVIEW_FETCH_LIMIT,
        DESKTOP_HOME_CATALOG_PREVIEW_MAX_PAGES,
        |next_skip, remaining| {
            retry.retry_quick_failures(&definition.manifest_url, move || async move {
                fetch_catalog_page(
                    &app.core,
                    &definition.manifest_url,
                    &definition.r#type,
                    &definition.catalog_id,
                    definition.genre.as_deref(),
                    None,
                    next_skip,
                    Some(remaining),
                    force_refresh,
                )
                .await
            })
        },
        |preview| on_preview(build(preview)),
    )
    .await?;
    Ok(build(page))
}

fn enabled_collections_for_hero(app: &App, snapshot: &HomeCatalogSettingsSnapshot) -> Vec<Collection> {
    let preference = |c: &Collection| snapshot.preferences.get(&format!("collection_{}", c.id));
    let mut out: Vec<Collection> = app
        .home
        .collection_repository
        .collections
        .value()
        .into_iter()
        .filter(|c| !c.folders.is_empty() && preference(c).is_none_or(|p| p.enabled))
        .collect();
    out.sort_by_key(|c| preference(c).map_or(i32::MAX, |p| p.order));
    out
}

async fn collection_hero_items(app: &Arc<App>, source: &CollectionSource, addons: &[ManagedAddon], force_refresh: bool) -> Vec<MetaPreview> {
    let page = if source.is_tmdb() {
        app.home.tmdb_collection_source_resolver.resolve(source, 1).await.ok()
    } else {
        let Some(catalog_source) = source.addon_catalog_source() else { return Vec::new() };
        let Some(resolved) = find_collection_catalog(addons, &catalog_source) else { return Vec::new() };
        let genre = catalog_source
            .genre
            .clone()
            .filter(|g| !g.trim().is_empty())
            .or_else(|| resolved.catalog.required_genre_default());
        if !resolved.catalog.can_be_requested_with(genre.as_deref()) {
            return Vec::new();
        }
        fetch_catalog_page(
            &app.core,
            &resolved.addon.manifest_url,
            &catalog_source.r#type,
            &catalog_source.catalog_id,
            genre.as_deref(),
            None,
            None,
            Some(HOME_COLLECTION_HERO_SOURCE_ITEM_LIMIT as i32),
            force_refresh,
        )
        .await
        .ok()
    };
    let Some(page) = page else { return Vec::new() };
    if app.home.home_catalog_settings_repository.snapshot().hide_unreleased_content {
        filter_released_items(&page.items, &CurrentDateProvider::today_iso_date(), now_millis())
    } else {
        page.items
    }
}

fn round_robin(results: &[Vec<MetaPreview>]) -> Vec<MetaPreview> {
    let limit = HOME_COLLECTION_HERO_SOURCE_LIMIT * HOME_COLLECTION_HERO_SOURCE_ITEM_LIMIT;
    let mut merged = Vec::new();
    let longest = results.iter().map(Vec::len).max().unwrap_or(0);
    for row in 0..longest {
        if merged.len() >= limit {
            break;
        }
        merged.extend(results.iter().filter_map(|r| r.get(row)).cloned());
    }
    merged
}

fn collection_hero_request_key(
    collections: &[Collection],
    addons: &[ManagedAddon],
    snapshot: &HomeCatalogSettingsSnapshot,
    request_key: Option<&str>,
) -> String {
    let mut out = format!("{}|hideUnreleased={}|collections=", request_key.unwrap_or(""), snapshot.hide_unreleased_content);
    for collection in collections {
        let order = snapshot.preferences.get(&format!("collection_{}", collection.id)).map_or(i32::MAX, |p| p.order);
        out.push_str(&format!("{}:{order}:", collection.id));
        for folder in &collection.folders {
            out.push_str(&format!("{}[", folder.id));
            for source in folder.resolved_sources() {
                out.push_str(&source.catalog_route_key());
                out.push(',');
            }
            out.push(']');
        }
        out.push(';');
    }
    out.push_str("|addons=");
    for addon in addons {
        let id = addon.manifest.as_ref().map(|m| m.id.clone()).unwrap_or_default();
        let count = addon.manifest.as_ref().map_or(0, |m| m.catalogs.len());
        out.push_str(&format!("{id}:{}:{count};", addon.manifest_url));
    }
    out
}

fn prioritize_definitions(mut definitions: Vec<HomeCatalogDefinition>, snapshot: &HomeCatalogSettingsSnapshot) -> Vec<HomeCatalogDefinition> {
    definitions.sort_by_key(|d| snapshot.preferences.get(&d.key).map_or(i32::MAX, |p| p.order));
    let (mut priority, remainder): (Vec<_>, Vec<_>) = definitions.into_iter().partition(|d| {
        snapshot.preferences.get(&d.key).is_none_or(|p| p.enabled || (snapshot.hero_enabled && p.hero_source_enabled))
    });
    priority.extend(remainder);
    priority
}

/// Java/Kotlin `String.hashCode()`.
fn string_hash(text: &str) -> i32 {
    text.encode_utf16().fold(0i32, |h, unit| h.wrapping_mul(31).wrapping_add(unit as i32))
}

/// Kotlin's seeded `Random` (XorWow), so the hero picks match.
struct KotlinRandom {
    x: i32,
    y: i32,
    z: i32,
    w: i32,
    v: i32,
    addend: i32,
}

impl KotlinRandom {
    fn new(seed: i32) -> Self {
        let high = seed >> 31;
        let mut random =
            Self { x: seed, y: high, z: 0, w: 0, v: !seed, addend: (seed << 10) ^ ((high as u32) >> 4) as i32 };
        for _ in 0..64 {
            random.next_int();
        }
        random
    }
    fn next_int(&mut self) -> i32 {
        let mut t = self.x;
        t ^= ((t as u32) >> 2) as i32;
        self.x = self.y;
        self.y = self.z;
        self.z = self.w;
        let v0 = self.v;
        self.w = v0;
        t = (t ^ (t << 1)) ^ v0 ^ (v0 << 4);
        self.v = t;
        self.addend = self.addend.wrapping_add(362437);
        t.wrapping_add(self.addend)
    }
    /// `nextInt(until)` for a positive bound.
    fn below(&mut self, until: i32) -> i32 {
        if until & until.wrapping_neg() == until {
            let bits = 31 - until.leading_zeros();
            let value = self.next_int();
            return if bits == 0 { 0 } else { ((value as u32) >> (32 - bits)) as i32 };
        }
        loop {
            let bits = ((self.next_int() as u32) >> 1) as i32;
            let value = bits % until;
            if bits.wrapping_sub(value).wrapping_add(until - 1) >= 0 {
                return value;
            }
        }
    }
    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.below(i as i32 + 1) as usize;
            items.swap(i, j);
        }
    }
}

/// Kotlin `internal object HomeHeroMetaRepository`.
pub struct HomeHeroMetaRepository {
    core: Arc<Core>,
    pub metas: StateFlow<BTreeMap<String, HomeHeroMeta>>,
}

const DETAILS_FETCH_CONCURRENCY: usize = 4;
const RATINGS_TIMEOUT: Duration = Duration::from_millis(5_000);

impl HomeHeroMetaRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, metas: StateFlow::new(BTreeMap::new()) }
    }
    pub fn clear(&self) {
        self.metas.set(BTreeMap::new());
    }
    pub async fn load(&self, items: &[MetaPreview], rating_settings: Option<&MdbListSettings>) {
        let keys: HashSet<String> = items.iter().map(MetaPreview::stable_key).collect();
        let mut kept = self.metas.value();
        kept.retain(|k, _| keys.contains(k));
        self.metas.set(kept);
        let permits = Semaphore::new(DETAILS_FETCH_CONCURRENCY);
        futures::future::join_all(items.iter().map(|item| self.load_item(item, rating_settings, &permits))).await;
    }
    async fn load_item(&self, item: &MetaPreview, rating_settings: Option<&MdbListSettings>, permits: &Semaphore) {
        let key = item.stable_key();
        let app = self.core.app();
        let (sender, receiver) = tokio::sync::oneshot::channel::<Option<MetaDetails>>();
        let details = async {
            let resolved = {
                let _permit = permits.acquire().await.ok();
                app.content.meta_details_repository.fetch(&item.r#type, &item.id, true).await
            };
            let _ = sender.send(resolved.clone());
            if let Some(details) = resolved {
                self.update(&key, |meta| meta.details = Some(details));
            }
        };
        let ratings = async {
            let ratings = match rating_settings {
                Some(settings) => fetch_ratings(&app, item, settings, receiver).await,
                None => Vec::new(),
            };
            self.update(&key, |meta| meta.ratings = ratings);
        };
        tokio::join!(details, ratings);
    }
    fn update(&self, key: &str, change: impl FnOnce(&mut HomeHeroMeta)) {
        let mut metas = self.metas.value();
        change(metas.entry(key.to_string()).or_default());
        self.metas.set(metas);
    }
}

async fn fetch_ratings(
    app: &Arc<App>,
    item: &MetaPreview,
    settings: &MdbListSettings,
    details: tokio::sync::oneshot::Receiver<Option<MetaDetails>>,
) -> Vec<MetaExternalRating> {
    let Ok(preview) = serde_json::from_value::<MetaDetails>(
        serde_json::json!({ "id": item.id, "type": item.r#type, "name": item.name }),
    ) else {
        return Vec::new();
    };
    let service = &app.metadata.mdb_list_metadata_service;
    let meta = if service.should_fetch_for_meta(&preview, &item.id, settings) {
        preview
    } else {
        match details.await {
            Ok(Some(details)) => details,
            _ => return Vec::new(),
        }
    };
    tokio::time::timeout(RATINGS_TIMEOUT, service.enrich_meta(meta, &item.id, settings))
        .await
        .map(|m| m.external_ratings)
        .unwrap_or_default()
}

/// Port of HomeCatalogLoadingTest (the single-shelf preview; the per-server ordering is in `load_sections`).
#[cfg(test)]
mod tests {
    use super::*;

    fn title(id: String) -> MetaPreview {
        serde_json::from_value(serde_json::json!({"id": id, "type": "movie", "name": "Title"})).unwrap()
    }

    #[tokio::test]
    async fn nothing_is_retried_without_internet() {
        use crate::core::network::status::{NetworkCondition, NetworkStatusUiState};
        let core = Core::for_tests(None);
        core.network_status.ui_state.set(NetworkStatusUiState { condition: NetworkCondition::NoInternet });
        let retry = HomeFetchRetry { core: Some(core), ..Default::default() };
        let attempts = std::cell::Cell::new(0);

        let result: anyhow::Result<()> = retry
            .retry_quick_failures("https://addon.test/manifest.json", || {
                attempts.set(attempts.get() + 1);
                let error = crate::home::catalog::FetchError { message: "offline".into(), status: None, network: true };
                std::future::ready(Err(anyhow::Error::from(error)))
            })
            .await;

        assert!(result.is_err());
        assert_eq!(attempts.get(), 1);
    }

    #[tokio::test]
    async fn preview_honors_the_page_limit_and_non_paginated_catalogs() {
        for (paginates, expected) in [(true, 4), (false, 1)] {
            let mut fetched = 0_i32;
            let result = load_home_catalog_preview(
                paginates,
                64,
                4,
                |_, _| {
                    fetched += 1;
                    let page = CatalogPage { items: vec![title(fetched.to_string())], raw_item_count: 1, next_skip: Some(fetched) };
                    std::future::ready(Ok(page))
                },
                |_| {},
            )
            .await
            .unwrap();
            assert_eq!(fetched, expected);
            assert_eq!(result.items.len(), expected as usize);
            assert_eq!(result.next_skip, Some(expected));
        }
    }

    #[tokio::test]
    async fn preview_caps_items_and_asks_only_for_the_remaining_room() {
        let mut capacities = Vec::new();
        let mut previews = 0;
        let result = load_home_catalog_preview(
            true,
            3,
            4,
            |skip, remaining| {
                capacities.push(remaining);
                let start = skip.unwrap_or(0);
                let items = vec![title(start.to_string()), title((start + 1).to_string())];
                std::future::ready(Ok(CatalogPage { items, raw_item_count: 2, next_skip: Some(start + 2) }))
            },
            |_| previews += 1,
        )
        .await
        .unwrap();
        assert_eq!(capacities, [3, 1]);
        assert_eq!(result.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["0", "1", "2"]);
        assert_eq!(result.next_skip, Some(4));
        assert_eq!(previews, 1);
    }
}

#[cfg(test)]
#[path = "home_repository_tests.rs"]
mod ported_tests;
