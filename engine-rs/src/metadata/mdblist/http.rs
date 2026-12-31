//! MdbListHttpModels, MdbListHttpClient, MdbListNetworkEngine, MdbListApiClient.
use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;

use super::auth::{MdbListAuthError, MdbListAuthException, MdbListAuthScope, MdbListUser};
use crate::core::config::VERSION_NAME;
use crate::core::network::{read_bounded_response_body, API_RESPONSE_MAX_BYTES};
use crate::core::time::now_millis;
use crate::core::Core;

const BASE_URL: &str = "https://api.mdblist.com";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MdbListHttpMethod { Get, Post, Put, Delete }

#[derive(Clone)]
pub struct MdbListHttpRequest {
    pub method: MdbListHttpMethod,
    pub path: String,
    pub query: Vec<(String, String)>,
    pub body: String,
    pub form: Option<Vec<(String, String)>>,
    pub access_token: Option<String>,
    pub limit_key: String,
    pub retry_safe: bool,
}
impl MdbListHttpRequest {
    pub fn new(method: MdbListHttpMethod, path: &str) -> Self {
        Self {
            method,
            path: path.to_string(),
            query: Vec::new(),
            body: String::new(),
            form: None,
            access_token: None,
            limit_key: "public".into(),
            retry_safe: method == MdbListHttpMethod::Get,
        }
    }
}

#[derive(Clone)]
pub struct MdbListHttpResponse {
    pub status: u16,
    pub body: String,
    pub headers: HashMap<String, String>,
}
impl MdbListHttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn error_code(&self) -> Option<String> {
        let value: serde_json::Value = serde_json::from_str(&self.body).ok()?;
        let code = super::values::content(value.as_object()?.get("error")?)?;
        ((1..=64).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')).then_some(code)
    }
}

#[derive(Debug, thiserror::Error)]
#[error("MDBList request failed{}", .status.map(|s| format!(" (HTTP {s})")).unwrap_or_default())]
pub struct MdbListApiException {
    pub status: Option<u16>,
    pub code: Option<String>,
    pub retry_at_epoch_ms: Option<i64>,
}
impl MdbListApiException {
    pub fn new(status: Option<u16>, code: Option<String>, retry_at_epoch_ms: Option<i64>) -> Self {
        Self { status, code, retry_at_epoch_ms }
    }
    pub fn code(code: &str) -> Self { Self::new(None, Some(code.into()), None) }
}
pub fn retry_at_of(error: &anyhow::Error) -> Option<i64> {
    error.downcast_ref::<MdbListApiException>().and_then(|e| e.retry_at_epoch_ms)
}

/// Transport failure (Kotlin `IOException`).
#[derive(Debug, thiserror::Error)]
#[error("transport failure")]
pub struct MdbListTransportError;

#[async_trait]
pub trait MdbListHttpEngine: Send + Sync {
    async fn execute(&self, request: &MdbListHttpRequest) -> Result<MdbListHttpResponse, MdbListTransportError>;
}

// ---- MdbListNetworkEngine.kt ----

pub struct MdbListNetworkEngine {
    core: Arc<Core>,
}

pub fn request_url(base_url: &str, request: &MdbListHttpRequest) -> Option<url::Url> {
    if !request.path.starts_with('/') || request.path.starts_with("//") || request.path.contains(['?', '#', '\\']) {
        return None;
    }
    let mut url = url::Url::parse(base_url).ok()?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "::1" | "[::1]"));
    if (url.scheme() != "https" && !local) || !url.username().is_empty() || url.password().is_some_and(|p| !p.is_empty()) {
        return None;
    }
    url.set_path(&request.path);
    url.set_query(None);
    url.set_fragment(None);
    if !request.query.is_empty() {
        url.query_pairs_mut().extend_pairs(request.query.iter());
    }
    Some(url)
}

#[async_trait]
impl MdbListHttpEngine for MdbListNetworkEngine {
    async fn execute(&self, request: &MdbListHttpRequest) -> Result<MdbListHttpResponse, MdbListTransportError> {
        // Tests never reach the real service: the thread's fake engine answers.
        #[cfg(test)]
        if true {
            return super::test_support::execute(request).await;
        }
        let url = request_url(BASE_URL, request).ok_or(MdbListTransportError)?;
        let method = match request.method {
            MdbListHttpMethod::Get => reqwest::Method::GET,
            MdbListHttpMethod::Post => reqwest::Method::POST,
            MdbListHttpMethod::Put => reqwest::Method::PUT,
            MdbListHttpMethod::Delete => reqwest::Method::DELETE,
        };
        let has_body = matches!(request.method, MdbListHttpMethod::Post | MdbListHttpMethod::Put);
        let mut builder = self.core.http.raw().request(method, url)
            .header("Accept", "application/json")
            .header("User-Agent", format!("Nuvio/{VERSION_NAME}"));
        if let Some(token) = &request.access_token {
            builder = builder.header("Authorization", format!("Bearer {token}"));
        }
        if has_body {
            builder = match &request.form {
                Some(form) => {
                    let encoded = url::form_urlencoded::Serializer::new(String::new()).extend_pairs(form.iter()).finish();
                    builder.header("Content-Type", "application/x-www-form-urlencoded").body(encoded)
                }
                None => builder.header("Content-Type", "application/json").body(request.body.clone()),
            };
        }
        let response = builder.send().await.map_err(|_| MdbListTransportError)?;
        read_response(response, API_RESPONSE_MAX_BYTES).await
    }
}

/// Refuses an answer larger than `max_bytes` instead of holding all of it in memory.
async fn read_response(response: reqwest::Response, max_bytes: usize) -> Result<MdbListHttpResponse, MdbListTransportError> {
    let status = response.status().as_u16();
    let mut headers: HashMap<String, String> = HashMap::new();
    for (name, value) in response.headers().iter() {
        let value = String::from_utf8_lossy(value.as_bytes());
        headers.entry(name.as_str().to_string())
            .and_modify(|held| { held.push(','); held.push_str(&value); })
            .or_insert_with(|| value.into_owned());
    }
    let body = read_bounded_response_body(response, max_bytes).await.map_err(|_| MdbListTransportError)?;
    Ok(MdbListHttpResponse { status, body, headers })
}

// ---- MdbListHttpClient.kt ----

pub(crate) async fn pause(millis: u64) {
    #[cfg(test)]
    if super::test_support::record_sleep(millis) {
        return;
    }
    tokio::time::sleep(std::time::Duration::from_millis(millis)).await;
}

pub fn retry_after_epoch_ms(value: &str, now: i64) -> Option<i64> {
    if let Ok(seconds) = value.trim().parse::<i64>() {
        return (seconds >= 0 && seconds <= (i64::MAX - now) / 1000).then(|| now + seconds * 1000);
    }
    chrono::DateTime::parse_from_rfc2822(value.trim()).ok().map(|d| d.timestamp_millis())
}

pub struct MdbListHttpClient {
    engine: Arc<dyn MdbListHttpEngine>,
    /// Serialises requests; holds the blocked-until times per limit key.
    blocked_until: tokio::sync::Mutex<HashMap<String, i64>>,
}

impl MdbListHttpClient {
    pub fn new(engine: Arc<dyn MdbListHttpEngine>) -> Self {
        Self { engine, blocked_until: Default::default() }
    }

    pub fn network(core: Arc<Core>) -> Self {
        Self::new(Arc::new(MdbListNetworkEngine { core }))
    }

    pub async fn associate_account_limit(&self, previous_key: &str, account_key: &str) {
        let mut blocked = self.blocked_until.lock().await;
        if let Some(until) = blocked.remove(previous_key) {
            let merged = until.max(blocked.get(account_key).copied().unwrap_or(0));
            blocked.insert(account_key.to_string(), merged);
        }
    }

    pub async fn execute(
        &self,
        request: &MdbListHttpRequest,
        check_scope: &(dyn Fn() -> anyhow::Result<()> + Send + Sync),
    ) -> anyhow::Result<MdbListHttpResponse> {
        let mut blocked = self.blocked_until.lock().await;
        let attempts = if request.retry_safe { 3 } else { 1 };
        for attempt in 0..attempts {
            check_scope()?;
            let now = now_millis();
            blocked.retain(|_, until| *until > now);
            if let Some(reset) = blocked.get(&request.limit_key) {
                return Err(MdbListApiException::new(Some(429), Some("rate_limited".into()), Some(*reset)).into());
            }
            let response = match self.engine.execute(request).await {
                Ok(response) => response,
                Err(_) => {
                    check_scope()?;
                    if attempt == attempts - 1 {
                        return Err(MdbListApiException::code("transport_failure").into());
                    }
                    pause(1000 << attempt).await;
                    continue;
                }
            };
            check_scope()?;
            let retry_at = response.header("Retry-After").and_then(|v| retry_after_epoch_ms(v, now_millis()));
            if response.status == 429 || response.header("X-RateLimit-Remaining").and_then(|v| v.parse::<i64>().ok()) == Some(0) {
                let reset = response.header("X-RateLimit-Reset")
                    .and_then(|v| v.parse::<i64>().ok())
                    .filter(|r| (1..=i64::MAX / 1000).contains(r))
                    .map(|r| r * 1000);
                let until = (now_millis() + 1000)
                    .max(retry_at.or(reset).unwrap_or_else(|| now_millis() + 60_000))
                    .max(reset.unwrap_or(0));
                blocked.insert(request.limit_key.clone(), until);
            }
            if response.status == 429 {
                let until = blocked.get(&request.limit_key).copied();
                return Err(MdbListApiException::new(Some(429), Some("rate_limited".into()), until).into());
            }
            if request.retry_safe && matches!(response.status, 500 | 502 | 503 | 504) && attempt < attempts - 1 {
                let wait = (1000i64 << attempt).max(retry_at.unwrap_or(0) - now_millis());
                if wait > 5000 {
                    return Err(MdbListApiException::new(Some(response.status), None, retry_at).into());
                }
                pause(wait as u64).await;
            } else {
                return Ok(response);
            }
        }
        Err(MdbListApiException::code("request_failed").into())
    }
}

// ---- MdbListApiClient.kt ----

pub struct MdbListApiClient {
    core: Arc<Core>,
}

pub fn query(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

impl MdbListApiClient {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }

    pub async fn get(&self, path: &str, query: &[(String, String)], scope: MdbListAuthScope) -> anyhow::Result<MdbListHttpResponse> {
        self.execute(MdbListHttpMethod::Get, path, query, "", scope, &[]).await
    }
    pub async fn get_accepting(&self, path: &str, query: &[(String, String)], scope: MdbListAuthScope, accepted: &[u16]) -> anyhow::Result<MdbListHttpResponse> {
        self.execute(MdbListHttpMethod::Get, path, query, "", scope, accepted).await
    }
    pub async fn post(&self, path: &str, body: &str, scope: MdbListAuthScope, query: &[(String, String)]) -> anyhow::Result<MdbListHttpResponse> {
        self.execute(MdbListHttpMethod::Post, path, query, body, scope, &[]).await
    }
    pub async fn put(&self, path: &str, body: &str, scope: MdbListAuthScope) -> anyhow::Result<MdbListHttpResponse> {
        self.execute(MdbListHttpMethod::Put, path, &[], body, scope, &[]).await
    }
    pub async fn delete(&self, path: &str, scope: MdbListAuthScope) -> anyhow::Result<MdbListHttpResponse> {
        self.execute(MdbListHttpMethod::Delete, path, &[], "", scope, &[]).await
    }

    fn limit_key(&self, scope: MdbListAuthScope) -> String {
        let app = self.core.app();
        match app.metadata.mdb_list_tracker.store.state.with(|s| s.user.as_ref().and_then(|u| u.id)) {
            Some(id) => format!("user:{id}"),
            None => format!("profile:{}:{}", scope.profile_id, scope.generation),
        }
    }

    pub async fn refresh_user(&self, scope: MdbListAuthScope) -> anyhow::Result<MdbListUser> {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        let previous_key = self.limit_key(scope);
        let response = self.get("/user", &[], scope).await?;
        let user: MdbListUser = serde_json::from_str(&response.body)
            .map_err(|_| MdbListAuthException(MdbListAuthError::InvalidResponse))?;
        let Some(id) = user.id.filter(|id| *id > 0) else {
            return Err(MdbListAuthException(MdbListAuthError::InvalidResponse).into());
        };
        if !tracker.store.save_user(user.clone(), scope) {
            tracker.store.check_scope(scope)?;
        }
        tracker.http.associate_account_limit(&previous_key, &format!("user:{id}")).await;
        tracker.store.check_scope(scope)?;
        Ok(user)
    }

    async fn execute(
        &self,
        method: MdbListHttpMethod,
        path: &str,
        query: &[(String, String)],
        body: &str,
        scope: MdbListAuthScope,
        accepted: &[u16],
    ) -> anyhow::Result<MdbListHttpResponse> {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        let mut authorization = tracker.auth.authorization(scope, None).await?;
        for attempt in 0..2 {
            let mut request = MdbListHttpRequest::new(method, path);
            request.query = query.to_vec();
            request.body = body.to_string();
            request.access_token = Some(authorization.tokens.access_token.clone());
            request.limit_key = self.limit_key(scope);
            let response = tracker.http.execute(&request, &|| tracker.store.check_scope(scope)).await?;
            if response.status == 401 {
                if attempt == 1 {
                    tracker.store.clear_auth(scope, Some(MdbListAuthError::AuthorizationRevoked), Some(&authorization.tokens.access_token));
                    return Err(MdbListAuthException(MdbListAuthError::AuthorizationRevoked).into());
                }
                authorization = tracker.auth.authorization(scope, Some(&authorization.tokens.access_token)).await?;
            } else {
                if !(200..300).contains(&response.status) && !accepted.contains(&response.status) {
                    return Err(MdbListApiException::new(Some(response.status), response.error_code(), None).into());
                }
                return Ok(response);
            }
        }
        Err(MdbListAuthException(MdbListAuthError::AuthorizationRevoked).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_answer_over_the_size_limit_is_refused() {
        let server = crate::testing::FakeServer::start(|_| (200, serde_json::Value::String("x".repeat(64)))).await;
        let answer = reqwest::get(&server.url).await.unwrap();
        assert!(read_response(answer, 63).await.is_err());
        let answer = reqwest::get(&server.url).await.unwrap();
        assert_eq!(read_response(answer, 64).await.ok().map(|a| (a.status, a.body.len())), Some((200, 64)));
    }
}
