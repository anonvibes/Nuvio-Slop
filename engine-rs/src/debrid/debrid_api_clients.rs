//! Port of DebridApiClients.kt (public surface used by other areas; stage 2 adds the rest).
use std::sync::Arc;

use crate::core::Core;
use super::*;

#[derive(Clone, Debug, PartialEq)]
pub struct DebridApiResponse<T> {
    pub status: u16,
    pub body: Option<T>,
    pub raw_body: String,
    pub is_successful: bool,
}

/// Kotlin `object TorboxApiClient`. `base_url` defaults to the real host; tests replace it.
pub struct TorboxApiClient { #[allow(dead_code)] core: Arc<Core>, pub base_url: String }
impl TorboxApiClient {
    pub fn new(core: Arc<Core>) -> Self { Self { core, base_url: "https://api.torbox.app".into() } }
    pub async fn validate_api_key(&self, _api_key: &str) -> bool { todo!() }
    pub async fn list_cloud_torrents(&self, _api_key: &str) -> anyhow::Result<DebridApiResponse<TorboxEnvelopeDto<Vec<TorboxCloudItemDto>>>> { todo!() }
    pub async fn list_cloud_usenet(&self, _api_key: &str) -> anyhow::Result<DebridApiResponse<TorboxEnvelopeDto<Vec<TorboxCloudItemDto>>>> { todo!() }
    pub async fn list_cloud_web_downloads(&self, _api_key: &str) -> anyhow::Result<DebridApiResponse<TorboxEnvelopeDto<Vec<TorboxCloudItemDto>>>> { todo!() }
    pub async fn request_cloud_torrent_download_link(&self, _api_key: &str, _torrent_id: &str, _file_id: &str) -> anyhow::Result<DebridApiResponse<TorboxEnvelopeDto<String>>> { todo!() }
    pub async fn request_cloud_usenet_download_link(&self, _api_key: &str, _usenet_id: &str, _file_id: &str) -> anyhow::Result<DebridApiResponse<TorboxEnvelopeDto<String>>> { todo!() }
    pub async fn request_cloud_web_download_link(&self, _api_key: &str, _web_id: &str, _file_id: &str) -> anyhow::Result<DebridApiResponse<TorboxEnvelopeDto<String>>> { todo!() }
}

/// Kotlin `object PremiumizeApiClient`.
pub struct PremiumizeApiClient { #[allow(dead_code)] core: Arc<Core>, pub base_url: String }
impl PremiumizeApiClient {
    pub fn new(core: Arc<Core>) -> Self { Self { core, base_url: "https://www.premiumize.me/api".into() } }
    pub async fn validate_api_key(&self, _api_key: &str) -> bool { todo!() }
    pub async fn list_all_items(&self, _api_key: &str) -> anyhow::Result<DebridApiResponse<PremiumizeItemListAllDto>> { todo!() }
    pub async fn item_details(&self, _api_key: &str, _id: &str) -> anyhow::Result<DebridApiResponse<PremiumizeItemDetailsDto>> { todo!() }
}
