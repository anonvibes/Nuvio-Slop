//! Port of p2p/P2pStreaming.kt, P2pSettingsStorage.desktop.kt, P2pStreamingEngine.desktop.kt,
//! DesktopEngineConfig.kt, DesktopEngineLibrary.kt.
use std::path::PathBuf;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use crate::core::{Core, StateFlow};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum P2pTorrentProfile { SOFT, BALANCED, FAST }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum P2pCacheSize { MEMORY_ONLY, NONE, GB_2, GB_5, GB_10 }
impl P2pCacheSize { pub fn bytes(&self) -> i64 { todo!() } }

#[derive(Clone, Debug, PartialEq)]
pub struct P2pSettingsUiState {
    pub p2p_enabled: bool,
    pub enable_upload: bool,
    pub hide_torrent_stats: bool,
    pub torrent_profile: P2pTorrentProfile,
    pub cache_size: P2pCacheSize,
}
impl Default for P2pSettingsUiState {
    fn default() -> Self { Self { p2p_enabled: false, enable_upload: true, hide_torrent_stats: false, torrent_profile: P2pTorrentProfile::BALANCED, cache_size: P2pCacheSize::GB_2 } }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct P2pCacheUiState { pub used_bytes: i64, pub protected_bytes: i64, pub is_clearing: bool, pub has_measurement: bool }

#[derive(Clone, Debug, PartialEq)]
pub struct P2pCacheClearResult { pub reclaimed_bytes: i64, pub remaining_bytes: i64, pub protected_bytes: i64 }

#[derive(Clone, Debug, PartialEq)]
pub struct P2pStreamRequest { pub info_hash: String, pub file_idx: Option<i32>, pub filename: Option<String>, pub trackers: Vec<String> }

#[derive(Clone, Debug, PartialEq)]
pub enum P2pStreamingState {
    Idle,
    Connecting { phase: String, download_speed: i64, upload_speed: i64, peers: i32, seeds: i32 },
    Streaming { download_speed: i64, upload_speed: i64, peers: i32, seeds: i32, buffer_progress: f32, total_progress: f32, downloaded_bytes: i64, delivered_bytes: i64 },
    Error { message: String },
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct P2pStreamingException(pub String);

/// Kotlin `object P2pSettingsRepository`.
pub struct P2pSettingsRepository { #[allow(dead_code)] core: Arc<Core>, pub ui_state: StateFlow<P2pSettingsUiState> }
impl P2pSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, ui_state: StateFlow::new(P2pSettingsUiState::default()) } }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn set_enable_upload(&self, _enabled: bool) { todo!() }
    pub fn set_hide_torrent_stats(&self, _enabled: bool) { todo!() }
    pub fn set_torrent_profile(&self, _profile: P2pTorrentProfile) { todo!() }
    pub fn set_cache_size(&self, _size: P2pCacheSize) { todo!() }
}

/// Kotlin `object P2pStreamingEngine` (desktop actual).
pub struct P2pStreamingEngine {
    #[allow(dead_code)] core: Arc<Core>,
    pub state: StateFlow<P2pStreamingState>,
    pub cache_state: StateFlow<P2pCacheUiState>,
}
impl P2pStreamingEngine {
    pub fn new(core: Arc<Core>) -> Self { Self { core, state: StateFlow::new(P2pStreamingState::Idle), cache_state: StateFlow::new(P2pCacheUiState::default()) } }
    pub async fn start_stream(&self, _request: P2pStreamRequest) -> Result<String, P2pStreamingException> { todo!() }
    pub async fn clear_cache(&self) -> anyhow::Result<P2pCacheClearResult> { todo!() }
    pub fn stop_stream(&self) { todo!() }
    pub fn shutdown(&self) { todo!() }
}

/// Kotlin `object DesktopEngineLibrary`.
pub struct DesktopEngineLibrary;
impl DesktopEngineLibrary { pub fn resolve() -> anyhow::Result<PathBuf> { todo!() } }

pub fn format_p2p_speed(_bytes_per_sec: i64) -> String { todo!() }
pub fn format_p2p_megabytes(_bytes: i64) -> String { todo!() }
pub fn canonical_p2p_info_hash(_info_hash: &str) -> String { todo!() }
pub fn build_p2p_magnet_uri(_info_hash: &str, _trackers: &[String]) -> String { todo!() }
