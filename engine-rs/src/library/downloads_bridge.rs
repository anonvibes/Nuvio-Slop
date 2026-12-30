//! desktop-bridge features/DownloadsBridge.kt (methods `downloads.*`, topic snapshots).
//! Source URLs, request headers and file URIs are never serialized.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{json, Map, Value};

use crate::account::KidsBridge;
use crate::app::App;
use crate::bridge::{BridgeError, Params};
use crate::content::{MetaDetails, MetaVideo};
use crate::core::Core;
use crate::home::{CustomPosterScreen, CustomPosterUrlResolver};
use crate::streams::StreamItem;
use crate::watch::WatchProgressUiState;

use super::data_use_preset::{DataUsePreset, SETTING_TIERS};
use super::download_filter_models::{
    bitrate_choices_kbps, release_bands_kbps, DownloadFilterConfig, StreamCodec, StreamResolutionTier, PREVIEW_RESOLUTIONS,
};
use super::downloads_models::{DownloadEnqueueResult, DownloadItem, DownloadStatus};

#[derive(Clone, Debug, PartialEq)]
pub enum DownloadEnqueueBridgeResult {
    RequiresReplacementConfirmation { existing_download: Value },
    Enqueued { result: DownloadEnqueueResult, snapshot: Value },
}

#[derive(Default)]
struct Speeds {
    samples: HashMap<String, (i64, i64)>,
    speeds: HashMap<String, i64>,
}

/// Kotlin `object DownloadsBridge`; reached as `app.library.downloads_bridge`.
pub struct DownloadsBridge {
    core: Arc<Core>,
    speeds: Mutex<Speeds>,
}

fn invalid(message: impl Into<String>) -> BridgeError {
    BridgeError::new("INVALID_ARGUMENT", message)
}

fn required_str(params: &Params, key: &str) -> Result<String, BridgeError> {
    params.opt_str(key).ok_or_else(|| invalid(format!("{key} is required")))
}

fn required_bool(params: &Params, key: &str) -> Result<bool, BridgeError> {
    params.opt_bool(key).ok_or_else(|| invalid(format!("{key} must be a boolean")))
}

fn required_i64(params: &Params, key: &str) -> Result<i64, BridgeError> {
    params.opt_str(key).and_then(|v| v.parse().ok()).ok_or_else(|| invalid(format!("{key} must be an integer")))
}

/// Kotlin `enum.name.lowercase()`.
fn lower(value: impl std::fmt::Debug) -> String {
    format!("{value:?}").to_lowercase()
}

fn by_tier(tiers: &[StreamResolutionTier], value: impl Fn(StreamResolutionTier) -> Value) -> Value {
    Value::Object(tiers.iter().map(|t| (lower(t), value(*t))).collect::<Map<_, _>>())
}

impl DownloadsBridge {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, speeds: Mutex::new(Speeds::default()) }
    }

    pub async fn dispatch(&self, app: &App, method: &str, params: &Params) -> Result<Option<Value>, BridgeError> {
        let downloads = &app.library.downloads_repository;
        let filter = &app.library.download_filter_settings_repository;
        let reply = match method {
            "downloads.snapshot" => self.snapshot(),
            "downloads.pause" => self.mutate(app, &required_str(params, "id")?, Some(&[DownloadStatus::Downloading]), "pause")?,
            "downloads.resume" => self.mutate(
                app,
                &required_str(params, "id")?,
                Some(&[DownloadStatus::Paused, DownloadStatus::Failed]),
                "resume",
            )?,
            "downloads.retry" => self.mutate(app, &required_str(params, "id")?, Some(&[DownloadStatus::Failed]), "retry")?,
            "downloads.remove" => self.mutate(app, &required_str(params, "id")?, None, "remove")?,
            "downloads.pauseAll" => {
                downloads.pause_active_downloads();
                self.snapshot()
            }
            "downloads.resumeAll" => {
                downloads.resume_paused_downloads();
                self.snapshot()
            }
            "downloads.markSeen" => {
                downloads.ensure_loaded();
                downloads.mark_completed_seen();
                self.snapshot()
            }
            "downloads.openFolder" => {
                // Only the app's own downloads folder, never an arbitrary path.
                if !super::downloads_platform_downloader::open_downloads_directory(&downloads.downloads_dir()) {
                    return Err(BridgeError::new("PLATFORM_UNAVAILABLE", "The downloads folder could not be opened on this device"));
                }
                self.snapshot()
            }
            "downloads.filter.setMaxSizeBytes" => {
                let bytes = required_i64(params, "bytes")?;
                if bytes <= 0 {
                    return Err(invalid("bytes must be positive"));
                }
                filter.set_max_size_bytes(bytes);
                self.filter_snapshot()
            }
            "downloads.filter.setShowUnknownSize" => {
                filter.set_show_unknown_size_streams(required_bool(params, "enabled")?);
                self.filter_snapshot()
            }
            "downloads.filter.setBitrateLimitEnabled" => {
                filter.set_bitrate_limit_enabled(required_bool(params, "enabled")?);
                self.filter_snapshot()
            }
            "downloads.filter.setDataUse" => {
                let value = required_str(params, "preset")?;
                let preset = [DataUsePreset::LOW, DataUsePreset::BALANCED, DataUsePreset::HIGH, DataUsePreset::CUSTOM]
                    .into_iter()
                    .find(|p| format!("{p:?}").eq_ignore_ascii_case(&value))
                    .ok_or_else(|| invalid("Unknown data use level"))?;
                filter.set_data_use(preset);
                self.filter_snapshot()
            }
            "downloads.filter.setTierBitrateKbps" => {
                let value = required_str(params, "tier")?;
                let tier = SETTING_TIERS
                    .into_iter()
                    .find(|t| format!("{t:?}").eq_ignore_ascii_case(&value))
                    .ok_or_else(|| invalid("Unsupported resolution"))?;
                let kbps = required_i64(params, "kbps")?;
                if kbps <= 0 {
                    return Err(invalid("kbps must be positive"));
                }
                filter.set_tier_bitrate_kbps(tier, kbps.min(i32::MAX as i64) as i32);
                self.filter_snapshot()
            }
            "downloads.filter.setScaleBitrateByCodec" => {
                filter.set_scale_bitrate_by_codec(required_bool(params, "enabled")?);
                self.filter_snapshot()
            }
            "downloads.filter.reset" => {
                filter.reset_to_defaults();
                self.filter_snapshot()
            }
            _ => return Ok(None),
        };
        Ok(Some(reply))
    }

    pub fn snapshot(&self) -> Value {
        let app = self.core.app();
        let downloads = &app.library.downloads_repository;
        downloads.ensure_loaded();
        let items = downloads.ui_state.with(|s| s.items.clone());
        self.update_speeds(&items);
        let progress = app.watch.watch_progress_repository.ui_state.value();
        let pattern = library_poster_pattern(&app);
        json!({
            "items": items.iter().map(|item| self.item_json(&app, item, &progress, &pattern)).collect::<Vec<_>>(),
            "hasUnseenCompleted": downloads.has_unseen_completed.value(),
            "filter": self.filter_snapshot(),
        })
    }

    pub fn filter_snapshot(&self) -> Value {
        let app = self.core.app();
        let repository = &app.library.download_filter_settings_repository;
        let config = repository.snapshot();
        let mut sources: Vec<String> = config.allowed_sources.iter().map(lower).collect();
        sources.sort();
        let levels = |tier: StreamResolutionTier| {
            let balanced = DownloadFilterConfig::default_tier_bitrate_kbps(tier);
            Value::Object(DataUsePreset::LEVELS.iter().map(|l| (lower(l), json!(l.scale(balanced)))).collect::<Map<_, _>>())
        };
        let tiers: &[StreamResolutionTier] = &SETTING_TIERS;
        let mut json = json!({
            "maxResolution": lower(config.max_resolution),
            "allowedSources": sources,
            "maxSizeBytes": config.max_size_bytes,
            "showUnknownSizeStreams": config.show_unknown_size_streams,
            "minMaxSizeBytes": repository.min_max_size_bytes,
            "maxMaxSizeBytes": DownloadFilterConfig::MAX_MAX_SIZE_BYTES,
            "bitrateLimitEnabled": config.bitrate_limit_enabled,
            "maxBitrateKbps": config.max_bitrate_kbps,
            "scaleBitrateByCodec": config.scale_bitrate_by_codec,
            "minMaxBitrateKbps": DownloadFilterConfig::MIN_MAX_BITRATE_KBPS,
            "maxMaxBitrateKbps": DownloadFilterConfig::MAX_MAX_BITRATE_KBPS,
        });
        // A second literal keeps the macro under its recursion limit.
        let data_use = json!({
            "dataUse": lower(config.data_use_preset()),
            "resolutions": tiers.iter().map(lower).collect::<Vec<_>>(),
            "tierLimitsKbps": by_tier(tiers, |t| json!(config.tier_bitrate_kbps(t))),
            "levelKbps": levels(StreamResolutionTier::FHD_1080),
            "choicesKbps": by_tier(tiers, |t| json!(bitrate_choices_kbps(t))),
            "previewLevelKbps": by_tier(&PREVIEW_RESOLUTIONS, levels),
            "releaseBandsKbps": by_tier(&PREVIEW_RESOLUTIONS, |t| json!(release_bands_kbps(t))),
            "hevcBitrateFactor": StreamCodec::HEVC.bitrate_factor(),
        });
        if let (Value::Object(all), Value::Object(extra)) = (&mut json, data_use) {
            all.extend(extra);
        }
        json
    }

    /// Existing downloads of the same movie or episode are left untouched until the caller confirms
    /// replacement. Kotlin defaults: video = null, replaceExistingConfirmed = false.
    pub fn enqueue(&self, stream: &StreamItem, meta: &MetaDetails, video: Option<&MetaVideo>, replace_existing_confirmed: bool) -> DownloadEnqueueBridgeResult {
        let app = self.core.app();
        let downloads = &app.library.downloads_repository;
        downloads.ensure_loaded();
        let season = video.and_then(|v| v.season);
        let episode = video.and_then(|v| v.episode);
        let key = match (season, episode) {
            (Some(s), Some(e)) => format!("{}|{s}|{e}", meta.id.trim()),
            _ => format!("{}|movie", meta.id.trim()),
        };
        let existing = downloads.ui_state.with(|s| s.items.iter().find(|i| i.logical_content_key() == key).cloned());
        if let Some(existing) = existing {
            if !replace_existing_confirmed {
                let progress = app.watch.watch_progress_repository.ui_state.value();
                let existing_download = self.item_json(&app, &existing, &progress, &library_poster_pattern(&app));
                return DownloadEnqueueBridgeResult::RequiresReplacementConfirmation { existing_download };
            }
        }
        let video_id = video.map(|v| v.id.as_str()).or(meta.default_video_id.as_deref()).unwrap_or(&meta.id);
        let result = downloads.enqueue_from_stream(
            &meta.type_,
            video_id,
            &meta.id,
            &meta.type_,
            &meta.name,
            meta.logo.as_deref(),
            meta.poster.as_deref(),
            meta.background.as_deref(),
            season,
            episode,
            video.map(|v| v.title.as_str()),
            video.and_then(|v| v.thumbnail.as_deref()),
            stream,
        );
        DownloadEnqueueBridgeResult::Enqueued { result, snapshot: self.snapshot() }
    }

    /// Returns an internal repository item only when it resolves to a playable local file.
    pub fn get_playable_item(&self, download_id: &str) -> Option<DownloadItem> {
        let app = self.core.app();
        let downloads = &app.library.downloads_repository;
        downloads.ensure_loaded();
        let find = || downloads.ui_state.with(|s| s.items.iter().find(|i| i.id == download_id).cloned());
        let item = find()?;
        if !item.is_playable() || downloads.playable_local_file_uri(&item).map_or(true, |u| u.trim().is_empty()) {
            return None;
        }
        find().filter(|i| i.status == DownloadStatus::Completed)
    }

    fn mutate(&self, app: &App, id: &str, allowed: Option<&[DownloadStatus]>, operation: &str) -> Result<Value, BridgeError> {
        let downloads = &app.library.downloads_repository;
        downloads.ensure_loaded();
        let find = || downloads.ui_state.with(|s| s.items.iter().find(|i| i.id == id).cloned());
        let current = find().ok_or_else(|| BridgeError::new("DOWNLOAD_NOT_FOUND", "Download does not exist"))?;
        // Same title check as Kotlin `KidsBridge.requireMedia`.
        KidsBridge::authorize(app, "library.add", &json!({ "type": current.parent_meta_type, "id": current.parent_meta_id }))?;
        if allowed.is_some_and(|a| !a.contains(&current.status)) {
            return Err(BridgeError::new(
                "INVALID_DOWNLOAD_STATE",
                format!("Cannot {operation} a download in {} state", lower(current.status)),
            ));
        }
        match operation {
            "pause" => downloads.pause_download(id),
            "resume" => downloads.resume_download(id),
            "retry" => downloads.retry_download(id),
            _ => downloads.cancel_download(id),
        }
        let failed = if operation == "remove" {
            find().is_some().then(|| "Download could not be removed".to_string())
        } else {
            let expected = if operation == "pause" { DownloadStatus::Paused } else { DownloadStatus::Downloading };
            (find().map(|i| i.status) != Some(expected)).then(|| format!("Download could not be {operation}"))
        };
        match failed {
            Some(message) => Err(BridgeError::new("DOWNLOAD_OPERATION_FAILED", message)),
            None => Ok(self.snapshot()),
        }
    }

    fn item_json(&self, app: &App, item: &DownloadItem, progress: &WatchProgressUiState, poster_pattern: &str) -> Value {
        let watch = item.watch_status(progress, || {
            app.watch.watched_repository.is_watched(&item.parent_meta_id, &item.parent_meta_type, item.season_number, item.episode_number)
        });
        let speed = self.speeds.lock().speeds.get(&item.id).copied();
        let custom_poster = custom_poster_url(item, poster_pattern);
        let mut json = json!({
            "id": item.id, "contentType": item.content_type, "parentMetaId": item.parent_meta_id,
            "parentMetaType": item.parent_meta_type, "videoId": item.video_id, "title": item.title,
            "logo": item.logo, "poster": item.poster, "background": item.background,
            "seasonNumber": item.season_number, "episodeNumber": item.episode_number,
            "episodeTitle": item.episode_title, "episodeThumbnail": item.episode_thumbnail,
            "streamTitle": item.stream_title, "streamSubtitle": item.stream_subtitle, "providerName": item.provider_name,
        });
        let extra = json!({
            "fileName": item.file_name, "status": lower(item.status),
            "downloadedBytes": item.downloaded_bytes, "totalBytes": item.total_bytes,
            "progress": item.progress_fraction() as f64, "error": item.error_message,
            "createdAtEpochMs": item.created_at_epoch_ms, "updatedAtEpochMs": item.updated_at_epoch_ms,
            "playable": item.is_playable(),
            "bytesPerSecond": speed,
            "watched": watch.is_watched, "watchProgress": watch.progress as f64, "remainingMs": watch.remaining_ms,
            "customPoster": custom_poster,
        });
        if let (Value::Object(all), Value::Object(extra)) = (&mut json, extra) {
            all.extend(extra);
        }
        json
    }

    /// Same smoothing as upstream's DownloadSpeedTracker, sampled whenever the downloads state is published.
    fn update_speeds(&self, items: &[DownloadItem]) {
        let mut state = self.speeds.lock();
        let downloading: Vec<&DownloadItem> = items.iter().filter(|i| i.status == DownloadStatus::Downloading).collect();
        for item in &downloading {
            let sample = (item.downloaded_bytes, item.updated_at_epoch_ms);
            let Some((bytes, at)) = state.samples.insert(item.id.clone(), sample) else { continue };
            let elapsed = item.updated_at_epoch_ms - at;
            let received = item.downloaded_bytes - bytes;
            if elapsed <= 0 || received < 0 {
                continue;
            }
            let speed = received * 1_000 / elapsed;
            let smoothed = state.speeds.get(&item.id).map_or(speed, |old| (old * 7 + speed * 3) / 10);
            state.speeds.insert(item.id.clone(), smoothed);
        }
        state.samples.retain(|id, _| downloading.iter().any(|i| &i.id == id));
        state.speeds.retain(|id, _| downloading.iter().any(|i| &i.id == id));
    }
}

fn library_poster_pattern(app: &App) -> String {
    let posters = &app.home.custom_poster_url_repository;
    posters.ensure_loaded();
    if posters.enabled_screens.with(|s| s.contains(&CustomPosterScreen::Library)) {
        posters.pattern.value()
    } else {
        String::new()
    }
}

fn custom_poster_url(item: &DownloadItem, pattern: &str) -> Option<String> {
    if pattern.trim().is_empty() {
        return None;
    }
    let content_type = if item.parent_meta_type.eq_ignore_ascii_case("movie") { "movie" } else { "series" };
    let ids = CustomPosterUrlResolver::extract_ids(&item.parent_meta_id, None);
    CustomPosterUrlResolver::resolve(pattern, &ids, content_type, "poster")
        .filter(|url| item.poster_artwork().as_deref() != Some(url.as_str()))
}
