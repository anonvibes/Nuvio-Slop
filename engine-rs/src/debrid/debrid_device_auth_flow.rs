//! Port of desktop-bridge DebridDeviceAuthFlow.kt. Device codes stay in the engine and share the
//! stored pending session.
use std::collections::HashMap;
use std::sync::Arc;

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

pub struct DebridDeviceAuthFlow { core: Arc<Core>, state: Mutex<Sessions> }

fn error(code: &str, message: &str) -> anyhow::Error {
    anyhow::Error::new(BridgeError::new(code, message))
}

fn interval_ms(authorization: &DebridDeviceAuthorization) -> i64 {
    authorization.interval_seconds.max(1) as i64 * 1000
}

impl DebridDeviceAuthFlow {
    pub fn new(core: Arc<Core>) -> Self { Self { core, state: Mutex::new(Sessions::default()) } }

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
            None => app
                .debrid
                .debrid_provider_apis
                .start_device_authorization(provider_id, "Nuvio")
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
        let time = crate::core::time::now_millis();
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
        let time = crate::core::time::now_millis();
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
        let result = app
            .debrid
            .debrid_provider_apis
            .try_redeem_device_authorization(provider_id, &pending.authorization.device_code)
            .await;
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
