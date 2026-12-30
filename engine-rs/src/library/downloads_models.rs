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
    pub fn progress_fraction(&self) -> f32 { todo!() }
    pub fn logical_content_key(&self) -> String { todo!() }
    /// DownloadDisplay.kt `posterArtwork()`.
    pub fn poster_artwork(&self) -> Option<String> { todo!() }
    /// DownloadWatchStatus.kt `watchStatus(progressState)`.
    pub fn watch_status(&self, progress_state: &WatchProgressUiState) -> DownloadWatchStatus { let _ = progress_state; todo!() }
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
