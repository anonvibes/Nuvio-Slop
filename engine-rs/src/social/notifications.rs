//! Kotlin features/notifications/* (models, repository, storage, desktop platform) and core/deeplink.
//! The desktop notification platform schedules nothing (every call is a no-op), so none is ported.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::storage::profile_key;
use crate::core::{Core, StateFlow};

pub const EPISODE_RELEASE_NOTIFICATIONS_STORE: &str = "nuvio_episode_release_notifications";
const PAYLOAD_KEY: &str = "episode_release_notifications";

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

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct StoredEpisodeReleaseNotificationsPayload {
    pub enabled: bool,
    pub followed_shows: Vec<TrackedFollowedShow>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackedFollowedShow {
    pub content_id: String,
    pub content_type: String,
    pub followed_on_iso_date: String,
}

pub struct EpisodeReleaseNotificationsRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<EpisodeReleaseNotificationsUiState>,
    has_loaded: AtomicBool,
}

impl EpisodeReleaseNotificationsRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            ui_state: StateFlow::new(EpisodeReleaseNotificationsUiState::default()),
            has_loaded: AtomicBool::new(false),
        }
    }

    pub fn ensure_loaded(&self) {
        if !self.has_loaded.load(Ordering::SeqCst) {
            self.load_from_disk();
        }
    }

    pub fn on_profile_changed(&self) {
        self.load_from_disk();
    }

    pub fn clear_local_state(&self) {
        self.has_loaded.store(false, Ordering::SeqCst);
        self.ui_state.set(EpisodeReleaseNotificationsUiState::default());
    }

    /// Kotlin `applyFromSyncEnabled`.
    pub fn apply_from_sync_enabled(&self, enabled: bool) {
        self.ensure_loaded();
        if self.ui_state.value().is_enabled == enabled {
            return;
        }
        self.ui_state.modify(|s| {
            s.is_enabled = enabled;
            s.is_loading = false;
            s.is_sending_test = false;
            s.status_message = None;
            s.error_message = None;
        });
        self.persist();
    }

    fn key(&self) -> String {
        profile_key(PAYLOAD_KEY, self.core.app().account.profile_repository.active_profile_id())
    }

    fn load_from_disk(&self) {
        self.has_loaded.store(true, Ordering::SeqCst);
        let payload = self.core.storage.store(EPISODE_RELEASE_NOTIFICATIONS_STORE).get_string(&self.key()).unwrap_or_default();
        let stored = serde_json::from_str::<StoredEpisodeReleaseNotificationsPayload>(payload.trim()).ok();
        self.ui_state.set(EpisodeReleaseNotificationsUiState {
            is_enabled: stored.map(|s| s.enabled).unwrap_or(false),
            ..Default::default()
        });
    }

    fn persist(&self) {
        let payload = StoredEpisodeReleaseNotificationsPayload {
            enabled: self.ui_state.value().is_enabled,
            followed_shows: Vec::new(),
        };
        self.core.storage.store(EPISODE_RELEASE_NOTIFICATIONS_STORE).put_json(&self.key(), &payload);
    }
}

pub fn build_tracked_show_key(r#type: &str, id: &str) -> String {
    format!("{}:{}", normalize_series_type(r#type), id.trim())
}

pub fn normalize_series_type(r#type: &str) -> String {
    let lower = r#type.trim().to_lowercase();
    match lower.as_str() {
        "tv" | "show" | "series" | "tvshow" => "series".to_string(),
        _ => lower,
    }
}

pub fn is_series_library_type(r#type: &str) -> bool {
    normalize_series_type(r#type) == "series"
}

/// Kotlin `buildMetaDeepLinkUrl` (Ktor `encodeURLParameter`: only unreserved characters stay).
pub fn build_meta_deep_link_url(r#type: &str, id: &str) -> String {
    fn encode(value: &str) -> String {
        let mut out = String::new();
        for byte in value.bytes() {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
                out.push(byte as char);
            } else {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
        out
    }
    format!("nuvio://meta?type={}&id={}", encode(r#type.trim()), encode(id.trim()))
}
