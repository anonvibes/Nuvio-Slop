//! Port of plugins/PluginRepository.kt (common expect + fullCommonMain actual), PluginManifestParser
//! and PluginStorage / platform helpers of PluginPlatform.desktop.kt.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::task::AbortHandle;

use crate::core::log::line;
use crate::core::time::now_millis;
use crate::core::{Core, StateFlow};

use super::plugin_models::*;
use super::plugin_runtime::PluginRuntime;

const STORE: &str = "nuvio_plugins";
const STATE_KEY: &str = "plugins_state";

#[derive(Default)]
struct Inner {
    initialized: bool,
    current_profile_id: i32,
    /// The saved list could not be read: this one is incomplete and must not replace the server's.
    incomplete: bool,
    /// Manifest URL -> (job number, job).
    refresh_jobs: HashMap<String, (u64, AbortHandle)>,
    job_counter: u64,
}

pub struct PluginRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<PluginsUiState>,
    inner: Mutex<Inner>,
    generation: AtomicU64,
    revision: AtomicU64,
    persisted_revision: Mutex<HashMap<i32, u64>>,
    search_paused: StateFlow<bool>,
}

impl PluginRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            ui_state: StateFlow::new(PluginsUiState::default()),
            inner: Mutex::new(Inner { current_profile_id: 1, ..Default::default() }),
            generation: AtomicU64::new(0),
            revision: AtomicU64::new(0),
            persisted_revision: Mutex::new(HashMap::new()),
            search_paused: StateFlow::new(false),
        }
    }

    fn current_profile(&self) -> i32 { self.inner.lock().current_profile_id }

    pub fn initialize(&self) {
        let active = self.core.app().account.profile_repository.active_profile_id();
        let profile = self.effective_profile_id(active);
        let should_refresh = {
            let inner = self.inner.lock();
            !inner.initialized || inner.current_profile_id != profile
        };
        self.ensure_state_loaded(profile);
        if !should_refresh { return; }
        let state = self.ui_state.value();
        let now = now_millis();
        for repo in state.repositories.iter().filter(|r| should_refresh_repository(r, &state.scrapers, now)) {
            self.refresh_internal(&repo.manifest_url, false);
        }
    }

    pub fn on_profile_changed(&self, profile_id: i32) {
        let profile = self.effective_profile_id(profile_id);
        {
            let inner = self.inner.lock();
            if profile == inner.current_profile_id && inner.initialized { return; }
        }
        self.cancel_refreshes();
        {
            let mut inner = self.inner.lock();
            inner.current_profile_id = profile;
            inner.initialized = false;
        }
        self.ui_state.set(PluginsUiState::default());
    }

    pub fn clear_local_state(&self) {
        self.cancel_refreshes();
        self.generation.fetch_add(1, Ordering::SeqCst);
        {
            let mut inner = self.inner.lock();
            inner.current_profile_id = 1;
            inner.initialized = false;
        }
        self.ui_state.set(PluginsUiState::default());
    }

    pub async fn pull_from_server(&self, profile_id: i32) -> anyhow::Result<()> {
        let profile = self.effective_profile_id(profile_id);
        self.ensure_state_loaded(profile);
        let generation = self.generation.load(Ordering::SeqCst);
        let rows = self.core.supabase.from("plugins")
            .select("*")
            .eq("profile_id", self.current_profile())
            .order("sort_order", true)
            .execute()
            .await;
        let rows = match rows {
            Ok(Value::Array(rows)) => rows,
            _ => {
                line("PluginRepository", "pullFromServer failed");
                return Ok(());
            }
        };
        let urls: Option<Vec<String>> = rows.iter().map(|r| r.get("url").and_then(Value::as_str).map(str::to_string)).collect();
        let Some(urls) = urls else {
            line("PluginRepository", "pullFromServer failed");
            return Ok(());
        };
        // The profile or account may have changed while the server was answering.
        if self.current_profile() != profile || self.generation.load(Ordering::SeqCst) != generation { return Ok(()); }

        let urls = crate::content::dedupe_manifest_urls(&urls);
        let existing = self.ui_state.value();
        let now = now_millis();
        let repositories: Vec<PluginRepositoryItem> = urls.iter().map(|url| {
            match existing.repositories.iter().find(|r| &r.manifest_url == url) {
                None => PluginRepositoryItem {
                    manifest_url: url.clone(),
                    name: url.split('?').next().unwrap_or("").rsplit('/').next().unwrap_or("").to_string(),
                    is_refreshing: true,
                    ..Default::default()
                },
                Some(repo) => {
                    let refresh = should_refresh_repository(repo, &existing.scrapers, now);
                    PluginRepositoryItem {
                        is_refreshing: refresh,
                        error_message: if refresh { None } else { repo.error_message.clone() },
                        ..repo.clone()
                    }
                }
            }
        }).collect();
        let scrapers = existing.scrapers.iter().filter(|s| urls.contains(&s.repository_url)).cloned().collect();
        self.ui_state.set(PluginsUiState {
            plugins_enabled: existing.plugins_enabled,
            group_streams_by_repository: existing.group_streams_by_repository,
            repositories: repositories.clone(),
            scrapers,
        });
        self.persist();
        self.inner.lock().incomplete = false;
        self.core.storage.store(STORE).remove(&waiting_key(profile));
        for repo in repositories.iter().filter(|r| r.is_refreshing) {
            self.refresh_repository(&repo.manifest_url);
        }
        Ok(())
    }

    pub async fn add_repository(&self, raw_url: &str) -> AddPluginRepositoryResult {
        self.initialize();
        let error = |message: &str| AddPluginRepositoryResult::Error { message: message.to_string() };
        let trimmed = raw_url.trim();
        if trimmed.is_empty() { return error("Enter a plugin repository URL."); }
        let with_scheme = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            trimmed.to_string()
        } else {
            format!("https://{trimmed}")
        };
        let manifest_url = crate::content::ensure_manifest_suffix(with_scheme.split('#').next().unwrap_or(""));
        if self.ui_state.with(|s| s.repositories.iter().any(|r| r.manifest_url == manifest_url)) {
            return error("That plugin repository is already installed.");
        }
        let previous = previous_by_id(&self.ui_state.value());
        match self.fetch_repository_data(&manifest_url, &previous).await {
            Ok((repo, scrapers)) => {
                self.ui_state.modify(|state| {
                    state.repositories.push(repo.clone());
                    state.scrapers.retain(|s| s.repository_url != manifest_url);
                    state.scrapers.extend(scrapers);
                });
                self.persist();
                self.push_to_server();
                AddPluginRepositoryResult::Success { repository: repo }
            }
            Err(e) => error(&e.to_string()),
        }
    }

    pub fn remove_repository(&self, manifest_url: &str) {
        self.initialize();
        self.ui_state.update(|state| {
            let mut next = state.clone();
            next.repositories.retain(|r| r.manifest_url != manifest_url);
            next.scrapers.retain(|s| s.repository_url != manifest_url);
            next
        });
        self.persist();
        self.push_to_server();
    }

    pub fn refresh_all(&self) {
        self.initialize();
        for repo in self.ui_state.value().repositories {
            self.refresh_internal(&repo.manifest_url, false);
        }
    }

    pub fn refresh_repository(&self, manifest_url: &str) {
        self.refresh_internal(manifest_url, true);
    }

    fn refresh_internal(&self, manifest_url: &str, ensure_initialized: bool) {
        if ensure_initialized { self.initialize(); }
        if self.inner.lock().refresh_jobs.contains_key(manifest_url) { return; }
        self.ui_state.update(|state| {
            let mut next = state.clone();
            for repo in next.repositories.iter_mut().filter(|r| r.manifest_url == manifest_url) {
                repo.is_refreshing = true;
                repo.error_message = None;
            }
            next
        });
        let app = self.core.app();
        let url = manifest_url.to_string();
        let mut inner = self.inner.lock();
        inner.job_counter += 1;
        let number = inner.job_counter;
        let job = tokio::spawn(async move {
            let repository = &app.streams.plugin_repository;
            let previous = previous_by_id(&repository.ui_state.value());
            let result = repository.fetch_repository_data(&url, &previous).await;
            repository.ui_state.update(|state| {
                if !state.repositories.iter().any(|r| r.manifest_url == url) { return state.clone(); }
                let mut next = state.clone();
                match &result {
                    Ok((repo, scrapers)) => {
                        for existing in next.repositories.iter_mut().filter(|r| r.manifest_url == url) {
                            *existing = repo.clone();
                        }
                        next.scrapers.retain(|s| s.repository_url != url);
                        next.scrapers.extend(scrapers.iter().cloned());
                    }
                    Err(error) => {
                        for existing in next.repositories.iter_mut().filter(|r| r.manifest_url == url) {
                            existing.is_refreshing = false;
                            existing.error_message = Some(error.to_string());
                        }
                    }
                }
                next
            });
            repository.persist();
            let mut inner = repository.inner.lock();
            if inner.refresh_jobs.get(&url).is_some_and(|(n, _)| *n == number) {
                inner.refresh_jobs.remove(&url);
            }
        });
        inner.refresh_jobs.insert(manifest_url.to_string(), (number, job.abort_handle()));
    }

    pub fn toggle_scraper(&self, scraper_id: &str, enabled: bool) {
        self.initialize();
        self.ui_state.update(|state| {
            let mut next = state.clone();
            for scraper in next.scrapers.iter_mut().filter(|s| s.id == scraper_id) {
                scraper.enabled = scraper.manifest_enabled && enabled;
            }
            next
        });
        self.persist();
    }

    pub fn set_plugins_enabled(&self, enabled: bool) {
        self.initialize();
        self.ui_state.update(|s| PluginsUiState { plugins_enabled: enabled, ..s.clone() });
        self.persist();
    }

    pub fn set_group_streams_by_repository(&self, enabled: bool) {
        self.initialize();
        self.ui_state.update(|s| PluginsUiState { group_streams_by_repository: enabled, ..s.clone() });
        self.persist();
    }

    pub fn set_local_plugin_search_paused(&self, paused: bool) { self.search_paused.set(paused); }

    pub fn get_enabled_scrapers_for_type(&self, type_: &str) -> Vec<PluginScraper> {
        self.initialize();
        self.ui_state.with(|state| {
            if !state.plugins_enabled { return Vec::new(); }
            state.scrapers.iter().filter(|s| s.enabled && s.supports_type(type_)).cloned().collect()
        })
    }

    pub async fn test_scraper(&self, scraper_id: &str) -> anyhow::Result<Vec<PluginRuntimeResult>> {
        self.initialize();
        let scraper = self.ui_state.with(|s| s.scrapers.iter().find(|s| s.id == scraper_id).cloned())
            .ok_or_else(|| anyhow::anyhow!("Provider not found"))?;
        let media_type = if scraper.supports_type("movie") { "movie" } else { "tv" };
        let season = (media_type == "tv").then_some(1);
        self.run_scraper(&scraper, "603", media_type, season, season).await
    }

    /// Runs a scraper for a search: held while local plugin search is paused, and started again
    /// when it resumes.
    pub async fn execute_scraper(
        &self,
        scraper: &PluginScraper,
        tmdb_id: &str,
        media_type: &str,
        season: Option<i32>,
        episode: Option<i32>,
    ) -> anyhow::Result<Vec<PluginRuntimeResult>> {
        let mut paused = self.search_paused.subscribe();
        loop {
            paused.wait_for(|p| !*p).await?;
            tokio::select! {
                result = self.run_scraper(scraper, tmdb_id, media_type, season, episode) => return result,
                changed = paused.wait_for(|p| *p) => { changed?; }
            }
        }
    }

    async fn run_scraper(
        &self,
        scraper: &PluginScraper,
        tmdb_id: &str,
        media_type: &str,
        season: Option<i32>,
        episode: Option<i32>,
    ) -> anyhow::Result<Vec<PluginRuntimeResult>> {
        let app = self.core.app();
        let trimmed = tmdb_id.trim();
        let resolved = if trimmed.is_empty() {
            tmdb_id.to_string()
        } else {
            app.metadata.tmdb_service.ensure_tmdb_id(trimmed, media_type, None).await.unwrap_or_else(|| trimmed.to_string())
        };
        let settings: BTreeMap<String, Value> = self.load_scraper_settings(&scraper.id)
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let js_type = js_plugin_media_type(&normalize_plugin_type(media_type), &scraper.supported_types, season, episode);
        PluginRuntime::execute_plugin(&app, &scraper.code, &resolved, &js_type, season, episode, &scraper.id, &settings).await
    }

    async fn fetch_repository_data(
        &self,
        manifest_url: &str,
        previous: &HashMap<String, PluginScraper>,
    ) -> anyhow::Result<(PluginRepositoryItem, Vec<PluginScraper>)> {
        let profile = self.current_profile();
        let payload = crate::content::http_get_text(&self.core, manifest_url).await?;
        let manifest = parse_plugin_manifest(&payload)?;
        let without_query = manifest_url.split('?').next().unwrap_or("");
        let base = without_query.strip_suffix("/manifest.json").unwrap_or(without_query);

        let supported: Vec<&PluginManifestScraper> =
            manifest.scrapers.iter().filter(|s| is_supported_on_current_platform(s)).collect();
        let mut download_error = None;
        let mut failed = 0;
        let mut scrapers = Vec::new();
        for info in &supported {
            let code_url = if info.filename.starts_with("http://") || info.filename.starts_with("https://") {
                info.filename.clone()
            } else {
                format!("{base}/{}", info.filename.trim_start_matches('/'))
            };
            let id = format!("{}:{}", manifest_url.to_lowercase(), info.id);
            let before = previous.get(&id);
            match crate::content::http_get_text(&self.core, &code_url).await {
                Ok(code) => {
                    self.save_scraper_code(profile, &id, &code, true);
                    scrapers.push(PluginScraper {
                        enabled: info.enabled && before.map_or(true, |p| p.enabled),
                        id,
                        repository_url: manifest_url.to_string(),
                        name: info.name.clone(),
                        description: info.description.clone().unwrap_or_default(),
                        version: info.version.clone(),
                        filename: info.filename.clone(),
                        supported_types: info.supported_types.clone(),
                        manifest_enabled: info.enabled,
                        has_settings: info.has_settings,
                        logo: info.logo.clone(),
                        content_language: info.content_language.clone().unwrap_or_default(),
                        formats: info.formats.clone().or_else(|| info.supported_formats.clone()),
                        code,
                    });
                }
                Err(error) => {
                    line("PluginRepository", &format!("Could not download plugin scraper {}", info.id));
                    download_error = Some(error);
                    failed += 1;
                    // Keep the installed copy, including whether the user switched it off.
                    if let Some(p) = before {
                        scrapers.push(PluginScraper {
                            manifest_enabled: info.enabled,
                            enabled: info.enabled && p.enabled,
                            ..p.clone()
                        });
                    }
                }
            }
        }
        if scrapers.is_empty() {
            if let Some(error) = download_error { return Err(error); }
        }
        let total = supported.len();
        let repo = PluginRepositoryItem {
            manifest_url: manifest_url.to_string(),
            name: manifest.name,
            description: manifest.description,
            version: Some(manifest.version),
            scraper_count: total as i32,
            // A partly failed download stays due, so the next start or sync retries it.
            last_updated: if failed == 0 { now_millis() } else { 0 },
            is_refreshing: false,
            error_message: (failed != 0)
                .then(|| format!("{failed} of {total} providers could not be downloaded. Refresh to try again.")),
        };
        Ok((repo, scrapers))
    }

    fn push_to_server(&self) {
        if self.inner.lock().incomplete {
            line("PluginRepository", "not uploaded: the saved plugin list could not be read");
            return;
        }
        // Read before the task starts: a profile switch must not send another profile's list.
        let plugins: Vec<Value> = self.ui_state.value().repositories.iter().enumerate()
            .map(|(index, r)| json!({"url": r.manifest_url, "name": r.name, "enabled": true, "sort_order": index}))
            .collect();
        let params = json!({"p_profile_id": self.current_profile(), "p_plugins": plugins});
        let app = self.core.app();
        tokio::spawn(async move {
            if app.core.supabase.rpc("sync_push_plugins", params).await.is_err() {
                line("PluginRepository", "pushToServer failed");
            }
        });
    }

    fn persist(&self) {
        let profile = self.current_profile();
        let generation = self.generation.load(Ordering::SeqCst);
        let revision = self.revision.fetch_add(1, Ordering::SeqCst) + 1;
        let state = self.ui_state.value();
        // Kotlin writes on a background thread when code must be cached; the store is quick enough here.
        for scraper in &state.scrapers {
            self.save_scraper_code(profile, &scraper.id, &scraper.code, false);
        }
        let mut persisted = self.persisted_revision.lock();
        if generation != self.generation.load(Ordering::SeqCst) { return; }
        if persisted.get(&profile).is_some_and(|r| revision < *r) { return; }
        if let Ok(payload) = serde_json::to_string(&state.to_stored()) {
            self.core.storage.store(STORE).put_string(&format!("{STATE_KEY}_{profile}"), Some(&payload));
            persisted.insert(profile, revision);
        }
    }

    fn save_scraper_code(&self, profile_id: i32, scraper_id: &str, code: &str, overwrite: bool) {
        let store = self.core.storage.store(STORE);
        let key = scraper_code_key(profile_id, scraper_id);
        if !overwrite && store.contains(&key) { return; }
        store.put_string(&key, Some(code));
    }

    /// Kotlin `PluginStorage.loadScraperSettings`.
    pub fn load_scraper_settings(&self, scraper_id: &str) -> Option<String> {
        self.core.storage.store(STORE).get_string(&format!("settings_{scraper_id}"))
    }
    /// Kotlin `PluginStorage.saveScraperSettings`.
    pub fn save_scraper_settings(&self, scraper_id: &str, payload: &str) {
        self.core.storage.store(STORE).put_string(&format!("settings_{scraper_id}"), Some(payload));
    }

    fn cancel_refreshes(&self) {
        let jobs: Vec<(u64, AbortHandle)> = self.inner.lock().refresh_jobs.drain().map(|(_, job)| job).collect();
        for (_, job) in jobs { job.abort(); }
    }

    fn ensure_state_loaded(&self, profile_id: i32) {
        let changed = {
            let inner = self.inner.lock();
            if inner.initialized && inner.current_profile_id == profile_id { return; }
            inner.current_profile_id != profile_id
        };
        if changed { self.cancel_refreshes(); }
        self.inner.lock().current_profile_id = profile_id;
        let (state, migrate) = self.load_state(profile_id);
        let store = self.core.storage.store(STORE);
        self.inner.lock().incomplete = !store.is_readable() || store.get_boolean(&waiting_key(profile_id)) == Some(true);
        self.ui_state.set(state);
        self.inner.lock().initialized = true;
        if migrate { self.persist(); }
    }

    fn load_state(&self, profile_id: i32) -> (PluginsUiState, bool) {
        let store = self.core.storage.store(STORE);
        let key = format!("{STATE_KEY}_{profile_id}");
        let Some(raw) = store.get_string(&key).filter(|raw| !raw.trim().is_empty()) else {
            return (PluginsUiState::default(), false);
        };
        let Ok(stored) = serde_json::from_str::<StoredPluginsState>(raw.trim()) else {
            store.keep_unreadable(&key, &raw);
            crate::core::storage::quietly(|| store.put_boolean(&waiting_key(profile_id), true));
            return (PluginsUiState::default(), false);
        };
        let mut migrate = false;
        let scrapers = stored.scrapers.iter().filter_map(|s| {
            let (scraper, legacy) = s.restore(|id| store.get_string(&scraper_code_key(profile_id, id)))?;
            migrate |= legacy;
            Some(scraper)
        }).collect();
        let repositories = stored.repositories.into_iter().map(|r| PluginRepositoryItem {
            manifest_url: r.manifest_url,
            name: r.name,
            description: r.description,
            version: r.version,
            scraper_count: r.scraper_count,
            last_updated: r.last_updated,
            is_refreshing: false,
            error_message: None,
        }).collect();
        (
            PluginsUiState {
                plugins_enabled: stored.plugins_enabled,
                group_streams_by_repository: stored.group_streams_by_repository,
                repositories,
                scrapers,
            },
            migrate,
        )
    }

    fn effective_profile_id(&self, profile_id: i32) -> i32 {
        let primary = self.core.app().account.profile_repository.state.with(|s| {
            s.active_profile.as_ref().is_some_and(|p| !p.id.trim().is_empty() && p.uses_primary_plugins)
        });
        if primary { 1 } else { profile_id }
    }
}

/// Set while a list that could not be read waits for the server's copy, also across a restart.
fn waiting_key(profile_id: i32) -> String {
    format!("plugins_wait_for_server_{profile_id}")
}

fn scraper_code_key(profile_id: i32, scraper_id: &str) -> String {
    use sha2::Digest;
    format!("scraper_code_{profile_id}_{}", hex::encode(sha2::Sha256::digest(scraper_id.as_bytes())))
}

fn previous_by_id(state: &PluginsUiState) -> HashMap<String, PluginScraper> {
    state.scrapers.iter().map(|s| (s.id.clone(), s.clone())).collect()
}

fn should_refresh_repository(repository: &PluginRepositoryItem, scrapers: &[PluginScraper], now: i64) -> bool {
    is_plugin_repository_refresh_due(repository.last_updated, now)
        || scrapers.iter().filter(|s| s.repository_url == repository.manifest_url).count()
            < repository.scraper_count.max(0) as usize
}

/// Kotlin `currentPluginPlatformTags()`.
fn current_plugin_platform_tags() -> HashSet<&'static str> {
    HashSet::from(["desktop", "jvm", "windows"])
}

fn is_supported_on_current_platform(scraper: &PluginManifestScraper) -> bool {
    let tags = current_plugin_platform_tags();
    let lower = |list: &Option<Vec<String>>| -> Vec<String> {
        list.iter().flatten().map(|v| v.to_lowercase()).collect()
    };
    let supported = lower(&scraper.supported_platforms);
    let disabled = lower(&scraper.disabled_platforms);
    if !supported.is_empty() && !tags.iter().any(|t| supported.iter().any(|s| s == t)) { return false; }
    !tags.iter().any(|t| disabled.iter().any(|d| d == t))
}

/// Kotlin `PluginManifestParser`.
pub fn parse_plugin_manifest(payload: &str) -> anyhow::Result<PluginManifest> {
    let manifest: PluginManifest = serde_json::from_str(payload)?;
    anyhow::ensure!(!manifest.name.trim().is_empty(), "Manifest name is missing.");
    anyhow::ensure!(!manifest.version.trim().is_empty(), "Manifest version is missing.");
    anyhow::ensure!(!manifest.scrapers.is_empty(), "Manifest has no providers.");
    Ok(manifest)
}

#[cfg(test)]
#[path = "plugin_tests.rs"]
mod plugin_tests;
