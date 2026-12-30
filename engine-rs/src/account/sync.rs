//! Port of core/sync: SyncClientIdentity, SyncPreferenceJson, ProfileSettingsGuard/Sync/Upload,
//! SyncManager, AppForegroundMonitor, ProviderCredential*, PendingProviderCredentials, MediaServerSync,
//! KidsTmdbSettingsPolicy, UnsentSettingsPolicy, RetiredCommentsStorage, SyncPlatform.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde_json::{Map, Value};

use crate::core::{Core, StateFlow};

pub const DESKTOP_SYNC_PLATFORM: &str = "desktop";
pub const MOBILE_SYNC_PLATFORM: &str = "mobile";
pub const HOME_CATALOG_SHARED_SYNC_PLATFORM: &str = "shared";

pub struct SyncClientIdentity {
    #[allow(dead_code)]
    core: Arc<Core>,
}
impl SyncClientIdentity {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn current_client_id(&self) -> String { todo!() }
}

/// Kotlin `JsonObjectBuilder.putSyncOriginClientId()`.
pub fn put_sync_origin_client_id(_app: &crate::app::App, _obj: &mut Map<String, Value>) { todo!() }

pub fn encode_sync_string(_value: &str) -> Value { todo!() }
pub fn encode_sync_boolean(_value: bool) -> Value { todo!() }
pub fn encode_sync_int(_value: i32) -> Value { todo!() }
pub fn encode_sync_float(_value: f32) -> Value { todo!() }
pub fn encode_sync_string_set(_values: &BTreeSet<String>) -> Value { todo!() }
pub fn decode_sync_string(_obj: &Map<String, Value>, _key: &str) -> Option<String> { todo!() }
pub fn decode_sync_boolean(_obj: &Map<String, Value>, _key: &str) -> Option<bool> { todo!() }
pub fn decode_sync_int(_obj: &Map<String, Value>, _key: &str) -> Option<i32> { todo!() }
pub fn decode_sync_float(_obj: &Map<String, Value>, _key: &str) -> Option<f32> { todo!() }
pub fn decode_sync_string_set(_obj: &Map<String, Value>, _key: &str) -> Option<BTreeSet<String>> { todo!() }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProfileSettingsToken { pub profile_id: i32, pub generation: u64 }

/// Kotlin ProfileSettingsGuard (built from `{ activeProfileId }`; here the caller passes the id).
pub struct ProfileSettingsGuard {
    generation: parking_lot::Mutex<u64>,
}
impl ProfileSettingsGuard {
    pub fn new() -> Self { Self { generation: parking_lot::Mutex::new(0) } }
    pub fn capture<T>(&self, _profile_id: i32, _read: impl FnOnce() -> T) -> (ProfileSettingsToken, T) { let _ = &self.generation; todo!() }
    pub fn run_if_current<T>(&self, _token: ProfileSettingsToken, _profile_id: i32, _block: impl FnOnce() -> T) -> Option<T> { todo!() }
    pub fn invalidate(&self) { todo!() }
}
impl Default for ProfileSettingsGuard { fn default() -> Self { Self::new() } }

pub struct ProfileSettingsSync {
    #[allow(dead_code)]
    core: Arc<Core>,
}
impl ProfileSettingsSync {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn mark_integration_preferences_changed(&self) { todo!() }
    pub fn start_observing(&self) { todo!() }
    pub fn start_recording_edits(&self) { todo!() }
    pub fn clear_account_state(&self) { todo!() }
    pub fn on_profile_changed(&self) { todo!() }
    pub async fn pull(&self, _profile_id: i32) -> bool { todo!() }
    pub async fn push_current(&self) -> bool { todo!() }
    pub async fn seed_profile_from_current(&self, _profile_id: i32) -> bool { todo!() }
    pub async fn seed_profile_from(&self, _source_profile_id: i32, _profile_id: i32) -> bool { todo!() }
    pub async fn sync_kids_tmdb_settings(&self, _profile_id: i32) { todo!() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ProfileSyncStep {
    Addons, Plugins, ProfileSettings, ProviderCredentials, Library, WatchSource, Collections, HomeCatalogSettings, MediaServers, WatchActivity,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ProfileSyncResult { pub failed_steps: BTreeSet<ProfileSyncStep> }
impl ProfileSyncResult { pub fn succeeded(&self) -> bool { self.failed_steps.is_empty() } }

pub struct SyncManager {
    #[allow(dead_code)]
    core: Arc<Core>,
}
impl SyncManager {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub fn cancel_account_sync(&self) { todo!() }
    pub fn request_foreground_pull(&self, _profile_id: i32) { todo!() }
    pub fn pull_all_for_profile(&self, _profile_id: i32) { todo!() }
    pub fn pull_activity_for_profile(&self, _profile_id: i32) { todo!() }
    pub fn start_periodic_nuvio_sync_pull(&self, _profile_id: i32) { todo!() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AppVisibility { #[default] Foreground, Background }

pub struct AppForegroundMonitor {
    pub visibility: StateFlow<AppVisibility>,
}
impl AppForegroundMonitor {
    pub fn new() -> Self { Self { visibility: StateFlow::new(AppVisibility::Foreground) } }
    pub fn set_visibility(&self, _visibility: AppVisibility) { todo!() }
}
impl Default for AppForegroundMonitor { fn default() -> Self { Self::new() } }

pub struct ProviderCredentialSync {
    #[allow(dead_code)]
    core: Arc<Core>,
}
impl ProviderCredentialSync {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub async fn sync(&self, _profile_id: i32) { todo!() }
}

pub struct MediaServerSync {
    #[allow(dead_code)]
    core: Arc<Core>,
}
impl MediaServerSync {
    pub fn new(core: Arc<Core>) -> Self { Self { core } }
    pub async fn sync(&self, _profile_id: i32) { todo!() }
}
