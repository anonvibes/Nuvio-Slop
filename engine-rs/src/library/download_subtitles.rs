//! DownloadSubtitles.kt + DownloadSubtitleStorage.desktop.kt, and sanitizePlaybackHeaders that downloads need.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures::future::join_all;
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::player_runtime::session_host::sanitize_playback_headers;
use crate::player_settings::{load_addon_subtitles, PlayerSubtitleCueParser};
use crate::streams::StreamSubtitle;

use super::downloads_models::DownloadItem;
use super::downloads_platform_downloader::{to_file_uri, to_local_file};

const MAX_SUBTITLE_BYTES: usize = 8 * 1024 * 1024;

struct DownloadSubtitleStorage {
    directory: PathBuf,
}

impl DownloadSubtitleStorage {
    fn new(local_video_uri: &str) -> Option<Self> {
        if !local_video_uri.starts_with("file:") {
            return None;
        }
        let mut path = to_local_file(local_video_uri)?.into_os_string();
        path.push(".subtitles");
        Some(Self { directory: path.into() })
    }
    fn file(&self, name: &str) -> Option<PathBuf> {
        (!name.trim().is_empty() && !name.contains(['/', '\\']) && name != "." && name != "..").then(|| self.directory.join(name))
    }
    fn read(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.file(name).filter(|f| f.is_file())?).ok()
    }
    fn write(&self, name: &str, text: &str) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.directory)?;
        let file = self.file(name).ok_or(std::io::ErrorKind::InvalidInput)?;
        std::fs::write(file, text)
    }
    fn local_file_uri(&self, name: &str) -> Option<String> {
        self.file(name).filter(|f| f.is_file()).map(|f| to_file_uri(&f))
    }
}

/// Kotlin `DownloadSubtitleStorage(uri).remove()`.
pub fn remove_download_subtitles(local_video_uri: &str) {
    if let Some(storage) = DownloadSubtitleStorage::new(local_video_uri) {
        let _ = std::fs::remove_dir_all(storage.directory);
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct SubtitleManifest {
    complete: bool,
    tracks: Vec<DownloadedSubtitle>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DownloadedSubtitle {
    source_url: String,
    file_name: String,
    language: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
}

fn read_manifest(storage: &DownloadSubtitleStorage) -> SubtitleManifest {
    storage.read("manifest.json").and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

fn write_manifest(storage: &DownloadSubtitleStorage, complete: bool, tracks: &[DownloadedSubtitle]) -> std::io::Result<()> {
    let text = serde_json::to_string(&SubtitleManifest { complete, tracks: tracks.to_vec() })?;
    storage.write("manifest.json", &text)
}

/// The download has subtitles that are not all saved yet.
pub(super) fn needs_preparation(item: &DownloadItem, local_video_uri: &str) -> bool {
    if item.subtitle_requests.is_empty() && item.source_subtitles.is_empty() {
        return false;
    }
    if !to_local_file(local_video_uri).is_some_and(|video| video.is_file()) {
        return false;
    }
    let Some(storage) = DownloadSubtitleStorage::new(local_video_uri) else { return false };
    let manifest = read_manifest(&storage);
    !manifest.complete || manifest.tracks.iter().any(|t| storage.local_file_uri(&t.file_name).is_none())
}

enum Fetched {
    Text(String),
    /// The address answered, and there is no subtitle there.
    NotASubtitle,
    Failed,
}

async fn fetch(app: &App, subtitle: &StreamSubtitle) -> Fetched {
    let headers = sanitize_download_headers(subtitle.headers.as_ref()).into_iter().collect();
    let request = app.subsync_load.auto_sync_subtitle_http.get(
        &subtitle.url,
        &headers,
        MAX_SUBTITLE_BYTES,
        Some(subtitle.language.as_str()),
    );
    match tokio::time::timeout(Duration::from_millis(15_000), request).await {
        Ok(Ok(response)) if (200..300).contains(&response.status) => {
            if PlayerSubtitleCueParser::parse(&response.body, Some(&subtitle.url)).is_empty() {
                Fetched::NotASubtitle
            } else {
                Fetched::Text(response.body)
            }
        }
        Ok(Ok(response)) if matches!(response.status, 404 | 410) => Fetched::NotASubtitle,
        _ => Fetched::Failed,
    }
}

/// Saves the download's subtitles next to the video. They count as complete once every add-on answered and
/// every file was saved or turned out not to be a subtitle. Writes only while `job` is still wanted.
pub(super) async fn prepare(app: &App, item: &DownloadItem, local_video_uri: &str, job: u64) {
    let Some(storage) = DownloadSubtitleStorage::new(local_video_uri) else { return };
    let downloads = &app.library.downloads_repository;
    let mut saved: Vec<DownloadedSubtitle> =
        read_manifest(&storage).tracks.into_iter().filter(|t| storage.local_file_uri(&t.file_name).is_some()).collect();
    let mut next_index = saved
        .iter()
        .map(|t| t.file_name.split('.').next().and_then(|n| n.parse::<i32>().ok()).unwrap_or(-1))
        .max()
        .unwrap_or(-1)
        + 1;
    let failed = AtomicBool::new(false);
    let addon_subtitles = load_addon_subtitles(&app.core, &item.subtitle_requests, |_, subtitles| {
        if subtitles.is_none() {
            failed.store(true, Ordering::Relaxed);
        }
    })
    .await
    .into_iter()
    .map(|s| StreamSubtitle { url: s.url, language: s.language, name: Some(s.display), headers: None });
    let mut pending: Vec<StreamSubtitle> = Vec::new();
    for subtitle in item.source_subtitles.iter().cloned().chain(addon_subtitles) {
        let lower = subtitle.url.to_lowercase();
        if (lower.starts_with("https://") || lower.starts_with("http://"))
            && !pending.iter().any(|p| p.url == subtitle.url)
            && !saved.iter().any(|s| s.source_url == subtitle.url)
        {
            pending.push(subtitle);
        }
    }
    for batch in pending.chunks(4) {
        let fetched = join_all(batch.iter().map(|subtitle| fetch(app, subtitle))).await;
        for (subtitle, fetched) in batch.iter().zip(fetched) {
            let body = match fetched {
                Fetched::Text(body) => body,
                Fetched::NotASubtitle => continue,
                Fetched::Failed => {
                    failed.store(true, Ordering::Relaxed);
                    continue;
                }
            };
            let file_name = format!("{next_index}.{}", PlayerSubtitleCueParser::file_extension(&body, &subtitle.url));
            next_index += 1;
            let wanted = downloads.while_saving_subtitles(&item.id, job, || {
                if storage.write(&file_name, &body).is_err() {
                    failed.store(true, Ordering::Relaxed);
                    return;
                }
                saved.push(DownloadedSubtitle {
                    source_url: subtitle.url.clone(),
                    file_name,
                    language: subtitle.language.clone(),
                    name: subtitle.name.clone(),
                });
                let _ = write_manifest(&storage, false, &saved);
            });
            if !wanted {
                return;
            }
        }
    }
    if !failed.load(Ordering::Relaxed) {
        downloads.while_saving_subtitles(&item.id, job, || {
            let _ = write_manifest(&storage, true, &saved);
        });
    }
}

/// Kotlin `DownloadSubtitles.localSubtitles`.
pub fn local_subtitles(local_video_uri: &str) -> Vec<StreamSubtitle> {
    let Some(storage) = DownloadSubtitleStorage::new(local_video_uri) else { return Vec::new() };
    read_manifest(&storage)
        .tracks
        .into_iter()
        .filter_map(|track| {
            let url = storage.local_file_uri(&track.file_name)?;
            Some(StreamSubtitle { url, language: track.language, name: track.name, headers: None })
        })
        .collect()
}

/// PlayerEngine.kt `sanitizePlaybackHeaders` (Range removed), also without Accept-Encoding as downloads want.
pub(crate) fn sanitize_download_headers(headers: Option<&BTreeMap<String, String>>) -> BTreeMap<String, String> {
    let mut sanitized = sanitize_playback_headers(headers);
    sanitized.retain(|key, _| !key.eq_ignore_ascii_case("Accept-Encoding"));
    sanitized
}
