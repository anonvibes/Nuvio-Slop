//! Port of DirectDebridResolver.kt, DebridProviderApis.kt, DebridFileSelectors.kt.
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use crate::core::Core;
use crate::streams::StreamItem;

#[derive(Clone, Debug, PartialEq)]
pub enum DirectDebridPlayableResult { Success(StreamItem), MissingApiKey, NotCached, Stale, Error }

impl DirectDebridPlayableResult {
    /// Kotlin `DirectDebridPlayableResult.toastMessage()`.
    pub fn toast_message(&self) -> Option<String> { todo!() }
}

#[derive(Clone, Debug, PartialEq)]
pub enum DirectDebridResolveResult {
    Success { url: String, filename: Option<String>, video_size: Option<i64> },
    MissingApiKey, NotCached, Stale, Error,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DebridDeviceAuthorization {
    pub provider_id: String,
    pub device_code: String,
    pub user_code: String,
    pub verification_url: String,
    pub friendly_verification_url: String,
    pub interval_seconds: i32,
    pub expires_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DebridDeviceAuthorizationTokenResult { Authorized { access_token: String }, Pending, Expired, Unsupported, Failed { message: Option<String> } }

/// Kotlin `object DebridProviderApis` (+ `DebridProviderApi` implementations).
pub struct DebridProviderApis { #[allow(dead_code)] core: Arc<Core> }
impl DebridProviderApis {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub async fn validate_api_key(&self, _provider_id: &str, _api_key: &str) -> bool { todo!() }
    pub async fn start_device_authorization(&self, _provider_id: &str, _app_name: &str) -> anyhow::Result<Option<DebridDeviceAuthorization>> { todo!() }
    pub async fn redeem_device_authorization(&self, _provider_id: &str, _device_code: &str) -> DebridDeviceAuthorizationTokenResult { todo!() }
}

/// Kotlin `object DirectDebridPlaybackResolver`.
pub struct DirectDebridPlaybackResolver { #[allow(dead_code)] core: Arc<Core> }
impl DirectDebridPlaybackResolver {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub async fn resolve(&self, _stream: &StreamItem, _season: Option<i32>, _episode: Option<i32>, _force_refresh: bool) -> DirectDebridResolveResult { todo!() }
    pub async fn cached_playable_stream(&self, _stream: &StreamItem, _season: Option<i32>, _episode: Option<i32>) -> Option<StreamItem> { todo!() }
    pub fn should_resolve_to_playable_stream(&self, _stream: &StreamItem) -> bool { todo!() }
    pub async fn resolve_to_playable_stream(&self, _stream: &StreamItem, _season: Option<i32>, _episode: Option<i32>, _force_refresh: bool) -> DirectDebridPlayableResult { todo!() }
}
