//! SimklAuthRepository.kt.
use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;
use serde::Deserialize;

use crate::core::time::now_millis;
use crate::core::{Core, StateFlow};
use crate::tracking::tracking_provider::{
    TrackingAuthProvider, TrackingCapability, TrackingProfileStore, TrackingProviderDescriptor, TrackingProviderId,
};
use crate::tracking::tracking_reads::TrackingRefreshIntent;

use super::simkl_api_client::{SimklApiRequest, SimklHttpMethod, SimklRetryPolicy};
use super::simkl_rewatch_mode::{is_simkl_rewatch_plan_eligible, SIMKL_FREE_PLAN};
use super::simkl_auth_models::{
    simkl_settings_refresh_action, SimklAuthError, SimklAuthUiState, SimklConnectionMode, SimklSettingsRefreshAction,
    SimklStoredAuthState,
};
use super::simkl_platform::{
    encode_url_parameter, is_simkl_pin_authorization_expired, SimklAuthStorage, SimklConfig, SimklPinPollResult,
    SimklPinResponse,
};

#[derive(Default)]
struct Inner {
    has_loaded: bool,
    profile_generation: i64,
    stored_state: SimklStoredAuthState,
    access_token: Option<String>,
    pin_polling_job: Option<tokio::task::JoinHandle<()>>,
}

impl Inner {
    fn cancel_polling(&mut self) {
        if let Some(job) = self.pin_polling_job.take() {
            job.abort();
        }
    }
    fn pin_expired(&self) -> bool {
        is_simkl_pin_authorization_expired(self.stored_state.pending_pin_expires_at_epoch_ms, now_millis())
    }
}

/// Kotlin `object SimklAuthRepository : TrackingAuthProvider`; `app.tracking.simkl_auth_repository`.
pub struct SimklAuthRepository {
    core: Arc<Core>,
    pub ui_state: StateFlow<SimklAuthUiState>,
    pub is_authenticated: StateFlow<bool>,
    inner: Mutex<Inner>,
    authorization: tokio::sync::Mutex<()>,
}

impl SimklAuthRepository {
    pub fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            ui_state: StateFlow::new(SimklAuthUiState::default()),
            is_authenticated: StateFlow::new(false),
            inner: Mutex::new(Inner::default()),
            authorization: tokio::sync::Mutex::new(()),
        }
    }

    pub fn ensure_loaded(&self) {
        let mut inner = self.inner.lock();
        if !inner.has_loaded {
            self.load_from_disk(&mut inner);
        }
    }

    pub fn on_profile_changed(&self) {
        self.load_from_disk(&mut self.inner.lock());
    }

    pub fn clear_local_state(&self) {
        let mut inner = self.inner.lock();
        inner.cancel_polling();
        inner.has_loaded = false;
        inner.profile_generation += 1;
        inner.stored_state = SimklStoredAuthState::default();
        inner.access_token = None;
        let error = self.ui_state.with(|s| s.error);
        self.publish(&inner, false, error);
    }

    pub fn remove_stored_profile(&self, profile_id: i32) {
        SimklAuthStorage::remove_profile(&self.core, profile_id);
    }

    pub fn snapshot(&self) -> SimklAuthUiState {
        self.ensure_loaded();
        self.ui_state.value()
    }

    pub fn has_required_credentials(&self) -> bool {
        !SimklConfig::client_id().trim().is_empty()
    }

    pub fn on_connect_requested(&self) -> Option<String> {
        self.ensure_loaded();
        let mut inner = self.inner.lock();
        if !self.has_required_credentials() {
            let loading = self.ui_state.with(|s| s.is_loading);
            self.publish(&inner, loading, Some(SimklAuthError::MissingClientId));
            return None;
        }
        self.start_pin_authorization(&mut inner)
    }

    pub fn pending_authorization_url(&self) -> Option<String> {
        self.ensure_loaded();
        let mut inner = self.inner.lock();
        if !inner.stored_state.has_pending_pin_authorization() {
            return None;
        }
        let url = inner.stored_state.pending_pin_verification_url.clone()?;
        if inner.pin_expired() {
            inner.cancel_polling();
            self.clear_pending_authorization(&mut inner);
            self.persist_metadata(&inner);
            let loading = self.ui_state.with(|s| s.is_loading);
            self.publish(&inner, loading, Some(SimklAuthError::AuthorizationExpired));
            return None;
        }
        self.start_pin_polling_if_needed(&mut inner);
        Some(url)
    }

    pub fn on_cancel_authorization(&self) {
        self.ensure_loaded();
        let mut inner = self.inner.lock();
        inner.cancel_polling();
        inner.profile_generation += 1;
        self.clear_pending_authorization(&mut inner);
        self.persist_metadata(&inner);
        self.publish(&inner, false, None);
    }

    pub fn on_disconnect_requested(&self) {
        self.ensure_loaded();
        self.drop_credentials(None);
    }

    pub fn authorized_access_token(&self) -> Option<String> {
        self.ensure_loaded();
        self.inner.lock().access_token.clone().filter(|t| !t.trim().is_empty())
    }

    pub fn on_unauthorized_response(&self) {
        self.drop_credentials(Some(SimklAuthError::AuthorizationRevoked));
    }

    pub async fn synchronize_user_settings(&self, activity_watermark: Option<&str>) {
        if self.authorized_access_token().is_none() {
            return;
        }
        let action = simkl_settings_refresh_action(&self.inner.lock().stored_state, activity_watermark);
        match action {
            SimklSettingsRefreshAction::None => {}
            SimklSettingsRefreshAction::RecordWatermark => {
                let mut inner = self.inner.lock();
                inner.stored_state.settings_activity_watermark = activity_watermark.map(str::to_string);
                self.persist_metadata(&inner);
            }
            SimklSettingsRefreshAction::Fetch => {
                self.fetch_and_store_user_settings(activity_watermark).await;
            }
        }
    }

    /// The plan, read again unless it already allows rewatches (it may have been upgraded).
    pub async fn ensure_plan_loaded(&self) -> Option<String> {
        let current = || self.inner.lock().stored_state.account_type.clone();
        if self.authorized_access_token().is_none() || is_simkl_rewatch_plan_eligible(current().as_deref()) {
            return current();
        }
        self.fetch_and_store_user_settings(None).await;
        current()
    }

    /// Simkl said a rewatch needs a paid plan: the cached plan was out of date.
    pub fn mark_plan_as_free(&self) {
        let mut inner = self.inner.lock();
        if !is_simkl_rewatch_plan_eligible(inner.stored_state.account_type.as_deref()) {
            return;
        }
        inner.stored_state.account_type = Some(SIMKL_FREE_PLAN.to_string());
        self.persist_metadata(&inner);
        let loading = self.ui_state.with(|s| s.is_loading);
        self.publish(&inner, loading, None);
    }

    fn start_pin_authorization(&self, inner: &mut Inner) -> Option<String> {
        let existing = inner
            .stored_state
            .pending_pin_verification_url
            .clone()
            .filter(|_| inner.stored_state.has_pending_pin_authorization() && !inner.pin_expired());
        if existing.is_some() {
            self.publish(inner, false, None);
            self.start_pin_polling_if_needed(inner);
            return existing;
        }

        inner.cancel_polling();
        inner.profile_generation += 1;
        self.clear_pending_authorization(inner);
        self.persist_metadata(inner);
        self.publish(inner, true, None);
        let generation = inner.profile_generation;
        let app = self.core.app();
        tokio::spawn(async move { app.tracking.simkl_auth_repository.request_pin_authorization(generation).await });
        None
    }

    async fn request_pin_authorization(&self, generation: i64) {
        let mut request = SimklApiRequest::new(SimklHttpMethod::Get, "/oauth/pin");
        request.requires_authentication = false;
        request.retry_policy = SimklRetryPolicy::Never;
        let response = match self.core.app().tracking.simkl_api.execute(request).await {
            Ok(response) => Some(response),
            Err(error) => {
                crate::core::log::line("SimklAuth", &format!("Failed to start Simkl PIN authorization: {error}"));
                None
            }
        };
        let mut inner = self.inner.lock();
        if inner.profile_generation != generation {
            return;
        }
        let now = now_millis();
        let pending = response
            .and_then(|r| serde_json::from_str::<SimklPinResponse>(&r.body).ok())
            .and_then(|r| r.to_pending_authorization(now));
        let Some(pending) = pending else {
            self.clear_pending_authorization(&mut inner);
            self.persist_metadata(&inner);
            self.publish(&inner, false, Some(SimklAuthError::InvalidTokenResponse));
            return;
        };
        let state = &mut inner.stored_state;
        state.pending_pin_user_code = Some(pending.user_code);
        state.pending_pin_verification_url = Some(pending.verification_url);
        state.pending_pin_interval_seconds = Some(pending.interval_seconds);
        state.pending_pin_expires_at_epoch_ms = Some(pending.expires_at_epoch_ms);
        self.persist_metadata(&inner);
        self.publish(&inner, false, None);
        self.start_pin_polling_if_needed(&mut inner);
    }

    fn start_pin_polling_if_needed(&self, inner: &mut Inner) {
        if !inner.stored_state.has_pending_pin_authorization() {
            return;
        }
        if inner.pin_expired() {
            self.expire_pin_authorization(inner);
            return;
        }
        if inner.pin_polling_job.as_ref().is_some_and(|job| !job.is_finished()) {
            return;
        }
        let Some(user_code) = inner.stored_state.pending_pin_user_code.clone() else { return };
        let generation = inner.profile_generation;
        // Without a runtime (never in the engine) there is nothing to poll with.
        if tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        let app = self.core.app();
        inner.pin_polling_job = Some(tokio::spawn(async move {
            app.tracking.simkl_auth_repository.poll_pin_authorization(user_code, generation).await
        }));
    }

    async fn poll_pin_authorization(&self, user_code: String, generation: i64) {
        let interval = self.inner.lock().stored_state.pending_pin_interval_seconds.map_or(5, |i| i.max(1));
        loop {
            {
                let mut inner = self.inner.lock();
                if !is_current_pin_authorization(&inner, &user_code, generation) {
                    return;
                }
                if inner.pin_expired() {
                    self.expire_pin_authorization(&mut inner);
                    return;
                }
            }
            tokio::time::sleep(Duration::from_secs(interval as u64)).await;
            {
                let mut inner = self.inner.lock();
                if !is_current_pin_authorization(&inner, &user_code, generation) {
                    return;
                }
                if inner.pin_expired() {
                    self.expire_pin_authorization(&mut inner);
                    return;
                }
            }
            match self.poll_pin_authorization_once(&user_code).await {
                SimklPinPollResult::Authorized(token) => {
                    // A separate task: the completion must not be cut off by a later job abort.
                    let app = self.core.app();
                    tokio::spawn(async move {
                        app.tracking.simkl_auth_repository.complete_pin_authorization(token, generation).await
                    });
                    return;
                }
                SimklPinPollResult::Pending => {
                    let inner = self.inner.lock();
                    self.publish(&inner, false, None);
                }
                SimklPinPollResult::Gone => {
                    self.expire_pin_authorization(&mut self.inner.lock());
                    return;
                }
                SimklPinPollResult::Failed => {
                    let mut inner = self.inner.lock();
                    self.clear_pending_authorization(&mut inner);
                    self.persist_metadata(&inner);
                    self.publish(&inner, false, Some(SimklAuthError::TokenExchangeFailed));
                    return;
                }
            }
        }
    }

    async fn poll_pin_authorization_once(&self, user_code: &str) -> SimklPinPollResult {
        let mut request = SimklApiRequest::new(SimklHttpMethod::Get, format!("/oauth/pin/{}", encode_url_parameter(user_code)));
        request.requires_authentication = false;
        request.retry_policy = SimklRetryPolicy::Never;
        match self.core.app().tracking.simkl_api.execute(request).await {
            Ok(response) => serde_json::from_str::<SimklPinResponse>(&response.body)
                .map(|r| r.to_poll_result())
                .unwrap_or(SimklPinPollResult::Failed),
            Err(error) => {
                // A dropped connection or a busy server must not throw away the code; it expires by itself.
                crate::core::log::line("SimklAuth", &format!("Failed to poll Simkl PIN authorization: {error}"));
                SimklPinPollResult::Pending
            }
        }
    }

    async fn complete_pin_authorization(&self, token: String, generation: i64) {
        let _guard = self.authorization.lock().await;
        {
            let mut inner = self.inner.lock();
            if inner.profile_generation != generation {
                return;
            }
            self.publish(&inner, true, None);
            crate::core::log::add_secret(&token);
            inner.access_token = Some(token.clone());
            SimklAuthStorage::save_access_token(&self.core, Some(&token));
            self.clear_pending_authorization(&mut inner);
            self.persist_metadata(&inner);
            self.publish(&inner, false, None);
        }
        self.fetch_and_store_user_settings(None).await;
        self.core
            .app()
            .tracking
            .simkl_sync_repository
            .refresh_async(TrackingRefreshIntent::Invalidated);
    }

    fn expire_pin_authorization(&self, inner: &mut Inner) {
        self.clear_pending_authorization(inner);
        self.persist_metadata(inner);
        self.publish(inner, false, Some(SimklAuthError::AuthorizationExpired));
    }

    /// Boxed: this call sits on a cycle back into the API client.
    fn fetch_and_store_user_settings<'a>(&'a self, activity_watermark: Option<&'a str>) -> futures::future::BoxFuture<'a, ()> {
        Box::pin(async move {
            let generation = self.inner.lock().profile_generation;
            let request = SimklApiRequest::new(SimklHttpMethod::Post, "/users/settings");
            let response = match self.core.app().tracking.simkl_api.execute(request).await {
                Ok(response) => response,
                Err(error) => {
                    crate::core::log::line("SimklAuth", &format!("Failed to fetch Simkl user settings: {error}"));
                    return;
                }
            };
            let Ok(settings) = serde_json::from_str::<UserSettingsResponse>(&response.body) else { return };
            let mut inner = self.inner.lock();
            if inner.profile_generation != generation {
                return;
            }
            inner.stored_state.username = settings.user.and_then(|u| u.name);
            if let Some(kind) = settings.account.as_ref().and_then(|a| a.r#type.clone()).filter(|t| !t.trim().is_empty()) {
                inner.stored_state.account_type = Some(kind);
            }
            inner.stored_state.account_id = settings.account.and_then(|a| a.id);
            inner.stored_state.has_fetched_user_settings = true;
            if let Some(watermark) = activity_watermark {
                inner.stored_state.settings_activity_watermark = Some(watermark.to_string());
            }
            self.persist_metadata(&inner);
            let loading = self.ui_state.with(|s| s.is_loading);
            self.publish(&inner, loading, None);
        })
    }

    fn load_from_disk(&self, inner: &mut Inner) {
        inner.cancel_polling();
        inner.profile_generation += 1;
        inner.has_loaded = true;
        inner.stored_state = SimklAuthStorage::load_metadata_payload(&self.core)
            .filter(|p| !p.trim().is_empty())
            .and_then(|payload| {
                serde_json::from_str::<SimklStoredAuthState>(payload.trim())
                    .map_err(|_| crate::core::log::line("SimklAuth", "Failed to parse Simkl auth metadata"))
                    .ok()
            })
            .unwrap_or_default();
        inner.access_token = SimklAuthStorage::load_access_token(&self.core).filter(|t| !t.trim().is_empty());
        if let Some(token) = &inner.access_token {
            crate::core::log::add_secret(token);
        }
        let expired = inner.stored_state.has_pending_pin_authorization() && inner.pin_expired();
        if expired {
            self.clear_pending_authorization(inner);
            self.persist_metadata(inner);
        }
        self.publish(inner, false, None);
        self.start_pin_polling_if_needed(inner);
    }

    fn drop_credentials(&self, error: Option<SimklAuthError>) {
        {
            let mut inner = self.inner.lock();
            inner.cancel_polling();
            inner.profile_generation += 1;
            inner.access_token = None;
            SimklAuthStorage::save_access_token(&self.core, None);
            self.clear_pending_authorization(&mut inner);
            inner.stored_state = SimklStoredAuthState::default();
            self.persist_metadata(&inner);
        }
        self.core.app().tracking.simkl_sync_repository.clear_local_state();
        self.core.app().tracking.simkl_rewatch_consent.clear();
        let inner = self.inner.lock();
        self.publish(&inner, false, error);
    }

    fn clear_pending_authorization(&self, inner: &mut Inner) {
        let state = &mut inner.stored_state;
        state.pending_pin_user_code = None;
        state.pending_pin_verification_url = None;
        state.pending_pin_interval_seconds = None;
        state.pending_pin_expires_at_epoch_ms = None;
    }

    fn persist_metadata(&self, inner: &Inner) {
        // Kotlin `explicitNulls = false`: absent values are left out.
        let Ok(serde_json::Value::Object(mut map)) = serde_json::to_value(&inner.stored_state) else { return };
        map.retain(|_, v| !v.is_null());
        SimklAuthStorage::save_metadata_payload(&self.core, &serde_json::Value::Object(map).to_string());
    }

    fn publish(&self, inner: &Inner, is_loading: bool, error: Option<SimklAuthError>) {
        let authenticated = inner.access_token.as_deref().is_some_and(|t| !t.trim().is_empty());
        self.is_authenticated.set(authenticated);
        let stored = &inner.stored_state;
        self.ui_state.set(SimklAuthUiState {
            mode: if authenticated {
                SimklConnectionMode::Connected
            } else if stored.has_pending_pin_authorization() {
                SimklConnectionMode::AwaitingApproval
            } else {
                SimklConnectionMode::Disconnected
            },
            credentials_configured: self.has_required_credentials(),
            is_loading,
            username: stored.username.clone(),
            account_type: stored.account_type.clone(),
            pending_pin_user_code: stored.pending_pin_user_code.clone(),
            pending_pin_verification_url: stored.pending_pin_verification_url.clone(),
            error,
        });
    }
}

fn is_current_pin_authorization(inner: &Inner, user_code: &str, generation: i64) -> bool {
    inner.profile_generation == generation
        && inner.stored_state.pending_pin_user_code.as_deref() == Some(user_code)
        && inner.stored_state.has_pending_pin_authorization()
        && inner.access_token.as_deref().is_none_or(|t| t.trim().is_empty())
}

#[derive(Deserialize)]
struct UserSettingsResponse {
    user: Option<SimklUser>,
    account: Option<SimklAccount>,
}
#[derive(Deserialize)]
struct SimklUser {
    name: Option<String>,
}
#[derive(Deserialize)]
struct SimklAccount {
    id: Option<i64>,
    r#type: Option<String>,
}

/// The registry's view of `SimklAuthRepository`.
pub struct SimklAuthProviderPort {
    core: Arc<Core>,
}
impl SimklAuthProviderPort {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
}
impl TrackingProfileStore for SimklAuthProviderPort {
    fn provider_id(&self) -> TrackingProviderId { TrackingProviderId::Simkl }
    fn on_profile_changed(&self) { self.core.app().tracking.simkl_auth_repository.on_profile_changed() }
    fn clear_local_state(&self) { self.core.app().tracking.simkl_auth_repository.clear_local_state() }
    fn remove_stored_profile(&self, profile_id: i32) {
        self.core.app().tracking.simkl_auth_repository.remove_stored_profile(profile_id)
    }
}
impl TrackingAuthProvider for SimklAuthProviderPort {
    fn descriptor(&self) -> TrackingProviderDescriptor {
        use TrackingCapability::*;
        TrackingProviderDescriptor {
            id: TrackingProviderId::Simkl,
            capabilities: HashSet::from([
                Authentication, LibraryRead, LibraryWrite, WatchedRead, WatchedWrite, ProgressRead, ProgressWrite, Scrobble, Ratings,
            ]),
        }
    }
    fn is_authenticated(&self) -> StateFlow<bool> { self.core.app().tracking.simkl_auth_repository.is_authenticated.clone() }
    fn ensure_loaded(&self) { self.core.app().tracking.simkl_auth_repository.ensure_loaded() }
}
