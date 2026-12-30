//! Port of AddonSubtitleLoader.kt, SubtitleRepository.kt, SubtitleForwarder.kt, VideoHashComputation(.desktop).kt,
//! PlayerStartupSubtitles.kt and SubtitleCacheProvider(.desktop).kt.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use futures::stream::{FuturesUnordered, StreamExt};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::task::JoinHandle;

use crate::content::{build_addon_resource_url, enabled_addons, encode_addon_path_segment, AddonResource};
use crate::core::{Core, StateFlow};
use crate::servers::ServerItemRef;
use crate::streams::{StreamBehaviorHints, StreamSubtitle};

use super::external_player_platform::SubtitleInput;
use super::player_language_preferences::{
    language_label_for_code, language_matches_preference, normalize_language_code,
    resolve_preferred_subtitle_language_targets, DeviceLanguagePreferences,
};
use super::subtitle_audio_models::AddonSubtitle;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleAddonRequest {
    pub url: String,
    pub addon_id: String,
    pub addon_name: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SubtitleRequestExtras {
    pub filename: Option<String>,
    pub video_size: Option<i64>,
    pub video_hash: Option<String>,
}

fn non_blank(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|v| !v.is_empty())
}

impl SubtitleRequestExtras {
    pub fn to_path_segment(&self) -> Option<String> {
        let mut parts = Vec::new();
        if let Some(hash) = non_blank(self.video_hash.as_deref()) {
            parts.push(format!("videoHash={}", encode_addon_path_segment(hash)));
        }
        if let Some(size) = self.video_size.filter(|s| *s > 0) {
            parts.push(format!("videoSize={size}"));
        }
        if let Some(name) = non_blank(self.filename.as_deref()) {
            parts.push(format!("filename={}", encode_addon_path_segment(name)));
        }
        (!parts.is_empty()).then(|| parts.join("&"))
    }

    /// Extras from stream behavior hints, with a filename fallback taken from the playback URL.
    pub fn from(hints: &StreamBehaviorHints, source_url: Option<&str>) -> Option<SubtitleRequestExtras> {
        let filename = hints.filename.clone().or_else(|| {
            let path = source_url?.split('?').next()?;
            let name = path.rsplit('/').next()?;
            (!name.trim().is_empty() && name.contains('.')).then(|| name.to_string())
        });
        let extras = SubtitleRequestExtras {
            filename,
            video_size: hints.video_size,
            video_hash: hints.video_hash.clone(),
        };
        extras.to_path_segment().is_some().then_some(extras)
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SubtitleLoadingProgress {
    pub total: i32,
    pub completed: i32,
    pub addon_name: Option<String>,
}

fn canonical_subtitle_type(type_: &str) -> String {
    if type_.eq_ignore_ascii_case("tv") {
        "series".to_string()
    } else {
        type_.to_lowercase()
    }
}

fn supports_subtitle_type(resource: &AddonResource, type_: &str, video_id: &str) -> bool {
    let canonical = canonical_subtitle_type(type_);
    let type_matches = resource.types.is_empty()
        || resource.types.iter().any(|t| canonical_subtitle_type(t).eq_ignore_ascii_case(&canonical));
    type_matches && (resource.id_prefixes.is_empty() || resource.id_prefixes.iter().any(|p| video_id.starts_with(p.as_str())))
}

pub fn build_subtitle_request_url(
    manifest_url: &str,
    type_: &str,
    video_id: &str,
    extras: Option<&SubtitleRequestExtras>,
) -> String {
    let segment = extras.and_then(SubtitleRequestExtras::to_path_segment);
    build_addon_resource_url(manifest_url, "subtitles", &canonical_subtitle_type(type_), video_id, segment.as_deref())
}

/// Kotlin `addonSubtitleRequests` (`core` reaches the installed add-ons).
pub fn addon_subtitle_requests(
    core: &Core,
    type_: &str,
    video_id: &str,
    extras: Option<&SubtitleRequestExtras>,
) -> Vec<SubtitleAddonRequest> {
    if ServerItemRef::is_server_id(Some(video_id)) {
        return Vec::new();
    }
    let request_type = canonical_subtitle_type(type_);
    let addons = core.app().content.addon_repository.ui_state.value().addons;
    enabled_addons(&addons)
        .iter()
        .filter_map(|addon| {
            let manifest = addon.manifest.as_ref()?;
            let supported = manifest.resources.iter().any(|resource| {
                (resource.name.eq_ignore_ascii_case("subtitles") || resource.name.eq_ignore_ascii_case("subtitle"))
                    && supports_subtitle_type(resource, &request_type, video_id)
            });
            supported.then(|| SubtitleAddonRequest {
                url: build_subtitle_request_url(&manifest.transport_url, &request_type, video_id, extras),
                addon_id: manifest.id.clone(),
                addon_name: addon.display_title(),
            })
        })
        .collect()
}

/// Kotlin `loadAddonSubtitles`: every add-on at once, 10 s each, results in request order.
pub async fn load_addon_subtitles(
    core: &Core,
    requests: &[SubtitleAddonRequest],
    on_loaded: impl Fn(&SubtitleAddonRequest, &[AddonSubtitle]),
) -> Vec<AddonSubtitle> {
    let mut pending: FuturesUnordered<_> = requests
        .iter()
        .enumerate()
        .map(|(index, request)| async move {
            let subtitles = tokio::time::timeout(Duration::from_secs(10), async {
                let text = crate::content::addon_platform::fetch_addon_response_text(core, &request.url, false).await?;
                parse_addon_subtitles(&text, request)
            })
            .await
            .ok()
            .and_then(|result| result.ok())
            .unwrap_or_default();
            (index, request, subtitles)
        })
        .collect();
    let mut results: Vec<Vec<AddonSubtitle>> = vec![Vec::new(); requests.len()];
    while let Some((index, request, subtitles)) = pending.next().await {
        on_loaded(request, &subtitles);
        results[index] = subtitles;
    }
    results.into_iter().flatten().collect()
}

fn string_value(object: &serde_json::Map<String, Value>, name: &str) -> Option<String> {
    let text = match object.get(name)? {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => return None,
    };
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

fn parse_addon_subtitles(response: &str, request: &SubtitleAddonRequest) -> anyhow::Result<Vec<AddonSubtitle>> {
    let root: Value = serde_json::from_str(response)?;
    let root = root.as_object().ok_or_else(|| anyhow::anyhow!("not a JSON object"))?;
    let subtitles = match root.get("subtitles") {
        None => &[][..],
        Some(Value::Array(list)) => list.as_slice(),
        Some(_) => anyhow::bail!("subtitles is not an array"),
    };
    Ok(subtitles
        .iter()
        .enumerate()
        .filter_map(|(index, element)| {
            let object = element.as_object()?;
            let url = string_value(object, "url")?;
            let language = ["lang", "language", "languageCode", "locale", "label"]
                .iter()
                .find_map(|key| string_value(object, key))
                .unwrap_or_else(|| "unknown".to_string());
            let provided_id = string_value(object, "id");
            Some(AddonSubtitle {
                id: provided_id.clone().unwrap_or_else(|| format!("{}_{index}", request.addon_id)),
                language: normalize_language_code(Some(&language)).unwrap_or_else(|| language.clone()),
                display: format!("{} ({})", language_label_for_code(Some(&language)), request.addon_name),
                addon_name: Some(request.addon_name.clone()),
                is_selected: false,
                label: provided_id.filter(|id| *id != language && *id != url),
                title: string_value(object, "label"),
                url,
            })
        })
        .collect())
}

pub fn is_local_subtitle_uri(uri: &str) -> bool {
    let trimmed = uri.trim();
    let scheme = trimmed.split_once(':').map(|(s, _)| s).unwrap_or("").to_lowercase();
    matches!(scheme.as_str(), "file" | "content" | "android.resource")
        || (!trimmed.contains(':') && trimmed.starts_with('/'))
}

/// Kotlin `StreamSubtitle.toAddonSubtitle()`.
pub fn to_addon_subtitle(subtitle: &StreamSubtitle) -> AddonSubtitle {
    AddonSubtitle {
        id: subtitle.url.clone(),
        url: subtitle.url.clone(),
        language: subtitle.language.clone(),
        display: subtitle
            .name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| subtitle.language.clone()),
        addon_name: subtitle.name.clone(),
        is_selected: false,
        label: None,
        title: None,
    }
}

pub fn merge_stream_and_addon_subtitles(
    addon_subtitles: &[AddonSubtitle],
    stream_subtitles: &[StreamSubtitle],
) -> Vec<AddonSubtitle> {
    let remote: Vec<AddonSubtitle> = stream_subtitles
        .iter()
        .filter(|s| !is_local_subtitle_uri(&s.url))
        .map(to_addon_subtitle)
        .collect();
    if remote.is_empty() {
        return addon_subtitles.to_vec();
    }
    let mut seen = HashSet::new();
    remote
        .into_iter()
        .chain(addon_subtitles.iter().cloned())
        .filter(|s| seen.insert(format!("{}|{}", s.id, s.url)))
        .collect()
}

const HASH_CHUNK_SIZE: i64 = 65_536;
const HASH_TIMEOUT: Duration = Duration::from_secs(5);

/// Kotlin `computeVideoHash` (OpenSubtitles hash): (hash, file size).
pub async fn compute_video_hash(core: &Core, url: &str, headers: &HashMap<String, String>) -> Option<(String, i64)> {
    let file_size = content_length(core, url, headers).await?;
    if file_size < HASH_CHUNK_SIZE * 2 {
        return None;
    }
    let head = chunk_sum(core, url, headers, 0).await?;
    let tail = chunk_sum(core, url, headers, file_size - HASH_CHUNK_SIZE).await?;
    let hash = (file_size as u64).wrapping_add(head).wrapping_add(tail);
    Some((format!("{hash:016x}"), file_size))
}

async fn content_length(core: &Core, url: &str, headers: &HashMap<String, String>) -> Option<i64> {
    let mut request = core.http.raw_following().head(url).timeout(HASH_TIMEOUT);
    for (name, value) in headers {
        request = request.header(name.as_str(), value.as_str());
    }
    let response = request.send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok());
    if header("accept-ranges").is_some_and(|v| v.eq_ignore_ascii_case("none")) {
        return None;
    }
    header("content-length")?.parse::<i64>().ok().filter(|n| *n > 0)
}

async fn chunk_sum(core: &Core, url: &str, headers: &HashMap<String, String>, offset: i64) -> Option<u64> {
    let mut request = core.http.raw_following().get(url).timeout(HASH_TIMEOUT);
    for (name, value) in headers {
        if !name.eq_ignore_ascii_case("range") {
            request = request.header(name.as_str(), value.as_str());
        }
    }
    request = request.header("Range", format!("bytes={offset}-{}", offset + HASH_CHUNK_SIZE - 1));
    let response = request.send().await.ok()?;
    if response.status().as_u16() != 206 {
        return None;
    }
    let mut body = response.bytes_stream();
    let mut bytes = Vec::with_capacity(HASH_CHUNK_SIZE as usize);
    while bytes.len() < HASH_CHUNK_SIZE as usize {
        bytes.extend_from_slice(&body.next().await?.ok()?);
    }
    Some(
        bytes[..HASH_CHUNK_SIZE as usize]
            .chunks_exact(8)
            .filter_map(|c| c.try_into().ok())
            .fold(0u64, |sum, c| sum.wrapping_add(u64::from_le_bytes(c))),
    )
}

#[derive(Default)]
struct ActiveFetch {
    generation: u64,
    job: Option<JoinHandle<()>>,
}

/// Kotlin `object SubtitleRepository`.
pub struct SubtitleRepository {
    core: Arc<Core>,
    pub addon_subtitles: StateFlow<Vec<AddonSubtitle>>,
    pub is_loading: StateFlow<bool>,
    pub loading_progress: StateFlow<Option<SubtitleLoadingProgress>>,
    active: Arc<Mutex<ActiveFetch>>,
}

/// What a running fetch writes to; writes stop once a newer fetch or `clear` took over.
struct FetchTarget {
    active: Arc<Mutex<ActiveFetch>>,
    generation: u64,
    addon_subtitles: StateFlow<Vec<AddonSubtitle>>,
    is_loading: StateFlow<bool>,
    loading_progress: StateFlow<Option<SubtitleLoadingProgress>>,
}

impl FetchTarget {
    fn publish(&self, write: impl FnOnce(&Self)) {
        let active = self.active.lock();
        if active.generation == self.generation {
            write(self);
        }
    }

    async fn load(&self, core: &Core, type_: &str, video_id: &str, extras: Option<&SubtitleRequestExtras>) {
        let requests = addon_subtitle_requests(core, type_, video_id, extras);
        if requests.is_empty() {
            self.publish(|t| t.is_loading.set(false));
            return;
        }
        self.publish(|t| {
            t.loading_progress.set(Some(SubtitleLoadingProgress {
                total: requests.len() as i32,
                completed: 0,
                addon_name: None,
            }))
        });
        let mut order: HashMap<String, usize> = HashMap::new();
        for request in &requests {
            let next = order.len();
            order.entry(request.addon_name.clone()).or_insert(next);
        }
        let ordered = load_addon_subtitles(core, &requests, |request, subtitles| {
            self.publish(|t| {
                t.addon_subtitles.update(|current| {
                    let mut all: Vec<AddonSubtitle> = current.iter().chain(subtitles).cloned().collect();
                    all.sort_by_key(|s| {
                        s.addon_name.as_ref().and_then(|n| order.get(n)).copied().unwrap_or(usize::MAX)
                    });
                    all
                });
                t.loading_progress.update(|progress| {
                    progress.clone().map(|p| SubtitleLoadingProgress {
                        completed: p.completed + 1,
                        addon_name: Some(request.addon_name.clone()),
                        ..p
                    })
                });
            });
        })
        .await;
        self.publish(|t| {
            t.addon_subtitles.set(ordered);
            t.is_loading.set(false);
        });
    }
}

impl SubtitleRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            addon_subtitles: StateFlow::new(Vec::new()),
            is_loading: StateFlow::new(false),
            loading_progress: StateFlow::new(None),
            active: Arc::new(Mutex::new(ActiveFetch::default())),
        }
    }

    pub fn fetch_addon_subtitles(&self, type_: &str, video_id: &str, extras: Option<SubtitleRequestExtras>) {
        let (type_, video_id) = (type_.to_string(), video_id.to_string());
        self.start_fetch(move |core, target| async move {
            target.load(&core, &type_, &video_id, extras.as_ref()).await;
        });
    }

    /// Like `fetch_addon_subtitles`, but computes the video hash first.
    pub fn fetch_addon_subtitles_with_hash_computation(
        &self,
        type_: &str,
        video_id: &str,
        extras: Option<SubtitleRequestExtras>,
        source_url: &str,
        source_headers: HashMap<String, String>,
        on_extras_updated: Box<dyn Fn(SubtitleRequestExtras) + Send + Sync>,
    ) {
        let (type_, video_id, source_url) = (type_.to_string(), video_id.to_string(), source_url.to_string());
        self.start_fetch(move |core, target| async move {
            let enriched = match compute_video_hash(&core, &source_url, &source_headers).await {
                Some((hash, file_size)) => {
                    let mut updated = extras.clone().unwrap_or_default();
                    updated.video_hash = Some(hash);
                    updated.video_size = updated.video_size.or(Some(file_size));
                    on_extras_updated(updated.clone());
                    Some(updated)
                }
                None => extras,
            };
            target.load(&core, &type_, &video_id, enriched.as_ref()).await;
        });
    }

    pub fn clear(&self) {
        let mut active = self.active.lock();
        active.generation += 1;
        if let Some(job) = active.job.take() {
            job.abort();
        }
        self.loading_progress.set(None);
        self.addon_subtitles.set(Vec::new());
        self.is_loading.set(false);
    }

    fn start_fetch<F, Fut>(&self, load: F)
    where
        F: FnOnce(Arc<Core>, FetchTarget) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        let mut active = self.active.lock();
        active.generation += 1;
        if let Some(job) = active.job.take() {
            job.abort();
        }
        self.loading_progress.set(None);
        // Set before returning, so a caller waiting for the fetch never sees it as already over.
        self.is_loading.set(true);
        self.addon_subtitles.set(Vec::new());
        let target = FetchTarget {
            active: self.active.clone(),
            generation: active.generation,
            addon_subtitles: self.addon_subtitles.clone(),
            is_loading: self.is_loading.clone(),
            loading_progress: self.loading_progress.clone(),
        };
        active.job = Some(tokio::spawn(load(self.core.clone(), target)));
    }
}

/// Kotlin `object SubtitleForwarder`.
pub struct SubtitleForwarder {
    core: Arc<Core>,
}

impl SubtitleForwarder {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    /// Add-on subtitles in the preferred languages; an add-on that never answers only costs `timeout_ms`.
    pub async fn fetch_for_external_player(
        &self,
        type_: &str,
        video_id: &str,
        preferred_language: &str,
        secondary_language: Option<&str>,
        extras: Option<SubtitleRequestExtras>,
        timeout_ms: i64,
    ) -> Option<Vec<SubtitleInput>> {
        let app = self.core.app();
        let repository = &app.player_settings.subtitle_repository;
        repository.fetch_addon_subtitles(type_, video_id, extras);
        let mut loading = repository.is_loading.subscribe();
        let _ = tokio::time::timeout(Duration::from_millis(timeout_ms.max(0) as u64), async {
            tokio::time::sleep(Duration::from_millis(50)).await;
            while repository.is_loading.value() {
                if loading.changed().await.is_err() {
                    break;
                }
            }
        })
        .await;
        let targets = forwarded_subtitle_languages(preferred_language, secondary_language);
        Some(
            repository
                .addon_subtitles
                .value()
                .into_iter()
                .filter(|s| targets.iter().any(|t| language_matches_preference(Some(&s.language), t)))
                .map(|s| SubtitleInput { url: s.url, name: s.display, lang: s.language })
                .collect(),
        )
    }
}

/// The languages to forward, with "Device language" turned into the device's own.
pub fn forwarded_subtitle_languages(preferred_language: &str, secondary_language: Option<&str>) -> Vec<String> {
    resolve_preferred_subtitle_language_targets(
        preferred_language,
        secondary_language,
        &DeviceLanguagePreferences::preferred_language_codes(),
    )
}

/// Kotlin `DesktopSubtitleFileCache.resolve` for a web link: download once into `<cache>/subtitle-files`.
/// DesktopSubtitleFileCache.resolve: the subtitle at `url` as a cached local file.
pub async fn resolve_subtitle_file(
    core: &Core,
    url: &str,
    headers: &std::collections::HashMap<String, String>,
) -> Option<std::path::PathBuf> {
    let directory = core.storage.cache_dir().join("subtitle-files");
    let path = url.split('?').next()?.split('#').next()?;
    let extension = path
        .rsplit_once('.')
        .map(|(_, e)| e)
        .filter(|e| !e.is_empty() && e.chars().count() <= 5 && e.chars().all(char::is_alphanumeric))
        .unwrap_or("srt");
    let target = directory.join(format!("{}.{extension}", hex::encode(Sha256::digest(url.as_bytes()))));
    if std::fs::metadata(&target).is_ok_and(|m| m.is_file() && m.len() > 0) {
        return Some(target);
    }
    let mut request = core.http.raw_following().get(url).timeout(Duration::from_secs(25));
    if !headers.keys().any(|k| k.eq_ignore_ascii_case("User-Agent")) {
        request = request.header("User-Agent", "Nuvio/1.0");
    }
    for (name, value) in headers {
        request = request.header(name.as_str(), value.as_str());
    }
    let response = request.send().await.ok()?;
    if !response.status().is_success() {
        return None;
    }
    let bytes = response.bytes().await.ok()?;
    std::fs::create_dir_all(&directory).ok()?;
    let pending = directory.join(format!("subtitle-{}.part", uuid::Uuid::new_v4()));
    let saved = std::fs::write(&pending, &bytes).and_then(|()| std::fs::rename(&pending, &target));
    let _ = std::fs::remove_file(&pending);
    saved.ok().map(|()| target)
}

/// Kotlin `SubtitleCacheProvider` (desktop actual): external players are only given files.
pub struct SubtitleCacheProvider {
    core: Arc<Core>,
}

impl SubtitleCacheProvider {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core }
    }

    pub async fn cache_for_external_player(&self, subtitles: Vec<SubtitleInput>) -> Option<Vec<SubtitleInput>> {
        let cached = futures::future::join_all(subtitles.into_iter().map(|subtitle| async move {
            let lower = subtitle.url.to_lowercase();
            if !lower.starts_with("http://") && !lower.starts_with("https://") {
                return Some(subtitle);
            }
            let file = resolve_subtitle_file(&self.core, &subtitle.url, &Default::default()).await?;
            let uri = url::Url::from_file_path(&file).ok()?;
            Some(SubtitleInput { url: uri.to_string(), ..subtitle })
        }))
        .await;
        let cached: Vec<SubtitleInput> = cached.into_iter().flatten().collect();
        (!cached.is_empty()).then_some(cached)
    }
}
