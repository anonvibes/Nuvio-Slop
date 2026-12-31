//! SimklPlatform(.desktop).kt, SimklApiMetadata.kt, SimklPkce.kt, SimklPinAuthorization.kt,
//! SimklRefreshPolicy.kt and the generated SimklConfig.
use base64::Engine;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::core::storage::profile_key;
use crate::core::Core;
use crate::tracking::tracking_reads::TrackingRefreshIntent;

pub const SIMKL_API_BASE_URL: &str = "https://api.simkl.com";

/// Kotlin `SimklConfig` (compiled-in client settings). Never log these values.
/// From local.properties through build.rs (NUVIO_CFG_SIMKL_*); empty client id when the key is absent.
pub struct SimklConfig;
impl SimklConfig {
    pub fn client_id() -> String { option_env!("NUVIO_CFG_SIMKL_CLIENT_ID").unwrap_or("").to_string() }
    pub fn client_secret() -> String { String::new() }
    pub fn app_name() -> String { option_env!("NUVIO_CFG_SIMKL_APP_NAME").filter(|v| !v.is_empty()).unwrap_or("nuvio").to_string() }
}

pub fn simkl_app_version() -> String {
    let version = crate::core::config::VERSION_NAME;
    if version.trim().is_empty() { "dev".into() } else { version.into() }
}

/// ktor `encodeURLParameter`: everything but unreserved characters is percent-encoded.
pub fn encode_url_parameter(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub fn build_simkl_api_url(base_url: &str, path: &str, query: &[(String, String)]) -> String {
    let path = path.trim();
    let slash = if path.starts_with('/') { "" } else { "/" };
    let mut parameters: Vec<(String, String)> = query.to_vec();
    for (key, value) in [("client_id", SimklConfig::client_id()), ("app-name", SimklConfig::app_name()), ("app-version", simkl_app_version())] {
        match parameters.iter_mut().find(|(k, _)| k == key) {
            Some(existing) => existing.1 = value,
            None => parameters.push((key.to_string(), value)),
        }
    }
    let joined: Vec<String> = parameters.iter().map(|(k, v)| format!("{}={}", encode_url_parameter(k), encode_url_parameter(v))).collect();
    format!("{base_url}{slash}{path}?{}", joined.join("&"))
}

pub fn simkl_request_headers(access_token: Option<&str>, content_type_json: bool) -> Vec<(String, String)> {
    let mut headers = vec![
        ("User-Agent".to_string(), format!("{}/{}", SimklConfig::app_name(), simkl_app_version())),
        ("Accept".to_string(), "application/json".to_string()),
    ];
    if let Some(token) = access_token.map(str::trim).filter(|t| !t.is_empty()) {
        headers.push(("Authorization".into(), format!("Bearer {token}")));
    }
    if content_type_json {
        headers.push(("Content-Type".into(), "application/json".into()));
    }
    headers
}

pub fn simkl_now_epoch_ms() -> i64 { crate::core::time::now_millis() }

// ---- SimklPkce.kt ----

pub struct SimklPkceMaterial {
    pub verifier: String,
    pub challenge: String,
    pub state: String,
}

pub fn generate_simkl_pkce_material() -> anyhow::Result<SimklPkceMaterial> {
    let mut verifier = [0u8; 32];
    let mut state = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut verifier);
    rand::rngs::OsRng.fill_bytes(&mut state);
    create_simkl_pkce_material(&verifier, &state)
}

pub fn create_simkl_pkce_material(verifier_entropy: &[u8], state_entropy: &[u8]) -> anyhow::Result<SimklPkceMaterial> {
    anyhow::ensure!(verifier_entropy.len() >= 32, "PKCE verifier entropy must be at least 32 bytes");
    anyhow::ensure!(state_entropy.len() >= 16, "OAuth state entropy must be at least 16 bytes");
    let encode = |bytes: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
    let verifier = encode(verifier_entropy);
    anyhow::ensure!((43..=128).contains(&verifier.len()), "PKCE verifier must be 43-128 characters");
    let challenge = encode(&Sha256::digest(verifier.as_bytes()));
    Ok(SimklPkceMaterial { verifier, challenge, state: encode(state_entropy) })
}

// ---- SimklAuthStorage (desktop) ----

const AUTH_STORE: &str = "nuvio_simkl_auth";
const METADATA_KEY: &str = "simkl_auth_metadata";
const ACCESS_TOKEN_KEY: &str = "simkl_access_token";
const CODE_VERIFIER_KEY: &str = "simkl_code_verifier";

pub struct SimklAuthStorage;
impl SimklAuthStorage {
    fn key(core: &Core, base: &str) -> String {
        profile_key(base, core.app().account.profile_repository.active_profile_id())
    }
    fn load(core: &Core, base: &str) -> Option<String> {
        core.storage.store(AUTH_STORE).get_string(&Self::key(core, base))
    }
    fn save(core: &Core, base: &str, value: Option<&str>) {
        core.storage.store(AUTH_STORE).put_string(&Self::key(core, base), value);
    }
    pub fn load_metadata_payload(core: &Core) -> Option<String> { Self::load(core, METADATA_KEY) }
    pub fn save_metadata_payload(core: &Core, payload: &str) { Self::save(core, METADATA_KEY, Some(payload)) }
    pub fn load_access_token(core: &Core) -> Option<String> { Self::load(core, ACCESS_TOKEN_KEY) }
    pub fn save_access_token(core: &Core, value: Option<&str>) { Self::save(core, ACCESS_TOKEN_KEY, value) }
    pub fn load_code_verifier(core: &Core) -> Option<String> { Self::load(core, CODE_VERIFIER_KEY) }
    pub fn save_code_verifier(core: &Core, value: Option<&str>) { Self::save(core, CODE_VERIFIER_KEY, value) }
    pub fn remove_profile(core: &Core, profile_id: i32) {
        let keys = [METADATA_KEY, ACCESS_TOKEN_KEY, CODE_VERIFIER_KEY].map(|k| profile_key(k, profile_id));
        core.storage.store(AUTH_STORE).remove_all(keys.iter().map(String::as_str));
    }
}

// ---- SimklSyncStorage (desktop) ----

const SYNC_STORE: &str = "nuvio_simkl_sync";
const PAYLOAD_KEY: &str = "simkl_sync_snapshot";

pub struct SimklSyncStorage;
impl SimklSyncStorage {
    fn key(core: &Core) -> String {
        profile_key(PAYLOAD_KEY, core.app().account.profile_repository.active_profile_id())
    }
    pub fn load_payload(core: &Core) -> Option<String> { core.storage.store(SYNC_STORE).get_string(&Self::key(core)) }
    pub fn save_payload(core: &Core, payload: &str) { core.storage.store(SYNC_STORE).put_string(&Self::key(core), Some(payload)) }
    pub fn remove_profile(core: &Core, profile_id: i32) {
        core.storage.store(SYNC_STORE).remove(&profile_key(PAYLOAD_KEY, profile_id));
    }
}

// ---- SimklPinAuthorization.kt ----

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct SimklPinResponse {
    pub result: Option<String>,
    pub message: Option<String>,
    pub device_code: Option<String>,
    pub user_code: Option<String>,
    pub verification_uri: Option<String>,
    pub verification_url: Option<String>,
    pub expires_in: Option<i64>,
    pub interval: Option<i32>,
    pub access_token: Option<String>,
}

pub struct SimklPendingPinAuthorization {
    pub user_code: String,
    pub verification_url: String,
    pub interval_seconds: i32,
    pub expires_at_epoch_ms: i64,
}

#[derive(PartialEq, Eq)]
pub enum SimklPinPollResult {
    Authorized(String),
    Pending,
    Gone,
    Failed,
}

impl SimklPinResponse {
    fn result_is(&self, expected: &str) -> bool {
        self.result.as_deref().is_some_and(|r| r.eq_ignore_ascii_case(expected))
    }
    pub fn to_pending_authorization(&self, now_epoch_ms: i64) -> Option<SimklPendingPinAuthorization> {
        if !self.result_is("OK") {
            return None;
        }
        let trimmed = |v: &Option<String>| v.as_deref().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        let user_code = trimmed(&self.user_code)?;
        let verification_url = trimmed(&self.verification_uri).or_else(|| trimmed(&self.verification_url))?;
        let lifetime = self.expires_in.map_or(900, |e| e.max(1));
        Some(SimklPendingPinAuthorization {
            user_code,
            verification_url,
            interval_seconds: self.interval.map_or(5, |i| i.max(1)),
            expires_at_epoch_ms: now_epoch_ms.saturating_add(lifetime.saturating_mul(1_000)),
        })
    }
    pub fn to_poll_result(&self) -> SimklPinPollResult {
        let filled = |v: &Option<String>| v.as_deref().is_some_and(|s| !s.trim().is_empty());
        if filled(&self.device_code) {
            SimklPinPollResult::Gone
        } else if self.result_is("OK") && filled(&self.access_token) {
            SimklPinPollResult::Authorized(self.access_token.as_deref().unwrap_or("").trim().to_string())
        } else if self.result_is("KO") {
            SimklPinPollResult::Pending
        } else {
            SimklPinPollResult::Failed
        }
    }
}

pub fn is_simkl_pin_authorization_expired(expires_at_epoch_ms: Option<i64>, now_epoch_ms: i64) -> bool {
    expires_at_epoch_ms.is_none_or(|expires| now_epoch_ms >= expires)
}

// ---- SimklRefreshPolicy.kt ----

pub const SIMKL_AUTOMATIC_REFRESH_INTERVAL_MS: i64 = 15 * 60 * 1_000;

pub fn should_run_simkl_refresh(intent: TrackingRefreshIntent, last_checked_at_epoch_ms: Option<i64>, now_epoch_ms: i64, has_error: bool) -> bool {
    if intent != TrackingRefreshIntent::Automatic || has_error {
        return true;
    }
    let Some(last) = last_checked_at_epoch_ms else { return true };
    let elapsed = now_epoch_ms - last;
    elapsed < 0 || elapsed >= SIMKL_AUTOMATIC_REFRESH_INTERVAL_MS
}

/// Kotlin `SimklPkceTest`.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_material_has_a_url_safe_verifier_and_s256_challenge() {
        let verifier_entropy: Vec<u8> = (0..32).collect();
        let state_entropy: Vec<u8> = (32..64).collect();
        let material = create_simkl_pkce_material(&verifier_entropy, &state_entropy).expect("material");
        assert_eq!(material.verifier, "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8");
        assert_eq!(material.challenge, "6oZqdX5MOLq_qBJ8vppAnT4fk6AP8UiP9zX8-Rev_9A");
        assert_eq!(material.verifier.len(), 43);
        assert_eq!(material.challenge.len(), 43);
        assert!(material.state.len() >= 22);
    }
}
