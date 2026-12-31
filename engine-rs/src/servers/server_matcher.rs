//! Port of ServerMatcher.kt. Kotlin's constructor lambdas (cachedMeta, fetchMeta, originalTitle, nowMs) default to the
//! metadata/content areas; the body reaches them through `core.app()`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use tokio::sync::watch;

use crate::content::MetaDetails;
use crate::core::time::now_millis;
use crate::core::{log, Core};
use crate::tracking::{parse_tracking_external_ids, TrackingExternalIds};

use super::server_models::*;
use super::server_provider::{
    supports, verified_title_matches, ServerCapability, ServerIndexEntry, ServerResult, ServerTitleQuery,
};

const INDEX_PAGE_SIZE: i32 = 500;
const INDEX_TTL_MS: i64 = 10 * 60_000;
const INDEX_WAIT_MS: u64 = 12_000;
const LOOKUP_TTL_MS: i64 = 10 * 60_000;
const LOOKUP_WAIT_MS: u64 = 6_000;
const LOOKUP_CACHE_SIZE: usize = 300;
const META_WAIT_MS: u64 = 3_000;
const TITLE_NAME_CACHE_SIZE: usize = 200;
const CONVERSION_TIMEOUT_MS: u64 = 5_000;
const MAX_AIR_DATE_DRIFT_DAYS: i64 = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct MatchRequest {
    pub kind: ServerMediaKind,
    pub parent_id: String,
    pub ids: TrackingExternalIds,
    pub season: Option<i32>,
    pub episode: Option<i32>,
    pub name: Option<String>,
    pub year: Option<i32>,
}

pub struct LibraryIndex {
    ids_by_item: HashMap<String, TrackingExternalIds>,
    items_by_key: HashMap<String, Vec<String>>,
}

impl LibraryIndex {
    pub fn new(entries: Vec<ServerIndexEntry>) -> Self {
        let mut ids_by_item = HashMap::new();
        let mut items_by_key: HashMap<String, Vec<String>> = HashMap::new();
        for entry in entries {
            for key in keys(&entry.ids) {
                let items = items_by_key.entry(key).or_default();
                if !items.contains(&entry.item_id) {
                    items.push(entry.item_id.clone());
                }
            }
            ids_by_item.insert(entry.item_id, entry.ids);
        }
        Self { ids_by_item, items_by_key }
    }

    pub fn lookup(&self, ids: &TrackingExternalIds) -> Vec<String> {
        let mut seen = HashSet::new();
        keys(ids)
            .iter()
            .flat_map(|key| self.items_by_key.get(key).cloned().unwrap_or_default())
            .filter(|item| seen.insert(item.clone()))
            .filter(|item| !self.ids_by_item.get(item).is_some_and(|mine| conflicts_with(mine, ids)))
            .collect()
    }
}

pub(crate) fn catalog_ids(ids: &TrackingExternalIds) -> Vec<String> {
    let numbered = |prefix: &str, value: Option<i64>| value.map(|v| format!("{prefix}:{v}"));
    [
        ids.imdb.clone(),
        numbered("tmdb", ids.tmdb),
        ids.tvdb.as_ref().map(|v| format!("tvdb:{v}")),
        numbered("kitsu", ids.kitsu),
        numbered("mal", ids.mal),
        numbered("anilist", ids.anilist),
        numbered("anidb", ids.anidb),
        numbered("trakt", ids.trakt),
        numbered("simkl", ids.simkl),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn keys(ids: &TrackingExternalIds) -> Vec<String> {
    catalog_ids(ids).into_iter().map(|id| id.to_lowercase()).collect()
}

fn namespace(id: &str) -> String {
    let lower = id.to_lowercase();
    match lower.split_once(':') {
        Some((prefix, _)) => prefix.to_string(),
        None => "imdb".to_string(),
    }
}

fn conflicts_with(mine: &TrackingExternalIds, other: &TrackingExternalIds) -> bool {
    let by_namespace: HashMap<String, String> =
        catalog_ids(mine).into_iter().map(|id| (namespace(&id), id)).collect();
    catalog_ids(other).iter().any(|id| {
        by_namespace.get(&namespace(id)).is_some_and(|existing| existing.to_lowercase() != id.to_lowercase())
    })
}

pub(crate) fn dates_compatible(catalog_date: Option<&str>, server_date: Option<&str>) -> bool {
    let Some(catalog) = catalog_date.and_then(epoch_day) else { return true };
    let Some(server) = server_date.and_then(epoch_day) else { return true };
    (catalog - server).abs() <= MAX_AIR_DATE_DRIFT_DAYS
}

fn epoch_day(value: &str) -> Option<i64> {
    let day: String = value.chars().take(10).collect();
    let date = chrono::NaiveDate::parse_from_str(&day, "%Y-%m-%d").ok()?;
    Some(date.signed_duration_since(chrono::NaiveDate::default()).num_days())
}

type Outcome<T> = Option<ServerResult<T>>;

struct IndexBuild {
    revision: i32,
    started_at_ms: i64,
    result: watch::Receiver<Outcome<Arc<LibraryIndex>>>,
}

#[derive(Clone, Debug, PartialEq)]
struct TitleName {
    name: String,
    year: Option<i32>,
}

#[derive(Clone, PartialEq)]
struct LookupKey {
    connection_id: String,
    kind: ServerMediaKind,
    query: ServerTitleQuery,
}

#[derive(Clone)]
struct TitleLookup {
    revision: i32,
    started_at_ms: i64,
    result: watch::Receiver<Outcome<Option<Vec<String>>>>,
}

fn failed<T>(receiver: &watch::Receiver<Outcome<T>>) -> bool {
    matches!(&*receiver.borrow(), Some(Err(_)))
        // The task was cancelled before it could answer.
        || (receiver.borrow().is_none() && receiver.has_changed().is_err())
}

async fn answer<T: Clone>(mut receiver: watch::Receiver<Outcome<T>>) -> ServerResult<T> {
    match receiver.wait_for(|v| v.is_some()).await {
        Ok(value) => value.clone().unwrap_or_else(|| Err(ServerException::new(ServerFailure::Failed, None))),
        Err(_) => Err(ServerException::new(ServerFailure::Failed, Some("Server lookup was cancelled".into()))),
    }
}

/// Insertion-ordered map with a size limit (Kotlin `linkedMapOf` + `putBounded`).
fn put_bounded<K: PartialEq, V>(list: &mut Vec<(K, V)>, key: K, value: V, limit: usize) {
    list.retain(|(k, _)| *k != key);
    list.push((key, value));
    if list.len() > limit {
        list.remove(0);
    }
}

fn remove_entry<K: PartialEq, V>(list: &mut Vec<(K, V)>, key: &K) -> Option<V> {
    let index = list.iter().position(|(k, _)| k == key)?;
    Some(list.remove(index).1)
}

#[derive(Default)]
struct State {
    indexes: HashMap<String, IndexBuild>,
    converted_imdb: HashMap<i64, String>,
    lookups: Vec<(LookupKey, TitleLookup)>,
    title_names: Vec<(String, TitleName)>,
    tasks: Vec<tokio::task::AbortHandle>,
}

/// What Kotlin passes to the matcher's constructor, for tests to replace.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct TestSeams {
    pub cached_meta: Option<Arc<dyn Fn() -> Option<MetaDetails> + Send + Sync>>,
    pub fetch_meta:
        Option<Arc<dyn Fn(String, String) -> futures::future::BoxFuture<'static, Option<MetaDetails>> + Send + Sync>>,
    pub original_title: Option<Arc<dyn Fn(i64, ServerMediaKind) -> Option<String> + Send + Sync>>,
    pub clock_offset_ms: i64,
}

/// Kotlin `ServerMatcher.shared` is this instance (`app.servers.server_matcher`).
pub struct ServerMatcher {
    core: Arc<Core>,
    state: Mutex<State>,
    #[cfg(test)]
    pub(crate) test_seams: Mutex<TestSeams>,
}

impl ServerMatcher {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            state: Mutex::new(State::default()),
            #[cfg(test)]
            test_seams: Default::default(),
        }
    }

    fn now(&self) -> i64 {
        let now = now_millis();
        #[cfg(test)]
        let now = now + self.test_seams.lock().clock_offset_ms;
        now
    }

    fn cached_original_title(&self, tmdb_id: i64, kind: ServerMediaKind) -> Option<String> {
        #[cfg(test)]
        {
            let seam = self.test_seams.lock().original_title.clone();
            if let Some(seam) = seam {
                return seam(tmdb_id, kind);
            }
        }
        self.core
            .app()
            .metadata
            .tmdb_metadata_service
            .cached_original_title(&tmdb_id.to_string(), kind.content_type())
    }

    async fn fetch_meta(&self, kind: &str, id: &str) -> Option<MetaDetails> {
        #[cfg(test)]
        {
            let seam = self.test_seams.lock().fetch_meta.clone();
            if let Some(seam) = seam {
                return seam(kind.to_string(), id.to_string()).await;
            }
        }
        self.core.app().content.meta_details_repository.fetch(kind, id, true).await
    }

    fn cached_meta(&self, kind: &str, id: &str) -> Option<MetaDetails> {
        #[cfg(test)]
        {
            let seam = self.test_seams.lock().cached_meta.clone();
            if let Some(seam) = seam {
                return seam();
            }
        }
        self.core.app().content.meta_details_repository.peek(kind, id)
    }

    fn revision(&self) -> i32 {
        self.core.app().servers.server_repository.ui_state.with(|s| s.revision)
    }

    pub fn request(&self, kind: &str, video_id: &str, season: Option<i32>, episode: Option<i32>) -> Option<MatchRequest> {
        if ServerItemRef::is_server_id(Some(video_id)) {
            return None;
        }
        let media_kind = ServerMediaKind::from_content_type(Some(kind))?;
        let parts: Vec<&str> = video_id.split(':').collect();
        let parent_size = if video_id.starts_with("tt") { 1 } else { 2 };
        let parent_id = parts.iter().take(parent_size).copied().collect::<Vec<_>>().join(":");
        let meta = self.cached_meta(kind, &parent_id);
        let meta_imdb = meta.as_ref().and_then(|m| m.imdb_id.clone()).filter(|id| id.starts_with("tt"));
        let ids = parse_tracking_external_ids(Some(&parent_id))
            .merge_missing(&TrackingExternalIds { imdb: meta_imdb, ..Default::default() });
        if catalog_ids(&ids).is_empty() {
            return None;
        }
        let name_key = format!("{}:{parent_id}", media_kind.content_type());
        let title = {
            let mut state = self.state.lock();
            let title = meta.as_ref().and_then(title_name).or_else(|| remove_entry(&mut state.title_names, &name_key));
            if let Some(title) = &title {
                put_bounded(&mut state.title_names, name_key, title.clone(), TITLE_NAME_CACHE_SIZE);
            }
            title
        };
        let request = MatchRequest {
            kind: media_kind,
            parent_id,
            ids,
            season: None,
            episode: None,
            name: title.as_ref().map(|t| t.name.clone()),
            year: title.and_then(|t| t.year),
        };
        if media_kind == ServerMediaKind::Movie {
            return Some(request);
        }
        let position: Vec<Option<i32>> = parts.iter().skip(parent_size).map(|p| p.parse().ok()).collect();
        let position = (position.len() == 2).then_some(position);
        let season = season.or_else(|| position.as_ref().and_then(|p| p[0]))?;
        let episode = episode.or_else(|| position.as_ref().and_then(|p| p[1]))?;
        Some(MatchRequest { season: Some(season), episode: Some(episode), ..request })
    }

    pub fn supports(&self, connection: &ServerConnection, kind: ServerMediaKind) -> bool {
        !connection.selected_libraries(kind).is_empty()
            && self
                .core
                .app()
                .servers
                .server_repository
                .provider(connection)
                .is_some_and(|p| supports(p.as_ref(), ServerCapability::ExternalIdLookup))
    }

    pub async fn match_items(
        &self,
        connection: &ServerConnection,
        request: &MatchRequest,
        force_refresh: bool,
    ) -> anyhow::Result<Vec<ServerItemRef>> {
        let item_ids = self.title_item_ids(connection, request, force_refresh).await?;
        let reference = |item_id: String| ServerItemRef { connection_id: connection.id.clone(), item_id };
        if request.kind == ServerMediaKind::Movie {
            return Ok(item_ids.into_iter().map(reference).collect());
        }
        let (Some(season), Some(episode)) = (request.season, request.episode) else { return Ok(Vec::new()) };
        let catalog_date = self.cached_meta(request.kind.content_type(), &request.parent_id).and_then(|meta| {
            meta.videos
                .iter()
                .find(|v| v.season == Some(season) && v.episode == Some(episode))
                .and_then(|v| v.released.clone())
        });
        let app = self.core.app();
        let mut result = Vec::new();
        for series_id in item_ids {
            let found = app
                .servers
                .server_repository
                .call(&connection.id, move |provider, session| {
                    let series_id = series_id.clone();
                    async move { provider.find_episode(&session, &series_id, season, episode).await }
                })
                .await?;
            if let Some(found) = found {
                if dates_compatible(catalog_date.as_deref(), found.premiere_date.as_deref()) {
                    result.push(reference(found.item_id));
                }
            }
        }
        Ok(result)
    }

    async fn title_item_ids(
        &self,
        connection: &ServerConnection,
        request: &MatchRequest,
        force_refresh: bool,
    ) -> ServerResult<Vec<String>> {
        let ids = self.with_converted_ids(request).await;
        let libraries = connection.selected_libraries(request.kind);
        let original = ids
            .tmdb
            .and_then(|id| self.cached_original_title(id, request.kind))
            .filter(|t| !t.trim().is_empty());
        let query = ServerTitleQuery {
            ids: ids.clone(),
            name: request.name.clone(),
            year: request.year,
            original_name: original,
        };
        if let Some(found) =
            self.lookup_item_ids(connection, request.kind, query.clone(), &libraries, force_refresh).await?
        {
            return Ok(found);
        }
        if request.name.is_none() {
            if let Some(title) = self.fetch_title_name(request).await {
                let named = ServerTitleQuery { name: Some(title.name), year: title.year, ..query };
                if let Some(found) =
                    self.lookup_item_ids(connection, request.kind, named, &libraries, force_refresh).await?
                {
                    return Ok(found);
                }
            }
        }
        let mut seen = HashSet::new();
        let mut result = Vec::new();
        for library in &libraries {
            let index = self.index(connection, library, force_refresh).await?;
            result.extend(index.lookup(&ids).into_iter().filter(|id| seen.insert(id.clone())));
        }
        Ok(result)
    }

    async fn lookup_item_ids(
        &self,
        connection: &ServerConnection,
        kind: ServerMediaKind,
        query: ServerTitleQuery,
        libraries: &[ServerLibrary],
        force_refresh: bool,
    ) -> ServerResult<Option<Vec<String>>> {
        let key = LookupKey { connection_id: connection.id.clone(), kind, query: query.clone() };
        let revision = self.revision();
        let now = self.now();
        let lookup = {
            let mut state = self.state.lock();
            let cached = remove_entry(&mut state.lookups, &key).filter(|l| {
                !force_refresh && !failed(&l.result) && l.revision == revision && now - l.started_at_ms < LOOKUP_TTL_MS
            });
            match cached {
                Some(lookup) => {
                    state.lookups.push((key, lookup.clone()));
                    lookup
                }
                None => {
                    let (sender, result) = watch::channel(None);
                    let lookup = TitleLookup { revision, started_at_ms: now, result };
                    put_bounded(&mut state.lookups, key, lookup.clone(), LOOKUP_CACHE_SIZE);
                    let core = self.core.clone();
                    let connection_id = connection.id.clone();
                    let libraries = libraries.to_vec();
                    let task = tokio::spawn(async move {
                        let found = find_title(&core, &connection_id, query, libraries).await;
                        let _ = sender.send(Some(found));
                    });
                    state.tasks.retain(|t| !t.is_finished());
                    state.tasks.push(task.abort_handle());
                    lookup
                }
            }
        };
        match tokio::time::timeout(Duration::from_millis(LOOKUP_WAIT_MS), answer(lookup.result)).await {
            Ok(found) => found,
            Err(_) => Err(ServerException::new(ServerFailure::Incomplete, None)),
        }
    }

    async fn fetch_title_name(&self, request: &MatchRequest) -> Option<TitleName> {
        let meta = tokio::time::timeout(
            Duration::from_millis(META_WAIT_MS),
            self.fetch_meta(request.kind.content_type(), &request.parent_id),
        )
        .await
        .ok()??;
        let title = title_name(&meta)?;
        put_bounded(
            &mut self.state.lock().title_names,
            format!("{}:{}", request.kind.content_type(), request.parent_id),
            title.clone(),
            TITLE_NAME_CACHE_SIZE,
        );
        Some(title)
    }

    pub fn clear(&self) {
        let mut state = self.state.lock();
        state.indexes.clear();
        state.lookups.clear();
        state.title_names.clear();
        state.converted_imdb.clear();
        for task in state.tasks.drain(..) {
            task.abort();
        }
    }

    async fn index(
        &self,
        connection: &ServerConnection,
        library: &ServerLibrary,
        force_refresh: bool,
    ) -> ServerResult<Arc<LibraryIndex>> {
        let build = self.build(connection, library, force_refresh);
        match tokio::time::timeout(Duration::from_millis(INDEX_WAIT_MS), answer(build)).await {
            Ok(index) => index,
            Err(_) => {
                log::line(
                    "ServerMatcher",
                    &format!("{} library was not indexed within {INDEX_WAIT_MS}ms", connection.provider_id),
                );
                Err(ServerException::new(ServerFailure::Incomplete, None))
            }
        }
    }

    fn build(
        &self,
        connection: &ServerConnection,
        library: &ServerLibrary,
        force_refresh: bool,
    ) -> watch::Receiver<Outcome<Arc<LibraryIndex>>> {
        let key = format!("{}:{}", connection.id, library.id);
        let revision = self.revision();
        let now = self.now();
        let mut state = self.state.lock();
        if let Some(existing) = state.indexes.get(&key) {
            if !force_refresh
                && !failed(&existing.result)
                && existing.revision == revision
                && now - existing.started_at_ms < INDEX_TTL_MS
            {
                return existing.result.clone();
            }
        }
        let (sender, result) = watch::channel(None);
        state.indexes.insert(key, IndexBuild { revision, started_at_ms: now, result: result.clone() });
        let core = self.core.clone();
        let connection_id = connection.id.clone();
        let provider_id = connection.provider_id.clone();
        let library = library.clone();
        let task = tokio::spawn(async move {
            match fetch_entries(&core, &connection_id, &library).await {
                Ok(entries) => {
                    log::line(
                        "ServerMatcher",
                        &format!(
                            "Indexed {} items in {provider_id} library in {}ms",
                            entries.len(),
                            now_millis() - now
                        ),
                    );
                    let _ = sender.send(Some(Ok(Arc::new(LibraryIndex::new(entries)))));
                }
                Err(error) => {
                    log::line(
                        "ServerMatcher",
                        &format!("Indexing {provider_id} library failed: {}", error.failure.name()),
                    );
                    let _ = sender.send(Some(Err(error)));
                }
            }
        });
        state.tasks.retain(|t| !t.is_finished());
        state.tasks.push(task.abort_handle());
        result
    }

    async fn with_converted_ids(&self, request: &MatchRequest) -> TrackingExternalIds {
        let ids = self.with_converted_imdb(request).await;
        if ids.tmdb.is_some() {
            return ids;
        }
        let Some(imdb) = ids.imdb.clone() else { return ids };
        let app = self.core.app();
        let tmdb = tokio::time::timeout(
            Duration::from_millis(CONVERSION_TIMEOUT_MS),
            app.metadata.tmdb_service.ensure_tmdb_id(&imdb, request.kind.content_type(), None),
        )
        .await
        .ok()
        .flatten()
        .and_then(|t| t.parse::<i64>().ok());
        match tmdb {
            Some(tmdb) => TrackingExternalIds { tmdb: Some(tmdb), ..ids },
            None => ids,
        }
    }

    async fn with_converted_imdb(&self, request: &MatchRequest) -> TrackingExternalIds {
        let ids = request.ids.clone();
        let Some(tmdb) = ids.tmdb else { return ids };
        if ids.imdb.is_some() {
            return ids;
        }
        let cached = self.state.lock().converted_imdb.get(&tmdb).cloned();
        if let Some(imdb) = cached {
            return TrackingExternalIds { imdb: Some(imdb), ..ids };
        }
        let app = self.core.app();
        let imdb = tokio::time::timeout(
            Duration::from_millis(CONVERSION_TIMEOUT_MS),
            app.metadata.tmdb_service.tmdb_to_imdb(tmdb as i32, request.kind.content_type()),
        )
        .await
        .ok()
        .flatten()
        .filter(|v| v.starts_with("tt"));
        match imdb {
            Some(imdb) => {
                self.state.lock().converted_imdb.insert(tmdb, imdb.clone());
                TrackingExternalIds { imdb: Some(imdb), ..ids }
            }
            None => ids,
        }
    }
}

fn title_name(meta: &MetaDetails) -> Option<TitleName> {
    if meta.name.trim().is_empty() {
        return None;
    }
    let year = meta.release_info.as_deref().and_then(|release| {
        regex::Regex::new(r"\b\d{4}\b").ok()?.find(release)?.as_str().parse().ok()
    });
    Some(TitleName { name: meta.name.clone(), year })
}

async fn find_title(
    core: &Arc<Core>,
    connection_id: &str,
    query: ServerTitleQuery,
    libraries: Vec<ServerLibrary>,
) -> ServerResult<Option<Vec<String>>> {
    let app = core.app();
    let found = futures::future::try_join_all(libraries.into_iter().map(|library| {
        let query = query.clone();
        let app = app.clone();
        async move {
            app.servers
                .server_repository
                .call(connection_id, move |provider, session| {
                    let library = library.clone();
                    let query = query.clone();
                    async move { provider.lookup_title(&session, &library, &query).await }
                })
                .await
        }
    }))
    .await?;
    if found.iter().any(Option::is_none) {
        return Ok(None);
    }
    let mut seen = HashSet::new();
    Ok(Some(
        found
            .into_iter()
            .flat_map(|entries| verified_title_matches(&entries.unwrap_or_default(), &query))
            .filter(|id| seen.insert(id.clone()))
            .collect(),
    ))
}

async fn fetch_entries(
    core: &Arc<Core>,
    connection_id: &str,
    library: &ServerLibrary,
) -> ServerResult<Vec<ServerIndexEntry>> {
    let app = core.app();
    let mut entries: Vec<ServerIndexEntry> = Vec::new();
    loop {
        let start = entries.len() as i32;
        let page = app
            .servers
            .server_repository
            .call(connection_id, move |provider, session| {
                let library = library.clone();
                async move { provider.external_id_index(&session, &library, start, INDEX_PAGE_SIZE).await }
            })
            .await?;
        let size = page.items.len() as i32;
        entries.extend(page.items);
        if size < INDEX_PAGE_SIZE || page.total_count.is_some_and(|total| entries.len() as i32 >= total) {
            return Ok(entries);
        }
    }
}
