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
