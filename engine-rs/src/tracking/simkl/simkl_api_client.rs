//! SimklApiClient.kt.
use std::sync::Arc;

use async_trait::async_trait;
use futures::StreamExt;
use rand::Rng;
use serde::Deserialize;

use crate::core::time::now_millis;
use crate::core::Core;

use super::simkl_platform::{build_simkl_api_url, simkl_request_headers, SIMKL_API_BASE_URL};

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

/// Time as the client sees it, replaceable so a test need not wait out rate limits and retries.
#[async_trait]
pub trait SimklClock: Send + Sync {
    fn now_ms(&self) -> i64 {
        now_millis()
    }
    async fn sleep(&self, ms: i64) {
        tokio::time::sleep(std::time::Duration::from_millis(ms.max(0) as u64)).await;
    }
    fn jitter_ms(&self) -> i64 {
        rand::thread_rng().gen_range(0..=RETRY_JITTER_BOUND_MS)
    }
}

struct SystemClock;
#[async_trait]
impl SimklClock for SystemClock {}

#[derive(Default)]
struct RateState {
    next_get_at: i64,
    next_post_at: i64,
}

/// Kotlin `SimklApi.client`; `app.tracking.simkl_api`.
pub struct SimklApiClient {
    core: Arc<Core>,
    /// Replaceable so a test can use a fake engine.
    pub engine: parking_lot::RwLock<Arc<dyn SimklHttpEngine>>,
    pub clock: parking_lot::RwLock<Arc<dyn SimklClock>>,
    requests: tokio::sync::Mutex<RateState>,
}

impl SimklApiClient {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            engine: parking_lot::RwLock::new(Arc::new(CoreEngine(core.clone()))),
            clock: parking_lot::RwLock::new(Arc::new(SystemClock)),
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
        let clock = self.clock.read().clone();
        for attempt in 0..max_attempts {
            let scheduled = if request.method == SimklHttpMethod::Get { rate.next_get_at } else { rate.next_post_at };
            let now = clock.now_ms();
            if scheduled > now {
                clock.sleep(scheduled - now).await;
            }
            let engine = self.engine.read().clone();
            let url = build_simkl_api_url(SIMKL_API_BASE_URL, &request.path, &request.query);
            let headers = simkl_request_headers(token.as_deref(), request.method == SimklHttpMethod::Post);
            let outcome = engine.execute(request.method.name(), &url, &headers, &request.body).await;
            let completed = clock.now_ms();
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
                    clock.sleep(retry_delay_ms(attempt, None, clock.jitter_ms())).await;
                    continue;
                }
            };
            log_sync_read_response(&request, &response, attempt + 1);

            if request.retry_policy == SimklRetryPolicy::SyncWrite
                && response.status == 400
                && !sync_write_lock_retried
                // Simkl sends the write lock as RATE_LIMIT and the burst limit in lowercase.
                && error_envelope(&response.body).and_then(|e| e.error).is_some_and(|e| e.eq_ignore_ascii_case("rate_limit"))
                && attempt < max_attempts - 1
            {
                sync_write_lock_retried = true;
                clock.sleep(SYNC_WRITE_LOCK_RETRY_DELAY_MS).await;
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
                    // A spent daily allowance does not clear in a second.
                    if attempt == max_attempts - 1 || is_daily_quota_exceeded(&response) {
                        return Err(to_api_exception(&response));
                    }
                    clock.sleep(retry_delay_ms(attempt, response.header("retry-after"), clock.jitter_ms())).await;
                }
            }
        }
        Err(transport_failure())
    }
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

fn is_daily_quota_exceeded(response: &SimklRawResponse) -> bool {
    response.status == 429
        && matches!(
            error_envelope(&response.body).and_then(|e| e.error).as_deref(),
            Some("user_limit_exceeded" | "app_limit_exceeded")
        )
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

/// A fake Simkl on a clock that only moves when the client sleeps.
#[cfg(test)]
pub(crate) mod test_support {
    use std::sync::atomic::{AtomicI64, Ordering};

    use parking_lot::Mutex;

    use super::*;
    use crate::app::App;
    use crate::tracking::simkl::simkl_platform::SimklAuthStorage;

    pub struct Request {
        pub url: String,
        pub headers: Vec<(String, String)>,
        pub body: String,
        pub at_ms: i64,
    }

    impl Request {
        pub fn header(&self, name: &str) -> Option<&str> {
            self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
        }
    }

    #[derive(Default)]
    pub struct Fake {
        responses: Mutex<Vec<SimklRawResponse>>,
        pub requests: Mutex<Vec<Request>>,
        pub sleeps: Mutex<Vec<i64>>,
        now: AtomicI64,
        pub response_duration_ms: AtomicI64,
    }

    struct Engine(Arc<Fake>);

    #[async_trait]
    impl SimklHttpEngine for Engine {
        async fn execute(&self, _method: &str, url: &str, headers: &[(String, String)], body: &str) -> anyhow::Result<SimklRawResponse> {
            let fake = &self.0;
            fake.requests.lock().push(Request {
                url: url.to_string(),
                headers: headers.to_vec(),
                body: body.to_string(),
                at_ms: fake.now.load(Ordering::SeqCst),
            });
            let mut responses = fake.responses.lock();
            anyhow::ensure!(!responses.is_empty(), "no answer left");
            fake.now.fetch_add(fake.response_duration_ms.load(Ordering::SeqCst), Ordering::SeqCst);
            Ok(responses.remove(0))
        }
    }

    struct Clock(Arc<Fake>);

    #[async_trait]
    impl SimklClock for Clock {
        fn now_ms(&self) -> i64 {
            self.0.now.load(Ordering::SeqCst)
        }
        async fn sleep(&self, ms: i64) {
            self.0.sleeps.lock().push(ms);
            self.0.now.fetch_add(ms, Ordering::SeqCst);
        }
        fn jitter_ms(&self) -> i64 {
            0
        }
    }

    pub fn answer(status: u16, body: &str) -> SimklRawResponse {
        SimklRawResponse { status, headers: Vec::new(), body: body.to_string() }
    }

    /// A signed-in app whose Simkl client talks to the fake.
    pub fn signed_in(responses: Vec<SimklRawResponse>) -> (Arc<App>, Arc<Fake>) {
        let app = App::new(Core::for_tests(None));
        SimklAuthStorage::save_access_token(&app.core, Some("token"));
        let fake = Arc::new(Fake { responses: Mutex::new(responses), ..Default::default() });
        *app.tracking.simkl_api.engine.write() = Arc::new(Engine(fake.clone()));
        *app.tracking.simkl_api.clock.write() = Arc::new(Clock(fake.clone()));
        (app, fake)
    }
}

/// SimklApiClientTest.kt.
#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use super::test_support::{answer, signed_in};
    use super::*;

    fn get(path: &str) -> SimklApiRequest {
        SimklApiRequest::new(SimklHttpMethod::Get, path)
    }

    fn post(path: &str, body: &str) -> SimklApiRequest {
        let mut request = SimklApiRequest::new(SimklHttpMethod::Post, path);
        request.body = body.to_string();
        request
    }

    fn single_use(path: &str) -> SimklApiRequest {
        let mut request = post(path, "{}");
        request.requires_authentication = false;
        request.retry_policy = SimklRetryPolicy::Never;
        request
    }

    fn sync_write(path: &str) -> SimklApiRequest {
        let mut request = post(path, "{}");
        request.retry_policy = SimklRetryPolicy::SyncWrite;
        request
    }

    fn has_metadata(url: &str) -> bool {
        ["client_id=", "app-name=", "app-version="].iter().all(|k| url.contains(k))
    }

    #[test]
    fn response_classification_retries_only_documented_transient_statuses() {
        use SimklResponseAction::{Fail, Reauthenticate, Retry, SoftSuccess, Success};
        for (status, expected) in [
            (200, Success), (401, Reauthenticate), (429, Retry), (500, Retry), (502, Retry), (503, Retry),
            (400, Fail), (409, Fail), (412, Fail),
        ] {
            assert_eq!(classify_simkl_response(status, false), expected, "{status}");
        }
        assert_eq!(classify_simkl_response(409, true), SoftSuccess);
    }

    #[test]
    fn retry_schedule_uses_exponential_backoff_and_respects_retry_after() {
        for (attempt, expected) in [1_000, 2_000, 4_000, 8_000, 16_000].into_iter().enumerate() {
            assert_eq!(retry_delay_ms(attempt, None, 0), expected);
        }
        assert_eq!(retry_delay_ms(0, Some("30"), 250), 30_250);
        assert_eq!(retry_delay_ms(0, Some("120"), 1_000), 60_000);
    }

    #[test]
    fn callers_cannot_override_mandatory_application_metadata() {
        let query = ["client_id", "app-name", "app-version"].map(|k| (k.to_string(), "spoofed".to_string()));
        let url = build_simkl_api_url("https://api.simkl.com", "/sync/activities", &query);
        assert!(!url.contains("spoofed"), "{url}");
    }

    #[tokio::test]
    async fn every_request_carries_metadata_query_and_required_headers() {
        let (app, fake) = signed_in(vec![answer(200, "{}")]);
        app.tracking.simkl_api.execute(get("/sync/activities")).await.expect("answer");
        let requests = fake.requests.lock();
        assert_eq!(requests.len(), 1);
        let request = &requests[0];
        assert!(has_metadata(&request.url), "{}", request.url);
        assert_eq!(request.header("Authorization"), Some("Bearer token"));
        assert_eq!(request.header("Accept"), Some("application/json"));
        assert!(request.header("User-Agent").expect("agent").contains('/'));
    }

    #[tokio::test]
    async fn bodyless_post_sends_json_content_type_without_inventing_a_payload() {
        let (app, fake) = signed_in(vec![answer(200, "{}")]);
        app.tracking.simkl_api.execute(post("/users/settings", "")).await.expect("answer");
        let requests = fake.requests.lock();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].body, "");
        assert_eq!(requests[0].header("Content-Type"), Some("application/json"));
    }

    #[test]
    fn sync_response_diagnostics_exclude_response_bodies_and_query_values() {
        let body = r#"{"movies":[{"movie":{"title":"Private title"}}]}"#;
        let mut request = get("/sync/all-items/");
        request.query = vec![("date_from".to_string(), "2026-07-22T08:48:07Z".to_string())];
        let mut response = answer(200, body);
        response.headers = vec![("Content-Type".to_string(), "application/json".to_string())];
        let message = simkl_sync_response_log_message(&request, &response, 1);
        assert!(message.contains("queryKeys=[date_from]"), "{message}");
        assert!(message.contains(&format!("bodyChars={}", body.len())), "{message}");
        assert!(!message.contains("Private title"), "{message}");
        assert!(!message.contains("2026-07-22T08:48:07Z"), "{message}");
    }

    #[tokio::test]
    async fn single_use_unauthenticated_posts_keep_metadata_and_never_retry() {
        let (app, fake) = signed_in(vec![answer(503, "{}"), answer(200, "{}")]);
        assert!(app.tracking.simkl_api.execute(single_use("/oauth/token")).await.is_err());
        let requests = fake.requests.lock();
        assert_eq!(requests.len(), 1);
        assert!(has_metadata(&requests[0].url), "{}", requests[0].url);
        assert!(requests[0].header("User-Agent").expect("agent").contains('/'));
        assert_eq!(requests[0].header("Authorization"), None);
        assert!(fake.sleeps.lock().is_empty());
        assert!(app.tracking.simkl_auth_repository.authorized_access_token().is_some());
    }

    #[tokio::test]
    async fn unauthenticated_401_does_not_invalidate_an_existing_session() {
        let (app, fake) = signed_in(vec![answer(401, "{}")]);
        assert!(app.tracking.simkl_api.execute(single_use("/oauth/token")).await.is_err());
        assert!(app.tracking.simkl_auth_repository.authorized_access_token().is_some());
        assert_eq!(fake.requests.lock().len(), 1);
    }

    #[tokio::test]
    async fn authenticated_requests_are_serialized_at_documented_method_rates() {
        let (app, fake) = signed_in((0..4).map(|_| answer(200, "{}")).collect());
        for request in [get("/one"), get("/two"), post("/three", "{}"), post("/four", "{}")] {
            app.tracking.simkl_api.execute(request).await.expect("answer");
        }
        assert_eq!(*fake.sleeps.lock(), vec![100, 1_000]);
        let at: Vec<i64> = fake.requests.lock().iter().map(|r| r.at_ms).collect();
        assert_eq!(at, vec![0, 100, 100, 1_100]);
    }

    #[tokio::test]
    async fn post_cooldown_starts_after_the_previous_response_completes() {
        let (app, fake) = signed_in(vec![answer(200, "{}"), answer(200, "{}")]);
        fake.response_duration_ms.store(400, Ordering::SeqCst);
        app.tracking.simkl_api.execute(single_use("/oauth/token")).await.expect("answer");
        app.tracking.simkl_api.execute(post("/users/settings", "")).await.expect("answer");
        assert_eq!(*fake.sleeps.lock(), vec![1_000]);
        let at: Vec<i64> = fake.requests.lock().iter().map(|r| r.at_ms).collect();
        assert_eq!(at, vec![0, 1_400]);
    }

    #[tokio::test]
    async fn transient_responses_retry_sequentially_and_deterministic_errors_do_not() {
        let (app, fake) = signed_in(vec![answer(503, "{}"), answer(502, "{}"), answer(200, "{}")]);
        app.tracking.simkl_api.execute(get("/retry")).await.expect("answer");
        assert_eq!(*fake.sleeps.lock(), vec![1_000, 2_000]);
        assert_eq!(fake.requests.lock().len(), 3);

        let (app, fake) = signed_in(vec![answer(400, r#"{"error":"wrong_parameter","code":400}"#)]);
        let error = app.tracking.simkl_api.execute(post("/bad", "{}")).await.err().expect("error");
        assert_eq!(error.error_code.as_deref(), Some("wrong_parameter"));
        assert_eq!(fake.requests.lock().len(), 1);
    }

    #[tokio::test]
    async fn transient_failures_stop_after_five_total_attempts() {
        let mut responses: Vec<SimklRawResponse> = (0..5).map(|_| answer(503, "{}")).collect();
        responses.push(answer(200, "{}"));
        let (app, fake) = signed_in(responses);
        assert!(app.tracking.simkl_api.execute(get("/unavailable")).await.is_err());
        assert_eq!(fake.requests.lock().len(), 5);
        assert_eq!(*fake.sleeps.lock(), vec![1_000, 2_000, 4_000, 8_000]);
    }

    #[tokio::test]
    async fn sync_write_lock_is_retried_once_and_other_bad_requests_are_not() {
        let locked = r#"{"error":"rate_limit","error_description":"Another sync is in progress"}"#;
        let (app, fake) = signed_in(vec![answer(400, locked), answer(200, "{}")]);
        app.tracking.simkl_api.execute(sync_write("/sync/history")).await.expect("answer");
        assert_eq!(fake.requests.lock().len(), 2);
        assert_eq!(*fake.sleeps.lock(), vec![3_000]);

        let (app, fake) = signed_in(vec![answer(400, r#"{"error":"wrong_parameter"}"#), answer(200, "{}")]);
        assert!(app.tracking.simkl_api.execute(sync_write("/sync/history")).await.is_err());
        assert_eq!(fake.requests.lock().len(), 1);
    }

    #[tokio::test]
    async fn retry_after_and_unauthorized_handling_are_applied_once() {
        let mut limited = answer(429, "{}");
        limited.headers = vec![("Retry-After".to_string(), "3".to_string())];
        let (app, fake) = signed_in(vec![limited, answer(200, "{}")]);
        app.tracking.simkl_api.execute(get("/limited")).await.expect("answer");
        assert_eq!(*fake.sleeps.lock(), vec![3_000]);

        let (app, fake) = signed_in(vec![answer(401, "{}")]);
        assert!(app.tracking.simkl_api.execute(get("/private")).await.is_err());
        assert!(app.tracking.simkl_auth_repository.authorized_access_token().is_none());
        assert_eq!(fake.requests.lock().len(), 1);
    }

    #[tokio::test]
    async fn duplicate_scrobble_stop_is_a_soft_success() {
        let (app, _fake) = signed_in(vec![answer(409, "{}")]);
        let mut request = post("/scrobble/stop", "{}");
        request.scrobble_stop_conflict_is_success = true;
        let result = app.tracking.simkl_api.execute(request).await.expect("answer");
        assert_eq!(result.status, 409);
        assert!(result.is_soft_success);
        assert!(app.tracking.simkl_auth_repository.authorized_access_token().is_some());
    }
}
