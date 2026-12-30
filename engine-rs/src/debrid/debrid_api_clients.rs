//! Port of DebridApiClients.kt.
use std::collections::BTreeMap;
use std::sync::Arc;

use serde::de::DeserializeOwned;

use crate::content::{http_request_raw, DEFAULT_RAW_HTTP_RESPONSE_MAX_BYTES};
use crate::core::Core;
use super::*;

#[derive(Clone, Debug, PartialEq)]
pub struct DebridApiResponse<T> {
    pub status: u16,
    pub body: Option<T>,
    pub raw_body: String,
    pub is_successful: bool,
}

impl<T> DebridApiResponse<T> {
    pub fn new(status: u16, body: Option<T>, raw_body: String) -> Self {
        Self { status, body, raw_body, is_successful: (200..300).contains(&status) }
    }
}

// Keep each page bounded; season packs can contain large file arrays.
const CLOUD_LIST_RESPONSE_MAX_BYTES: usize = 16 * 1024 * 1024;

fn decode_body<T: DeserializeOwned>(body: &str) -> Option<T> {
    if body.trim().is_empty() {
        return None;
    }
    serde_json::from_str(body).ok()
}

fn headers(api_key: Option<&str>, content_type: Option<&str>) -> BTreeMap<String, String> {
    let mut headers = BTreeMap::new();
    if let Some(key) = api_key {
        headers.insert("Authorization".to_string(), format!("Bearer {key}"));
    }
    if let Some(content_type) = content_type {
        headers.insert("Content-Type".to_string(), content_type.to_string());
    }
    headers.insert("Accept".to_string(), "application/json".to_string());
    headers
}

async fn request<T: DeserializeOwned>(
    core: &Core,
    method: &str,
    url: &str,
    api_key: Option<&str>,
    body: &str,
    content_type: Option<&str>,
    max_response_body_bytes: usize,
) -> anyhow::Result<DebridApiResponse<T>> {
    let response = http_request_raw(core, method, url, &headers(api_key, content_type), body, true, max_response_body_bytes, None).await?;
    Ok(DebridApiResponse::new(response.status, decode_body(&response.body), response.body))
}

/// Java `String.hashCode()`.
pub(crate) fn java_string_hash(value: &str) -> i32 {
    value.encode_utf16().fold(0i32, |acc, unit| acc.wrapping_mul(31).wrapping_add(unit as i32))
}

fn multipart_form_body(boundary: &str, fields: &[(&str, &str)]) -> String {
    let mut body = String::new();
    for (name, value) in fields {
        body.push_str(&format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"));
    }
    body.push_str(&format!("--{boundary}--\r\n"));
    body
}

type CloudResponse = DebridApiResponse<TorboxEnvelopeDto<Vec<TorboxCloudItemDto>>>;

pub async fn fetch_torbox_cloud_pages<F, Fut>(mut fetch_page: F) -> anyhow::Result<CloudResponse>
where
    F: FnMut(usize, usize) -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<CloudResponse>>,
{
    let mut items: Vec<TorboxCloudItemDto> = Vec::new();
    let mut offset = 0usize;
    let mut limit = 100usize;
    loop {
        let mut response = fetch_page(offset, limit).await?;
        // Retry only a locally truncated response, never an API or decoding error.
        if response.is_successful && response.raw_body.ends_with("\n...[truncated]") {
            if limit <= 1 {
                anyhow::bail!("Torbox cloud item exceeds the response size limit.");
            }
            limit = (limit / 2).max(1);
            continue;
        }
        let ok = response.is_successful && response.body.as_ref().is_some_and(|e| e.success != Some(false));
        if !ok {
            return Ok(response);
        }
        let Some(mut envelope) = response.body.take() else { return Ok(response) };
        let page = envelope.data.take().unwrap_or_default();
        let size = page.len();
        items.extend(page);
        if size < limit {
            envelope.data = Some(items);
            response.body = Some(envelope);
            response.raw_body = String::new();
            return Ok(response);
        }
        offset += size;
    }
}

/// Kotlin `object TorboxApiClient`. `base_url` defaults to the real host; tests replace it.
pub struct TorboxApiClient { core: Arc<Core>, pub base_url: String }
impl TorboxApiClient {
    pub fn new(core: Arc<Core>) -> Self { Self { core, base_url: "https://api.torbox.app".into() } }

    async fn call<T: DeserializeOwned>(&self, method: &str, path: &str, api_key: Option<&str>, body: &str, content_type: Option<&str>) -> anyhow::Result<DebridApiResponse<T>> {
        let url = format!("{}{path}", self.base_url);
        request(&self.core, method, &url, api_key, body, content_type, DEFAULT_RAW_HTTP_RESPONSE_MAX_BYTES).await
    }

    pub async fn start_device_authorization(&self, app_name: &str) -> anyhow::Result<DebridApiResponse<TorboxEnvelopeDto<TorboxDeviceAuthorizationDto>>> {
        let path = format!("/v1/api/user/auth/device/start?{}", query_string(&[("app", Some(app_name))]));
        self.call("GET", &path, None, "", None).await
    }

    pub async fn redeem_device_authorization(&self, device_code: &str) -> anyhow::Result<DebridApiResponse<TorboxEnvelopeDto<TorboxDeviceTokenDto>>> {
        let body = serde_json::to_string(&TorboxDeviceTokenRequestDto { device_code: device_code.to_string() })?;
        self.call("POST", "/v1/api/user/auth/device/token", None, &body, Some("application/json")).await
    }

    /// Kotlin throws when the server cannot be reached; here that reads as "not valid".
    pub async fn validate_api_key(&self, api_key: &str) -> bool {
        let mut headers = BTreeMap::new();
        headers.insert("Authorization".to_string(), format!("Bearer {}", api_key.trim()));
        let url = format!("{}/v1/api/user/me", self.base_url);
        http_request_raw(&self.core, "GET", &url, &headers, "", true, DEFAULT_RAW_HTTP_RESPONSE_MAX_BYTES, None)
            .await
            .is_ok_and(|response| (200..300).contains(&response.status))
    }

    pub async fn check_cached(&self, api_key: &str, hashes: &[String]) -> anyhow::Result<DebridApiResponse<TorboxEnvelopeDto<BTreeMap<String, TorboxCachedItemDto>>>> {
        let body = serde_json::to_string(&TorboxCheckCachedRequestDto { hashes: hashes.to_vec() })?;
        self.call("POST", "/v1/api/torrents/checkcached?format=object", Some(api_key), &body, Some("application/json")).await
    }

    pub async fn create_torrent(&self, api_key: &str, magnet: &str) -> anyhow::Result<DebridApiResponse<TorboxEnvelopeDto<TorboxCreateTorrentDataDto>>> {
        let boundary = format!("NuvioDebrid{}", java_string_hash(magnet) as u32);
        let body = multipart_form_body(&boundary, &[("magnet", magnet), ("add_only_if_cached", "true"), ("allow_zip", "false")]);
        let content_type = format!("multipart/form-data; boundary={boundary}");
        self.call("POST", "/v1/api/torrents/createtorrent", Some(api_key), &body, Some(&content_type)).await
    }

    pub async fn get_torrent(&self, api_key: &str, id: i32) -> anyhow::Result<DebridApiResponse<TorboxEnvelopeDto<TorboxTorrentDataDto>>> {
        let id = id.to_string();
        let path = format!("/v1/api/torrents/mylist?{}", query_string(&[("id", Some(&id)), ("bypass_cache", Some("true"))]));
        self.call("GET", &path, Some(api_key), "", None).await
    }

    pub async fn list_cloud_torrents(&self, api_key: &str) -> anyhow::Result<CloudResponse> { self.list_cloud_items(api_key, "torrents").await }
    pub async fn list_cloud_usenet(&self, api_key: &str) -> anyhow::Result<CloudResponse> { self.list_cloud_items(api_key, "usenet").await }
    pub async fn list_cloud_web_downloads(&self, api_key: &str) -> anyhow::Result<CloudResponse> { self.list_cloud_items(api_key, "webdl").await }

    async fn list_cloud_items(&self, api_key: &str, kind: &str) -> anyhow::Result<CloudResponse> {
        fetch_torbox_cloud_pages(|offset, limit| {
            let url = format!("{}/v1/api/{kind}/mylist?offset={offset}&limit={limit}", self.base_url);
            async move { request(&self.core, "GET", &url, Some(api_key), "", None, CLOUD_LIST_RESPONSE_MAX_BYTES).await }
        })
        .await
    }

    pub async fn request_download_link(&self, api_key: &str, torrent_id: i32, file_id: Option<i32>) -> anyhow::Result<DebridApiResponse<TorboxEnvelopeDto<String>>> {
        let file_id = file_id.map(|id| id.to_string());
        self.request_dl(api_key, "torrents", "torrent_id", &torrent_id.to_string(), file_id.as_deref()).await
    }

    pub async fn request_cloud_torrent_download_link(&self, api_key: &str, torrent_id: &str, file_id: &str) -> anyhow::Result<DebridApiResponse<TorboxEnvelopeDto<String>>> {
        self.request_dl(api_key, "torrents", "torrent_id", torrent_id, Some(file_id)).await
    }
    pub async fn request_cloud_usenet_download_link(&self, api_key: &str, usenet_id: &str, file_id: &str) -> anyhow::Result<DebridApiResponse<TorboxEnvelopeDto<String>>> {
        self.request_dl(api_key, "usenet", "usenet_id", usenet_id, Some(file_id)).await
    }
    pub async fn request_cloud_web_download_link(&self, api_key: &str, web_id: &str, file_id: &str) -> anyhow::Result<DebridApiResponse<TorboxEnvelopeDto<String>>> {
        self.request_dl(api_key, "webdl", "web_id", web_id, Some(file_id)).await
    }

    async fn request_dl(&self, api_key: &str, kind: &str, id_name: &str, id: &str, file_id: Option<&str>) -> anyhow::Result<DebridApiResponse<TorboxEnvelopeDto<String>>> {
        let query = query_string(&[
            ("token", Some(api_key)),
            (id_name, Some(id)),
            ("file_id", file_id),
            ("zip_link", Some("false")),
            ("redirect", Some("false")),
            ("append_name", Some("false")),
        ]);
        self.call("GET", &format!("/v1/api/{kind}/requestdl?{query}"), Some(api_key), "", None).await
    }
}

/// Kotlin `object PremiumizeApiClient`.
pub struct PremiumizeApiClient { core: Arc<Core>, pub base_url: String }
impl PremiumizeApiClient {
    pub fn new(core: Arc<Core>) -> Self { Self { core, base_url: "https://www.premiumize.me".into() } }

    async fn call<T: DeserializeOwned>(&self, method: &str, path: &str, api_key: Option<&str>, body: &str, content_type: Option<&str>) -> anyhow::Result<DebridApiResponse<T>> {
        let url = format!("{}{path}", self.base_url);
        request(&self.core, method, &url, api_key, body, content_type, DEFAULT_RAW_HTTP_RESPONSE_MAX_BYTES).await
    }

    async fn form<T: DeserializeOwned>(&self, path: &str, api_key: Option<&str>, fields: &[(&str, &str)]) -> anyhow::Result<DebridApiResponse<T>> {
        let body = fields
            .iter()
            .map(|(key, value)| format!("{}={}", encode_form_value(key), encode_form_value(value)))
            .collect::<Vec<_>>()
            .join("&");
        self.call("POST", path, api_key, &body, Some("application/x-www-form-urlencoded")).await
    }

    /// Kotlin throws when the server cannot be reached; here that reads as "not valid".
    pub async fn validate_api_key(&self, api_key: &str) -> bool {
        self.account_info(api_key.trim()).await.is_ok_and(|response| {
            response.is_successful
                && response.body.and_then(|b| b.status).is_some_and(|s| s.eq_ignore_ascii_case("success"))
        })
    }

    pub async fn start_device_authorization(&self, client_id: &str) -> anyhow::Result<DebridApiResponse<PremiumizeDeviceAuthorizationDto>> {
        self.form("/token", None, &[("response_type", "device_code"), ("client_id", client_id)]).await
    }

    pub async fn redeem_device_authorization(&self, client_id: &str, device_code: &str) -> anyhow::Result<DebridApiResponse<PremiumizeDeviceTokenDto>> {
        self.form("/token", None, &[("grant_type", "device_code"), ("code", device_code), ("client_id", client_id)]).await
    }

    pub async fn account_info(&self, api_key: &str) -> anyhow::Result<DebridApiResponse<PremiumizeAccountInfoDto>> {
        self.call("GET", "/api/account/info", Some(api_key), "", None).await
    }

    pub async fn list_all_items(&self, api_key: &str) -> anyhow::Result<DebridApiResponse<PremiumizeItemListAllDto>> {
        self.call("GET", "/api/item/listall", Some(api_key), "", None).await
    }

    pub async fn item_details(&self, api_key: &str, id: &str) -> anyhow::Result<DebridApiResponse<PremiumizeItemDetailsDto>> {
        let path = format!("/api/item/details?{}", query_string(&[("id", Some(id))]));
        self.call("GET", &path, Some(api_key), "", None).await
    }

    pub async fn direct_download(&self, api_key: &str, source: &str) -> anyhow::Result<DebridApiResponse<PremiumizeDirectDownloadDto>> {
        self.form("/api/transfer/directdl", Some(api_key), &[("src", source)]).await
    }

    pub async fn check_cache(&self, api_key: &str, items: &[String]) -> anyhow::Result<DebridApiResponse<PremiumizeCacheCheckDto>> {
        let fields: Vec<(&str, &str)> = items.iter().map(|item| ("items[]", item.as_str())).collect();
        self.form("/api/cache/check", Some(api_key), &fields).await
    }
}
