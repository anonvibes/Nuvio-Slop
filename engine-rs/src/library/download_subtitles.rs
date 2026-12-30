//! DownloadSubtitles.kt + DownloadSubtitleStorage.desktop.kt, with the two AddonSubtitleLoader.kt steps
//! and sanitizePlaybackHeaders that downloads need.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use futures::future::join_all;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::app::App;
use crate::content::{enabled_addons, fetch_addon_response_text, http_get_text_with_headers};
use crate::player_settings::{
    build_subtitle_request_url, language_label_for_code, normalize_language_code, PlayerSubtitleCueParser, SubtitleAddonRequest,
    SubtitleRequestExtras,
};
use crate::servers::ServerItemRef;
use crate::streams::StreamSubtitle;

use super::downloads_models::DownloadItem;
use super::downloads_platform_downloader::{to_file_uri, to_local_file};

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

/// Saves the download's subtitles next to the video. Dropping the future cancels it.
pub async fn prepare(app: &App, item: &DownloadItem, local_video_uri: &str) {
    let Some(storage) = DownloadSubtitleStorage::new(local_video_uri) else { return };
    let manifest = read_manifest(&storage);
    let mut saved: Vec<DownloadedSubtitle> =
        manifest.tracks.iter().filter(|t| storage.local_file_uri(&t.file_name).is_some()).cloned().collect();
    if manifest.complete && saved.len() == manifest.tracks.len() {
        return;
    }
    let mut next_index = saved
        .iter()
        .map(|t| t.file_name.split('.').next().and_then(|n| n.parse::<i32>().ok()).unwrap_or(-1))
        .max()
        .unwrap_or(-1)
        + 1;
    let addon_subtitles = load_addon_subtitles(app, &item.subtitle_requests).await;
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
        let fetched = join_all(batch.iter().map(|subtitle| async move {
            let headers = subtitle.headers.clone().unwrap_or_default();
            let body = tokio::time::timeout(
                Duration::from_millis(15_000),
                http_get_text_with_headers(&app.core, &subtitle.url, &headers),
            )
            .await
            .ok()
            .and_then(Result::ok)
            .filter(|text| !text.trim().is_empty() && !PlayerSubtitleCueParser::parse(text, Some(&subtitle.url)).is_empty());
            (subtitle, body)
        }))
        .await;
        for (subtitle, body) in fetched {
            let Some(body) = body else { continue };
            let file_name = format!("{next_index}.{}", PlayerSubtitleCueParser::file_extension(&body, &subtitle.url));
            next_index += 1;
            if storage.write(&file_name, &body).is_ok() {
                saved.push(DownloadedSubtitle {
                    source_url: subtitle.url.clone(),
                    file_name,
                    language: subtitle.language.clone(),
                    name: subtitle.name.clone(),
                });
                let _ = write_manifest(&storage, false, &saved);
            }
        }
    }
    let _ = write_manifest(&storage, true, &saved);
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

fn canonical_subtitle_type(r#type: &str) -> String {
    if r#type.eq_ignore_ascii_case("tv") {
        "series".to_string()
    } else {
        r#type.to_lowercase()
    }
}

/// AddonSubtitleLoader.kt `addonSubtitleRequests`.
pub(crate) fn addon_subtitle_requests(
    app: &App,
    r#type: &str,
    video_id: &str,
    extras: Option<&SubtitleRequestExtras>,
) -> Vec<SubtitleAddonRequest> {
    if ServerItemRef::is_server_id(Some(video_id)) {
        return Vec::new();
    }
    let request_type = canonical_subtitle_type(r#type);
    let addons = app.content.addon_repository.ui_state.with(|s| enabled_addons(&s.addons));
    addons
        .iter()
        .filter_map(|addon| {
            let manifest = addon.manifest.as_ref()?;
            let offers = manifest.resources.iter().any(|resource| {
                (resource.name.eq_ignore_ascii_case("subtitles") || resource.name.eq_ignore_ascii_case("subtitle"))
                    && (resource.types.is_empty()
                        || resource.types.iter().any(|t| canonical_subtitle_type(t).eq_ignore_ascii_case(&request_type)))
                    && (resource.id_prefixes.is_empty() || resource.id_prefixes.iter().any(|p| video_id.starts_with(p.as_str())))
            });
            offers.then(|| SubtitleAddonRequest {
                url: build_subtitle_request_url(&manifest.transport_url, &request_type, video_id, extras),
                addon_id: manifest.id.clone(),
                addon_name: addon.display_title(),
            })
        })
        .collect()
}

fn string_value(object: &Map<String, Value>, name: &str) -> Option<String> {
    let text = match object.get(name)? {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => return None,
    };
    Some(text.trim().to_string()).filter(|t| !t.is_empty())
}

/// AddonSubtitleLoader.kt `loadAddonSubtitles` + `parseAddonSubtitles`, reduced to what a download saves.
async fn load_addon_subtitles(app: &App, requests: &[SubtitleAddonRequest]) -> Vec<StreamSubtitle> {
    let results = join_all(requests.iter().map(|request| async move {
        let response = tokio::time::timeout(Duration::from_millis(10_000), fetch_addon_response_text(&app.core, &request.url, false))
            .await
            .ok()
            .and_then(Result::ok)?;
        let root: Value = serde_json::from_str(&response).ok()?;
        let subtitles = root.get("subtitles")?.as_array()?;
        Some(
            subtitles
                .iter()
                .filter_map(|element| {
                    let object = element.as_object()?;
                    let url = string_value(object, "url")?;
                    let language = ["lang", "language", "languageCode", "locale", "label"]
                        .iter()
                        .find_map(|key| string_value(object, key))
                        .unwrap_or_else(|| "unknown".to_string());
                    let display = format!("{} ({})", language_label_for_code(Some(&language)), request.addon_name);
                    Some(StreamSubtitle {
                        url,
                        language: normalize_language_code(Some(&language)).unwrap_or(language),
                        name: Some(display),
                        headers: None,
                    })
                })
                .collect::<Vec<_>>(),
        )
    }))
    .await;
    results.into_iter().flatten().flatten().collect()
}

/// PlayerEngine.kt `sanitizePlaybackHeaders` (Range removed), also without Accept-Encoding as downloads want.
pub(crate) fn sanitize_download_headers(headers: Option<&BTreeMap<String, String>>) -> BTreeMap<String, String> {
    headers
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .filter(|(k, v)| {
            !k.is_empty() && !v.is_empty() && !k.eq_ignore_ascii_case("Range") && !k.eq_ignore_ascii_case("Accept-Encoding")
        })
        .collect()
}
