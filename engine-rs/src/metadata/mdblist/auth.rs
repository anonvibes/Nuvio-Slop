//! MdbListAuthModels, MdbListAuthStore (+ desktop persistence), MdbListAuthRepository.
use std::sync::Arc;

use parking_lot::{Mutex, MutexGuard};
use serde::{Deserialize, Serialize};

use super::http::{MdbListApiException, MdbListHttpMethod, MdbListHttpRequest, MdbListHttpResponse};
use crate::account::MAX_PROFILES;
use crate::core::time::now_millis;
use crate::core::{Core, StateFlow};

pub const AUTH_STORE: &str = "nuvio_mdblist_auth";

/// Kotlin `MdbListConfig.CLIENT_ID` (local.properties `MDBLIST_CLIENT_ID`). Empty when local.properties has no such key.
pub fn client_id() -> &'static str {
    #[cfg(test)]
    if let Some(id) = super::test_support::client_id() {
        return id;
    }
    option_env!("NUVIO_CFG_MDBLIST_CLIENT_ID").unwrap_or("")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MdbListAuthError {
    #[error("MISSING_CLIENT_ID")] MissingClientId,
    #[error("INVALID_RESPONSE")] InvalidResponse,
    #[error("INSUFFICIENT_SCOPE")] InsufficientScope,
    #[error("CODE_EXPIRED")] CodeExpired,
    #[error("ACCESS_DENIED")] AccessDenied,
    #[error("AUTHORIZATION_REVOKED")] AuthorizationRevoked,
}

#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct MdbListAuthException(pub MdbListAuthError);

/// Kotlin `CancellationException("MDBList account changed")`: never recorded as a failure.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct MdbListCancelled(pub &'static str);

pub fn account_changed() -> anyhow::Error {
    MdbListCancelled("MDBList account changed").into()
}
pub fn is_cancelled(error: &anyhow::Error) -> bool {
    error.is::<MdbListCancelled>()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MdbListAuthScope { pub profile_id: i32, pub generation: i64 }

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MdbListDeviceSession {
    pub user_code: String,
    pub verification_uri: String,
    pub verification_uri_complete: String,
    pub expires_at_epoch_ms: i64,
    pub interval_seconds: i32,
    pub next_poll_at_epoch_ms: i64,
}
impl std::fmt::Debug for MdbListDeviceSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MdbListDeviceSession(expiresAtEpochMs={})", self.expires_at_epoch_ms)
    }
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
pub struct MdbListUser {
    #[serde(rename = "user_id", default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(rename = "is_supporter", default)]
    pub is_supporter: bool,
    #[serde(rename = "rate_limit", default)]
    pub rate_limit: Option<i32>,
    #[serde(rename = "rate_limit_remaining", default)]
    pub rate_limit_remaining: Option<i32>,
    #[serde(rename = "rate_limit_reset", default)]
    pub rate_limit_reset: Option<i64>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MdbListTokens { pub access_token: String, pub refresh_token: String, pub expires_at_epoch_ms: i64 }
impl std::fmt::Debug for MdbListTokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MdbListTokens(expiresAtEpochMs={})", self.expires_at_epoch_ms)
    }
}

#[derive(Clone)]
pub struct MdbListAuthorization { pub scope: MdbListAuthScope, pub tokens: MdbListTokens }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MdbListDevicePollResult { Pending, Authorized, Expired, Denied }

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct MdbListStoredAuth {
    tokens: Option<MdbListTokens>,
    user: Option<MdbListUser>,
    session: Option<MdbListDeviceSession>,
    device_code: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MdbListAuthState {
    pub scope: MdbListAuthScope,
    pub is_authenticated: bool,
    pub user: Option<MdbListUser>,
    pub session: Option<MdbListDeviceSession>,
    pub error: Option<MdbListAuthError>,
}
impl Default for MdbListAuthState {
    fn default() -> Self {
        Self { scope: MdbListAuthScope { profile_id: 1, generation: 0 }, is_authenticated: false, user: None, session: None, error: None }
    }
}

// ---- MdbListAuthStore.kt ----

struct StoreInner {
    scope: MdbListAuthScope,
    stored: MdbListStoredAuth,
}

pub struct MdbListAuthStore {
    core: Arc<Core>,
    /// Loaded on first use (Kotlin loads when the tracker object is first touched).
    inner: Mutex<Option<StoreInner>>,
    pub state: StateFlow<MdbListAuthState>,
}

impl MdbListAuthStore {
    pub fn new(core: Arc<Core>) -> Self {
        Self { core, inner: Mutex::new(None), state: StateFlow::new(MdbListAuthState::default()) }
    }

    fn key(profile_id: i32) -> String {
        format!("mdblist_auth_payload_{profile_id}")
    }

    fn load(&self, profile_id: i32) -> MdbListStoredAuth {
        self.core.storage.store(AUTH_STORE).get_string(&Self::key(profile_id))
            .and_then(|value| serde_json::from_str::<MdbListStoredAuth>(&value).ok())
            .filter(|value| value.tokens.as_ref().is_none_or(|t| !t.access_token.trim().is_empty() && !t.refresh_token.trim().is_empty()))
            .unwrap_or_default()
    }

    fn publish(&self, inner: &StoreInner, error: Option<MdbListAuthError>) {
        if let Some(tokens) = &inner.stored.tokens {
            crate::core::log::add_secret(&tokens.access_token);
            crate::core::log::add_secret(&tokens.refresh_token);
        }
        self.state.set(MdbListAuthState {
            scope: inner.scope,
            is_authenticated: inner.stored.tokens.is_some(),
            user: inner.stored.user.clone(),
            session: inner.stored.session.clone(),
            error,
        });
    }

    fn locked(&self) -> MutexGuard<'_, Option<StoreInner>> {
        let mut guard = self.inner.lock();
        if guard.is_none() {
            let profile_id = self.core.app().account.profile_repository.active_profile_id();
            let inner = StoreInner { scope: MdbListAuthScope { profile_id, generation: 0 }, stored: self.load(profile_id) };
            self.publish(&inner, None);
            *guard = Some(inner);
        }
        guard
    }

    fn with<R>(&self, block: impl FnOnce(&mut StoreInner) -> R) -> R {
        let mut guard = self.locked();
        block(guard.as_mut().expect("loaded above"))
    }

    pub fn scope(&self) -> MdbListAuthScope { self.with(|i| i.scope) }
    pub fn is_current(&self, scope: MdbListAuthScope) -> bool { self.with(|i| i.scope == scope) }
    pub fn check_scope(&self, scope: MdbListAuthScope) -> anyhow::Result<()> {
        if self.is_current(scope) { Ok(()) } else { Err(account_changed()) }
    }
    pub fn authorization(&self) -> Option<MdbListAuthorization> {
        self.with(|i| i.stored.tokens.clone().map(|tokens| MdbListAuthorization { scope: i.scope, tokens }))
    }
    pub fn device_code(&self, scope: MdbListAuthScope) -> Option<String> {
        self.with(|i| i.stored.device_code.clone().filter(|_| i.scope == scope))
    }
    pub fn select_profile(&self, profile_id: i32) {
        self.with(|i| {
            if i.scope.profile_id == profile_id {
                return;
            }
            let value = self.load(profile_id);
            i.scope = MdbListAuthScope { profile_id, generation: i.scope.generation + 1 };
            i.stored = value;
            self.publish(i, None);
        })
    }

    fn mutate_in(
        &self,
        inner: &mut StoreInner,
        scope: MdbListAuthScope,
        advance_generation: bool,
        error: Option<MdbListAuthError>,
        transform: impl FnOnce(MdbListStoredAuth) -> MdbListStoredAuth,
    ) -> bool {
        if inner.scope != scope {
            return false;
        }
        let value = transform(inner.stored.clone());
        let encoded = serde_json::to_string(&value).unwrap_or_default();
        self.core.storage.store(AUTH_STORE).put_string(&Self::key(scope.profile_id), Some(&encoded));
        inner.stored = value;
        if advance_generation {
            inner.scope.generation += 1;
        }
        self.publish(inner, error);
        true
    }

    fn mutate(
        &self,
        scope: MdbListAuthScope,
        advance_generation: bool,
        error: Option<MdbListAuthError>,
        transform: impl FnOnce(MdbListStoredAuth) -> MdbListStoredAuth,
    ) -> bool {
        self.with(|i| self.mutate_in(i, scope, advance_generation, error, transform))
    }

    pub fn save_session(&self, session: MdbListDeviceSession, device_code: String, scope: MdbListAuthScope) -> bool {
        self.mutate(scope, true, None, |s| MdbListStoredAuth { session: Some(session), device_code: Some(device_code), ..s })
    }
    pub fn update_session(&self, session: MdbListDeviceSession, scope: MdbListAuthScope) -> bool {
        self.mutate(scope, false, None, |s| MdbListStoredAuth { session: Some(session), ..s })
    }
    pub fn cancel_session(&self, error: Option<MdbListAuthError>, scope: MdbListAuthScope) -> bool {
        self.mutate(scope, true, error, |s| MdbListStoredAuth { session: None, device_code: None, ..s })
    }
    pub fn authorize(&self, tokens: MdbListTokens, scope: MdbListAuthScope) -> bool {
        self.mutate(scope, true, None, |_| MdbListStoredAuth { tokens: Some(tokens), ..Default::default() })
    }
    pub fn refresh_tokens(&self, tokens: MdbListTokens, expected: &MdbListAuthorization) -> bool {
        self.with(|i| {
            if i.stored.tokens.as_ref().map(|t| &t.access_token) != Some(&expected.tokens.access_token) {
                return false;
            }
            self.mutate_in(i, expected.scope, false, None, |s| MdbListStoredAuth { tokens: Some(tokens), ..s })
        })
    }
    pub fn save_user(&self, user: MdbListUser, scope: MdbListAuthScope) -> bool {
        self.mutate(scope, false, None, |s| MdbListStoredAuth { user: Some(user), ..s })
    }
    pub fn clear_auth(&self, scope: MdbListAuthScope, error: Option<MdbListAuthError>, expected_access_token: Option<&str>) -> bool {
        self.with(|i| {
            if let Some(expected) = expected_access_token {
                if i.stored.tokens.as_ref().map(|t| t.access_token.as_str()) != Some(expected) {
                    return false;
                }
            }
            self.mutate_in(i, scope, true, error, |_| MdbListStoredAuth::default())
        })
    }
    pub fn remove_profile(&self, profile_id: i32) {
        self.with(|i| {
            self.core.storage.store(AUTH_STORE).put_string(&Self::key(profile_id), None);
            if i.scope.profile_id == profile_id {
                i.scope.generation += 1;
                i.stored = MdbListStoredAuth::default();
                self.publish(i, None);
            }
        })
    }
    pub fn clear_all_profiles(&self) {
        self.with(|i| {
            let store = self.core.storage.store(AUTH_STORE);
            (1..=MAX_PROFILES).for_each(|id| store.put_string(&Self::key(id), None));
            i.scope.generation += 1;
            i.stored = MdbListStoredAuth::default();
            self.publish(i, None);
        })
    }
}

// ---- MdbListAuthRepository.kt ----

#[derive(Deserialize)]
struct DeviceResponse {
    #[serde(default)] device_code: Option<String>,
    #[serde(default)] user_code: Option<String>,
    #[serde(default)] verification_uri: Option<String>,
    #[serde(default)] verification_uri_complete: Option<String>,
    #[serde(default)] expires_in: Option<i64>,
    #[serde(default = "five")] interval: i32,
}
fn five() -> i32 { 5 }

#[derive(Deserialize)]
struct TokenResponse {
    #[serde(default)] access_token: Option<String>,
    #[serde(default)] refresh_token: Option<String>,
    #[serde(default)] token_type: Option<String>,
    #[serde(default)] expires_in: Option<i64>,
    #[serde(default)] scope: Option<String>,
}

fn invalid_response() -> anyhow::Error {
    MdbListAuthException(MdbListAuthError::InvalidResponse).into()
}
fn non_blank(value: Option<String>) -> Option<String> {
    value.filter(|v| !v.trim().is_empty())
}
fn verification_url(value: Option<&str>) -> anyhow::Result<url::Url> {
    value.and_then(|v| url::Url::parse(v).ok())
        .filter(|u| {
            u.scheme() == "https" && u.host_str() == Some("mdblist.com") && u.port_or_known_default() == Some(443)
                && u.username().is_empty() && u.password().is_none_or(str::is_empty)
        })
        .ok_or_else(invalid_response)
}
fn expires_at(seconds: Option<i64>, now: i64) -> anyhow::Result<i64> {
    seconds.filter(|s| *s > 0 && *s <= (i64::MAX - now) / 1000).map(|s| now + s * 1000).ok_or_else(invalid_response)
}

pub struct MdbListAuthRepository {
    core: Arc<Core>,
    /// Same flow as `MdbListAuthStore.state` (Kotlin `val state = store.state`).
    pub state: StateFlow<MdbListAuthState>,
    device_mutex: tokio::sync::Mutex<()>,
    refresh_mutex: tokio::sync::Mutex<()>,
}

impl MdbListAuthRepository {
    pub fn new(core: Arc<Core>, state: StateFlow<MdbListAuthState>) -> Self {
        Self { core, state, device_mutex: Default::default(), refresh_mutex: Default::default() }
    }

    pub fn has_required_credentials(&self) -> bool {
        !client_id().trim().is_empty()
    }

    async fn oauth(&self, path: &str, mut form: Vec<(String, String)>, scope: MdbListAuthScope) -> anyhow::Result<MdbListHttpResponse> {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        form.push(("client_id".into(), client_id().into()));
        let mut request = MdbListHttpRequest::new(MdbListHttpMethod::Post, path);
        request.form = Some(form);
        request.limit_key = format!("oauth:{}", scope.profile_id);
        tracker.http.execute(&request, &|| tracker.store.check_scope(scope)).await
    }

    fn tokens_from(&self, response: &MdbListHttpResponse, previous_refresh: Option<&str>) -> anyhow::Result<MdbListTokens> {
        let payload: TokenResponse = serde_json::from_str(&response.body).map_err(|_| invalid_response())?;
        let access_token = non_blank(payload.access_token).ok_or_else(invalid_response)?;
        let refresh_token = non_blank(payload.refresh_token)
            .or_else(|| previous_refresh.map(str::to_string))
            .ok_or_else(invalid_response)?;
        if !payload.token_type.as_deref().is_some_and(|t| t.eq_ignore_ascii_case("Bearer")) {
            return Err(invalid_response());
        }
        if payload.scope.as_deref().is_some_and(|s| !s.split_whitespace().any(|w| w == "write")) {
            return Err(MdbListAuthException(MdbListAuthError::InsufficientScope).into());
        }
        Ok(MdbListTokens { access_token, refresh_token, expires_at_epoch_ms: expires_at(payload.expires_in, now_millis())? })
    }

    pub async fn start_device_authorization(&self, scope: MdbListAuthScope) -> anyhow::Result<MdbListDeviceSession> {
        let _lock = self.device_mutex.lock().await;
        let app = self.core.app();
        let store = &app.metadata.mdb_list_tracker.store;
        store.check_scope(scope)?;
        if !self.has_required_credentials() {
            return Err(MdbListAuthException(MdbListAuthError::MissingClientId).into());
        }
        anyhow::ensure!(!self.state.with(|s| s.is_authenticated), "Check failed.");
        let response = self.oauth("/oauth/device-authorization/", vec![("scope".into(), "write".into())], scope).await?;
        if !(200..300).contains(&response.status) {
            return Err(MdbListApiException::new(Some(response.status), response.error_code(), None).into());
        }
        let payload: DeviceResponse = serde_json::from_str(&response.body).map_err(|_| invalid_response())?;
        let device_code = non_blank(payload.device_code).ok_or_else(invalid_response)?;
        let user_code = non_blank(payload.user_code).ok_or_else(invalid_response)?;
        let uri = verification_url(payload.verification_uri.as_deref())?;
        let complete = match payload.verification_uri_complete.as_deref() {
            Some(value) => verification_url(Some(value))?,
            None => {
                let mut built = uri.clone();
                built.query_pairs_mut().append_pair("user_code", &user_code);
                built
            }
        };
        if !(1..=3600).contains(&payload.interval) {
            return Err(invalid_response());
        }
        let now = now_millis();
        let session = MdbListDeviceSession {
            user_code,
            verification_uri: uri.to_string(),
            verification_uri_complete: complete.to_string(),
            expires_at_epoch_ms: expires_at(payload.expires_in, now)?,
            interval_seconds: payload.interval,
            next_poll_at_epoch_ms: now + i64::from(payload.interval) * 1000,
        };
        if !store.save_session(session.clone(), device_code, scope) {
            return Err(account_changed());
        }
        Ok(session)
    }

    pub async fn poll_device_authorization(&self, scope: MdbListAuthScope) -> anyhow::Result<MdbListDevicePollResult> {
        let _lock = self.device_mutex.lock().await;
        let app = self.core.app();
        let store = &app.metadata.mdb_list_tracker.store;
        store.check_scope(scope)?;
        let session = self.state.with(|s| s.session.clone()).ok_or_else(account_changed)?;
        let now = now_millis();
        if now >= session.expires_at_epoch_ms {
            store.cancel_session(Some(MdbListAuthError::CodeExpired), scope);
            return Ok(MdbListDevicePollResult::Expired);
        }
        if now < session.next_poll_at_epoch_ms {
            return Ok(MdbListDevicePollResult::Pending);
        }
        let device_code = store.device_code(scope).ok_or_else(account_changed)?;
        let mut next = session.clone();
        next.next_poll_at_epoch_ms = now + i64::from(session.interval_seconds) * 1000;
        if !store.update_session(next, scope) {
            return Err(account_changed());
        }
        let form = vec![
            ("grant_type".into(), "urn:ietf:params:oauth:grant-type:device_code".into()),
            ("device_code".into(), device_code),
            ("scope".into(), "write".into()),
        ];
        let response = self.oauth("/oauth/token/", form, scope).await?;
        if (200..300).contains(&response.status) {
            let tokens = self.tokens_from(&response, None)?;
            if !store.authorize(tokens, scope) {
                return Err(account_changed());
            }
            return Ok(MdbListDevicePollResult::Authorized);
        }
        Ok(match response.error_code().as_deref() {
            Some("authorization_pending") => MdbListDevicePollResult::Pending,
            Some("slow_down") => {
                let mut slower = session.clone();
                slower.interval_seconds = (session.interval_seconds + 5).min(3600);
                slower.next_poll_at_epoch_ms = now_millis() + i64::from(slower.interval_seconds) * 1000;
                store.update_session(slower, scope);
                MdbListDevicePollResult::Pending
            }
            Some("access_denied") => {
                store.cancel_session(Some(MdbListAuthError::AccessDenied), scope);
                MdbListDevicePollResult::Denied
            }
            Some("expired_token") => {
                store.cancel_session(Some(MdbListAuthError::CodeExpired), scope);
                MdbListDevicePollResult::Expired
            }
            _ => return Err(MdbListApiException::new(Some(response.status), response.error_code(), None).into()),
        })
    }

    pub fn cancel_device_authorization(&self) {
        let app = self.core.app();
        let store = &app.metadata.mdb_list_tracker.store;
        store.cancel_session(None, store.scope());
    }

    pub async fn authorization(&self, scope: MdbListAuthScope, rejected_access_token: Option<&str>) -> anyhow::Result<MdbListAuthorization> {
        let _lock = self.refresh_mutex.lock().await;
        let app = self.core.app();
        let store = &app.metadata.mdb_list_tracker.store;
        store.check_scope(scope)?;
        let current = store.authorization().ok_or(MdbListAuthException(MdbListAuthError::AuthorizationRevoked))?;
        match rejected_access_token {
            Some(rejected) if current.tokens.access_token != rejected => return Ok(current),
            None if current.tokens.expires_at_epoch_ms - now_millis() > 60_000 => return Ok(current),
            _ => {}
        }
        let form = vec![
            ("grant_type".into(), "refresh_token".into()),
            ("refresh_token".into(), current.tokens.refresh_token.clone()),
        ];
        let response = self.oauth("/oauth/token/", form, scope).await?;
        if !(200..300).contains(&response.status) {
            if matches!(response.error_code().as_deref(), Some("invalid_grant" | "invalid_token")) {
                store.clear_auth(scope, Some(MdbListAuthError::AuthorizationRevoked), Some(&current.tokens.access_token));
                return Err(MdbListAuthException(MdbListAuthError::AuthorizationRevoked).into());
            }
            return Err(MdbListApiException::new(Some(response.status), response.error_code(), None).into());
        }
        let tokens = self.tokens_from(&response, Some(&current.tokens.refresh_token))?;
        if !store.refresh_tokens(tokens.clone(), &current) {
            return Err(account_changed());
        }
        Ok(MdbListAuthorization { scope, tokens })
    }

    /// Kotlin `disconnect`, throwing when the account changed.
    pub async fn try_disconnect(&self, scope: MdbListAuthScope) -> anyhow::Result<bool> {
        let app = self.core.app();
        let tracker = &app.metadata.mdb_list_tracker;
        tracker.store.check_scope(scope)?;
        let current = tracker.store.authorization();
        if current.as_ref().is_some_and(|c| c.scope != scope) || !tracker.store.clear_auth(scope, None, None) {
            return Err(account_changed());
        }
        let Some(current) = current else { return Ok(true) };
        let mut request = MdbListHttpRequest::new(MdbListHttpMethod::Post, "/oauth/revoke_token/");
        request.form = Some(vec![
            ("client_id".into(), client_id().into()),
            ("token".into(), current.tokens.refresh_token),
            ("token_type_hint".into(), "refresh_token".into()),
        ]);
        match tracker.http.execute(&request, &|| Ok(())).await {
            Ok(response) => Ok((200..300).contains(&response.status)),
            Err(error) if error.is::<MdbListApiException>() => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub async fn disconnect(&self, scope: Option<MdbListAuthScope>) -> bool {
        let scope = scope.unwrap_or_else(|| self.core.app().metadata.mdb_list_tracker.store.scope());
        self.try_disconnect(scope).await.unwrap_or(false)
    }
}
