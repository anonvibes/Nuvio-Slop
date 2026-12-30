//! AddonPlatform.kt + AddonPlatform.desktop.kt + AddonHttpClient.kt (stage 1: signatures).
#![allow(dead_code, unused_variables)]

use std::collections::BTreeMap;

pub const DEFAULT_RAW_HTTP_RESPONSE_MAX_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug, PartialEq)]
pub struct RawHttpResponse {
    pub status: u16,
    pub status_text: String,
    pub url: String,
    pub body: String,
    pub headers: BTreeMap<String, String>,
    pub body_bytes: Vec<u8>,
}

/// An add-on answered with an error status.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct HttpStatusException {
    pub status: u16,
    pub message: String,
}

/// Free functions take the core (Kotlin used a global client).
pub async fn http_get_text(core: &crate::core::Core, url: &str) -> anyhow::Result<String> { todo!() }
pub async fn http_get_text_with_headers(core: &crate::core::Core, url: &str, headers: &BTreeMap<String, String>) -> anyhow::Result<String> { todo!() }
pub async fn http_post_json_with_headers(core: &crate::core::Core, url: &str, body: &str, headers: &BTreeMap<String, String>) -> anyhow::Result<String> { todo!() }
#[allow(clippy::too_many_arguments)]
pub async fn http_request_raw(
    core: &crate::core::Core,
    method: &str,
    url: &str,
    headers: &BTreeMap<String, String>,
    body: &str,
    follow_redirects: bool,
    max_response_body_bytes: usize,
    body_bytes: Option<&[u8]>,
) -> anyhow::Result<RawHttpResponse> { todo!() }
pub async fn fetch_addon_response_text(core: &crate::core::Core, url: &str, force_refresh: bool) -> anyhow::Result<String> { todo!() }
