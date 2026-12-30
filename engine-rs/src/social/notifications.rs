//! Kotlin features/notifications/* (models, repository, storage, desktop platform).

use std::sync::Arc;

use crate::core::{Core, StateFlow};

pub const EPISODE_RELEASE_NOTIFICATIONS_STORE: &str = "nuvio_episode_release_notifications";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EpisodeReleaseNotificationsUiState {
    pub is_enabled: bool,
    pub is_loading: bool,
    pub permission_granted: bool,
    pub scheduled_count: i32,
    pub test_target_title: Option<String>,
    pub is_sending_test: bool,
    pub status_message: Option<String>,
    pub error_message: Option<String>,
}

pub struct EpisodeReleaseNotificationsRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub ui_state: StateFlow<EpisodeReleaseNotificationsUiState>,
}

impl EpisodeReleaseNotificationsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, ui_state: StateFlow::new(EpisodeReleaseNotificationsUiState::default()) }
    }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
}

pub fn normalize_series_type(r#type: &str) -> String { let _ = r#type; todo!() }
pub fn is_series_library_type(r#type: &str) -> bool { normalize_series_type(r#type) == "series" }
