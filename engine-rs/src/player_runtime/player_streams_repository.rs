//! Port of `features/player/PlayerStreamsRepository.kt`: the player's own stream fetcher
//! (sources and episodes panels), separate from the main StreamsRepository.

use std::sync::Arc;

use crate::core::{Core, StateFlow};
use crate::streams::StreamsUiState;

/// Kotlin `object PlayerStreamsRepository` (`app.player_runtime.player_streams_repository`).
pub struct PlayerStreamsRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub source_state: StateFlow<StreamsUiState>,
    pub episode_streams_state: StateFlow<StreamsUiState>,
}

impl PlayerStreamsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            source_state: StateFlow::new(StreamsUiState::default()),
            episode_streams_state: StateFlow::new(StreamsUiState::default()),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn load_sources(
        &self,
        r#type: &str,
        video_id: &str,
        season: Option<i32>,
        episode: Option<i32>,
        force_refresh: bool,
        content_title: Option<&str>,
        parent_meta_id: Option<&str>,
    ) {
        let _ = (r#type, video_id, season, episode, force_refresh, content_title, parent_meta_id);
        todo!()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn load_episode_streams(
        &self,
        r#type: &str,
        video_id: &str,
        season: Option<i32>,
        episode: Option<i32>,
        force_refresh: bool,
        content_title: Option<&str>,
        parent_meta_id: Option<&str>,
    ) {
        let _ = (r#type, video_id, season, episode, force_refresh, content_title, parent_meta_id);
        todo!()
    }

    pub fn stop_sources_loading(&self) {
        todo!()
    }

    pub fn pause_search_for_playback(&self) {
        todo!()
    }

    pub fn select_source_filter(&self, addon_id: Option<&str>) {
        let _ = addon_id;
        todo!()
    }

    pub fn select_episode_streams_filter(&self, addon_id: Option<&str>) {
        let _ = addon_id;
        todo!()
    }

    pub fn clear_episode_streams(&self) {
        todo!()
    }

    pub fn clear_all(&self) {
        todo!()
    }
}
