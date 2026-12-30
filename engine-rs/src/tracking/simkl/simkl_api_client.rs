//! SimklApiClient.kt.
use std::sync::Arc;

use async_trait::async_trait;
use futures::StreamExt;
use rand::Rng;
use serde::Deserialize;

use crate::core::Core;

use super::simkl_platform::{build_simkl_api_url, simkl_now_epoch_ms, simkl_request_headers, SIMKL_API_BASE_URL};

const SIMKL_MAX_RESPONSE_BODY_BYTES: usize = 8 * 1024 * 1024;
const GET_INTERVAL_MS: i64 = 100;
const POST_INTERVAL_MS: i64 = 1_000;
const MAX_ATTEMPTS: usize = 5;
const SYNC_WRITE_LOCK_RETRY_DELAY_MS: i64 = 3_000;
const RETRY_JITTER_BOUND_MS: i64 = 1_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimklHttpMethod { Get, Post, Delete }
impl SimklHttpMethod {
    pub fn name(&self) -> &'static str { match self { Self::Get => "GET", Self::Post => "POST", Self::Delete => "DELETE" } }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimklRetryPolicy { TransientFailures, SyncWrite, Never }

#[derive(Clone)]
pub struct SimklApiRequest {
    pub method: SimklHttpMethod,
    pub path: String,
    pub query: Vec<(String, String)>,
    pub body: String,
    pub requires_authentication: bool,
    pub retry_policy: SimklRetryPolicy,
    pub scrobble_stop_conflict_is_success: bool,
}

impl SimklApiRequest {
    pub fn new(method: SimklHttpMethod, path: impl Into<String>) -> Self {
        Self {
            method,
            path: path.into(),
            query: Vec::new(),
            body: String::new(),
            requires_authentication: true,
            retry_policy: SimklRetryPolicy::TransientFailures,
            scrobble_stop_conflict_is_success: false,
        }
    }
}

#[derive(Clone)]
pub struct SimklApiResponse {
    pub status: u16,
    pub body: String,
    pub is_soft_success: bool,
}

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct SimklApiException {
    pub status: Option<u16>,
    pub error_code: Option<String>,
    pub message: String,
}

pub struct SimklRawResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl SimklRawResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

/// Kotlin `SimklHttpEngine`.
#[async_trait]
pub trait SimklHttpEngine: Send + Sync {
    async fn execute(&self, method: &str, url: &str, headers: &[(String, String)], body: &str) -> anyhow::Result<SimklRawResponse>;
}

/// `httpRequestRaw`: follows redirects, reads at most 8 MiB.
struct CoreEngine(Arc<Core>);

#[async_trait]
impl SimklHttpEngine for CoreEngine {
    async fn execute(&self, method: &str, url: &str, headers: &[(String, String)], body: &str) -> anyhow::Result<SimklRawResponse> {
        let method = reqwest::Method::from_bytes(method.as_bytes())?;
        let mut request = self.0.http.raw_following().request(method.clone(), url);
        for (name, value) in headers {
            request = request.header(name, value);
        }
        if method != reqwest::Method::GET {
            if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("Content-Type")) {
                let fallback = if method == reqwest::Method::POST { "application/x-www-form-urlencoded" } else { "application/json" };
                request = request.header("Content-Type", fallback);
            }
            request = request.body(body.to_string());
        }
        let response = request.send().await.map_err(crate::core::http::HttpError::from)?;
        let status = response.status().as_u16();
        let headers = response
            .headers()
            .iter()
            .filter_map(|(k, v)| v.to_str().ok().map(|v| (k.as_str().to_string(), v.to_string())))
            .collect();
        let mut bytes = Vec::new();
        let mut stream = response.bytes_stream();
        let mut truncated = false;
        while let Some(chunk) = stream.next().await {
            bytes.extend_from_slice(&chunk.map_err(crate::core::http::HttpError::from)?);
            if bytes.len() > SIMKL_MAX_RESPONSE_BODY_BYTES {
                bytes.truncate(SIMKL_MAX_RESPONSE_BODY_BYTES);
                truncated = true;
                break;
            }
        }
        let mut body = String::from_utf8_lossy(&bytes).into_owned();
        if truncated {
            body.push_str("\n...[truncated]");
        }
        Ok(SimklRawResponse { status, headers, body })
    }
}

#[derive(Default)]
struct RateState {
    next_get_at: i64,
    next_post_at: i64,
}

/// Kotlin `SimklApi.client`; `app.tracking.simkl_api`.
pub struct SimklApiClient {
    core: Arc<Core>,
    /// Both replaceable so a test can point at a fake server or a fake engine.
    pub base_url: parking_lot::RwLock<String>,
    pub engine: parking_lot::RwLock<Arc<dyn SimklHttpEngine>>,
    requests: tokio::sync::Mutex<RateState>,
}

impl SimklApiClient {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            base_url: parking_lot::RwLock::new(SIMKL_API_BASE_URL.to_string()),
            engine: parking_lot::RwLock::new(Arc::new(CoreEngine(core.clone()))),
            requests: tokio::sync::Mutex::new(RateState::default()),
            core,
        }
    }

    pub async fn execute(&self, request: SimklApiRequest) -> Result<SimklApiResponse, SimklApiException> {
        let mut rate = self.requests.lock().await;
        let token = if request.requires_authentication {
            let token = self.core.app().tracking.simkl_auth_repository.authorized_access_token();
            Some(token.filter(|t| !t.trim().is_empty()).ok_or_else(|| SimklApiException {
                status: Some(401),
                error_code: Some("authentication_required".into()),
                message: "Simkl authentication is required".into(),
            })?)
        } else {
            None
        };
        let max_attempts = if request.retry_policy == SimklRetryPolicy::Never { 1 } else { MAX_ATTEMPTS };
        let transport_failure = || SimklApiException {
            status: None,
            error_code: Some("transport_failure".into()),
            message: "Simkl request failed".into(),
        };
        let mut sync_write_lock_retried = false;
        for attempt in 0..max_attempts {
            let scheduled = if request.method == SimklHttpMethod::Get { rate.next_get_at } else { rate.next_post_at };
            let now = simkl_now_epoch_ms();
            if scheduled > now {
                sleep_ms(scheduled - now).await;
            }
            let engine = self.engine.read().clone();
            let url = build_simkl_api_url(&self.base_url.read(), &request.path, &request.query);
            let headers = simkl_request_headers(token.as_deref(), request.method == SimklHttpMethod::Post);
            let outcome = engine.execute(request.method.name(), &url, &headers, &request.body).await;
            let completed = simkl_now_epoch_ms();
            if request.method == SimklHttpMethod::Get {
                rate.next_get_at = rate.next_get_at.max(completed + GET_INTERVAL_MS);
            } else {
                rate.next_post_at = rate.next_post_at.max(completed + POST_INTERVAL_MS);
            }
            let response = match outcome {
                Ok(response) => response,
                Err(_) => {
                    if attempt == max_attempts - 1 {
                        return Err(transport_failure());
                    }
                    sleep_ms(retry_delay_ms(attempt, None, jitter())).await;
                    continue;
                }
            };
            log_sync_read_response(&request, &response, attempt + 1);

            if request.retry_policy == SimklRetryPolicy::SyncWrite
                && response.status == 400
                && !sync_write_lock_retried
                && error_envelope(&response.body).and_then(|e| e.error).as_deref() == Some("rate_limit")
                && attempt < max_attempts - 1
            {
                sync_write_lock_retried = true;
                sleep_ms(SYNC_WRITE_LOCK_RETRY_DELAY_MS).await;
                continue;
            }

            match classify_simkl_response(response.status, request.scrobble_stop_conflict_is_success) {
                SimklResponseAction::Success => {
                    return Ok(SimklApiResponse { status: response.status, body: response.body, is_soft_success: false })
                }
                SimklResponseAction::SoftSuccess => {
                    return Ok(SimklApiResponse { status: response.status, body: response.body, is_soft_success: true })
                }
                SimklResponseAction::Reauthenticate => {
                    if request.requires_authentication {
                        self.core.app().tracking.simkl_auth_repository.on_unauthorized_response();
                    }
                    return Err(to_api_exception(&response));
                }
                SimklResponseAction::Fail => return Err(to_api_exception(&response)),
                SimklResponseAction::Retry => {
                    if attempt == max_attempts - 1 {
                        return Err(to_api_exception(&response));
                    }
                    sleep_ms(retry_delay_ms(attempt, response.header("retry-after"), jitter())).await;
                }
            }
        }
        Err(transport_failure())
    }
}

async fn sleep_ms(ms: i64) {
    tokio::time::sleep(std::time::Duration::from_millis(ms.max(0) as u64)).await;
}

fn jitter() -> i64 {
    rand::thread_rng().gen_range(0..=RETRY_JITTER_BOUND_MS)
}

fn log_sync_read_response(request: &SimklApiRequest, response: &SimklRawResponse, attempt: usize) {
    if request.method != SimklHttpMethod::Get || !request.path.starts_with("/sync/") {
        return;
    }
    crate::core::log::line("SimklSync", &simkl_sync_response_log_message(request, response, attempt));
}

pub fn simkl_sync_response_log_message(request: &SimklApiRequest, response: &SimklRawResponse, attempt: usize) -> String {
    let mut keys: Vec<&str> = request.query.iter().map(|(k, _)| k.as_str()).collect();
    keys.sort_unstable();
    format!(
        "Simkl HTTP response: method={} path={} queryKeys=[{}] status={} attempt={attempt} contentType={} bodyChars={}",
        request.method.name(),
        request.path,
        keys.join(", "),
        response.status,
        response.header("content-type").unwrap_or("<missing>"),
        response.body.encode_utf16().count(),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimklResponseAction { Success, SoftSuccess, Reauthenticate, Retry, Fail }

pub fn classify_simkl_response(status: u16, scrobble_stop_conflict_is_success: bool) -> SimklResponseAction {
    match status {
        200..=299 => SimklResponseAction::Success,
        409 if scrobble_stop_conflict_is_success => SimklResponseAction::SoftSuccess,
        401 => SimklResponseAction::Reauthenticate,
        429 | 500 | 502 | 503 => SimklResponseAction::Retry,
        _ => SimklResponseAction::Fail,
    }
}

/// `attempt` is 0..=4.
pub fn retry_delay_ms(attempt: usize, retry_after_header: Option<&str>, jitter_ms: i64) -> i64 {
    let exponential = 1_000i64 << attempt.min(4);
    let retry_after = retry_after_header
        .and_then(|h| h.split(',').next())
        .and_then(|h| h.trim().parse::<i64>().ok())
        .map_or(0, |seconds| seconds.max(0).saturating_mul(1_000));
    exponential.max(retry_after).saturating_add(jitter_ms.clamp(0, 1_000)).min(60_000)
}

#[derive(Deserialize)]
struct SimklErrorEnvelope {
    error: Option<String>,
    message: Option<String>,
    error_description: Option<String>,
}

fn error_envelope(body: &str) -> Option<SimklErrorEnvelope> {
    if body.trim().is_empty() { None } else { serde_json::from_str(body).ok() }
}

fn to_api_exception(response: &SimklRawResponse) -> SimklApiException {
    let envelope = error_envelope(&response.body);
    let filled = |v: Option<&String>| v.filter(|s| !s.trim().is_empty()).cloned();
    let message = envelope
        .as_ref()
        .and_then(|e| filled(e.message.as_ref()).or_else(|| filled(e.error_description.as_ref())).or_else(|| filled(e.error.as_ref())))
        .unwrap_or_else(|| format!("Simkl request failed with HTTP {}", response.status));
    SimklApiException { status: Some(response.status), error_code: envelope.and_then(|e| e.error), message }
}
