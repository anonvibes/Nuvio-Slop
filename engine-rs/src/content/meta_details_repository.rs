//! MetaDetailsRepository.kt.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::{Mutex, MutexGuard};
use tokio::sync::watch;
use tokio::task::AbortHandle;

use crate::app::App;
use crate::core::{Core, StateFlow};
use crate::metadata::{MdbListSettings, ProgressCallback, TmdbEnrichmentStage, TmdbFailureTracker, TmdbSettings};
use crate::servers::{ServerItemDetails, ServerItemRef};
use crate::tracking::MoreLikeThisSourcePreference;

use super::addon_models::{build_addon_resource_url, AddonManifest, AddonsUiState};
use super::addon_platform::fetch_addon_response_text;
use super::meta_details_helpers::MetaDetailsParser;
use super::meta_details_models::{MetaDetails, MetaDetailsSection, MetaDetailsUiState, MoreLikeThisSource};

const FETCH_TIMEOUT: Duration = Duration::from_secs(5);
// The screen gives a request 30 s; this covers the whole reload, lookups included.
const RELOAD_BUDGET: Duration = Duration::from_secs(20);
// Separate budget for TMDB enrichment in fetch(); slower enrichment keeps the add-on metadata.
const FETCH_TMDB_ENRICH_TIMEOUT: Duration = Duration::from_secs(8);
const METADATA_PROVIDER_READY_TIMEOUT: Duration = Duration::from_secs(10);
const TMDB_ENRICH_TIMEOUT: Duration = Duration::from_secs(30);
const MDBLIST_ENRICH_TIMEOUT: Duration = Duration::from_secs(5);

const NO_ADDON_META: &str = "No addon provides meta for this content.";
const LOAD_FAILED_ALL_ADDONS: &str = "Could not load details from any addon.";

#[derive(Clone)]
struct CachedMetaEntry {
    base_meta: MetaDetails,
    meta_screen_meta: Option<MetaDetails>,
    fingerprint: Option<String>,
    /// Episode details or ratings are still missing, so the next visit asks for them again.
    incomplete: bool,
}

impl CachedMetaEntry {
    fn base(meta: MetaDetails) -> Self {
        Self { base_meta: meta, meta_screen_meta: None, fingerprint: None, incomplete: false }
    }
}

struct Enrichment {
    token: u64,
    abort: Option<AbortHandle>,
    /// Closes when the job ends, however it ends.
    done: watch::Receiver<()>,
}

#[derive(Default)]
struct State {
    active_request_key: Option<String>,
    active_load: Option<AbortHandle>,
    cache: HashMap<String, CachedMetaEntry>,
    enrichments: HashMap<String, Enrichment>,
    loading_sections: HashMap<String, BTreeSet<MetaDetailsSection>>,
    /// Titles whose page came from TMDB because no add-on had them.
    tmdb_built: HashSet<String>,
    next_token: u64,
}

impl State {
    fn enrichment_active(&self, key: &str) -> bool {
        self.enrichments.get(key).is_some_and(|job| job.abort.as_ref().map_or(true, |a| !a.is_finished()))
    }

    fn holds_token(&self, key: &str, token: u64) -> bool {
        self.enrichments.get(key).is_some_and(|job| job.token == token)
    }

    fn is_active(&self, key: &str) -> bool {
        self.active_request_key.as_deref() == Some(key)
    }

    fn sections(&self, key: &str) -> BTreeSet<MetaDetailsSection> {
        self.loading_sections.get(key).cloned().unwrap_or_default()
    }

    fn cancel_enrichment(&mut self, key: &str) {
        if let Some(abort) = self.enrichments.remove(key).and_then(|job| job.abort) {
            abort.abort();
        }
    }

    fn cancel_active_load(&mut self) {
        if let Some(abort) = self.active_load.take() {
            abort.abort();
        }
    }

    fn cancel_enrichments_except(&mut self, request_key: &str) {
        let others: Vec<String> = self.enrichments.keys().filter(|k| *k != request_key).cloned().collect();
        for key in others {
            self.cancel_enrichment(&key);
        }
        self.loading_sections.retain(|k, _| k == request_key);
    }
}

fn ui(meta: MetaDetails) -> MetaDetailsUiState {
    MetaDetailsUiState { meta: Some(meta), ..Default::default() }
}

fn ui_loading(meta: MetaDetails, loading_sections: BTreeSet<MetaDetailsSection>) -> MetaDetailsUiState {
    MetaDetailsUiState { meta: Some(meta), loading_sections, ..Default::default() }
}

fn ui_error(message: String) -> MetaDetailsUiState {
    MetaDetailsUiState { error_message: Some(message), ..Default::default() }
}

/// The finishing part of one enrichment job; runs also when the job is cancelled.
struct EnrichmentGuard {
    app: Arc<App>,
    key: String,
    token: u64,
    _done: watch::Sender<()>,
}

impl Drop for EnrichmentGuard {
    fn drop(&mut self) {
        let repository = &self.app.content.meta_details_repository;
        // A cancelled job was already removed by whoever cancelled it, so the token no longer matches.
        let mut state = repository.state.lock();
        if state.holds_token(&self.key, self.token) {
            state.loading_sections.remove(&self.key);
            state.enrichments.remove(&self.key);
            if state.is_active(&self.key) {
                repository.ui_state.update(|current| MetaDetailsUiState {
                    loading_sections: BTreeSet::new(),
                    ..current.clone()
                });
            }
        }
    }
}

pub struct MetaDetailsRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<MetaDetailsUiState>,
    state: Mutex<State>,
}

impl MetaDetailsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(MetaDetailsUiState::default()), state: Mutex::default() }
    }

    pub fn load(&self, type_: &str, id: &str) {
        let request_key = format!("{type_}:{id}");
        if let Some(reference) = ServerItemRef::parse(Some(id)) {
            self.load_server_meta(request_key, reference);
            return;
        }
        let current = self.ui_state.value();
        let mdb_list = self.core.app().metadata.mdb_list_settings_repository.snapshot();
        let fingerprint = self.fingerprint(&mdb_list);
        let same_title = |meta: &&MetaDetails| meta.id == id && meta.type_ == type_;

        let mut state = self.state.lock();
        if !state.is_active(&request_key) {
            state.cancel_active_load();
            state.cancel_enrichments_except(&request_key);
        }

        if let Some(entry) = state.cache.get(&request_key).cloned() {
            let fresh = entry
                .meta_screen_meta
                .as_ref()
                .filter(|_| entry.fingerprint.as_ref() == Some(&fingerprint));
            if let Some(cached) = fresh.filter(|_| !entry.incomplete || state.enrichment_active(&request_key)) {
                self.ui_state.set(ui(self.with_unreleased_filter(cached.clone())));
                state.active_request_key = Some(request_key);
                return;
            }
            let current_meta = current.meta.as_ref().filter(same_title);
            if state.enrichment_active(&request_key) {
                // Do not fall back to the addon-only snapshot while a richer result is already on screen.
                let meta = current_meta.unwrap_or(&entry.base_meta).clone();
                let sections = state.sections(&request_key);
                self.ui_state.set(ui_loading(self.with_unreleased_filter(meta), sections));
                state.active_request_key = Some(request_key);
                return;
            }
            let visible = current_meta.or(fresh).unwrap_or(&entry.base_meta).clone();
            state.active_request_key = Some(request_key.clone());
            self.start_background_enrichment(
                &mut state,
                &request_key,
                entry.base_meta.clone(),
                id,
                type_,
                mdb_list,
                fingerprint,
                true,
            );
            let sections = state.sections(&request_key);
            self.ui_state.set(ui_loading(self.with_unreleased_filter(visible), sections));
            return;
        }

        if current.meta.as_ref().filter(same_title).is_some() && !current.is_loading {
            state.active_request_key = Some(request_key);
            return;
        }
        if current.is_loading && state.is_active(&request_key) {
            return;
        }

        state.active_request_key = Some(request_key.clone());
        self.ui_state.set(MetaDetailsUiState { is_loading: true, ..Default::default() });

        let app = self.core.app();
        let (type_, id) = (type_.to_string(), id.to_string());
        let task = tokio::spawn(async move {
            app.content.meta_details_repository.run_load(request_key, type_, id, mdb_list, fingerprint).await;
        });
        state.active_load = Some(task.abort_handle());
    }

    async fn run_load(
        &self,
        request_key: String,
        type_: String,
        id: String,
        mdb_list: MdbListSettings,
        fingerprint: String,
    ) {
        let lookup_id = self.resolve_meta_lookup_id(&id, &type_).await;
        let manifests = self.find_ready_meta_manifests(&type_, &lookup_id).await;

        let result = resolve_meta_from_manifests(&type_, &manifests, |manifest| {
            let (type_, lookup_id) = (type_.clone(), lookup_id.clone());
            async move { self.try_fetch_meta(&manifest, &type_, &lookup_id).await }
        })
        .await;
        if let Some(meta) = result {
            self.state.lock().tmdb_built.remove(&request_key);
            self.publish_loaded_meta(&request_key, meta, &lookup_id, &type_, mdb_list, fingerprint);
            return;
        }
        if let Some(meta) = self.try_fetch_tmdb_fallback_meta(&type_, &id).await {
            self.state.lock().tmdb_built.insert(request_key.clone());
            self.publish_loaded_meta(&request_key, meta, &id, &type_, mdb_list, fingerprint);
            return;
        }

        let mut state = self.state.lock();
        if !state.is_active(&request_key) {
            return;
        }
        let message = if manifests.is_empty() { NO_ADDON_META } else { LOAD_FAILED_ALL_ADDONS };
        self.ui_state.set(ui_error(message.to_string()));
        state.active_request_key = None;
    }

    pub fn peek(&self, type_: &str, id: &str) -> Option<MetaDetails> {
        let current = self.ui_state.with(|s| s.meta.clone()).filter(|m| m.type_ == type_ && m.id == id);
        if current.is_some() {
            return current;
        }
        let fingerprint = self.fingerprint(&self.core.app().metadata.mdb_list_settings_repository.snapshot());
        let entry = self.state.lock().cache.get(&format!("{type_}:{id}")).cloned()?;
        let meta = match entry.meta_screen_meta {
            Some(meta) if entry.fingerprint.as_ref() == Some(&fingerprint) => meta,
            _ => entry.base_meta,
        };
        Some(self.with_unreleased_filter(meta))
    }

    /// Stands in for metadata the player fetched itself.
    #[cfg(test)]
    pub(crate) fn cache_for_test(&self, meta: MetaDetails) {
        let key = format!("{}:{}", meta.type_, meta.id);
        self.state.lock().cache.insert(key, CachedMetaEntry::base(meta));
    }

    pub fn clear(&self) {
        let mut state = self.state.lock();
        state.cancel_active_load();
        state.active_request_key = None;
        let keys: Vec<String> = state.enrichments.keys().cloned().collect();
        for key in keys {
            state.cancel_enrichment(&key);
        }
        state.loading_sections.clear();
        state.cache.clear();
        state.tmdb_built.clear();
        self.ui_state.set(MetaDetailsUiState::default());
    }

    async fn server_details(&self, reference: &ServerItemRef) -> Result<ServerItemDetails, anyhow::Error> {
        Ok(self.core.app().servers.server_catalog.details(reference).await?)
    }

    /// Forced reload of an open title: the same steps as `load`, with nothing taken from the caches. Returns
    /// what is held when the work is done, or after the reload budget while it carries on, and None when no
    /// source answered in that time. A server failure is None too (the Kotlin threw it).
    pub async fn reload(&self, type_: &str, id: &str) -> Option<MetaDetails> {
        let request_key = format!("{type_}:{id}");
        let app = self.core.app();
        if let Some(reference) = ServerItemRef::parse(Some(id)) {
            let details = self.server_details(&reference).await.ok()?;
            app.servers.server_user_state_projection.apply(&details);
            let mut state = self.state.lock();
            state.cache.insert(request_key.clone(), CachedMetaEntry::base(details.meta.clone()));
            if state.is_active(&request_key) {
                self.ui_state.set(ui(details.meta.clone()));
            }
            return Some(details.meta);
        }

        let started = Instant::now();
        let (meta, lookup_id, from_addon) = tokio::time::timeout(RELOAD_BUDGET, async {
            let lookup_id = self.resolve_meta_lookup_id(id, type_).await;
            let manifests = self.find_ready_meta_manifests(type_, &lookup_id).await;
            let addon_meta = resolve_meta_from_manifests(type_, &manifests, |manifest| {
                let lookup_id = lookup_id.clone();
                async move {
                    tokio::time::timeout(FETCH_TIMEOUT, self.try_fetch_meta(&manifest, type_, &lookup_id))
                        .await
                        .ok()
                        .flatten()
                }
            })
            .await;
            // An add-on that did not answer must not swap its page for TMDB's shorter version.
            let tmdb_page = manifests.is_empty() || self.state.lock().tmdb_built.contains(&request_key);
            let from_addon = addon_meta.is_some();
            let meta = match addon_meta {
                Some(meta) => Some(meta),
                None if tmdb_page => self.try_fetch_tmdb_fallback_meta(type_, id).await,
                None => None,
            };
            meta.map(|meta| (meta, lookup_id, from_addon))
        })
        .await
        .ok()
        .flatten()?;

        app.metadata.tmdb_metadata_service.clear_details_caches();
        app.metadata.mdb_list_metadata_service.clear_cache();
        let mdb_list = app.metadata.mdb_list_settings_repository.snapshot();
        let fingerprint = self.fingerprint(&mdb_list);
        let done = {
            let mut state = self.state.lock();
            if from_addon {
                state.tmdb_built.remove(&request_key);
            } else {
                state.tmdb_built.insert(request_key.clone());
            }
            state.cancel_enrichment(&request_key);
            state.cache.insert(request_key.clone(), CachedMetaEntry::base(meta.clone()));
            let fallback_id = if from_addon { lookup_id.as_str() } else { id };
            self.start_background_enrichment(
                &mut state,
                &request_key,
                meta,
                fallback_id,
                type_,
                mdb_list,
                fingerprint,
                false,
            );
            state.enrichments.get(&request_key).map(|job| job.done.clone())
        };
        if let Some(mut done) = done {
            let remaining = RELOAD_BUDGET.saturating_sub(started.elapsed());
            let _ = tokio::time::timeout(remaining, done.changed()).await;
        }
        self.peek(type_, id)
    }

    /// Kotlin default `cache_result = true`.
    pub async fn fetch(&self, type_: &str, id: &str, cache_result: bool) -> Option<MetaDetails> {
        let request_key = format!("{type_}:{id}");
        if let Some(entry) = self.state.lock().cache.get(&request_key) {
            return Some(entry.base_meta.clone());
        }
        let remember = |meta: &MetaDetails| {
            if cache_result {
                self.state.lock().cache.insert(request_key.clone(), CachedMetaEntry::base(meta.clone()));
            }
        };
        if let Some(reference) = ServerItemRef::parse(Some(id)) {
            let meta = self.server_details(&reference).await.ok()?.meta;
            remember(&meta);
            return Some(meta);
        }

        let lookup_id = self.resolve_meta_lookup_id(id, type_).await;
        let manifests = self.find_ready_meta_manifests(type_, &lookup_id).await;

        // The add-on request alone is bounded by FETCH_TIMEOUT: TMDB enrichment of long series can outlast it
        // and must then fall back to the add-on's metadata instead of discarding it.
        let base = resolve_meta_from_manifests(type_, &manifests, |manifest| {
            let lookup_id = lookup_id.clone();
            async move {
                tokio::time::timeout(FETCH_TIMEOUT, self.try_fetch_meta(&manifest, type_, &lookup_id))
                    .await
                    .ok()
                    .flatten()
            }
        })
        .await;
        let result = match base {
            Some(meta) => {
                let app = self.core.app();
                let settings = app.metadata.tmdb_settings_repository.snapshot();
                let work = app.metadata.tmdb_metadata_service.enrich_meta(meta.clone(), &lookup_id, &settings, true, None);
                Some(tokio::time::timeout(FETCH_TMDB_ENRICH_TIMEOUT, work).await.unwrap_or(meta))
            }
            None => {
                let meta = self.try_fetch_tmdb_fallback_meta(type_, id).await;
                if meta.is_some() {
                    self.state.lock().tmdb_built.insert(request_key.clone());
                }
                meta
            }
        };
        if let Some(meta) = &result {
            remember(meta);
        }
        result
    }

    fn load_server_meta(&self, request_key: String, reference: ServerItemRef) {
        let loading = self.ui_state.with(|s| s.is_loading);
        let mut state = self.state.lock();
        if loading && state.is_active(&request_key) {
            return;
        }
        state.cancel_active_load();
        state.cancel_enrichments_except(&request_key);
        state.active_request_key = Some(request_key.clone());
        self.ui_state.set(MetaDetailsUiState {
            is_loading: true,
            meta: state.cache.get(&request_key).map(|e| e.base_meta.clone()),
            ..Default::default()
        });
        let app = self.core.app();
        tokio::spawn(async move {
            let repository = &app.content.meta_details_repository;
            let result = repository.server_details(&reference).await;
            if !repository.state.lock().is_active(&request_key) {
                return;
            }
            match result {
                Ok(details) => {
                    app.servers.server_user_state_projection.apply(&details);
                    let mut state = repository.state.lock();
                    state.cache.insert(request_key, CachedMetaEntry::base(details.meta.clone()));
                    repository.ui_state.set(ui(details.meta));
                }
                Err(error) => {
                    let failure = crate::servers::server_failure(&error);
                    crate::core::log::line("MetaDetailsRepo", "Server details failed");
                    let mut state = repository.state.lock();
                    let cached = state.cache.get(&request_key).map(|e| e.base_meta.clone());
                    let message =
                        cached.is_none().then(|| crate::servers::server_messages::message(failure).to_string());
                    if cached.is_none() {
                        state.active_request_key = None;
                    }
                    repository.ui_state.set(MetaDetailsUiState {
                        meta: cached,
                        error_message: message,
                        ..Default::default()
                    });
                }
            }
        });
    }

    /// Artwork for a poster card: the first add-on's meta as is, without TMDB or MDBList enrichment. Results are
    /// not cached, so the details page still loads its enriched meta.
    pub async fn fetch_card_artwork(&self, type_: &str, id: &str) -> Option<MetaDetails> {
        if let Some(entry) = self.state.lock().cache.get(&format!("{type_}:{id}")) {
            return Some(entry.base_meta.clone());
        }
        if let Some(reference) = ServerItemRef::parse(Some(id)) {
            return self.server_details(&reference).await.ok().map(|d| d.meta);
        }
        let lookup_id = self.resolve_meta_lookup_id(id, type_).await;
        for manifest in self.find_ready_meta_manifests(type_, &lookup_id).await {
            let work = self.try_fetch_meta(&manifest, type_, &lookup_id);
            if let Ok(Some(meta)) = tokio::time::timeout(FETCH_TIMEOUT, work).await {
                return Some(meta);
            }
        }
        self.try_fetch_tmdb_fallback_meta(type_, id).await
    }

    async fn try_fetch_meta(&self, manifest: &AddonManifest, type_: &str, id: &str) -> Option<MetaDetails> {
        let url = build_addon_resource_url(&manifest.transport_url, "meta", type_, id, None);
        self.core.app().metadata.tmdb_settings_repository.ensure_loaded();
        let parsed = fetch_addon_response_text(&self.core, &url, false)
            .await
            .and_then(|payload| MetaDetailsParser::parse(&payload));
        match parsed {
            Ok(meta) => Some(meta),
            Err(_) => {
                crate::core::log::line("MetaDetailsRepo", "Failed to fetch/parse meta from an addon");
                None
            }
        }
    }

    async fn find_ready_meta_manifests(&self, type_: &str, id: &str) -> Vec<AddonManifest> {
        let app = self.core.app();
        let addons = &app.content.addon_repository;
        addons.initialize();

        let enabled_manifests = |state: &AddonsUiState| -> Vec<AddonManifest> {
            state
                .addons
                .iter()
                .filter(|a| a.enabled)
                .filter_map(|a| a.manifest.clone())
                .filter(|m| m.supports_resource("meta", type_, id))
                .collect()
        };
        let pending = |state: &AddonsUiState| {
            state.addons.iter().any(|a| a.enabled && a.manifest.is_none() && a.is_refreshing)
        };

        let found = addons.ui_state.with(&enabled_manifests);
        if !found.is_empty() {
            return found;
        }
        if !addons.ui_state.with(&pending) {
            return Vec::new();
        }
        let mut updates = addons.ui_state.subscribe();
        let _ = tokio::time::timeout(METADATA_PROVIDER_READY_TIMEOUT, async {
            loop {
                let ready = {
                    let state = updates.borrow_and_update();
                    !enabled_manifests(&state).is_empty() || !pending(&state)
                };
                if ready || updates.changed().await.is_err() {
                    break;
                }
            }
        })
        .await;
        addons.ui_state.with(&enabled_manifests)
    }

    async fn resolve_meta_lookup_id(&self, item_id: &str, item_type: &str) -> String {
        let Some(tmdb_id) = crate::tracking::parse_tracking_external_ids(Some(item_id)).tmdb else {
            return item_id.to_string();
        };
        let app = self.core.app();
        let work = app.metadata.tmdb_service.tmdb_to_imdb(tmdb_id as i32, item_type);
        tokio::time::timeout(FETCH_TIMEOUT, work)
            .await
            .ok()
            .flatten()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| item_id.to_string())
    }

    async fn try_fetch_tmdb_fallback_meta(&self, type_: &str, id: &str) -> Option<MetaDetails> {
        let app = self.core.app();
        let settings = app.metadata.tmdb_settings_repository.snapshot();
        let work = app.metadata.tmdb_metadata_service.fetch_standalone_meta(type_, id, &settings);
        tokio::time::timeout(TMDB_ENRICH_TIMEOUT, work).await.ok().flatten()
    }

    fn publish_loaded_meta(
        &self,
        request_key: &str,
        meta: MetaDetails,
        fallback_item_id: &str,
        fallback_item_type: &str,
        mdb_list: MdbListSettings,
        fingerprint: String,
    ) {
        let mut state = self.state.lock();
        if !state.is_active(request_key) {
            return;
        }
        state.cache.insert(request_key.to_string(), CachedMetaEntry::base(meta.clone()));
        self.start_background_enrichment(
            &mut state,
            request_key,
            meta.clone(),
            fallback_item_id,
            fallback_item_type,
            mdb_list,
            fingerprint,
            true,
        );
        let sections = state.sections(request_key);
        self.ui_state.set(ui_loading(self.with_unreleased_filter(meta), sections));
    }

    /// `publish_partial` is false for a reload: only the finished details replace what is on screen.
    #[allow(clippy::too_many_arguments)]
    fn start_background_enrichment(
        &self,
        state: &mut MutexGuard<'_, State>,
        request_key: &str,
        meta: MetaDetails,
        fallback_item_id: &str,
        fallback_item_type: &str,
        mdb_list: MdbListSettings,
        fingerprint: String,
        publish_partial: bool,
    ) {
        if state.enrichment_active(request_key) {
            return;
        }
        let app = self.core.app();
        let tmdb_settings = app.metadata.tmdb_settings_repository.snapshot();
        let has_access = app.metadata.tmdb_settings_repository.has_effective_access();
        state
            .loading_sections
            .insert(request_key.to_string(), pending_tmdb_sections(&meta, &tmdb_settings, has_access));
        state.next_token += 1;
        let token = state.next_token;
        let (done_sender, done) = watch::channel(());
        state.enrichments.insert(request_key.to_string(), Enrichment { token, abort: None, done });

        let key = request_key.to_string();
        let fallback_item_id = fallback_item_id.to_string();
        let fallback_item_type = fallback_item_type.to_string();
        let task = tokio::spawn(async move {
            let _guard = EnrichmentGuard { app: app.clone(), key: key.clone(), token, _done: done_sender };
            app.content
                .meta_details_repository
                .run_enrichment(Job {
                    app: app.clone(),
                    key,
                    token,
                    meta,
                    fallback_item_id,
                    fallback_item_type,
                    mdb_list,
                    tmdb_settings,
                    fingerprint,
                    publish_partial,
                })
                .await;
        });
        if let Some(job) = state.enrichments.get_mut(request_key) {
            job.abort = Some(task.abort_handle());
        }
    }

    async fn run_enrichment(&self, job: Job) {
        let Job {
            app,
            key,
            token,
            meta,
            fallback_item_id,
            fallback_item_type,
            mdb_list,
            tmdb_settings,
            fingerprint,
            publish_partial,
        } = job;
        let latest = Arc::new(Mutex::new(meta.clone()));
        let tracker = TmdbFailureTracker::new();

        let on_progress: ProgressCallback = {
            let (app, key, latest) = (app.clone(), key.clone(), latest.clone());
            Box::new(move |partial: MetaDetails, pending: HashSet<TmdbEnrichmentStage>| {
                let repository = &app.content.meta_details_repository;
                let mut state = repository.state.lock();
                if state.holds_token(&key, token) {
                    *latest.lock() = partial.clone();
                    let remaining: BTreeSet<MetaDetailsSection> = [
                        (TmdbEnrichmentStage::Trailers, MetaDetailsSection::Trailers),
                        (TmdbEnrichmentStage::MoreLikeThis, MetaDetailsSection::MoreLikeThis),
                        (TmdbEnrichmentStage::Collection, MetaDetailsSection::Collection),
                    ]
                    .into_iter()
                    .filter(|(stage, _)| pending.contains(stage))
                    .map(|(_, section)| section)
                    .collect();
                    state.loading_sections.insert(key.clone(), remaining.clone());
                    if publish_partial && state.is_active(&key) {
                        repository.ui_state.set(ui_loading(repository.with_unreleased_filter(partial), remaining));
                    }
                }
                drop(state);
                Box::pin(async {})
            })
        };

        let work = app.metadata.tmdb_metadata_service.enrich_meta(
            meta.clone(),
            &fallback_item_id,
            &tmdb_settings,
            false,
            Some(on_progress),
        );
        let attempt = tracker.clone().scope(tokio::time::timeout(TMDB_ENRICH_TIMEOUT, work)).await.ok();
        let tmdb_succeeded = attempt.is_some();
        let tmdb_meta = attempt.unwrap_or_else(|| latest.lock().clone());
        let fingerprint = tmdb_succeeded.then_some(fingerprint);
        {
            let mut state = self.state.lock();
            if !state.holds_token(&key, token) {
                return;
            }
            state.loading_sections.remove(&key);
            state.cache.insert(key.clone(), CachedMetaEntry::base(meta.clone()));
            if publish_partial && state.is_active(&key) {
                self.ui_state.set(ui(self.with_unreleased_filter(tmdb_meta.clone())));
            }
        }

        let enriched = if self.should_enrich_for_meta_screen(&tmdb_meta, &fallback_item_id, &mdb_list) {
            self.enrich_for_meta_screen(tmdb_meta, &fallback_item_id, &fallback_item_type, &mdb_list).await
        } else {
            tmdb_meta
        };
        {
            let mut state = self.state.lock();
            if !state.holds_token(&key, token) {
                return;
            }
            state.cache.insert(
                key.clone(),
                CachedMetaEntry {
                    base_meta: meta.clone(),
                    meta_screen_meta: Some(enriched.clone()),
                    fingerprint: fingerprint.clone(),
                    incomplete: true,
                },
            );
            if publish_partial && state.is_active(&key) {
                self.ui_state.set(ui(self.with_unreleased_filter(enriched.clone())));
            }
        }

        // Episode metadata can require one request per season. Run it only after the core details and related
        // titles are visible.
        let work =
            app.metadata.tmdb_metadata_service.enrich_episodes(enriched.clone(), &fallback_item_id, &tmdb_settings);
        let episodes = tracker.clone().scope(tokio::time::timeout(TMDB_ENRICH_TIMEOUT, work)).await.ok();
        let episodes_succeeded = episodes.is_some();
        let episode_meta = episodes.unwrap_or_else(|| enriched.clone());
        let ratings_missing = episode_meta.external_ratings.is_empty()
            && app.metadata.mdb_list_metadata_service.should_fetch_for_meta(&episode_meta, &fallback_item_id, &mdb_list);

        let mut state = self.state.lock();
        if !state.holds_token(&key, token) {
            return;
        }
        state.cache.insert(
            key.clone(),
            CachedMetaEntry {
                base_meta: meta,
                meta_screen_meta: Some(episode_meta.clone()),
                fingerprint,
                incomplete: !episodes_succeeded || tracker.failed() || ratings_missing,
            },
        );
        if (!publish_partial || episode_meta != enriched) && state.is_active(&key) {
            self.ui_state.set(ui(self.with_unreleased_filter(episode_meta)));
        }
    }

    async fn enrich_for_meta_screen(
        &self,
        meta: MetaDetails,
        fallback_item_id: &str,
        fallback_item_type: &str,
        settings: &MdbListSettings,
    ) -> MetaDetails {
        let app = self.core.app();
        let work = app.metadata.mdb_list_metadata_service.enrich_meta(meta.clone(), fallback_item_id, settings);
        let enriched = tokio::time::timeout(MDBLIST_ENRICH_TIMEOUT, work).await.unwrap_or(meta);
        self.apply_more_like_this_source(enriched, fallback_item_id, fallback_item_type).await
    }

    async fn apply_more_like_this_source(
        &self,
        mut meta: MetaDetails,
        fallback_item_id: &str,
        fallback_item_type: &str,
    ) -> MetaDetails {
        let app = self.core.app();
        app.tracking.tracking_settings_repository.ensure_loaded();
        app.metadata.tmdb_settings_repository.ensure_loaded();
        let source = app.tracking.tracking_settings_repository.ui_state.with(|s| s.more_like_this_source);

        // Simkl source
        if self.should_use_simkl_more_like_this(source)
            && (normalize_more_like_this_type(&meta.type_).is_some()
                || normalize_more_like_this_type(fallback_item_type).is_some())
        {
            let items = app
                .tracking
                .simkl_related_repository
                .get_related(&meta, Some(fallback_item_id), Some(fallback_item_type))
                .await;
            meta.more_like_this_source = (!items.is_empty()).then_some(MoreLikeThisSource::Simkl);
            meta.more_like_this = items;
            return meta;
        }

        let tmdb = app.metadata.tmdb_settings_repository.snapshot();
        if !tmdb.enabled || !tmdb.use_more_like_this {
            meta.more_like_this = Vec::new();
            meta.more_like_this_source = None;
            return meta;
        }
        meta.more_like_this_source = (!meta.more_like_this.is_empty()).then_some(MoreLikeThisSource::Tmdb);
        meta
    }

    fn should_enrich_for_meta_screen(
        &self,
        meta: &MetaDetails,
        fallback_item_id: &str,
        settings: &MdbListSettings,
    ) -> bool {
        let app = self.core.app();
        if app.metadata.mdb_list_metadata_service.should_fetch_for_meta(meta, fallback_item_id, settings) {
            return true;
        }
        app.tracking.tracking_settings_repository.ensure_loaded();
        app.metadata.tmdb_settings_repository.ensure_loaded();
        let source = app.tracking.tracking_settings_repository.ui_state.with(|s| s.more_like_this_source);
        let tmdb = app.metadata.tmdb_settings_repository.snapshot();
        self.should_use_simkl_more_like_this(source)
            || !tmdb.enabled
            || !tmdb.use_more_like_this
            || (meta.more_like_this_source.is_none() && !meta.more_like_this.is_empty())
    }

    fn fingerprint(&self, settings: &MdbListSettings) -> String {
        let app = self.core.app();
        app.tracking.tracking_settings_repository.ensure_loaded();
        app.metadata.tmdb_settings_repository.ensure_loaded();
        let providers = settings.enabled_providers_in_priority_order().join(",");
        let source = app.tracking.tracking_settings_repository.ui_state.with(|s| s.more_like_this_source);
        let t = app.metadata.tmdb_settings_repository.snapshot();
        // Held in memory only; never logged.
        format!(
            "{}:{}:{providers}|mdblist_account={:?}|more_like={}|tmdb={}:{}:{}|tmdb_modules={}:{}:{}:{}:{}:{}:{}:{}:{}:{}",
            settings.enabled,
            settings.api_key.trim(),
            settings.account_scope.as_ref().filter(|_| !settings.has_api_key()),
            source.name(),
            t.enabled,
            t.use_more_like_this,
            t.language,
            t.use_trailers,
            t.use_artwork,
            t.use_basic_info,
            t.use_details,
            t.use_credits,
            t.use_productions,
            t.use_networks,
            t.use_episodes,
            t.use_season_posters,
            t.use_collections,
        )
    }

    fn should_use_simkl_more_like_this(&self, source: MoreLikeThisSourcePreference) -> bool {
        if source != MoreLikeThisSourcePreference::Simkl {
            return false;
        }
        let auth = &self.core.app().tracking.simkl_auth_repository;
        auth.ensure_loaded();
        auth.is_authenticated.value()
    }

    fn with_unreleased_filter(&self, mut meta: MetaDetails) -> MetaDetails {
        let app = self.core.app();
        app.home.custom_poster_url_repository.ensure_loaded();
        let pattern =
            app.home.custom_poster_url_repository.pattern_for_screen(crate::home::CustomPosterScreen::Details);
        if !pattern.trim().is_empty() {
            meta.more_like_this = crate::home::with_custom_poster_urls(&meta.more_like_this, &pattern);
            meta.collection_items = crate::home::with_custom_poster_urls(&meta.collection_items, &pattern);
        }
        if !app.home.home_catalog_settings_repository.snapshot().hide_unreleased_content {
            return meta;
        }
        let today = crate::watch::CurrentDateProvider::today_iso_date();
        let now = crate::watch::release_date::now_epoch_ms();
        meta.more_like_this = crate::home::filter_released_items(&meta.more_like_this, &today, now);
        if meta.more_like_this.is_empty() {
            meta.more_like_this_source = None;
        }
        meta.collection_items = crate::home::filter_released_items(&meta.collection_items, &today, now);
        meta
    }

    pub fn find_embedded_streams(&self, video_id: &str) -> Vec<crate::streams::StreamItem> {
        let Some(meta) = self.ui_state.with(|s| s.meta.clone()) else { return Vec::new() };
        let with_streams: Vec<_> = meta.videos.iter().filter(|v| !v.streams.is_empty()).collect();
        if with_streams.is_empty() {
            return Vec::new();
        }
        if let Some(found) = with_streams.iter().find(|v| v.id == video_id) {
            return found.streams.clone();
        }
        let parts: Vec<&str> = video_id.split(':').collect();
        if parts.len() >= 3 {
            let season = parts[parts.len() - 2].parse::<i32>();
            let episode = parts[parts.len() - 1].parse::<i32>();
            if let (Ok(season), Ok(episode)) = (season, episode) {
                if let Some(found) =
                    with_streams.iter().find(|v| v.season == Some(season) && v.episode == Some(episode))
                {
                    return found.streams.clone();
                }
            }
        }
        let prefix = format!("{video_id}:");
        if let Some(found) = with_streams.iter().find(|v| v.id.starts_with(&prefix)) {
            return found.streams.clone();
        }
        if video_id == meta.id {
            with_streams.iter().flat_map(|v| v.streams.clone()).collect()
        } else {
            Vec::new()
        }
    }
}

struct Job {
    app: Arc<App>,
    key: String,
    token: u64,
    meta: MetaDetails,
    fallback_item_id: String,
    fallback_item_type: String,
    mdb_list: MdbListSettings,
    tmdb_settings: TmdbSettings,
    fingerprint: String,
    publish_partial: bool,
}

fn normalize_more_like_this_type(value: &str) -> Option<&'static str> {
    match value.trim().to_lowercase().as_str() {
        "movie" | "film" => Some("movie"),
        "series" | "show" | "tv" | "tvshow" => Some("series"),
        _ => None,
    }
}

/// Asks the add-ons in order; for a series, one without episodes is merged with the first that has them.
pub async fn resolve_meta_from_manifests<T, F, Fut>(
    requested_type: &str,
    manifests: &[T],
    mut fetch_meta: F,
) -> Option<MetaDetails>
where
    T: Clone,
    F: FnMut(T) -> Fut,
    Fut: Future<Output = Option<MetaDetails>>,
{
    let is_series = normalize_more_like_this_type(requested_type) == Some("series");
    let mut preferred: Option<MetaDetails> = None;
    for manifest in manifests {
        let Some(meta) = fetch_meta(manifest.clone()).await else { continue };
        if !is_series {
            return Some(meta);
        }
        let mut series = meta.clone();
        series.type_ = "series".to_string();
        if series.grouped_episodes_for_display().is_empty() {
            preferred.get_or_insert(meta);
            continue;
        }
        let Some(mut first) = preferred else { return Some(series) };
        let or = |a: Option<String>, b: Option<String>| a.filter(|v| !v.trim().is_empty()).or(b);
        first.type_ = "series".to_string();
        if first.name.trim().is_empty() {
            first.name = series.name;
        }
        first.poster = or(first.poster, series.poster);
        first.background = or(first.background, series.background);
        first.logo = or(first.logo, series.logo);
        first.description = or(first.description, series.description);
        first.imdb_id = or(first.imdb_id, series.imdb_id);
        first.default_video_id = or(first.default_video_id, series.default_video_id);
        first.videos = series.videos;
        let mut posters = series.season_posters;
        posters.extend(std::mem::take(&mut first.season_posters));
        first.season_posters = posters;
        first.has_scheduled_videos |= series.has_scheduled_videos;
        return Some(first);
    }
    preferred
}

/// Sections that will be filled by the running TMDB enrichment: only enabled modules and still-empty sections.
pub fn pending_tmdb_sections(
    meta: &MetaDetails,
    settings: &TmdbSettings,
    has_access: bool,
) -> BTreeSet<MetaDetailsSection> {
    let mut sections = BTreeSet::new();
    if !settings.enabled || !has_access {
        return sections;
    }
    let blank = |v: &Option<String>| v.as_deref().map_or(true, |v| v.trim().is_empty());
    if settings.use_details
        && [&meta.status, &meta.runtime, &meta.age_rating, &meta.country, &meta.language].into_iter().any(blank)
    {
        sections.insert(MetaDetailsSection::Details);
    }
    if (settings.use_productions || settings.use_networks)
        && meta.production_companies.is_empty()
        && meta.networks.is_empty()
    {
        sections.insert(MetaDetailsSection::Production);
    }
    if settings.use_credits && meta.cast.is_empty() {
        sections.insert(MetaDetailsSection::Cast);
    }
    if settings.use_trailers && meta.trailers.is_empty() {
        sections.insert(MetaDetailsSection::Trailers);
    }
    if settings.use_more_like_this && meta.more_like_this.is_empty() {
        sections.insert(MetaDetailsSection::MoreLikeThis);
    }
    sections
}

/// MetaDetailsRepositoryTest.kt
#[cfg(test)]
mod manifest_resolution_tests {
    use super::*;
    use serde_json::{json, Value};

    fn meta(value: Value) -> MetaDetails {
        serde_json::from_value(value).expect("meta")
    }
    fn preferred() -> Value {
        json!({"id": "id", "type": "series", "name": "Localized", "poster": "poster", "description": "Localized description"})
    }
    fn with(mut base: Value, extra: Value) -> Value {
        for (key, value) in extra.as_object().expect("object") {
            base[key.as_str()] = value.clone();
        }
        base
    }
    fn episode() -> Value {
        json!({"id": "episode", "title": "Pilot", "season": 1, "episode": 1})
    }
    fn source() -> MetaDetails {
        meta(with(preferred(), json!({"name": "Original", "poster": "other", "description": "Original description",
            "background": "background", "seasonPosters": {"1": "season poster"}, "videos": [episode()]})))
    }
    async fn resolve(requested: &str, answers: Vec<Option<MetaDetails>>) -> Option<MetaDetails> {
        let indexes: Vec<usize> = (0..answers.len()).collect();
        resolve_meta_from_manifests(requested, &indexes, |i| {
            let answer = answers[i].clone();
            async move { answer }
        })
        .await
    }

    #[tokio::test]
    async fn missing_episodes_are_filled_and_the_preferred_metadata_kept() {
        for videos in [json!([]), json!([{"id": "extra", "title": "Extra"}])] {
            let first = meta(with(preferred(), json!({ "videos": videos })));
            let result = resolve("series", vec![None, Some(first), Some(source())]).await.expect("meta");
            let grouped = result.grouped_episodes_for_display();
            assert_eq!(grouped.keys().copied().collect::<Vec<_>>(), [1]);
            assert_eq!(grouped[&1], source().videos);
            let mut expected = meta(preferred());
            expected.videos = source().videos;
            expected.season_posters = source().season_posters;
            expected.background = source().background;
            assert_eq!(result, expected);
        }
    }

    #[tokio::test]
    async fn the_first_usable_response_stops_the_search() {
        for first in [source(), meta(with(preferred(), json!({"type": "movie"})))] {
            let calls = std::sync::atomic::AtomicUsize::new(0);
            let result = resolve_meta_from_manifests(&first.type_, &[1, 2], |manifest: i32| {
                assert_eq!(manifest, 1);
                calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let answer = first.clone();
                async move { Some(answer) }
            })
            .await;
            assert_eq!(result.as_ref(), Some(&first));
            assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        }
    }

    #[tokio::test]
    async fn the_first_response_is_returned_when_no_episodes_exist() {
        let other = meta(with(preferred(), json!({"name": "Other"})));
        let result = resolve("series", vec![Some(meta(preferred())), Some(other)]).await;
        assert_eq!(result, Some(meta(preferred())));
        assert_eq!(resolve("series", vec![None, None]).await, None);
    }
}

/// MetaDetailsPosterNavigationTest.kt
#[cfg(test)]
mod poster_navigation_tests {
    use super::*;
    use crate::testing::{test_app, FakeServer, Recorded};
    use serde_json::{json, Value};

    const CUSTOM_POSTER: &str = "https://posters.example/tt1000002.jpg";
    const ORIGINAL_POSTER: &str = "https://original.example/tt1000002.jpg";

    fn parent() -> MetaDetails {
        let mut meta: MetaDetails =
            serde_json::from_value(json!({"id": "tt1000001", "type": "movie", "name": "Parent title"})).expect("meta");
        meta.more_like_this = vec![serde_json::from_value(
            json!({"id": "tt1000002", "type": "movie", "name": "Recommended title", "poster": ORIGINAL_POSTER}),
        )
        .expect("preview")];
        meta.more_like_this_source = Some(MoreLikeThisSource::Tmdb);
        meta
    }

    fn child() -> MetaDetails {
        serde_json::from_value(json!({"id": "tt1000002", "type": "movie", "name": "Recommended title"})).expect("meta")
    }

    async fn setup() -> (Arc<App>, FakeServer) {
        let server = FakeServer::start(|_: &Recorded| (404, Value::Null)).await;
        let app = test_app(None);
        // Enrichment may ask TMDB: never the real one.
        *app.metadata.tmdb_transport.base_url.write() = server.url.clone();
        app.home.custom_poster_url_repository.set_pattern("https://posters.example/{imdb_id}.jpg");
        app.metadata.tmdb_settings_repository.set_enabled(true);
        app.tracking.tracking_settings_repository.set_more_like_this_source(MoreLikeThisSourcePreference::Tmdb);
        app.home.home_catalog_settings_repository.set_hide_unreleased_content(false);
        (app, server)
    }

    fn cache(app: &Arc<App>, meta: MetaDetails, enriched: bool) {
        let repository = &app.content.meta_details_repository;
        let fingerprint = repository.fingerprint(&app.metadata.mdb_list_settings_repository.snapshot());
        let key = format!("{}:{}", meta.type_, meta.id);
        let mut entry = CachedMetaEntry::base(meta.clone());
        if enriched {
            entry.meta_screen_meta = Some(meta);
            entry.fingerprint = Some(fingerprint);
        }
        repository.state.lock().cache.insert(key, entry);
    }

    fn open_parent_then_recommendation(app: &Arc<App>, enriched: bool) {
        let repository = &app.content.meta_details_repository;
        cache(app, parent(), enriched);
        cache(app, child(), false);
        repository.load("movie", "tt1000001");
        assert_custom_poster(&repository.ui_state.value().meta.expect("parent"));
        repository.load("movie", "tt1000002");
        assert_eq!(repository.ui_state.value().meta.map(|m| m.id).as_deref(), Some("tt1000002"));
    }

    fn assert_custom_poster(meta: &MetaDetails) {
        assert_eq!(meta.more_like_this.len(), 1);
        assert_eq!(meta.more_like_this[0].poster.as_deref(), Some(CUSTOM_POSTER));
        assert_eq!(meta.more_like_this[0].raw_poster_url.as_deref(), Some(ORIGINAL_POSTER));
    }

    fn assert_parent_keeps_custom_poster(app: &Arc<App>) {
        assert_custom_poster(&app.content.meta_details_repository.peek("movie", "tt1000001").expect("parent"));
    }

    #[tokio::test]
    async fn active_details_keep_custom_recommendation_posters() {
        let (app, _server) = setup().await;
        cache(&app, parent(), false);
        app.content.meta_details_repository.load("movie", "tt1000001");
        assert_parent_keeps_custom_poster(&app);
    }

    #[tokio::test]
    async fn cached_base_details_keep_custom_posters_after_opening_recommendation() {
        let (app, _server) = setup().await;
        open_parent_then_recommendation(&app, false);
        assert_parent_keeps_custom_poster(&app);
    }

    #[tokio::test]
    async fn cached_enriched_details_keep_custom_posters_after_opening_recommendation() {
        let (app, _server) = setup().await;
        open_parent_then_recommendation(&app, true);
        assert_parent_keeps_custom_poster(&app);
    }

    #[tokio::test]
    async fn reloading_parent_details_keeps_custom_recommendation_posters() {
        let (app, _server) = setup().await;
        open_parent_then_recommendation(&app, false);
        app.content.meta_details_repository.load("movie", "tt1000001");
        assert_parent_keeps_custom_poster(&app);
    }
}
