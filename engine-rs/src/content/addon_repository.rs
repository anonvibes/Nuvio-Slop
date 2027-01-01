//! AddonRepository.kt.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{json, Value};
use tokio::sync::watch;
use tokio::task::AbortHandle;

use crate::account::{addon_group_members, AuthState, NuvioProfile};
use crate::core::{Core, StateFlow};

use super::addon_manifest_parser::AddonManifestParser;
use super::addon_models::*;
use super::addon_platform::{fetch_addon_response_text, AddonStorage};
use super::profile_addon_import::merge_profile_addon_import;

const ADDON_PUSH_DEBOUNCE_MS: u64 = 500;
const ADDON_REFRESH_MAX_ATTEMPTS: u32 = 6;
const ADDON_REFRESH_INITIAL_BACKOFF_MS: u64 = 2_000;
const ADDON_REFRESH_MAX_BACKOFF_MS: u64 = 30_000;
const MANIFEST_PREFETCH_CONCURRENCY: usize = 4;
const ALREADY_INSTALLED: &str = "That addon is already installed.";
const LOAD_MANIFEST_FAILED: &str = "Unable to load manifest";

/// Installed automatically for a brand-new, independent, non-kids profile.
const DEFAULT_ADDON_URLS: [&str; 1] = ["https://catalog.nuvio.tv/manifest.json"];

#[derive(Serialize)]
struct AddonPushItem {
    url: String,
    name: String,
    enabled: bool,
    sort_order: i32,
}

pub fn should_push_addons_to_server(auth_state: &AuthState) -> bool {
    matches!(auth_state, AuthState::Authenticated { is_anonymous: false, session_pending: false, .. })
}

fn session_pending(state: &AuthState) -> bool {
    matches!(state, AuthState::Authenticated { session_pending: true, .. })
}

/// Rows in saved order, with normalised addresses and no repeats.
fn normalized_rows(mut rows: Vec<AddonRow>) -> Vec<AddonRow> {
    rows.sort_by_key(|r| r.sort_order);
    let mut seen = HashSet::new();
    rows.into_iter()
        .map(|r| AddonRow { url: ensure_manifest_suffix(&r.url), ..r })
        .filter(|r| seen.insert(r.url.clone()))
        .collect()
}

fn manifest_log_label(url: &str) -> &str {
    // Log-safe: configuration tokens can also sit in the path, so keep only the host.
    url.split("://").nth(1).unwrap_or(url).split(['/', '?']).next().unwrap_or("")
}

fn refresh_backoff_ms(attempt: u32) -> u64 {
    (ADDON_REFRESH_INITIAL_BACKOFF_MS << (attempt - 1)).min(ADDON_REFRESH_MAX_BACKOFF_MS)
}

struct PushJob {
    id: u64,
    abort: AbortHandle,
    done: watch::Receiver<()>,
}

struct Inner {
    initialized: bool,
    current_profile_id: i32,
    refresh_jobs: HashMap<String, (u64, AbortHandle)>,
    push_jobs: HashMap<i32, PushJob>,
    next_job_id: u64,
    /// The saved list could not be read: this one is incomplete and must not replace the server's.
    incomplete: bool,
}

impl Inner {
    fn cancel_active_refreshes(&mut self) {
        for (_, (_, job)) in self.refresh_jobs.drain() {
            job.abort();
        }
    }
}

pub struct AddonRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<AddonsUiState>,
    inner: Arc<Mutex<Inner>>,
}

impl AddonRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            ui_state: StateFlow::new(AddonsUiState { profile_load_pending: true, ..Default::default() }),
            inner: Arc::new(Mutex::new(Inner {
                initialized: false,
                current_profile_id: 1,
                refresh_jobs: HashMap::new(),
                push_jobs: HashMap::new(),
                next_job_id: 0,
                incomplete: false,
            })),
        }
    }

    fn active_profile_id(&self) -> i32 {
        self.core.app().account.profile_repository.active_profile_id()
    }

    fn auth_state(&self) -> AuthState {
        self.core.app().account.auth_repository.state.value()
    }

    fn profiles(&self) -> Vec<NuvioProfile> {
        self.core.app().account.profile_repository.state.value().profiles
    }

    fn profile(&self, profile_id: i32) -> Option<NuvioProfile> {
        self.profiles().into_iter().find(|p| p.profile_index == profile_id)
    }

    fn current_profile_id(&self) -> i32 {
        self.inner.lock().current_profile_id
    }

    /// Kotlin `ManagedAddon?.toPendingAddon`.
    fn pending_addon(
        &self,
        existing: Option<&ManagedAddon>,
        manifest_url: &str,
        user_set_name: Option<String>,
        enabled: Option<bool>,
    ) -> ManagedAddon {
        let enabled = enabled.or(existing.map(|e| e.enabled)).unwrap_or(true);
        let name_or_existing = user_set_name.clone().or_else(|| existing.and_then(|e| e.user_set_name.clone()));
        if let Some(existing) = existing.filter(|e| e.manifest.is_some()) {
            return ManagedAddon {
                manifest_url: manifest_url.to_string(),
                is_refreshing: false,
                user_set_name: name_or_existing,
                enabled,
                ..existing.clone()
            };
        }
        // Seed from the URL-keyed cache so a profile switch can reuse an earlier manifest.
        if let Some(cached) = self.core.app().content.addon_manifest_cache.manifest(manifest_url) {
            return ManagedAddon {
                manifest_url: manifest_url.to_string(),
                manifest: Some(cached),
                is_refreshing: false,
                error_message: None,
                user_set_name: name_or_existing,
                enabled,
            };
        }
        match existing {
            None => ManagedAddon {
                manifest_url: manifest_url.to_string(),
                manifest: None,
                is_refreshing: enabled,
                error_message: None,
                user_set_name,
                enabled,
            },
            Some(e) if e.is_refreshing => ManagedAddon {
                manifest_url: manifest_url.to_string(),
                user_set_name: name_or_existing,
                enabled,
                ..e.clone()
            },
            Some(e) => ManagedAddon {
                manifest_url: manifest_url.to_string(),
                is_refreshing: enabled,
                error_message: None,
                user_set_name: name_or_existing,
                enabled,
                ..e.clone()
            },
        }
    }

    fn existing_by_url(&self) -> HashMap<String, ManagedAddon> {
        self.ui_state.value().addons.into_iter().map(|a| (a.manifest_url.clone(), a)).collect()
    }

    pub fn initialize(&self) {
        let profile_id = self.active_profile_id();
        {
            let mut inner = self.inner.lock();
            if inner.initialized {
                return;
            }
            inner.initialized = true;
            inner.current_profile_id = profile_id;
            inner.incomplete = AddonStorage::waits_for_server_copy(&self.core, profile_id);
        }
        let app = self.core.app();
        app.content.addon_manifest_cache.ensure_loaded();
        let local_rows = self.local_rows(profile_id);
        let active_profile = app.account.profile_repository.state.value().active_profile;
        let rows = reconcile_managed_profile_addons(&local_rows, active_profile.as_ref());
        let awaiting_cloud = matches!(
            self.auth_state(),
            AuthState::Loading | AuthState::Authenticated { is_anonymous: false, session_pending: false, .. }
        );
        if rows.is_empty() {
            self.ui_state.update(|s| AddonsUiState {
                profile_load_pending: awaiting_cloud,
                profile_load_error: None,
                ..s.clone()
            });
            return;
        }
        let existing = self.existing_by_url();
        let addons = rows.iter().map(|r| self.pending_addon(existing.get(&r.url), &r.url, None, Some(r.enabled))).collect();
        // Local add-ons are enough to render: the remaining wait is per-add-on manifest resolution.
        self.ui_state.set(AddonsUiState { addons, profile_load_pending: false, profile_load_error: None });
        self.refresh_addons_needing_manifest();
    }

    fn refresh_addons_needing_manifest(&self) {
        let app = self.core.app();
        for addon in self.ui_state.value().addons {
            if !addon.enabled {
                continue;
            }
            let revalidate = addon.manifest.is_some()
                && app.content.addon_manifest_cache.is_stale(&addon.manifest_url, crate::core::time::now_millis());
            if addon.needs_initial_manifest_fetch() || revalidate {
                self.refresh_addon(&addon.manifest_url, false);
            }
        }
    }

    pub fn on_profile_changed(&self, profile_id: i32) {
        {
            let mut inner = self.inner.lock();
            if profile_id == inner.current_profile_id && inner.initialized {
                return;
            }
            inner.cancel_active_refreshes();
            inner.current_profile_id = profile_id;
            inner.initialized = false;
        }
        self.ui_state.set(AddonsUiState { profile_load_pending: true, ..Default::default() });
    }

    pub fn clear_local_state(&self) {
        {
            let mut inner = self.inner.lock();
            inner.cancel_active_refreshes();
            for (_, job) in inner.push_jobs.drain() {
                job.abort.abort();
            }
            inner.current_profile_id = 1;
            inner.initialized = false;
        }
        self.ui_state.set(AddonsUiState::default());
        // Account data is being wiped; cache keys can embed per-account configuration tokens.
        self.core.app().content.addon_manifest_cache.clear();
    }

    /// Deleted profile indices are reused, so leftover local add-on data must be wiped.
    pub fn clear_local_data_for_deleted_profile(&self, profile_id: i32) {
        AddonStorage::save_installed_addon_urls(&self.core, profile_id, &[]);
        AddonStorage::save_addon_enabled_states(&self.core, profile_id, &[]);
        AddonStorage::remove_unreadable_copies(&self.core, profile_id);
    }

    /// The add-on list saved on this computer.
    fn local_rows(&self, profile_id: i32) -> Vec<AddonRow> {
        let stored_enabled: HashMap<String, bool> = AddonStorage::load_addon_enabled_states(&self.core, profile_id)
            .into_iter()
            .map(|(url, enabled)| (ensure_manifest_suffix(&url), enabled))
            .collect();
        dedupe_manifest_urls(&AddonStorage::load_installed_addon_urls(&self.core, profile_id))
            .into_iter()
            .enumerate()
            .map(|(index, url)| AddonRow {
                enabled: stored_enabled.get(&url).copied().unwrap_or(true),
                url,
                name: None,
                sort_order: index as i32,
            })
            .collect()
    }

    /// Saves the rows' addresses and on/off states for each profile, and returns the addresses.
    fn save_rows(&self, profile_ids: &[i32], rows: &[AddonRow]) -> Vec<String> {
        let urls: Vec<String> = rows.iter().map(|r| r.url.clone()).collect();
        let states: Vec<(String, bool)> = rows.iter().map(|r| (r.url.clone(), r.enabled)).collect();
        for &profile_id in profile_ids {
            AddonStorage::save_installed_addon_urls(&self.core, profile_id, &urls);
            AddonStorage::save_addon_enabled_states(&self.core, profile_id, &states);
        }
        urls
    }

    async fn server_rows(&self, profile_id: i32) -> anyhow::Result<Vec<AddonRow>> {
        Ok(self
            .core
            .supabase
            .from("addons")
            .select("*")
            .eq("profile_id", profile_id)
            .order("sort_order", true)
            .decode_list::<AddonRow>()
            .await?)
    }

    pub async fn pull_from_server(&self, profile_id: i32) {
        let account_at_start = self.auth_state();
        // Guests have no cloud list, and a login that is not renewed cannot read it.
        if account_at_start.is_anonymous() || session_pending(&account_at_start) {
            if self.active_profile_id() != profile_id {
                return;
            }
            self.on_profile_changed(profile_id);
            self.initialize();
            return;
        }
        if self.active_profile_id() != profile_id {
            return;
        }
        self.inner.lock().current_profile_id = profile_id;
        let still_current = || {
            self.current_profile_id() == profile_id
                && self.active_profile_id() == profile_id
                && self.auth_state() == account_at_start
        };
        match self.server_rows(self.addon_source_profile_id(profile_id)).await {
            Ok(rows) => {
                let mut urls: Vec<String> = Vec::new();
                let mut rows_by_url: HashMap<String, AddonRow> = HashMap::new();
                for row in reconcile_managed_profile_addons(&rows, self.profile(profile_id).as_ref()) {
                    let url = ensure_manifest_suffix(&row.url);
                    if !rows_by_url.contains_key(&url) {
                        urls.push(url.clone());
                        rows_by_url.insert(url.clone(), AddonRow { url, ..row });
                    }
                }
                // Discard a response for an account/profile that is no longer active.
                if !still_current() {
                    return;
                }
                let existing = self.existing_by_url();
                let addons = urls
                    .iter()
                    .map(|url| {
                        let row = rows_by_url.get(url);
                        let name = row.and_then(|r| r.name.clone()).filter(|n| !n.trim().is_empty());
                        self.pending_addon(existing.get(url), url, name, row.map(|r| r.enabled))
                    })
                    .collect();
                self.ui_state.set(AddonsUiState { addons, ..Default::default() });
                self.persist();
                self.inner.lock().incomplete = false;
                AddonStorage::server_copy_seen(&self.core, profile_id);
                self.refresh_addons_needing_manifest();
                self.inner.lock().initialized = true;
            }
            Err(error) => {
                crate::core::log::line("AddonRepository", &format!("pullFromServer() failed: {error}"));
                if still_current() {
                    self.ui_state.update(|s| AddonsUiState {
                        profile_load_pending: false,
                        profile_load_error: Some(
                            "Could not load this profile's add-ons. Check your connection and try again.".to_string(),
                        ),
                        ..s.clone()
                    });
                }
            }
        }
    }

    /// Warms the manifest cache for other profiles. Best effort; never touches the live state.
    pub async fn prefetch_manifests(&self, profile_ids: &[i32]) {
        let app = self.core.app();
        app.content.addon_manifest_cache.ensure_loaded();
        let current = self.current_profile_id();
        let mut seen = HashSet::new();
        let targets: Vec<i32> = profile_ids.iter().copied().filter(|id| seen.insert(*id) && *id != current).collect();
        if targets.is_empty() {
            return;
        }
        let mut per_profile = Vec::new();
        for id in targets {
            per_profile.extend(self.profile_addon_urls_for_prefetch(id).await);
        }
        let mut seen_urls = HashSet::new();
        let urls: Vec<String> = per_profile
            .into_iter()
            .filter(|u| seen_urls.insert(u.clone()))
            .filter(|u| app.content.addon_manifest_cache.is_stale(u, crate::core::time::now_millis()))
            .collect();
        for chunk in urls.chunks(MANIFEST_PREFETCH_CONCURRENCY) {
            let fetched = futures::future::join_all(
                chunk.iter().map(|url| fetch_addon_response_text(&self.core, url, false)),
            )
            .await;
            for (url, result) in chunk.iter().zip(fetched) {
                if let Ok(payload) = result {
                    app.content.addon_manifest_cache.record(url, &payload, crate::core::time::now_millis());
                }
            }
        }
    }

    async fn profile_addon_urls_for_prefetch(&self, profile_id: i32) -> Vec<String> {
        let local = dedupe_manifest_urls(&AddonStorage::load_installed_addon_urls(&self.core, profile_id));
        if self.auth_state().is_anonymous() {
            return local;
        }
        let rows = self.read_profile_addon_snapshot(self.addon_source_profile_id(profile_id)).await.unwrap_or_default();
        if rows.is_empty() {
            return local;
        }
        let ordered = normalized_rows(reconcile_managed_profile_addons(&rows, self.profile(profile_id).as_ref()));
        let mut all = self.save_rows(&[profile_id], &ordered);
        all.extend(local);
        let mut seen = HashSet::new();
        all.retain(|u| seen.insert(u.clone()));
        all
    }

    /// Installs the default add-ons for a brand-new profile, at most once per profile.
    pub async fn seed_default_addons_if_empty(&self, profile_id: i32) {
        if !self.auth_state().is_anonymous() {
            return;
        }
        if profile_id != self.current_profile_id() {
            return;
        }
        // Kids profiles get their managed add-on; linked profiles inherit another profile's.
        if self
            .profile(profile_id)
            .is_some_and(|p| p.kids_enabled || p.uses_primary_addons || p.addon_sync_profile_id.is_some())
        {
            return;
        }
        if AddonStorage::is_addon_defaults_seeded(&self.core, profile_id) {
            return;
        }
        let state = self.ui_state.value();
        // A slow or failed cloud pull must not be mistaken for "no add-ons".
        if state.profile_load_pending {
            return;
        }
        AddonStorage::mark_addon_defaults_seeded(&self.core, profile_id);
        if state.addons.iter().any(|a| !is_managed_subtitles_url(&a.manifest_url)) {
            return;
        }
        for url in DEFAULT_ADDON_URLS {
            match self.add_addon(url).await {
                AddAddonResult::Success(_) => {}
                AddAddonResult::TrackingConsentRequired(_) => crate::core::log::line(
                    "AddonRepository",
                    &format!("default add-on {} skipped: requires tracking consent", manifest_log_label(url)),
                ),
                AddAddonResult::Error(message) => crate::core::log::line(
                    "AddonRepository",
                    &format!("default add-on {} failed: {message}", manifest_log_label(url)),
                ),
            }
        }
    }

    fn is_installed(&self, manifest_url: &str) -> bool {
        self.ui_state.with(|s| s.addons.iter().any(|a| a.manifest_url == manifest_url))
    }

    pub async fn install_with_tracking_consent(&self, manifest: AddonManifest) -> AddAddonResult {
        if self.is_installed(&manifest.transport_url) {
            return AddAddonResult::Error(ALREADY_INSTALLED.to_string());
        }
        self.install_manifest(manifest.transport_url.clone(), manifest)
    }

    pub async fn add_addon(&self, raw_url: &str) -> AddAddonResult {
        let trimmed = raw_url.trim();
        if trimmed.is_empty() {
            return AddAddonResult::Error("Enter an addon URL.".to_string());
        }
        let with_scheme = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
            trimmed.to_string()
        } else if let Some(rest) = trimmed.strip_prefix("stremio://") {
            format!("https://{rest}")
        } else {
            format!("https://{trimmed}")
        };
        let manifest_url = ensure_manifest_suffix(with_scheme.split('#').next().unwrap_or(""));
        if self.is_installed(&manifest_url) {
            return AddAddonResult::Error(ALREADY_INSTALLED.to_string());
        }
        let payload = match fetch_addon_response_text(&self.core, &manifest_url, false).await {
            Ok(payload) => payload,
            Err(error) => return AddAddonResult::Error(error.to_string()),
        };
        let manifest = match AddonManifestParser::parse(&manifest_url, &payload) {
            Ok(manifest) => manifest,
            Err(error) => return AddAddonResult::Error(error.to_string()),
        };
        self.core.app().content.addon_manifest_cache.record(&manifest_url, &payload, crate::core::time::now_millis());
        if manifest.is_tracking_addon() {
            return AddAddonResult::TrackingConsentRequired(manifest);
        }
        self.install_manifest(manifest_url, manifest)
    }

    fn install_manifest(&self, manifest_url: String, manifest: AddonManifest) -> AddAddonResult {
        let addon = ManagedAddon {
            manifest_url,
            manifest: Some(manifest.clone()),
            user_set_name: None,
            enabled: true,
            is_refreshing: false,
            error_message: None,
        };
        self.ui_state.modify(|s| s.addons.push(addon));
        self.persist();
        self.push_to_server();
        AddAddonResult::Success(manifest)
    }

    pub fn remove_addon(&self, manifest_url: &str) {
        if !self.is_installed(manifest_url) {
            return;
        }
        self.ui_state.modify(|s| s.addons.retain(|a| a.manifest_url != manifest_url));
        self.persist();
        self.push_to_server();
    }

    pub fn move_addon(&self, from_index: usize, to_index: usize) -> bool {
        let len = self.ui_state.with(|s| s.addons.len());
        if from_index >= len || to_index >= len || from_index == to_index {
            return false;
        }
        self.ui_state.modify(|s| {
            if from_index < s.addons.len() && to_index < s.addons.len() {
                let moving = s.addons.remove(from_index);
                s.addons.insert(to_index, moving);
            }
        });
        self.persist();
        self.push_to_server();
        true
    }

    pub fn set_addon_enabled(&self, manifest_url: &str, enabled: bool) {
        let mut changed = false;
        let mut should_refresh = false;
        self.ui_state.update(|s| {
            let mut next = s.clone();
            for addon in &mut next.addons {
                if addon.manifest_url == manifest_url && addon.enabled != enabled {
                    changed = true;
                    should_refresh = enabled && addon.manifest.is_none();
                    addon.enabled = enabled;
                }
            }
            next
        });
        if !changed {
            return;
        }
        self.persist();
        self.push_to_server();
        if should_refresh {
            self.refresh_addon(manifest_url, false);
        }
    }

    pub fn refresh_all(&self) {
        let mut seen = HashSet::new();
        for addon in self.ui_state.value().addons {
            if addon.enabled && seen.insert(addon.manifest_url.clone()) {
                self.refresh_addon(&addon.manifest_url, true);
            }
        }
    }

    pub fn refresh_addon(&self, manifest_url: &str, force_refresh: bool) {
        // One critical section so a concurrent call cannot start a second fetch for the same URL.
        let mut inner = self.inner.lock();
        if inner.refresh_jobs.get(manifest_url).is_some_and(|(_, job)| !job.is_finished()) {
            return;
        }
        self.mark_refreshing(manifest_url);
        inner.next_job_id += 1;
        let id = inner.next_job_id;
        let core = self.core.clone();
        let jobs = self.inner.clone();
        let state = self.ui_state.clone();
        let url = manifest_url.to_string();
        let task = tokio::spawn(async move {
            run_refresh(&core, &state, &url, force_refresh).await;
            let mut inner = jobs.lock();
            if inner.refresh_jobs.get(&url).is_some_and(|(job, _)| *job == id) {
                inner.refresh_jobs.remove(&url);
            }
        });
        inner.refresh_jobs.insert(manifest_url.to_string(), (id, task.abort_handle()));
    }

    /// On the official service a profile that uses the main profile's add-ons reads profile 1's list.
    fn addon_source_profile_id(&self, profile_id: i32) -> i32 {
        if profile_id == 1 {
            return profile_id;
        }
        if self.profile(profile_id).is_some_and(|p| p.uses_primary_addons) { 1 } else { profile_id }
    }

    /// True while the active profile shows the main profile's add-ons, so changes cannot be kept.
    pub fn uses_primary_profile_addons(&self) -> bool {
        let current = self.current_profile_id();
        self.addon_source_profile_id(current) != current
    }

    fn push_to_server(&self) {
        if self.uses_primary_profile_addons() || !should_push_addons_to_server(&self.auth_state()) {
            return;
        }
        if self.inner.lock().incomplete {
            crate::core::log::line("AddonRepository", "not uploaded: the saved add-on list could not be read");
            return;
        }
        let profile_id = self.current_profile_id();
        let mut seen = HashSet::new();
        let addons: Vec<AddonPushItem> = self
            .ui_state
            .value()
            .addons
            .into_iter()
            .filter(|a| seen.insert(a.manifest_url.clone()))
            .enumerate()
            .map(|(index, a)| AddonPushItem {
                name: a
                    .user_set_name
                    .filter(|n| !n.trim().is_empty())
                    .or_else(|| a.manifest.map(|m| m.name))
                    .unwrap_or_default(),
                url: a.manifest_url,
                enabled: a.enabled,
                sort_order: index as i32,
            })
            .collect();
        let group = addon_group_members(&self.profiles(), profile_id);
        let mut inner = self.inner.lock();
        // A newer edit on another group member supersedes older debounced snapshots too.
        for member in group {
            if let Some(job) = inner.push_jobs.get(&member) {
                job.abort.abort();
            }
        }
        inner.next_job_id += 1;
        let id = inner.next_job_id;
        let core = self.core.clone();
        let jobs = self.inner.clone();
        let (done_tx, done) = watch::channel(());
        let task = tokio::spawn(async move {
            let _done = done_tx;
            tokio::time::sleep(Duration::from_millis(ADDON_PUSH_DEBOUNCE_MS)).await;
            let auth = core.app().account.auth_repository.state.value();
            if should_push_addons_to_server(&auth) {
                if let Err(error) = push_addons(&core, profile_id, &addons).await {
                    crate::core::log::line("AddonRepository", &format!("pushToServer() failed: {error}"));
                }
            }
            let mut inner = jobs.lock();
            if inner.push_jobs.get(&profile_id).is_some_and(|job| job.id == id) {
                inner.push_jobs.remove(&profile_id);
            }
        });
        inner.push_jobs.insert(profile_id, PushJob { id, abort: task.abort_handle(), done });
    }

    fn mark_refreshing(&self, manifest_url: &str) {
        self.ui_state.update(|s| {
            let mut next = s.clone();
            for addon in next.addons.iter_mut().filter(|a| a.manifest_url == manifest_url) {
                // A resolved manifest revalidates silently.
                addon.is_refreshing = addon.manifest.is_none();
                addon.error_message = None;
            }
            next
        });
    }

    fn persist(&self) {
        let addons = self.ui_state.value().addons;
        let urls = dedupe_manifest_urls(&addons.iter().map(|a| a.manifest_url.clone()).collect::<Vec<_>>());
        let states: Vec<(String, bool)> = addons.iter().map(|a| (a.manifest_url.clone(), a.enabled)).collect();
        for profile_id in addon_group_members(&self.profiles(), self.current_profile_id()) {
            AddonStorage::save_installed_addon_urls(&self.core, profile_id, &urls);
            AddonStorage::save_addon_enabled_states(&self.core, profile_id, &states);
        }
    }

    pub async fn flush_pending_pushes(&self) {
        let pending: Vec<watch::Receiver<()>> = self.inner.lock().push_jobs.values().map(|j| j.done.clone()).collect();
        for mut done in pending {
            // Errors once the job (which holds the sender) finishes or is cancelled.
            while done.changed().await.is_ok() {}
        }
    }

    pub async fn read_profile_addon_snapshot(&self, profile_id: i32) -> anyhow::Result<Vec<AddonRow>> {
        if !self.auth_state().is_anonymous() {
            return self.server_rows(profile_id).await;
        }
        Ok(self.local_rows(profile_id))
    }

    pub fn apply_profile_addon_snapshot(&self, profile_ids: &[i32], rows: &[AddonRow]) {
        let normalized = normalized_rows(rows.to_vec());
        self.save_rows(profile_ids, &normalized);
        for &profile_id in profile_ids {
            AddonStorage::server_copy_seen(&self.core, profile_id);
        }
        if profile_ids.contains(&self.current_profile_id()) {
            self.inner.lock().incomplete = false;
            self.inner.lock().cancel_active_refreshes();
            let existing = self.existing_by_url();
            let addons = normalized
                .iter()
                .map(|row| {
                    let mut addon =
                        self.pending_addon(existing.get(&row.url), &row.url, row.name.clone(), Some(row.enabled));
                    addon.is_refreshing = false;
                    addon
                })
                .collect();
            self.ui_state.set(AddonsUiState { addons, ..Default::default() });
            self.inner.lock().initialized = true;
            self.refresh_addons_needing_manifest();
        }
    }

    /// Import into an independent target without losing its order or existing settings.
    pub async fn import_profile_addons(&self, profile_id: i32, imported: &[AddonRow]) -> anyhow::Result<()> {
        self.flush_pending_pushes().await;
        let existing = self.read_profile_addon_snapshot(profile_id).await?;
        self.save_independent_profile_addons(profile_id, &merge_profile_addon_import(&existing, imported)).await
    }

    /// Persists a one-time selection after the caller has removed the target's live link.
    pub async fn save_independent_profile_addons(&self, profile_id: i32, rows: &[AddonRow]) -> anyhow::Result<()> {
        self.flush_pending_pushes().await;
        let target = self.profile(profile_id).ok_or_else(|| anyhow::anyhow!("Profile not found."))?;
        anyhow::ensure!(target.addon_sync_profile_id.is_none(), "Check failed.");
        let mut seen = HashSet::new();
        let ordered: Vec<AddonRow> = rows
            .iter()
            .filter(|r| seen.insert(r.url.clone()))
            .enumerate()
            .map(|(index, r)| AddonRow { sort_order: index as i32, ..r.clone() })
            .collect();
        if !self.auth_state().is_anonymous() {
            let items: Vec<AddonPushItem> = ordered
                .iter()
                .map(|r| AddonPushItem {
                    url: r.url.clone(),
                    name: r.name.clone().unwrap_or_default(),
                    enabled: r.enabled,
                    sort_order: r.sort_order,
                })
                .collect();
            push_addons(&self.core, profile_id, &items).await?;
        }
        self.apply_profile_addon_snapshot(&addon_group_members(&self.profiles(), profile_id), &ordered);
        Ok(())
    }
}

async fn push_addons(core: &Core, profile_id: i32, addons: &[AddonPushItem]) -> anyhow::Result<()> {
    let mut params = json!({ "p_profile_id": profile_id, "p_addons": serde_json::to_value(addons)? });
    if let Value::Object(map) = &mut params {
        crate::account::put_sync_origin_client_id(&core.app(), map);
    }
    core.supabase.rpc("sync_push_addons", params).await?;
    Ok(())
}

async fn run_refresh(core: &Core, state: &StateFlow<AddonsUiState>, manifest_url: &str, force_refresh: bool) {
    let mut attempt = 0;
    loop {
        attempt += 1;
        let result = match fetch_addon_response_text(core, manifest_url, force_refresh).await {
            Ok(payload) => AddonManifestParser::parse(manifest_url, &payload).map(|m| (payload, m)),
            Err(error) => Err(error),
        };
        let message = match result {
            Ok((payload, manifest)) => {
                core.app().content.addon_manifest_cache.record(manifest_url, &payload, crate::core::time::now_millis());
                state.update(|s| {
                    let mut next = s.clone();
                    for addon in next.addons.iter_mut().filter(|a| a.manifest_url == manifest_url) {
                        addon.manifest = Some(manifest.clone());
                        addon.is_refreshing = false;
                        addon.error_message = None;
                    }
                    next
                });
                return;
            }
            Err(error) => error.to_string(),
        };
        // A transient cold-start hiccup must not leave the add-on without a manifest for the session.
        let still_enabled =
            state.with(|s| s.addons.iter().find(|a| a.manifest_url == manifest_url).is_some_and(|a| a.enabled));
        if !still_enabled || attempt >= ADDON_REFRESH_MAX_ATTEMPTS {
            let message = if message.is_empty() { LOAD_MANIFEST_FAILED.to_string() } else { message };
            state.update(|s| {
                let mut next = s.clone();
                for addon in next.addons.iter_mut().filter(|a| a.manifest_url == manifest_url) {
                    addon.is_refreshing = false;
                    if still_enabled {
                        addon.error_message = Some(message.clone());
                    }
                }
                next
            });
            return;
        }
        tokio::time::sleep(Duration::from_millis(refresh_backoff_ms(attempt))).await;
    }
}

#[cfg(test)]
#[path = "addon_manifest_cache_tests.rs"]
mod manifest_cache_tests;

/// GuestAddonsTest.kt
#[cfg(test)]
mod guest_addons_tests {
    use super::*;

    #[tokio::test]
    async fn a_guests_addons_are_read_from_this_computer() {
        let app = crate::testing::test_app(None);
        let profile_id = app.account.profile_repository.active_profile_id();
        let url = "http://127.0.0.1:1/manifest.json".to_string();
        let repository = &app.content.addon_repository;
        repository.clear_local_state();
        AddonStorage::save_installed_addon_urls(&app.core, profile_id, std::slice::from_ref(&url));
        app.account.auth_repository.sign_in_anonymously();

        repository.pull_from_server(profile_id).await;

        let state = repository.ui_state.value();
        assert_eq!(state.addons.iter().map(|a| a.manifest_url.clone()).collect::<Vec<_>>(), [url]);
        assert_eq!(state.profile_load_error, None);
    }

    #[tokio::test]
    async fn a_damaged_addon_list_is_not_uploaded_until_the_server_copy_is_back() {
        let server = crate::testing::FakeServer::start(|request| {
            if request.path.ends_with("/addons") {
                (200, json!([{ "url": "http://127.0.0.1:1/good/manifest.json", "enabled": false }]))
            } else {
                (200, json!([]))
            }
        })
        .await;
        // Without `register_all`: an observer would end this pretend sign-in.
        let app = crate::app::App::new(Core::for_tests(Some(&server.url)));
        let profile_id = app.account.profile_repository.active_profile_id();
        app.account.auth_repository.state.set(AuthState::Authenticated {
            user_id: "user".into(),
            email: None,
            is_anonymous: false,
            session_pending: false,
        });
        let repository = &app.content.addon_repository;
        let add = |name: &str| {
            let url = format!("http://127.0.0.1:1/{name}/manifest.json");
            let manifest: AddonManifest = serde_json::from_value(json!({
                "id": name, "name": name, "description": "", "version": "1.0.0",
                "resources": [], "types": ["movie"], "transportUrl": url.clone(),
            }))
            .unwrap();
            repository.install_manifest(url, manifest);
        };
        let uploads = || repository.inner.lock().push_jobs.len();

        repository.clear_local_state();
        app.core.storage.store("nuvio_addons").put_string(&format!("installed_addon_urls_{profile_id}"), Some("[damaged"));
        repository.initialize();
        add("first");
        assert_eq!(uploads(), 0);
        // Also after a restart, when the damaged record has been replaced by the short list.
        repository.clear_local_state();
        repository.initialize();
        add("second");
        assert_eq!(uploads(), 0);

        repository.pull_from_server(profile_id).await;
        let urls: Vec<String> = repository.ui_state.value().addons.into_iter().map(|a| a.manifest_url).collect();
        assert_eq!(urls, ["http://127.0.0.1:1/good/manifest.json"]);
        add("third");
        assert_eq!(uploads(), 1);
    }
}
