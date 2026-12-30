//! downloads/DownloadsRepository.kt + DownloadsStorage(.desktop) + DownloadsPlatformDownloader(.desktop)
//! + DownloadsClock + DownloadsLiveStatusPlatform + DownloadSubtitles (bodies in stage 2).

use std::sync::Arc;

use crate::core::{Core, StateFlow};
use crate::streams::StreamItem;
use super::downloads_models::{DownloadEnqueueResult, DownloadItem, DownloadsUiState};

pub struct DownloadsRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<DownloadsUiState>,
    pub has_unseen_completed: StateFlow<bool>,
}

impl DownloadsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            ui_state: StateFlow::new(DownloadsUiState::default()),
            has_unseen_completed: StateFlow::new(false),
        }
    }

    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn mark_completed_seen(&self) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn find_playable_download_by_video_id(&self, video_id: Option<&str>) -> Option<DownloadItem> { let _ = video_id; todo!() }
    /// Kotlin defaults: seasonNumber/episodeNumber/videoId = null.
    pub fn find_playable_download(
        &self,
        parent_meta_id: &str,
        season_number: Option<i32>,
        episode_number: Option<i32>,
        video_id: Option<&str>,
    ) -> Option<DownloadItem> {
        let _ = (parent_meta_id, season_number, episode_number, video_id);
        todo!()
    }
    pub fn playable_local_file_uri(&self, item: &DownloadItem) -> Option<String> { let _ = item; todo!() }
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
        let _ = (content_type, video_id, parent_meta_id, parent_meta_type, title, logo, poster, background,
            season_number, episode_number, episode_title, episode_thumbnail, stream);
        todo!()
    }
    pub fn pause_download(&self, download_id: &str) { let _ = download_id; todo!() }
    pub fn pause_active_downloads(&self) { todo!() }
    pub fn resume_paused_downloads(&self) { todo!() }
    pub fn resume_download(&self, download_id: &str) { let _ = download_id; todo!() }
    pub fn retry_download(&self, download_id: &str) { let _ = download_id; todo!() }
    pub fn cancel_download(&self, download_id: &str) { let _ = download_id; todo!() }
    pub fn decode_items(&self, payload: &str) -> Vec<DownloadItem> { let _ = payload; todo!() }
    pub fn encode_items(&self, items: &[DownloadItem]) -> String { let _ = items; todo!() }
}
