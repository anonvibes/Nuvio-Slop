//! cloud/CloudLibraryRepository.kt + CloudLibraryProviderApi.kt + Torbox/Premiumize provider APIs.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use async_trait::async_trait;
use futures::future::BoxFuture;
use futures::FutureExt;
use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use serde_json::Value;

use crate::app::App;
use crate::core::{Core, StateFlow};
use crate::debrid::{
    DebridApiResponse, DebridProvider, DebridProviderCapability, DebridProviders, DebridServiceCredential, PremiumizeCloudFileDto,
    TorboxCloudFileDto, TorboxCloudItemDto, TorboxEnvelopeDto,
};

use super::cloud_library_models::*;

/// Kotlin `interface CloudLibraryProviderApi`. Err is the message shown for the provider.
#[async_trait]
pub trait CloudLibraryProviderApi: Send + Sync {
    fn provider(&self) -> DebridProvider;
    async fn list_items(&self, api_key: &str) -> Result<Vec<CloudLibraryItem>, String>;
    async fn resolve_playback(&self, api_key: &str, item: &CloudLibraryItem, file: &CloudLibraryFile) -> CloudLibraryPlaybackResult;
}

pub type CredentialsProvider = Box<dyn Fn() -> BoxFuture<'static, Vec<DebridServiceCredential>> + Send + Sync>;

/// Kotlin `class CloudLibraryStore`.
pub struct CloudLibraryStore {
    credentials_provider: CredentialsProvider,
    provider_apis: Vec<Arc<dyn CloudLibraryProviderApi>>,
}

impl CloudLibraryStore {
    pub fn new(credentials_provider: CredentialsProvider, provider_apis: Vec<Arc<dyn CloudLibraryProviderApi>>) -> Self {
        Self { credentials_provider, provider_apis }
    }

    fn api(&self, provider_id: &str) -> Option<&Arc<dyn CloudLibraryProviderApi>> {
        self.provider_apis.iter().find(|a| a.provider().id == provider_id)
    }

    pub async fn refresh(&self) -> CloudLibraryUiState {
        let mut providers = Vec::new();
        for credential in (self.credentials_provider)().await {
            if !credential.provider.supports(DebridProviderCapability::CloudLibrary) {
                continue;
            }
            let (items, error_message) = match self.api(&credential.provider.id) {
                None => (Vec::new(), Some(format!("Cloud library is not available for {}.", credential.provider.display_name))),
                Some(api) => match api.list_items(&credential.api_key).await {
                    Ok(items) => (items, None),
                    Err(error) => (Vec::new(), Some(error)),
                },
            };
            providers.push(CloudLibraryProviderState { provider: credential.provider, is_loading: false, error_message, items });
        }
        CloudLibraryUiState { is_loaded: true, is_enabled: true, is_refreshing: false, providers }
    }

    pub async fn resolve_playback(&self, item: &CloudLibraryItem, file: &CloudLibraryFile) -> CloudLibraryPlaybackResult {
        if !file.playable {
            return CloudLibraryPlaybackResult::NotPlayable;
        }
        let Some(credential) = (self.credentials_provider)().await.into_iter().find(|c| c.provider.id == item.provider_id) else {
            return CloudLibraryPlaybackResult::MissingCredentials;
        };
        let Some(api) = self.api(&item.provider_id) else {
            return CloudLibraryPlaybackResult::Failed { message: None };
        };
        if let Some(url) = file.playback_url.clone().filter(|u| !u.trim().is_empty()) {
            return CloudLibraryPlaybackResult::Success {
                url,
                filename: Some(file.name.clone()).filter(|n| !n.trim().is_empty()),
                video_size_bytes: file.size_bytes,
            };
        }
        api.resolve_playback(&credential.api_key, item, file).await
    }
}

// ---- Torbox ----

pub struct TorboxCloudLibraryProviderApi {
    core: Arc<Core>,
}

#[async_trait]
impl CloudLibraryProviderApi for TorboxCloudLibraryProviderApi {
    fn provider(&self) -> DebridProvider {
        DebridProviders::torbox()
    }

    async fn list_items(&self, api_key: &str) -> Result<Vec<CloudLibraryItem>, String> {
        let app = self.core.app();
        let client = &app.debrid.torbox_api_client;
        let provider = self.provider();
        let convert = |response, kind| to_cloud_library_items(response, &provider.id, &provider.display_name, kind);
        let mut items = convert(client.list_cloud_torrents(api_key).await.map_err(|e| e.to_string())?, CloudLibraryItemType::Torrent)?;
        items.extend(convert(client.list_cloud_usenet(api_key).await.map_err(|e| e.to_string())?, CloudLibraryItemType::Usenet)?);
        items.extend(convert(
            client.list_cloud_web_downloads(api_key).await.map_err(|e| e.to_string())?,
            CloudLibraryItemType::WebDownload,
        )?);
        Ok(items)
    }

    async fn resolve_playback(&self, api_key: &str, item: &CloudLibraryItem, file: &CloudLibraryFile) -> CloudLibraryPlaybackResult {
        let app = self.core.app();
        let client = &app.debrid.torbox_api_client;
        // A playable Torbox file always has an id.
        let file_id = file.id.clone().unwrap_or_default();
        let response = match item.r#type {
            CloudLibraryItemType::Torrent => client.request_cloud_torrent_download_link(api_key, &item.id, &file_id).await,
            CloudLibraryItemType::Usenet => client.request_cloud_usenet_download_link(api_key, &item.id, &file_id).await,
            CloudLibraryItemType::WebDownload => client.request_cloud_web_download_link(api_key, &item.id, &file_id).await,
            CloudLibraryItemType::File => return CloudLibraryPlaybackResult::Failed { message: None },
        };
        let response = match response {
            Ok(response) => response,
            Err(error) => return CloudLibraryPlaybackResult::Failed { message: Some(crate::core::log::redact(&error.to_string())) },
        };
        let body = response.body;
        if !response.is_successful || body.as_ref().and_then(|b| b.success) == Some(false) {
            return CloudLibraryPlaybackResult::Failed { message: body.and_then(|b| b.detail.or(b.error)) };
        }
        match body.and_then(|b| b.data).filter(|u| !u.trim().is_empty()) {
            Some(url) => CloudLibraryPlaybackResult::Success {
                url,
                filename: Some(file.name.clone()).filter(|n| !n.trim().is_empty()),
                video_size_bytes: file.size_bytes,
            },
            None => CloudLibraryPlaybackResult::Failed { message: None },
        }
    }
}

/// Kotlin `toCloudLibraryItemsOrThrow`.
pub fn to_cloud_library_items(
    response: DebridApiResponse<TorboxEnvelopeDto<Vec<TorboxCloudItemDto>>>,
    provider_id: &str,
    provider_name: &str,
    r#type: CloudLibraryItemType,
) -> Result<Vec<CloudLibraryItem>, String> {
    let status = response.status;
    let failed = !response.is_successful || response.body.as_ref().and_then(|b| b.success) == Some(false);
    if failed {
        let body = response.body;
        return Err(body
            .and_then(|b| b.detail.or(b.error))
            .or_else(|| Some(response.raw_body).filter(|r| !r.trim().is_empty()))
            .unwrap_or_else(|| format!("Torbox request failed (HTTP {status}).")));
    }
    let envelope = response.body.ok_or_else(|| format!("Unexpected response from Torbox (HTTP {status})."))?;
    Ok(envelope
        .data
        .unwrap_or_default()
        .into_iter()
        .filter_map(|dto| torbox_item(dto, provider_id, provider_name, r#type))
        .collect())
}

fn scalar_string(value: &Option<Value>) -> Option<String> {
    let text = match value.as_ref()? {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Null => "null".to_string(),
        _ => return None,
    };
    Some(text.trim().to_string()).filter(|t| !t.is_empty())
}

fn trimmed(value: &Option<String>) -> Option<String> {
    value.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_string)
}

fn first_non_blank(values: &[&Option<String>]) -> Option<String> {
    values.iter().find_map(|v| trimmed(v))
}

/// Kotlin `TorboxCloudItemDto.toCloudLibraryItem`.
pub fn torbox_item(
    dto: TorboxCloudItemDto,
    provider_id: &str,
    provider_name: &str,
    r#type: CloudLibraryItemType,
) -> Option<CloudLibraryItem> {
    let item_id = scalar_string(&dto.id).or_else(|| trimmed(&dto.hash))?;
    let name = trimmed(&dto.name).unwrap_or_else(|| item_id.clone());
    let files: Vec<CloudLibraryFile> =
        dto.files.clone().unwrap_or_default().into_iter().filter_map(|f| torbox_file(f, Some(&name))).collect();
    let sizes: Vec<i64> = files.iter().filter_map(|f| f.size_bytes).collect();
    let files_size = (!sizes.is_empty()).then(|| sizes.iter().sum());
    Some(CloudLibraryItem {
        provider_id: provider_id.to_string(),
        provider_name: provider_name.to_string(),
        id: item_id,
        r#type,
        status: first_non_blank(&[&dto.status, &dto.download_state, &dto.state]),
        size_bytes: dto.size.or(dto.total_size).or(files_size),
        progress_fraction: dto.progress.or(dto.download_progress).map(progress_fraction),
        files,
        name,
    })
}

/// Kotlin `TorboxCloudFileDto.toCloudLibraryFile`.
pub fn torbox_file(dto: TorboxCloudFileDto, parent_name: Option<&str>) -> Option<CloudLibraryFile> {
    let name = best_cloud_file_name(&dto, parent_name)?;
    let file_id = scalar_string(&dto.id);
    let mime = first_non_blank(&[&dto.mime_type, &dto.mime_type_alt]);
    let playable = file_id.is_some() && is_playable_cloud_file(&name, mime.as_deref());
    Some(CloudLibraryFile { id: file_id, name, size_bytes: dto.size, mime_type: mime, playable, playback_url: None })
}

fn best_cloud_file_name(dto: &TorboxCloudFileDto, parent_name: Option<&str>) -> Option<String> {
    let raw = trimmed(&dto.name);
    let short = trimmed(&dto.short_name);
    let absolute = trimmed(&dto.absolute_path);
    let path_name = absolute.as_deref().map(path_basename).filter(|p| !p.trim().is_empty()).map(str::to_string);
    let parent = parent_name.map(str::trim).filter(|p| !p.is_empty());
    let raw_is_path = raw.as_deref().is_some_and(|r| r.contains('/') || r.contains('\\'));
    let raw_basename =
        raw.as_deref().filter(|_| raw_is_path).map(path_basename).filter(|p| !p.trim().is_empty()).map(str::to_string);
    let candidates = [short, raw_basename, raw.clone().filter(|_| !raw_is_path), path_name.clone(), raw, absolute];
    candidates
        .iter()
        .flatten()
        .find(|c| is_usable_cloud_file_name(c, parent, path_name.as_deref()))
        .cloned()
        .or_else(|| candidates.iter().find_map(|c| trimmed(c)))
}

fn path_basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path).rsplit('\\').next().unwrap_or(path)
}

fn before_last_dot(value: &str) -> &str {
    value.rsplit_once('.').map_or(value, |(stem, _)| stem)
}

fn normalize_display_name(value: &str) -> String {
    static OTHER: Lazy<Regex> = Lazy::new(|| Regex::new("[^a-z0-9]+").expect("fixed pattern"));
    // Kotlin `substringBeforeLast('.', this)` falls back to the trimmed full path, not the basename.
    let trimmed = value.trim();
    let base = path_basename(trimmed);
    let stem = base.rsplit_once('.').map_or(trimmed, |(stem, _)| stem);
    OTHER.replace_all(&stem.to_lowercase(), " ").trim().to_string()
}

fn same_display_name(value: &str, other: Option<&str>) -> bool {
    let normalized = normalize_display_name(value);
    !normalized.is_empty() && other.map(normalize_display_name).as_deref() == Some(normalized.as_str())
}

fn is_usable_cloud_file_name(name: &str, parent: Option<&str>, path_name: Option<&str>) -> bool {
    if name.trim().is_empty() || same_display_name(name, parent) {
        return false;
    }
    !(!name.contains('.') && same_display_name(name, path_name.map(before_last_dot)))
}

fn progress_fraction(value: f64) -> f32 {
    let normalized = if value > 1.0 { value / 100.0 } else { value };
    (normalized as f32).clamp(0.0, 1.0)
}

const PLAYABLE_VIDEO_EXTENSIONS: [&str; 18] = [
    "3g2", "3gp", "avi", "divx", "flv", "m2ts", "m4v", "mkv", "mov", "mp4", "mpeg", "mpg", "mts", "ogm", "ogv", "ts", "webm", "wmv",
];

fn is_playable_cloud_file(name: &str, mime_type: Option<&str>) -> bool {
    if mime_type.is_some_and(|m| m.to_lowercase().starts_with("video/")) {
        return true;
    }
    let extension = name.rsplit_once('.').map_or(String::new(), |(_, e)| e.to_lowercase());
    PLAYABLE_VIDEO_EXTENSIONS.contains(&extension.as_str())
}

// ---- Premiumize ----

pub struct PremiumizeCloudLibraryProviderApi {
    core: Arc<Core>,
}

fn is_error_status(status: Option<&str>) -> bool {
    status.is_some_and(|s| s.eq_ignore_ascii_case("error"))
}

#[async_trait]
impl CloudLibraryProviderApi for PremiumizeCloudLibraryProviderApi {
    fn provider(&self) -> DebridProvider {
        DebridProviders::premiumize()
    }

    async fn list_items(&self, api_key: &str) -> Result<Vec<CloudLibraryItem>, String> {
        let app = self.core.app();
        let response = app.debrid.premiumize_api_client.list_all_items(api_key).await.map_err(|e| e.to_string())?;
        let body = response.body;
        if !response.is_successful || is_error_status(body.as_ref().and_then(|b| b.status.as_deref())) {
            // Kotlin's IllegalStateException may carry a null message.
            return Err(body
                .and_then(|b| b.message.or(b.code))
                .or_else(|| Some(response.raw_body).filter(|r| !r.trim().is_empty()))
                .unwrap_or_default());
        }
        let provider = self.provider();
        Ok(premiumize_cloud_items_from_files(body.and_then(|b| b.files).unwrap_or_default(), &provider.id, &provider.display_name))
    }

    async fn resolve_playback(&self, api_key: &str, _item: &CloudLibraryItem, file: &CloudLibraryFile) -> CloudLibraryPlaybackResult {
        let Some(file_id) = file.id.clone().filter(|i| !i.trim().is_empty()) else {
            return CloudLibraryPlaybackResult::Failed { message: None };
        };
        let app = self.core.app();
        let response = match app.debrid.premiumize_api_client.item_details(api_key, &file_id).await {
            Ok(response) => response,
            Err(error) => return CloudLibraryPlaybackResult::Failed { message: Some(crate::core::log::redact(&error.to_string())) },
        };
        let body = response.body;
        if !response.is_successful || is_error_status(body.as_ref().and_then(|b| b.status.as_deref())) {
            return CloudLibraryPlaybackResult::Failed { message: body.and_then(|b| b.message.or(b.code)) };
        }
        let Some(body) = body else { return CloudLibraryPlaybackResult::Failed { message: None } };
        let Some(url) = body.link.filter(|l| !l.trim().is_empty()) else {
            return CloudLibraryPlaybackResult::Failed { message: None };
        };
        CloudLibraryPlaybackResult::Success {
            url,
            filename: body.name.filter(|n| !n.trim().is_empty()).or_else(|| Some(file.name.clone()).filter(|n| !n.trim().is_empty())),
            video_size_bytes: body.size.or(file.size_bytes),
        }
    }
}

/// Kotlin `premiumizeCloudItemsFromFiles`.
pub fn premiumize_cloud_items_from_files(
    files: Vec<PremiumizeCloudFileDto>,
    provider_id: &str,
    provider_name: &str,
) -> Vec<CloudLibraryItem> {
    // (item id, item name, files), in first-seen order like Kotlin groupBy.
    let mut groups: Vec<(String, String, Vec<CloudLibraryFile>)> = Vec::new();
    let mut index = std::collections::HashMap::new();
    for dto in files {
        let Some((item_id, item_name, file)) = premiumize_file(dto) else { continue };
        let at = *index.entry(item_id.clone()).or_insert_with(|| {
            groups.push((item_id, item_name, Vec::new()));
            groups.len() - 1
        });
        groups[at].2.push(file);
    }
    let mut items: Vec<CloudLibraryItem> = groups
        .into_iter()
        .map(|(id, name, mut files)| {
            files.sort_by_key(|f| (!f.playable, f.name.to_lowercase()));
            let sizes: Vec<i64> = files.iter().filter_map(|f| f.size_bytes).collect();
            CloudLibraryItem {
                provider_id: provider_id.to_string(),
                provider_name: provider_name.to_string(),
                id,
                r#type: CloudLibraryItemType::File,
                name,
                status: Some("Ready".to_string()),
                size_bytes: (!sizes.is_empty()).then(|| sizes.iter().sum()),
                progress_fraction: None,
                files,
            }
        })
        .collect();
    items.sort_by_key(|i| i.name.to_lowercase());
    items
}

fn premiumize_file(dto: PremiumizeCloudFileDto) -> Option<(String, String, CloudLibraryFile)> {
    let path = dto.path.as_deref().map(|p| p.trim().trim_matches('/')).filter(|p| !p.trim().is_empty()).map(str::to_string);
    let file_name = trimmed(&dto.name)
        .or_else(|| path.as_deref().map(path_basename).filter(|n| !n.trim().is_empty()).map(str::to_string))?;
    let file_id = trimmed(&dto.id);
    let playable = is_playable_cloud_file(&file_name, dto.mime_type.as_deref());
    let segments: Vec<&str> = path.as_deref().map(|p| p.split('/').map(str::trim).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
    let top = segments.first().copied();
    let root = segments.len() <= 1;
    let item_name = if root { file_name.clone() } else { top.map_or_else(|| file_name.clone(), str::to_string) };
    let item_id = if root {
        format!("file:{}", file_id.clone().or_else(|| path.clone()).unwrap_or_else(|| file_name.clone()))
    } else {
        format!("folder:{}", top.unwrap_or(&item_name))
    };
    let file = CloudLibraryFile {
        id: file_id,
        name: file_name,
        size_bytes: dto.size,
        mime_type: dto.mime_type,
        playable,
        playback_url: dto.link.filter(|l| playable && !l.trim().is_empty()),
    };
    Some((item_id, item_name, file))
}

// ---- repository ----

type ConnectionKeys = Vec<(String, u64)>;

pub struct CloudLibraryRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<CloudLibraryUiState>,
    loaded_connection_keys: Mutex<ConnectionKeys>,
}

impl CloudLibraryRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(CloudLibraryUiState::default()), loaded_connection_keys: Mutex::new(Vec::new()) }
    }

    fn app(&self) -> Arc<App> {
        self.core.app()
    }

    fn store(&self) -> CloudLibraryStore {
        let core = self.core.clone();
        CloudLibraryStore::new(
            Box::new(move || {
                let core = core.clone();
                async move {
                    let app = core.app();
                    app.debrid.debrid_settings_repository.ensure_loaded();
                    DebridProviders::configured_services(&app.debrid.debrid_settings_repository.snapshot())
                }
                .boxed()
            }),
            vec![
                Arc::new(TorboxCloudLibraryProviderApi { core: self.core.clone() }),
                Arc::new(PremiumizeCloudLibraryProviderApi { core: self.core.clone() }),
            ],
        )
    }

    /// Loads the debrid settings and says whether the cloud library is on.
    fn enabled(&self) -> bool {
        let app = self.app();
        app.debrid.debrid_settings_repository.ensure_loaded();
        app.debrid.debrid_settings_repository.snapshot().cloud_library_enabled
    }

    fn set_disabled(&self) {
        self.loaded_connection_keys.lock().clear();
        self.ui_state.set(CloudLibraryUiState { is_loaded: true, is_enabled: false, is_refreshing: false, providers: Vec::new() });
    }

    fn mark_refreshing(&self) {
        self.ui_state.update(|current| {
            let mut next = current.clone();
            next.is_enabled = true;
            next.is_refreshing = true;
            for provider in &mut next.providers {
                provider.is_loading = true;
                provider.error_message = None;
            }
            next
        });
    }

    pub fn ensure_loaded(&self) {
        if !self.enabled() {
            return self.refresh();
        }
        let (refreshing, loaded) = self.ui_state.with(|s| (s.is_refreshing, s.is_loaded));
        if refreshing {
            return;
        }
        if !loaded || self.connection_keys() != *self.loaded_connection_keys.lock() {
            self.refresh();
        }
    }

    /// Kotlin `fun refresh()` (launches the refresh).
    pub fn refresh(&self) {
        if !self.enabled() {
            return self.set_disabled();
        }
        self.mark_refreshing();
        let app = self.app();
        tokio::spawn(async move {
            let repo = &app.library.cloud_library_repository;
            let requested = repo.connection_keys();
            let refreshed = repo.store().refresh().await;
            if !app.debrid.debrid_settings_repository.snapshot().cloud_library_enabled {
                repo.ensure_loaded();
                return;
            }
            *repo.loaded_connection_keys.lock() = requested.clone();
            repo.ui_state.set(refreshed);
            // The profile or keys changed while loading: what arrived belongs to the old ones.
            if repo.connection_keys() != requested {
                repo.ui_state.set(CloudLibraryUiState::default());
                repo.refresh();
            }
        });
    }

    pub async fn find_playback_target_for_progress_result(&self, content_id: &str, video_id: &str) -> CloudLibraryPlaybackTargetLookupResult {
        if !self.enabled() {
            self.set_disabled();
            return CloudLibraryPlaybackTargetLookupResult::Disabled;
        }
        let mut provider_id = cloud_library_provider_id(Some(content_id));
        if provider_id.trim().is_empty() {
            provider_id = cloud_library_provider_id(Some(video_id));
        }
        let connected = self.connected_credentials();
        let has_id = !provider_id.trim().is_empty();
        if connected.is_empty() {
            return CloudLibraryPlaybackTargetLookupResult::NotConnected {
                provider_name: has_id.then(|| DebridProviders::display_name(Some(&provider_id))),
            };
        }
        if has_id && !connected.iter().any(|c| c.provider.id.eq_ignore_ascii_case(&provider_id)) {
            return CloudLibraryPlaybackTargetLookupResult::NotConnected {
                provider_name: Some(DebridProviders::display_name(Some(&provider_id))),
            };
        }
        if let Some(target) = self.ui_state.with(|s| find_playback_target_for_progress(s, content_id, video_id)) {
            return CloudLibraryPlaybackTargetLookupResult::Found { target };
        }
        self.mark_refreshing();
        let refreshed = self.store().refresh().await;
        *self.loaded_connection_keys.lock() = self.connection_keys();
        self.ui_state.set(refreshed.clone());
        match find_playback_target_for_progress(&refreshed, content_id, video_id) {
            Some(target) => CloudLibraryPlaybackTargetLookupResult::Found { target },
            None => CloudLibraryPlaybackTargetLookupResult::NotFound,
        }
    }

    pub async fn resolve_playback(&self, item: &CloudLibraryItem, file: &CloudLibraryFile) -> CloudLibraryPlaybackResult {
        if !self.enabled() {
            return CloudLibraryPlaybackResult::Failed { message: Some("Cloud library is disabled.".to_string()) };
        }
        let result = self.store().resolve_playback(item, file).await;
        if let CloudLibraryPlaybackResult::Success { url, .. } = &result {
            self.ui_state.update(|s| with_resolved_playback_url(s, item, file, url));
        }
        result
    }

    fn connected_credentials(&self) -> Vec<DebridServiceCredential> {
        let settings = self.app().debrid.debrid_settings_repository.snapshot();
        if !settings.cloud_library_enabled {
            return Vec::new();
        }
        DebridProviders::configured_services(&settings)
            .into_iter()
            .filter(|c| c.provider.supports(DebridProviderCapability::CloudLibrary))
            .collect()
    }

    fn connection_keys(&self) -> ConnectionKeys {
        let mut keys: ConnectionKeys = self
            .connected_credentials()
            .into_iter()
            .map(|c| {
                let mut hasher = DefaultHasher::new();
                c.api_key.hash(&mut hasher);
                (c.provider.id, hasher.finish())
            })
            .collect();
        keys.sort_by(|a, b| a.0.cmp(&b.0));
        keys
    }
}

/// Kotlin `CloudLibraryUiState.findPlaybackTargetForProgress`.
pub fn find_playback_target_for_progress(
    state: &CloudLibraryUiState,
    content_id: &str,
    video_id: &str,
) -> Option<CloudLibraryPlaybackTarget> {
    let content_id = content_id.trim();
    let video_id = video_id.trim();
    if content_id.is_empty() {
        return None;
    }
    let matching: Vec<CloudLibraryItem> = state.items().into_iter().filter(|i| i.stable_key() == content_id).collect();
    for item in &matching {
        if let Some(file) = item.playable_files().into_iter().find(|f| item.playback_video_id(f) == video_id) {
            return Some(CloudLibraryPlaybackTarget { item: item.clone(), file });
        }
    }
    let [item] = matching.as_slice() else { return None };
    let files = item.playable_files();
    let [file] = files.as_slice() else { return None };
    Some(CloudLibraryPlaybackTarget { item: item.clone(), file: file.clone() })
}

/// Kotlin `CloudLibraryUiState.withResolvedPlaybackUrl`.
pub fn with_resolved_playback_url(
    state: &CloudLibraryUiState,
    item: &CloudLibraryItem,
    file: &CloudLibraryFile,
    url: &str,
) -> CloudLibraryUiState {
    let url = url.trim();
    let mut next = state.clone();
    if url.is_empty() {
        return next;
    }
    let item_key = item.stable_key();
    let file_key = file.stable_key();
    for provider in next.providers.iter_mut().filter(|p| p.provider.id == item.provider_id) {
        for candidate in provider.items.iter_mut().filter(|i| i.stable_key() == item_key) {
            for candidate_file in candidate.files.iter_mut().filter(|f| f.stable_key() == file_key) {
                candidate_file.playback_url = Some(url.to_string());
            }
        }
    }
    next
}

/// Kotlin `CloudLibraryStoreTest`, `PremiumizeCloudLibraryProviderApiTest` and `TorboxCloudLibraryProviderApiTest`.
#[cfg(test)]
mod cloud_tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde_json::json;

    use super::*;
    use crate::debrid::DebridProviderAuthMethod;

    /// Kotlin `TorboxCloudLibraryFixtures`.
    const TORBOX_MYLIST: &str = r##"
        {
            "success": true,
            "error": null,
            "detail": "Torrent list retrieved successfully.",
            "data": [
                {
                    "id": 123456,
                    "auth_id": "user-uuid",
                    "server": 7,
                    "hash": "2c229180e129280a36ba7f3a22e2f5135a02a766",
                    "name": "Show.S01.1080p.WEB-DL",
                    "magnet": "magnet:?xt=urn:btih:2c229180e129280a36ba7f3a22e2f5135a02a766",
                    "size": 4294967296,
                    "active": false,
                    "created_at": "2026-03-08T21:21:28Z",
                    "updated_at": "2026-03-08T21:21:41Z",
                    "download_state": "completed",
                    "seeds": 12,
                    "peers": 3,
                    "ratio": 1.5,
                    "progress": 1,
                    "download_speed": 0,
                    "upload_speed": 0,
                    "eta": 0,
                    "torrent_file": true,
                    "expires_at": "2026-04-07T21:21:41Z",
                    "download_present": true,
                    "files": [
                        {
                            "id": 0,
                            "md5": null,
                            "hash": "2c229180e129280a36ba7f3a22e2f5135a02a766",
                            "name": "Show.S01.1080p.WEB-DL/Show.S01E01.1080p.WEB-DL.mkv",
                            "size": 2147483648,
                            "zipped": false,
                            "s3_path": "buckets/123456/Show.S01E01.1080p.WEB-DL.mkv",
                            "infected": false,
                            "mimetype": "video/x-matroska",
                            "short_name": "Show.S01E01.1080p.WEB-DL.mkv",
                            "absolute_path": "/completed/Show.S01.1080p.WEB-DL/Show.S01E01.1080p.WEB-DL.mkv",
                            "opensubtitles_hash": "abc"
                        },
                        {
                            "id": 1,
                            "md5": null,
                            "hash": "2c229180e129280a36ba7f3a22e2f5135a02a766",
                            "name": "Show.S01.1080p.WEB-DL/sample.txt",
                            "size": 1024,
                            "zipped": false,
                            "s3_path": "buckets/123456/sample.txt",
                            "infected": false,
                            "mimetype": "text/plain",
                            "short_name": "sample.txt",
                            "absolute_path": "/completed/Show.S01.1080p.WEB-DL/sample.txt",
                            "opensubtitles_hash": null
                        }
                    ],
                    "download_path": "123456",
                    "availability": 1,
                    "download_finished": true,
                    "tracker": null,
                    "total_uploaded": 0,
                    "total_downloaded": 4294967296,
                    "cached": true,
                    "owner": "user-uuid",
                    "seed_torrent": false,
                    "allow_zipped": true,
                    "long_term_seeding": false,
                    "tracker_message": null,
                    "cached_at": "2026-04-07T21:21:41Z",
                    "private": false,
                    "alternative_hashes": [],
                    "tags": []
                }
            ]
        }
    "##;

    struct FakeApi {
        provider: DebridProvider,
        items: Vec<CloudLibraryItem>,
        resolve_calls: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl CloudLibraryProviderApi for FakeApi {
        fn provider(&self) -> DebridProvider {
            self.provider.clone()
        }
        async fn list_items(&self, _api_key: &str) -> Result<Vec<CloudLibraryItem>, String> {
            Ok(self.items.clone())
        }
        async fn resolve_playback(&self, _api_key: &str, item: &CloudLibraryItem, file: &CloudLibraryFile) -> CloudLibraryPlaybackResult {
            self.resolve_calls.fetch_add(1, Ordering::SeqCst);
            CloudLibraryPlaybackResult::Success {
                url: format!("https://example.test/{}/{}", item.id, file.stable_key()),
                filename: None,
                video_size_bytes: None,
            }
        }
    }

    fn provider(id: &str, name: &str, capability: DebridProviderCapability) -> DebridProvider {
        DebridProvider {
            id: id.to_string(),
            display_name: name.to_string(),
            short_name: name.chars().take(1).collect(),
            visible_in_ui: true,
            auth_method: DebridProviderAuthMethod::ApiKey,
            capabilities: vec![capability],
        }
    }
    fn cloud_provider(id: &str, name: &str) -> DebridProvider {
        provider(id, name, DebridProviderCapability::CloudLibrary)
    }
    fn cloud_item(provider: &DebridProvider, id: &str) -> CloudLibraryItem {
        CloudLibraryItem {
            provider_id: provider.id.clone(),
            provider_name: provider.display_name.clone(),
            id: id.to_string(),
            r#type: CloudLibraryItemType::Torrent,
            name: id.to_string(),
            status: None,
            size_bytes: None,
            progress_fraction: None,
            files: vec![playable(&format!("file-{id}"), &format!("{id}.mkv"))],
        }
    }
    fn playable(id: &str, name: &str) -> CloudLibraryFile {
        CloudLibraryFile {
            id: Some(id.to_string()),
            name: name.to_string(),
            size_bytes: None,
            mime_type: None,
            playable: true,
            playback_url: None,
        }
    }
    fn store(credentials: Vec<(DebridProvider, &str)>, apis: Vec<Arc<FakeApi>>) -> CloudLibraryStore {
        let credentials: Vec<DebridServiceCredential> = credentials
            .into_iter()
            .map(|(provider, key)| DebridServiceCredential { provider, api_key: key.to_string() })
            .collect();
        CloudLibraryStore::new(
            Box::new(move || {
                let credentials = credentials.clone();
                async move { credentials }.boxed()
            }),
            apis.into_iter().map(|api| api as Arc<dyn CloudLibraryProviderApi>).collect(),
        )
    }
    fn api(provider: &DebridProvider, items: Vec<CloudLibraryItem>) -> Arc<FakeApi> {
        Arc::new(FakeApi { provider: provider.clone(), items, resolve_calls: Arc::default() })
    }
    fn state_with(provider: &DebridProvider, item: &CloudLibraryItem) -> CloudLibraryUiState {
        CloudLibraryUiState {
            is_loaded: true,
            providers: vec![CloudLibraryProviderState {
                provider: provider.clone(),
                is_loading: false,
                error_message: None,
                items: vec![item.clone()],
            }],
            ..Default::default()
        }
    }
    fn provider_ids(state: &CloudLibraryUiState) -> Vec<String> {
        state.providers.iter().map(|p| p.provider_id()).collect()
    }
    fn item_ids(state: &CloudLibraryUiState) -> Vec<String> {
        state.items().into_iter().map(|i| i.id).collect()
    }

    #[tokio::test]
    async fn refresh_aggregates_multiple_providers_without_provider_specific_assumptions() {
        let alpha = cloud_provider("alpha", "Alpha");
        let beta = cloud_provider("beta", "Beta");
        let store = store(
            vec![(alpha.clone(), "alpha-token"), (beta.clone(), "beta-token")],
            vec![api(&alpha, vec![cloud_item(&alpha, "one")]), api(&beta, vec![cloud_item(&beta, "two")])],
        );
        let state = store.refresh().await;
        assert!(state.is_loaded);
        assert_eq!(provider_ids(&state), ["alpha", "beta"]);
        assert_eq!(item_ids(&state), ["one", "two"]);
    }

    #[tokio::test]
    async fn refresh_ignores_connected_providers_without_cloud_library_capability() {
        let cloud = cloud_provider("cloud", "Cloud");
        let plain = provider("plain", "Plain", DebridProviderCapability::ClientResolve);
        let store = store(
            vec![(cloud.clone(), "cloud-token"), (plain, "plain-token")],
            vec![api(&cloud, vec![cloud_item(&cloud, "cloud-item")])],
        );
        let state = store.refresh().await;
        assert_eq!(provider_ids(&state), ["cloud"]);
        assert_eq!(item_ids(&state), ["cloud-item"]);
    }

    #[test]
    fn playback_target_lookup_matches_cloud_watch_progress_video_id() {
        let torbox = cloud_provider("torbox", "TorBox");
        let item = CloudLibraryItem {
            name: "Torrent".to_string(),
            files: vec![playable("7", "sample.mkv"), playable("8", "movie.mkv")],
            ..cloud_item(&torbox, "29773238")
        };
        let target = find_playback_target_for_progress(
            &state_with(&torbox, &item),
            "torbox:Torrent:29773238",
            "torbox:Torrent:29773238:8",
        )
        .expect("target");
        assert_eq!(target.item, item);
        assert_eq!(target.file.id.as_deref(), Some("8"));
    }

    #[test]
    fn playback_target_lookup_falls_back_to_single_playable_file() {
        let torbox = cloud_provider("torbox", "TorBox");
        let item = cloud_item(&torbox, "29773238");
        let key = item.stable_key();
        let target = find_playback_target_for_progress(&state_with(&torbox, &item), &key, &key).expect("target");
        assert_eq!(target.item, item);
        assert_eq!(vec![target.file], item.playable_files());
    }

    #[tokio::test]
    async fn resolve_playback_reuses_already_resolved_file_url() {
        let premiumize = cloud_provider("premiumize", "Premiumize");
        let fake = api(&premiumize, Vec::new());
        let store = store(vec![(premiumize.clone(), "token")], vec![fake.clone()]);
        let item = cloud_item(&premiumize, "ready");
        let file = CloudLibraryFile {
            playback_url: Some("https://cached.example/video.mkv".to_string()),
            ..item.playable_files()[0].clone()
        };
        match store.resolve_playback(&item, &file).await {
            CloudLibraryPlaybackResult::Success { url, .. } => assert_eq!(url, "https://cached.example/video.mkv"),
            other => panic!("not resolved: {other:?}"),
        }
        assert_eq!(fake.resolve_calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn resolved_playback_url_is_remembered_in_cloud_library_state() {
        let torbox = cloud_provider("torbox", "TorBox");
        let item = cloud_item(&torbox, "29773238");
        let file = item.playable_files()[0].clone();
        let updated = with_resolved_playback_url(&state_with(&torbox, &item), &item, &file, "https://resolved.example/movie.mkv");
        let target = find_playback_target_for_progress(&updated, &item.stable_key(), &item.playback_video_id(&file))
            .expect("target");
        assert_eq!(target.file.playback_url.as_deref(), Some("https://resolved.example/movie.mkv"));
    }

    #[test]
    fn provider_poster_urls_are_mapped_for_cloud_services() {
        assert_eq!(
            cloud_library_provider_poster_url(Some("torbox:Torrent:29773238")).as_deref(),
            Some(TorboxCloudLibraryPosterUrl)
        );
        assert_eq!(
            cloud_library_provider_poster_url(Some("cloud:premiumize")).as_deref(),
            Some(PremiumizeCloudLibraryPosterUrl)
        );
    }

    fn premiumize_items(files: Value) -> Vec<CloudLibraryItem> {
        let files: Vec<PremiumizeCloudFileDto> = serde_json::from_value(files).expect("files");
        premiumize_cloud_items_from_files(files, DebridProviders::PREMIUMIZE_ID, "Premiumize")
    }
    fn names(files: &[CloudLibraryFile]) -> Vec<&str> {
        files.iter().map(|f| f.name.as_str()).collect()
    }

    #[test]
    fn premiumize_groups_nested_files_by_top_level_folder_and_keeps_root_files_standalone() {
        let items = premiumize_items(json!([
            {"id": "e01", "name": "Show.S01E01.mkv", "path": "Show/Season 01/Show.S01E01.mkv", "size": 1000, "mime_type": "video/x-matroska", "link": "https://pm/e01"},
            {"id": "e02", "name": "Show.S01E02.mkv", "path": "Show/Season 01/Show.S01E02.mkv", "size": 2000, "mime_type": "video/x-matroska", "link": "https://pm/e02"},
            {"id": "movie", "name": "Movie.mp4", "path": "Movie.mp4", "size": 3000, "mime_type": "video/mp4", "link": "https://pm/movie"}
        ]));
        assert_eq!(items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["Movie.mp4", "Show"]);
        assert_eq!(items[0].r#type, CloudLibraryItemType::File);
        assert_eq!(names(&items[1].files), ["Show.S01E01.mkv", "Show.S01E02.mkv"]);
        assert_eq!(items[1].files[0].playback_url.as_deref(), Some("https://pm/e01"));
    }

    #[test]
    fn premiumize_marks_non_video_and_missing_fields_as_non_playable_without_dropping_valid_files() {
        let items = premiumize_items(json!([
            {"id": "notes", "name": "notes.txt", "path": "Pack/notes.txt", "size": 100},
            {"id": "video", "name": "video.avi", "path": "Pack/video.avi", "size": 200},
            {"id": "missing", "size": 300}
        ]));
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].files.len(), 2);
        let file = |name: &str| items[0].files.iter().find(|f| f.name == name).expect("file");
        assert!(!file("notes.txt").playable);
        assert!(file("video.avi").playable);
    }

    fn map_torbox(dto: Value, r#type: CloudLibraryItemType) -> Option<CloudLibraryItem> {
        torbox_item(serde_json::from_value(dto).expect("dto"), "torbox", "Torbox", r#type)
    }

    #[test]
    fn torbox_maps_torrent_dto_with_status_progress_size_and_playable_files() {
        let item = map_torbox(
            json!({"id": 42, "name": "Movie Pack", "status": "completed", "progress": 75.0, "size": 1024,
                "files": [{"id": 8, "name": "movie.mkv", "mimetype": "video/x-matroska", "size": 512}]}),
            CloudLibraryItemType::Torrent,
        )
        .expect("item");
        assert_eq!(item.id, "42");
        assert_eq!(item.r#type, CloudLibraryItemType::Torrent);
        assert_eq!(item.status.as_deref(), Some("completed"));
        assert_eq!(item.progress_fraction, Some(0.75));
        assert_eq!(item.size_bytes, Some(1024));
        assert_eq!(item.files.iter().map(|f| f.id.as_deref()).collect::<Vec<_>>(), [Some("8")]);
        assert!(item.files[0].playable);
    }

    #[test]
    fn torbox_mapping_falls_back_to_hash_and_file_absolute_path() {
        let item = map_torbox(
            json!({"hash": "abc123", "files": [{"id": "file-1", "absolute_path": "/downloads/show.mp4", "size": 256}]}),
            CloudLibraryItemType::Usenet,
        )
        .expect("item");
        assert_eq!(item.id, "abc123");
        assert_eq!(item.name, "abc123");
        assert_eq!(names(&item.files), ["show.mp4"]);
        assert!(item.files[0].playable);
    }

    #[test]
    fn torbox_mapping_prefers_absolute_path_basename_when_file_name_repeats_pack_name() {
        let item = map_torbox(
            json!({"id": 44, "name": "The Rookie S01", "files": [
                {"id": 1, "name": "The Rookie S01", "absolute_path": "/The Rookie S01/The.Rookie.S01E01.1080p.WEB-DL.mkv", "mimetype": "video/x-matroska"},
                {"id": 2, "short_name": "The Rookie S01", "absolute_path": "/The Rookie S01/The.Rookie.S01E02.1080p.WEB-DL.mkv", "mimetype": "video/x-matroska"}
            ]}),
            CloudLibraryItemType::Torrent,
        )
        .expect("item");
        assert_eq!(
            names(&item.playable_files()),
            ["The.Rookie.S01E01.1080p.WEB-DL.mkv", "The.Rookie.S01E02.1080p.WEB-DL.mkv"]
        );
    }

    #[test]
    fn torbox_mapping_prefers_short_name_when_file_name_is_a_relative_pack_path() {
        let pack = "From.The.Earth.To.The.Moon.1998.S01.2160p.MAX.WEB-DL.x265.10bit.HDR.TrueHD.7.1.Atmos-FLUX[rartv]";
        let folder = "From.The.Earth.To.The.Moon.S01.2160p.MAX.WEB-DL.x265.10bit.HDR.TrueHD.7.1.Atmos-FLUX[rartv]";
        let episode = "From.The.Earth.To.The.Moon.S01E01.2160p.MAX.WEB-DL.TrueHD.Atmos.7.1.HDR.DV.HEVC-FLUX.mkv";
        let item = map_torbox(
            json!({"id": 29556645, "name": pack, "files": [{
                "id": 1,
                "name": format!("{folder}/{episode}"),
                "short_name": episode,
                "absolute_path": format!("/completed/2c229180e129280a36ba7f3a22e2f5135a02a766/{pack}/{episode}"),
                "mimetype": "video/x-matroska"
            }]}),
            CloudLibraryItemType::Torrent,
        )
        .expect("item");
        assert_eq!(names(&item.playable_files()), [episode]);
    }

    #[test]
    fn torbox_mapping_handles_missing_item_ids_and_empty_file_lists() {
        assert!(map_torbox(json!({"name": "No ID"}), CloudLibraryItemType::WebDownload).is_none());
        let item =
            map_torbox(json!({"id": 7, "name": "Empty", "files": []}), CloudLibraryItemType::WebDownload).expect("item");
        assert!(item.files.is_empty());
        assert!(item.playable_files().is_empty());
    }

    #[test]
    fn torbox_mapping_keeps_non_playable_files_but_excludes_them_from_playable_files() {
        let item = map_torbox(
            json!({"id": 9, "name": "Mixed", "files": [
                {"id": 1, "name": "readme.txt", "mimetype": "text/plain"},
                {"name": "missing-id.mkv", "mimetype": "video/x-matroska"}
            ]}),
            CloudLibraryItemType::Torrent,
        )
        .expect("item");
        assert_eq!(item.files.len(), 2);
        assert!(!item.files[0].playable);
        assert!(!item.files[1].playable);
        assert!(item.playable_files().is_empty());
    }

    fn mylist(status: u16, raw: &str) -> Result<Vec<CloudLibraryItem>, String> {
        let response = DebridApiResponse::new(status, serde_json::from_str(raw).ok(), raw.to_string());
        to_cloud_library_items(response, "torbox", "Torbox", CloudLibraryItemType::Torrent)
    }

    #[test]
    fn torbox_decodes_real_mylist_payload_and_maps_playable_items() {
        let items = mylist(200, TORBOX_MYLIST).expect("items");
        assert_eq!(items.len(), 1);
        let item = &items[0];
        assert_eq!(item.id, "123456");
        assert_eq!(item.name, "Show.S01.1080p.WEB-DL");
        assert_eq!(item.status.as_deref(), Some("completed"));
        assert_eq!(item.progress_fraction, Some(1.0));
        assert_eq!(names(&item.playable_files()), ["Show.S01E01.1080p.WEB-DL.mkv"]);
    }

    #[test]
    fn torbox_truncated_mylist_payload_surfaces_an_error_instead_of_an_empty_library() {
        let truncated = format!("{}\n...[truncated]", &TORBOX_MYLIST[..TORBOX_MYLIST.len() / 2]);
        assert!(serde_json::from_str::<Value>(&truncated).is_err());
        assert!(mylist(200, &truncated).is_err());
    }

    #[test]
    fn torbox_error_envelope_surfaces_detail_message() {
        let payload = r#"{"success":false,"error":"BAD_TOKEN","detail":"Your token is invalid or has expired.","data":null}"#;
        assert_eq!(mylist(403, payload), Err("Your token is invalid or has expired.".to_string()));
    }
}
