//! Stateless helpers: StreamParser, StreamTitlePreference, StreamClearKeys, PlaybackUrlCredentials,
//! PlaybackAvailability, FilenameEpisodeMatcher, StreamContextStore, YouTubeStreamResolver.
use std::collections::HashMap;
use parking_lot::Mutex;
use serde_json::Value;
use super::stream_models::{StreamItem, StreamProxyHeaders};

/// Kotlin `object StreamParser`.
pub struct StreamParser;
impl StreamParser {
    pub fn parse(_payload: &str, _addon_name: &str, _addon_id: &str, _addon_logo: Option<&str>) -> anyhow::Result<Vec<StreamItem>> { todo!() }
}

/// Kotlin `JsonObject.toProxyHeaders()`.
pub fn to_proxy_headers(_obj: &serde_json::Map<String, Value>) -> Option<StreamProxyHeaders> { todo!() }

/// Kotlin `JsonElement?.toStreamClearKeys()`.
pub fn to_stream_clear_keys(_element: Option<&Value>) -> Option<String> { todo!() }

/// Kotlin `String.hasLikelyExpiringPlaybackCredentials()`.
pub fn has_likely_expiring_playback_credentials(_url: &str) -> bool { todo!() }

/// Kotlin `AddonManifest.supportsStream(type, videoId)`.
pub fn supports_stream(_manifest: &crate::content::AddonManifest, _type_: &str, _video_id: &str) -> bool { todo!() }

/// Kotlin `object StreamTitlePreference`.
pub struct StreamTitlePreference;
impl StreamTitlePreference {
    pub fn order(_streams: &[StreamItem], _content_title: Option<&str>, _enabled: bool) -> Vec<StreamItem> { todo!() }
    pub fn is_deprioritized(_stream: &StreamItem, _streams: &[StreamItem], _content_title: Option<&str>, _enabled: bool) -> bool { todo!() }
}

/// Kotlin `object FilenameEpisodeMatcher`; stage 2 copies its functions.
pub struct FilenameEpisodeMatcher;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct StreamContext { pub pause_description: Option<String> }

/// Kotlin `object StreamContextStore`.
pub struct StreamContextStore { inner: Mutex<(i64, HashMap<i64, StreamContext>)> }
impl Default for StreamContextStore { fn default() -> Self { Self { inner: Mutex::new((1, HashMap::new())) } } }
impl StreamContextStore {
    pub fn put(&self, _context: StreamContext) -> i64 { let _ = &self.inner; todo!() }
    pub fn get(&self, _context_id: i64) -> Option<StreamContext> { todo!() }
    pub fn remove(&self, _context_id: i64) { todo!() }
    pub fn clear(&self) { todo!() }
}

pub type ExtractSingleUrl = std::sync::Arc<dyn Fn(String) -> futures::future::BoxFuture<'static, Option<String>> + Send + Sync>;

/// Kotlin `class YouTubeStreamResolver(inAppPlaybackEnabled, extractSingleUrl)`.
pub struct YouTubeStreamResolver { pub in_app_playback_enabled: bool, pub extract_single_url: ExtractSingleUrl }
impl YouTubeStreamResolver {
    pub fn new(in_app_playback_enabled: bool, extract_single_url: ExtractSingleUrl) -> Self { Self { in_app_playback_enabled, extract_single_url } }
    pub async fn resolve(&self, _stream: &StreamItem) -> Option<StreamItem> { todo!() }
    pub fn watch_url(video_id: &str) -> String { format!("https://www.youtube.com/watch?v={video_id}") }
}
