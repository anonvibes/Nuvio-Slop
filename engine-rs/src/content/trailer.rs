//! features/trailer/*.kt (common, fullCommon, desktop) (stage 1: types and signatures).
#![allow(dead_code, unused_variables)]

use std::sync::Arc;

use crate::core::Core;

#[derive(Clone, Debug, PartialEq)]
pub struct TrailerPlaybackSource {
    pub video_url: String,
    pub audio_url: Option<String>,
}

pub struct TrailerPlaybackResolver {
    core: Arc<Core>,
}
impl TrailerPlaybackResolver {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub async fn resolve_from_you_tube_url(&self, youtube_url: &str) -> Option<TrailerPlaybackSource> { todo!() }
    pub async fn resolve_single_url_from_you_tube_url(&self, youtube_url: &str) -> Option<String> { todo!() }
    pub async fn resolve_web_playable_from_you_tube_url(&self, youtube_url: &str) -> Option<TrailerPlaybackSource> { todo!() }
}

/// fullCommonMain InAppYouTubeExtractor.kt + TrailerExtractionPlatform.desktop.kt.
pub struct InAppYouTubeExtractor {
    core: Arc<Core>,
}
impl InAppYouTubeExtractor {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub async fn extract_playback_source(&self, youtube_url: &str) -> Option<TrailerPlaybackSource> { todo!() }
    pub async fn extract_single_url(&self, youtube_url: &str) -> Option<String> { todo!() }
    pub async fn extract_web_playable_source(&self, youtube_url: &str) -> Option<TrailerPlaybackSource> { todo!() }
}

/// TrailerResolveGuard.kt (clock injectable for tests).
pub struct TrailerResolveGuard {}
impl TrailerResolveGuard {
    pub fn new(clock: Box<dyn Fn() -> i64 + Send + Sync>) -> Self { todo!() }
    pub fn should_skip(&self, key: &str) -> bool { todo!() }
    pub fn record_success(&self) { todo!() }
    pub fn record_failure(&self, key: &str) { todo!() }
    pub fn record_degraded(&self) { todo!() }
}

// HlsSlimMaster.kt
pub fn slim_hls_master(master_text: &str, master_url: &str) -> Option<String> { todo!() }
pub fn hls_attributes(line: &str) -> std::collections::BTreeMap<String, String> { todo!() }
pub fn absolute_hls_uri(master_url: &str, uri: &str) -> String { todo!() }
