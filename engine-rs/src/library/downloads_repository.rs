//! DownloadsRepository.kt + DownloadsStorage(.desktop).

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

use once_cell::sync::Lazy;
use parking_lot::Mutex;
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::core::{storage::profile_key, Core, StateFlow};
use crate::player_settings::SubtitleRequestExtras;
use crate::streams::StreamItem;

use super::download_subtitles::{addon_subtitle_requests, remove_download_subtitles, sanitize_download_headers};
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
}

impl Inner {
    fn cancel_all(&mut self) {
        for (_, handle) in self.active_handles.drain() {
            handle.cancel();
        }
    }
}

pub struct DownloadsRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<DownloadsUiState>,
    pub has_unseen_completed: StateFlow<bool>,
    inner: Mutex<Inner>,
}

impl DownloadsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            ui_state: StateFlow::new(DownloadsUiState::default()),
            has_unseen_completed: StateFlow::new(false),
            inner: Mutex::new(Inner::default()),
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

    pub fn mark_completed_seen(&self) {
        self.has_unseen_completed.set(false);
    }

    pub fn clear_local_state(&self) {
        let mut inner = self.inner.lock();
        inner.cancel_all();
        inner.has_loaded = false;
        self.has_unseen_completed.set(false);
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
            build_file_name(title, season_number, episode_number, episode_title, &stream_label, &source_url, &id);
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
            subtitle_requests: addon_subtitle_requests(&app, content_type, video_id, extras.as_ref()),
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

    pub fn retry_download(&self, download_id: &str) {
        self.resume_download(download_id);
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

    /// Removes the handle and stops its transfer (cancelling a finished one does nothing).
    fn take_handle(&self, download_id: &str) {
        let handle = self.inner.lock().active_handles.remove(download_id);
        if let Some(handle) = handle {
            handle.cancel();
        }
    }

    /// A transfer reporting its own end: drop the handle without cancelling the running callback's task.
    fn forget_handle(&self, download_id: &str) {
        self.inner.lock().active_handles.remove(download_id);
    }

    fn load_from_disk(&self) {
        self.has_unseen_completed.set(false);
        let profile_id = self.app().account.profile_repository.active_profile_id();
        self.inner.lock().has_loaded = true;
        let payload = self.core.storage.store(STORE).get_string(&profile_key("downloads", profile_id)).unwrap_or_default();
        let payload = payload.trim();
        if payload.is_empty() {
            let mut inner = self.inner.lock();
            inner.cancel_all();
            inner.loaded_profile_id = profile_id;
            self.ui_state.set(DownloadsUiState::default());
            return;
        }

        let mut should_persist = false;
        let stored = self.decode_items(payload);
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
            self.ui_state.set(DownloadsUiState { items: normalized.clone() });
            if should_persist {
                self.persist(&mut inner);
            }
        }
        for item in normalized.iter().filter(|i| i.status == DownloadStatus::Downloading && !running.contains(&i.id)) {
            self.start_download(item, 1);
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
        let newly_completed = self.ui_state.with(|previous| {
            items.iter().any(|i| {
                i.status == DownloadStatus::Completed
                    && previous.items.iter().any(|p| p.id == i.id && p.status != DownloadStatus::Completed)
            })
        });
        if newly_completed {
            self.has_unseen_completed.set(true);
        }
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

    pub fn decode_items(&self, payload: &str) -> Vec<DownloadItem> {
        serde_json::from_str::<StoredDownloadsPayload>(payload).map(|p| p.items).unwrap_or_default()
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

fn now() -> i64 {
    crate::core::time::now_millis()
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
    format!("{short}_{download_id}.{}", file_extension_from_url(source_url))
}

fn file_extension_from_url(url: &str) -> String {
    let without_query = url.split('?').next().unwrap_or_default().split('#').next().unwrap_or_default();
    let suffix = without_query.rsplit_once('.').map(|(_, s)| s.to_lowercase().trim().to_string()).unwrap_or_default();
    if (2..=5).contains(&suffix.chars().count()) && suffix.chars().all(char::is_alphanumeric) {
        suffix
    } else {
        "mp4".to_string()
    }
}

fn is_supported_download_url(url: &str) -> bool {
    let n = url.trim().to_lowercase();
    if n.starts_with("magnet:") {
        return false;
    }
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
