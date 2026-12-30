//! downloads/DownloadsModels.kt + DownloadWatchStatus.kt + DownloadDisplay.kt

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::player_settings::SubtitleAddonRequest;
use crate::streams::StreamSubtitle;
use crate::watch::WatchProgressUiState;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DownloadStatus {
    Downloading,
    Paused,
    Completed,
    Failed,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadItem {
    pub id: String,
    pub content_type: String,
    pub parent_meta_id: String,
    pub parent_meta_type: String,
    pub video_id: String,
    pub title: String,
    #[serde(default)]
    pub logo: Option<String>,
    #[serde(default)]
    pub poster: Option<String>,
    #[serde(default)]
    pub background: Option<String>,
    #[serde(default)]
    pub season_number: Option<i32>,
    #[serde(default)]
    pub episode_number: Option<i32>,
    #[serde(default)]
    pub episode_title: Option<String>,
    #[serde(default)]
    pub episode_thumbnail: Option<String>,
    pub stream_title: String,
    #[serde(default)]
    pub stream_subtitle: Option<String>,
    pub provider_name: String,
    #[serde(default)]
    pub provider_addon_id: Option<String>,
    pub source_url: String,
    #[serde(default)]
    pub source_headers: BTreeMap<String, String>,
    #[serde(default)]
    pub source_response_headers: BTreeMap<String, String>,
    #[serde(default)]
    pub subtitle_requests: Vec<SubtitleAddonRequest>,
    #[serde(default)]
    pub source_subtitles: Vec<StreamSubtitle>,
    #[serde(default)]
    pub local_file_uri: Option<String>,
    pub file_name: String,
    pub status: DownloadStatus,
    #[serde(default)]
    pub downloaded_bytes: i64,
    #[serde(default)]
    pub total_bytes: Option<i64>,
    #[serde(default)]
    pub expected_bytes: Option<i64>,
    #[serde(default)]
    pub error_message: Option<String>,
    pub created_at_epoch_ms: i64,
    pub updated_at_epoch_ms: i64,
}

impl DownloadItem {
    pub fn is_episode(&self) -> bool { self.season_number.is_some() && self.episode_number.is_some() }
    pub fn is_playable(&self) -> bool {
        self.status == DownloadStatus::Completed && self.local_file_uri.as_deref().map_or(false, |u| !u.trim().is_empty())
    }
    pub fn progress_fraction(&self) -> f32 {
        let Some(total) = self.total_bytes.filter(|t| *t > 0) else { return 0.0 };
        ((self.downloaded_bytes as f64 / total as f64) as f32).clamp(0.0, 1.0)
    }
    pub fn logical_content_key(&self) -> String {
        if self.is_episode() {
            format!("{}|{}|{}", self.parent_meta_id.trim(), self.season_number.unwrap_or(-1), self.episode_number.unwrap_or(-1))
        } else {
            format!("{}|movie", self.parent_meta_id.trim())
        }
    }
    /// DownloadDisplay.kt `posterArtwork()`.
    pub fn poster_artwork(&self) -> Option<String> {
        [&self.poster, &self.background, &self.episode_thumbnail].into_iter().flatten().find(|v| !v.trim().is_empty()).cloned()
    }
    /// DownloadWatchStatus.kt `watchStatus(progressState)`; `is_marked_watched` asks the watched repository.
    pub fn watch_status(&self, progress_state: &WatchProgressUiState, is_marked_watched: impl FnOnce() -> bool) -> DownloadWatchStatus {
        let entry = progress_state.progress_for_video(&self.video_id, Some(&self.parent_meta_id), self.season_number, self.episode_number);
        if let Some(entry) = entry.as_ref().filter(|e| !e.is_effectively_completed() && e.progress_fraction() > 0.0) {
            let remaining_ms = if entry.duration_ms > 0 { (entry.duration_ms - entry.last_position_ms).max(0) } else { 0 };
            return DownloadWatchStatus { is_watched: false, progress: entry.progress_fraction(), remaining_ms };
        }
        let is_watched = entry.is_some_and(|e| e.is_effectively_completed()) || is_marked_watched();
        DownloadWatchStatus { is_watched, ..Default::default() }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DownloadsUiState {
    pub items: Vec<DownloadItem>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DownloadEnqueueResult {
    Started,
    Replaced,
    MissingUrl,
    UnsupportedFormat,
}

/// DownloadWatchStatus.kt
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DownloadWatchStatus {
    pub is_watched: bool,
    pub progress: f32,
    pub remaining_ms: i64,
}
