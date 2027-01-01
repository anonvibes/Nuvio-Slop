//! AddonPlatform.kt + AddonPlatform.desktop.kt + AddonHttpClient.kt.

use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::{Map, Value};

use crate::core::Core;

use super::addon_models::encode_unsafe_http_url_characters;

pub const DEFAULT_RAW_HTTP_RESPONSE_MAX_BYTES: usize = 1024 * 1024;
const TRUNCATION_SUFFIX: &str = "\n...[truncated]";
/// Connect, read and whole-call timeouts of the Kotlin add-on client.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const USER_AGENT: &str = "okhttp/4.12.0";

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

/// Kotlin `desktopHttpClient`: its own client, as add-ons are given longer to connect than other calls.
fn client(core: &Core, follow_redirects: bool) -> &'static reqwest::Client {
    static CLIENTS: std::sync::OnceLock<(reqwest::Client, reqwest::Client)> = std::sync::OnceLock::new();
    let (plain, following) = CLIENTS.get_or_init(|| {
        let build = |policy: reqwest::redirect::Policy| {
            reqwest::Client::builder()
                .connect_timeout(REQUEST_TIMEOUT)
                .read_timeout(REQUEST_TIMEOUT)
                .dns_resolver(core.dns_settings.resolver())
                .redirect(policy)
                .use_rustls_tls()
                .build()
                .expect("add-on http client")
        };
        (build(reqwest::redirect::Policy::none()), build(reqwest::redirect::Policy::limited(20)))
    });
    if follow_redirects { following } else { plain }
}

fn build_request(
    client: &reqwest::Client,
    method: &str,
    url: &str,
    headers: &BTreeMap<String, String>,
    body: &str,
    body_bytes: Option<&[u8]>,
) -> anyhow::Result<reqwest::RequestBuilder> {
    let method = method.trim().to_uppercase();
    let method = if method.is_empty() { "GET".to_string() } else { method };
    let allows_body = matches!(method.as_str(), "POST" | "PUT" | "PATCH" | "DELETE");
    let mut request = client
        .request(reqwest::Method::from_bytes(method.as_bytes())?, encode_unsafe_http_url_characters(url))
        .timeout(REQUEST_TIMEOUT);
    let mut content_type = None;
    let mut has_user_agent = false;
    for (key, value) in headers {
        if key.eq_ignore_ascii_case("Accept-Encoding") {
            continue;
        }
        if key.eq_ignore_ascii_case("Content-Type") {
            content_type = Some(value.clone());
            continue;
        }
        if key.trim().is_empty() || value.trim().is_empty() {
            continue;
        }
        has_user_agent |= key.eq_ignore_ascii_case("User-Agent");
        request = request.header(key.as_str(), value.as_str());
    }
    if !has_user_agent {
        request = request.header("User-Agent", USER_AGENT);
    }
    if allows_body {
        let content_type = content_type.unwrap_or_else(|| {
            if method == "POST" { "application/x-www-form-urlencoded".to_string() } else { "application/json".to_string() }
        });
        let bytes = body_bytes.map(<[u8]>::to_vec).unwrap_or_else(|| body.as_bytes().to_vec());
        request = request.header("Content-Type", content_type).body(bytes);
    } else if let Some(content_type) = content_type.filter(|v| !v.trim().is_empty()) {
        request = request.header("Content-Type", content_type);
    }
    Ok(request)
}

fn decode(bytes: &[u8], content_type: Option<&str>) -> String {
    let charset = content_type.and_then(|value| {
        value.split(';').skip(1).find_map(|part| {
            let (name, value) = part.split_once('=')?;
            name.trim().eq_ignore_ascii_case("charset").then(|| value.trim().trim_matches('"').to_string())
        })
    });
    let encoding = charset
        .and_then(|name| encoding_rs::Encoding::for_label(name.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);
    encoding.decode(bytes).0.into_owned()
}

fn with_defaults(defaults: &[(&str, &str)], headers: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut out: BTreeMap<String, String> = defaults.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    out.extend(headers.iter().map(|(k, v)| (k.clone(), v.clone())));
    out
}

/// Free functions take the core (Kotlin used a global client).
pub async fn http_get_text(core: &Core, url: &str) -> anyhow::Result<String> {
    http_get_text_with_headers(core, url, &BTreeMap::new()).await
}

pub async fn http_get_text_with_headers(core: &Core, url: &str, headers: &BTreeMap<String, String>) -> anyhow::Result<String> {
    let headers = with_defaults(&[("Accept", "application/json")], headers);
    let response = build_request(client(core, true), "GET", url, &headers, "", None)?.send().await?;
    let status = response.status();
    let content_type = response.headers().get("content-type").and_then(|v| v.to_str().ok()).map(str::to_string);
    let bytes = response.bytes().await?;
    let payload = decode(&bytes, content_type.as_deref());
    if !status.is_success() {
        let status = status.as_u16();
        return Err(HttpStatusException { status, message: format!("Request failed with HTTP {status}") }.into());
    }
    if payload.trim().is_empty() {
        anyhow::bail!("Empty response body");
    }
    Ok(payload)
}

/// Cancellable by dropping the future (Kotlin's `cancellable` flag): writes that must finish
/// should be spawned by the caller.
#[allow(clippy::too_many_arguments)]
pub async fn http_request_raw(
    core: &Core,
    method: &str,
    url: &str,
    headers: &BTreeMap<String, String>,
    body: &str,
    follow_redirects: bool,
    max_response_body_bytes: usize,
    body_bytes: Option<&[u8]>,
) -> anyhow::Result<RawHttpResponse> {
    let mut response = build_request(client(core, follow_redirects), method, url, headers, body, body_bytes)?.send().await?;
    let status = response.status();
    let final_url = response.url().to_string();
    let mut out_headers: BTreeMap<String, String> = BTreeMap::new();
    for (name, value) in response.headers() {
        let value = String::from_utf8_lossy(value.as_bytes()).into_owned();
        out_headers
            .entry(name.as_str().to_lowercase())
            .and_modify(|all| {
                all.push(',');
                all.push_str(&value);
            })
            .or_insert(value);
    }
    let mut bytes = Vec::new();
    let mut truncated = false;
    while let Some(chunk) = response.chunk().await? {
        let remaining = max_response_body_bytes - bytes.len();
        if chunk.len() > remaining {
            bytes.extend_from_slice(&chunk[..remaining]);
            truncated = true;
            break;
        }
        bytes.extend_from_slice(&chunk);
    }
    let mut text = decode(&bytes, out_headers.get("content-type").map(String::as_str));
    if truncated {
        text.push_str(TRUNCATION_SUFFIX);
    }
    Ok(RawHttpResponse {
        status: status.as_u16(),
        status_text: status.canonical_reason().unwrap_or("").to_string(),
        url: final_url,
        body: text,
        headers: out_headers,
        body_bytes: bytes,
    })
}

pub async fn fetch_addon_response_text(core: &Core, url: &str, force_refresh: bool) -> anyhow::Result<String> {
    if force_refresh {
        let headers = BTreeMap::from([("Cache-Control".to_string(), "no-cache, no-store".to_string())]);
        http_get_text_with_headers(core, url, &headers).await
    } else {
        http_get_text(core, url).await
    }
}

// ---- AddonStorage (desktop actual) ----

pub(crate) struct AddonStorage;

impl AddonStorage {
    const CACHED_MANIFESTS_KEY: &'static str = "cached_manifest_payloads";

    fn store(core: &Core) -> std::sync::Arc<crate::core::Store> {
        core.storage.store("nuvio_addons")
    }

    pub fn load_installed_addon_urls(core: &Core, profile_id: i32) -> Vec<String> {
        let store = Self::store(core);
        let key = format!("installed_addon_urls_{profile_id}");
        let Some(text) = store.get_string(&key) else { return Vec::new() };
        serde_json::from_str(&text).unwrap_or_else(|_| {
            store.keep_unreadable(&key, &text);
            Vec::new()
        })
    }

    pub fn save_installed_addon_urls(core: &Core, profile_id: i32, urls: &[String]) {
        Self::store(core).put_json(&format!("installed_addon_urls_{profile_id}"), &urls.to_vec());
    }

    pub fn load_addon_enabled_states(core: &Core, profile_id: i32) -> Vec<(String, bool)> {
        let store = Self::store(core);
        let key = format!("addon_enabled_states_{profile_id}");
        let Some(text) = store.get_string(&key) else { return Vec::new() };
        serde_json::from_str::<Map<String, Value>>(&text)
            .ok()
            .and_then(|map| map.into_iter().map(|(k, v)| v.as_bool().map(|b| (k, b))).collect::<Option<Vec<_>>>())
            .unwrap_or_else(|| {
                store.keep_unreadable(&key, &text);
                Vec::new()
            })
    }

    pub fn save_addon_enabled_states(core: &Core, profile_id: i32, states: &[(String, bool)]) {
        let map: Map<String, Value> = states.iter().map(|(k, v)| (k.clone(), Value::Bool(*v))).collect();
        Self::store(core).put_json(&format!("addon_enabled_states_{profile_id}"), &map);
    }

    pub fn remove_unreadable_copies(core: &Core, profile_id: i32) {
        let copies = ["unreadable_installed_addon_urls", "unreadable_addon_enabled_states", "addons_wait_for_server"]
            .map(|name| format!("{name}_{profile_id}"));
        Self::store(core).remove_all(copies.iter().map(String::as_str));
    }

    /// True when the saved list could not be read, until `server_copy_seen`, also after a restart: the
    /// local list is incomplete and must not replace the server's. Ask before loading the list.
    pub fn waits_for_server_copy(core: &Core, profile_id: i32) -> bool {
        let store = Self::store(core);
        let key = format!("addons_wait_for_server_{profile_id}");
        if !store.is_readable() || store.get_boolean(&key) == Some(true) {
            return true;
        }
        let text = |name: &str| store.get_string(&format!("{name}_{profile_id}")).filter(|t| !t.trim().is_empty());
        let damaged = text("installed_addon_urls").is_some_and(|t| serde_json::from_str::<Vec<String>>(&t).is_err())
            || text("addon_enabled_states").is_some_and(|t| serde_json::from_str::<BTreeMap<String, bool>>(&t).is_err());
        if damaged {
            crate::core::storage::quietly(|| store.put_boolean(&key, true));
        }
        damaged
    }

    pub fn server_copy_seen(core: &Core, profile_id: i32) {
        Self::store(core).remove(&format!("addons_wait_for_server_{profile_id}"));
    }

    pub fn load_cached_manifests(core: &Core) -> Option<String> {
        Self::store(core).get_string(Self::CACHED_MANIFESTS_KEY)
    }

    pub fn save_cached_manifests(core: &Core, payload: &str) {
        Self::store(core).put_string(Self::CACHED_MANIFESTS_KEY, Some(payload).filter(|p| !p.trim().is_empty()));
    }

    pub fn is_addon_defaults_seeded(core: &Core, profile_id: i32) -> bool {
        Self::store(core).get_boolean(&format!("addon_defaults_seeded_{profile_id}")).unwrap_or(false)
    }

    pub fn mark_addon_defaults_seeded(core: &Core, profile_id: i32) {
        Self::store(core).put_boolean(&format!("addon_defaults_seeded_{profile_id}"), true);
    }
}
