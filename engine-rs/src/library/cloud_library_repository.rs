//! cloud/CloudLibraryRepository.kt + CloudLibraryProviderApi.kt + Torbox/Premiumize provider APIs (stage 2).

use std::sync::Arc;

use crate::core::{Core, StateFlow};
use super::cloud_library_models::{CloudLibraryFile, CloudLibraryItem, CloudLibraryPlaybackResult, CloudLibraryPlaybackTargetLookupResult, CloudLibraryUiState};

pub struct CloudLibraryRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<CloudLibraryUiState>,
}

impl CloudLibraryRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(CloudLibraryUiState::default()) }
    }
    pub fn ensure_loaded(&self) { todo!() }
    /// Kotlin `fun refresh()` (launches the refresh).
    pub fn refresh(&self) { todo!() }
    pub async fn find_playback_target_for_progress_result(&self, content_id: &str, video_id: &str) -> CloudLibraryPlaybackTargetLookupResult {
        let _ = (content_id, video_id);
        todo!()
    }
    pub async fn resolve_playback(&self, item: &CloudLibraryItem, file: &CloudLibraryFile) -> CloudLibraryPlaybackResult {
        let _ = (item, file);
        todo!()
    }
}
