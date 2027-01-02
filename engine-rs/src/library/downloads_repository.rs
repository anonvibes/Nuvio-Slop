//! DownloadsRepository.kt + DownloadsStorage(.desktop).

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;
use tokio::task::AbortHandle;

use crate::app::App;
use crate::core::{storage::profile_key, time::now_millis as now, Core, StateFlow};
use crate::player_settings::{addon_subtitle_requests, SubtitleRequestExtras};
use crate::streams::StreamItem;

use super::download_subtitles::{needs_preparation, prepare, remove_download_subtitles, sanitize_download_headers};
use super::downloads_models::{DownloadEnqueueResult, DownloadItem, DownloadStatus, DownloadsUiState};
use super::downloads_platform_downloader as platform;

const MAX_DOWNLOAD_ATTEMPTS: u32 = 3;
const STORE: &str = "nuvio_downloads";

#[derive(Default)]
struct Inner {
    active_handles: HashMap<String, platform::DownloadsTaskHandle>,
    has_loaded: bool,
    // The profile the list in memory belongs to; the active one changes before the list is reloaded.
    loaded_profile_id: i32,
    next_download_ordinal: i64,
    /// Running subtitle saves by download id. One that is no longer listed here writes nothing more.
    subtitle_jobs: HashMap<String, (u64, AbortHandle)>,
    next_subtitle_job: u64,
}

impl Inner {
    fn cancel_all(&mut self) {
        for (_, handle) in self.active_handles.drain() {
            handle.cancel();
        }
        for (_, (_, job)) in self.subtitle_jobs.drain() {
            job.abort();
        }
    }
}

pub struct DownloadsRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<DownloadsUiState>,
    inner: Mutex<Inner>,
    /// How many downloads save their subtitles at the same time.
    subtitle_turns: Semaphore,
}

impl DownloadsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            ui_state: StateFlow::new(DownloadsUiState::default()),
            inner: Mutex::new(Inner::default()),
            subtitle_turns: Semaphore::new(2),
        }
    }

    fn app(&self) -> Arc<App> {
        self.core.app()
    }

    pub fn downloads_dir(&self) -> PathBuf {
        let dir = self.core.storage.root_dir().join("downloads");
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    fn items(&self) -> Vec<DownloadItem> {
        self.ui_state.with(|s| s.items.clone())
    }

    fn item(&self, id: &str) -> Option<DownloadItem> {
        self.ui_state.with(|s| s.items.iter().find(|i| i.id == id).cloned())
    }

    pub fn ensure_loaded(&self) {
        if !self.inner.lock().has_loaded {
            self.load_from_disk();
        }
    }

    pub fn on_profile_changed(&self) {
        self.load_from_disk();
    }

    pub fn clear_local_state(&self) {
        let mut inner = self.inner.lock();
        inner.cancel_all();
        inner.has_loaded = false;
        self.ui_state.set(DownloadsUiState::default());
    }

    pub fn find_playable_download_by_video_id(&self, video_id: Option<&str>) -> Option<DownloadItem> {
        self.ensure_loaded();
        let video_id = video_id.unwrap_or_default().trim();
        if video_id.is_empty() {
            return None;
        }
        self.items().into_iter().find(|i| i.video_id == video_id && self.has_playable_local_file(i))
    }

    /// Kotlin defaults: seasonNumber/episodeNumber/videoId = null.
    pub fn find_playable_download(
        &self,
        parent_meta_id: &str,
        season_number: Option<i32>,
        episode_number: Option<i32>,
        video_id: Option<&str>,
    ) -> Option<DownloadItem> {
        self.ensure_loaded();
        let items = self.items();
        let parent = parent_meta_id.trim();
        if let Some(found) = self.find_playable_download_by_video_id(video_id) {
            return Some(found);
        }
        let (season, episode) = match (season_number, episode_number) {
            (Some(s), Some(e)) => (Some(s), Some(e)),
            _ => (None, None),
        };
        items.into_iter().find(|i| {
            i.parent_meta_id == parent && i.season_number == season && i.episode_number == episode && self.has_playable_local_file(i)
        })
    }

    pub fn playable_local_file_uri(&self, item: &DownloadItem) -> Option<String> {
        self.ensure_loaded();
        if item.status != DownloadStatus::Completed {
            return None;
        }
        let resolved = platform::resolve_local_file_uri(&self.downloads_dir(), item.local_file_uri.as_deref(), &item.file_name)?;
        if item.local_file_uri.as_deref() != Some(&resolved) {
            self.mutate_item(&item.id, |current| {
                if current.file_name == item.file_name {
                    current.local_file_uri = Some(resolved.clone());
                    current.updated_at_epoch_ms = now();
                }
            });
        }
        Some(resolved)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn enqueue_from_stream(
        &self,
        content_type: &str,
        video_id: &str,
        parent_meta_id: &str,
        parent_meta_type: &str,
        title: &str,
        logo: Option<&str>,
        poster: Option<&str>,
        background: Option<&str>,
        season_number: Option<i32>,
        episode_number: Option<i32>,
        episode_title: Option<&str>,
        episode_thumbnail: Option<&str>,
        stream: &StreamItem,
    ) -> DownloadEnqueueResult {
        self.ensure_loaded();

        let Some(source_url) = stream.playable_direct_url().map(|u| u.trim().to_string()).filter(|u| !u.is_empty()) else {
            return DownloadEnqueueResult::MissingUrl;
        };
        // A ClearKey file would be stored encrypted, with no keys to play it back.
        if !is_supported_download_url(&source_url) || stream.behavior_hints.clear_keys.is_some() {
            return DownloadEnqueueResult::UnsupportedFormat;
        }

        let now = now();
        let id = {
            let mut inner = self.inner.lock();
            inner.next_download_ordinal += 1;
            format!("{}_{}", base36(now), base36(inner.next_download_ordinal))
        };
        let stream_label = stream.stream_label();
        let file_name =
            build_file_name(
                title,
                season_number,
                episode_number,
                episode_title,
                &stream_label,
                &source_url,
                stream.behavior_hints.filename.as_deref(),
                &id,
            );
        let app = self.app();
        let extras = SubtitleRequestExtras::from(&stream.behavior_hints, Some(&source_url));
        let owned = |v: Option<&str>| v.map(str::to_string);

        let item = DownloadItem {
            id,
            content_type: content_type.to_string(),
            parent_meta_id: parent_meta_id.to_string(),
            parent_meta_type: parent_meta_type.to_string(),
            video_id: video_id.to_string(),
            title: title.to_string(),
            logo: owned(logo),
            poster: owned(poster),
            background: owned(background),
            season_number,
            episode_number,
            episode_title: owned(episode_title),
            episode_thumbnail: owned(episode_thumbnail),
            stream_title: stream_label,
            stream_subtitle: stream.stream_subtitle(),
            provider_name: stream.addon_name.clone(),
            provider_addon_id: Some(stream.addon_id.clone()),
            source_headers: sanitize_download_headers(stream.behavior_hints.proxy_headers.as_ref().and_then(|h| h.request.as_ref())),
            source_response_headers: Default::default(),
            subtitle_requests: addon_subtitle_requests(&app.core, content_type, video_id, extras.as_ref()),
            source_subtitles: stream.external_subtitles.clone(),
            source_url,
            local_file_uri: None,
            file_name,
            status: DownloadStatus::Downloading,
            downloaded_bytes: 0,
            total_bytes: None,
            expected_bytes: stream.behavior_hints.video_size.filter(|s| *s > 0),
            error_message: None,
            created_at_epoch_ms: now,
            updated_at_epoch_ms: now,
        };

        let key = item.logical_content_key();
        let existing = self.items().into_iter().find(|i| i.logical_content_key() == key);
        if let Some(existing) = &existing {
            self.take_handle(&existing.id);
            let uri = self.playable_local_file_uri(existing).or_else(|| existing.local_file_uri.clone());
            self.remove_files(uri.as_deref(), &existing.file_name);
        }

        {
            let mut inner = self.inner.lock();
            let mut items = vec![item.clone()];
            items.extend(self.items().into_iter().filter(|i| existing.as_ref().map_or(true, |e| i.id != e.id)));
            self.publish(items);
            self.persist(&mut inner);
        }
        self.start_download(&item, 1);

        if existing.is_some() {
            DownloadEnqueueResult::Replaced
        } else {
            DownloadEnqueueResult::Started
        }
    }

    fn remove_files(&self, local_file_uri: Option<&str>, file_name: &str) {
        if let Some(uri) = local_file_uri {
            remove_download_subtitles(uri);
        }
        platform::remove_file(local_file_uri);
        platform::remove_partial_file(&self.downloads_dir(), file_name);
    }

    pub fn pause_download(&self, download_id: &str) {
        self.ensure_loaded();
        if self.item(download_id).map(|i| i.status) != Some(DownloadStatus::Downloading) {
            return;
        }
        self.take_handle(download_id);
        self.mutate_item(download_id, |current| {
            current.status = DownloadStatus::Paused;
            current.updated_at_epoch_ms = now();
            current.error_message = None;
        });
    }

    fn ids_with(&self, status: DownloadStatus) -> Vec<String> {
        self.ensure_loaded();
        self.items().into_iter().filter(|i| i.status == status).map(|i| i.id).collect()
    }

    pub fn pause_active_downloads(&self) {
        for id in self.ids_with(DownloadStatus::Downloading) {
            self.pause_download(&id);
        }
    }

    pub fn resume_paused_downloads(&self) {
        for id in self.ids_with(DownloadStatus::Paused) {
            self.resume_download(&id);
        }
    }

    pub fn resume_download(&self, download_id: &str) {
        self.ensure_loaded();
        let Some(mut reset) = self.item(download_id) else { return };
        if reset.status != DownloadStatus::Paused && reset.status != DownloadStatus::Failed {
            return;
        }
        reset.status = DownloadStatus::Downloading;
        reset.error_message = None;
        reset.local_file_uri = None;
        reset.updated_at_epoch_ms = now();
        self.mutate_item(download_id, |current| *current = reset.clone());
        self.start_download(&reset, 1);
    }

    pub fn cancel_download(&self, download_id: &str) {
        self.ensure_loaded();
        let Some(item) = self.item(download_id) else { return };
        self.take_handle(download_id);
        let uri = self.playable_local_file_uri(&item).or_else(|| item.local_file_uri.clone());
        self.remove_files(uri.as_deref(), &item.file_name);

        let mut inner = self.inner.lock();
        self.publish(self.items().into_iter().filter(|i| i.id != download_id).collect());
        self.persist(&mut inner);
    }

    /// Removes the handle and stops its transfer (cancelling a finished one does nothing) and its subtitle save.
    fn take_handle(&self, download_id: &str) {
        let (handle, subtitles) = {
            let mut inner = self.inner.lock();
            (inner.active_handles.remove(download_id), inner.subtitle_jobs.remove(download_id))
        };
        if let Some(handle) = handle {
            handle.cancel();
        }
        if let Some((_, job)) = subtitles {
            job.abort();
        }
    }

    /// Saves a finished download's subtitles in the background, unless that is done or already running.
    fn start_subtitles(&self, item: &DownloadItem) {
        let Some(uri) = item.local_file_uri.clone().filter(|_| item.status == DownloadStatus::Completed) else { return };
        if !needs_preparation(item, &uri) {
            return;
        }
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        let app = self.app();
        let item = item.clone();
        // Held across the start so the job finds itself listed.
        let mut inner = self.inner.lock();
        if self.item(&item.id).is_none() || inner.subtitle_jobs.contains_key(&item.id) {
            return;
        }
        inner.next_subtitle_job += 1;
        let job = inner.next_subtitle_job;
        let id = item.id.clone();
        let task = runtime.spawn(async move {
            let repo = &app.library.downloads_repository;
            let _turn = repo.subtitle_turns.acquire().await;
            prepare(&app, &item, &uri, job).await;
            let mut inner = repo.inner.lock();
            if inner.subtitle_jobs.get(&item.id).is_some_and(|(running, _)| *running == job) {
                inner.subtitle_jobs.remove(&item.id);
            }
        });
        inner.subtitle_jobs.insert(id, (job, task.abort_handle()));
    }

    /// Runs `write` if the subtitle save `job` is still wanted. Removing the download waits for it, so nothing
    /// is written after its files were deleted.
    pub(super) fn while_saving_subtitles(&self, download_id: &str, job: u64, write: impl FnOnce()) -> bool {
        let inner = self.inner.lock();
        let wanted = inner.subtitle_jobs.get(download_id).is_some_and(|(running, _)| *running == job)
            && self.item(download_id).is_some();
        if wanted {
            write();
        }
        wanted
    }

    /// A transfer reporting its own end: drop the handle without cancelling the running callback's task.
    fn forget_handle(&self, download_id: &str) {
        self.inner.lock().active_handles.remove(download_id);
    }

    fn load_from_disk(&self) {
        let profile_id = self.app().account.profile_repository.active_profile_id();
        self.inner.lock().has_loaded = true;
        let store = self.core.storage.store(STORE);
        let key = profile_key("downloads", profile_id);
        let saved = store.get_string(&key).unwrap_or_default();
        let payload = saved.trim();
        if payload.is_empty() {
            let mut inner = self.inner.lock();
            inner.cancel_all();
            inner.loaded_profile_id = profile_id;
            self.ui_state.set(DownloadsUiState::default());
            return;
        }

        let mut should_persist = false;
        let stored = self.decode_items(payload).unwrap_or_else(|_| {
            store.keep_unreadable(&key, &saved);
            Vec::new()
        });
        // Another profile's transfers stop here: its list is no longer loaded to receive them.
        let stored_ids: BTreeSet<&str> = stored.iter().map(|i| i.id.as_str()).collect();
        let running: BTreeSet<String> = {
            let mut inner = self.inner.lock();
            inner.active_handles.retain(|id, handle| {
                let keep = stored_ids.contains(id.as_str());
                if !keep {
                    handle.cancel();
                }
                keep
            });
            inner.subtitle_jobs.retain(|id, (_, job)| {
                let keep = stored_ids.contains(id.as_str());
                if !keep {
                    job.abort();
                }
                keep
            });
            inner.active_handles.keys().cloned().collect()
        };
        let dir = self.downloads_dir();
        let normalized: Vec<DownloadItem> = stored
            .iter()
            .map(|item| {
                let mut next = if running.contains(&item.id) { item.clone() } else { platform::restore_item(item) };
                if next.status == DownloadStatus::Completed {
                    if let Some(uri) = platform::resolve_local_file_uri(&dir, next.local_file_uri.as_deref(), &next.file_name) {
                        next.local_file_uri = Some(uri);
                    }
                }
                if next != *item {
                    should_persist = true;
                }
                next
            })
            .collect();

        {
            let mut inner = self.inner.lock();
            inner.loaded_profile_id = profile_id;
            self.ui_state.set(DownloadsUiState { items: normalized });
            if should_persist {
                self.persist(&mut inner);
            }
        }
        // One more try for subtitles that could not all be saved before.
        for item in self.items() {
            self.start_subtitles(&item);
        }
    }

    fn start_download(&self, item: &DownloadItem, attempt: u32) {
        let callbacks = Arc::new(Callbacks { app: self.app(), id: item.id.clone(), attempt });
        // Held across the start so a transfer that ends at once still finds its handle.
        let mut inner = self.inner.lock();
        let handle = platform::start(
            self.downloads_dir(),
            item.source_url.clone(),
            item.source_headers.clone(),
            item.file_name.clone(),
            callbacks,
        );
        inner.active_handles.insert(item.id.clone(), handle);
    }

    fn mutate_item(&self, download_id: &str, transform: impl FnOnce(&mut DownloadItem)) {
        let mut inner = self.inner.lock();
        let mut items = self.items();
        let Some(item) = items.iter_mut().find(|i| i.id == download_id) else { return };
        transform(item);
        self.publish(items);
        self.persist(&mut inner);
    }

    fn publish(&self, items: Vec<DownloadItem>) {
        self.ui_state.set(DownloadsUiState { items });
    }

    fn persist(&self, inner: &mut Inner) {
        let payload = self.ui_state.with(|s| self.encode_items(&s.items));
        self.core.storage.store(STORE).put_string(&profile_key("downloads", inner.loaded_profile_id), Some(&payload));
    }

    fn has_playable_local_file(&self, item: &DownloadItem) -> bool {
        item.status == DownloadStatus::Completed
            && platform::resolve_local_file_uri(&self.downloads_dir(), item.local_file_uri.as_deref(), &item.file_name).is_some()
    }

    pub fn decode_items(&self, payload: &str) -> serde_json::Result<Vec<DownloadItem>> {
        serde_json::from_str::<StoredDownloadsPayload>(payload).map(|p| p.items)
    }

    pub fn encode_items(&self, items: &[DownloadItem]) -> String {
        serde_json::to_string(&StoredDownloadsPayload { items: items.to_vec() }).unwrap_or_default()
    }
}

struct Callbacks {
    app: Arc<App>,
    id: String,
    attempt: u32,
}

impl platform::DownloadCallbacks for Callbacks {
    fn on_progress(&self, downloaded_bytes: i64, total_bytes: Option<i64>) {
        self.app.library.downloads_repository.mutate_item(&self.id, |current| {
            if current.status == DownloadStatus::Downloading {
                current.downloaded_bytes = downloaded_bytes.max(0);
                current.total_bytes = total_bytes.filter(|t| *t > 0);
                current.updated_at_epoch_ms = now();
                current.error_message = None;
            }
        });
    }

    fn on_success(&self, local_file_uri: String, total_bytes: Option<i64>) {
        let repo = &self.app.library.downloads_repository;
        repo.forget_handle(&self.id);
        let finished = repo.item(&self.id);
        let total = total_bytes.filter(|t| *t > 0);
        let finished_bytes = total.or_else(|| finished.as_ref().map(|f| f.downloaded_bytes)).unwrap_or(0);
        // Debrid proxies answer an uncached or failed link with a short clip that would otherwise look complete.
        if finished.is_some_and(|f| is_placeholder_download(finished_bytes, f.expected_bytes)) {
            platform::remove_file(Some(&local_file_uri));
            repo.mutate_item(&self.id, |current| {
                if current.status == DownloadStatus::Downloading {
                    current.status = DownloadStatus::Failed;
                    current.local_file_uri = None;
                    current.downloaded_bytes = 0;
                    current.total_bytes = None;
                    current.error_message = Some(
                        "The source sent a short placeholder clip instead of the video. Try another source or quality.".to_string(),
                    );
                    current.updated_at_epoch_ms = now();
                }
            });
            return;
        }
        repo.mutate_item(&self.id, |current| {
            if current.status == DownloadStatus::Downloading {
                current.status = DownloadStatus::Completed;
                current.local_file_uri = Some(local_file_uri.clone());
                if let Some(total) = total {
                    current.downloaded_bytes = total;
                    current.total_bytes = Some(total);
                }
                current.error_message = None;
                current.updated_at_epoch_ms = now();
            }
        });
        if let Some(item) = repo.item(&self.id) {
            repo.start_subtitles(&item);
        }
    }

    fn on_failure(&self, message: String) {
        let repo = &self.app.library.downloads_repository;
        repo.forget_handle(&self.id);
        if let Some(current) = repo.item(&self.id) {
            if current.status == DownloadStatus::Downloading && self.attempt < MAX_DOWNLOAD_ATTEMPTS {
                repo.start_download(&current, self.attempt + 1);
                return;
            }
        }
        repo.mutate_item(&self.id, |current| {
            if current.status == DownloadStatus::Downloading {
                current.status = DownloadStatus::Failed;
                current.error_message =
                    Some(if message.trim().is_empty() { "Download failed".to_string() } else { message.clone() });
                current.updated_at_epoch_ms = now();
            }
        });
    }
}

#[derive(Default, Serialize, Deserialize)]
struct StoredDownloadsPayload {
    #[serde(default)]
    items: Vec<DownloadItem>,
}

fn base36(mut value: i64) -> String {
    let mut digits = Vec::new();
    loop {
        digits.push(std::char::from_digit((value % 36) as u32, 36).unwrap_or('0'));
        value /= 36;
        if value <= 0 {
            break;
        }
    }
    digits.iter().rev().collect()
}

fn build_file_name(
    title: &str,
    season_number: Option<i32>,
    episode_number: Option<i32>,
    episode_title: Option<&str>,
    fallback_title: &str,
    source_url: &str,
    source_file_name: Option<&str>,
    download_id: &str,
) -> String {
    static UNSAFE: Lazy<Regex> = Lazy::new(|| Regex::new("[^A-Za-z0-9._ -]").expect("fixed pattern"));
    let base = match (season_number, episode_number) {
        (Some(season), Some(episode)) => {
            let mut name = format!("{title} S{season:0>2}E{episode:0>2}");
            if let Some(t) = episode_title.filter(|t| !t.trim().is_empty()) {
                name.push(' ');
                name.push_str(t);
            }
            name
        }
        _ => if title.trim().is_empty() { fallback_title } else { title }.to_string(),
    };
    let sanitized = UNSAFE.replace_all(base.trim(), "_");
    let sanitized = if sanitized.trim().is_empty() { "download" } else { &sanitized };
    let short: String = sanitized.chars().take(92).collect();
    let extension = file_extension_from_url(source_url)
        .or_else(|| source_file_name.and_then(file_extension_from_url))
        .unwrap_or_else(|| "mp4".to_string());
    format!("{short}_{download_id}.{extension}")
}

fn file_extension_from_url(url: &str) -> Option<String> {
    let without_query = url.split('?').next().unwrap_or_default().split('#').next().unwrap_or_default();
    let suffix = without_query.rsplit_once('.').map(|(_, s)| s.to_lowercase().trim().to_string()).unwrap_or_default();
    ((2..=5).contains(&suffix.chars().count()) && suffix.chars().all(char::is_alphanumeric)).then_some(suffix)
}

fn is_supported_download_url(url: &str) -> bool {
    let n = url.trim().to_lowercase();
    if [".m3u8", ".mpd", ".torrent"].iter().any(|e| n.ends_with(e) || n.contains(&format!("{e}?"))) {
        return false;
    }
    n.starts_with("http://") || n.starts_with("https://")
}

/// True when a finished download is a placeholder clip: the stream promised at least 100 MB, but under 1% of
/// that (and under 20 MB) arrived.
pub fn is_placeholder_download(finished_bytes: i64, expected_bytes: Option<i64>) -> bool {
    let Some(expected) = expected_bytes else { return false };
    if expected < 100 * 1024 * 1024 || finished_bytes <= 0 {
        return false;
    }
    finished_bytes < 20 * 1024 * 1024 && finished_bytes * 100 < expected
}

#[cfg(test)]
mod subtitle_tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;

    use serde_json::{json, Value};

    use super::platform::DownloadCallbacks;
    use super::*;
    use crate::library::download_subtitles::local_subtitles;
    use crate::testing::{test_app, FakeServer};

    const ID: &str = "download-1";
    const SRT: &str = "1\n00:00:01,000 --> 00:00:02,000\nHello\n";

    /// An add-on with one English subtitle and plain files under `/files`; everything else is a 404.
    async fn server(addon_up: Arc<AtomicBool>) -> FakeServer {
        FakeServer::start(move |request| {
            if request.path.starts_with("/subtitles/") {
                if !addon_up.load(Ordering::SeqCst) {
                    return (503, Value::Null);
                }
                let host = request.header("host").unwrap_or_default();
                return (200, json!({ "subtitles": [{ "id": "1", "lang": "en", "url": format!("http://{host}/files/addon.srt") }] }));
            }
            if request.path.starts_with("/files/") {
                return (200, json!(SRT));
            }
            (404, Value::Null)
        })
        .await
    }

    fn source(url: String) -> Value {
        json!({ "url": url, "language": "en", "name": "Source" })
    }

    /// Lists a running download whose video file is already there, then reports it finished. Returns the file's URI.
    fn finish_download(app: &Arc<App>, subtitle_requests: Value, source_subtitles: Vec<Value>) -> String {
        let repo = &app.library.downloads_repository;
        let video = repo.downloads_dir().join("movie.mkv");
        std::fs::write(&video, b"video").expect("video");
        let payload = json!({ "items": [{
            "id": ID, "contentType": "movie", "parentMetaId": "tt1", "parentMetaType": "movie", "videoId": "tt1",
            "title": "Movie", "streamTitle": "Movie", "providerName": "Test", "sourceUrl": "http://127.0.0.1:1/movie.mkv",
            "fileName": "movie.mkv", "status": "Paused", "createdAtEpochMs": 1, "updatedAtEpochMs": 1,
            "subtitleRequests": subtitle_requests, "sourceSubtitles": source_subtitles,
        }] });
        let profile_id = app.account.profile_repository.active_profile_id();
        app.core.storage.store(STORE).put_string(&profile_key("downloads", profile_id), Some(&payload.to_string()));
        repo.on_profile_changed();
        repo.mutate_item(ID, |item| item.status = DownloadStatus::Downloading);
        let uri = platform::to_file_uri(&video);
        Callbacks { app: app.clone(), id: ID.to_string(), attempt: 1 }.on_success(uri.clone(), Some(5));
        assert_eq!(repo.item(ID).map(|i| i.status), Some(DownloadStatus::Completed));
        uri
    }

    async fn wait_until(condition: impl Fn() -> bool) {
        for _ in 0..500 {
            if condition() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("timed out");
    }

    async fn subtitles_settled(repo: &DownloadsRepository) {
        wait_until(|| repo.inner.lock().subtitle_jobs.is_empty()).await;
    }

    fn still_needed(repo: &DownloadsRepository, uri: &str) -> bool {
        needs_preparation(&repo.item(ID).expect("item"), uri)
    }

    fn addon_request(server: &FakeServer) -> Value {
        json!([{ "url": format!("{}/subtitles/movie/tt1.json", server.url), "addonId": "test", "addonName": "Test" }])
    }

    #[tokio::test]
    async fn a_finished_download_saves_its_subtitles() {
        let server = server(Arc::new(AtomicBool::new(true))).await;
        let app = test_app(None);
        let repo = &app.library.downloads_repository;
        // A file that no longer exists does not keep the rest from being complete.
        let sources = vec![source(format!("{}/files/source.srt", server.url)), source(format!("{}/gone.srt", server.url))];
        let uri = finish_download(&app, addon_request(&server), sources);
        subtitles_settled(repo).await;

        let saved = local_subtitles(&uri);
        assert_eq!(saved.iter().map(|s| s.name.as_deref()).collect::<Vec<_>>(), [Some("Source"), Some("English (Test)")]);
        for subtitle in &saved {
            let file = platform::to_local_file(&subtitle.url).expect("file");
            assert_eq!(std::fs::read_to_string(file).expect("read"), SRT);
        }
        assert!(!still_needed(repo, &uri));

        let asked = server.requests().len();
        repo.on_profile_changed();
        subtitles_settled(repo).await;
        assert_eq!(server.requests().len(), asked);
    }

    #[tokio::test]
    async fn removing_a_download_while_its_subtitles_are_saved_leaves_no_folder() {
        let server = server(Arc::new(AtomicBool::new(true))).await;
        // Takes connections and never answers, so the fifth file keeps the save running.
        let silent = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
        let app = test_app(None);
        let repo = &app.library.downloads_repository;
        let mut sources: Vec<Value> = (0..4).map(|i| source(format!("{}/files/{i}.srt", server.url))).collect();
        sources.push(source(format!("http://127.0.0.1:{}/slow.srt", silent.local_addr().expect("address").port())));
        let uri = finish_download(&app, json!([]), sources);
        wait_until(|| local_subtitles(&uri).len() == 4).await;
        let job = repo.inner.lock().subtitle_jobs.get(ID).map(|(job, _)| *job).expect("running");

        repo.cancel_download(ID);

        let folder = repo.downloads_dir().join("movie.mkv.subtitles");
        assert!(!folder.exists());
        assert!(!repo.while_saving_subtitles(ID, job, || panic!("wrote after the removal")));
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!folder.exists());
    }

    #[tokio::test]
    async fn subtitles_that_could_not_be_fetched_are_tried_again_on_the_next_load() {
        let addon_up = Arc::new(AtomicBool::new(false));
        let server = server(addon_up.clone()).await;
        let app = test_app(None);
        let repo = &app.library.downloads_repository;
        let uri = finish_download(&app, addon_request(&server), vec![source(format!("{}/files/source.srt", server.url))]);
        subtitles_settled(repo).await;
        assert_eq!(local_subtitles(&uri).len(), 1);
        assert!(still_needed(repo, &uri));

        addon_up.store(true, Ordering::SeqCst);
        repo.on_profile_changed();
        subtitles_settled(repo).await;
        assert_eq!(local_subtitles(&uri).len(), 2);
        assert!(!still_needed(repo, &uri));
        assert_eq!(server.requests().iter().filter(|r| r.path == "/files/source.srt").count(), 1);
    }
}

/// Kotlin `PlaceholderDownloadTest`.
#[cfg(test)]
mod placeholder_tests {
    use super::is_placeholder_download;

    #[test]
    fn only_a_near_empty_result_of_a_large_file_is_a_placeholder() {
        const MB: i64 = 1024 * 1024;
        assert!(is_placeholder_download(18_408, Some(3_113_851_290)));
        assert!(!is_placeholder_download(3_000 * MB, Some(3_113_851_290)));
        assert!(!is_placeholder_download(18_408, None));
        assert!(!is_placeholder_download(2 * MB, Some(50 * MB)));
        assert!(!is_placeholder_download(400 * MB, Some(3_000 * MB)));
    }
}

#[cfg(test)]
mod file_name_tests {
    use super::build_file_name;

    #[test]
    fn the_extension_falls_back_to_the_stream_file_name() {
        let name = |url: &str, file: Option<&str>| build_file_name("Movie", None, None, None, "", url, file, "1");
        assert_eq!(name("https://example.com/download", Some("Movie.MKV")), "Movie_1.mkv");
        assert_eq!(name("https://example.com/a.webm", Some("Movie.mkv")), "Movie_1.webm");
        assert_eq!(name("https://example.com/download", None), "Movie_1.mp4");
    }
}
