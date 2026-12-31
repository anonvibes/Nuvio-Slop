//! Port of desktop-bridge DebridDeviceAuthFlow.kt. Device codes stay in the engine and share the
//! stored pending session.
use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use parking_lot::Mutex;

use super::{DebridDeviceAuthorization, DebridDeviceAuthorizationTokenResult as TokenResult};
use crate::bridge::BridgeError;
use crate::core::Core;

#[derive(Clone)]
struct Pending {
    authorization: DebridDeviceAuthorization,
    next_poll: i64,
    deadline: i64,
}

#[derive(Default)]
struct Sessions {
    sessions: HashMap<String, Pending>,
    profile_id: Option<i32>,
}

/// The provider calls and the clock the flow uses; tests answer them themselves.
#[async_trait]
trait DeviceAuthBackend: Send + Sync {
    fn now_millis(&self) -> i64;
    async fn start(&self, core: &Arc<Core>, provider_id: &str) -> anyhow::Result<Option<DebridDeviceAuthorization>>;
    async fn redeem(&self, core: &Arc<Core>, provider_id: &str, device_code: &str) -> anyhow::Result<TokenResult>;
}

struct ProviderBackend;

#[async_trait]
impl DeviceAuthBackend for ProviderBackend {
    fn now_millis(&self) -> i64 {
        crate::core::time::now_millis()
    }
    async fn start(&self, core: &Arc<Core>, provider_id: &str) -> anyhow::Result<Option<DebridDeviceAuthorization>> {
        core.app().debrid.debrid_provider_apis.start_device_authorization(provider_id, "Nuvio").await
    }
    async fn redeem(&self, core: &Arc<Core>, provider_id: &str, device_code: &str) -> anyhow::Result<TokenResult> {
        core.app().debrid.debrid_provider_apis.try_redeem_device_authorization(provider_id, device_code).await
    }
}

pub struct DebridDeviceAuthFlow { core: Arc<Core>, state: Mutex<Sessions>, backend: Arc<dyn DeviceAuthBackend> }

fn error(code: &str, message: &str) -> anyhow::Error {
    anyhow::Error::new(BridgeError::new(code, message))
}

fn interval_ms(authorization: &DebridDeviceAuthorization) -> i64 {
    authorization.interval_seconds.max(1) as i64 * 1000
}

impl DebridDeviceAuthFlow {
    pub fn new(core: Arc<Core>) -> Self { Self::with_backend(core, Arc::new(ProviderBackend)) }

    fn with_backend(core: Arc<Core>, backend: Arc<dyn DeviceAuthBackend>) -> Self {
        Self { core, state: Mutex::new(Sessions::default()), backend }
    }

    fn profile_id(&self) -> i32 {
        self.core.app().account.profile_repository.active_profile_id()
    }

    /// Drops the sessions of another profile; returns the profile now in scope.
    fn select_scope(&self) -> i32 {
        let profile = self.profile_id();
        let mut state = self.state.lock();
        if state.profile_id != Some(profile) {
            state.sessions.clear();
            state.profile_id = Some(profile);
        }
        profile
    }

    fn require_profile(&self, expected: i32) -> anyhow::Result<()> {
        if self.profile_id() != expected {
            anyhow::bail!("Sign-in profile changed");
        }
        Ok(())
    }

    pub fn reset(&self) {
        self.state.lock().sessions.clear();
    }

    pub fn cancel(&self, provider_id: &str) {
        self.select_scope();
        self.state.lock().sessions.remove(provider_id);
        self.core.app().debrid.debrid_settings_storage.clear_pending_device_authorization(provider_id);
    }

    pub fn next_poll(&self, provider_id: &str) -> Option<i64> {
        self.select_scope();
        self.state.lock().sessions.get(provider_id).map(|p| p.next_poll)
    }

    pub async fn start(&self, provider_id: &str, restart: bool) -> anyhow::Result<DebridDeviceAuthorization> {
        let expected = self.select_scope();
        if restart {
            self.cancel(provider_id);
        }
        let existing = self.state.lock().sessions.get(provider_id).map(|p| p.authorization.clone());
        if let Some(authorization) = existing {
            return Ok(authorization);
        }
        let app = self.core.app();
        let storage = &app.debrid.debrid_settings_storage;
        let cached = storage
            .load_pending_device_authorization(provider_id)
            .and_then(|text| serde_json::from_str::<DebridDeviceAuthorization>(&text).ok())
            .filter(|a| a.provider_id == provider_id && !a.device_code.trim().is_empty() && !a.user_code.trim().is_empty());
        let authorization = match cached {
            Some(authorization) => authorization,
            None => self
                .backend
                .start(&self.core, provider_id)
                .await
                .map_err(|failure| {
                    let code = if failure.to_string().contains("PREMIUMIZE_CLIENT_ID") {
                        "DEVICE_AUTH_NOT_CONFIGURED"
                    } else {
                        "DEVICE_AUTH_START_FAILED"
                    };
                    error(code, "Could not start sign-in.")
                })?
                .ok_or_else(|| error("DEVICE_AUTH_START_FAILED", "Could not start sign-in."))?,
        };
        if authorization.provider_id != provider_id
            || authorization.device_code.trim().is_empty()
            || authorization.user_code.trim().is_empty()
        {
            return Err(error("DEVICE_AUTH_INVALID_RESPONSE", "Invalid authorization response"));
        }
        self.require_profile(expected)?;
        storage.save_pending_device_authorization(provider_id, &serde_json::to_string(&authorization)?);
        let time = self.backend.now_millis();
        let pending = Pending {
            next_poll: time + interval_ms(&authorization),
            deadline: time + 15 * 60_000,
            authorization: authorization.clone(),
        };
        self.state.lock().sessions.insert(provider_id.to_string(), pending);
        Ok(authorization)
    }

    pub async fn poll(&self, provider_id: &str) -> anyhow::Result<String> {
        let expected = self.select_scope();
        let time = self.backend.now_millis();
        let pending = {
            let mut state = self.state.lock();
            let Some(pending) = state.sessions.get_mut(provider_id) else {
                return Err(error("DEVICE_AUTH_NOT_FOUND", "No pending sign-in"));
            };
            if time < pending.next_poll {
                return Ok("pending".to_string());
            }
            pending.next_poll = time + interval_ms(&pending.authorization);
            pending.clone()
        };
        let app = self.core.app();
        let result = self.backend.redeem(&self.core, provider_id, &pending.authorization.device_code).await;
        self.require_profile(expected)?;
        let answer = match result {
            Err(_) => {
                if time < pending.deadline {
                    return Ok("pending".to_string());
                }
                "failed"
            }
            Ok(TokenResult::Authorized { access_token }) => {
                if access_token.trim().is_empty() {
                    "failed"
                } else {
                    app.debrid.debrid_settings_repository.set_provider_api_key(provider_id, &access_token);
                    "authorized"
                }
            }
            Ok(TokenResult::Pending) => return Ok("pending".to_string()),
            Ok(TokenResult::Expired) => "expired",
            Ok(_) => "failed",
        };
        self.cancel(provider_id);
        Ok(answer.to_string())
    }
}

/// DebridDeviceAuthFlowTest.kt
#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};

    #[derive(Default)]
    struct Fake {
        switch_during_start: AtomicBool,
        switch_during_poll: AtomicBool,
        time: AtomicI64,
        starts: AtomicUsize,
        polls: AtomicUsize,
        offline: AtomicBool,
        result: Mutex<Option<TokenResult>>,
    }

    struct Backend(Arc<Fake>);

    fn authorization() -> DebridDeviceAuthorization {
        serde_json::from_value(serde_json::json!({
            "providerId": "torbox",
            "deviceCode": "private-device-code",
            "userCode": "ABCD",
            "verificationUrl": "https://example.test/approve",
            "friendlyVerificationUrl": "example.test",
            "intervalSeconds": 2,
            "expiresAt": null,
        }))
        .expect("authorization")
    }

    #[async_trait]
    impl DeviceAuthBackend for Backend {
        fn now_millis(&self) -> i64 {
            self.0.time.load(Ordering::SeqCst)
        }
        async fn start(&self, core: &Arc<Core>, _: &str) -> anyhow::Result<Option<DebridDeviceAuthorization>> {
            self.0.starts.fetch_add(1, Ordering::SeqCst);
            if self.0.switch_during_start.load(Ordering::SeqCst) {
                core.app().account.profile_repository.switch_to_profile(2).await?;
            }
            Ok(Some(authorization()))
        }
        async fn redeem(&self, core: &Arc<Core>, _: &str, device_code: &str) -> anyhow::Result<TokenResult> {
            assert_eq!(device_code, "private-device-code");
            self.0.polls.fetch_add(1, Ordering::SeqCst);
            if self.0.switch_during_poll.load(Ordering::SeqCst) {
                core.app().account.profile_repository.switch_to_profile(2).await?;
            }
            if self.0.offline.load(Ordering::SeqCst) {
                anyhow::bail!("offline");
            }
            Ok(self.0.result.lock().clone().unwrap_or(TokenResult::Pending))
        }
    }

    struct Setup {
        app: Arc<App>,
        fake: Arc<Fake>,
    }

    impl Setup {
        fn new() -> Self {
            Self { app: App::new(Core::for_tests(None)), fake: Arc::default() }
        }

        fn flow(&self) -> DebridDeviceAuthFlow {
            DebridDeviceAuthFlow::with_backend(self.app.core.clone(), Arc::new(Backend(self.fake.clone())))
        }

        fn set_time(&self, millis: i64) {
            self.fake.time.store(millis, Ordering::SeqCst);
        }

        fn answer(&self, result: TokenResult) {
            *self.fake.result.lock() = Some(result);
        }

        fn stored(&self) -> Option<String> {
            self.app.debrid.debrid_settings_storage.load_pending_device_authorization("torbox")
        }

        fn key(&self) -> Option<String> {
            self.app.debrid.debrid_settings_repository.snapshot().provider_api_keys.get("torbox").cloned()
        }
    }

    #[tokio::test]
    async fn resumes_stored_session_without_issuing_another_code() {
        let setup = Setup::new();
        setup.flow().start("torbox", false).await.expect("start");
        assert_eq!(setup.flow().start("torbox", false).await.expect("resume"), authorization());
        assert_eq!(setup.fake.starts.load(Ordering::SeqCst), 1);
        assert!(setup.stored().is_some());
    }

    #[tokio::test]
    async fn respects_the_polling_interval_then_stores_the_credential_and_clears_pending() {
        let setup = Setup::new();
        let flow = setup.flow();
        flow.start("torbox", false).await.expect("start");
        assert_eq!(flow.poll("torbox").await.expect("poll"), "pending");
        assert_eq!(setup.fake.polls.load(Ordering::SeqCst), 0);
        setup.set_time(2000);
        setup.answer(TokenResult::Authorized { access_token: "private-access-token".to_string() });
        assert_eq!(flow.poll("torbox").await.expect("poll"), "authorized");
        assert_eq!(setup.key().as_deref(), Some("private-access-token"));
        assert_eq!(setup.stored(), None);
        assert_eq!(flow.next_poll("torbox"), None);
    }

    #[tokio::test]
    async fn a_transient_network_failure_keeps_polling_and_a_persistent_one_is_bounded() {
        let setup = Setup::new();
        let flow = setup.flow();
        flow.start("torbox", false).await.expect("start");
        setup.fake.offline.store(true, Ordering::SeqCst);
        setup.set_time(2000);
        assert_eq!(flow.poll("torbox").await.expect("poll"), "pending");
        assert_eq!(flow.next_poll("torbox"), Some(4000));
        setup.set_time(15 * 60_000);
        assert_eq!(flow.poll("torbox").await.expect("poll"), "failed");
        assert_eq!(setup.stored(), None);
        assert!(setup.key().unwrap_or_default().is_empty());
    }

    #[tokio::test]
    async fn expired_and_denied_codes_clear_pending_and_a_retry_gets_a_fresh_code() {
        let setup = Setup::new();
        let flow = setup.flow();
        flow.start("torbox", false).await.expect("start");
        setup.set_time(2000);
        setup.answer(TokenResult::Expired);
        assert_eq!(flow.poll("torbox").await.expect("poll"), "expired");
        assert_eq!(setup.stored(), None);
        flow.start("torbox", true).await.expect("restart");
        assert_eq!(setup.fake.starts.load(Ordering::SeqCst), 2);
        setup.set_time(4000);
        setup.answer(TokenResult::Failed { message: Some("denied".to_string()) });
        assert_eq!(flow.poll("torbox").await.expect("poll"), "failed");
        assert_eq!(setup.stored(), None);
        assert!(setup.key().unwrap_or_default().is_empty());
    }

    #[tokio::test]
    async fn a_delayed_start_cannot_save_the_device_code_into_another_profile() {
        let setup = Setup::new();
        setup.fake.switch_during_start.store(true, Ordering::SeqCst);
        assert!(setup.flow().start("torbox", false).await.is_err());
        assert_eq!(setup.stored(), None);
        assert!(setup.key().unwrap_or_default().is_empty());
    }

    #[tokio::test]
    async fn a_delayed_poll_cannot_connect_or_clear_another_profiles_credentials() {
        let setup = Setup::new();
        let flow = setup.flow();
        flow.start("torbox", false).await.expect("start");
        let original = setup.stored();
        setup.set_time(2000);
        setup.fake.switch_during_poll.store(true, Ordering::SeqCst);
        setup.answer(TokenResult::Authorized { access_token: "A-token".to_string() });
        assert!(flow.poll("torbox").await.is_err());
        assert!(setup.key().unwrap_or_default().is_empty());
        setup.app.account.profile_repository.switch_to_profile(1).await.expect("switch");
        assert_eq!(setup.stored(), original);
        setup.app.account.profile_repository.switch_to_profile(2).await.expect("switch");
        assert_eq!(flow.next_poll("torbox"), None);
    }
}
