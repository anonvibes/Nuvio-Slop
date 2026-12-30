//! MDBList: MdbListSettings(.kt/Repository/Storage), MdbListMetadataService, MdbListTracker and the
//! auth/sync/library/account pieces other areas reach through the tracker.
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::content::MetaDetails;
use crate::core::{Core, StateFlow};
use crate::tracking::TrackingRefreshIntent;

// ---- MdbListAuthModels.kt ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MdbListAuthError { MissingClientId, InvalidResponse, InsufficientScope, CodeExpired, AccessDenied, AuthorizationRevoked }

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

// ---- MdbListSettings.kt ----

#[derive(Clone, Debug, PartialEq)]
pub struct MdbListSettings {
    pub enabled: bool,
    pub api_key: String,
    pub use_imdb: bool,
    pub use_tmdb: bool,
    pub use_tomatoes: bool,
    pub use_metacritic: bool,
    pub use_trakt: bool,
    pub use_letterboxd: bool,
    pub use_audience: bool,
    pub use_mal: bool,
    pub show_on_hero: bool,
    pub account_scope: Option<MdbListAuthScope>,
}
impl Default for MdbListSettings {
    fn default() -> Self {
        Self {
            enabled: false, api_key: String::new(), use_imdb: true, use_tmdb: true, use_tomatoes: true,
            use_metacritic: true, use_trakt: true, use_letterboxd: true, use_audience: true, use_mal: true,
            show_on_hero: false, account_scope: None,
        }
    }
}
impl MdbListSettings {
    pub fn has_api_key(&self) -> bool { !self.api_key.trim().is_empty() }
    pub fn has_credentials(&self) -> bool { self.has_api_key() || self.account_scope.is_some() }
    pub fn is_active(&self) -> bool { self.enabled && self.has_credentials() }
    pub fn is_provider_enabled(&self, _provider_id: &str) -> bool { todo!() }
    pub fn enabled_providers_in_priority_order(&self) -> Vec<String> { todo!() }
}

// ---- MdbListSettingsStorage(.desktop).kt ----

pub struct MdbListSettingsStorage {
    #[allow(dead_code)]
    core: Arc<Core>,
}
impl MdbListSettingsStorage {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn load_enabled(&self) -> Option<bool> { todo!() }
    pub fn save_enabled(&self, _enabled: bool) { todo!() }
    pub fn load_api_key(&self) -> Option<String> { todo!() }
    pub fn save_api_key(&self, _api_key: &str) { todo!() }
    pub fn load_show_on_hero(&self) -> Option<bool> { todo!() }
    pub fn save_show_on_hero(&self, _enabled: bool) { todo!() }
    pub fn export_to_sync_payload(&self) -> Value { todo!() }
    pub fn replace_from_sync_payload(&self, _payload: &Value) { todo!() }
}

// ---- MdbListSettingsRepository.kt ----

pub struct MdbListSettingsRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    /// Kotlin combines the saved settings with `MdbListTracker.auth.state`.
    pub ui_state: StateFlow<MdbListSettings>,
}
impl MdbListSettingsRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, ui_state: StateFlow::new(MdbListSettings::default()) } }
    pub fn ensure_loaded(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub fn clear_local_state(&self) { todo!() }
    pub fn snapshot(&self) -> MdbListSettings { todo!() }
    pub fn set_enabled(&self, _value: bool) { todo!() }
    pub fn set_api_key(&self, _value: &str) { todo!() }
    pub fn set_show_on_hero(&self, _value: bool) { todo!() }
    pub fn set_provider_enabled(&self, _provider_id: &str, _value: bool) { todo!() }
}

// ---- MdbListMetadataService.kt ----

pub struct MdbListMetadataService {
    #[allow(dead_code)]
    core: Arc<Core>,
}
impl MdbListMetadataService {
    pub const PROVIDER_IMDB: &'static str = "imdb";
    pub const PROVIDER_TMDB: &'static str = "tmdb";
    pub const PROVIDER_TOMATOES: &'static str = "tomatoes";
    pub const PROVIDER_METACRITIC: &'static str = "metacritic";
    pub const PROVIDER_TRAKT: &'static str = "trakt";
    pub const PROVIDER_LETTERBOXD: &'static str = "letterboxd";
    pub const PROVIDER_AUDIENCE: &'static str = "audience";
    pub const PROVIDER_MAL: &'static str = "mal";
    pub const PROVIDER_PRIORITY_ORDER: [&'static str; 8] =
        ["imdb", "tmdb", "tomatoes", "metacritic", "trakt", "letterboxd", "audience", "mal"];

    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn should_fetch_for_meta(&self, _meta: &MetaDetails, _fallback_item_id: &str, _settings: &MdbListSettings) -> bool { todo!() }
    pub async fn enrich_meta(&self, _meta: MetaDetails, _fallback_item_id: &str, _settings: &MdbListSettings) -> MetaDetails { todo!() }
    pub fn clear_cache(&self) { todo!() }
}

// ---- MdbListSyncState.kt ----

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MdbListSyncError { Unavailable, InvalidResponse, RateLimit, AuthorizationRevoked }

/// MdbListSyncModels.kt snapshot (fields filled in stage 2).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct MdbListSyncSnapshot { pub is_initialized: bool }

#[derive(Clone, Debug, PartialEq, Default)]
pub struct MdbListSyncState {
    pub scope: Option<MdbListAuthScope>,
    pub snapshot: Option<MdbListSyncSnapshot>,
    pub is_loading: bool,
    pub error: Option<MdbListSyncError>,
    pub retry_at_epoch_ms: Option<i64>,
    pub attempted_at_epoch_ms: Option<i64>,
}
impl MdbListSyncState {
    pub fn has_loaded(&self) -> bool { self.snapshot.as_ref().is_some_and(|s| s.is_initialized) }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct MdbListAccountStatus {
    pub scope: Option<MdbListAuthScope>,
    pub is_busy: bool,
    pub error: Option<MdbListSyncError>,
    pub auth_error: Option<MdbListAuthError>,
    pub revoke_failed: bool,
}

// ---- MdbListAuthStore.kt ----
pub struct MdbListAuthStore {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub state: StateFlow<MdbListAuthState>,
}
impl MdbListAuthStore {
    pub fn new(core: Arc<Core>) -> Self { Self { core, state: StateFlow::new(MdbListAuthState::default()) } }
    pub fn scope(&self) -> MdbListAuthScope { todo!() }
    pub fn check_scope(&self, _scope: MdbListAuthScope) -> anyhow::Result<()> { todo!() }
}

// ---- MdbListAuthRepository.kt ----
pub struct MdbListAuthRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    /// Same flow as `MdbListAuthStore.state` (Kotlin `val state = store.state`).
    pub state: StateFlow<MdbListAuthState>,
}
impl MdbListAuthRepository {
    pub fn new(core: Arc<Core>, state: StateFlow<MdbListAuthState>) -> Self { Self { core, state } }
    pub fn has_required_credentials(&self) -> bool { todo!() }
    pub fn cancel_device_authorization(&self) { todo!() }
    pub async fn disconnect(&self, _scope: Option<MdbListAuthScope>) -> bool { todo!() }
}

// ---- MdbListAccountController.kt ----
pub struct MdbListAccountController {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub status: StateFlow<MdbListAccountStatus>,
}
impl MdbListAccountController {
    pub fn new(core: Arc<Core>) -> Self { Self { core, status: StateFlow::new(MdbListAccountStatus::default()) } }
    /// `scope = None` means Kotlin's default `store.scope()`. Returns the verification URL to open.
    pub async fn connect(&self, _requested_scope: Option<MdbListAuthScope>) -> Option<String> { todo!() }
    pub fn resume_polling(&self, _scope: Option<MdbListAuthScope>) -> Option<String> { todo!() }
    pub fn cancel(&self, _scope: Option<MdbListAuthScope>) { todo!() }
    pub async fn disconnect(&self, _scope: Option<MdbListAuthScope>) { todo!() }
}

// ---- MdbListSyncRepository.kt ----
pub struct MdbListSyncRepository {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub state: StateFlow<MdbListSyncState>,
}
impl MdbListSyncRepository {
    pub fn new(core: Arc<Core>) -> Self { Self { core, state: StateFlow::new(MdbListSyncState::default()) } }
    pub fn refresh_async(&self, _intent: TrackingRefreshIntent) { todo!() }
    pub async fn refresh(&self, _intent: TrackingRefreshIntent) -> anyhow::Result<()> { todo!() }
}

// ---- MdbListLibraryService.kt ----
pub struct MdbListLibraryService {
    #[allow(dead_code)]
    core: Arc<Core>,
}
impl MdbListLibraryService {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub async fn set_list_visible(&self, _key: &str, _visible: bool) -> anyhow::Result<()> { todo!() }
    pub async fn refresh(&self, _intent: TrackingRefreshIntent) -> anyhow::Result<()> { todo!() }
}

// ---- MdbListTracker.kt ----
/// Kotlin `object MdbListTracker : TrackingAuthProvider`. Its tracking-provider adapters
/// (writes, progressProvider, watchedProvider, libraryProvider, ratingProvider) are added in stage 2.
pub struct MdbListTracker {
    #[allow(dead_code)]
    core: Arc<Core>,
    pub store: MdbListAuthStore,
    pub auth: MdbListAuthRepository,
    pub sync: MdbListSyncRepository,
    pub library: MdbListLibraryService,
    pub account: MdbListAccountController,
    pub is_authenticated: StateFlow<bool>,
}
impl MdbListTracker {
    pub fn new(core: Arc<Core>) -> Self {
        let store = MdbListAuthStore::new(core.clone());
        let auth = MdbListAuthRepository::new(core.clone(), store.state.clone());
        Self {
            sync: MdbListSyncRepository::new(core.clone()),
            library: MdbListLibraryService::new(core.clone()),
            account: MdbListAccountController::new(core.clone()),
            is_authenticated: StateFlow::new(false),
            store,
            auth,
            core,
        }
    }
    pub fn account_generation(&self) -> i64 { todo!() }
    /// Registers the provider with the tracking registry (Kotlin `register()`).
    pub fn register(&self) { todo!() }
    pub async fn ensure_loaded(&self) { todo!() }
}
