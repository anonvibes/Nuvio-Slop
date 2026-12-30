//! Port of AddonSubtitleLoader.kt, SubtitleRepository.kt, SubtitleForwarder.kt, VideoHashComputation.kt,
//! PlayerStartupSubtitles.kt and SubtitleCacheProvider(.desktop).kt.

use std::collections::HashMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::core::{Core, StateFlow};
use crate::streams::{StreamBehaviorHints, StreamSubtitle};

use super::external_player_platform::SubtitleInput;
use super::subtitle_audio_models::AddonSubtitle;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubtitleAddonRequest {
    pub url: String,
    pub addon_id: String,
    pub addon_name: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SubtitleRequestExtras {
    pub filename: Option<String>,
    pub video_size: Option<i64>,
    pub video_hash: Option<String>,
}

impl SubtitleRequestExtras {
    pub fn to_path_segment(&self) -> Option<String> { todo!() }
    pub fn from(hints: &StreamBehaviorHints, source_url: Option<&str>) -> Option<SubtitleRequestExtras> { let _ = (hints, source_url); todo!() }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct SubtitleLoadingProgress {
    pub completed: i32,
    pub total: i32,
}

pub fn build_subtitle_request_url(base_url: &str, type_: &str, video_id: &str, extras: Option<&SubtitleRequestExtras>) -> String {
    let _ = (base_url, type_, video_id, extras);
    todo!()
}

pub fn is_local_subtitle_uri(uri: &str) -> bool { let _ = uri; todo!() }
/// Kotlin `StreamSubtitle.toAddonSubtitle()`.
pub fn to_addon_subtitle(subtitle: &StreamSubtitle) -> AddonSubtitle { let _ = subtitle; todo!() }
pub fn merge_stream_and_addon_subtitles(stream_subtitles: &[StreamSubtitle], addon_subtitles: &[AddonSubtitle]) -> Vec<AddonSubtitle> {
    let _ = (stream_subtitles, addon_subtitles);
    todo!()
}

/// Kotlin `computeVideoHash` (OpenSubtitles hash): (hash, file size).
pub async fn compute_video_hash(core: &Core, url: &str, headers: &HashMap<String, String>) -> Option<(String, i64)> {
    let _ = (core, url, headers);
    todo!()
}

/// Kotlin `object SubtitleRepository`.
pub struct SubtitleRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub addon_subtitles: StateFlow<Vec<AddonSubtitle>>,
    pub is_loading: StateFlow<bool>,
    pub loading_progress: StateFlow<Option<SubtitleLoadingProgress>>,
}

impl SubtitleRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            addon_subtitles: StateFlow::new(Vec::new()),
            is_loading: StateFlow::new(false),
            loading_progress: StateFlow::new(None),
        }
    }
    pub fn fetch_addon_subtitles(&self, type_: &str, video_id: &str, extras: Option<SubtitleRequestExtras>) {
        let _ = (type_, video_id, extras);
        todo!()
    }
    pub fn fetch_addon_subtitles_with_hash_computation(
        &self,
        type_: &str,
        video_id: &str,
        extras: Option<SubtitleRequestExtras>,
        source_url: &str,
        source_headers: HashMap<String, String>,
        on_extras_updated: Box<dyn Fn(SubtitleRequestExtras) + Send + Sync>,
    ) {
        let _ = (type_, video_id, extras, source_url, source_headers, on_extras_updated);
        todo!()
    }
    pub fn clear(&self) { todo!() }
}

/// Kotlin `object SubtitleForwarder`.
pub struct SubtitleForwarder {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl SubtitleForwarder {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub async fn fetch_for_external_player(
        &self,
        type_: &str,
        video_id: &str,
        preferred_language: &str,
        secondary_language: Option<&str>,
        extras: Option<SubtitleRequestExtras>,
        timeout_ms: i64,
    ) -> Option<Vec<SubtitleInput>> {
        let _ = (type_, video_id, preferred_language, secondary_language, extras, timeout_ms);
        todo!()
    }
}

pub fn forwarded_subtitle_languages(preferred_language: &str, secondary_language: Option<&str>) -> Vec<String> {
    let _ = (preferred_language, secondary_language);
    todo!()
}

/// Kotlin `SubtitleCacheProvider` (desktop actual).
pub struct SubtitleCacheProvider {
    #[allow(dead_code)]
    core: Arc<Core>,
}

impl SubtitleCacheProvider {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub async fn cache_for_external_player(&self, subtitles: Vec<SubtitleInput>) -> Option<Vec<SubtitleInput>> {
        let _ = subtitles;
        todo!()
    }
}
